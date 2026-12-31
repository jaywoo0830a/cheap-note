//! Only the windowed renderer uses this worker. Offscreen tools time nextDrawable directly.
use note_ui::input::PenInbox;
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use std::sync::{
    mpsc::{channel, Receiver, Sender},
    Arc, Mutex, Weak,
};

type Drawable = Retained<ProtocolObject<dyn CAMetalDrawable>>;

// Keep AppKit and layer configuration on the UI thread. Only expose the
// CAMetalLayer operation designed for a separate render thread here.
struct Source(Retained<CAMetalLayer>);
// SAFETY: the worker holds a strong reference and only calls nextDrawable.
// No view or other layer methods cross the thread boundary.
unsafe impl Send for Source {}
#[derive(Default)]
struct Frame(Option<Drawable>);
// SAFETY: transfer exclusive ownership of the retained drawable to the
// submitting thread. The acquisition thread never accesses it again.
unsafe impl Send for Frame {}

/// A single in-flight request. Registering a retry and checking the reply
/// share a lock so a drawable arriving between the two cannot lose a wake.
/// The worker never holds this lock while calling Metal or waking the UI.
#[derive(Default)]
struct Reply<T> {
    value: Option<T>,
    waiting: bool,
}

impl<T> Reply<T> {
    fn send(&mut self, value: T) -> bool {
        self.value = Some(value);
        std::mem::take(&mut self.waiting)
    }

    fn take(&mut self) -> Option<T> {
        self.waiting = self.value.is_none();
        self.value.take()
    }
}

type Slot = Mutex<Reply<Frame>>;

impl Source {
    fn run(self, requests: Receiver<Weak<Slot>>, inbox: Arc<PenInbox>) {
        while let Ok(request) = requests.recv() {
            let frame = autoreleasepool(|_| Frame(self.0.nextDrawable()));
            // A window can be hidden or closed while nextDrawable blocks.
            let Some(slot) = request.upgrade() else {
                continue;
            };
            let valid = frame.0.is_some();
            let wake = slot.lock().unwrap().send(frame);
            if wake && valid {
                inbox.frame_ready();
            }
        }
    }
}

/// At most one request is outstanding. A prefetch alone cannot trigger a draw.
pub(super) struct Drawables {
    requests: Sender<Weak<Slot>>,
    slot: Arc<Slot>,
    pending: bool,
}
impl Drawables {
    pub(super) fn new(
        layer: Retained<CAMetalLayer>,
        inbox: Arc<PenInbox>,
    ) -> std::io::Result<Self> {
        let source = Source(layer);
        let (requests, rx) = channel();
        std::thread::Builder::new()
            .name("Metal drawable".into())
            .spawn(move || source.run(rx, inbox))?;
        Ok(Self {
            requests,
            slot: Arc::default(),
            pending: false,
        })
    }

    pub(super) fn pending(&self) -> bool {
        self.pending
    }

    pub(super) fn request(&mut self) {
        if !self.pending {
            self.pending = self.requests.send(Arc::downgrade(&self.slot)).is_ok();
        }
    }

    pub(super) fn retire(&mut self) {
        if self.pending {
            // Drop any ready drawable and invalidate in-flight replies.
            self.slot = Arc::default();
            self.pending = false;
        }
    }

    pub(super) fn acquire(&mut self) -> Option<Drawable> {
        let frame = self.slot.lock().unwrap().take()?;
        self.pending = false;
        frame.0
    }
}

#[test]
fn only_a_waiting_frame_needs_a_wake() {
    let mut slot = Reply::default();
    // A prefetch finishes before the next packet. No extra frame.
    assert!(!slot.send(1));
    assert_eq!(slot.take(), Some(1));
    // Several missed attempts for a single request still need only one wake.
    assert_eq!(slot.take(), None);
    assert_eq!(slot.take(), None);
    assert!(slot.send(2));
    assert_eq!(slot.take(), Some(2));
    assert!(!slot.send(3));
}

#[test]
fn hiding_releases_both_ready_and_in_flight_prefetches() {
    let (requests, rx) = channel();
    let mut source = Drawables {
        requests,
        slot: Arc::default(),
        pending: false,
    };
    source.request();
    source.request();
    let first = rx.try_recv().unwrap();
    assert!(rx.try_recv().is_err());
    source.retire();
    assert!(first.upgrade().is_none());
    assert!(!source.pending());

    source.request();
    let next = rx.try_recv().unwrap();
    next.upgrade().unwrap().lock().unwrap().send(Frame(None));
    source.retire();
    assert!(next.upgrade().is_none());
    assert!(!source.pending());
}
