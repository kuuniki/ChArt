use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::Duration,
};

use async_trait::async_trait;
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use wickit_core::{Bar, Timeframe, date};

use super::{
    Backoff, LiveEvent, Provider, ProviderInfo, Result, State, Sub, SymbolInfo, amount,
    http::{Http, Verdict},
    kind_of,
    limiter::Limiter,
    names::name_of,
    positive,
    socket::{End, Socket, keep_connected},
    soon,
};
use crate::clock;

pub const REST: &str = "https://api.exchange.coinbase.com";
pub const WS: &str = "wss://ws-feed.exchange.coinbase.com";

const PAGE: usize = 300;
const DAY: i64 = 86_400;
/// 2015-01-01, months before the first Coinbase Exchange candle.
const DAWN: i64 = 1_420_070_400;

pub struct Coinbase {
    info: ProviderInfo,
    rest: String,
    ws: String,
    http: Http,
    backoff: Backoff,
}

#[derive(Deserialize)]
struct Product {
    id: String,
    base_currency: String,
    quote_currency: String,
    quote_increment: String,
    status: String,
    #[serde(default)]
    trading_disabled: bool,
}

/// One product's entry in `/products/stats`.
#[derive(Deserialize)]
struct Stats {
    stats_24hour: Option<Day>,
}

#[derive(Deserialize)]
struct Day {
    volume: Option<String>,
}

