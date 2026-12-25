//! Alerts: watches prices for the rules that people made, around the clock and without any
//! browser, and tells their devices.
//!
//! It is one more client of the live engine, next to the browsers. The rules themselves live in
//! `crates/alerts`; its delivery contract says what must be saved before what is sent.
//!
//! Everything that looks at the rules or the bars does so in turn on the thread in [`worker`].

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::Serialize;
use tokio::{
    sync::{Notify, mpsc},
    time::{Instant, MissedTickBehavior},
};
use wickit_alerts::{
    Alert, AlertEngine, AlertState, Config, Firing, HistoryNeed, Operand, Outcome, SeriesKey,
    Status,
};
use wickit_core::{Bar, Timeframe};
use wickit_indicators::Market;
use wickit_script::{Script, Symbol};

use crate::{
    accounts::UserId,
    clock,
    engine::{Engine, Hub, outbox::Outbox},
    providers::Hours,
    scripts::{PREFIX, Scripts},
    store::Store,
};

pub mod db;
mod desk;
mod lines;
pub mod post;
mod worker;
mod worries;

use db::{SavedAlert, SavedFiring};
use desk::{Desk, Track};
use post::Post;
use worker::Worker;
use worries::{Trouble, Worries};

const MOST: usize = 200;
const TICK: Duration = Duration::from_secs(2);
const SAVE: Duration = Duration::from_secs(60);
/// One slow exchange must not hold up the others.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(5);
const RETRY_MOST: Duration = Duration::from_secs(300);

/// A watched series between its loads.
struct Feed {
    native: String,
    /// Bars closing after this have not been looked at yet.
    since: Option<i64>,
    loading: bool,
    try_at: Instant,
    failures: u32,
    problem: Option<String>,
}

impl Feed {
    fn want(&mut self, since: i64) {
        self.since = Some(self.since.map_or(since, |s| s.min(since)));
    }
}

struct Inner {
    rules: AlertEngine,
    desk: Desk,
    feeds: HashMap<SeriesKey, Feed>,
    /// Series that cannot be watched, and when to try again.
    refused: HashMap<SeriesKey, (String, Instant)>,
    worries: Worries,
}

/// The alerts of one person. Each person's rules have their own thread, so that nobody's slow
/// indicator holds up someone else.
pub struct Alerts {
    of: UserId,
    engine: Arc<Engine>,
    store: Arc<Store>,
    scripts: Arc<Scripts>,
    pub post: Arc<Post>,
    worker: Worker,
    /// Only for the worker; see [`Alerts::with`].
    inner: Arc<Mutex<Inner>>,
    /// Which series are needed may have changed.
    changed: Notify,
    /// Held while states are read and written, so an older one never overwrites a newer one.
    saving: tokio::sync::Mutex<()>,
}

/// An alert as the page shows it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    alert: Alert,
    status: Status,
    fired_count: u64,
    last_fired_at: Option<i64>,
    /// Why it is not being watched right now.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

struct Leaves<'a>(&'a Engine, &'a Outbox);

impl Drop for Leaves<'_> {
    fn drop(&mut self) {
        self.0.leave(self.1);
    }
}

struct Loaded {
    key: SeriesKey,
    since: i64,
    asked: i64,
    bars: Result<Vec<Bar>, String>,
}

/// The symbol that drawings and lists use: extended hours are only another view of a stock.
fn plain(symbol: &str) -> &str {
    symbol
        .strip_suffix(crate::providers::alpaca::EXTENDED)
        .unwrap_or(symbol)
}

fn drawings_key(symbol: &str) -> String {
    format!("draw:{}", plain(symbol))
}

const fn market(hours: Hours) -> Market {
    match hours {
        Hours::Always => Market::Always,
        Hours::UsStocks => Market::UsStocks,
        Hours::Forex => Market::Forex,
    }
}

