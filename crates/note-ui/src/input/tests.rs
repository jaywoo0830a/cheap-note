use super::*;
use std::future::Future as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Wake};

/// A reading of nothing but a phase: all these tests need from one.
fn reading() -> Reading {
    Reading::at(Phase::Hover, Point::new(0.0, 0.0))
}

/// A reader parked on an empty queue is woken by the next batch, and nothing wakes it while the
/// queue stays empty.
///
/// This is the whole of "unlimited frames": the pump is not polled on a clock, it is woken by the
/// readings themselves, so a frame is drawn per batch rather than per timer tick.
#[test]
fn a_batch_wakes_the_task_parked_on_the_queue() {
    /// A waker that counts how many times it was woken.
    #[derive(Default)]
    struct Counting(AtomicUsize);

    impl Wake for Counting {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let inbox = PenInbox::default();
    let counting = Arc::new(Counting::default());
    let waker = Waker::from(Arc::clone(&counting));
    let context = Context::from_waker(&waker);
    let woken = || counting.0.load(Ordering::Relaxed);

    assert!(
        inbox.poll_ready(context.waker()).is_pending(),
        "an empty queue parks the reader"
    );
    assert_eq!(woken(), 0);

    inbox.push(&[reading()]);
    assert_eq!(woken(), 1, "the reading rang the bell");
    assert!(
        inbox.poll_ready(context.waker()).is_ready(),
        "and there is something to take"
    );

    let _ = inbox.take();
    assert!(inbox.poll_ready(context.waker()).is_pending());
    assert_eq!(woken(), 1, "nothing woke it in the meantime");

    // Shutdown: the queue will never be filled again, so the reader is let go by hand.
    let _ = inbox.poll_ready(context.waker());
    inbox.wake();
    assert_eq!(woken(), 2, "the parked reader was released");
}

/// A batch arrives with the readings in it, and an empty queue has not waited for anything.
#[test]
fn a_batch_reports_how_long_it_waited() {
    let inbox = PenInbox::default();
    inbox.push(&[reading(), reading()]);

    let batch = inbox.take();
    assert_eq!(batch.readings.len(), 2);
    assert!(batch.waited < Duration::from_millis(50), "queued just now");

    assert!(inbox.take().readings.is_empty(), "the queue is drained");
    assert_eq!(
        inbox.take().waited,
        Duration::ZERO,
        "nothing queued is nothing waited"
    );
}

/// A reused batch is cleared before it takes the next one, and its buffer comes back with it.
#[test]
fn a_reused_batch_does_not_keep_the_previous_readings() {
    let inbox = PenInbox::default();
    let mut batch = PenBatch::default();

    inbox.push(&[reading(), reading()]);
    inbox.take_into(&mut batch);
    assert_eq!(batch.readings.len(), 2);

    inbox.push(&[reading()]);
    inbox.take_into(&mut batch);
    assert_eq!(batch.readings.len(), 1, "the old batch was cleared");
    assert!(inbox.take().readings.is_empty(), "the queue is drained");
}

/// A waker that reads the inbox it is woken about does not deadlock it: the bell is rung with no lock
/// held.
///
/// An executor may run the woken task on this thread, and this app's task takes its batch the moment it
/// is woken — so `wake` is called by somebody who will immediately ask for the queue's lock. Rung under
/// the lock, that is a deadlock (a `Mutex` here is not reentrant), and the pen stops drawing from the
/// first batch that arrives while the pump is parked.
#[test]
fn a_waker_that_reenters_the_inbox_is_not_held_up_by_its_lock() {
    /// A waker that takes the inbox it was made for, as a task run inline would.
    struct Taking(Arc<PenInbox>, AtomicUsize);

    impl Wake for Taking {
        fn wake(self: Arc<Self>) {
            let _ = self.0.take();
            self.1.fetch_add(1, Ordering::Relaxed);
        }
    }

    let inbox = Arc::new(PenInbox::default());
    let taking = Arc::new(Taking(Arc::clone(&inbox), AtomicUsize::new(0)));
    let waker = Waker::from(Arc::clone(&taking));
    let context = Context::from_waker(&waker);

    assert!(inbox.poll_ready(context.waker()).is_pending(), "parked");

    // On another thread, so that a deadlock is a timeout rather than a test run that never ends.
    let (sender, receiver) = std::sync::mpsc::channel();
    let pushing = {
        let inbox = Arc::clone(&inbox);
        std::thread::spawn(move || {
            inbox.push(&[reading()]);
            let _ = sender.send(());
        })
    };

    receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("the push finished: the bell was rung outside the lock");
    pushing.join().expect("the pen thread stops");

    // The woken task took the batch the bell was about — so the poll after it is parked, not ready.
    assert_eq!(taking.1.load(Ordering::Relaxed), 1, "one wake, one batch");
    assert!(inbox.poll_ready(context.waker()).is_pending());
}

/// Shutdown releases a task parked on a queue that will never be filled, and the task sees it.
///
/// `wake` is rung for exactly this: an executor cannot release a task that is parked on an inbox the
/// service is about to drop, so the service rings the bell once on the way out. The test drives the
/// promise `wait` makes rather than a real executor: a poll parks, one `wake` makes the poll after it
/// ready, and it is ready with *no readings* — the whole point being that the task wakes to find its
/// view gone rather than a batch to draw.
#[test]
fn a_wake_releases_a_reader_parked_on_a_queue_that_will_never_fill() {
    /// A waker that counts, as the first test's does.
    #[derive(Default)]
    struct Counting(AtomicUsize);

    impl Wake for Counting {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let inbox = PenInbox::default();
    let counting = Arc::new(Counting::default());
    let waker = Waker::from(Arc::clone(&counting));
    let mut wait = std::pin::pin!(inbox.wait());
    let mut context = Context::from_waker(&waker);

    assert!(
        wait.as_mut().poll(&mut context).is_pending(),
        "an empty queue parks the reader"
    );

    inbox.wake();
    assert_eq!(
        counting.0.load(Ordering::Relaxed),
        1,
        "the bell was rung once"
    );
    assert!(
        wait.as_mut().poll(&mut context).is_ready(),
        "the parked reader is released without a reading"
    );
    assert!(
        inbox.take().readings.is_empty(),
        "and there is nothing to draw: the view it was waiting for is gone"
    );
}

/// The wait is measured from the *newest* reading: that is the one whose ink the user is waiting
/// to see, and the older readings of a batch are already behind it.
#[test]
fn the_wait_is_measured_from_the_newest_reading() {
    let inbox = PenInbox::default();

    inbox.push(&[reading()]);
    std::thread::sleep(Duration::from_millis(20));
    inbox.push(&[reading()]);

    let waited = inbox.take().waited;
    assert!(
        waited < Duration::from_millis(15),
        "the newest reading arrived just now, not {waited:?} ago"
    );
}

#[test]
fn a_ready_surface_wakes_the_pump_without_inventing_a_reading() {
    #[derive(Default)]
    struct Count(AtomicUsize);
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let inbox = PenInbox::default();
    let calls = Arc::new(Count::default());
    let waker = Waker::from(calls.clone());
    let mut batch = PenBatch::default();
    assert!(inbox.poll_ready(&waker).is_pending());
    inbox.frame_ready();
    inbox.frame_ready();
    assert_eq!(calls.0.load(Ordering::Relaxed), 1);
    assert!(inbox.poll_ready(&waker).is_ready());
    assert!(inbox.take_into(&mut batch));
    assert!(batch.readings.is_empty());
    assert_eq!(batch.waited, Duration::ZERO);
    assert!(inbox.poll_ready(&waker).is_pending());

    inbox.push(&[reading()]);
    inbox.frame_ready();
    inbox.push(&[reading()]);
    assert!(inbox.take_into(&mut batch));
    assert_eq!(batch.readings.len(), 2);
    assert!(inbox.poll_ready(&waker).is_pending());
    inbox.wake();
    inbox.frame_ready();
    assert!(!inbox.take_into(&mut batch));
    assert!(batch.readings.is_empty());
}
