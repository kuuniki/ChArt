//! The live side: one websocket with IEX trades, joined by REST for what came before it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    time::Duration,
};

use async_trait::async_trait;
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use tokio::time::MissedTickBehavior;
use wickit_core::{
    Bar, Timeframe,
    date::{self, DAY},
};

use super::{
    Alpaca, Ask,
    book::{Book, MINUTE, day_start, fold, rule},
    parse,
};
use crate::{
    clock,
    providers::{
        Coverage, LiveEvent, Result, State, Sub,
        drive::{End, Gone, Out, Session, Slots, Wanted, by_importance, emit},
        socket::Socket,
    },
    vault::Secrets,
};

/// "30 symbols" on the free plan.
const CAP: usize = 30;
const FLUSH: Duration = Duration::from_millis(250);
/// Daily closes, which changes are measured from, are looked up again this often.
const DAYS_EVERY: i64 = 30 * MINUTE;

pub enum Greeting {
    /// The keys are wrong.
    Refused(String),
    /// The one allowed connection is taken.
    Busy(String),
    Lost(String),
}

#[derive(Deserialize)]
#[serde(tag = "T")]
enum Incoming {
    #[serde(rename = "success")]
    Success { msg: String },
    #[serde(rename = "error")]
    Error { code: u16, msg: String },
    #[serde(rename = "subscription")]
    Subscription {},
    #[serde(rename = "t")]
    Trade {
        #[serde(rename = "S")]
        symbol: String,
        p: f64,
        s: f64,
        #[serde(default)]
        c: Option<Vec<String>>,
        #[serde(default)]
        z: String,
        t: String,
    },
    /// `u` is the same minute again, with trades that came late.
    #[serde(rename = "b", alias = "u")]
    Minute {
        #[serde(rename = "S")]
        symbol: String,
        o: f64,
        h: f64,
        l: f64,
        c: f64,
        v: f64,
        t: String,
    },
    #[serde(other)]
    Other,
}

/// One websocket message holds a list. A part that makes no sense does not spoil the rest.
fn read(text: &str) -> Vec<Incoming> {
    let parts: Vec<&RawValue> = serde_json::from_str(text).unwrap_or_default();
    parts
        .into_iter()
        .filter_map(|part| serde_json::from_str(part.get()).ok())
        .collect()
}

pub async fn greet(url: &str, keys: &Secrets) -> std::result::Result<Socket, Greeting> {
    let mut socket = Socket::connect(url).await.map_err(Greeting::Lost)?;
    let auth = json!({
        "action": "auth",
        "key": keys.get("key").unwrap_or_default(),
        "secret": keys.get("secret").unwrap_or_default(),
    });
    socket.send(&auth).await.map_err(Greeting::Lost)?;
    loop {
        for message in read(&socket.recv().await.map_err(Greeting::Lost)?) {
            match message {
                Incoming::Success { msg } if msg == "authenticated" => return Ok(socket),
                Incoming::Error {
                    code: 401 | 402, ..
                } => {
                    return Err(Greeting::Refused(
                        "Alpaca's live feed did not accept the keys. Create new ones in your paper account and enter both parts.".into(),
                    ));
                }
                Incoming::Error { code: 406, .. } => {
                    return Err(Greeting::Busy(
                        "Alpaca allows one live connection and another program is using it with the same account. History still works; live prices return when that program stops.".into(),
                    ));
                }
                Incoming::Error { code, msg } => {
                    return Err(Greeting::Lost(format!("{code} {msg}")));
                }
                _ => {}
            }
        }
    }
}

/// Today's minutes and the last daily bars of several symbols.
struct Seed {
    sip: BTreeMap<String, Vec<Bar>>,
    iex: BTreeMap<String, Vec<Bar>>,
    days: BTreeMap<String, Vec<Bar>>,
    through: i64,
}

enum Done {
    Seed(Vec<String>, Result<Seed>),
    Advance(Result<(BTreeMap<String, Vec<Bar>>, i64)>),
    Days(Result<BTreeMap<String, Vec<Bar>>>),
}

enum Request {
    Add(String),
    Remove,
}

#[derive(Default)]
struct Symbol {
    /// Earliest minute that changed since the last flush.
    dirty: Option<i64>,
    /// Daily bars, oldest first.
    days: Vec<Bar>,
    ready: bool,
}

type Sent = HashMap<(String, Timeframe), HashMap<i64, (Bar, Coverage)>>;

