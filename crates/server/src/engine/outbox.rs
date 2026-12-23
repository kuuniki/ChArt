//! What one browser still has to receive. Slow readers get the latest value, never a backlog.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

use serde::Serialize;
use tokio::sync::Notify;
use wickit_alerts::Firing;
use wickit_core::{Bar, Timeframe};

use super::live::Update;
use crate::{
    accounts::{UserId, Who},
    providers::State,
};

const MAX_CLOSED: usize = 8;
const MAX_ERRORS: usize = 16;

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Message<'a> {
    Bar {
        symbol: &'a str,
        tf: Timeframe,
        bar: Bar,
        closed: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        partial: bool,
    },
    Quote {
        symbol: &'a str,
        last: f64,
        open24h: f64,
    },
    Status {
        provider: &'a str,
        state: State,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<&'a str>,
    },
    /// Something about one symbol. Without a message, an earlier one no longer applies.
    Notice {
        symbol: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<&'a str>,
    },
    Resync {
        symbol: &'a str,
        tf: Timeframe,
    },
    State {
        key: &'a str,
        rev: i64,
    },
    /// The list of alerts changed.
    Alerts,
    /// The list of scripts changed.
    Scripts,
    Fired {
        firing: &'a Firing,
    },
    Error {
        message: &'a str,
    },
    Pong,
}

/// Bars of one series, each with whether its volume is partial.
#[derive(Default)]
pub struct SeriesOut {
    pub resync: bool,
    pub closed: Vec<(Bar, bool)>,
    pub forming: Option<(Bar, bool)>,
}

#[derive(Default)]
struct Pending {
    series: HashMap<(Arc<str>, Timeframe), SeriesOut>,
    quotes: HashMap<Arc<str>, (f64, f64)>,
    status: HashMap<&'static str, (State, Option<String>)>,
    notices: HashMap<Arc<str>, Option<String>>,
    saved: HashMap<String, i64>,
    alerts: bool,
    scripts: bool,
    fired: VecDeque<Firing>,
    errors: VecDeque<String>,
    pong: bool,
}

pub struct Outbox {
    pub id: u64,
    /// Whose page it is. `None` for a client inside the server.
    who: Option<Who>,
    pending: Mutex<Pending>,
    notify: Notify,
    /// Its session has ended.
    out: Notify,
}

impl Outbox {
    pub fn new(id: u64, who: Option<Who>) -> Self {
        Self {
            id,
            who,
            pending: Mutex::default(),
            notify: Notify::new(),
            out: Notify::new(),
        }
    }

    pub fn is(&self, user: UserId) -> bool {
        self.who.as_ref().is_some_and(|w| w.user == user)
    }

    pub fn session(&self) -> Option<&str> {
        self.who.as_ref()?.session.as_deref()
    }

    /// Closes the page's connection for good.
    pub fn show_out(&self) {
        self.out.notify_one();
    }

    pub async fn shown_out(&self) {
        self.out.notified().await;
    }

    fn with(&self, f: impl FnOnce(&mut Pending)) {
        f(&mut self.pending.lock().unwrap());
        self.notify.notify_one();
    }

    /// `partial`: the volume is not all of the market's.
    pub fn bar(&self, symbol: &Arc<str>, update: &Update, partial: bool) {
        self.with(|p| {
            let out = p.series.entry((symbol.clone(), update.tf)).or_default();
            if !update.closed {
                out.forming = Some((update.bar, partial));
                return;
            }
            if out.forming.is_some_and(|(f, _)| f.t <= update.bar.t) {
                out.forming = None;
            }
            out.closed.retain(|(b, _)| b.t != update.bar.t);
            out.closed.push((update.bar, partial));
            if out.closed.len() > MAX_CLOSED {
                out.closed.clear();
                out.resync = true;
            }
        });
    }

    pub fn resync(&self, symbol: &Arc<str>, tf: Timeframe) {
        self.with(|p| p.series.entry((symbol.clone(), tf)).or_default().resync = true);
    }

    pub fn forget(&self, symbol: &str, tf: Timeframe) {
        self.pending
            .lock()
            .unwrap()
            .series
            .retain(|(s, t), _| **s != *symbol || *t != tf);
    }

    pub fn quote(&self, symbol: &Arc<str>, last: f64, open24h: f64) {
        self.with(|p| {
            p.quotes.insert(symbol.clone(), (last, open24h));
        });
    }

    pub fn status(&self, provider: &'static str, state: State, message: Option<String>) {
        self.with(|p| {
            p.status.insert(provider, (state, message));
        });
    }

    pub fn notice(&self, symbol: &Arc<str>, message: Option<String>) {
        self.with(|p| {
            p.notices.insert(symbol.clone(), message);
        });
    }

