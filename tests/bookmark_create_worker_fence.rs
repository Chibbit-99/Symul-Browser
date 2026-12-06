//! Test-only bookmark worker/close contract. No filesystem or browser APIs.
//! When staged: cargo test --test bookmark_create_worker_fence
#![cfg(test)]

use std::{
    num::NonZeroU64,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Ticket(NonZeroU64);

#[derive(Default)]
struct Tickets(u64);

impl Tickets {
    fn issue(&mut self) -> Option<Ticket> {
        let id = NonZeroU64::new(self.0.checked_add(1)?)?;
        self.0 = id.get();
        Some(Ticket(id))
    }
}

const QUEUED: u8 = 0;
const RUNNING: u8 = 1;
const CANCELLED: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome {
    CreatedAndSynced,
    CreatedDirectorySyncUnconfirmed,
    RefusedBeforePublish,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Receipt(Ticket, Outcome);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    Pending,
    NotStarted,
    Verified(Outcome),
    Unverified,
}

struct Ui {
    ticket: Ticket,
    phase: Arc<AtomicU8>,
    rx: Receiver<Receipt>,
    state: State,
}

struct Worker {
    ticket: Ticket,
    phase: Arc<AtomicU8>,
    tx: SyncSender<Receipt>,
}

fn attempt(ticket: Ticket) -> (Ui, Worker) {
    let (tx, rx) = sync_channel(1);
    let phase = Arc::new(AtomicU8::new(QUEUED));
    (
        Ui {
            ticket,
            phase: Arc::clone(&phase),
            rx,
            state: State::Pending,
        },
        Worker { ticket, phase, tx },
    )
}

impl Worker {
    /// Non-Clone single-use request. None models interruption/lost receipt.
    /// Starting the worker is not proof of a publication outcome.
    fn run(self, operate: impl FnOnce() -> Option<Outcome>) {
        if self
            .phase
            .compare_exchange(QUEUED, RUNNING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        if let Some(result) = operate() {
            // Never keep a worker alive waiting for a blocked or closed UI.
            let _ = self.tx.try_send(Receipt(self.ticket, result));
        }
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        // A disappearing UI also revokes queued work. Never touch Running.
        let _ = self.phase.compare_exchange(
            QUEUED,
            CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

impl Ui {
    /// Inspect at most one mailbox message. A stale ticket is never adopted.
    fn poll(&mut self) -> State {
        if self.state == State::Pending {
            match self.rx.try_recv() {
                Ok(Receipt(ticket, result))
                    if ticket == self.ticket && self.phase.load(Ordering::Acquire) == RUNNING =>
                {
                    self.state = State::Verified(result);
                }
                Ok(_) | Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    // The missing worker can still be provably pre-start.
                    self.state = self.cancel_or_unverified();
                }
            }
        }
        self.state
    }

    fn cancel_or_unverified(&self) -> State {
        match self.phase.compare_exchange(
            QUEUED,
            CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) | Err(CANCELLED) => State::NotStarted,
            Err(_) => State::Unverified,
        }
    }

    /// This owns the receiver only, not a thread handle. After the cancel
    /// edge, read once more on a Running attempt for a receipt already sent;
    /// an unresolved attempt stays unverified, not a promised cancellation.
    fn close(mut self) -> State {
        if self.poll() != State::Pending {
            return self.state;
        }
        if self.cancel_or_unverified() == State::NotStarted {
            return State::NotStarted;
        }
        match self.poll() {
            State::Pending => State::Unverified,
            state => state,
        }
    }
}

mod tests {
    use super::*;
    use std::{
        sync::{Barrier, atomic::AtomicBool},
        thread,
        time::Duration,
    };

    const BUDGET: Duration = Duration::from_secs(3);

    #[test]
    fn close_before_worker_start_atomically_prevents_the_operation() {
        let (mut ui, worker) = attempt(Tickets::default().issue().unwrap());
        assert_eq!(ui.poll(), State::Pending);
        assert_eq!(ui.close(), State::NotStarted);
        worker.run(|| panic!("the pre-start cancelled handler must not run"));
    }

    #[test]
    fn dropped_ui_atomically_revokes_a_job_that_has_not_started() {
        let (ui, worker) = attempt(Tickets::default().issue().unwrap());
        drop(ui);
        worker.run(|| panic!("owned work must not start after dropping the queued UI"));
    }

    #[test]
    fn worker_missing_before_start_is_not_confused_with_lost_running_receipt() {
        let (mut ui, worker) = attempt(Tickets::default().issue().unwrap());
        drop(worker);
        assert_eq!(ui.poll(), State::NotStarted);
        assert_eq!(ui.close(), State::NotStarted);
    }

    #[test]
    fn blocked_running_worker_does_not_prevent_owned_ui_from_closing() {
        let (ui, worker) = attempt(Tickets::default().issue().unwrap());
        let (entered_tx, entered_rx) = sync_channel(1);
        let (release_tx, release_rx) = sync_channel(1);
        let worker_thread = thread::spawn(move || {
            worker.run(|| {
                entered_tx.try_send(()).unwrap();
                release_rx.recv().ok()?;
                Some(Outcome::CreatedAndSynced)
            });
        });
        if entered_rx.recv_timeout(BUDGET).is_err() {
            drop(release_tx);
            worker_thread.join().unwrap();
            panic!("synthetic worker did not enter its owned operation");
        }
        let (closed_tx, closed_rx) = sync_channel(1);
        let close_thread = thread::spawn(move || {
            closed_tx.try_send(ui.close()).unwrap();
        });
        // The worker cannot finish until the test observes the close response.
        // Keep the cleanup edge live even when the close witness times out.
        let response = closed_rx.recv_timeout(BUDGET);
        let _ = release_tx.try_send(());
        drop(release_tx);
        worker_thread.join().unwrap();
        close_thread.join().unwrap();
        assert_eq!(response, Ok(State::Unverified));
    }

    #[test]
    fn publication_without_receipt_does_not_become_saved_or_cancelled() {
        let (mut ui, worker) = attempt(Tickets::default().issue().unwrap());
        let simulated_publish = AtomicBool::new(false);
        worker.run(|| {
            simulated_publish.store(true, Ordering::Release);
            None
        });
        assert!(simulated_publish.load(Ordering::Acquire));
        assert_eq!(ui.poll(), State::Unverified);
        assert_eq!(ui.close(), State::Unverified);
    }

    #[test]
    fn old_ticket_and_prestart_receipts_are_refused_and_exact_result_is_typed() {
        let mut tickets = Tickets::default();
        let old = tickets.issue().unwrap();
        let current = tickets.issue().unwrap();
        let (mut ui, worker) = attempt(current);
        worker
            .tx
            .try_send(Receipt(current, Outcome::CreatedAndSynced))
            .unwrap();
        assert_eq!(ui.poll(), State::Pending);
        // Deterministically inject one stale message while the new operation
        // is Running, then drain it before the authentic worker can finish.
        let stale_tx = worker.tx.clone();
        worker.run(|| {
            stale_tx
                .try_send(Receipt(old, Outcome::CreatedAndSynced))
                .unwrap();
            assert_eq!(ui.poll(), State::Pending);
            Some(Outcome::CreatedDirectorySyncUnconfirmed)
        });
        assert_eq!(
            ui.close(),
            State::Verified(Outcome::CreatedDirectorySyncUnconfirmed)
        );
    }

    #[test]
    fn exact_completion_receipt_preserves_each_distinct_outcome() {
        for outcome in [
            Outcome::CreatedAndSynced,
            Outcome::CreatedDirectorySyncUnconfirmed,
            Outcome::RefusedBeforePublish,
        ] {
            let (mut ui, worker) = attempt(Tickets::default().issue().unwrap());
            worker.run(|| Some(outcome));
            assert_eq!(ui.poll(), State::Verified(outcome));
            assert_eq!(ui.close(), State::Verified(outcome));
        }
    }

    #[test]
    fn explicit_cancel_and_start_race_never_report_not_started_after_operating() {
        for _ in 0..24 {
            let (ui, worker) = attempt(Tickets::default().issue().unwrap());
            let rendezvous = Arc::new(Barrier::new(2));
            let worker_gate = Arc::clone(&rendezvous);
            let worker_thread = thread::spawn(move || {
                let operated = AtomicBool::new(false);
                worker_gate.wait();
                worker.run(|| {
                    operated.store(true, Ordering::Relaxed);
                    Some(Outcome::RefusedBeforePublish)
                });
                operated.into_inner()
            });
            rendezvous.wait();
            let state = ui.close();
            assert_eq!(
                worker_thread.join().unwrap(),
                state != State::NotStarted
            );
            assert!(matches!(
                state,
                State::NotStarted | State::Unverified | State::Verified(Outcome::RefusedBeforePublish)
            ));
        }
    }

    #[test]
    fn exhausted_ticket_space_does_not_alias_any_old_request() {
        let mut tickets = Tickets(u64::MAX - 1);
        assert_eq!(tickets.issue().unwrap().0.get(), u64::MAX);
        assert!(tickets.issue().is_none());
    }
}
