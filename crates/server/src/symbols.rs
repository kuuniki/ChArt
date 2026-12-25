//! Symbol lists and search.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, RwLock},
    time::Duration,
};

use tokio::{sync::Mutex, time::Instant};

use crate::{
    providers::{Hours, Provider, ProviderError, SymbolInfo, plausible_native},
    store::Store,
};

const REFRESH: Duration = Duration::from_secs(12 * 3600);
const RETRY: Duration = Duration::from_secs(60);
/// A list that came without its volumes is asked for again sooner.
const BARE: Duration = Duration::from_secs(600);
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
        let mut list = match result {
            Ok(list) if !list.is_empty() => list,
            Ok(_) => return RETRY,
            // Only other keys can change this answer.
            Err(ProviderError::Denied(_)) => return REFRESH,
            Err(e) => {
                tracing::warn!(provider = id, error = %e, "symbol list failed");
                return RETRY;
            }
        };
        // The volumes are a request of their own, which can fail alone. Until it works again,
        // what was known of them is better than nothing.
        let bare = self.provider.tells_volume() && list.iter().all(|s| s.volume.is_none());
        if bare {
            let held = self.list();
            let known: HashMap<&str, f64> = held
                .iter()
                .filter_map(|s| Some((s.id.as_str(), s.volume?)))
                .collect();
            for s in &mut list {
                s.volume = known.get(s.id.as_str()).copied();
            }
        }
        tracing::info!(provider = id, count = list.len(), "symbol list loaded");
        let key = self.key();
        if let Ok(json) = serde_json::to_string(&list) {
            let saved = self.store.call(move |s| s.set_meta(&key, &json)).await;
            if let Err(e) = saved {
                tracing::error!(error = %e, "saving the symbol list failed");
            }
        }
        *self.list.write().unwrap() = Arc::new(list);
        if bare { BARE } else { REFRESH }
    }

    /// What the list says about a symbol.
    pub fn about(&self, native: &str) -> Option<SymbolInfo> {
        let listed = self.provider.listed(native);
        let list = self.list();
        list.iter().find(|s| s.native() == listed).cloned()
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

/// The shares among the majors. A share can have the letters of a coin, and the other way round.
const SHARES: [&str; 18] = [
    "SPY", "QQQ", "AAPL", "NVDA", "MSFT", "AMZN", "GOOGL", "META", "TSLA", "AMD", "AVGO", "NFLX",
    "COIN", "MSTR", "PLTR", "JPM", "DIA", "IWM",
];

fn position(list: &[&str], item: &str) -> u32 {
    list.iter().position(|x| *x == item).unwrap_or(list.len()) as u32
}

fn is_share(kind: &str) -> bool {
    matches!(kind, "stock" | "etf" | "index")
}

/// Where a symbol stands among the majors of its own sort.
fn major(s: &SymbolInfo) -> u32 {
    if SHARES.contains(&s.base.as_str()) == is_share(&s.kind) {
        position(&MAJORS, &s.base)
    } else {
        MAJORS.len() as u32
    }
}

/// What each tab of the search holds. It goes by what a symbol is, not by the hours of its
/// source: a contract on a share belongs with the shares, though it trades day and night.
fn in_tab(tab: Option<Hours>, s: &SymbolInfo) -> bool {
    match tab {
        None => true,
        Some(Hours::Always) => s.kind == "crypto",
        Some(Hours::UsStocks) => is_share(&s.kind),
        Some(Hours::Forex) => matches!(&*s.kind, "forex" | "commodity"),
    }
}

/// Another market trades "far more" from this many times the volume on.
const BUSIER: f64 = 20.0;

/// Quotes whose markets can stand in for one another: any dollar for any dollar.
fn family(quote: &str) -> &str {
    match quote {
        "USD" | "USDT" | "USDC" => "USD",
        other => other,
    }
}

/// What a base stands for. The same letters can be a coin, a share and a metal: Seagate's STX is
/// no market of the coin STX.
fn sort_of(kind: &str) -> u8 {
    match kind {
        _ if is_share(kind) => 1,
        "commodity" => 2,
        _ => 0,
    }
}

/// The market with the most known volume for each base and family of quotes; the first of equals.
type Busiest<'a> = HashMap<(&'a str, u8, &'a str), (&'a SymbolInfo, f64)>;