impl Alerts {
    /// Reads the saved alerts. One that cannot be read any more is left out and stays saved.
    pub async fn open(
        of: UserId,
        engine: Arc<Engine>,
        store: Arc<Store>,
        scripts: Arc<Scripts>,
        post: Arc<Post>,
    ) -> io::Result<Self> {
        let mut rules = AlertEngine::new(Config::default());
        let all = store.call(move |s| s.alerts(of)).await;
        for saved in all.map_err(io::Error::other)? {
            let alert: Result<Alert, _> = serde_json::from_str(&saved.json);
            let state: Result<AlertState, _> = serde_json::from_str(&saved.state);
            let restored = match (alert, state) {
                (Ok(alert), Ok(state)) => {
                    rules.restore(alert, state).map_err(|why| why.to_string())
                }
                (Ok(alert), Err(_)) => {
                    let made = rules.upsert(alert, clock::now());
                    made.map(|_| ()).map_err(|why| why.to_string())
                }
                (Err(e), _) => Err(e.to_string()),
            };
            if let Err(why) = restored {
                tracing::error!(alert = %saved.id, %why, "a saved alert cannot be used");
            }
        }
        Ok(Self {
            of,
            post,
            engine,
            store,
            scripts,
            worker: Worker::start()?,
            inner: Arc::new(Mutex::new(Inner {
                rules,
                desk: Desk::default(),
                feeds: HashMap::new(),
                refused: HashMap::new(),
                worries: Worries::default(),
            })),
            changed: Notify::new(),
            saving: tokio::sync::Mutex::default(),
        })
    }

