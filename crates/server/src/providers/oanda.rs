//! OANDA v20 REST and price stream on a practice account.
//!
//! Docs: <https://developer.oanda.com/rest-live-v20/development-guide/> (limits),
//! `/pricing-ep/` (stream and candles), `/instrument-df/` (alignment, `complete`).

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use reqwest::{StatusCode, header::AUTHORIZATION};
use serde::Deserialize;
use tokio::sync::{mpsc, watch};

use wickit_core::{Bar, Calendar, Timeframe, date};

use super::{
    Backoff, Hours, LiveEvent, NATIVE, Provider, ProviderError, ProviderInfo, Result, State, Sub,
    SymbolInfo, TestReport, Volume,
    drive::{End, Out, Session, Wanted, drive, emit},
    forex::{FOREX, Ticks, end_of, settled_before, tidy},
    http::{Answer, Http, hidden, reason},
    limiter::Limiter,
    plain,
};
use crate::{
    clock,
    vault::{Credentials, Field, KeyForm, Secrets},
};

pub const REST: &str = "https://api-fxpractice.oanda.com";
pub const STREAM: &str = "https://stream-fxpractice.oanda.com";

/// The most candles one request may ask for.
const MOST: usize = 5000;

const NOTES: &str = "Mid prices from an OANDA practice account. Volume counts price changes (ticks), \
    not traded amounts. Days run from 17:00 to 17:00 New York time. For your personal use: OANDA's \
    API licence, accepted when you create the token, applies.";

const FIELDS: &[Field] = &[
    Field {
        id: "token",
        label: "Personal access token",
        help: "It can also place practice trades, so keep it private.",
        secret: true,
        required: true,
    },
    Field {
        id: "account",
        label: "Account ID",
        help: "Leave empty to use the first account.",
        secret: false,
        required: false,
    },
];

const MONEY: [(&str, &str); 8] = [
    ("USD", "US dollar"),
    ("EUR", "Euro"),
    ("GBP", "British pound"),
    ("JPY", "Japanese yen"),
    ("CHF", "Swiss franc"),
    ("CAD", "Canadian dollar"),
    ("AUD", "Australian dollar"),
    ("NZD", "New Zealand dollar"),
];
const COMMODITIES: [(&str, &str); 4] = [
    ("XAU", "Gold"),
    ("XAG", "Silver"),
    ("WTICO", "Oil (WTI)"),
    ("BCO", "Oil (Brent)"),
];

pub struct Oanda {
    info: ProviderInfo,
    rest: String,
    stream: String,
    vault: Arc<dyn Credentials>,
    http: Http,
    connects: Limiter,
    backoff: Backoff,
    /// First account of the token it was found with.
    account: Mutex<Option<(Secrets, String)>>,
}

#[derive(Deserialize)]
struct Accounts {
    accounts: Vec<Account>,
}

#[derive(Deserialize)]
struct Account {
    id: String,
}

