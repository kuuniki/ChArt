//! Answers "give me bars" from the store first and the provider second, without hiding gaps.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::time::Instant;
use wickit_core::{Bar, Calendar, Timeframe, date};

use crate::{
    clock,
    providers::{Provider, ProviderError},
    store::{Chunk, Store},
};

/// Several charts opening at once share one request for the newest bars.
const SHARE: Duration = Duration::from_secs(2);
const MIN_NEWEST: usize = 10;

#[derive(Debug)]
pub enum HistoryError {
    Provider(ProviderError),
    Store(rusqlite::Error),
    /// This provider cannot build the timeframe.
    Timeframe,
}

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Provider(e) => e.fmt(f),
            Self::Store(e) => write!(f, "database: {e}"),
            Self::Timeframe => f.write_str("timeframe not available"),
        }
    }
}

impl From<ProviderError> for HistoryError {
    fn from(e: ProviderError) -> Self {
        Self::Provider(e)
    }
}

impl From<rusqlite::Error> for HistoryError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(e)
    }
}

type Result<T> = std::result::Result<T, HistoryError>;

struct Newest {
    asked_at: Instant,
    limit: usize,
    bars: Arc<Vec<Bar>>,
}

#[derive(Default)]
struct Cell {
    newest: tokio::sync::Mutex<Option<Newest>>,
    /// Identical scroll-back requests wait for each other and then hit the store.
    older: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub bars: Vec<Bar>,
    pub more: bool,
    /// Volume is incomplete from this bar on.
    pub partial_from: Option<i64>,
}

pub struct Feed {
    provider: Arc<dyn Provider>,
    store: Arc<Store>,
    cells: Mutex<HashMap<(String, Timeframe), Arc<Cell>>>,
    /// The New York date on which each stock was last checked for share splits.
    checked: tokio::sync::Mutex<HashMap<String, i64>>,
}

impl Feed {
    pub fn new(provider: Arc<dyn Provider>, store: Arc<Store>) -> Self {
        Self {
            provider,
            store,
            cells: Mutex::default(),
            checked: tokio::sync::Mutex::default(),
        }
    }

    pub fn symbol(&self, native: &str) -> String {
        format!("{}:{native}", self.provider.info().id)
    }

    fn cell(&self, native: &str, tf: Timeframe) -> Arc<Cell> {
        let mut cells = self.cells.lock().unwrap();
        cells.retain(|_, cell| {
            Arc::strong_count(cell) > 1
                || cell
                    .newest
                    .try_lock()
                    .is_ok_and(|n| n.as_ref().is_some_and(|n| n.asked_at.elapsed() < SHARE))
        });
        cells.entry((native.to_owned(), tf)).or_default().clone()
    }

    /// The newest native bars straight from the provider. An answer is shared when it was asked
    /// for after `not_before`.
    pub async fn newest(
        &self,
        native: &str,
        tf: Timeframe,
        limit: usize,
        not_before: Option<Instant>,
    ) -> Result<Arc<Vec<Bar>>> {
        let info = self.provider.info();
        let limit = if info.deep {
            limit.max(MIN_NEWEST)
        } else {
            info.page
        };
        let cell = self.cell(native, tf);
        let mut newest = cell.newest.lock().await;
        if let Some(n) = &*newest
            && n.limit >= limit
            && n.asked_at.elapsed() < SHARE
            && not_before.is_none_or(|t| n.asked_at >= t)
        {
            return Ok(n.bars.clone());
        }
        let asked_at = Instant::now();
        let settled = self.provider.settled_before(native, tf);
        let bars = Arc::new(self.provider.history(native, tf, None, limit).await?);
        if let (Some(first), Some(last)) = (bars.first(), bars.last()) {
            // REST can trail the clock, so only what it has shown counts as covered.
            let stop = settled.min(last.t + tf.secs());
            let origin = (info.deep && bars.len() < limit).then_some(first.t);
            let chunk = Chunk {
                symbol: self.symbol(native),
                tf,
                start: first.t,
                stop,
                origin,
                bars: bars.iter().filter(|b| b.t < stop).copied().collect(),
            };
            self.store.call(move |s| s.save(&[chunk])).await?;
        }
        *newest = Some(Newest {
            asked_at,
            limit,
            bars: bars.clone(),
        });
        Ok(bars)
    }

