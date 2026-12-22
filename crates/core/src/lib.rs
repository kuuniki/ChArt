//! Pure types and maths shared by the server and, later, the browser. No I/O.

mod bar;
mod timeframe;

pub use bar::{Bar, aggregate};
pub use timeframe::{Timeframe, UnknownTimeframe};