fn busiest(lists: &[Arc<Vec<SymbolInfo>>], tab: Option<Hours>) -> Busiest<'_> {
    let mut out = Busiest::new();
    let all = lists.iter().flat_map(|list| list.iter());
    for s in all.filter(|s| in_tab(tab, s)) {
        let Some(volume) = s.volume else { continue };
        let best = out
            .entry((s.base.as_str(), sort_of(&s.kind), family(&s.quote)))
            .or_insert((s, volume));
        if volume > best.1 {
            *best = (s, volume);
        }
    }
    out
}

/// The market to offer instead of `s`.
fn busier<'a>(table: &Busiest<'a>, s: &'a SymbolInfo) -> Option<&'a SymbolInfo> {
    let volume = s.volume?;
    let (best, most) = *table.get(&(s.base.as_str(), sort_of(&s.kind), family(&s.quote)))?;
    (!std::ptr::eq(best, s) && most > 0.0 && most >= BUSIER * volume).then_some(best)
}

/// Where a market stands among those of its base: by quote, then by source. The last number is
/// its place in all the lists, which keeps the order of a source when nothing is typed.
type Seat<'a> = (u32, &'a str, usize, usize);

/// Every symbol with its seat. The markets of one base whose volume is known swap seats among
/// themselves: the most traded takes the best one. A market with no volume keeps its seat, so a
/// list without volumes keeps its order, and a share does not end up behind a coin that has
/// its letters. So does a market paid for in money that is not in `QUOTES`: an exchange's own
/// new coin, traded without fees for a while, would come before the dollar.
fn seated(lists: &[Arc<Vec<SymbolInfo>>], tab: Option<Hours>) -> Vec<(Seat<'_>, &SymbolInfo)> {
    let mut bases: BTreeMap<(&str, u8), Vec<(Seat<'_>, &SymbolInfo)>> = BTreeMap::new();
    let mut at = 0;
    for (source, list) in lists.iter().enumerate() {
        for s in list.iter().filter(|s| in_tab(tab, s)) {
            let seat = (position(&QUOTES, &s.quote), s.quote.as_str(), source, at);
            let base = (s.base.as_str(), sort_of(&s.kind));
            bases.entry(base).or_default().push((seat, s));
            at += 1;
        }
    }
    let mut out = Vec::new();
    for mut markets in bases.into_values() {
        markets.sort_by(|a, b| a.0.cmp(&b.0));
        let mut known: Vec<usize> = (0..markets.len())
            .filter(|i| markets[*i].1.volume.is_some() && (markets[*i].0.0 as usize) < QUOTES.len())
            .collect();
        let seats: Vec<_> = known.iter().map(|i| markets[*i].0).collect();
        // Equal volumes keep the order of the seats.
        known.sort_by(|a, b| {
            let (a, b) = (markets[*a].1.volume, markets[*b].1.volume);
            b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal)
        });
        for (seat, i) in seats.into_iter().zip(known) {
            markets[i].0 = seat;
        }
        out.extend(markets);
    }
    out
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
    let joined = name.replace(' ', "");
    let words = || name.split(|c: char| !c.is_ascii_alphanumeric());
    Some(if s.base == query {
        0
    } else if pair_starts() {
        1
    } else if joined == query {
        2
    } else if s.base.starts_with(query) {
        3
    // A whole word beats the start of one: "nasdaq" means the index before a fund named after it.
    } else if words().any(|w| w == query) {
        4
    } else if joined.starts_with(query) || words().any(|w| w.starts_with(query)) {
        5
    } else if s.base.contains(query) || joined.contains(query) {
        6
    } else if s.quote == query {
        7
    } else {
        return None;
    })
}

