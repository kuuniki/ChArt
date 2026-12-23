//! The one thread that runs the alert rules, with the indicators and scripts behind them.
//!
//! A script can nest deeply, which needs more stack than the threads that answer requests have. And
//! it can take seconds to run over a long history, while the pages still want their answers.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc,
    thread,
};

use tokio::sync::oneshot;

const STACK: usize = 32 * 1024 * 1024;

type Job = Box<dyn FnOnce() + Send>;

/// Ends when it is dropped.
pub struct Worker(mpsc::Sender<Job>);

impl Worker {
    pub fn start() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("alerts".into())
            .stack_size(STACK)
            .spawn(move || {
                for job in rx {
                    // Whoever waits for this one is told; the next one still gets its turn.
                    let _ = catch_unwind(AssertUnwindSafe(job));
                }
            })?;
        Ok(Self(tx))
    }

    /// Jobs run one after the other. None when this one failed.
    pub async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (tx, rx) = oneshot::channel();
        let job = move || {
            let _ = tx.send(job());
        };
        self.0.send(Box::new(job)).ok()?;
        rx.await.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_job_does_not_stop_the_next_one() {
        let worker = Worker::start().unwrap();
        assert_eq!(worker.run(|| 1).await, Some(1));
        let broken = worker.run(|| -> u8 { panic!("on purpose") });
        assert_eq!(broken.await, None);
        assert_eq!(worker.run(|| 2).await, Some(2));
    }
}
