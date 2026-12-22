//! Market data that needs an account: US stocks from Alpaca, forex, gold and oil from OANDA or
//! Capital.com. See `NOTES.md` for limits, licences and how this joins the server.

mod calendar;
mod clock;
mod drive;
mod market;
mod mirror;
mod net;
mod ticks;
mod vault;

pub mod alpaca;
pub mod capital;
pub mod oanda;

pub use calendar::{Calendar, Hours, UsDays};
pub use clock::{Now, system};
pub use market::{Coverage, History, MarketFeed, Span, TestReport};
pub use mirror::*;
pub use vault::{Credentials, Field, FileVault, KeyStatus, MemoryVault, Secrets, VaultError};
