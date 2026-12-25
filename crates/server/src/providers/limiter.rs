use std::{sync::Mutex, time::Duration};

use tokio::time::Instant;

/// Spaces requests out, letting a short burst through first.
pub struct Limiter {
    every: Duration,
    burst: u32,
    next: Mutex<Instant>,
}

impl Limiter {
    pub fn new(every: Duration, burst: u32) -> Self {
        Self {
            every,
            burst,
            next: Mutex::new(Instant::now()),
        }
    }

    /// Like [`Self::new`], with the burst there from the start instead of earned by waiting.
    pub fn ready(every: Duration, burst: u32) -> Self {
        let limiter = Self::new(every, burst);
        let now = Instant::now();
        *limiter.next.lock().unwrap() = now.checked_sub(every * burst).unwrap_or(now);
        limiter
    }

    pub async fn wait(&self) {
        let at = {
            let mut next = self.next.lock().unwrap();
            let now = Instant::now();
            // Unused time earns at most `burst` immediate requests.
            let slot = (*next).max(now.checked_sub(self.every * self.burst).unwrap_or(now));
            *next = slot + self.every;
            slot
        };
        tokio::time::sleep_until(at).await;
    }

    /// Holds everyone back after the exchange complained.
    pub fn pause(&self, by: Duration) {
        let mut next = self.next.lock().unwrap();
        *next = (*next).max(Instant::now() + by);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn bursts_then_spaces_out() {
        tokio::time::advance(Duration::from_secs(60)).await;
        let limiter = Limiter::new(Duration::from_secs(1), 3);
        tokio::time::advance(Duration::from_secs(60)).await;
        let start = Instant::now();
        for _ in 0..4 {
            limiter.wait().await;
        }
        assert_eq!(start.elapsed().as_secs(), 0);
        limiter.wait().await;
        limiter.wait().await;
        assert_eq!(start.elapsed().as_secs(), 2);
        limiter.pause(Duration::from_secs(10));
        limiter.wait().await;
        assert!(start.elapsed().as_secs() >= 12);
    }
}