    /// Looks at the rules or changes them, when their thread gets to it.
    async fn with<T: Send + 'static>(&self, f: impl FnOnce(&mut Inner) -> T + Send + 'static) -> T {
        let inner = self.inner.clone();
        let job = move || f(&mut inner.lock().unwrap());
        self.worker.run(job).await.expect("the alert rules work")
    }

    /// Runs until the task is aborted.
    pub async fn run(self: Arc<Self>) {
        let client = self.engine.join(None);
        // Also when the task is aborted, or its series would be fed for ever.
        let _leaves = Leaves(&self.engine, &client);
        let (tx, mut rx) = mpsc::channel::<Loaded>(16);
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut save = tokio::time::interval(SAVE);
        save.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                series = client.series() => {
                    for (symbol, tf, bars) in series {
                        let key = SeriesKey::new(&*symbol, tf.as_str());
                        if bars.resync {
                            self.stale([key.clone()]).await;
                        }
                        let closed = bars.closed.into_iter().map(|(bar, _)| (bar, true));
                        for (bar, closed) in closed.chain(bars.forming.map(|(bar, _)| (bar, false))) {
                            let series = key.clone();
                            let outcome = self.with(move |inner| inner.live(&series, bar, closed)).await;
                            self.settle(outcome).await;
                        }
                    }
                }
                Some(loaded) = rx.recv() => {
                    let outcome = self.with(|inner| inner.loaded(loaded)).await;
                    self.settle(outcome).await;
                }
                () = self.changed.notified() => self.follow(&client, &tx).await,
                _ = tick.tick() => self.follow(&client, &tx).await,
                _ = save.tick() => {
                    let expired = self.with(|inner| inner.rules.sweep(clock::now())).await;
                    self.save_all().await;
                    if !expired.is_empty() {
                        self.announce();
                    }
                    self.worry().await;
                }
            }
        }
    }

    /// Watches exactly the series that active alerts need, and loads bars where some are missing.
    async fn follow(self: &Arc<Self>, client: &Arc<Outbox>, tx: &mpsc::Sender<Loaded>) {
        self.fetch_scripts().await;
        let look = |inner: &mut Inner| {
            let wanted = inner.rules.wanted();
            let gone: Vec<SeriesKey> = inner
                .feeds
                .keys()
                .filter(|k| !wanted.contains(*k))
                .cloned()
                .collect();
            for key in &gone {
                inner.feeds.remove(key);
                inner.desk.tracks.remove(key);
            }
            inner.refused.retain(|k, _| wanted.contains(k));
            let now = Instant::now();
            let new: Vec<SeriesKey> = wanted
                .into_iter()
                .filter(|k| !inner.feeds.contains_key(k))
                .filter(|k| inner.refused.get(k).is_none_or(|(_, at)| *at <= now))
                .collect();
            (gone, new)
        };
        let (gone, new) = self.with(look).await;
        for key in gone {
            if let Ok(tf) = key.tf.parse() {
                self.engine.unwatch(&key.symbol, tf, client);
            }
        }
        for key in new {
            let watched = tokio::time::timeout(PATIENCE, self.watch(&key, client)).await;
            let slow = || Err(format!("{} cannot be looked up right now.", key.symbol));
            if let Err(why) = watched.unwrap_or_else(|_| slow()) {
                let note = move |inner: &mut Inner| {
                    let news = inner.refused.get(&key).is_none_or(|(old, _)| *old != why);
                    inner.refused.insert(key, (why, Instant::now() + RETRY * 3));
                    news
                };
                if self.with(note).await {
                    self.announce();
                }
            }
        }
        self.load(tx).await;
    }

    /// Gets the scripts that alerts need ready, and lets go of the others.
    async fn fetch_scripts(&self) {
        let look = |inner: &mut Inner| {
            let all = inner.rules.iter();
            let used: BTreeSet<String> = all.flat_map(|(a, _)| scripts_of(a)).collect();
            let shelf = &mut inner.desk.shelf;
            shelf.retain(|id, _| used.contains(id));
            let missing = used.into_iter().filter(|id| !shelf.contains_key(id));
            missing.collect::<Vec<_>>()
        };
        for id in self.with(look).await {
            match self.scripts.ready(id.clone()).await {
                Ok(script) => {
                    self.with(move |inner| inner.desk.shelf.insert(id, script))
                        .await;
                }
                Err(e) => tracing::error!(error = %e, "a script for an alert cannot be read"),
            }
        }
    }

    async fn watch(&self, key: &SeriesKey, client: &Arc<Outbox>) -> Result<(), String> {
        let tf: Timeframe = key
            .tf
            .parse()
            .map_err(|_| format!("There is no timeframe {}.", key.tf))?;
        let of = self.of;
        let (hub, native) = self.engine.resolve(of, &key.symbol).await?;
        let name = drawings_key(&key.symbol);
        let drawn = self.store.call(move |s| s.state(of, &name)).await;
        let drawn = drawn.map_err(|e| format!("The database cannot be read: {e}."))?;
        let track = Track::new(
            tf,
            hub.provider.calendar(&native),
            self.symbol(&key.symbol, hub),
        );
        let (series, name) = (key.clone(), native.clone());
        self.with(move |inner| {
            let text = drawn.value.map_or(String::new(), |v| v.get().to_owned());
            let symbol = plain(&series.symbol).to_owned();
            inner.desk.lines.insert(symbol, lines::read(&text));
            inner.desk.tracks.insert(series.clone(), track);
            inner.refused.remove(&series);
            let feed = Feed {
                native: name,
                since: needs(&inner.rules, &series),
                loading: false,
                try_at: Instant::now(),
                failures: 0,
                problem: None,
            };
            inner.feeds.insert(series, feed);
        })
        .await;
        // After the feed exists, because the first bar comes at once.
        if hub.watch(&native, tf, client) {
            Ok(())
        } else {
            let series = key.clone();
            self.with(move |inner| {
                inner.feeds.remove(&series);
                inner.desk.tracks.remove(&series);
            })
            .await;
            Err(format!("{} has no {tf} bars.", hub.info().name))
        }
    }

    /// The symbol as scripts see it, just as on the chart.
    fn symbol(&self, id: &str, hub: &Hub) -> Symbol {
        let exchange = hub.info().name.to_owned();
        let market = market(hub.info().hours);
        let Some(info) = self.engine.about(id) else {
            return Symbol {
                exchange,
                market,
                ..Symbol::default()
            };
        };
        let share = matches!(&*info.kind, "stock" | "etf" | "index");
        Symbol {
            ticker: if share {
                info.base.clone()
            } else {
                format!("{}{}", info.base, info.quote)
            },
            exchange,
            kind: info.kind,
            name: info.name,
            currency: info.quote,
            base: info.base,
            tick: info.tick,
            market,
            ..Symbol::default()
        }
    }

    /// Starts loading bars for every series that has a gap.
    async fn load(self: &Arc<Self>, tx: &mpsc::Sender<Loaded>) {
        let asked = clock::now();
        for gap in self.with(move |inner| inner.gaps(asked)).await {
            let (alerts, tx) = (self.clone(), tx.clone());
            tokio::spawn(async move {
                let Gap {
                    key,
                    native,
                    tf,
                    since,
                    depth,
                } = gap;
                let bars = alerts.history(&key, &native, tf, depth).await;
                let loaded = Loaded {
                    key,
                    since,
                    asked,
                    bars,
                };
                let _ = tx.send(loaded).await;
            });
        }
    }

    async fn history(
        &self,
        key: &SeriesKey,
        native: &str,
        tf: Timeframe,
        depth: usize,
    ) -> Result<Vec<Bar>, String> {
        let (hub, _) = self.engine.resolve(self.of, &key.symbol).await?;
        let page = self.engine.candles(hub, native, tf, None, depth).await;
        page.map(|p| p.bars).map_err(|e| {
            tracing::warn!(symbol = %key.symbol, %tf, error = %e, "bars for an alert failed");
            format!("{} does not answer.", hub.info().name)
        })
    }

    /// Some bars of these series may have been missed.
    async fn stale(&self, keys: impl IntoIterator<Item = SeriesKey> + Send + 'static) {
        self.with(move |inner| {
            for key in keys {
                let since = needs(&inner.rules, &key);
                if let (Some(feed), Some(since)) = (inner.feeds.get_mut(&key), since) {
                    feed.want(since);
                }
            }
        })
        .await;
    }

    /// Saves what a step of the rules changed, then sends what it fired.
    async fn settle(&self, outcome: Outcome) {
        if let Some(HistoryNeed { series, since }) = outcome.needs_history {
            self.with(move |inner| {
                if let Some(feed) = inner.feeds.get_mut(&series) {
                    feed.want(since);
                }
            })
            .await;
        }
        for (alert, bar) in &outcome.missed {
            tracing::info!(%alert, bar, "an alert was missed long ago and is not sent");
        }
        if self.with(|inner| inner.desk.news()).await {
            self.announce();
        }
        if outcome.persist.is_empty() && outcome.firings.is_empty() {
            return;
        }
        if self.save(outcome.persist, &outcome.firings).await && !outcome.firings.is_empty() {
            for firing in &outcome.firings {
                tracing::info!(alert = %firing.alert_id, title = %firing.title, "alert fired");
                self.engine.clients.of(self.of, |c| c.fired(firing));
            }
            self.announce();
            self.post.wake();
        }
    }

    /// Says so when an alert has not been watched for a while.
    async fn worry(&self) {
        let look = |inner: &mut Inner| {
            let all = inner.views().into_iter().filter_map(|v| {
                let name = if v.alert.ticker.is_empty() {
                    &v.alert.series.symbol
                } else {
                    &v.alert.ticker
                };
                Some(Trouble {
                    on: format!("{name} {}", v.alert.series.tf),
                    alert: v.alert.id,
                    why: v.problem?,
                })
            });
            let all = all.collect();
            inner.worries.look(clock::now(), all)
        };
        if let Some(message) = self.with(look).await {
            tracing::warn!(title = %message.title, why = %message.body, "alerts are not watched");
            // Nobody has a session without a name, so this reaches every device.
            self.post
                .tell_others(self.of, String::new(), &message)
                .await;
        }
    }

    async fn save(&self, ids: BTreeSet<String>, firings: &[Firing]) -> bool {
        let _turn = self.saving.lock().await;
        let read = move |inner: &mut Inner| {
            let known = ids.into_iter().filter_map(|id| {
                let (alert, state) = inner.rules.get(&id)?;
                Some(SavedAlert {
                    json: serde_json::to_string(alert).ok()?,
                    state: serde_json::to_string(state).ok()?,
                    id,
                })
            });
            known.collect::<Vec<_>>()
        };
        let alerts = self.with(read).await;
        let fired = firings.iter().filter_map(|f| {
            Some(SavedFiring {
                id: f.id.clone(),
                at: f.event_at,
                json: serde_json::to_string(f).ok()?,
            })
        });
        let (of, fired, now) = (self.of, fired.collect::<Vec<_>>(), clock::now());
        let saved = self
            .store
            .call(move |s| s.save_alerts(of, &alerts, &fired, now))
            .await;
        if let Err(e) = &saved {
            tracing::error!(error = %e, "alerts could not be saved");
        }
        saved.is_ok()
    }

    /// How far each alert has looked, so that a restart does not have to look again.
    pub async fn save_all(&self) {
        let ids = self
            .with(|inner| inner.rules.iter().map(|(a, _)| a.id.clone()).collect())
            .await;
        self.save(ids, &[]).await;
    }

    /// Every open page reads the list again.
    pub fn announce(&self) {
        self.engine.clients.of(self.of, Outbox::alerts);
    }

    // What the page can ask for.

    pub async fn list(&self) -> Vec<View> {
        self.with(|inner| inner.views()).await
    }

    /// Every alert, and whether it is on.
    pub async fn all(&self) -> Vec<(Alert, bool)> {
        self.with(|inner| {
            let all = inner.rules.iter();
            all.map(|(a, s)| (a.clone(), s.status == Status::Active))
                .collect()
        })
        .await
    }

    /// Makes an alert or changes one. A changed rule starts watching from now.
    pub async fn put(&self, mut alert: Alert) -> Result<(), String> {
        alert.validate().map_err(|why| why.to_string())?;
        let tf: Timeframe = alert
            .series
            .tf
            .parse()
            .map_err(|_| format!("There is no timeframe {}.", alert.series.tf))?;
        let (hub, _) = self.engine.resolve(self.of, &alert.series.symbol).await?;
        if tf.base(hub.info().native).is_none() {
            return Err(format!("{} has no {tf} bars.", hub.info().name));
        }
        alert.tick = self.engine.about(&alert.series.symbol).map(|s| s.tick);
        let mut read = BTreeMap::new();
        for id in scripts_of(&alert) {
            let script = self.scripts.ready(id.clone()).await;
            read.insert(id, script.map_err(|e| e.to_string())?);
        }
        let ids = [alert.id.clone()].into();
        let put = move |inner: &mut Inner| {
            inner.desk.shelf.extend(read);
            desk::check(&inner.desk.shelf, &alert, tf)?;
            if inner.rules.get(&alert.id).is_none() && inner.rules.iter().count() >= MOST {
                return Err(format!(
                    "There can be at most {MOST} alerts. Delete some first."
                ));
            }
            let made = inner.rules.upsert(alert, clock::now());
            made.map(|_| ()).map_err(|why| why.to_string())
        };
        self.with(put).await?;
        self.touched(ids).await
    }

    /// Switches an alert on, also one that has fired, or off.
    pub async fn switch(&self, id: &str, on: bool) -> Result<(), String> {
        let name = id.to_owned();
        let turn = move |inner: &mut Inner| {
            if on {
                inner.rules.rearm(&name, clock::now())
            } else {
                inner.rules.pause(&name)
            }
        };
        if !self.with(turn).await {
            return Err("This alert no longer exists.".into());
        }
        self.touched([id.to_owned()].into()).await
    }

    pub async fn remove(&self, id: &str) -> Result<(), String> {
        let _turn = self.saving.lock().await;
        let name = id.to_owned();
        self.with(move |inner| inner.rules.remove(&name)).await;
        let (of, name) = (self.of, id.to_owned());
        let removed = self.store.call(move |s| s.remove_alert(of, &name)).await;
        self.changed.notify_one();
        self.announce();
        removed.map_err(|e| format!("The alert could not be deleted: {e}."))
    }

    /// Saves alerts that changed and sees to it that they get their bars.
    async fn touched(&self, ids: BTreeSet<String>) -> Result<(), String> {
        let saved = self.save(ids.clone(), &[]).await;
        // An alert that joins a series that is already watched may need older bars.
        let look = move |inner: &mut Inner| {
            let found = ids.iter().filter_map(|id| inner.rules.get(id));
            found
                .map(|(a, _)| a.series.clone())
                .collect::<BTreeSet<_>>()
        };
        let keys = self.with(look).await;
        self.stale(keys).await;
        self.changed.notify_one();
        self.announce();
        if saved {
            Ok(())
        } else {
            Err("The alert could not be saved. Check the free disk space on the server.".into())
        }
    }

    /// The drawings of a symbol were saved. Alerts follow their line; one that moved starts over.
    pub async fn drawn(&self, state_key: &str, document: &str) {
        let Some(symbol) = state_key.strip_prefix("draw:") else {
            return;
        };
        let (symbol, new) = (symbol.to_owned(), lines::read(document));
        let touched = self.with(move |inner| inner.redraw(&symbol, new)).await;
        if !touched.is_empty() {
            // If they cannot be saved now, they are saved within a minute.
            let _ = self.touched(touched).await;
        }
    }

    /// The code of a script was brought in, changed, removed or brought back. Alerts on it go on
    /// from now with what is there.
    pub async fn rewritten(&self, id: String) {
        let script = match self.scripts.ready(id.clone()).await {
            Ok(script) => script,
            Err(e) => {
                tracing::error!(error = %e, "a script for an alert cannot be read");
                return;
            }
        };
        let touched = self.with(move |inner| inner.rewrite(&id, script)).await;
        if !touched.is_empty() {
            let _ = self.touched(touched).await;
        }
    }
}

