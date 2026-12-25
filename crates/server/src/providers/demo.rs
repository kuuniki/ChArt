//! Synthetic market for UI work and tests. The price is a fixed function of time, so history,
//! live ticks and restarts all agree.

use std::{collections::BTreeSet, time::Duration};

use async_trait::async_trait;
use tokio::{
    sync::{mpsc, watch},
    time::MissedTickBehavior,
};
use wickit_core::{Bar, Timeframe};

use super::{
    LiveEvent, Provider, ProviderError, ProviderInfo, Result, State, Sub, SymbolInfo,
    names::name_of,
};
use crate::clock::now_ms;

const TICK: Duration = Duration::from_millis(250);
/// 2^27 s is a little over four years.
const OCTAVES: u32 = 28;
const DAY: i64 = 86_400;

struct Coin {
    native: &'static str,
    price: f64,
    tick: f64,
    /// Unix seconds.
    listed: i64,
    /// Units per second.
    volume: f64,
}

const fn coin(native: &'static str, price: f64, tick: f64, listed_day: i64, volume: f64) -> Coin {
    Coin {
        native,
        price,
        tick,
        listed: listed_day * DAY,
        volume,
    }
}

/// Listing days are days since the epoch: 16436 is 2015-01-01, 20600 is 2026-05-27.
const COINS: [Coin; 16] = [
    coin("BTC-USD", 64_000.0, 0.01, 16_436, 0.12),
    coin("ETH-USD", 3_100.0, 0.01, 16_940, 1.8),
    coin("SOL-USD", 145.0, 0.01, 18_800, 22.0),
    coin("XRP-USD", 0.62, 0.0001, 17_900, 9_000.0),
    coin("ADA-USD", 0.45, 0.0001, 18_700, 7_000.0),
    coin("DOGE-USD", 0.13, 0.00001, 18_780, 40_000.0),
    coin("AVAX-USD", 32.0, 0.01, 18_890, 60.0),
    coin("LINK-USD", 14.5, 0.001, 18_070, 90.0),
    coin("LTC-USD", 78.0, 0.01, 17_030, 15.0),
    coin("DOT-USD", 6.4, 0.001, 18_790, 200.0),
    coin("SUI-USD", 1.7, 0.0001, 19_480, 1_500.0),
    coin("PEPE-USD", 0.000_011, 0.000_000_01, 19_850, 90_000_000.0),
    coin("HYPE-USD", 28.0, 0.001, 20_600, 70.0),
    coin("BTC-EUR", 59_000.0, 0.01, 16_550, 0.03),
    coin("ETH-EUR", 2_850.0, 0.01, 17_310, 0.5),
    coin("ETH-BTC", 0.048, 0.000_01, 16_945, 0.6),
];

fn hash(seed: u64, n: i64) -> f64 {
    let mut x = seed ^ (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

/// Smooth noise in -1..1 that takes a new value every `period` ms.
fn noise(seed: u64, period: i64, ms: i64) -> f64 {
    let ms = ms + (seed % period as u64) as i64;
    let cell = ms.div_euclid(period);
    let x = ms.rem_euclid(period) as f64 / period as f64;
    let (a, b) = (hash(seed, cell), hash(seed, cell + 1));
    a + (b - a) * x * x * (3.0 - 2.0 * x)
}

struct Path {
    seed: u64,
    coin: &'static Coin,
}

impl Path {
    fn of(native: &str) -> Option<Self> {
        let i = COINS.iter().position(|c| c.native == native)?;
        Some(Self {
            seed: (i as u64 + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93),
            coin: &COINS[i],
        })
    }

    fn price(&self, ms: i64) -> f64 {
        let mut sum = 0.0;
        for i in 0..OCTAVES {
            let period = 1_000i64 << i;
            // Amplitude grows with the square root of time, like a random walk.
            let amp = 0.022 * (period as f64 / 86_400_000.0).sqrt();
            sum += amp * noise(self.seed.wrapping_add(u64::from(i) * 7919), period, ms);
        }
        let raw = self.coin.price * sum.exp();
        let ticks = (raw / self.coin.tick).round().max(1.0);
        // Dividing by the inverse avoids 0.30000000000000004 style prices.
        ticks / (1.0 / self.coin.tick).round()
    }

    /// Units per second, averaged around `ms`.
    fn flow(&self, ms: i64, period: i64) -> f64 {
        let n = |p: i64, k: u64| noise(self.seed ^ (k * 104_729), p, ms);
        let swing = 0.5 * n(DAY * 1000, 1) + 0.6 * n(4 * 3_600_000, 2) + 0.7 * n(period, 3);
        self.coin.volume * swing.exp()
    }

    fn bar(&self, t: i64, tf: Timeframe, now: i64) -> Bar {
        let size = tf.secs() * 1000;
        let start = t * 1000;
        let end = (start + size).min(now + 1);
        // One-minute bars see every live tick; longer ones are sampled.
        let samples = if tf == Timeframe::M1 { 240 } else { 180 };
        let step = size / samples;
        let mut bar = Bar::from_trade(t, self.price(start), 0.0);
        let mut ms = start + step;
        while ms < end {
            let p = self.price(ms);
            bar.h = bar.h.max(p);
            bar.l = bar.l.min(p);
            bar.c = p;
            ms += step;
        }
        let mid = start + size / 2;
        bar.v = self.flow(mid, size) * (end - start) as f64 / 1000.0;
        bar
    }
}

pub struct Demo {
    info: ProviderInfo,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            info: ProviderInfo {
                hours: super::Hours::Always,
                volume: super::Volume::Exchange,
                id: "demo",
                name: "Demo data",
                notes: "Made-up prices for trying out the interface. Not a real market.",
                native: &[
                    Timeframe::M1,
                    Timeframe::M5,
                    Timeframe::M15,
                    Timeframe::H1,
                    Timeframe::D1,
                ],
                page: 300,
                deep: true,
            },
        }
    }
}

