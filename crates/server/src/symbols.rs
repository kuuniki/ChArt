//! Symbol lists and search.

use std::{
    sync::{Arc, RwLock},
    time::Duration,
};

use tokio::{sync::Mutex, time::Instant};

use crate::{
    providers::{Provider, ProviderError, SymbolInfo, plausible_native},
    store::Store,
};

const REFRESH: Duration = Duration::from_secs(12 * 3600);
const RETRY: Duration = Duration::from_secs(60);
/// A request that needs the list does not hammer an exchange that just failed.
const COOL_DOWN: Duration = Duration::from_secs(10);

const PATIENCE: Duration = Duration::from_secs(5);

pub struct Catalog {
    provider: Arc<dyn Provider>,
    store: Arc<Store>,
    list: RwLock<Arc<Vec<SymbolInfo>>>,
    refreshing: Mutex<Option<Instant>>,
}

impl Catalog {
    pub fn new(provider: Arc<dyn Provider>, store: Arc<Store>) -> Self {
        Self {
            provider,
            store,
            list: RwLock::default(),
            refreshing: Mutex::default(),
        }
    }

    pub fn list(&self) -> Arc<Vec<SymbolInfo>> {
        self.list.read().unwrap().clone()
    }

    fn key(&self) -> String {
        format!("symbols:{}", self.provider.info().id)
    }

    pub async fn keep_fresh(&self) {
        let key = self.key();
        if let Ok(Some(json)) = self.store.call(move |s| s.meta(&key)).await
            && let Ok(list) = serde_json::from_str::<Vec<SymbolInfo>>(&json)
            && self.list().is_empty()
        {
            *self.list.write().unwrap() = Arc::new(list);
        }
        let mut keys = self.provider.key_changes();
        loop {
            let wait = self.refresh().await;
            let changed = async {
                if let Some(keys) = &mut keys
                    && keys.changed().await.is_ok()
                {
                    return;
                }
                std::future::pending().await
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = changed => {}
            }
        }
    }

    /// Returns when to try again.
    async fn refresh(&self) -> Duration {
        let mut last = self.refreshing.lock().await;
        self.fetch(&mut last).await
    }

    async fn fetch(&self, last: &mut Option<Instant>) -> Duration {
        let id = self.provider.info().id;
        let result = self.provider.symbols().await;
        *last = Some(Instant::now());
        let list = match result {
            Ok(list) if !list.is_empty() => list,
            Ok(_) => return RETRY,
            // Only other keys can change this answer.
            Err(ProviderError::Denied(_)) => return REFRESH,
            Err(e) => {
                tracing::warn!(provider = id, error = %e, "symbol list failed");
                return RETRY;
            }
        };
        tracing::info!(provider = id, count = list.len(), "symbol list loaded");
        let key = self.key();
        if let Ok(json) = serde_json::to_string(&list) {
            let saved = self.store.call(move |s| s.set_meta(&key, &json)).await;
            if let Err(e) = saved {
                tracing::error!(error = %e, "saving the symbol list failed");
            }
        }
        *self.list.write().unwrap() = Arc::new(list);
        REFRESH
    }

    /// The smallest price step of a listed symbol.
    pub fn tick(&self, native: &str) -> Option<f64> {
        let listed = self.provider.listed(native);
        self.list()
            .iter()
            .find(|s| s.native() == listed)
            .map(|s| s.tick)
    }

    /// Whether `native` is listed. Without any list, every plausible name gets a chance.
    pub async fn knows(&self, native: &str) -> bool {
        if !plausible_native(native) {
            return false;
        }
        if self.list().is_empty() {
            let load = async {
                let mut last = self.refreshing.lock().await;
                if self.list().is_empty() && last.is_none_or(|at| at.elapsed() >= COOL_DOWN) {
                    self.fetch(&mut last).await;
                }
            };
            // A dead exchange must not hold up requests for the others.
            let _ = tokio::time::timeout(PATIENCE, load).await;
        }
        let (list, listed) = (self.list(), self.provider.listed(native));
        list.is_empty() || list.iter().any(|s| s.native() == listed)
    }
}