struct Desk<'a> {
    feed: &'a Alpaca,
    out: &'a Out,
    wanted: BTreeSet<Sub>,
    symbols: HashMap<String, Symbol>,
    sent: Sent,
}

fn upstream(native: &str) -> String {
    parse(native).map_or_else(|_| native.to_owned(), |(symbol, _)| symbol.to_owned())
}

#[async_trait]
impl Session for Alpaca {
    async fn session(&self, keys: &Secrets, wanted: &mut Wanted, out: &Out) -> End {
        let _slot = self.socket.lock().await;
        let end = self.live(keys, wanted, out).await;
        // Without the stream these minutes go stale; history asks REST instead.
        self.books.lock().unwrap().clear();
        end.unwrap_or_else(|end| end)
    }
}

impl Alpaca {
    async fn seed(&self, keys: &Secrets, symbols: &[String]) -> Result<Seed> {
        let list = symbols.join(",");
        let (now, cut) = (clock::now(), Self::cut());
        let start = day_start(now);
        let open = self.calendar_for(true).overlaps(start, now.max(start));
        let fetch = async |timeframe, feed, from, to| {
            let ask = Ask {
                symbols: &list,
                timeframe,
                feed,
                from,
                to: if open || timeframe == "1Day" {
                    to
                } else {
                    from
                },
            };
            self.bars(keys, ask).await
        };
        let split = cut.max(start);
        let (sip, iex, days) = tokio::try_join!(
            fetch("1Min", "sip", start, split),
            fetch("1Min", "iex", split, now / MINUTE * MINUTE),
            fetch("1Day", "sip", cut - 12 * DAY, cut),
        )?;
        Ok(Seed {
            sip,
            iex,
            days,
            through: split,
        })
    }