fn history(native: &str, tf: Timeframe, before: Option<i64>, limit: usize) -> Result<Vec<Bar>> {
    let path = Path::of(native).ok_or(ProviderError::UnknownSymbol)?;
    let now = now_ms();
    let newest = tf.next_bucket(now / 1000);
    let end = before.map_or(newest, |b| tf.ceil(b).min(newest));
    let start = (end - limit as i64 * tf.secs()).max(tf.ceil(path.coin.listed));
    Ok((start..end)
        .step_by(tf.secs() as usize)
        .map(|t| path.bar(t, tf, now))
        .collect())
}

#[async_trait]
impl Provider for Demo {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        Ok(COINS
            .iter()
            .map(|c| {
                let (base, quote) = c.native.split_once('-').unwrap();
                SymbolInfo {
                    id: format!("demo:{}", c.native),
                    provider: "demo".into(),
                    base: base.into(),
                    quote: quote.into(),
                    name: name_of(base),
                    tick: c.tick,
                    kind: "crypto".into(),
                    volume: None,
                    busier: None,
                }
            })
            .collect())
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        let native = native.to_owned();
        tokio::task::spawn_blocking(move || history(&native, tf, before, limit))
            .await
            .map_err(|e| ProviderError::Unexpected(e.to_string()))?
    }

    async fn run(&self, mut wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut current: BTreeSet<Sub> = BTreeSet::new();
        let mut state = State::Idle;
        let mut last_ms = now_ms();
        let mut round = 0u64;
        loop {
            tokio::select! {
                changed = wanted.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let next = wanted.borrow_and_update().clone();
                    let new_state = if next.is_empty() { State::Idle } else { State::Live };
                    if new_state != state {
                        state = new_state;
                        if out.send(LiveEvent::Status { state }).await.is_err() {
                            return;
                        }
                    }
                    for sub in next.difference(&current).filter(|s| s.tf.is_some()) {
                        let event = LiveEvent::Subscribed { native: sub.native.clone(), tf: sub.tf };
                        if out.send(event).await.is_err() {
                            return;
                        }
                    }
                    current = next;
                }
                _ = tick.tick(), if !current.is_empty() => {
                    round += 1;
                    // Snapping to the tick grid keeps one-minute bars identical to history.
                    let ms = now_ms() / 250 * 250;
                    let elapsed = (ms - last_ms).clamp(0, 1000);
                    last_ms = ms;
                    if elapsed == 0 {
                        continue;
                    }
                    let mut natives: Vec<(&str, bool)> = Vec::new();
                    for sub in &current {
                        match natives.last_mut() {
                            Some((n, chart)) if *n == sub.native => *chart |= sub.tf.is_some(),
                            _ => natives.push((&sub.native, sub.tf.is_some())),
                        }
                    }
                    for (native, chart) in natives {
                        let Some(path) = Path::of(native) else { continue };
                        let price = path.price(ms);
                        if chart {
                            let event = LiveEvent::Trade {
                                native: native.to_owned(),
                                time: ms,
                                price,
                                size: path.flow(ms, 60_000) * elapsed as f64 / 1000.0,
                                id: round,
                            };
                            if out.send(event).await.is_err() {
                                return;
                            }
                        }
                        if round.is_multiple_of(4) {
                            let event = LiveEvent::Quote {
                                native: native.to_owned(),
                                last: price,
                                open24h: path.price(ms - DAY * 1000),
                            };
                            if out.send(event).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_stable_and_sane() {
        let before = Some(1_760_000_000);
        for c in &COINS {
            let a = history(c.native, Timeframe::H1, before, 400).unwrap();
            assert_eq!(a, history(c.native, Timeframe::H1, before, 400).unwrap());
            assert!(a.iter().all(Bar::is_sane), "{}", c.native);
            assert!(a.windows(2).all(|w| w[1].t - w[0].t == 3600));
        }
    }

    #[test]
    fn history_ends_at_the_listing() {
        let bars = history("HYPE-USD", Timeframe::D1, None, 5000).unwrap();
        assert_eq!(bars[0].t, 20_600 * DAY);
        assert!(bars.len() < 5000);
        let older = history("HYPE-USD", Timeframe::D1, Some(20_600 * DAY), 10).unwrap();
        assert!(older.is_empty());
    }

    #[test]
    fn unknown_symbol() {
        assert_eq!(
            history("NOPE-USD", Timeframe::H1, None, 5),
            Err(ProviderError::UnknownSymbol)
        );
    }
}