    /// Up to `limit` bars of `tf` with open time < `before`. `live` supplies the trusted live tail
    /// of the native series and is only asked for when the newest bars are wanted.
    pub async fn candles(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
        live: impl Fn(Timeframe) -> Vec<Bar>,
    ) -> Result<Page> {
        let info = self.provider.info();
        let base = tf.base(info.native).ok_or(HistoryError::Timeframe)?;
        let symbol = self.symbol(native);
        let calendar = self.provider.calendar(native);
        if matches!(calendar, Calendar::UsStocks { .. }) {
            self.check_splits(native).await;
        }
        let factor = (tf.secs() / base.secs()) as usize;
        // One extra bucket, because the oldest one may turn out partial.
        let need = (limit + 1) * factor;
        let now_bucket = calendar.bucket(base, clock::now());
        let older_end = before
            .map(|b| calendar.ceil(tf, b))
            .filter(|end| *end <= now_bucket);

        let (s, tf_) = (symbol.clone(), base);
        let (stop, origin) = self
            .store
            .call(move |db| Ok((db.newest_stop(&s, tf_)?, db.origin(&s, tf_)?)))
            .await?;

        // Newest chunk first.
        let mut chunks: Vec<Vec<Bar>> = Vec::new();
        let mut count = 0;
        // Nothing older to be had upstream.
        let mut dry = false;
        let mut origin = origin;
        let mut cursor;

        if let Some(end) = older_end {
            cursor = end;
        } else {
            let missing = stop.map_or(need, |stop| {
                ((now_bucket - stop) / base.secs()).max(0) as usize + 2
            });
            let want = missing.min(need);
            let asked = if info.deep {
                want.max(MIN_NEWEST)
            } else {
                info.page
            };
            let page = self.newest(native, base, want, None).await?;
            dry = page.len() < asked;
            cursor = page.first().map_or(now_bucket + base.secs(), |b| b.t);
            if dry && info.deep {
                origin = Some(cursor);
            }
            let bars = overlay(page.to_vec(), &live(base));
            count += bars.len();
            chunks.push(bars);
        }

        let cell = self.cell(native, base);
        let _turn = cell.older.lock().await;
        let mut exhausted = false;
        while count < need {
            if origin.is_some_and(|o| cursor <= o) {
                exhausted = true;
                break;
            }
            let (s, at, want) = (symbol.clone(), cursor, need - count);
            let stored = self
                .store
                .call(move |db| db.read_back(&s, base, at, want))
                .await?;
            if let Some(segment) = stored {
                let full = segment.bars.len() == want;
                cursor = match segment.bars.first() {
                    Some(first) if full => first.t,
                    _ => segment.start,
                };
                count += segment.bars.len();
                chunks.push(segment.bars);
                continue;
            }
            if dry {
                exhausted = true;
                break;
            }
            let want = want.next_multiple_of(info.page);
            let page = match self
                .provider
                .history(native, base, Some(cursor), want)
                .await
            {
                Ok(page) => page,
                // What we have is complete as far as it goes; the client can ask again.
                Err(e) if count > 0 => {
                    tracing::warn!(provider = info.id, symbol = native, error = %e, "older bars failed");
                    break;
                }
                Err(e) => return Err(e.into()),
            };
            dry = page.len() < want;
            let start = page.first().map_or(cursor, |b| b.t);
            if dry && info.deep {
                origin = Some(start);
            }
            let chunk = Chunk {
                symbol: symbol.clone(),
                tf: base,
                start,
                stop: cursor,
                origin: (dry && info.deep).then_some(start),
                bars: page.clone(),
            };
            self.store.call(move |db| db.save(&[chunk])).await?;
            cursor = start;
            count += page.len();
            chunks.push(page);
        }

        let bars: Vec<Bar> = chunks.into_iter().rev().flatten().collect();
        let mut out = calendar.aggregate(base, tf, &bars);
        // The oldest bucket is whole when coverage reaches its start or the market began in it.
        let whole = |first: &Bar| cursor <= first.t || (exhausted && info.deep);
        if out.first().is_some_and(|first| !whole(first)) {
            out.remove(0);
        }
        if let Some(before) = before {
            out.truncate(out.partition_point(|b| b.t < before));
        }
        let cut = out.len().saturating_sub(limit);
        out.drain(..cut);
        let partial = |bar: &&Bar| self.provider.coverage(native, tf, bar.t).is_partial();
        let partial_from = out.iter().rev().take_while(partial).last().map(|b| b.t);
        Ok(Page {
            bars: out,
            more: cut > 0 || !exhausted,
            partial_from,
        })
    }