    async fn live(
        &self,
        keys: &Secrets,
        wanted: &mut Wanted,
        out: &Out,
    ) -> std::result::Result<End, End> {
        let mut socket = match greet(&self.ws, keys).await {
            Ok(socket) => socket,
            Err(Greeting::Refused(why)) => return Err(End::Refused(why)),
            Err(Greeting::Lost(why)) => return Err(End::Lost(why)),
            Err(Greeting::Busy(message)) => {
                let notice = LiveEvent::Notice {
                    native: None,
                    message: Some(message),
                };
                emit(out, notice).await?;
                return Err(End::Lost("connection limit".into()));
            }
        };
        emit(out, LiveEvent::Status { state: State::Live }).await?;
        let mut desk = Desk {
            feed: self,
            out,
            wanted: BTreeSet::new(),
            symbols: HashMap::new(),
            sent: HashMap::new(),
        };
        let mut slots = Slots::new(CAP);
        // Alpaca answers in order, so each answer belongs to the oldest open request.
        let mut requests: VecDeque<Request> = VecDeque::new();
        let mut jobs: FuturesUnordered<BoxFuture<'_, Done>> = FuturesUnordered::new();
        let mut tick = tokio::time::interval(FLUSH);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut minute = Self::cut();
        let mut days_at = clock::now();
        let mut advancing = false;
        let mut update = true;
        loop {
            if update {
                update = false;
                desk.wanted = wanted.borrow_and_update().clone();
                if desk.wanted.is_empty() {
                    socket.close().await;
                    return Ok(End::Idle);
                }
                let change = slots.update(&by_importance(&desk.wanted, upstream));
                for symbol in change.remove {
                    desk.symbols.remove(&symbol);
                    self.books.lock().unwrap().remove(&symbol);
                    ask(&mut socket, "unsubscribe", &symbol).await?;
                    requests.push_back(Request::Remove);
                }
                for symbol in change.add {
                    ask(&mut socket, "subscribe", &symbol).await?;
                    requests.push_back(Request::Add(symbol));
                }
                for symbol in change.over {
                    desk.full(&symbol, slots.cap()).await?;
                }
                desk.announce().await?;
            }
            let text = tokio::select! {
                changed = wanted.changed() => {
                    changed.map_err(|_| End::Stop)?;
                    // Opening a layout changes many charts at once.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    update = true;
                    continue;
                }
                Some(done) = jobs.next() => {
                    match done {
                        Done::Seed(symbols, Ok(seed)) => desk.seeded(&symbols, seed).await?,
                        Done::Seed(symbols, Err(e)) => {
                            tracing::warn!(provider = "alpaca", error = %e, "today's minutes failed");
                            jobs.push(Box::pin(async move {
                                tokio::time::sleep(Duration::from_secs(10)).await;
                                let seed = self.seed(keys, &symbols).await;
                                Done::Seed(symbols, seed)
                            }));
                        }
                        Done::Advance(result) => {
                            advancing = false;
                            match result {
                                Ok((sip, through)) => desk.advance(sip, through),
                                Err(e) => tracing::warn!(provider = "alpaca", error = %e, "full-market minutes failed"),
                            }
                        }
                        Done::Days(Ok(days)) => {
                            for (symbol, days) in days {
                                if let Some(s) = desk.symbols.get_mut(&symbol) {
                                    s.days = days;
                                }
                            }
                            desk.quotes(None).await?;
                        }
                        Done::Days(Err(_)) => {}
                    }
                    continue;
                }
                _ = tick.tick() => {
                    desk.flush().await?;
                    let (cut, now) = (Self::cut(), clock::now());
                    let list: Vec<String> = desk.ready();
                    if cut > minute && !advancing && !list.is_empty() {
                        minute = cut;
                        let from = desk.behind(cut);
                        if self.calendar_for(true).overlaps(from, cut.max(from)) {
                            advancing = true;
                            let list = list.join(",");
                            jobs.push(Box::pin(async move {
                                let ask = Ask { symbols: &list, timeframe: "1Min", feed: "sip", from, to: cut };
                                Done::Advance(self.bars(keys, ask).await.map(|bars| (bars, cut)))
                            }));
                        }
                    }
                    if now - days_at >= DAYS_EVERY && !list.is_empty() {
                        days_at = now;
                        let list = list.join(",");
                        jobs.push(Box::pin(async move {
                            let ask = Ask { symbols: &list, timeframe: "1Day", feed: "sip", from: cut - 12 * DAY, to: cut };
                            Done::Days(self.bars(keys, ask).await)
                        }));
                    }
                    continue;
                }
                text = socket.recv() => text.map_err(End::Lost)?,
            };
            let mut fresh = Vec::new();
            for message in read(&text) {
                match message {
                    Incoming::Trade {
                        symbol,
                        p,
                        s,
                        c,
                        z,
                        t,
                    } => {
                        if let Some(ms) = date::parse_ms(&t) {
                            let rule = rule(c.as_deref().unwrap_or_default(), &z);
                            desk.change(&symbol, ms.div_euclid(1000), |book| {
                                book.trade(ms, p, s, rule)
                            });
                        }
                    }
                    Incoming::Minute {
                        symbol,
                        o,
                        h,
                        l,
                        c,
                        v,
                        t,
                    } => {
                        if let Some(ms) = date::parse_ms(&t) {
                            let bar = Bar::new(ms.div_euclid(1000), o, h, l, c, v);
                            desk.change(&symbol, bar.t, |book| book.finished(bar));
                        }
                    }
                    Incoming::Subscription {} => {
                        if let Some(Request::Add(symbol)) = requests.pop_front()
                            && slots.live().contains(&symbol)
                        {
                            self.books
                                .lock()
                                .unwrap()
                                .insert(symbol.clone(), Book::default());
                            desk.symbols.insert(symbol.clone(), Symbol::default());
                            fresh.push(symbol);
                        }
                    }
                    Incoming::Error {
                        code: code @ (400 | 405),
                        ..
                    } => {
                        if let Some(Request::Add(symbol)) = requests.pop_front() {
                            slots.refuse(&symbol, code == 405);
                            if code == 405 {
                                desk.full(&symbol, slots.cap()).await?;
                            }
                        }
                    }
                    Incoming::Error { code, msg } => {
                        return Err(End::Lost(format!("{code} {msg}")));
                    }
                    Incoming::Success { .. } | Incoming::Other => {}
                }
            }
            if !fresh.is_empty() {
                jobs.push(Box::pin(async move {
                    let seed = self.seed(keys, &fresh).await;
                    Done::Seed(fresh, seed)
                }));
            }
        }
    }
}

async fn ask(socket: &mut Socket, action: &str, symbol: &str) -> std::result::Result<(), End> {
    let list = [symbol];
    let message = json!({"action": action, "trades": list, "bars": list, "updatedBars": list});
    socket.send(&message).await.map_err(End::Lost)
}