/// `[time, low, high, open, close, volume]`
#[derive(Deserialize)]
struct Candle(i64, f64, f64, f64, f64, f64);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Incoming {
    Match {
        product_id: String,
        time: String,
        price: String,
        size: String,
        trade_id: u64,
    },
    Ticker {
        product_id: String,
        price: String,
        open_24h: String,
    },
    Subscriptions {
        channels: Vec<Channel>,
    },
    Error {
        #[serde(default)]
        message: String,
        #[serde(default)]
        reason: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Channel {
    name: String,
    #[serde(default)]
    product_ids: Vec<String>,
}

fn candles(rows: Vec<Candle>) -> Vec<Bar> {
    let mut bars: Vec<Bar> = rows
        .into_iter()
        .map(|Candle(t, l, h, o, c, v)| Bar::new(t, o, h, l, c, v))
        .filter(Bar::is_sane)
        .collect();
    bars.sort_unstable_by_key(|b| b.t);
    bars.dedup_by_key(|b| b.t);
    bars
}

/// Base units traded in the last 24 hours, by product.
fn volumes(stats: HashMap<String, Stats>) -> HashMap<String, f64> {
    stats
        .into_iter()
        .filter_map(|(id, s)| Some((id, amount(&s.stats_24hour?.volume?)?)))
        .collect()
}

fn products(rows: Vec<Product>, volumes: &HashMap<String, f64>) -> Vec<SymbolInfo> {
    rows.into_iter()
        .filter(|p| p.status == "online" && !p.trading_disabled)
        .map(|p| SymbolInfo {
            id: format!("coinbase:{}", p.id),
            provider: "coinbase".into(),
            name: name_of(&p.base_currency),
            kind: kind_of(&p.base_currency, &p.quote_currency).into(),
            tick: p.quote_increment.parse().unwrap_or(0.01),
            volume: volumes.get(&p.id).copied(),
            busier: None,
            base: p.base_currency,
            quote: p.quote_currency,
        })
        .collect()
}

impl Coinbase {
    pub fn new(rest: String, ws: String, backoff: Backoff) -> Self {
        Self {
            info: ProviderInfo {
                hours: super::Hours::Always,
                volume: super::Volume::Exchange,
                id: "coinbase",
                name: "Coinbase",
                notes: "Live trades and full history. Prices are from Coinbase Exchange only.",
                native: &[
                    Timeframe::M1,
                    Timeframe::M5,
                    Timeframe::M15,
                    Timeframe::H1,
                    Timeframe::D1,
                ],
                page: PAGE,
                deep: true,
            },
            rest,
            ws,
            // The public limit is 10 requests per second.
            http: Http::new(Limiter::new(Duration::from_millis(140), 6)),
            backoff,
        }
    }

    /// Bars with `start <= t < end`; at most 300 intervals.
    async fn window(&self, native: &str, tf: Timeframe, start: i64, end: i64) -> Result<Vec<Bar>> {
        let url = format!("{}/products/{native}/candles", self.rest);
        let size = tf.secs().to_string();
        let query = [
            ("granularity", size.as_str()),
            ("start", &date::iso(start)),
            // Both ends are inclusive.
            ("end", &date::iso(end - tf.secs())),
        ];
        let mut bars = self
            .http
            .get(&url, &query, |rows: Vec<Candle>| {
                Verdict::Done(candles(rows))
            })
            .await?;
        bars.retain(|b| (start..end).contains(&b.t));
        Ok(bars)
    }

    /// The end of the newest day with trades before `end`, to jump over long silences.
    async fn last_active(&self, native: &str, mut end: i64) -> Result<Option<i64>> {
        end = Timeframe::D1.ceil(end);
        while end > DAWN {
            let start = end - PAGE as i64 * DAY;
            let days = self.window(native, Timeframe::D1, start, end).await?;
            if let Some(last) = days.last() {
                return Ok(Some(last.t + DAY));
            }
            end = start;
        }
        Ok(None)
    }
}

#[async_trait]
impl Provider for Coinbase {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn tells_volume(&self) -> bool {
        true
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        let list = format!("{}/products", self.rest);
        let stats = format!("{}/products/stats", self.rest);
        let (rows, stats) = tokio::join!(
            self.http.get(&list, &[], Verdict::Done),
            soon(
                self.http
                    .get(&stats, &[], |stats| Verdict::Done(volumes(stats)))
            ),
        );
        // The list is worth having without volumes.
        let volumes = stats.unwrap_or_else(|e| {
            tracing::warn!(provider = "coinbase", error = %e, "24-hour volumes failed");
            HashMap::new()
        });
        Ok(products(rows?, &volumes))
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        let step = tf.secs();
        let newest = tf.next_bucket(clock::now());
        let mut end = before.map_or(newest, |b| tf.ceil(b).min(newest));
        let mut chunks: Vec<Vec<Bar>> = Vec::new();
        let mut count = 0;
        while count < limit && end > DAWN {
            let missing = limit - count;
            let windows: Vec<(i64, i64)> = (0..missing.div_ceil(PAGE) as i64)
                .map(|i| {
                    let stop = end - i * PAGE as i64 * step;
                    let size = (missing - i as usize * PAGE).min(PAGE);
                    (stop - size as i64 * step, stop)
                })
                .filter(|(_, stop)| *stop > DAWN)
                .collect();
            let oldest = windows.last().map_or(DAWN, |w| w.0);
            let batch: Vec<Vec<Bar>> = stream::iter(windows)
                .map(|(start, stop)| self.window(native, tf, start, stop))
                .buffered(4)
                .try_collect()
                .await?;
            let got: usize = batch.iter().map(Vec::len).sum();
            count += got;
            chunks.extend(batch);
            end = oldest;
            if got == 0 && end > DAWN {
                match self.last_active(native, end).await? {
                    Some(active) => end = end.min(tf.ceil(active)),
                    None => break,
                }
            }
        }
        let bars: Vec<Bar> = chunks.into_iter().rev().flatten().collect();
        let cut = bars.len().saturating_sub(limit);
        Ok(bars[cut..].to_vec())
    }

    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        keep_connected(
            "coinbase",
            &self.ws,
            self.backoff.clone(),
            wanted,
            out,
            session,
        )
        .await;
    }
}

/// Products per channel.
type Channels = BTreeMap<&'static str, BTreeSet<String>>;

/// Quotes come from `ticker`, one message per match. `ticker_batch` only reports every 5 seconds.
fn channels(wanted: &BTreeSet<Sub>, refused: &BTreeSet<String>) -> Channels {
    let mut out = Channels::new();
    for sub in wanted.iter().filter(|s| !refused.contains(&s.native)) {
        let names: &[&str] = if sub.tf.is_some() {
            &["matches", "heartbeat", "ticker"]
        } else {
            &["ticker"]
        };
        for name in names {
            out.entry(name).or_default().insert(sub.native.clone());
        }
    }
    out
}

/// What is in `a` but not in `b`.
fn minus(a: &Channels, b: &Channels) -> Channels {
    a.iter()
        .filter_map(|(name, products)| {
            let rest: BTreeSet<String> = match b.get(name) {
                Some(other) => products.difference(other).cloned().collect(),
                None => products.clone(),
            };
            (!rest.is_empty()).then_some((*name, rest))
        })
        .collect()
}

fn request(kind: &str, channels: &Channels) -> Value {
    let list: Vec<Value> = channels
        .iter()
        .map(|(name, products)| json!({"name": name, "product_ids": products}))
        .collect();
    json!({"type": kind, "channels": list})
}

async fn session(
    mut socket: Socket,
    mut wanted: watch::Receiver<BTreeSet<Sub>>,
    out: mpsc::Sender<LiveEvent>,
) -> End {
    let mut asked = Channels::new();
    let mut refused = BTreeSet::new();
    let mut confirmed = BTreeSet::new();
    let mut live = false;
    let mut update = true;
    loop {
        if update {
            update = false;
            let now = wanted.borrow_and_update().clone();
            let next = channels(&now, &refused);
            if now.is_empty() {
                socket.close().await;
                return End::Idle;
            }
            let (add, remove) = (minus(&next, &asked), minus(&asked, &next));
            for (kind, change) in [("unsubscribe", remove), ("subscribe", add)] {
                if !change.is_empty()
                    && let Err(e) = socket.send(&request(kind, &change)).await
                {
                    return End::Lost(e);
                }
            }
            asked = next;
        }
        let text = tokio::select! {
            changed = wanted.changed() => {
                if changed.is_err() {
                    socket.close().await;
                    return End::Stop;
                }
                // Opening a layout changes many charts at once; one message is enough.
                tokio::time::sleep(Duration::from_millis(50)).await;
                update = true;
                continue;
            }
            text = socket.recv() => match text {
                Ok(text) => text,
                Err(e) => return End::Lost(e),
            },
        };
        let incoming: Incoming = match serde_json::from_str(&text) {
            Ok(m) => m,
            Err(e) => {
                tracing::debug!(provider = "coinbase", error = %e, "message skipped");
                continue;
            }
        };
        let mut events = Vec::new();
        match incoming {
            Incoming::Subscriptions { channels } => {
                if !live {
                    live = true;
                    events.push(LiveEvent::Status { state: State::Live });
                }
                let now: BTreeSet<String> = channels
                    .into_iter()
                    .filter(|c| c.name == "matches")
                    .flat_map(|c| c.product_ids)
                    .collect();
                events.extend(
                    now.difference(&confirmed)
                        .map(|native| LiveEvent::Subscribed {
                            native: native.clone(),
                            tf: None,
                        }),
                );
                confirmed = now;
            }
            Incoming::Error { message, reason } => {
                // One bad product rejects the whole request, so drop it and ask again.
                let culprits: Vec<String> = asked
                    .values()
                    .flatten()
                    .filter(|p| {
                        reason
                            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                            .any(|word| word == p.as_str())
                    })
                    .cloned()
                    .collect();
                tracing::warn!(provider = "coinbase", message, reason, "request refused");
                if culprits.is_empty() {
                    return End::Lost(format!("{message}: {reason}"));
                }
                refused.extend(culprits);
                asked = Channels::new();
                update = true;
            }
            other => events.extend(translate(other)),
        }
        for event in events {
            if out.send(event).await.is_err() {
                return End::Stop;
            }
        }
    }
}

fn translate(message: Incoming) -> Option<LiveEvent> {
    match message {
        Incoming::Match {
            product_id,
            time,
            price,
            size,
            trade_id,
        } => Some(LiveEvent::Trade {
            native: product_id,
            time: date::parse_ms(&time)?,
            price: positive(&price)?,
            size: positive(&size)?,
            id: trade_id,
        }),
        Incoming::Ticker {
            product_id,
            price,
            open_24h,
        } => Some(LiveEvent::Quote {
            native: product_id,
            last: positive(&price)?,
            open24h: positive(&open_24h)?,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Option<LiveEvent> {
        translate(serde_json::from_str(json).unwrap())
    }

    #[test]
    fn candles_come_newest_first_with_low_before_high() {
        let rows = serde_json::from_str(
            "[[1704070800,42500.01,42840,42503.5,42776.1,381.5522],
              [1704067200,42261.02,42554.57,42288.58,42503.5,379.19725348]]",
        )
        .unwrap();
        assert_eq!(
            candles(rows),
            [
                Bar::new(
                    1704067200,
                    42288.58,
                    42554.57,
                    42261.02,
                    42503.5,
                    379.19725348
                ),
                Bar::new(1704070800, 42503.5, 42840.0, 42500.01, 42776.1, 381.5522),
            ]
        );
    }

    #[test]
    fn products_skip_what_cannot_trade() {
        let rows = serde_json::from_str(
            r#"[{"id":"BTC-USD","base_currency":"BTC","quote_currency":"USD","quote_increment":"0.01",
                 "base_increment":"0.00000001","display_name":"BTC-USD","min_market_funds":"1",
                 "margin_enabled":false,"post_only":false,"limit_only":false,"cancel_only":false,
                 "status":"online","status_message":"","trading_disabled":false,
                 "fx_stablecoin":false,"max_slippage_percentage":"0.02000000","auction_mode":false,
                 "high_bid_limit_percentage":""},
                {"id":"XYZ-USD","base_currency":"XYZ","quote_currency":"USD","quote_increment":"0.001",
                 "status":"delisted","trading_disabled":true}]"#,
        )
        .unwrap();
        let stats = serde_json::from_str(
            r#"{"BTC-USD":{"stats_30day":{"volume":"9"},"stats_24hour":{"open":"1","volume":"184876.95873021"}},
                "XYZ-USD":{"stats_24hour":{"volume":"-1"}},
                "NEW-USD":{"stats_30day":{"volume":"9"}}}"#,
        )
        .unwrap();
        let volumes = volumes(stats);
        assert_eq!(volumes.len(), 1, "no day or no sense means unknown");
        let list = products(rows, &volumes);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "coinbase:BTC-USD");
        assert_eq!((list[0].name.as_str(), list[0].tick), ("Bitcoin", 0.01));
        assert_eq!(list[0].volume, Some(184876.95873021));
    }

    #[test]
    fn match_and_ticker_messages() {
        assert_eq!(
            parse(
                r#"{"type":"match","trade_id":865127782,"maker_order_id":"5f4bb11b-f065-4025-ad53-2091b10ad2cf",
                "taker_order_id":"66715b57-0167-4ae9-8b2b-75a064a923f4","side":"buy","size":"0.00006",
                "price":"67890.12","product_id":"BTC-USD","sequence":77088692343,"time":"2024-10-30T12:00:01.223456Z"}"#
            ),
            Some(LiveEvent::Trade {
                native: "BTC-USD".into(),
                time: 1_730_289_601_223,
                price: 67890.12,
                size: 0.00006,
                id: 865_127_782,
            })
        );
        let quote = Some(LiveEvent::Quote {
            native: "ETH-USD".into(),
            last: 1285.22,
            open24h: 1310.79,
        });
        let ticker = r#"{"type":"ticker","sequence":37475248783,"product_id":"ETH-USD","price":"1285.22",
            "open_24h":"1310.79","volume_24h":"245532.79269678","low_24h":"1280.52","high_24h":"1313.8",
            "volume_30d":"9788783.60117027","best_bid":"1285.04","best_bid_size":"0.46688654",
            "best_ask":"1285.27","best_ask_size":"1.56637040","side":"buy",
            "time":"2022-10-19T23:28:22.061769Z","trade_id":370843401,"last_size":"11.4396987"}"#;
        assert_eq!(parse(ticker), quote);
        assert_eq!(
            parse(
                r#"{"type":"heartbeat","sequence":90,"last_trade_id":20,"product_id":"BTC-USD","time":"x"}"#
            ),
            None
        );
        // The last trade before we subscribed is already in REST.
        assert_eq!(
            parse(r#"{"type":"last_match","trade_id":1,"product_id":"BTC-USD"}"#),
            None
        );
        assert_eq!(
            parse(
                r#"{"type":"match","trade_id":1,"product_id":"A-B","time":"2024-10-30T12:00:01Z","price":"NaN","size":"1"}"#
            ),
            None
        );
    }

    #[test]
    fn subscriptions_are_diffed() {
        let sub = |native: &str, tf| Sub {
            native: native.into(),
            tf,
        };
        let none = BTreeSet::new();
        let a = channels(
            &[sub("BTC-USD", Some(Timeframe::H1)), sub("ETH-USD", None)].into(),
            &none,
        );
        let b = channels(
            &[sub("BTC-USD", None), sub("SOL-USD", Some(Timeframe::M1))].into(),
            &none,
        );
        assert_eq!(a["ticker"].len(), 2);
        assert_eq!(a["matches"], ["BTC-USD".to_owned()].into());
        let add = request("subscribe", &minus(&b, &a));
        assert_eq!(
            add.to_string(),
            r#"{"channels":[{"name":"heartbeat","product_ids":["SOL-USD"]},{"name":"matches","product_ids":["SOL-USD"]},{"name":"ticker","product_ids":["SOL-USD"]}],"type":"subscribe"}"#
        );
        let remove = minus(&a, &b);
        assert_eq!(remove["matches"], ["BTC-USD".to_owned()].into());
        assert_eq!(remove["ticker"], ["ETH-USD".to_owned()].into());
        assert!(minus(&a, &a).is_empty());
    }
}