    /// Stored prices from before a share split are in old shares, so they are loaded again.
    async fn check_splits(&self, native: &str) {
        let symbol = self.symbol(native);
        let today = date::ny(clock::now()).0;
        // Held on purpose: charts of the same stock wait instead of reading the old prices.
        let mut checked = self.checked.lock().await;
        if checked.get(native) == Some(&today) {
            return;
        }
        let key = format!("splits:{symbol}");
        let result = async {
            let k = key.clone();
            let since = self.store.call(move |s| s.meta(&k)).await?;
            let split = match since.and_then(|s| s.parse().ok()) {
                Some(since) => self.provider.split_since(native, since).await?,
                None => None,
            };
            self.store
                .call(move |s| {
                    if split.is_some() {
                        s.forget(&symbol)?;
                    }
                    s.set_meta(&key, &(today * date::DAY).to_string())
                })
                .await?;
            Ok::<_, HistoryError>(split.is_some())
        };
        match result.await {
            Ok(split) => {
                checked.insert(native.to_owned(), today);
                if split {
                    tracing::info!(symbol = native, "share split, loading the history again");
                }
            }
            Err(HistoryError::Provider(ProviderError::Denied(_))) => {}
            Err(e) => tracing::warn!(symbol = native, error = %e, "share splits not checked"),
        }
    }
}

