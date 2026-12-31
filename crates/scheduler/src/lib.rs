use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pith_common::{ErrorCode, PithError, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// Lifecycle state of a scheduled inference request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    Queued,
    Running,
    Completed,
    Cancelled,
    TimedOut,
    Failed,
}

/// Conservative single-model scheduler settings (multi-slot architected for later).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SchedulerConfig {
    pub max_queue_depth: usize,
    pub request_timeout: Duration,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            max_queue_depth: 16,
            request_timeout: Duration::from_secs(300),
        }
    }
}

/// Live snapshot of scheduler queue counters.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SchedulerSnapshot {
    pub max_queue_depth: usize,
    pub queued: usize,
    pub running: usize,
    pub peak_queue_depth: usize,
    pub completed: u64,
    pub cancelled: u64,
    pub timed_out: u64,
    pub failed: u64,
}

/// Coordinates access to the active inference model with a bounded queue,
/// single active slot, timeout enforcement, and clean cancellation.
#[derive(Debug, Clone)]
pub struct RequestScheduler {
    config: SchedulerConfig,
    execution_slot: Arc<Semaphore>,
    queued: Arc<AtomicUsize>,
    running: Arc<AtomicUsize>,
    peak_queue_depth: Arc<AtomicUsize>,
    completed: Arc<AtomicU64>,
    cancelled: Arc<AtomicU64>,
    timed_out: Arc<AtomicU64>,
    failed: Arc<AtomicU64>,
}

impl RequestScheduler {
    pub fn new(config: SchedulerConfig) -> Self {
        Self {
            config,
            execution_slot: Arc::new(Semaphore::new(1)),
            queued: Arc::new(AtomicUsize::new(0)),
            running: Arc::new(AtomicUsize::new(0)),
            peak_queue_depth: Arc::new(AtomicUsize::new(0)),
            completed: Arc::new(AtomicU64::new(0)),
            cancelled: Arc::new(AtomicU64::new(0)),
            timed_out: Arc::new(AtomicU64::new(0)),
            failed: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn snapshot(&self) -> SchedulerSnapshot {
        SchedulerSnapshot {
            max_queue_depth: self.config.max_queue_depth,
            queued: self.queued.load(Ordering::Relaxed),
            running: self.running.load(Ordering::Relaxed),
            peak_queue_depth: self.peak_queue_depth.load(Ordering::Relaxed),
            completed: self.completed.load(Ordering::Relaxed),
            cancelled: self.cancelled.load(Ordering::Relaxed),
            timed_out: self.timed_out.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
        }
    }

    /// Acquires the exclusive inference slot, respecting queue bounds, timeout,
    /// and cancellation token.
    pub async fn acquire(&self, cancel: &CancellationToken) -> Result<ScheduledPermit> {
        let current_queued = self.queued.fetch_add(1, Ordering::SeqCst) + 1;
        if current_queued > self.config.max_queue_depth {
            self.queued.fetch_sub(1, Ordering::SeqCst);
            self.failed.fetch_add(1, Ordering::Relaxed);
            return Err(PithError::new(
                ErrorCode::QueueFull,
                format!(
                    "inference queue is full (max depth {})",
                    self.config.max_queue_depth
                ),
            )
            .with_hint("wait for active requests to finish or raise runtime.max_queue_depth"));
        }

        // Update peak queue watermark.
        let mut peak = self.peak_queue_depth.load(Ordering::Relaxed);
        while current_queued > peak {
            match self.peak_queue_depth.compare_exchange_weak(
                peak,
                current_queued,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => peak = actual,
            }
        }

        let acquire_fut = tokio::time::timeout(
            self.config.request_timeout,
            self.execution_slot.clone().acquire_owned(),
        );

        let permit_res = tokio::select! {
            _ = cancel.cancelled() => {
                self.queued.fetch_sub(1, Ordering::SeqCst);
                self.cancelled.fetch_add(1, Ordering::Relaxed);
                return Err(PithError::new(ErrorCode::Cancelled, "request cancelled while queued"));
            }
            res = acquire_fut => res,
        };

        self.queued.fetch_sub(1, Ordering::SeqCst);

        match permit_res {
            Ok(Ok(permit)) => {
                self.running.fetch_add(1, Ordering::SeqCst);
                Ok(ScheduledPermit {
                    _permit: permit,
                    scheduler: self.clone(),
                    finalized: false,
                })
            }
            Ok(Err(_)) => {
                self.failed.fetch_add(1, Ordering::Relaxed);
                Err(PithError::new(
                    ErrorCode::InternalError,
                    "scheduler semaphore closed unexpectedly",
                ))
            }
            Err(_) => {
                self.timed_out.fetch_add(1, Ordering::Relaxed);
                Err(PithError::new(
                    ErrorCode::RequestTimeout,
                    "request timed out waiting in scheduler queue",
                ))
            }
        }
    }
}

/// RAII permit guaranteeing slot release and accurate metric accounting.
#[derive(Debug)]
pub struct ScheduledPermit {
    _permit: tokio::sync::OwnedSemaphorePermit,
    scheduler: RequestScheduler,
    finalized: bool,
}

impl ScheduledPermit {
    pub fn mark_completed(mut self) {
        self.scheduler.completed.fetch_add(1, Ordering::Relaxed);
        self.finalized = true;
    }

    pub fn mark_cancelled(mut self) {
        self.scheduler.cancelled.fetch_add(1, Ordering::Relaxed);
        self.finalized = true;
    }

    pub fn mark_failed(mut self) {
        self.scheduler.failed.fetch_add(1, Ordering::Relaxed);
        self.finalized = true;
    }
}

impl Drop for ScheduledPermit {
    fn drop(&mut self) {
        self.scheduler.running.fetch_sub(1, Ordering::SeqCst);
        if !self.finalized {
            self.scheduler.cancelled.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn enforces_bounded_queue_and_tracks_cancellation() {
        let sched = RequestScheduler::new(SchedulerConfig {
            max_queue_depth: 1,
            request_timeout: Duration::from_secs(2),
        });
        let cancel = CancellationToken::new();

        let p1 = sched.acquire(&cancel).await.expect("first slot");
        assert_eq!(sched.snapshot().running, 1);

        // Queue depth limit is 1; a concurrent waiter fills it then overflows.
        let sched_clone = sched.clone();
        let c2 = CancellationToken::new();
        let c2_inner = c2.clone();
        let waiter = tokio::spawn(async move { sched_clone.acquire(&c2_inner).await });
        tokio::time::sleep(Duration::from_millis(20)).await;

        let overflow = sched.acquire(&cancel).await.expect_err("queue full");
        assert_eq!(overflow.code, ErrorCode::QueueFull);

        c2.cancel();
        let waiter_err = waiter.await.expect("join").expect_err("cancelled");
        assert_eq!(waiter_err.code, ErrorCode::Cancelled);

        p1.mark_completed();
        let snap = sched.snapshot();
        assert_eq!(snap.running, 0);
        assert_eq!(snap.queued, 0);
        assert_eq!(snap.completed, 1);
        assert_eq!(snap.cancelled, 1);
        assert_eq!(snap.failed, 1);
    }
}