const QUOTES: [&str; 9] = [
    "USD", "USDT", "EUR", "USDC", "GBP", "BTC", "JPY", "CHF", "CAD",
];
/// Come first among equal matches, and when nothing is typed yet.
const MAJORS: [&str; 41] = [
    "BTC", "ETH", "SOL", "XRP", "ADA", "DOGE", "AVAX", "LINK", "LTC", "DOT", "SUI", "BCH", //
    "SPY", "QQQ", "AAPL", "NVDA", "MSFT", "AMZN", "GOOGL", "META", "TSLA", "AMD", "AVGO", "NFLX",
    "COIN", "MSTR", "PLTR", "JPM", "DIA", "IWM", //
    "XAU", "EUR", "GBP", "USD", "WTICO", "BCO", "XAG", "AUD", "NZD", "NATGAS", "XCU",
];

fn position(list: &[&str], item: &str) -> u32 {
    list.iter().position(|x| *x == item).unwrap_or(list.len()) as u32
}

/// Lower is better; `None` is no match.
fn score(s: &SymbolInfo, query: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(0);
    }
    let pair_starts = || {
        let rest = query.strip_prefix(s.base.as_str());
        rest.is_some_and(|rest| s.quote.starts_with(rest))
    };
    let name = s.name.to_ascii_uppercase();
    Some(if s.base == query {
        0
    } else if pair_starts() {
        1
    } else if name.replace(' ', "") == query {
        2
    } else if s.base.starts_with(query) {
        3
    } else if name.starts_with(query) {
        4
    } else if s.base.contains(query) || name.replace(' ', "").contains(query) {
        5
    } else if s.quote == query {
        6
    } else {
        return None;
    })
}

pub fn search(lists: &[Arc<Vec<SymbolInfo>>], query: &str, limit: usize) -> Vec<SymbolInfo> {
    let mut query: String = query
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    // Kraken's old name for bitcoin is still widely typed.
    if let Some(rest) = query.strip_prefix("XBT") {
        query = format!("BTC{rest}");
    }
    let mut hits: Vec<_> = lists
        .iter()
        .enumerate()
        .flat_map(|(source, list)| list.iter().map(move |s| (source, s)))
        .filter_map(|(source, s)| {
            let rank = (
                score(s, &query)?,
                position(&MAJORS, &s.base),
                position(&QUOTES, &s.quote),
                s.base.len(),
                &s.base,
                &s.quote,
                source,
            );
            Some((rank, s))
        })
        .collect();
    hits.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    hits.into_iter()
        .take(limit)
        .map(|(_, s)| s.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(provider: &str, pairs: &[(&str, &str, &str)]) -> Arc<Vec<SymbolInfo>> {
        Arc::new(
            pairs
                .iter()
                .map(|(base, quote, name)| SymbolInfo {
                    id: format!("{provider}:{base}-{quote}"),
                    provider: provider.into(),
                    base: (*base).into(),
                    quote: (*quote).into(),
                    name: (*name).into(),
                    tick: 0.01,
                    kind: "crypto".into(),
                })
                .collect(),
        )
    }

    fn ids(query: &str) -> Vec<String> {
        let lists = [
            list(
                "a",
                &[
                    ("WBTC", "USD", "Wrapped bitcoin"),
                    ("BTC", "GBP", "Bitcoin"),
                    ("BTC", "EUR", "Bitcoin"),
                    ("BTC", "USD", "Bitcoin"),
                    ("ETH", "BTC", "Ethereum"),
                    ("BCH", "USD", "Bitcoin Cash"),
                ],
            ),
            list(
                "b",
                &[("BTC", "USD", "Bitcoin"), ("BTC", "USDT", "Bitcoin")],
            ),
        ];
        search(&lists, query, 50)
            .into_iter()
            .map(|s| s.id)
            .collect()
    }

    #[test]
    fn exact_base_first_then_major_quotes() {
        assert_eq!(
            ids("btc"),
            [
                "a:BTC-USD",
                "b:BTC-USD",
                "b:BTC-USDT",
                "a:BTC-EUR",
                "a:BTC-GBP",
                "a:WBTC-USD",
                "a:ETH-BTC"
            ]
        );
    }

    #[test]
    fn pairs_names_and_old_codes() {
        assert_eq!(ids("BTC/EUR"), ["a:BTC-EUR"]);
        assert_eq!(ids("btcusdt"), ["b:BTC-USDT"]);
        assert_eq!(ids("xbtgbp"), ["a:BTC-GBP"]);
        assert_eq!(ids("ether"), ["a:ETH-BTC"]);
        assert_eq!(ids("bitcoin cash"), ["a:BCH-USD"]);
        assert!(ids("zzz").is_empty());
        assert_eq!(ids("").len(), 8);
    }
}
