//! Capital.com REST and websocket on a demo account.
//!
//! Docs: <https://open-api.capital.com/>, sections "FAQ" (limits), "Authentication" (sessions),
//! "WebSocket API" and "Markets Info > Prices".

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::json;
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, MissedTickBehavior},
};

use crate::{
    calendar::Calendar,
    clock::{self, DAY, Now},
    drive::{End, Out, Session, Wanted, drive, emit},
    market::{Coverage, History, MarketFeed, TestReport},
    mirror::{
        Backoff, Bar, LiveEvent, Provider, ProviderError, ProviderInfo, Result, State, Sub,
        SymbolInfo, Timeframe,
    },
    net::{Answer, Limiter, Socket, client, hidden, send},
    oanda::plain,
    ticks::{FOREX, Ticks, end_of, settled_before, tidy},
    vault::{Credentials, Field, Secrets},
};

pub const REST: &str = "https://demo-api-capital.backend-capital.com";
pub const WS: &str = "wss://demo-api-streaming-capital.backend-capital.com";

/// The most prices one request returns.
const MOST: i64 = 1000;
/// Sessions end after 10 idle minutes. Renew before that.
const FRESH: Duration = Duration::from_secs(9 * 60);
const PING: Duration = Duration::from_secs(60);
/// Nothing is older than this, 2005-01-01.
const DAWN: i64 = 1_104_537_600;

const NOTES: &str = "Mid prices from a Capital.com demo account. Volume is a tick count, not traded \
    amounts. Days run from 17:00 to 17:00 New York time. Capital.com has no read-only keys: this \
    key could trade on the account it belongs to, so use a demo account. For your personal use \
    under Capital.com's terms.";

const FIELDS: &[Field] = &[
    Field {
        id: "key",
        label: "API key",
        help: "Capital.com: Settings, API integrations. Two-factor login must be on. The key can trade, so use a demo account.",
        secret: true,
        required: true,
    },
    Field {
        id: "login",
        label: "Login email",
        help: "The email you sign in to Capital.com with.",
        secret: false,
        required: true,
    },
    Field {
        id: "password",
        label: "API key password",
        help: "The custom password you chose for this key, not your account password.",
        secret: true,
        required: true,
    },
];

/// Epic, base, quote, name. What the account does not offer is left out of the symbol list.
const MARKETS: [(&str, &str, &str, &str); 32] = [
    ("EURUSD", "EUR", "USD", "EUR/USD"),
    ("GBPUSD", "GBP", "USD", "GBP/USD"),
    ("USDJPY", "USD", "JPY", "USD/JPY"),
    ("USDCHF", "USD", "CHF", "USD/CHF"),
    ("USDCAD", "USD", "CAD", "USD/CAD"),
    ("AUDUSD", "AUD", "USD", "AUD/USD"),
    ("NZDUSD", "NZD", "USD", "NZD/USD"),
    ("EURGBP", "EUR", "GBP", "EUR/GBP"),
    ("EURJPY", "EUR", "JPY", "EUR/JPY"),
    ("EURCHF", "EUR", "CHF", "EUR/CHF"),
    ("EURCAD", "EUR", "CAD", "EUR/CAD"),
    ("EURAUD", "EUR", "AUD", "EUR/AUD"),
    ("EURNZD", "EUR", "NZD", "EUR/NZD"),
    ("GBPJPY", "GBP", "JPY", "GBP/JPY"),
    ("GBPCHF", "GBP", "CHF", "GBP/CHF"),
    ("GBPCAD", "GBP", "CAD", "GBP/CAD"),
    ("GBPAUD", "GBP", "AUD", "GBP/AUD"),
    ("GBPNZD", "GBP", "NZD", "GBP/NZD"),
    ("AUDJPY", "AUD", "JPY", "AUD/JPY"),
    ("AUDCAD", "AUD", "CAD", "AUD/CAD"),
    ("AUDCHF", "AUD", "CHF", "AUD/CHF"),
    ("AUDNZD", "AUD", "NZD", "AUD/NZD"),
    ("CADJPY", "CAD", "JPY", "CAD/JPY"),
    ("CADCHF", "CAD", "CHF", "CAD/CHF"),
    ("CHFJPY", "CHF", "JPY", "CHF/JPY"),
    ("NZDJPY", "NZD", "JPY", "NZD/JPY"),
    ("NZDCAD", "NZD", "CAD", "NZD/CAD"),
    ("NZDCHF", "NZD", "CHF", "NZD/CHF"),
    ("GOLD", "XAU", "USD", "Gold"),
    ("SILVER", "XAG", "USD", "Silver"),
    ("OIL_CRUDE", "WTI", "USD", "Oil (WTI)"),
    ("OIL_BRENT", "BRENT", "USD", "Oil (Brent)"),
];