impl Desk<'_> {
    /// Natives (`AAPL`, `AAPL_EXT`) that are wanted and come from `symbol`.
    fn natives(&self, symbol: &str) -> BTreeSet<String> {
        self.wanted
            .iter()
            .filter(|s| upstream(&s.native) == symbol)
            .map(|s| s.native.clone())
            .collect()
    }

    fn ready(&self) -> Vec<String> {
        let ready = self.symbols.iter().filter(|(_, s)| s.ready);
        ready.map(|(name, _)| name.clone()).collect()
    }

    /// The earliest minute that still lacks full-market data.
    fn behind(&self, cut: i64) -> i64 {
        let books = self.feed.books.lock().unwrap();
        let through = books.values().filter(|b| b.is_ready());
        let start = day_start(cut);
        through
            .map(Book::full_through)
            .min()
            .unwrap_or(cut)
            .max(start)
    }

    fn change(&mut self, symbol: &str, t: i64, edit: impl FnOnce(&mut Book) -> bool) {
        let mut books = self.feed.books.lock().unwrap();
        if let (Some(book), Some(s)) = (books.get_mut(symbol), self.symbols.get_mut(symbol))
            && edit(book)
        {
            s.dirty = Some(s.dirty.map_or(t, |d| d.min(t)));
        }
    }

    async fn full(&self, symbol: &str, cap: usize) -> std::result::Result<(), Gone> {
        for native in self.natives(symbol) {
            let message = format!(
                "Alpaca's free plan streams {cap} symbols at once and all are in use. {symbol} loads but does not update live. Close another stock chart or remove one from the watchlist to make room."
            );
            let notice = LiveEvent::Notice {
                native: Some(native),
                message: Some(message),
            };
            emit(self.out, notice).await?;
        }
        Ok(())
    }

    async fn seeded(
        &mut self,
        symbols: &[String],
        mut seed: Seed,
    ) -> std::result::Result<(), Gone> {
        for symbol in symbols {
            // It may have been closed in the meantime.
            let Some(state) = self.symbols.get_mut(symbol) else {
                continue;
            };
            state.days = seed.days.remove(symbol).unwrap_or_default();
            state.ready = true;
            let (sip, iex) = (seed.sip.remove(symbol), seed.iex.remove(symbol));
            if let Some(book) = self.feed.books.lock().unwrap().get_mut(symbol) {
                book.seed(
                    sip.unwrap_or_default(),
                    iex.unwrap_or_default(),
                    seed.through,
                );
            }
        }
        self.announce().await?;
        self.quotes(None).await
    }

    fn advance(&mut self, mut sip: BTreeMap<String, Vec<Bar>>, through: i64) {
        let start = day_start(clock::now());
        for symbol in self.ready() {
            let bars = sip.remove(&symbol).unwrap_or_default();
            self.change(&symbol, through, |book| {
                let from = book.full_through();
                book.advance(bars, through);
                book.trim(start);
                from < through
            });
            // Everything since the last time may differ now.
            if let Some(dirty) = self.symbols.get_mut(&symbol).and_then(|s| s.dirty.as_mut()) {
                *dirty = (*dirty).min(through - 5 * MINUTE);
            }
        }
        self.sent.retain(|_, bars| {
            bars.retain(|t, _| *t >= start - DAY);
            !bars.is_empty()
        });
    }

    /// Tells the engine about charts whose live bars start now; it then asks for their history.
    async fn announce(&mut self) -> std::result::Result<(), Gone> {
        let wanted = &self.wanted;
        self.sent.retain(|(native, tf), _| {
            let key = Sub {
                native: native.clone(),
                tf: Some(*tf),
            };
            wanted.contains(&key)
        });
        for sub in &self.wanted {
            let Some(tf) = sub.tf else { continue };
            let key = (sub.native.clone(), tf);
            let ready = self
                .symbols
                .get(&upstream(&sub.native))
                .is_some_and(|s| s.ready);
            if !ready || self.sent.contains_key(&key) {
                continue;
            }
            self.sent.insert(key, HashMap::new());
            let event = LiveEvent::Subscribed {
                native: sub.native.clone(),
                tf: Some(tf),
            };
            emit(self.out, event).await?;
        }
        Ok(())
    }

    /// Sends the bars that changed.
    async fn flush(&mut self) -> std::result::Result<(), Gone> {
        let mut changed = BTreeSet::new();
        let mut events = Vec::new();
        for (symbol, state) in &mut self.symbols {
            if !state.ready {
                continue;
            }
            let Some(since) = state.dirty.take() else {
                continue;
            };
            changed.insert(symbol.clone());
            for sub in &self.wanted {
                let (Some(tf), true) = (sub.tf, upstream(&sub.native) == *symbol) else {
                    continue;
                };
                let Some(sent) = self.sent.get_mut(&(sub.native.clone(), tf)) else {
                    continue;
                };
                let cal = self
                    .feed
                    .calendar_for(sub.native.ends_with(super::EXTENDED));
                let from = if tf == Timeframe::D1 {
                    day_start(since)
                } else {
                    cal.bucket(tf, since).min(since)
                };
                let books = self.feed.books.lock().unwrap();
                let Some(book) = books.get(symbol) else {
                    continue;
                };
                let minutes = book.minutes().filter(|b| b.t >= from);
                for (bar, coverage) in fold(&cal, tf, minutes, book.full_through()) {
                    if sent.insert(bar.t, (bar, coverage)) != Some((bar, coverage)) {
                        events.push(LiveEvent::Bar {
                            native: sub.native.clone(),
                            tf,
                            bar,
                        });
                    }
                }
            }
        }
        for event in events {
            emit(self.out, event).await?;
        }
        if !changed.is_empty() {
            self.quotes(Some(&changed)).await?;
        }
        Ok(())
    }

    /// Prices and daily changes for the watchlist.
    async fn quotes(&self, only: Option<&BTreeSet<String>>) -> std::result::Result<(), Gone> {
        for sub in self.wanted.iter().filter(|s| s.tf.is_none()) {
            let symbol = upstream(&sub.native);
            if only.is_some_and(|only| !only.contains(&symbol)) {
                continue;
            }
            let Some(state) = self.symbols.get(&symbol) else {
                continue;
            };
            let cal = self
                .feed
                .calendar_for(sub.native.ends_with(super::EXTENDED));
            let live = {
                let books = self.feed.books.lock().unwrap();
                let minutes = books.get(&symbol).filter(|b| b.is_ready());
                minutes.and_then(|b| b.minutes().filter(|m| cal.is_open(m.t)).last())
            };
            if let Some((last, open24h)) = change(live, &state.days) {
                let quote = LiveEvent::Quote {
                    native: sub.native.clone(),
                    last,
                    open24h,
                };
                emit(self.out, quote).await?;
            }
        }
        Ok(())
    }
}

