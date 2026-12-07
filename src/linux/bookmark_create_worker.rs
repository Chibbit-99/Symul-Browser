//! Off-UI executor for one explicitly confirmed first bookmark creation.
//! No view, profile lookup, path, CEF callback, UI wait, or release decision.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    },
    thread,
};

use symul_bookmark_store::linux_read::{
    CreateOutcome, FirstBookmarkWriter, OwnedBookmarkDirectory,
};

use super::bookmark_create_intent::ConfirmedSave;

const QUEUED: u8 = 0;
const RUNNING: u8 = 1;
const CANCELLED: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SaveStatus {
    Idle,
    Pending,
    CancelledBeforeStart,
    UnavailableBeforeStart,
    RefusedBeforeCommit,
    CreatedAndSynced,
    CreatedDirectorySyncUnconfirmed,
    /// No conclusive receipt from an attempt that may have touched disk.
    Unverified,
}

#[derive(Clone, Copy)]
enum Completed {
    RefusedBeforeCommit,
    CreatedAndSynced,
    CreatedDirectorySyncUnconfirmed,
}

impl Completed {
    fn status(self) -> SaveStatus {
        match self {
            Self::RefusedBeforeCommit => SaveStatus::RefusedBeforeCommit,
            Self::CreatedAndSynced => SaveStatus::CreatedAndSynced,
            Self::CreatedDirectorySyncUnconfirmed => SaveStatus::CreatedDirectorySyncUnconfirmed,
        }
    }
}

/// One instance for the normal primary owner. Submission spends the slot, even
/// if worker creation fails. No retry or state inference from filesystem reads.
pub(super) struct SaveWorker {
    status: SaveStatus,
    pending: Option<Pending>,
}

impl Default for SaveWorker {
    fn default() -> Self {
        Self {
            status: SaveStatus::Idle,
            pending: None,
        }
    }
}

impl SaveWorker {
    /// Moves the non-Clone ConfirmedSave into the worker's only job. Declined
    /// duplicate input is dropped without starting a worker or changing status.
    pub(super) fn submit(&mut self, request: ConfirmedSave<OwnedBookmarkDirectory>) -> bool {
        self.start(move || Some(execute(request)))
    }

    fn start(&mut self, operation: impl FnOnce() -> Option<Completed> + Send + 'static) -> bool {
        if self.status != SaveStatus::Idle {
            return false;
        }
        // Mark spent before exposing the closure to any background thread.
        self.status = SaveStatus::Pending;
        let (pending, job) = mailbox();
        match thread::Builder::new()
            .name("symul-bookmark-create".into())
            .spawn(move || job.run(operation))
        {
            Ok(handle) => {
                // Dropping a JoinHandle detaches; no owner retains a join path.
                drop(handle);
                self.pending = Some(pending);
            }
            Err(_) => self.status = SaveStatus::UnavailableBeforeStart,
        }
        true
    }

    /// A UI tick may make at most one nonblocking read. No result contains
    /// a native handle, path, URL, error string, or filesystem data.
    pub(super) fn poll(&mut self) -> SaveStatus {
        if let Some(status) = self.pending.as_ref().and_then(Pending::poll) {
            self.pending = None;
            self.status = status;
        }
        self.status
    }

    /// Closes only the owner's receipt endpoint. If work already started,
    /// cancellation is never promised. Preserve any exact ready receipt or
    /// report Unverified; do not join, retry, or remove a staging entry.
    pub(super) fn close(mut self) -> SaveStatus {
        self.poll();
        match self.pending.take() {
            Some(pending) => pending.close(),
            None => self.status,
        }
    }
}

fn execute(request: ConfirmedSave<OwnedBookmarkDirectory>) -> Completed {
    let Ok((directory, snapshot)) = request.into_work() else {
        return Completed::RefusedBeforeCommit;
    };
    let Ok(writer) = FirstBookmarkWriter::from_confirmed_selection(directory) else {
        return Completed::RefusedBeforeCommit;
    };
    // This API reports directory sync uncertainty as success-with-uncertainty:
    // any Err is before its no-replace commit point. Never retry.
    match writer.create(&snapshot) {
        Ok(CreateOutcome::CreatedAndSynced) => Completed::CreatedAndSynced,
        Ok(CreateOutcome::CreatedDirectorySyncUnconfirmed) => {
            Completed::CreatedDirectorySyncUnconfirmed
        }
        Err(_) => Completed::RefusedBeforeCommit,
    }
}

struct Receipt {
    attempt: Arc<AtomicU8>,
    outcome: Completed,
}

struct Pending {
    attempt: Arc<AtomicU8>,
    receive: Receiver<Receipt>,
}

struct Job {
    attempt: Arc<AtomicU8>,
    send: SyncSender<Receipt>,
}

fn mailbox() -> (Pending, Job) {
    let (send, receive) = sync_channel(1);
    let attempt = Arc::new(AtomicU8::new(QUEUED));
    (
        Pending {
            attempt: Arc::clone(&attempt),
            receive,
        },
        Job { attempt, send },
    )
}

impl Job {
    fn run(self, operation: impl FnOnce() -> Option<Completed>) {
        if self
            .attempt
            .compare_exchange(QUEUED, RUNNING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        // A worker interrupted before its send drops the sender, not a
        // success marker. The synthetic test models that with None.
        if let Some(outcome) = operation() {
            let _ = self.send.try_send(Receipt {
                attempt: self.attempt,
                outcome,
            });
        }
    }
}

impl Pending {
    fn revoke_queued(&self) -> bool {
        match self
            .attempt
            .compare_exchange(QUEUED, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) | Err(CANCELLED) => true,
            Err(_) => false,
        }
    }