#[derive(Deserialize)]
struct Instruments {
    instruments: Vec<Instrument>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Instrument {
    name: String,
    display_precision: i32,
}

#[derive(Deserialize)]
struct Candles {
    candles: Vec<Candle>,
}

#[derive(Deserialize)]
struct Candle {
    time: String,
    complete: bool,
    volume: f64,
    mid: Option<Mid>,
}

#[derive(Deserialize)]
struct Mid {
    o: String,
    h: String,
    l: String,
    c: String,
}

#[derive(Deserialize)]
struct Line {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    instrument: String,
    #[serde(default)]
    time: String,
    tradeable: Option<bool>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    bids: Vec<Level>,
    #[serde(default)]
    asks: Vec<Level>,
}

#[derive(Deserialize)]
struct Level {
    price: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Failure {
    #[serde(default)]
    error_message: String,
}

fn granularity(tf: Timeframe) -> Option<&'static str> {
    Some(match tf {
        Timeframe::M1 => "M1",
        Timeframe::M5 => "M5",
        Timeframe::M15 => "M15",
        Timeframe::M30 => "M30",
        Timeframe::H1 => "H1",
        Timeframe::H2 => "H2",
        Timeframe::H4 => "H4",
        Timeframe::D1 => "D",
        Timeframe::W1 => return None,
    })
}

fn symbol(instrument: &Instrument) -> Option<SymbolInfo> {
    let (base, quote) = instrument.name.split_once('_')?;
    let find = |list: &[(&str, &'static str)], id| list.iter().find(|x| x.0 == id).map(|x| x.1);
    let (name, kind) = match (find(&MONEY, base), find(&MONEY, quote)) {
        (Some(base), Some(quote)) => (format!("{base} / {quote}"), "forex"),
        _ if quote == "USD" => (find(&COMMODITIES, base)?.to_owned(), "commodity"),
        _ => return None,
    };
    Some(SymbolInfo {
        id: format!("oanda:{}", instrument.name),
        provider: "oanda".into(),
        base: base.into(),
        quote: quote.into(),
        name,
        tick: 10f64.powi(-instrument.display_precision),
        kind: kind.into(),
        volume: None,
        busier: None,
    })
}

fn judge(answer: Answer) -> Result<Answer> {
    if answer.status.is_success() {
        return Ok(answer);
    }
    let said = answer
        .json::<Failure>()
        .map_or_else(|_| String::new(), |f| f.error_message);
    Err(match answer.status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ProviderError::Denied(
            "OANDA did not accept the access token or the account ID. Create the token in a practice account; a token from a live account does not work here.".into(),
        ),
        StatusCode::NOT_FOUND => ProviderError::UnknownSymbol,
        StatusCode::BAD_REQUEST if said.contains("instrument") => ProviderError::UnknownSymbol,
        status => ProviderError::Unexpected(format!("status {} {said}", status.as_u16())),
    })
}

impl Oanda {
    /// Addresses: requests, live prices.
    pub fn new([rest, stream]: [String; 2], vault: Arc<dyn Credentials>, backoff: Backoff) -> Self {
        Self {
            info: ProviderInfo {
                id: "oanda",
                name: "OANDA",
                notes: NOTES,
                native: &NATIVE,
                page: 1000,
                deep: true,
                hours: Hours::Forex,
                volume: Volume::Ticks,
            },
            rest,
            stream,
            vault,
            // Documented: 120 requests per second, 2 new connections per second.
            http: Http::new(Limiter::new(Duration::from_millis(50), 10)),
            connects: Limiter::new(Duration::from_millis(600), 0),
            backoff,
            account: Mutex::default(),
        }
    }

    fn keys(&self) -> Result<Secrets> {
        match self.vault.get("oanda") {
            Ok(Some(keys)) => Ok(keys),
            Ok(None) => Err(ProviderError::Denied(
                "Add your OANDA keys in Settings to use this source.".into(),
            )),
            Err(e) => Err(ProviderError::Denied(e.to_string())),
        }
    }

    async fn get(&self, keys: &Secrets, path: &str, query: &[(&str, &str)]) -> Result<Answer> {
        let token = hidden(&format!("Bearer {}", keys.get("token").unwrap_or_default()))?;
        let url = format!("{}{path}", self.rest);
        judge(
            self.http
                .send(&url, query, &[(AUTHORIZATION, token)])
                .await?,
        )
    }

    async fn account(&self, keys: &Secrets) -> Result<String> {
        if let Some((known, id)) = &*self.account.lock().unwrap()
            && known == keys
        {
            return Ok(id.clone());
        }
        let id = match keys.get("account") {
            Some(id) => id.to_owned(),
            None => {
                let list: Accounts = self.get(keys, "/v3/accounts", &[]).await?.json()?;
                let first = list.accounts.into_iter().next();
                first
                    .ok_or_else(|| {
                        ProviderError::Denied("This OANDA token has no v20 account.".into())
                    })?
                    .id
            }
        };
        // It becomes part of a URL.
        if !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(ProviderError::Denied(
                "The OANDA account ID does not look right. It has the form 101-001-1234567-001."
                    .into(),
            ));
        }
        *self.account.lock().unwrap() = Some((keys.clone(), id.clone()));
        Ok(id)
    }

    async fn instruments(&self, keys: &Secrets) -> Result<Vec<SymbolInfo>> {
        let account = self.account(keys).await?;
        let path = format!("/v3/accounts/{account}/instruments");
        let list: Instruments = self.get(keys, &path, &[]).await?.json()?;
        Ok(list.instruments.iter().filter_map(symbol).collect())
    }

    /// Up to `count` candles that start before `end`, ascending. The last may be incomplete.
    async fn candles(
        &self,
        keys: &Secrets,
        native: &str,
        granularity: &str,
        end: Option<i64>,
        count: usize,
    ) -> Result<Vec<Bar>> {
        let path = format!(
            "/v3/accounts/{}/instruments/{native}/candles",
            self.account(keys).await?
        );
        let (count, to) = (count.to_string(), end.map(date::iso));
        let mut query = vec![
            ("price", "M"),
            ("granularity", granularity),
            ("count", &count),
            // These are the defaults; spelled out because the bar labels depend on them.
            ("dailyAlignment", "17"),
            ("alignmentTimezone", "America/New_York"),
        ];
        if let Some(to) = &to {
            query.push(("to", to));
        }
        let list: Candles = self.get(keys, &path, &query).await?.json()?;
        let last = list.candles.len().saturating_sub(1);
        let mut bars = Vec::with_capacity(list.candles.len());
        for (i, candle) in list.candles.into_iter().enumerate() {
            let Some(mid) = candle.mid else { continue };
            // Only the newest candle can still be forming.
            if !candle.complete && (i < last || end.is_some_and(|e| e < clock::now() - 60)) {
                continue;
            }
            let number = |s: &str| s.parse::<f64>().unwrap_or(f64::NAN);
            let t = date::parse_ms(&candle.time)
                .ok_or_else(|| ProviderError::Unexpected("bad candle time".into()))?;
            bars.push(Bar::new(
                t / 1000,
                number(&mid.o),
                number(&mid.h),
                number(&mid.l),
                number(&mid.c),
                candle.volume,
            ));
        }
        Ok(bars)
    }
}

#[async_trait]
impl Provider for Oanda {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        self.instruments(&self.keys()?).await
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        plain(native)?;
        let step = granularity(tf)
            .ok_or_else(|| ProviderError::Unexpected("weekly bars come from daily ones".into()))?;
        let keys = self.keys()?;
        let mut end = before.map(|_| end_of(tf, before));
        let mut raw: Vec<Bar> = Vec::new();
        loop {
            // One more, in case the candle that starts exactly at `end` is included.
            let count = (limit.saturating_sub(raw.len()) + 1).clamp(2, MOST);
            let mut page = self.candles(&keys, native, step, end, count).await?;
            let more = page.len() >= count;
            page.retain(|b| end.is_none_or(|e| b.t < e));
            let Some(first) = page.first() else { break };
            end = Some(first.t);
            page.append(&mut raw);
            raw = page;
            if !more || tidy(tf, tf, raw.clone()).len() >= limit {
                break;
            }
        }
        let bars = tidy(tf, tf, raw);
        Ok(bars[bars.len().saturating_sub(limit)..].to_vec())
    }

    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        drive(self, &*self.vault, self.backoff.clone(), wanted, out).await;
    }

    fn calendar(&self, _native: &str) -> Calendar {
        FOREX
    }

    fn settled_before(&self, _native: &str, tf: Timeframe) -> i64 {
        settled_before(tf)
    }

    fn key_changes(&self) -> Option<watch::Receiver<u64>> {
        Some(self.vault.changes())
    }

    fn key_form(&self) -> Option<KeyForm> {
        Some(KeyForm {
            fields: FIELDS,
            url: "https://hub.oanda.com/tpa/personal_token",
            steps: &[
                "Open a free demo account at OANDA (UK or US) and sign in.",
                "In the circle at the top right, switch to Demo.",
                "Press Generate and copy the token at once. OANDA shows it only once.",
                "Paste the token into the form below.",
            ],
        })
    }

    async fn test(&self, keys: Option<&Secrets>) -> TestReport {
        let result = async {
            let keys = match keys {
                Some(keys) => keys.clone(),
                None => self.keys()?,
            };
            keys.check(FIELDS).map_err(ProviderError::Denied)?;
            let symbols = self.instruments(&keys).await?;
            let Some(first) = symbols.first() else {
                return Ok(TestReport::bad(
                    "OANDA accepted the token, but this account offers no currencies, gold or oil.",
                ));
            };
            let native = first.id.trim_start_matches("oanda:");
            self.candles(&keys, native, "D", None, 2).await?;
            Ok(TestReport::good(format!(
                "Connected to OANDA. {} instruments are available.",
                symbols.len()
            )))
        };
        result
            .await
            .unwrap_or_else(|e: ProviderError| TestReport::from_error("OANDA", &e))
    }
}