/// The best matches in one tab of the search, or in all of them.
pub fn search(
    lists: &[Arc<Vec<SymbolInfo>>],
    query: &str,
    tab: Option<Hours>,
    limit: usize,
) -> Vec<SymbolInfo> {
    let mut query: String = query
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    // Kraken's old name for bitcoin is still widely typed.
    if let Some(rest) = query.strip_prefix("XBT") {
        query = format!("BTC{rest}");
    }
    let typed = !query.is_empty();
    let mut hits: Vec<_> = seated(lists, tab)
        .into_iter()
        .filter_map(|((quote, name, source, at), s)| {
            // With nothing typed a list stays in the order its source gave it, the busiest
            // first where it says. A short name says nothing then.
            let by_name = typed.then_some((s.base.len(), &s.base, name, source));
            let rank = (score(s, &query)?, major(s), quote, by_name, at);
            Some((rank, s))
        })
        .collect();
    hits.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let table = busiest(lists, tab);
    // What was typed may be a quiet market, so its busy sibling is shown too, even unasked.
    let offer = hits.first().and_then(|(rank, first)| {
        let other = busier(&table, first)?;
        let shown = hits.iter().take(limit);
        if shown.into_iter().any(|(_, s)| std::ptr::eq(*s, other)) {
            return None;
        }
        let run = hits
            .iter()
            .take_while(|(r, s)| r.0 == rank.0 && s.base == first.base)
            .count();
        Some((run, other))
    });
    let mut found: Vec<&SymbolInfo> = hits.into_iter().map(|(_, s)| s).collect();
    if let Some((at, other)) = offer {
        found.insert(at, other);
    }
    found
        .into_iter()
        .take(limit)
        .map(|s| SymbolInfo {
            busier: busier(&table, s).map(|other| other.id.clone()),
            ..s.clone()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ProviderInfo;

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
                    volume: None,
                    busier: None,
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
        search(&lists, query, None, 50)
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

    /// `list` with what traded in the last day.
    fn traded(provider: &str, rows: &[(&str, &str, Option<f64>)]) -> Arc<Vec<SymbolInfo>> {
        let pairs: Vec<_> = rows
            .iter()
            .map(|(base, quote, _)| (*base, *quote, ""))
            .collect();
        let mut out = list(provider, &pairs);
        for (s, row) in Arc::make_mut(&mut out).iter_mut().zip(rows) {
            s.volume = row.2;
        }
        out
    }

    /// Ids and what each one points to.
    fn found(
        lists: &[Arc<Vec<SymbolInfo>>],
        query: &str,
        limit: usize,
    ) -> Vec<(String, Option<String>)> {
        search(lists, query, None, limit)
            .into_iter()
            .map(|s| (s.id, s.busier))
            .collect()
    }

    fn hit(id: &str, busier: Option<&str>) -> (String, Option<String>) {
        (id.into(), busier.map(str::to_owned))
    }

    /// Answers with one list after the other.
    struct Lists {
        info: ProviderInfo,
        answers: std::sync::Mutex<Vec<Arc<Vec<SymbolInfo>>>>,
    }

    #[async_trait::async_trait]
    impl Provider for Lists {
        fn info(&self) -> &ProviderInfo {
            &self.info
        }
        async fn symbols(&self) -> crate::providers::Result<Vec<SymbolInfo>> {
            Ok(self.answers.lock().unwrap().remove(0).to_vec())
        }
        fn tells_volume(&self) -> bool {
            true
        }
        async fn history(
            &self,
            _: &str,
            _: wickit_core::Timeframe,
            _: Option<i64>,
            _: usize,
        ) -> crate::providers::Result<Vec<wickit_core::Bar>> {
            Ok(Vec::new())
        }
        async fn run(
            &self,
            _: tokio::sync::watch::Receiver<std::collections::BTreeSet<crate::providers::Sub>>,
            _: tokio::sync::mpsc::Sender<crate::providers::LiveEvent>,
        ) {
        }
    }

    #[tokio::test]
    async fn a_list_without_its_volumes_keeps_the_old_ones_and_is_asked_for_again_soon() {
        let full = traded("a", &[("ETH", "USD", Some(7.0)), ("ETH", "EUR", Some(2.0))]);
        let bare = traded("a", &[("ETH", "USD", None), ("SOL", "USD", None)]);
        let provider = Arc::new(Lists {
            info: ProviderInfo {
                id: "a",
                name: "A",
                notes: "",
                native: &[],
                page: 1,
                deep: true,
                hours: crate::providers::Hours::Always,
                volume: crate::providers::Volume::Exchange,
            },
            answers: vec![bare.clone(), full.clone(), bare].into(),
        });
        let catalog = Catalog::new(provider, Arc::new(Store::in_memory().unwrap()));
        let volumes = |catalog: &Catalog| -> Vec<_> {
            let list = catalog.list();
            list.iter().map(|s| (s.id.clone(), s.volume)).collect()
        };
        let pair = |id: &str, volume| (id.to_owned(), volume);

        assert_eq!(catalog.refresh().await, BARE, "nothing known yet");
        assert_eq!(
            volumes(&catalog),
            [pair("a:ETH-USD", None), pair("a:SOL-USD", None)]
        );
        assert_eq!(catalog.refresh().await, REFRESH);
        assert_eq!(
            volumes(&catalog),
            [pair("a:ETH-USD", Some(7.0)), pair("a:ETH-EUR", Some(2.0))]
        );
        assert_eq!(catalog.refresh().await, BARE);
        assert_eq!(
            volumes(&catalog),
            [pair("a:ETH-USD", Some(7.0)), pair("a:SOL-USD", None)]
        );
    }

    #[test]
    fn without_volumes_the_order_stays_by_quote() {
        let lists = [
            list("a", &[("BBB", "EUR", ""), ("AAA", "USDT", "")]),
            list("b", &[("AAA", "USD", ""), ("AAA", "USDT", "")]),
        ];
        let ids: Vec<_> = found(&lists, "", 50).into_iter().map(|h| h.0).collect();
        assert_eq!(ids, ["b:AAA-USD", "a:AAA-USDT", "b:AAA-USDT", "a:BBB-EUR"]);
    }

    #[test]
    fn the_most_traded_market_of_a_base_comes_first() {
        let lists = [
            traded(
                "a",
                &[
                    ("ETH", "USD", Some(10.0)),
                    ("ETH", "EUR", Some(30.0)),
                    ("ETH", "GBP", None),
                ],
            ),
            traded("b", &[("ETH", "USD", Some(20.0))]),
        ];
        let ids: Vec<_> = found(&lists, "eth", 50).into_iter().map(|h| h.0).collect();
        assert_eq!(ids, ["a:ETH-EUR", "b:ETH-USD", "a:ETH-USD", "a:ETH-GBP"]);
    }

    #[test]
    fn money_that_few_know_stays_behind_however_much_it_trades() {
        let lists = [
            traded(
                "a",
                &[
                    ("BTC", "U", Some(53.0)),
                    ("BTC", "USDT", Some(30.0)),
                    ("BTC", "TRY", Some(0.3)),
                ],
            ),
            traded("b", &[("BTC", "USD", Some(9.0))]),
        ];
        let ids: Vec<_> = found(&lists, "btc", 50).into_iter().map(|h| h.0).collect();
        assert_eq!(ids, ["a:BTC-USDT", "b:BTC-USD", "a:BTC-TRY", "a:BTC-U"]);
    }

    #[test]
    fn twenty_times_the_volume_is_busier() {
        let at = |volume| {
            let lists = [traded(
                "a",
                &[("ETH", "USDT", Some(10.0)), ("ETH", "USD", Some(volume))],
            )];
            found(&lists, "eth", 50)
        };
        assert_eq!(
            at(200.0),
            [hit("a:ETH-USD", None), hit("a:ETH-USDT", Some("a:ETH-USD"))]
        );
        assert_eq!(at(199.0), [hit("a:ETH-USD", None), hit("a:ETH-USDT", None)]);
    }

    #[test]
    fn busier_stays_within_the_quote_family() {
        let lists = [
            traded(
                "a",
                &[
                    ("ETH", "USD", Some(100_000.0)),
                    ("ETH", "BTC", Some(1.0)),
                    ("ETH", "EUR", Some(5.0)),
                ],
            ),
            traded("b", &[("ETH", "EUR", Some(100.0))]),
        ];
        assert_eq!(
            found(&lists, "eth", 50),
            [
                hit("a:ETH-USD", None),
                hit("b:ETH-EUR", None),
                hit("a:ETH-EUR", Some("b:ETH-EUR")),
                hit("a:ETH-BTC", None),
            ]
        );
    }

    #[test]
    fn unknown_volume_keeps_its_place_and_points_nowhere() {
        let lists = [traded(
            "a",
            &[("ETH", "USD", None), ("ETH", "USDT", Some(5.0))],
        )];
        assert_eq!(
            found(&lists, "eth", 50),
            [hit("a:ETH-USD", None), hit("a:ETH-USDT", None)]
        );
        // A share with the letters of a coin is not a quiet market of that coin.
        let lists = [
            traded("shares", &[("T", "USD", None)]),
            traded(
                "coins",
                &[("T", "USD", Some(5.0)), ("T", "EUR", Some(50.0))],
            ),
        ];
        let ids: Vec<_> = found(&lists, "t", 50).into_iter().map(|h| h.0).collect();
        assert_eq!(ids, ["shares:T-USD", "coins:T-EUR", "coins:T-USD"]);
    }

    fn quiet_usdt() -> [Arc<Vec<SymbolInfo>>; 2] {
        [
            traded(
                "a",
                &[("ETH", "USDT", Some(3.0)), ("ETH", "USD", Some(110_000.0))],
            ),
            traded("b", &[("ETH", "USDT", Some(2.0))]),
        ]
    }

    #[test]
    fn a_quiet_market_brings_the_busy_one_along() {
        assert_eq!(
            found(&quiet_usdt(), "ethusdt", 50),
            [
                hit("a:ETH-USDT", Some("a:ETH-USD")),
                hit("b:ETH-USDT", Some("a:ETH-USD")),
                hit("a:ETH-USD", None),
            ]
        );
    }

    #[test]
    fn the_offered_market_respects_the_limit() {
        let lists = quiet_usdt();
        assert_eq!(
            found(&lists, "ethusdt", 2),
            [
                hit("a:ETH-USDT", Some("a:ETH-USD")),
                hit("b:ETH-USDT", Some("a:ETH-USD")),
            ]
        );
        assert_eq!(found(&lists, "ethusdt", 3).len(), 3);
        assert!(found(&lists, "ethusdt", 0).is_empty());
    }

    #[test]
    fn unknown_volume_and_busier_are_left_out_of_the_answer() {
        let plain = list("a", &[("ETH", "USD", "Ethereum")]);
        let json = serde_json::to_value(&search(&[plain], "eth", None, 1)[0]).unwrap();
        let fields = json.as_object().unwrap();
        assert!(!fields.contains_key("volume") && !fields.contains_key("busier"));

        let json = serde_json::to_value(&search(&quiet_usdt(), "ethusdt", None, 1)[0]).unwrap();
        assert_eq!(
            (&json["volume"], &json["busier"]),
            (&serde_json::json!(3.0), &serde_json::json!("a:ETH-USD"))
        );
    }

    fn kinds(provider: &str, rows: &[(&str, &str, &str)]) -> Arc<Vec<SymbolInfo>> {
        let pairs: Vec<_> = rows.iter().map(|(b, n, _)| (*b, "USD", *n)).collect();
        let mut out = list(provider, &pairs);
        for (s, row) in Arc::make_mut(&mut out).iter_mut().zip(rows) {
            s.kind = row.2.into();
        }
        out
    }

    fn bases(lists: &[Arc<Vec<SymbolInfo>>], query: &str, tab: Option<Hours>) -> Vec<String> {
        let found = search(lists, query, tab, 10);
        found.into_iter().map(|s| s.base).collect()
    }

    #[test]
    fn tabs_hold_a_market_by_what_it_is_not_by_the_hours_of_its_source() {
        let lists = [
            kinds("a", &[("BTC", "", "crypto"), ("EUR", "", "forex")]),
            kinds(
                "b",
                &[
                    ("TSLA", "", "stock"),
                    ("SPY", "", "etf"),
                    ("SP500", "", "index"),
                    ("GOLD", "", "commodity"),
                    ("JPY", "", "forex"),
                ],
            ),
        ];
        let tab = |hours| {
            let mut got = bases(&lists, "", Some(hours));
            got.sort_unstable();
            got
        };
        assert_eq!(tab(Hours::Always), ["BTC"]);
        assert_eq!(tab(Hours::UsStocks), ["SP500", "SPY", "TSLA"]);
        assert_eq!(tab(Hours::Forex), ["EUR", "GOLD", "JPY"]);
        assert_eq!(bases(&lists, "", None).len(), 7);
    }

    fn contracts() -> Arc<Vec<SymbolInfo>> {
        kinds(
            "hyperliquid",
            &[
                ("TQQQ", "Stock contract · nasdaq100, etf", "stock"),
                ("STX", "Stock contract · seagate, hdd", "stock"),
                ("XYZ100", "Index contract · nasdaq, qqq", "index"),
                ("U", "Stock contract · unity, gaming", "stock"),
                ("TSLA", "Stock contract · tesla, ev", "stock"),
            ],
        )
    }

    #[test]
    fn a_contract_is_found_by_its_words_a_whole_one_before_the_start_of_one() {
        let lists = [contracts()];
        let found = |q| bases(&lists, q, None);
        assert_eq!(found("tesla"), ["TSLA"]);
        assert_eq!(found("nasdaq"), ["XYZ100", "TQQQ"]);
        assert_eq!(found("nas"), ["TQQQ", "XYZ100"]);
        assert_eq!(found("index contract"), ["XYZ100"]);
    }

    #[test]
    fn with_nothing_typed_a_list_stays_as_its_source_gave_it() {
        // Not the shortest name first. The well-known share leads, as the well-known coins do.
        let lists = [contracts()];
        assert_eq!(
            bases(&lists, "", None),
            ["TSLA", "TQQQ", "STX", "XYZ100", "U"]
        );
        let coins = kinds(
            "a",
            &[
                ("STX", "Stacks", "crypto"),
                ("ZZZ", "ZZZ", "crypto"),
                ("SOL", "Solana", "crypto"),
            ],
        );
        let ids: Vec<_> = search(&[contracts(), coins], "", None, 4)
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(
            ids,
            [
                "a:SOL-USD",
                "hyperliquid:TSLA-USD",
                "hyperliquid:TQQQ-USD",
                "hyperliquid:STX-USD"
            ]
        );
    }

    #[test]
    fn a_share_is_no_quiet_market_of_the_coin_with_its_letters() {
        let mut shares = kinds("hyperliquid", &[("STX", "Stock contract", "stock")]);
        let mut coins = kinds("a", &[("STX", "Stacks", "crypto")]);
        Arc::make_mut(&mut shares)[0].volume = Some(1.0);
        Arc::make_mut(&mut coins)[0].volume = Some(1_000_000.0);
        let found = search(&[shares, coins], "stx", None, 10);
        assert!(found.iter().all(|s| s.busier.is_none()));
        // And the coin does not take the seat of the share.
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["hyperliquid:STX-USD", "a:STX-USD"]);
    }

    #[test]
    fn a_share_with_the_letters_of_a_coin_is_not_ranked_as_the_coin() {
        let lists = [
            kinds("shares", &[("SOL", "", "stock"), ("AAPL", "", "stock")]),
            kinds("coins", &[("AAPL", "", "crypto"), ("BTC", "", "crypto")]),
        ];
        let ids: Vec<_> = search(&lists, "", None, 10)
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(
            ids,
            [
                "coins:BTC-USD",
                "shares:AAPL-USD",
                "shares:SOL-USD",
                "coins:AAPL-USD"
            ]
        );
    }
}
