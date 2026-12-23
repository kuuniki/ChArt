use std::{
    sync::atomic::{AtomicI64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

/// Milliseconds added to the real time.
static AHEAD: AtomicI64 = AtomicI64::new(0);

/// Pretends that it is `ms` now, so that tests and screenshots can happen while a market is open.
pub fn start_at(ms: i64) {
    AHEAD.store(ms - real(), Ordering::Relaxed);
}

fn real() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Unix milliseconds.
pub fn now_ms() -> i64 {
    real() + AHEAD.load(Ordering::Relaxed)
}

pub fn now() -> i64 {
    now_ms().div_euclid(1000)
}
