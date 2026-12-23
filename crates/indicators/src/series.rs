use serde::{Deserialize, Serialize};

/// One candle. `t` is the open time in unix seconds, UTC. Same fields as `wickit_core::Bar`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
}

impl Bar {
    pub fn is_whole(&self) -> bool {
        [self.o, self.h, self.l, self.c]
            .iter()
            .all(|x| x.is_finite())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Open,
    High,
    Low,
    Close,
    Hl2,
    Hlc3,
    Ohlc4,
    Hlcc4,
}

impl Source {
    pub const ALL: [Source; 8] = [
        Self::Open,
        Self::High,
        Self::Low,
        Self::Close,
        Self::Hl2,
        Self::Hlc3,
        Self::Ohlc4,
        Self::Hlcc4,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::High => "high",
            Self::Low => "low",
            Self::Close => "close",
            Self::Hl2 => "hl2",
            Self::Hlc3 => "hlc3",
            Self::Ohlc4 => "ohlc4",
            Self::Hlcc4 => "hlcc4",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.as_str() == s)
    }

    pub fn of(self, b: &Bar) -> f64 {
        match self {
            Self::Open => b.o,
            Self::High => b.h,
            Self::Low => b.l,
            Self::Close => b.c,
            Self::Hl2 => (b.h + b.l) / 2.0,
            Self::Hlc3 => (b.h + b.l + b.c) / 3.0,
            Self::Ohlc4 => (b.o + b.h + b.l + b.c) / 4.0,
            Self::Hlcc4 => (b.h + b.l + b.c + b.c) / 4.0,
        }
    }
}