/// Lays the live tail over REST bars. For the same bar, the copy with more volume saw more trades.
fn overlay(mut bars: Vec<Bar>, live: &[Bar]) -> Vec<Bar> {
    for bar in live {
        match bars.last().map(|b| b.t) {
            Some(last) if bar.t > last => bars.push(*bar),
            None => bars.push(*bar),
            Some(_) => {
                if let Ok(i) = bars.binary_search_by_key(&bar.t, |b| b.t)
                    && bar.v >= bars[i].v
                {
                    bars[i] = *bar;
                }
            }
        }
    }
    bars
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use async_trait::async_trait;
    use tokio::sync::{mpsc, watch};

    use super::*;
    use crate::providers::{LiveEvent, ProviderInfo, Sub, SymbolInfo};

    const NATIVE: &[Timeframe] = &[Timeframe::H1, Timeframe::D1];

    /// Has every bar from `first` on, or only the newest `reach` ones.
    struct Fake {
        info: ProviderInfo,
        first: i64,
        reach: usize,
        calls: AtomicUsize,
        broken: AtomicBool,
    }

    impl Fake {
        fn feed(deep: bool, first: i64, reach: usize) -> (Arc<Self>, Feed) {
            let fake = Arc::new(Self {
                info: ProviderInfo {
                    hours: crate::providers::Hours::Always,
                    volume: crate::providers::Volume::Exchange,
                    id: "fake",
                    name: "Fake",
                    notes: "",
                    native: NATIVE,
                    page: 50,
                    deep,
                },
                first,
                reach,
                calls: AtomicUsize::new(0),
                broken: AtomicBool::new(false),
            });
            let store = Arc::new(Store::in_memory().unwrap());
            (fake.clone(), Feed::new(fake, store))
        }

        fn calls(&self) -> usize {
            self.calls.swap(0, Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl Provider for Fake {
        fn info(&self) -> &ProviderInfo {
            &self.info
        }
        async fn symbols(&self) -> crate::providers::Result<Vec<SymbolInfo>> {
            Ok(vec![])
        }
        async fn history(
            &self,
            _: &str,
            tf: Timeframe,
            before: Option<i64>,
            limit: usize,
        ) -> crate::providers::Result<Vec<Bar>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.broken.load(Ordering::SeqCst) {
                return Err(ProviderError::Unreachable("test".into()));
            }
            let end = tf.next_bucket(clock::now());
            let reach = end - self.reach as i64 * tf.secs();
            let stop = before.unwrap_or(end).min(end);
            let start = (stop - limit as i64 * tf.secs())
                .max(tf.ceil(self.first))
                .max(reach);
            Ok((start..stop)
                .step_by(tf.secs() as usize)
                .map(|t| Bar::from_trade(t, 1.0 + (t / 3600 % 100) as f64, 1.0))
                .collect())
        }
        async fn run(&self, _: watch::Receiver<BTreeSet<Sub>>, _: mpsc::Sender<LiveEvent>) {}
    }

    fn hours_ago(n: i64) -> i64 {
        Timeframe::H1.bucket(clock::now()) - n * 3600
    }

    async fn get(feed: &Feed, tf: Timeframe, before: Option<i64>, limit: usize) -> Page {
        feed.candles("X", tf, before, limit, |_| Vec::new())
            .await
            .unwrap()
    }

    fn steps_ok(bars: &[Bar], step: i64) -> bool {
        bars.windows(2).all(|w| w[1].t - w[0].t == step)
    }

    #[tokio::test]
    async fn pages_to_the_very_start_then_says_so() {
        let (_, feed) = Fake::feed(true, hours_ago(330), usize::MAX >> 20);
        let mut before = None;
        let mut total = 0;
        loop {
            let page = get(&feed, Timeframe::H1, before, 100).await;
            assert!(steps_ok(&page.bars, 3600));
            total += page.bars.len();
            before = page.bars.first().map(|b| b.t);
            if !page.more {
                break;
            }
            assert_eq!(page.bars.len(), 100);
        }
        assert_eq!(total, 331);
    }

    #[tokio::test]
    async fn stored_bars_are_not_fetched_again() {
        let (fake, feed) = Fake::feed(true, 0, usize::MAX >> 20);
        let first = get(&feed, Timeframe::H1, None, 200).await;
        assert!(fake.calls() > 0);
        let end = first.bars[150].t;
        let again = get(&feed, Timeframe::H1, Some(end), 100).await;
        assert_eq!(again.bars, first.bars[50..150]);
        assert_eq!(fake.calls(), 0);
    }

    #[tokio::test]
    async fn shallow_provider_stops_at_a_gap() {
        let (_, feed) = Fake::feed(false, 0, 50);
        // Old bars from an earlier run, with a hole before the 50 the exchange still has.
        let old = Chunk {
            symbol: "fake:X".into(),
            tf: Timeframe::H1,
            start: hours_ago(100),
            stop: hours_ago(70),
            origin: None,
            bars: (70..100)
                .map(|n| Bar::from_trade(hours_ago(n + 1), 1.0, 1.0))
                .collect(),
        };
        feed.store.save(&[old]).unwrap();
        let page = get(&feed, Timeframe::H1, None, 200).await;
        assert_eq!(page.bars.len(), 50);
        assert!(steps_ok(&page.bars, 3600) && !page.more);
    }

    #[tokio::test]
    async fn shallow_provider_continues_into_adjoining_stored_bars() {
        let (_, feed) = Fake::feed(false, 0, 50);
        let old = Chunk {
            symbol: "fake:X".into(),
            tf: Timeframe::H1,
            start: hours_ago(80),
            stop: hours_ago(40),
            origin: None,
            bars: (40..80)
                .rev()
                .map(|n| Bar::from_trade(hours_ago(n + 1), 1.0, 1.0))
                .collect(),
        };
        feed.store.save(&[old]).unwrap();
        let page = get(&feed, Timeframe::H1, None, 200).await;
        assert_eq!(page.bars.len(), 81);
        assert!(steps_ok(&page.bars, 3600) && !page.more);
    }

    #[tokio::test]
    async fn partial_oldest_bucket_is_dropped_unless_the_market_began_there() {
        let listed = Timeframe::H4.bucket(hours_ago(60)) + 2 * 3600;
        let (_, deep) = Fake::feed(true, listed, usize::MAX >> 20);
        let page = get(&deep, Timeframe::H4, None, 100).await;
        assert_eq!((page.bars[0].t, page.bars[0].v), (listed - 7200, 2.0));
        assert!(!page.more);

        let (_, shallow) = Fake::feed(false, listed, 50);
        let page = get(&shallow, Timeframe::H4, None, 100).await;
        let last = page.bars.len() - 1;
        assert!(page.bars[..last].iter().all(|b| b.v == 4.0));
        assert!(!page.more);
    }

    #[tokio::test]
    async fn an_upstream_failure_is_an_error_or_a_short_page_with_more() {
        let (fake, feed) = Fake::feed(true, 0, usize::MAX >> 20);
        get(&feed, Timeframe::H1, None, 100).await;
        fake.broken.store(true, Ordering::SeqCst);
        let edge = feed
            .store
            .read_back("fake:X", Timeframe::H1, hours_ago(5), 1);
        let start = edge.unwrap().unwrap().start;
        let page = get(&feed, Timeframe::H1, Some(start + 36_000), 50).await;
        assert_eq!((page.bars.len(), page.more), (10, true));
        let none = feed
            .candles("X", Timeframe::H1, Some(start), 50, |_| Vec::new())
            .await;
        assert!(none.is_err());
    }

    #[tokio::test]
    async fn live_tail_wins_over_a_lagging_page() {
        let (_, feed) = Fake::feed(true, 0, usize::MAX >> 20);
        let forming = Bar::from_trade(hours_ago(0), 500.0, 9.0);
        let page = feed
            .candles("X", Timeframe::H1, None, 5, |_| vec![forming])
            .await
            .unwrap();
        assert_eq!(page.bars.last(), Some(&forming));
        assert_eq!(page.bars.len(), 5);
    }

    #[tokio::test]
    async fn simultaneous_requests_share_one_call() {
        let (fake, feed) = Fake::feed(true, 0, usize::MAX >> 20);
        let a = get(&feed, Timeframe::H1, None, 20);
        let b = get(&feed, Timeframe::H1, None, 20);
        let (a, b) = tokio::join!(a, b);
        assert_eq!(a, b);
        assert_eq!(fake.calls(), 1);
    }
}
