//! Alerts: watches prices for the rules that people made, around the clock and without any
//! browser, and tells their devices.
//!
//! It is one more client of the live engine, next to the browsers. The rules themselves live in
//! `crates/alerts`; its delivery contract says what must be saved before what is sent.

use std::{
    collections::{BTreeSet, HashMap},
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
    Status, push::Transport,
};
use wickit_core::{Bar, Timeframe};
use wickit_indicators::Market;

use crate::{
    clock,
    engine::{Engine, outbox::Outbox},
    providers::Hours,
    store::Store,
    vault::Credentials,
};

pub mod db;
mod desk;
mod lines;
pub mod post;

use db::{SavedAlert, SavedFiring};
use desk::{Desk, Track};
use post::Post;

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
}

pub struct Alerts {
    engine: Arc<Engine>,
    store: Arc<Store>,
    pub post: Post,
    inner: Mutex<Inner>,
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
        engine: Arc<Engine>,
        store: Arc<Store>,
        vault: Arc<dyn Credentials>,
        transport: Arc<dyn Transport>,
        contact: String,
    ) -> rusqlite::Result<Self> {
        let mut rules = AlertEngine::new(Config::default());
        for saved in store.call(|s| s.alerts()).await? {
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
            post: Post::new(store.clone(), vault, transport, contact),
            engine,
            store,
            inner: Mutex::new(Inner {
                rules,
                desk: Desk::default(),
                feeds: HashMap::new(),
                refused: HashMap::new(),
            }),
            changed: Notify::new(),
            saving: tokio::sync::Mutex::default(),
        })
    }

    /// Runs until the task is aborted.
    pub async fn run(self: Arc<Self>) {
        let client = self.engine.join();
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
                            self.stale(&key);
                        }
                        let closed = bars.closed.into_iter().map(|(bar, _)| (bar, true));
                        for (bar, closed) in closed.chain(bars.forming.map(|(bar, _)| (bar, false))) {
                            let outcome = self.live(&key, bar, closed);
                            self.settle(&key, outcome).await;
                        }
                    }
                }
                Some(loaded) = rx.recv() => {
                    let key = loaded.key.clone();
                    let outcome = self.loaded(loaded);
                    self.settle(&key, outcome).await;
                }
                () = self.changed.notified() => self.follow(&client, &tx).await,
                _ = tick.tick() => self.follow(&client, &tx).await,
                _ = save.tick() => {
                    let expired = self.inner.lock().unwrap().rules.sweep(clock::now());
                    self.save_all().await;
                    if !expired.is_empty() {
                        self.announce();
                    }
                }
            }
        }
    }

    /// Watches exactly the series that active alerts need, and loads bars where some are missing.
    async fn follow(self: &Arc<Self>, client: &Arc<Outbox>, tx: &mpsc::Sender<Loaded>) {
        let (gone, new) = {
            let mut inner = self.inner.lock().unwrap();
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
        for key in gone {
            if let Ok(tf) = key.tf.parse() {
                self.engine.unwatch(&key.symbol, tf, client);
            }
        }
        for key in new {
            let watched = tokio::time::timeout(PATIENCE, self.watch(&key, client)).await;
            let slow = || Err(format!("{} cannot be looked up right now.", key.symbol));
            if let Err(why) = watched.unwrap_or_else(|_| slow()) {
                let mut inner = self.inner.lock().unwrap();
                let news = inner.refused.get(&key).is_none_or(|(old, _)| *old != why);
                inner.refused.insert(key, (why, Instant::now() + RETRY * 3));
                drop(inner);
                if news {
                    self.announce();
                }
            }
        }
        self.load(tx);
    }

    async fn watch(&self, key: &SeriesKey, client: &Arc<Outbox>) -> Result<(), String> {
        let tf: Timeframe = key
            .tf
            .parse()
            .map_err(|_| format!("There is no timeframe {}.", key.tf))?;
        let (hub, native) = self.engine.resolve(&key.symbol).await?;
        let name = drawings_key(&key.symbol);
        let drawn = self.store.call(move |s| s.state(&name)).await;
        let drawn = drawn.map_err(|e| format!("The database cannot be read: {e}."))?;
        {
            let mut inner = self.inner.lock().unwrap();
            let text = drawn.value.map_or(String::new(), |v| v.get().to_owned());
            let symbol = plain(&key.symbol).to_owned();
            inner.desk.lines.insert(symbol, lines::read(&text));
            let calendar = hub.provider.calendar(&native);
            let track = Track::new(tf, calendar, market(hub.info().hours));
            inner.desk.tracks.insert(key.clone(), track);
            inner.refused.remove(key);
            inner.feeds.insert(
                key.clone(),
                Feed {
                    native: native.clone(),
                    since: None,
                    loading: false,
                    try_at: Instant::now(),
                    failures: 0,
                    problem: None,
                },
            );
            let since = needs(&inner.rules, key);
            inner.feeds.get_mut(key).expect("just added").since = since;
        }
        // After the feed exists, because the first bar comes at once.
        if hub.watch(&native, tf, client) {
            Ok(())
        } else {
            let mut inner = self.inner.lock().unwrap();
            inner.feeds.remove(key);
            inner.desk.tracks.remove(key);
            Err(format!("{} has no {tf} bars.", hub.info().name))
        }
    }

    /// Starts loading bars for every series that has a gap.
    fn load(self: &Arc<Self>, tx: &mpsc::Sender<Loaded>) {
        let mut inner = self.inner.lock().unwrap();
        let Inner {
            rules, desk, feeds, ..
        } = &mut *inner;
        let (now, asked) = (Instant::now(), clock::now());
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
                let (left, right) = alert.condition.operands();
                indicators |= [left, right]
                    .into_iter()
                    .any(|o| matches!(o, Operand::Indicator(_)));
                let drawn = desk.lines.get(plain(&key.symbol)).into_iter().flatten();
                let ids: Vec<&str> = alert.condition.drawings().map(|d| d.id.as_str()).collect();
                let begins = drawn
                    .filter(|l| ids.contains(&l.id.as_str()))
                    .filter_map(lines::Line::since);
                start = begins.fold(start, i64::min);
            }
            let tf = desk.tracks[key].tf;
            let depth = Track::depth(tf, start, asked, indicators);
            let (alerts, tx) = (self.clone(), tx.clone());
            let (key, native) = (key.clone(), feed.native.clone());
            tokio::spawn(async move {
                let bars = alerts.history(&key, &native, tf, depth).await;
                let _ = tx
                    .send(Loaded {
                        key,
                        since,
                        asked,
                        bars,
                    })
                    .await;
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
        let (hub, _) = self.engine.resolve(&key.symbol).await?;
        let page = self.engine.candles(hub, native, tf, None, depth).await;
        page.map(|p| p.bars).map_err(|e| {
            tracing::warn!(symbol = %key.symbol, %tf, error = %e, "bars for an alert failed");
            format!("{} does not answer.", hub.info().name)
        })
    }

    fn loaded(&self, loaded: Loaded) -> Outcome {
        let Loaded {
            key,
            since,
            asked,
            bars,
        } = loaded;
        let mut inner = self.inner.lock().unwrap();
        let Inner {
            rules, desk, feeds, ..
        } = &mut *inner;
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

    fn live(&self, key: &SeriesKey, bar: Bar, closed: bool) -> Outcome {
        let mut inner = self.inner.lock().unwrap();
        let Inner { rules, desk, .. } = &mut *inner;
        let now = clock::now();
        let Some(track) = desk.tracks.get_mut(key) else {
            return Outcome::default();
        };
        track.put(bar);
        let candle = track.candle(&bar, closed, now);
        rules.live(key, &candle, now, now, desk)
    }

    /// Some bars may have been missed.
    fn stale(&self, key: &SeriesKey) {
        let mut inner = self.inner.lock().unwrap();
        let since = needs(&inner.rules, key);
        if let (Some(feed), Some(since)) = (inner.feeds.get_mut(key), since) {
            feed.want(since);
        }
    }

    /// Saves what a step of the rules changed, then sends what it fired.
    async fn settle(&self, key: &SeriesKey, outcome: Outcome) {
        if let Some(HistoryNeed { since, .. }) = outcome.needs_history {
            let mut inner = self.inner.lock().unwrap();
            if let Some(feed) = inner.feeds.get_mut(key) {
                feed.want(since);
            }
        }
        for (alert, bar) in &outcome.missed {
            tracing::info!(%alert, bar, "an alert was missed long ago and is not sent");
        }
        if outcome.persist.is_empty() && outcome.firings.is_empty() {
            return;
        }
        if self.save(&outcome.persist, &outcome.firings).await && !outcome.firings.is_empty() {
            for firing in &outcome.firings {
                tracing::info!(alert = %firing.alert_id, title = %firing.title, "alert fired");
                self.engine.clients.each(|c| c.fired(firing));
            }
            self.announce();
            self.post.wake();
        }
    }

    async fn save(&self, ids: &BTreeSet<String>, firings: &[Firing]) -> bool {
        let _turn = self.saving.lock().await;
        let alerts: Vec<SavedAlert> = {
            let inner = self.inner.lock().unwrap();
            let known = ids
                .iter()
                .filter_map(|id| Some((id, inner.rules.get(id)?)))
                .filter_map(|(id, (alert, state))| {
                    Some(SavedAlert {
                        id: id.clone(),
                        json: serde_json::to_string(alert).ok()?,
                        state: serde_json::to_string(state).ok()?,
                    })
                });
            known.collect()
        };
        let fired = firings.iter().filter_map(|f| {
            Some(SavedFiring {
                id: f.id.clone(),
                at: f.event_at,
                json: serde_json::to_string(f).ok()?,
            })
        });
        let (fired, now): (Vec<_>, _) = (fired.collect(), clock::now());
        let saved = self
            .store
            .call(move |s| s.save_alerts(&alerts, &fired, now))
            .await;
        if let Err(e) = &saved {
            tracing::error!(error = %e, "alerts could not be saved");
        }
        saved.is_ok()
    }

    /// How far each alert has looked, so that a restart does not have to look again.
    pub async fn save_all(&self) {
        let ids = {
            let inner = self.inner.lock().unwrap();
            inner.rules.iter().map(|(a, _)| a.id.clone()).collect()
        };
        self.save(&ids, &[]).await;
    }

    /// Every open page reads the list again.
    pub fn announce(&self) {
        self.engine.clients.each(Outbox::alerts);
    }

    // What the page can ask for.

    pub fn list(&self) -> Vec<View> {
        let inner = self.inner.lock().unwrap();
        let view = |(alert, state): (&Alert, &AlertState)| {
            let refused = inner.refused.get(&alert.series).map(|(why, _)| why);
            let late = inner.feeds.get(&alert.series);
            let gone = alert.condition.drawings().any(|d| {
                let lines = inner.desk.lines.get(plain(&alert.series.symbol));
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
            };
            View {
                alert: alert.clone(),
                status: state.status,
                fired_count: state.fired_count,
                last_fired_at: state.last_fired_at,
                problem,
            }
        };
        inner.rules.iter().map(view).collect()
    }

    /// Makes an alert or changes one. A changed rule starts watching from now.
    pub async fn put(&self, mut alert: Alert) -> Result<(), String> {
        alert.validate().map_err(|why| why.to_string())?;
        let tf: Timeframe = alert
            .series
            .tf
            .parse()
            .map_err(|_| format!("There is no timeframe {}.", alert.series.tf))?;
        let (hub, _) = self.engine.resolve(&alert.series.symbol).await?;
        if tf.base(hub.info().native).is_none() {
            return Err(format!("{} has no {tf} bars.", hub.info().name));
        }
        alert.tick = self.engine.tick(&alert.series.symbol);
        let (left, right) = alert.condition.operands();
        for operand in [left, right] {
            if let Operand::Indicator(r) = operand {
                Track::check(r, tf)?;
            }
        }
        let id = alert.id.clone();
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.rules.get(&id).is_none() && inner.rules.iter().count() >= MOST {
                return Err(format!(
                    "There can be at most {MOST} alerts. Delete some first."
                ));
            }
            inner
                .rules
                .upsert(alert, clock::now())
                .map_err(|why| why.to_string())?;
        }
        self.touched(&id).await
    }

    /// Switches an alert on, also one that has fired, or off.
    pub async fn switch(&self, id: &str, on: bool) -> Result<(), String> {
        let found = {
            let mut inner = self.inner.lock().unwrap();
            if on {
                inner.rules.rearm(id, clock::now())
            } else {
                inner.rules.pause(id)
            }
        };
        if !found {
            return Err("This alert no longer exists.".into());
        }
        self.touched(id).await
    }

    pub async fn remove(&self, id: &str) -> Result<(), String> {
        let _turn = self.saving.lock().await;
        self.inner.lock().unwrap().rules.remove(id);
        let name = id.to_owned();
        let removed = self.store.call(move |s| s.remove_alert(&name)).await;
        self.changed.notify_one();
        self.announce();
        removed.map_err(|e| format!("The alert could not be deleted: {e}."))
    }

    async fn touched(&self, id: &str) -> Result<(), String> {
        let saved = self.save(&[id.to_owned()].into(), &[]).await;
        // An alert that joins a series that is already watched may need older bars.
        let key = {
            let inner = self.inner.lock().unwrap();
            inner.rules.get(id).map(|(a, _)| a.series.clone())
        };
        if let Some(key) = key {
            self.stale(&key);
        }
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
        let new = lines::read(document);
        let touched: BTreeSet<String> = {
            let mut inner = self.inner.lock().unwrap();
            let Some(old) = inner.desk.lines.get(symbol) else {
                return;
            };
            let find = |all: &[lines::Line], id: &str| all.iter().find(|l| l.id == id).cloned();
            let moved: Vec<String> = inner
                .rules
                .iter()
                .filter(|(a, _)| plain(&a.series.symbol) == symbol)
                .filter(|(a, _)| {
                    let mut drawings = a.condition.drawings();
                    drawings.any(|d| find(old, &d.id) != find(&new, &d.id))
                })
                .map(|(a, _)| a.id.clone())
                .collect();
            inner.desk.lines.insert(symbol.to_owned(), new);
            let now = clock::now();
            for id in &moved {
                inner.rules.restart(id, now);
            }
            moved.into_iter().collect()
        };
        if !touched.is_empty() {
            self.save(&touched, &[]).await;
            let keys: Vec<SeriesKey> = {
                let inner = self.inner.lock().unwrap();
                let found = touched.iter().filter_map(|id| inner.rules.get(id));
                found.map(|(a, _)| a.series.clone()).collect()
            };
            for key in keys {
                self.stale(&key);
            }
            self.changed.notify_one();
            self.announce();
        }
    }
}

fn needs(rules: &AlertEngine, key: &SeriesKey) -> Option<i64> {
    let mut all = rules.history_needs().into_iter();
    all.find(|n| n.series == *key).map(|n| n.since)
}
