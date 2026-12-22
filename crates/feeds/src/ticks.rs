//! Shared by the forex feeds: price changes become trades of size 1, plus watchlist quotes.

use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    pin::Pin,
    time::Duration,
};

use tokio::time::Instant;

use crate::{
    calendar::Calendar,
    clock::Now,
    drive::{Change, Gone, Out, Slots, Wanted, by_importance, emit},
    mirror::{Bar, LiveEvent, Provider, Sub, Timeframe},
};

pub const FOREX: Calendar = Calendar::Forex;
/// Capital.com allows 40 instruments per connection. OANDA documents no number; the same one
/// keeps its stream URL short.
pub const CAP: usize = 40;

type Closes<'a> = Pin<Box<dyn Future<Output = (String, Option<f64>)> + Send + 'a>>;

#[derive(Default)]
struct Symbol {
    /// Counts ticks without holes, so the engine only resyncs when we say so.
    seq: u64,
    last: Option<f64>,
    previous_close: Option<f64>,
    /// Trading date that `previous_close` belongs to.
    day: i64,
    retry: Option<Instant>,
}

pub struct Ticks<'a> {
    provider: &'a dyn Provider,
    now: Now,
    name: &'static str,
    slots: Slots,
    wanted: BTreeSet<Sub>,
    symbols: HashMap<String, Symbol>,
    job: Option<Closes<'a>>,
}

impl<'a> Ticks<'a> {
    pub fn new(provider: &'a dyn Provider, now: Now) -> Self {
        Self {
            name: provider.info().name,
            provider,
            now,
            slots: Slots::new(CAP),
            wanted: BTreeSet::new(),
            symbols: HashMap::new(),
            job: None,
        }
    }

    pub fn live(&self) -> &[String] {
        self.slots.live()
    }

    pub fn is_idle(&self) -> bool {
        self.wanted.is_empty()
    }

    /// Takes over the wanted set and tells the user about symbols that do not fit.
    pub async fn update(&mut self, wanted: &mut Wanted, out: &Out) -> Result<Change, Gone> {
        self.wanted = wanted.borrow_and_update().clone();
        let change = self
            .slots
            .update(&by_importance(&self.wanted, str::to_owned));
        for native in &change.remove {
            self.symbols.remove(native);
        }
        for native in &change.over {
            let message = format!(
                "{} streams at most {} instruments at once and all are in use. {native} loads but does not update live. Close another chart or remove a watchlist row to make room.",
                self.name,
                self.slots.cap()
            );
            notice(out, native, message).await?;
        }
        Ok(change)
    }

    pub async fn refuse(&mut self, native: &str, out: &Out) -> Result<(), Gone> {
        self.slots.refuse(native, false);
        self.symbols.remove(native);
        let message = format!("{} does not offer {native} on this account.", self.name);
        notice(out, native, message).await
    }

    pub async fn started(&mut self, native: &str, out: &Out) -> Result<(), Gone> {
        self.symbols.entry(native.to_owned()).or_default();
        emit(
            out,
            LiveEvent::Subscribed {
                native: native.to_owned(),
                tf: None,
            },
        )
        .await
    }

    /// Prices of `native` may have been missed. The jump makes the engine compare with REST.
    pub fn skipped(&mut self, native: &str) {
        if let Some(symbol) = self.symbols.get_mut(native) {
            symbol.seq += 1;
        }
    }

    /// `time` is in milliseconds. Prices quoted while the market is closed never make a bar.
    pub async fn price(
        &mut self,
        native: &str,
        time: i64,
        price: f64,
        tradeable: bool,
        out: &Out,
    ) -> Result<(), Gone> {
        let Some(symbol) = self.symbols.get_mut(native) else {
            return Ok(());
        };
        if !price.is_finite() || price <= 0.0 {
            return Ok(());
        }
        symbol.last = Some(price);
        if tradeable && FOREX.is_open(time.div_euclid(1000)) {
            symbol.seq += 1;
            let trade = LiveEvent::Trade {
                native: native.to_owned(),
                time,
                price,
                size: 1.0,
                id: symbol.seq,
            };
            emit(out, trade).await?;
        }
        self.quote(native, out).await
    }

