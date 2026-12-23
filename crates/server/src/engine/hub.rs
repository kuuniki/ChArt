//! Everything live for one provider: who watches what, and one upstream connection to feed it.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{
    sync::{Notify, mpsc, watch},
    time::{Instant, MissedTickBehavior},
};
use wickit_core::{Bar, Timeframe};

use super::{
    Clients,
    history::Feed,
    live::{Live, Trade, Update},
    outbox::Outbox,
};
use crate::{
    accounts::UserId,
    clock::now_ms,
    providers::{LiveEvent, Provider, ProviderInfo, State, Sub},
    store::{Chunk, Store},
};

const TICK: Duration = Duration::from_millis(50);
const QUOTE_GAP_MS: i64 = 500;
/// At most one resync per series in this time when trades go missing.
const SYNC_GAP: Duration = Duration::from_secs(5);
const CHECK_LEN: usize = 10;

type Watchers = HashMap<u64, Arc<Outbox>>;

struct Series {
    symbol: Arc<str>,
    live: Live,
    watchers: HashMap<Timeframe, Watchers>,
    idle_since: Option<Instant>,
    sync_at: Option<Instant>,
    synced_at: Option<Instant>,
    failures: u32,
    /// Browsers may have missed bars and must refetch.
    announce: bool,
    /// Bumped on every (re)subscription so late answers to older requests are dropped.
    epoch: u64,
}

struct Quote {
    symbol: Arc<str>,
    value: Option<(f64, f64)>,
    watchers: Watchers,
    idle_since: Option<Instant>,
    dirty: bool,
    sent_at: i64,
}

struct Inner {
    state: State,
    /// Why the source is not live, for the user.
    message: Option<String>,
    /// The same for single symbols.
    notices: HashMap<String, String>,
    /// Streams that started since the source went live. A source says so once per symbol, or not at
    /// all when a chart comes back at once, so a new series cannot count on hearing it again.
    started: BTreeSet<Sub>,
    series: HashMap<(String, Timeframe), Series>,
    quotes: HashMap<String, Quote>,
}

pub struct Hub {
    pub provider: Arc<dyn Provider>,
    pub feed: Feed,
    store: Arc<Store>,
    clients: Arc<Clients>,
    linger: Duration,
    wanted: watch::Sender<BTreeSet<Sub>>,
    wake: Notify,
    inner: Mutex<Inner>,
}

enum Job {
    Sync { len: usize, epoch: u64 },
    Check { last_word: bool, epoch: u64 },
}

impl Hub {
    pub fn new(
        provider: Arc<dyn Provider>,
        store: Arc<Store>,
        clients: Arc<Clients>,
        linger: Duration,
    ) -> Self {
        Self {
            feed: Feed::new(provider.clone(), store.clone()),
            provider,
            store,
            clients,
            linger,
            wanted: watch::Sender::new(BTreeSet::new()),
            wake: Notify::new(),
            inner: Mutex::new(Inner {
                state: State::Idle,
                message: None,
                notices: HashMap::new(),
                started: BTreeSet::new(),
                series: HashMap::new(),
                quotes: HashMap::new(),
            }),
        }
    }

    /// Whether this person may see its prices; see `Engine::sources_of`.
    pub fn open_to(&self, user: UserId) -> bool {
        user == UserId::OWNER || self.provider.key_form().is_none()
    }

    fn tell(&self, state: State, message: Option<&String>) {
        let everyone = self.provider.key_form().is_none();
        self.clients.each(|c| {
            if everyone || c.is(UserId::OWNER) {
                c.status(self.info().id, state, message.cloned());
            }
        });
    }

    pub fn info(&self) -> &ProviderInfo {
        self.provider.info()
    }

    /// Native bars needed to rebuild the current and previous bar of every timeframe built on `base`.
    fn sync_len(&self, base: Timeframe) -> usize {
        let native = self.info().native;
        let widest = Timeframe::ALL
            .into_iter()
            .filter(|tf| tf.base(native) == Some(base))
            .max()
            .unwrap_or(base);
        (2 * widest.secs() / base.secs()) as usize + 2
    }

    pub fn state(&self) -> (State, Option<String>) {
        let inner = self.inner.lock().unwrap();
        (inner.state, inner.message.clone())
    }

    /// Trusted live bars of a native series, empty when nobody watches it.
    pub fn tail(&self, native: &str, base: Timeframe) -> Vec<Bar> {
        let inner = self.inner.lock().unwrap();
        inner
            .series
            .get(&(native.to_owned(), base))
            .map_or_else(Vec::new, |s| s.live.tail())
    }