/// The last price and the close it is compared with: yesterday's while there are trades today,
/// otherwise the last two trading days are compared.
fn change(live: Option<Bar>, days: &[Bar]) -> Option<(f64, f64)> {
    match live {
        Some(bar) => {
            let today = date::ny(bar.t).0 * DAY;
            let before = days.iter().rev().find(|d| date::ny(d.t).0 * DAY < today)?;
            Some((bar.c, before.c))
        }
        None => {
            let [.., before, last] = days else {
                return None;
            };
            Some((last.c, before.c))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_from_the_documentation() {
        let list = read(
            r#"[{"T":"t","S":"AAPL","i":96921,"x":"D","p":126.55,"s":1,"t":"2021-02-22T15:51:44.208Z","c":["@","I"],"z":"C"},
                {"T":"u","S":"AAPL","o":126,"h":127,"l":125,"c":126.5,"v":205,"t":"2021-02-22T15:50:00Z","n":16,"vw":133.7},
                {"T":"q","S":"AMD","bx":"U"},{"T":"t","S":5},
                {"T":"subscription","trades":["AAPL"],"quotes":[],"bars":["AAPL"]},
                {"T":"error","code":405,"msg":"symbol limit exceeded"}]"#,
        );
        assert!(
            matches!(&list[0], Incoming::Trade { symbol, p, c: Some(c), .. } if symbol == "AAPL" && *p == 126.55 && c[1] == "I")
        );
        assert!(matches!(&list[1], Incoming::Minute { v, .. } if *v == 205.0));
        assert!(matches!(&list[2], Incoming::Other));
        assert!(matches!(&list[3], Incoming::Subscription {}));
        assert!(matches!(&list[4], Incoming::Error { code: 405, .. }));
        assert!(read("nonsense").is_empty());
    }

    #[test]
    fn changes_compare_with_the_right_close() {
        let bar = |t: &str, c| Bar::new(date::parse_ms(t).unwrap() / 1000, c, c, c, c, 1.0);
        // Alpaca stamps days with New York's midnight.
        let days = [
            bar("2026-03-09T04:00:00Z", 10.0),
            bar("2026-03-10T04:00:00Z", 11.0),
        ];
        let now = bar("2026-03-10T15:00:00Z", 12.0);
        assert_eq!(change(Some(now), &days), Some((12.0, 10.0)));
        assert_eq!(change(Some(now), &days[..1]), Some((12.0, 10.0)));
        assert_eq!(change(None, &days), Some((11.0, 10.0)));
        assert_eq!(change(None, &days[..1]), None);
    }
}