    async fn quote(&self, native: &str, out: &Out) -> Result<(), Gone> {
        let quoted = Sub {
            native: native.to_owned(),
            tf: None,
        };
        if let Some(symbol) = self.symbols.get(native)
            && let (Some(last), Some(open24h)) = (symbol.last, symbol.previous_close)
            && self.wanted.contains(&quoted)
        {
            let native = quoted.native;
            emit(
                out,
                LiveEvent::Quote {
                    native,
                    last,
                    open24h,
                },
            )
            .await?;
        }
        Ok(())
    }

    /// Fetches the closes that daily changes are measured from. Drive this in a `select!`;
    /// it is safe to drop and call again.
    pub async fn housekeeping(&mut self, out: &Out) -> Result<(), Gone> {
        loop {
            if self.job.is_none() {
                let today = FOREX.bucket(Timeframe::D1, (self.now)() / 1000);
                let instant = Instant::now();
                let due = self.symbols.iter().find(|(native, s)| {
                    s.day != today
                        && s.retry.is_none_or(|at| at <= instant)
                        && self
                            .wanted
                            .iter()
                            .any(|w| w.tf.is_none() && w.native == **native)
                });
                match due.map(|(native, _)| native.clone()) {
                    Some(native) => {
                        let provider = self.provider;
                        self.job = Some(Box::pin(async move {
                            let bars = provider
                                .history(&native, Timeframe::D1, None, 3)
                                .await
                                .unwrap_or_default();
                            (native, previous_close(&bars, today))
                        }));
                    }
                    None => {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                }
            }
            let Some(job) = &mut self.job else { continue };
            let (native, close) = job.await;
            self.job = None;
            let today = FOREX.bucket(Timeframe::D1, (self.now)() / 1000);
            if let Some(symbol) = self.symbols.get_mut(&native) {
                if close.is_some() {
                    symbol.previous_close = close;
                    symbol.day = today;
                } else {
                    symbol.retry = Some(Instant::now() + Duration::from_secs(60));
                }
            }
            self.quote(&native, out).await?;
        }
    }
}

/// The close before the trading day `today`, or on a weekend the one before Friday's.
fn previous_close(days: &[Bar], today: i64) -> Option<f64> {
    let last = days.last()?;
    let open = FOREX.overlaps(FOREX.span(Timeframe::D1, today).0, FOREX.span(Timeframe::D1, today).1);
    if last.t < today && open {
        Some(last.c)
    } else {
        days.len().checked_sub(2).map(|i| days[i].c)
    }
}

pub async fn notice(out: &Out, native: &str, message: String) -> Result<(), Gone> {
    emit(
        out,
        LiveEvent::Notice {
            native: Some(native.to_owned()),
            message,
        },
    )
    .await
}

/// Bars labelled before this are final. Prices of the last minute may still be revised.
pub fn settled_before(now: &Now, tf: Timeframe) -> i64 {
    FOREX.bucket(tf, now() / 1000 - 60)
}

/// The instant a history request must end at so that it returns bars labelled before `before`.
pub fn end_of(tf: Timeframe, before: Option<i64>, now: &Now) -> i64 {
    match before {
        Some(label) if tf >= Timeframe::D1 => FOREX.span(tf, label).0,
        Some(label) => label,
        None => now() / 1000 + 1,
    }
}

/// Labels bars, drops quotes from closed hours and joins what falls into the same bar.
pub fn tidy(base: Timeframe, tf: Timeframe, mut bars: Vec<Bar>) -> Vec<Bar> {
    bars.retain(|b| b.is_sane() && FOREX.is_open(b.t));
    bars.sort_by_key(|b| b.t);
    bars.dedup_by_key(|b| b.t);
    if base == tf && tf < Timeframe::D1 {
        return bars;
    }
    FOREX.aggregate(Timeframe::M1, tf, &bars)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{DAY, parse_day};

    #[test]
    fn change_is_measured_from_the_right_close() {
        let day = |s| parse_day(s).unwrap() * DAY;
        let bar = |s, c| Bar::new(day(s), c, c, c, c, 1.0);
        let days = [bar("2026-03-05", 1.0), bar("2026-03-06", 2.0)];
        // Friday itself, the weekend, and Monday before its first tick.
        assert_eq!(previous_close(&days, day("2026-03-06")), Some(1.0));
        assert_eq!(previous_close(&days, day("2026-03-07")), Some(1.0));
        assert_eq!(previous_close(&days, day("2026-03-09")), Some(2.0));
        assert_eq!(previous_close(&days[..1], day("2026-03-05")), None);
    }
}