/// A stretch of bars that is missing.
struct Gap {
    key: SeriesKey,
    native: String,
    tf: Timeframe,
    since: i64,
    depth: usize,
}

impl Inner {
    /// What to load now. The feeds are marked as loading.
    fn gaps(&mut self, asked: i64) -> Vec<Gap> {
        let Self {
            rules, desk, feeds, ..
        } = self;
        let now = Instant::now();
        let mut gaps = Vec::new();
        for (key, feed) in feeds {
            if feed.loading || feed.try_at > now {
                continue;
            }
            // Asked again while this one loads, it is loaded again.
            let Some(since) = feed.since.take() else {
                continue;
            };
            feed.loading = true;
            let watching = rules.iter().filter(|(a, _)| a.series == *key);
            let mut start = since;
            let mut indicators = false;
            for (alert, _) in watching {
                indicators |= alert.condition.indicators().next().is_some();
                let drawn = desk.lines.get(plain(&key.symbol)).into_iter().flatten();
                let ids: Vec<&str> = alert.condition.drawings().map(|d| d.id.as_str()).collect();
                let begins = drawn
                    .filter(|l| ids.contains(&l.id.as_str()))
                    .filter_map(lines::Line::since);
                start = begins.fold(start, i64::min);
            }
            let tf = desk.tracks[key].tf;
            gaps.push(Gap {
                key: key.clone(),
                native: feed.native.clone(),
                tf,
                since,
                depth: Track::depth(tf, start, asked, indicators),
            });
        }
        gaps
    }

