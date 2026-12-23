//! Keeps one upstream connection alive: waits for keys and for something to watch, reconnects.

use std::{collections::BTreeSet, time::Duration};

use async_trait::async_trait;
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

use super::{Backoff, LiveEvent, Provider, State, Sub};
use crate::vault::{Credentials, Secrets};

/// How long to leave a service alone that refused our keys. Changing the keys ends the wait.
const REFUSED: Duration = Duration::from_secs(600);

pub type Wanted = watch::Receiver<BTreeSet<Sub>>;
pub type Out = mpsc::Sender<LiveEvent>;

pub enum End {
    /// We are shutting down.
    Stop,
    /// Nobody wants anything any more.
    Idle,
    Lost(String),
    /// Trying again soon is pointless. The text is for the user.
    Refused(String),
}

/// The receiving side is gone.
pub struct Gone;

impl From<Gone> for End {
    fn from(_: Gone) -> Self {
        Self::Stop
    }
}

pub async fn emit(out: &Out, event: LiveEvent) -> Result<(), Gone> {
    out.send(event).await.map_err(|_| Gone)
}

#[async_trait]
pub trait Session: Provider {
    async fn session(&self, keys: &Secrets, wanted: &mut Wanted, out: &Out) -> End;
}

pub async fn drive(
    feed: &impl Session,
    vault: &dyn Credentials,
    mut backoff: Backoff,
    mut wanted: Wanted,
    out: Out,
) {
    let _ = keep(feed, vault, &mut backoff, &mut wanted, &out).await;
}

async fn keep(
    feed: &impl Session,
    vault: &dyn Credentials,
    backoff: &mut Backoff,
    wanted: &mut Wanted,
    out: &Out,
) -> Result<(), Gone> {
    let (id, name) = (feed.info().id, feed.info().name);
    let fields = feed.key_form().map_or(&[][..], |form| form.fields);
    let mut changes = vault.changes();
    let status = |state| emit(out, LiveEvent::Status { state });
    let notice = |message| {
        emit(
            out,
            LiveEvent::Notice {
                native: None,
                message,
            },
        )
    };
    loop {
        wanted.wait_for(|w| !w.is_empty()).await.map_err(|_| Gone)?;
        changes.mark_unchanged();
        let keys = match vault.get(id) {
            Ok(Some(keys)) if keys.check(fields).is_ok() => keys,
            other => {
                status(State::Idle).await?;
                notice(Some(match other {
                    Err(e) => e.to_string(),
                    Ok(_) => format!("Add your {name} keys in Settings to see live prices."),
                }))
                .await?;
                tokio::select! {
                    r = changes.changed() => r.map_err(|_| Gone)?,
                    () = out.closed() => return Err(Gone),
                    () = closed(wanted) => return Err(Gone),
                }
                notice(None).await?;
                continue;
            }
        };
        status(if backoff.is_down() {
            State::Down
        } else {
            State::Connecting
        })
        .await?;
        let started = Instant::now();
        let end = {
            let mut session = feed.session(&keys, wanted, out);
            loop {
                tokio::select! {
                    end = &mut session => break Some(end),
                    r = changes.changed() => {
                        r.map_err(|_| Gone)?;
                        if !matches!(vault.get(id), Ok(Some(now)) if now == keys) {
                            break None;
                        }
                    }
                }
            }
        };
        let wait = match end {
            Some(End::Stop) => return Err(Gone),
            Some(End::Idle) => {
                backoff.reset();
                status(State::Idle).await?;
                continue;
            }
            // Other keys: start over at once.
            None => {
                backoff.reset();
                notice(None).await?;
                continue;
            }
            Some(End::Lost(why)) => {
                if started.elapsed() > Duration::from_secs(60) {
                    backoff.reset();
                }
                let wait = backoff.delay();
                tracing::warn!(provider = id, reason = %why, retry_ms = wait.as_millis() as u64, "feed lost");
                status(if backoff.is_down() {
                    State::Down
                } else {
                    State::Connecting
                })
                .await?;
                wait
            }
            Some(End::Refused(message)) => {
                tracing::warn!(provider = id, reason = %message, "feed refused");
                status(State::Down).await?;
                notice(Some(message)).await?;
                REFUSED
            }
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            r = changes.changed() => {
                r.map_err(|_| Gone)?;
                backoff.reset();
                notice(None).await?;
            }
            () = out.closed() => return Err(Gone),
        }
    }
}