pub struct Capital {
    info: ProviderInfo,
    rest: String,
    ws: String,
    vault: Arc<dyn Credentials>,
    now: Now,
    http: Client,
    limiter: Limiter,
    logins: Limiter,
    backoff: Backoff,
    login: tokio::sync::Mutex<Option<Login>>,
    /// Last REST request or ping, which is what keeps a session alive.
    used: Mutex<Instant>,
}

struct Login {
    keys: Secrets,
    tokens: Tokens,
}

#[derive(Clone, PartialEq)]
struct Tokens {
    cst: String,
    security: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Failure {
    #[serde(default)]
    error_code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Markets {
    market_details: Vec<Details>,
}

#[derive(Deserialize)]
struct Details {
    instrument: Instrument,
    snapshot: Snapshot,
}

#[derive(Deserialize)]
struct Instrument {
    epic: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    decimal_places_factor: Option<i32>,
}

#[derive(Deserialize)]
struct Prices {
    prices: Vec<Price>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Price {
    #[serde(rename = "snapshotTimeUTC")]
    time: String,
    open_price: Pair,
    high_price: Pair,
    low_price: Pair,
    close_price: Pair,
    #[serde(default)]
    last_traded_volume: f64,
}

#[derive(Deserialize)]
struct Pair {
    bid: f64,
    ask: f64,
}

impl Pair {
    fn mid(&self) -> f64 {
        // Halving can leave noise like 1.1302150000000002.
        ((self.bid + self.ask) / 2.0 * 1e8).round() / 1e8
    }
}

#[derive(Deserialize)]
struct Incoming {
    #[serde(default)]
    status: String,
    #[serde(default)]
    destination: String,
    #[serde(default)]
    payload: serde_json::Value,
}

#[derive(Deserialize)]
struct Quote {
    epic: String,
    bid: f64,
    ofr: f64,
    timestamp: i64,
}

/// What we ask for, and what the wanted bars are built from. How Capital.com aligns its own
/// 4-hour and daily prices is not documented, so those are built from hours.
fn source(tf: Timeframe) -> (Timeframe, &'static str) {
    match tf {
        Timeframe::M1 => (tf, "MINUTE"),
        Timeframe::M5 => (tf, "MINUTE_5"),
        Timeframe::M15 => (tf, "MINUTE_15"),
        Timeframe::M30 => (tf, "MINUTE_30"),
        _ => (Timeframe::H1, "HOUR"),
    }
}

fn judge(answer: Answer) -> Result<Answer> {
    if answer.status.is_success() {
        return Ok(answer);
    }
    let code = answer
        .json::<Failure>()
        .map_or_else(|_| String::new(), |f| f.error_code);
    Err(match code.as_str() {
        "error.not-found.epic" => ProviderError::UnknownSymbol,
        "error.invalid.api.key" | "error.null.api.key" => ProviderError::Denied(
            "Capital.com does not know this API key, or the key is paused or expired. Check it under Settings, API integrations in your demo account.".into(),
        ),
        "error.invalid.details" | "error.invalid.detail" => ProviderError::Denied(
            "Capital.com did not accept the login email or the API key password. The password is the custom one you chose for this key.".into(),
        ),
        _ if answer.status == StatusCode::UNAUTHORIZED => ProviderError::Denied(
            "Capital.com ended the session and did not accept a new one.".into(),
        ),
        _ => ProviderError::Unexpected(format!("status {} {code}", answer.status.as_u16())),
    })
}

fn symbols(markets: &Markets) -> Vec<SymbolInfo> {
    let offered: BTreeMap<&str, &Details> = markets
        .market_details
        .iter()
        .map(|m| (m.instrument.epic.as_str(), m))
        .collect();
    MARKETS
        .iter()
        .filter_map(|(epic, base, quote, name)| {
            let digits = offered.get(epic)?.snapshot.decimal_places_factor;
            Some(SymbolInfo {
                id: format!("capital:{epic}"),
                provider: "capital".into(),
                base: (*base).into(),
                quote: (*quote).into(),
                name: (*name).into(),
                tick: 10f64.powi(-digits.unwrap_or(5)),
                kind: if name.contains('/') { "forex" } else { "commodity" }.into(),
            })
        })
        .collect()
}

impl Capital {
    pub fn new(vault: Arc<dyn Credentials>) -> Self {
        // A session may be started 20 times in 5 minutes, so reconnecting stays slow.
        let backoff = Backoff::new(Duration::from_secs(2), Duration::from_secs(60));
        Self::with(REST.into(), WS.into(), vault, clock::system(), backoff)
    }

    /// With other addresses, another clock and other waits, for tests.
    pub fn with(
        rest: String,
        ws: String,
        vault: Arc<dyn Credentials>,
        now: Now,
        backoff: Backoff,
    ) -> Self {
        Self {
            info: ProviderInfo {
                id: "capital",
                name: "Capital.com",
                notes: NOTES,
                native: &Timeframe::NATIVE,
                page: 500,
                deep: true,
            },
            rest,
            ws,
            vault,
            now,
            http: client(false),
            // Documented: 10 per second for each endpoint; logins 1 per second, 20 in 5 minutes.
            limiter: Limiter::new(&[(8, Duration::from_secs(1))]),
            logins: Limiter::new(&[
                (1, Duration::from_millis(1100)),
                (18, Duration::from_secs(300)),
            ]),
            backoff,
            login: tokio::sync::Mutex::default(),
            used: Mutex::new(Instant::now()),
        }
    }

    fn keys(&self) -> Result<Secrets> {
        match self.vault.get("capital") {
            Ok(Some(keys)) => Ok(keys),
            Ok(None) => Err(ProviderError::Denied(
                "Add your Capital.com keys in Settings to use this source.".into(),
            )),
            Err(e) => Err(ProviderError::Denied(e.to_string())),
        }
    }

    /// The shared session, started or renewed when needed. `stale` are tokens that just failed.
    async fn tokens(&self, keys: &Secrets, stale: Option<&Tokens>) -> Result<Tokens> {
        let mut login = self.login.lock().await;
        if let Some(l) = &*login
            && l.keys == *keys
            && stale != Some(&l.tokens)
            && self.used.lock().unwrap().elapsed() < FRESH
        {
            return Ok(l.tokens.clone());
        }
        *login = None;
        let request = self
            .http
            .post(format!("{}/api/v1/session", self.rest))
            .header("X-CAP-API-KEY", hidden(keys.get("key").unwrap_or_default())?)
            .json(&json!({
                "identifier": keys.get("login"),
                "password": keys.get("password"),
                "encryptedPassword": false,
            }));
        let answer = judge(send(&self.logins, request).await?)?;
        let header = |name: &str| {
            let value = answer.headers.get(name).and_then(|v| v.to_str().ok());
            value
                .map(str::to_owned)
                .ok_or_else(|| ProviderError::Unexpected("no session tokens".into()))
        };
        let tokens = Tokens {
            cst: header("CST")?,
            security: header("X-SECURITY-TOKEN")?,
        };
        self.touch();
        *login = Some(Login {
            keys: keys.clone(),
            tokens: tokens.clone(),
        });
        Ok(tokens)
    }

    fn touch(&self) {
        *self.used.lock().unwrap() = Instant::now();
    }

    async fn get(&self, keys: &Secrets, path: &str, query: &[(&str, &str)]) -> Result<Answer> {
        let mut tokens = self.tokens(keys, None).await?;
        for renewed in [false, true] {
            let request = self
                .http
                .get(format!("{}/api/v1{path}", self.rest))
                .query(query)
                .header("CST", hidden(&tokens.cst)?)
                .header("X-SECURITY-TOKEN", hidden(&tokens.security)?);
            let answer = send(&self.limiter, request).await?;
            if answer.status == StatusCode::UNAUTHORIZED && !renewed {
                tokens = self.tokens(keys, Some(&tokens)).await?;
                continue;
            }
            self.touch();
            return judge(answer);
        }
        unreachable!("the second round always returns")
    }

    async fn markets(&self, keys: &Secrets) -> Result<Vec<SymbolInfo>> {
        let epics: Vec<&str> = MARKETS.iter().map(|m| m.0).collect();
        let query = [("epics", epics.join(","))];
        let query = [(query[0].0, query[0].1.as_str())];
        let answer = self.get(keys, "/markets", &query).await?;
        Ok(symbols(&answer.json()?))
    }

    /// Prices with `from <= t < to`. The range must not hold more than 1000 of them.
    async fn window(
        &self,
        keys: &Secrets,
        native: &str,
        resolution: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Bar>> {
        let (start, stop) = (clock::iso_plain(from), clock::iso_plain(to - 1));
        let query = [
            ("resolution", resolution),
            ("max", "1000"),
            ("from", start.as_str()),
            ("to", stop.as_str()),
        ];
        let answer = match self.get(keys, &format!("/prices/{native}"), &query).await {
            Ok(answer) => answer,
            // The documented 404 is an unknown epic. Others mean there is nothing in the range.
            Err(ProviderError::Unexpected(why)) if why.contains("not-found") => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };
        let list: Prices = answer.json()?;
        let mut bars = Vec::with_capacity(list.prices.len());
        for p in list.prices {
            let t = clock::parse_ms(&p.time)
                .ok_or_else(|| ProviderError::Unexpected("bad price time".into()))?
                / 1000;
            if (from..to).contains(&t) {
                bars.push(Bar::new(
                    t,
                    p.open_price.mid(),
                    p.high_price.mid(),
                    p.low_price.mid(),
                    p.close_price.mid(),
                    p.last_traded_volume,
                ));
            }
        }
        Ok(bars)
    }

    /// The end of the newest day with prices before `end`, to jump over long silences.
    async fn last_active(&self, keys: &Secrets, native: &str, mut end: i64) -> Result<Option<i64>> {
        while end > DAWN {
            let start = end - MOST * DAY;
            let days = self.window(keys, native, "DAY", start, end).await?;
            if let Some(last) = days.iter().map(|b| b.t).max() {
                return Ok(Some(last + DAY));
            }
            end = start;
        }
        Ok(None)
    }
}

#[async_trait]
impl Provider for Capital {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        self.markets(&self.keys()?).await
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        plain(native)?;
        if tf == Timeframe::W1 {
            return Err(ProviderError::Unexpected(
                "weekly bars come from daily ones".into(),
            ));
        }
        let keys = self.keys()?;
        let (base, resolution) = source(tf);
        let step = base.secs();
        let mut end = end_of(tf, before, &self.now);
        let mut raw: Vec<Bar> = Vec::new();
        let mut exhausted = false;
        // When the bars are built from smaller ones, the oldest may be cut off.
        let need = limit + usize::from(base != tf);
        let mut silent = 0;
        loop {
            let done = tidy(base, tf, raw.clone()).len();
            if done >= need || end <= DAWN {
                exhausted = end <= DAWN;
                break;
            }
            let per_bar = tf.secs().min(DAY) / step;
            let ask = ((need - done) as i64 * per_bar + 1).min(MOST);
            let start = (end - ask * step).div_euclid(step) * step;
            if !FOREX.overlaps(start, end) {
                end = start;
                continue;
            }
            let mut page = self.window(&keys, native, resolution, start, end).await?;
            end = start;
            if page.is_empty() {
                silent += 1;
                if silent < 3 {
                    continue;
                }
                match self.last_active(&keys, native, end).await? {
                    Some(active) if active < end => end = active,
                    Some(_) => {}
                    None => {
                        exhausted = true;
                        break;
                    }
                }
                silent = 0;
                continue;
            }
            silent = 0;
            page.append(&mut raw);
            raw = page;
        }
        let mut bars = tidy(base, tf, raw);
        if base != tf && !exhausted && !bars.is_empty() {
            bars.remove(0);
        }
        Ok(bars[bars.len().saturating_sub(limit)..].to_vec())
    }

    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        let backoff = self.backoff.clone();
        let vault = &*self.vault;
        drive("capital", "Capital.com", self, vault, FIELDS, backoff, wanted, out).await;
    }
}

#[async_trait]
impl MarketFeed for Capital {
    fn calendar(&self, _native: &str) -> Calendar {
        FOREX
    }

    fn settled_before(&self, _native: &str, tf: Timeframe) -> i64 {
        settled_before(&self.now, tf)
    }

    async fn history_tagged(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<History> {
        let bars = self.history(native, tf, before, limit).await?;
        Ok(History::new(bars.into_iter().map(|b| (b, Coverage::Ticks))))
    }

    fn fields(&self) -> &'static [Field] {
        FIELDS
    }

    async fn test(&self, keys: Option<&Secrets>) -> TestReport {
        let result = async {
            let keys = match keys {
                Some(keys) => keys.clone(),
                None => self.keys()?,
            };
            keys.check(FIELDS).map_err(ProviderError::Denied)?;
            let count = self.markets(&keys).await?.len();
            Ok(if count == 0 {
                TestReport::bad(
                    "Capital.com accepted the key, but this account offers no currencies, gold or oil.",
                )
            } else {
                TestReport::good(format!(
                    "Connected to Capital.com. {count} instruments are available."
                ))
            })
        };
        result
            .await
            .unwrap_or_else(|e: ProviderError| TestReport::from_error("Capital.com", &e))
    }
}

#[async_trait]
impl Session for Capital {
    async fn session(&self, keys: &Secrets, wanted: &mut Wanted, out: &Out) -> End {
        self.stream(keys, wanted, out).await.unwrap_or_else(|end| end)
    }
}

impl Capital {
    async fn stream(
        &self,
        keys: &Secrets,
        wanted: &mut Wanted,
        out: &Out,
    ) -> std::result::Result<End, End> {
        let tokens = self.tokens(keys, None).await.map_err(|e| match e {
            ProviderError::Denied(why) => End::Refused(why),
            e => End::Lost(e.to_string()),
        })?;
        let mut socket = Socket::connect(&format!("{}/connect", self.ws))
            .await
            .map_err(End::Lost)?;
        let mut number = 0;
        let mut message = |destination: &str, epics: Option<&[String]>| {
            number += 1;
            let mut message = json!({
                "destination": destination,
                "correlationId": number.to_string(),
                "cst": tokens.cst,
                "securityToken": tokens.security,
            });
            if let Some(epics) = epics {
                message["payload"] = json!({ "epics": epics });
            }
            message
        };
        let mut ping = tokio::time::interval_at(Instant::now() + PING, PING);
        ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut ticks = Ticks::new(self, self.now.clone());
        emit(out, LiveEvent::Status { state: State::Live }).await?;
        let mut update = true;
        loop {
            if update {
                update = false;
                let change = ticks.update(wanted, out).await?;
                if ticks.is_idle() {
                    socket.close().await;
                    return Ok(End::Idle);
                }
                for (destination, epics) in [
                    ("marketData.unsubscribe", &change.remove),
                    ("marketData.subscribe", &change.add),
                ] {
                    if !epics.is_empty() {
                        let message = message(destination, Some(epics));
                        socket.send(&message).await.map_err(End::Lost)?;
                    }
                }
            }
            let text = tokio::select! {
                changed = wanted.changed() => {
                    changed.map_err(|_| End::Stop)?;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    update = true;
                    continue;
                }
                _ = ping.tick() => {
                    // Keeps both the connection and the session alive.
                    socket.send(&message("ping", None)).await.map_err(End::Lost)?;
                    continue;
                }
                text = socket.recv() => match text {
                    Ok(text) => text,
                    Err(e) => {
                        if e.contains("1008") {
                            self.forget(&tokens).await;
                        }
                        return Err(End::Lost(e));
                    }
                },
                done = ticks.housekeeping(out) => {
                    done?;
                    continue;
                }
            };
            let Ok(incoming) = serde_json::from_str::<Incoming>(&text) else {
                continue;
            };
            if incoming.status != "OK" {
                let code = incoming.payload["errorCode"].as_str().unwrap_or_default();
                if code.contains("session") || code.contains("security") {
                    self.forget(&tokens).await;
                }
                return Err(End::Lost(format!("{} failed: {code}", incoming.destination)));
            }
            match incoming.destination.as_str() {
                "quote" => {
                    if let Ok(q) = serde_json::from_value::<Quote>(incoming.payload) {
                        let price = Pair { bid: q.bid, ask: q.ofr }.mid();
                        ticks.price(&q.epic, q.timestamp, price, true, out).await?;
                    }
                }
                "ping" => self.touch(),
                "marketData.subscribe" => {
                    let results = incoming.payload["subscriptions"].as_object();
                    for (epic, result) in results.into_iter().flatten() {
                        if result == "PROCESSED" {
                            ticks.started(epic, out).await?;
                        } else {
                            ticks.refuse(epic, out).await?;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Drops a session that the server has ended.
    async fn forget(&self, tokens: &Tokens) {
        let mut login = self.login.lock().await;
        if login.as_ref().is_some_and(|l| l.tokens == *tokens) {
            *login = None;
        }
    }
}