    fn loaded(&mut self, loaded: Loaded) -> Outcome {
        let Loaded {
            key,
            since,
            asked,
            bars,
        } = loaded;
        let Self {
            rules, desk, feeds, ..
        } = self;
        let (Some(feed), Some(track)) = (feeds.get_mut(&key), desk.tracks.get_mut(&key)) else {
            return Outcome::default();
        };
        feed.loading = false;
        match bars {
            Ok(bars) => {
                feed.failures = 0;
                feed.problem = None;
                feed.try_at = Instant::now() + RETRY;
                track.replace(bars);
                let candles = track.candles_since(since, asked);
                rules.catch_up(&key, &candles, asked, clock::now(), desk)
            }
            Err(why) => {
                let wait = RETRY * 2u32.pow(feed.failures.min(6));
                feed.failures += 1;
                feed.problem = Some(why);
                feed.try_at = Instant::now() + wait.min(RETRY_MOST);
                feed.want(since);
                Outcome::default()
            }
        }
    }

    fn live(&mut self, key: &SeriesKey, bar: Bar, closed: bool) -> Outcome {
        let Self { rules, desk, .. } = self;
        let now = clock::now();
        let Some(track) = desk.tracks.get_mut(key) else {
            return Outcome::default();
        };
        track.put(bar);
        let candle = track.candle(&bar, closed, now);
        rules.live(key, &candle, now, now, desk)
    }

