//! Notices alerts that have not been watched for a while, so that nobody waits for one in vain.

use std::collections::HashMap;

use wickit_alerts::push::PushMessage;

/// Exchanges drop out for a few minutes all the time, and missed bars are looked at afterwards.
const PATIENCE: i64 = 30 * 60;

/// An alert that is on, and why it cannot be watched.
pub struct Trouble {
    pub alert: String,
    /// What it is on, such as "BTC/USD 1h".
    pub on: String,
    pub why: String,
}

#[derive(Default)]
pub struct Worries {
    /// Since when, and whether the person knows.
    known: HashMap<String, (i64, bool)>,
}

impl Worries {
    /// Takes everything that is wrong now. Returns what the person should hear, once for each alert.
    pub fn look(&mut self, now: i64, all: Vec<Trouble>) -> Option<PushMessage> {
        self.known
            .retain(|id, _| all.iter().any(|t| t.alert == *id));
        let mut news = all.into_iter().filter(|t| {
            let (since, told) = self.known.entry(t.alert.clone()).or_insert((now, false));
            let tell = !*told && *since + PATIENCE <= now;
            *told |= tell;
            tell
        });
        let first = news.next()?;
        let more = news.count();
        Some(PushMessage {
            tag: "trouble".into(),
            title: if more == 0 {
                format!("Your alert on {} is not working", first.on)
            } else {
                format!("{} of your alerts are not working", more + 1)
            },
            body: if more == 0 {
                first.why
            } else {
                format!("{}: {}", first.on, first.why)
            },
            path: "/?alerts".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trouble(alert: &str) -> Trouble {
        Trouble {
            alert: alert.into(),
            on: format!("{alert} 1h"),
            why: "The line was deleted.".into(),
        }
    }

    #[test]
    fn tells_once_and_only_when_it_lasts() {
        let mut worries = Worries::default();
        let mut look = |minute: i64, ids: &[&str]| {
            let all = ids.iter().map(|id| trouble(id)).collect();
            worries.look(minute * 60, all).map(|m| (m.title, m.body))
        };
        assert_eq!(look(0, &["BTC"]), None);
        // Fixed in time, so it starts again.
        assert_eq!(look(20, &[]), None);
        assert_eq!(look(29, &["BTC", "ETH"]), None);
        assert_eq!(look(45, &["BTC", "ETH", "SOL"]), None);
        let (title, body) = look(60, &["BTC", "ETH", "SOL"]).unwrap();
        assert_eq!(title, "2 of your alerts are not working");
        assert_eq!(body, "BTC 1h: The line was deleted.");
        assert_eq!(look(70, &["BTC", "ETH", "SOL"]), None);
        let (title, body) = look(75, &["BTC", "SOL"]).unwrap();
        assert_eq!(title, "Your alert on SOL 1h is not working");
        assert_eq!(body, "The line was deleted.");
        assert_eq!(look(500, &["BTC", "SOL"]), None);
    }
}