    fn poll(&self) -> Option<SaveStatus> {
        match self.receive.try_recv() {
            Ok(receipt)
                if Arc::ptr_eq(&self.attempt, &receipt.attempt)
                    && self.attempt.load(Ordering::Acquire) == RUNNING =>
            {
                Some(receipt.outcome.status())
            }
            Ok(_) | Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(if self.revoke_queued() {
                SaveStatus::UnavailableBeforeStart
            } else {
                SaveStatus::Unverified
            }),
        }
    }

    fn close(self) -> SaveStatus {
        if self.revoke_queued() {
            SaveStatus::CancelledBeforeStart
        } else {
            self.poll().unwrap_or(SaveStatus::Unverified)
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        // Silent teardown may prevent a still-queued job from starting. It
        // cannot revoke Running, whose physical outcome remains unproven.
        self.revoke_queued();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::atomic::AtomicBool, time::Duration};

    const BUDGET: Duration = Duration::from_secs(3);

    #[test]
    fn closing_or_dropping_before_start_prevents_the_operation() {
        let (pending, job) = mailbox();
        assert_eq!(pending.close(), SaveStatus::CancelledBeforeStart);
        job.run(|| panic!("a pre-start cancelled job must not touch the operation"));
        let (pending, job) = mailbox();
        drop(pending);
        job.run(|| panic!("abandoned queued operation must not run"));
    }

    #[test]
    fn missing_before_start_is_unavailable_not_publication_uncertainty() {
        let (pending, job) = mailbox();
        drop(job);
        assert_eq!(pending.poll(), Some(SaveStatus::UnavailableBeforeStart));
    }

    #[test]
    fn a_blocked_worker_does_not_delay_close() {
        let (entered, running) = sync_channel(1);
        let (release, wait) = sync_channel(1);
        let (pending, job) = mailbox();
        let mut owner = SaveWorker {
            status: SaveStatus::Pending,
            pending: Some(pending),
        };
        // Test owns a join handle solely for deterministic cleanup after it
        // releases the worker. SaveWorker itself owns none.
        let background = thread::spawn(move || {
            job.run(|| {
                entered.try_send(()).unwrap();
                wait.recv().ok()?;
                Some(Completed::CreatedAndSynced)
            });
        });
        if running.recv_timeout(BUDGET).is_err() {
            drop(release);
            background.join().unwrap();
            panic!("synthetic worker did not reach its blocked operation");
        }
        let in_progress = owner.poll();
        let duplicate = owner.start(|| panic!("a spent owner slot cannot start another job"));

        let (closed, observation) = sync_channel(1);
        let closer = thread::spawn(move || {
            closed.try_send(owner.close()).unwrap();
        });
        // The synthetic worker cannot complete before this receipt is read.
        let answer = observation.recv_timeout(BUDGET);
        let _ = release.try_send(());
        drop(release);
        background.join().unwrap();
        closer.join().unwrap();
        assert_eq!(in_progress, SaveStatus::Pending);
        assert!(!duplicate);
        assert_eq!(answer, Ok(SaveStatus::Unverified));
    }

    #[test]
    fn background_start_reports_a_single_terminal_receipt_and_is_spent() {
        let mut owner = SaveWorker::default();
        assert_eq!(owner.poll(), SaveStatus::Idle);
        assert!(owner.start(|| Some(Completed::RefusedBeforeCommit)));
        let deadline = std::time::Instant::now() + BUDGET;
        let status = loop {
            let status = owner.poll();
            if status != SaveStatus::Pending || std::time::Instant::now() >= deadline {
                break status;
            }
            thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(status, SaveStatus::RefusedBeforeCommit);
        assert!(!owner.start(|| panic!("terminal state must not rearm")));
        assert_eq!(owner.close(), status);
    }

    #[test]
    fn interrupted_after_synthetic_publish_is_unverified_not_saved() {
        let (pending, job) = mailbox();
        let simulated_publish = AtomicBool::new(false);
        job.run(|| {
            simulated_publish.store(true, Ordering::Release);
            None
        });
        assert!(simulated_publish.load(Ordering::Acquire));
        assert_eq!(pending.poll(), Some(SaveStatus::Unverified));
    }

    #[test]
    fn an_unrelated_or_prestart_receipt_cannot_publish_an_outcome() {
        let (pending, job) = mailbox();
        let (foreign, _) = mailbox();
        let inject = job.send.clone();
        inject
            .try_send(Receipt {
                attempt: Arc::clone(&pending.attempt),
                outcome: Completed::CreatedAndSynced,
            })
            .unwrap();
        assert_eq!(pending.poll(), None);
        job.run(|| {
            inject
                .try_send(Receipt {
                    attempt: Arc::clone(&foreign.attempt),
                    outcome: Completed::CreatedAndSynced,
                })
                .unwrap();
            assert_eq!(pending.poll(), None);
            Some(Completed::CreatedDirectorySyncUnconfirmed)
        });
        assert_eq!(
            pending.poll(),
            Some(SaveStatus::CreatedDirectorySyncUnconfirmed)
        );
    }

    #[test]
    fn each_exact_completed_outcome_stays_distinct() {
        for (result, status) in [
            (Completed::CreatedAndSynced, SaveStatus::CreatedAndSynced),
            (
                Completed::CreatedDirectorySyncUnconfirmed,
                SaveStatus::CreatedDirectorySyncUnconfirmed,
            ),
            (
                Completed::RefusedBeforeCommit,
                SaveStatus::RefusedBeforeCommit,
            ),
        ] {
            let (pending, job) = mailbox();
            job.run(|| Some(result));
            assert_eq!(pending.close(), status);
        }
    }
}