    fn views(&self) -> Vec<View> {
        let view = |(alert, state): (&Alert, &AlertState)| {
            let refused = self.refused.get(&alert.series).map(|(why, _)| why);
            let late = self.feeds.get(&alert.series);
            let gone = alert.condition.drawings().any(|d| {
                let lines = self.desk.lines.get(plain(&alert.series.symbol));
                lines.is_some_and(|all| all.iter().all(|l| l.id != d.id))
            });
            let problem = if state.status != Status::Active {
                None
            } else if gone {
                Some("The line was deleted.".to_owned())
            } else {
                refused
                    .or_else(|| late.and_then(|f| f.problem.as_ref()))
                    .cloned()
                    .or_else(|| self.desk.trouble(alert))
            };
            View {
                alert: alert.clone(),
                status: state.status,
                fired_count: state.fired_count,
                last_fired_at: state.last_fired_at,
                problem,
            }
        };
        self.rules.iter().map(view).collect()
    }

    /// Returns the alerts whose line is another one now. They start over.
    fn redraw(&mut self, symbol: &str, new: Vec<lines::Line>) -> BTreeSet<String> {
        let Some(old) = self.desk.lines.get(symbol) else {
            return BTreeSet::new();
        };
        let find = |all: &[lines::Line], id: &str| all.iter().find(|l| l.id == id).cloned();
        let moved = self
            .rules
            .iter()
            .filter(|(a, _)| plain(&a.series.symbol) == symbol)
            .filter(|(a, _)| {
                let mut drawings = a.condition.drawings();
                drawings.any(|d| find(old, &d.id) != find(&new, &d.id))
            })
            .map(|(a, _)| a.id.clone())
            .collect();
        self.desk.lines.insert(symbol.to_owned(), new);
        self.restart(&moved);
        moved
    }