    /// False when the provider cannot build `tf`.
    pub fn watch(&self, native: &str, tf: Timeframe, client: &Arc<Outbox>) -> bool {
        let Some(base) = tf.base(self.info().native) else {
            return false;
        };
        {
            let mut guard = self.inner.lock().unwrap();
            let inner = &mut *guard;
            let running = [None, Some(base)].into_iter().any(|tf| {
                let native = native.to_owned();
                inner.started.contains(&Sub { native, tf })
            });
            let series = inner
                .series
                .entry((native.to_owned(), base))
                .or_insert_with(|| Series {
                    symbol: self.feed.symbol(native).into(),
                    live: Live::new(
                        base,
                        self.sync_len(base) + 8,
                        self.provider.calendar(native),
                    ),
                    watchers: HashMap::new(),
                    idle_since: None,
                    sync_at: running.then(Instant::now),
                    synced_at: None,
                    failures: 0,
                    announce: false,
                    epoch: 0,
                });
            series.idle_since = None;
            series
                .watchers
                .entry(tf)
                .or_default()
                .insert(client.id, client.clone());
            series.live.add_target(tf);
            if let Some(bar) = series.live.snapshot(tf) {
                let update = Update {
                    tf,
                    bar,
                    closed: false,
                };
                let partial = self.is_partial(native, tf, bar.t);
                client.bar(&series.symbol, &update, partial);
            }
            if let Some(message) = inner.notices.get(native) {
                client.notice(&self.feed.symbol(native).into(), Some(message.clone()));
            }
            self.publish(inner);
        }
        self.wake.notify_one();
        true
    }

