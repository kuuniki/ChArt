//! Alert rules and Web Push delivery. Knows nothing about the server: prices come in as
//! [`Candle`]s, indicator values through the [`Market`] trait, HTTP through [`push::Transport`].
//!
//! Delivery contract, which together gives "never lost, never doubled":
//! 1. Feed live updates with [`AlertEngine::live`]. If the outcome has `needs_history`, fetch the
//!    bars and pass them to [`AlertEngine::catch_up`]; that series stays paused until you do.
//! 2. For every id in `outcome.persist`, store the alert's state and its firings in ONE
//!    transaction, and only then send. A firing's `id` is stable, so a resend replaces the
//!    notification instead of adding one.
//! 3. Also store all states now and then (every minute or so) and on shutdown. An old state only
//!    makes the next catch-up longer.

mod engine;
mod model;
mod template;
mod time;

#[cfg(feature = "push")]
pub mod push;

pub use engine::{
    AlertEngine, AlertState, Config, Firing, HistoryNeed, Market, Outcome, Side, Status,
};
pub use model::{
    Alert, Candle, Check, Condition, Direction, IndicatorRef, InvalidAlert, Op, Operand,
    ParamValue, PriceField, Reading, Repeat, SeriesKey,
};
pub use template::{PLACEHOLDERS, format_number, unknown_placeholders};
pub use time::iso_utc;