    /// The same for alerts on a script that is another one now.
    fn rewrite(&mut self, id: &str, script: Result<Script, String>) -> BTreeSet<String> {
        let using: BTreeSet<String> = self
            .rules
            .iter()
            .filter(|(a, _)| scripts_of(a).any(|s| s == id))
            .map(|(a, _)| a.id.clone())
            .collect();
        if using.is_empty() {
            return using;
        }
        let old = self.desk.shelf.insert(id.to_owned(), script.clone());
        if let (Some(Ok(old)), Ok(new)) = (old, script) {
            let renamed = renamed(&old, &new);
            for name in &using {
                let Some((alert, state)) = self.rules.get(name) else {
                    continue;
                };
                let (mut alert, state) = (alert.clone(), state.clone());
                for operand in alert.condition.operands_mut() {
                    if let Operand::Indicator(r) = operand
                        && r.id == id
                        && let Some(output) = renamed.get(&*r.output)
                    {
                        (*output).clone_into(&mut r.output);
                    }
                }
                if let Err(why) = self.rules.restore(alert, state) {
                    tracing::error!(alert = %name, %why, "an alert cannot follow its script");
                }
            }
        }
        for track in self.desk.tracks.values_mut() {
            track.forget(id);
        }
        self.restart(&using);
        using
    }

    fn restart(&mut self, ids: &BTreeSet<String>) {
        let now = clock::now();
        for id in ids {
            self.rules.restart(id, now);
        }
    }
}

/// The scripts that an alert depends on.
fn scripts_of(alert: &Alert) -> impl Iterator<Item = String> {
    let ids = alert.condition.indicators().map(|r| r.id.clone());
    ids.filter(|id| id.starts_with(PREFIX))
}

/// The lines of a script are counted, so one more in the middle moves the others. Their names tell
/// which is which. An alert must not quietly watch another line than before.
fn renamed(old: &Script, new: &Script) -> HashMap<&'static str, &'static str> {
    let (before, after) = (old.meta().outputs, new.meta().outputs);
    let mut moved = HashMap::new();
    for o in before {
        if after.iter().any(|n| n.id == o.id && n.name == o.name) {
            continue;
        }
        let mut found = after.iter().filter(|n| n.name == o.name);
        match (found.next(), found.next()) {
            (Some(one), None) => {
                moved.insert(o.id, one.id);
            }
            // As many as before: only the name is another one.
            (None, _) if before.len() == after.len() => {}
            _ => {
                moved.insert(o.id, "gone");
            }
        }
    }
    moved
}

fn needs(rules: &AlertEngine, key: &SeriesKey) -> Option<i64> {
    let mut all = rules.history_needs().into_iter();
    all.find(|n| n.series == *key).map(|n| n.since)
}