fn mid(line: &Line) -> Option<f64> {
    let best = |side: &[Level]| side.first()?.price.parse::<f64>().ok();
    Some((best(&line.bids)? + best(&line.asks)?) / 2.0)
}

#[async_trait]
impl Session for Oanda {
    async fn session(&self, keys: &Secrets, wanted: &mut Wanted, out: &Out) -> End {
        self.stream(keys, wanted, out)
            .await
            .unwrap_or_else(|end| end)
    }
}

fn failed(e: ProviderError) -> End {
    match e {
        ProviderError::Denied(why) => End::Refused(why),
        e => End::Lost(e.to_string()),
    }
}

impl Oanda {
    async fn stream(
        &self,
        keys: &Secrets,
        wanted: &mut Wanted,
        out: &Out,
    ) -> std::result::Result<End, End> {
        let account = self.account(keys).await.map_err(failed)?;
        let known: BTreeSet<String> = self
            .instruments(keys)
            .await
            .map_err(failed)?
            .into_iter()
            .map(|s| s.id.trim_start_matches("oanda:").to_owned())
            .collect();
        let token =
            hidden(&format!("Bearer {}", keys.get("token").unwrap_or_default())).map_err(failed)?;
        let url = format!("{}/v3/accounts/{account}/pricing/stream", self.stream);
        let mut ticks = Ticks::new(self);
        let mut open: Option<reqwest::Response> = None;
        let mut buffer: Vec<u8> = Vec::new();
        let mut update = true;
        loop {
            if update {
                update = false;
                let before = ticks.live().to_vec();
                ticks.update(wanted, out).await?;
                for native in ticks.live().to_vec() {
                    if !known.contains(&native) {
                        ticks.refuse(&native, out).await?;
                    }
                }
                if ticks.is_idle() {
                    return Ok(End::Idle);
                }
                let live = ticks.live().to_vec();
                if live.is_empty() {
                    open = None;
                    emit(out, LiveEvent::Status { state: State::Live }).await?;
                } else if live != before {
                    // The instruments are part of the request, so a change needs a new stream.
                    self.connects.wait().await;
                    let query = [("instruments", live.join(","))];
                    let response = self
                        .http
                        .stream(&url, &query, &[(AUTHORIZATION, token.clone())])
                        .await
                        .map_err(|e| End::Lost(reason(&e)))?;
                    if !response.status().is_success() {
                        let answer = Answer {
                            location: None,
                            status: response.status(),
                            retry_after: None,
                            body: response.bytes().await.unwrap_or_default().into(),
                        };
                        return Err(judge(answer).err().map_or(End::Idle, failed));
                    }
                    open = Some(response);
                    buffer.clear();
                    emit(out, LiveEvent::Status { state: State::Live }).await?;
                    for native in &live {
                        if before.contains(native) {
                            ticks.skipped(native);
                        } else {
                            ticks.started(native, out).await?;
                        }
                    }
                }
            }
            let chunk = async {
                match &mut open {
                    Some(response) => response.chunk().await,
                    None => std::future::pending().await,
                }
            };
            let chunk = tokio::select! {
                changed = wanted.changed() => {
                    changed.map_err(|_| End::Stop)?;
                    // Opening a layout changes many charts at once; one new stream is enough.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    update = true;
                    continue;
                }
                // Heartbeats come every 5 seconds; the client gives up after 15 without a byte.
                chunk = chunk => chunk.map_err(|e| End::Lost(reason(&e)))?,
                done = ticks.housekeeping(out) => {
                    done?;
                    continue;
                }
            };
            let Some(chunk) = chunk else {
                return Err(End::Lost("stream ended".into()));
            };
            buffer.extend_from_slice(&chunk);
            if buffer.len() > 1 << 20 {
                return Err(End::Lost("a line without an end".into()));
            }
            while let Some(at) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=at).collect();
                let Ok(line) = serde_json::from_slice::<Line>(&line) else {
                    continue;
                };
                if line.kind == "HEARTBEAT" {
                    continue;
                }
                if let (Some(time), Some(price)) = (date::parse_ms(&line.time), mid(&line)) {
                    let tradeable = line.tradeable.unwrap_or(line.status != "non-tradeable");
                    ticks
                        .price(&line.instrument, time, price, tradeable, out)
                        .await?;
                }
            }
        }
    }
}