    pub fn unwatch(&self, native: &str, tf: Timeframe, client: &Outbox) {
        let Some(base) = tf.base(self.info().native) else {
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        if let Some(series) = inner.series.get_mut(&(native.to_owned(), base)) {
            drop_watcher(series, tf, client.id);
        }
    }

    /// Replaces the set of symbols `client` wants quotes for.
    pub fn quotes(&self, natives: &BTreeSet<String>, client: &Arc<Outbox>) {
        {
            let mut inner = self.inner.lock().unwrap();
            for (native, quote) in &mut inner.quotes {
                if !natives.contains(native) {
                    drop_quote_watcher(quote, client.id);
                }
            }
            for native in natives {
                let quote = inner.quotes.entry(native.clone()).or_insert_with(|| Quote {
                    symbol: self.feed.symbol(native).into(),
                    value: None,
                    watchers: Watchers::new(),
                    idle_since: None,
                    dirty: false,
                    sent_at: 0,
                });
                quote.idle_since = None;
                quote.watchers.insert(client.id, client.clone());
                if let Some((last, open)) = quote.value {
                    client.quote(&quote.symbol, last, open);
                }
            }
            self.publish(&inner);
        }
        self.wake.notify_one();
    }

    pub fn leave(&self, client: &Outbox) {
        let mut inner = self.inner.lock().unwrap();
        for series in inner.series.values_mut() {
            let tfs: Vec<Timeframe> = series.watchers.keys().copied().collect();
            for tf in tfs {
                drop_watcher(series, tf, client.id);
            }
        }
        for quote in inner.quotes.values_mut() {
            drop_quote_watcher(quote, client.id);
        }
    }

    fn publish(&self, inner: &Inner) {
        let series = inner.series.keys().map(|(native, tf)| Sub {
            native: native.clone(),
            tf: Some(*tf),
        });
        let quotes = inner.quotes.keys().map(|native| Sub {
            native: native.clone(),
            tf: None,
        });
        let next: BTreeSet<Sub> = series.chain(quotes).collect();
        self.wanted.send_if_modified(|current| {
            let changed = *current != next;
            if changed {
                *current = next;
            }
            changed
        });
    }

    /// Runs until the task is aborted.
    pub async fn run(self: Arc<Self>) {
        let (tx, mut rx) = mpsc::channel(1024);
        let provider = self.provider.clone();
        let mut wanted = self.wanted.subscribe();
        // Someone may have subscribed before this task got to run.
        wanted.mark_changed();
        let upstream = async move { provider.run(wanted, tx).await };
        let events = async {
            let mut tick = tokio::time::interval(TICK);
            tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let mut busy = false;
            loop {
                tokio::select! {
                    event = rx.recv() => match event {
                        Some(event) => self.on_event(event),
                        None => return,
                    },
                    _ = self.wake.notified() => busy = true,
                    _ = tick.tick(), if busy => busy = self.on_tick(),
                }
            }
        };
        tokio::join!(upstream, events);
    }

    fn on_event(self: &Arc<Self>, event: LiveEvent) {
        let now = now_ms();
        let mut inner = self.inner.lock().unwrap();
        match event {
            LiveEvent::Trade {
                native,
                time,
                price,
                size,
                id,
            } => {
                let trade = Trade {
                    time,
                    price,
                    size,
                    id,
                };
                for tf in self.info().native {
                    let Some(series) = inner.series.get_mut(&(native.clone(), *tf)) else {
                        continue;
                    };
                    let mut out = Vec::new();
                    if series.live.trade(trade, now, &mut out) && series.sync_at.is_none() {
                        let soon = Instant::now();
                        series.sync_at =
                            Some(series.synced_at.map_or(soon, |at| soon.max(at + SYNC_GAP)));
                    }
                    self.deliver(&native, series, &out);
                }
            }
            LiveEvent::Bar { native, tf, bar } => {
                if let Some(series) = inner.series.get_mut(&(native.clone(), tf)) {
                    let mut out = Vec::new();
                    series.live.bar(bar, now, &mut out);
                    self.deliver(&native, series, &out);
                }
            }
            LiveEvent::Quote {
                native,
                last,
                open24h,
            } => {
                if let Some(quote) = inner.quotes.get_mut(&native) {
                    quote.dirty |= quote.value != Some((last, open24h));
                    quote.value = Some((last, open24h));
                }
            }
            LiveEvent::Subscribed { native, tf } => {
                if inner.notices.remove(&native).is_some() {
                    self.notify(&inner, &native, None);
                }
                for ((n, base), series) in &mut inner.series {
                    if *n == native && tf.is_none_or(|tf| tf == *base) {
                        series.epoch += 1;
                        series.failures = 0;
                        series.sync_at = Some(Instant::now());
                        if series.live.synced() {
                            series.live.disconnect();
                            series.announce = true;
                        }
                    }
                }
                inner.started.insert(Sub { native, tf });
            }
            LiveEvent::Status { state } => {
                if inner.state == state {
                    return;
                }
                inner.state = state;
                if state == State::Live {
                    inner.message = None;
                } else {
                    inner.started.clear();
                    for series in inner.series.values_mut() {
                        series.epoch += 1;
                        series.sync_at = None;
                        series.announce |= series.live.synced();
                        series.live.disconnect();
                    }
                }
                let message = inner.message.clone();
                drop(inner);
                tracing::info!(provider = self.info().id, state = ?state, "feed");
                self.tell(state, message.as_ref());
            }
            LiveEvent::Notice {
                native: None,
                message,
            } => {
                if inner.message == message {
                    return;
                }
                inner.message.clone_from(&message);
                let state = inner.state;
                drop(inner);
                self.tell(state, message.as_ref());
            }
            LiveEvent::Notice {
                native: Some(native),
                message,
            } => {
                self.notify(&inner, &native, message.clone());
                match message {
                    Some(message) => inner.notices.insert(native, message),
                    None => inner.notices.remove(&native),
                };
            }
        }
    }

    /// Tells everyone who looks at `native`.
    fn notify(&self, inner: &Inner, native: &str, message: Option<String>) {
        let symbol: Arc<str> = self.feed.symbol(native).into();
        let series = inner.series.iter().filter(|((n, _), _)| n == native);
        let charts = series.flat_map(|(_, s)| s.watchers.values());
        let quotes = inner.quotes.get(native).map(|q| &q.watchers);
        for client in charts.chain(quotes).flat_map(HashMap::values) {
            client.notice(&symbol, message.clone());
        }
    }

    fn is_partial(&self, native: &str, tf: Timeframe, label: i64) -> bool {
        self.provider.coverage(native, tf, label).is_partial()
    }

    fn deliver(&self, native: &str, series: &Series, updates: &[Update]) {
        for update in updates {
            let Some(watchers) = series.watchers.get(&update.tf) else {
                continue;
            };
            let partial = self.is_partial(native, update.tf, update.bar.t);
            for client in watchers.values() {
                client.bar(&series.symbol, update, partial);
            }
        }
    }

    /// Returns whether there is anything left to look after.
    fn on_tick(self: &Arc<Self>) -> bool {
        let now = now_ms();
        let instant = Instant::now();
        let mut finished = Vec::new();
        let mut inner = self.inner.lock().unwrap();
        for ((native, base), series) in &mut inner.series {
            let mut out = Vec::new();
            series.live.tick(now, &mut out);
            self.deliver(native, series, &out);
            for bar in series.live.take_finished() {
                // Bars with only part of the volume are stored later, once REST has them whole.
                if self.is_partial(native, *base, bar.t) {
                    continue;
                }
                finished.push(Chunk {
                    symbol: series.symbol.to_string(),
                    tf: *base,
                    start: bar.t,
                    stop: bar.t + base.secs(),
                    origin: None,
                    bars: vec![bar],
                });
            }
            let epoch = series.epoch;
            if series.sync_at.is_some_and(|at| at <= instant) {
                series.sync_at = None;
                series.synced_at = Some(instant);
                series.live.begin_sync();
                let len = self.sync_len(*base);
                self.spawn(native, *base, Job::Sync { len, epoch });
            } else if let Some(last_word) = series.live.due_check(now) {
                self.spawn(native, *base, Job::Check { last_word, epoch });
            }
        }
        for quote in inner.quotes.values_mut() {
            if let Some((last, open)) = quote.value
                && quote.dirty
                && now - quote.sent_at >= QUOTE_GAP_MS
            {
                quote.dirty = false;
                quote.sent_at = now;
                for client in quote.watchers.values() {
                    client.quote(&quote.symbol, last, open);
                }
            }
        }
        let count = inner.series.len() + inner.quotes.len();
        let expired = |since: Option<Instant>| since.is_some_and(|t| instant - t >= self.linger);
        inner.series.retain(|_, s| !expired(s.idle_since));
        inner.quotes.retain(|_, q| !expired(q.idle_since));
        let left = inner.series.len() + inner.quotes.len();
        if left != count {
            let Inner {
                series,
                quotes,
                notices,
                ..
            } = &mut *inner;
            notices.retain(|n, _| quotes.contains_key(n) || series.keys().any(|(s, _)| s == n));
            self.publish(&inner);
        }
        drop(inner);
        if !finished.is_empty() {
            let store = self.store.clone();
            tokio::spawn(async move {
                if let Err(e) = store.call(move |s| s.save(&finished)).await {
                    tracing::error!(error = %e, "saving closed bars failed");
                }
            });
        }
        left > 0
    }

    fn spawn(self: &Arc<Self>, native: &str, base: Timeframe, job: Job) {
        let (hub, native) = (self.clone(), native.to_owned());
        tokio::spawn(async move {
            let asked = Instant::now();
            let (len, epoch) = match job {
                Job::Sync { len, epoch } => (len, epoch),
                Job::Check { epoch, .. } => (CHECK_LEN, epoch),
            };
            let result = hub.feed.newest(&native, base, len, Some(asked)).await;
            let mut inner = hub.inner.lock().unwrap();
            let Some(series) = inner.series.get_mut(&(native.clone(), base)) else {
                return;
            };
            if series.epoch != epoch {
                return;
            }
            let mut out = Vec::new();
            match (result, job) {
                (Ok(page), Job::Sync { .. }) => {
                    series.failures = 0;
                    if std::mem::take(&mut series.announce) {
                        for (tf, watchers) in &series.watchers {
                            for client in watchers.values() {
                                client.resync(&series.symbol, *tf);
                            }
                        }
                    }
                    series.live.adopt(&page, now_ms(), &mut out);
                }
                (Ok(page), Job::Check { last_word, .. }) => {
                    series.live.check(&page, last_word, now_ms(), &mut out);
                }
                (Err(e), Job::Sync { .. }) => {
                    series.live.abort_sync();
                    series.failures += 1;
                    let wait = Duration::from_secs(1 << series.failures.min(6));
                    series.sync_at = Some(Instant::now() + wait);
                    tracing::warn!(provider = hub.info().id, symbol = native, tf = %base, error = %e, "sync failed");
                }
                (Err(e), Job::Check { .. }) => {
                    tracing::warn!(provider = hub.info().id, symbol = native, tf = %base, error = %e, "check failed");
                }
            }
            hub.deliver(&native, series, &out);
        });
    }
}

fn drop_watcher(series: &mut Series, tf: Timeframe, client: u64) {
    if let Some(watchers) = series.watchers.get_mut(&tf) {
        watchers.remove(&client);
        if watchers.is_empty() {
            series.watchers.remove(&tf);
            series.live.remove_target(tf);
        }
    }
    if series.watchers.is_empty() && series.idle_since.is_none() {
        series.idle_since = Some(Instant::now());
    }
}

fn drop_quote_watcher(quote: &mut Quote, client: u64) {
    quote.watchers.remove(&client);
    if quote.watchers.is_empty() && quote.idle_since.is_none() {
        quote.idle_since = Some(Instant::now());
    }
}