async fn closed(wanted: &mut Wanted) {
    while wanted.changed().await.is_ok() {}
}

/// Decides which symbols may use a limited number of live slots. Symbols that have one keep it.
#[derive(Debug)]
pub struct Slots {
    cap: usize,
    live: Vec<String>,
    /// Refused for good: the service does not know them.
    bad: BTreeSet<String>,
    over: BTreeSet<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Change {
    pub add: Vec<String>,
    pub remove: Vec<String>,
    /// Newly left out for lack of room.
    pub over: Vec<String>,
}

impl Slots {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            live: Vec::new(),
            bad: BTreeSet::new(),
            over: BTreeSet::new(),
        }
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    pub fn live(&self) -> &[String] {
        &self.live
    }

    /// `wanted` in order of importance.
    pub fn update(&mut self, wanted: &[String]) -> Change {
        let mut change = Change::default();
        self.live.retain(|s| {
            let keep = wanted.contains(s);
            if !keep {
                change.remove.push(s.clone());
            }
            keep
        });
        self.over.retain(|s| wanted.contains(s));
        for symbol in wanted {
            if self.live.contains(symbol) || self.bad.contains(symbol) {
                continue;
            }
            if self.live.len() < self.cap {
                self.over.remove(symbol);
                self.live.push(symbol.clone());
                change.add.push(symbol.clone());
            } else if self.over.insert(symbol.clone()) {
                change.over.push(symbol.clone());
            }
        }
        change
    }

    /// The service would not take `symbol`. With `full`, because its own limit is lower than ours.
    pub fn refuse(&mut self, symbol: &str, full: bool) {
        self.live.retain(|s| s != symbol);
        if full {
            self.cap = self.live.len();
            self.over.insert(symbol.to_owned());
        } else {
            self.bad.insert(symbol.to_owned());
        }
    }
}

/// The symbols in `wanted`: those on charts first, then those only in the watchlist.
pub fn by_importance(wanted: &BTreeSet<Sub>, symbol: impl Fn(&str) -> String) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for charts in [true, false] {
        for sub in wanted.iter().filter(|s| s.tf.is_some() == charts) {
            let s = symbol(&sub.native);
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &str) -> Vec<String> {
        names.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn slots_are_sticky_and_refill() {
        let mut slots = Slots::new(2);
        let c = slots.update(&list("b c d"));
        assert_eq!((c.add, c.over), (list("b c"), list("d")));
        // A more important newcomer does not push anyone out, and is only reported once.
        let c = slots.update(&list("a b c d"));
        assert_eq!((c.add, c.over), (list(""), list("a")));
        assert_eq!(slots.update(&list("a b c d")), Change::default());
        let c = slots.update(&list("a c d"));
        assert_eq!((c.add, c.remove), (list("a"), list("b")));
        assert_eq!(slots.live(), list("c a"));
    }

    #[test]
    fn a_lower_limit_is_learned() {
        let mut slots = Slots::new(30);
        slots.update(&list("a b c"));
        slots.refuse("c", true);
        assert_eq!(slots.cap(), 2);
        assert_eq!(slots.update(&list("a b c")), Change::default());
        assert_eq!(slots.update(&list("a c")).add, list("c"));
        slots.refuse("a", false);
        assert_eq!(slots.update(&list("a c")), Change::default());
    }

    #[test]
    fn charts_come_before_the_watchlist() {
        let sub = |native: &str, tf| Sub {
            native: native.into(),
            tf,
        };
        let wanted = BTreeSet::from([
            sub("A", None),
            sub("Z", Some(wickit_core::Timeframe::H1)),
            sub("Z", None),
        ]);
        assert_eq!(by_importance(&wanted, str::to_owned), list("Z A"));
    }
}