    pub fn saved(&self, key: &str, rev: i64) {
        self.with(|p| {
            p.saved.insert(key.to_owned(), rev);
        });
    }

    pub fn alerts(&self) {
        self.with(|p| p.alerts = true);
    }

    pub fn scripts(&self) {
        self.with(|p| p.scripts = true);
    }

    pub fn fired(&self, firing: &Firing) {
        self.with(|p| {
            if p.fired.len() == MAX_ERRORS {
                p.fired.pop_front();
            }
            p.fired.push_back(firing.clone());
        });
    }

    pub fn error(&self, message: String) {
        self.with(|p| {
            if p.errors.len() == MAX_ERRORS {
                p.errors.pop_front();
            }
            p.errors.push_back(message);
        });
    }

    pub fn pong(&self) {
        self.with(|p| p.pong = true);
    }

    /// Waits for bars and returns them as they are, for a client inside the server. Everything else
    /// is dropped.
    pub async fn series(&self) -> Vec<(Arc<str>, Timeframe, SeriesOut)> {
        loop {
            let pending = std::mem::take(&mut *self.pending.lock().unwrap());
            if !pending.series.is_empty() {
                let bars = pending.series.into_iter();
                return bars.map(|((symbol, tf), out)| (symbol, tf, out)).collect();
            }
            self.notify.notified().await;
        }
    }

    /// Waits for something to send and returns it as JSON messages.
    pub async fn next(&self) -> Vec<String> {
        loop {
            let pending = std::mem::take(&mut *self.pending.lock().unwrap());
            let messages = render(&pending);
            if !messages.is_empty() {
                return messages;
            }
            self.notify.notified().await;
        }
    }
}

fn render(p: &Pending) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |m: Message<'_>| out.extend(serde_json::to_string(&m));
    if p.pong {
        push(Message::Pong);
    }
    for (provider, (state, message)) in &p.status {
        push(Message::Status {
            provider,
            state: *state,
            message: message.as_deref(),
        });
    }
    for (symbol, message) in &p.notices {
        push(Message::Notice {
            symbol,
            message: message.as_deref(),
        });
    }
    if p.scripts {
        push(Message::Scripts);
    }
    if p.alerts {
        push(Message::Alerts);
    }
    for firing in &p.fired {
        push(Message::Fired { firing });
    }
    for message in &p.errors {
        push(Message::Error { message });
    }
    for ((symbol, tf), series) in &p.series {
        let tf = *tf;
        if series.resync {
            push(Message::Resync { symbol, tf });
        }
        let closed = series.closed.iter().map(|bar| (*bar, true));
        for ((bar, partial), closed) in closed.chain(series.forming.map(|bar| (bar, false))) {
            push(Message::Bar {
                symbol,
                tf,
                bar,
                closed,
                partial,
            });
        }
    }
    for (symbol, (last, open24h)) in &p.quotes {
        push(Message::Quote {
            symbol,
            last: *last,
            open24h: *open24h,
        });
    }
    for (key, rev) in &p.saved {
        push(Message::State { key, rev: *rev });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(t: i64, closed: bool) -> Update {
        Update {
            tf: Timeframe::M1,
            bar: Bar::from_trade(t, 1.0, 1.0),
            closed,
        }
    }

    #[tokio::test]
    async fn a_slow_reader_gets_only_the_latest() {
        let outbox = Outbox::new(1, None);
        let symbol: Arc<str> = "demo:BTC-USD".into();
        for t in 0..1000 {
            outbox.bar(&symbol, &update(t, false), false);
            outbox.quote(&symbol, t as f64, 1.0);
        }
        let messages = outbox.next().await;
        assert_eq!(
            messages,
            [
                r#"{"type":"bar","symbol":"demo:BTC-USD","tf":"1m","bar":[999,1.0,1.0,1.0,1.0,1.0],"closed":false}"#,
                r#"{"type":"quote","symbol":"demo:BTC-USD","last":999.0,"open24h":1.0}"#,
            ]
        );
    }

    #[tokio::test]
    async fn too_many_closes_become_a_resync() {
        let outbox = Outbox::new(1, None);
        let symbol: Arc<str> = "demo:BTC-USD".into();
        for t in 0..20 {
            outbox.bar(&symbol, &update(t * 60, true), false);
        }
        let messages = outbox.next().await;
        assert!(messages[0].contains("resync"));
        assert!(messages.len() <= MAX_CLOSED + 1);
    }

    #[tokio::test]
    async fn a_close_drops_the_stale_forming_bar() {
        let outbox = Outbox::new(1, None);
        let symbol: Arc<str> = "demo:BTC-USD".into();
        outbox.bar(&symbol, &update(60, false), false);
        outbox.bar(&symbol, &update(60, true), false);
        let messages = outbox.next().await;
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("\"closed\":true"));
    }
}
