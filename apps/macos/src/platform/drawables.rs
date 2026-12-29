//! Only the windowed renderer uses this worker. Offscreen tools time nextDrawable directly.
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

type Drawable = Retained<ProtocolObject<dyn CAMetalDrawable>>;

// Keep AppKit and layer configuration on the UI thread. Only expose the
// CAMetalLayer operation designed for a separate render thread here.
struct Source(Retained<CAMetalLayer>);
// SAFETY: the worker holds a strong reference and only calls nextDrawable.
// No view or other layer methods cross the thread boundary.
unsafe impl Send for Source {}
struct Frame(Option<Drawable>);
// SAFETY: transfer exclusive ownership of the retained drawable to the
// submitting thread. The acquisition thread never accesses it again.
unsafe impl Send for Frame {}

impl Source {
    fn run(self, requests: Receiver<()>, frames: Sender<Frame>) {
        while requests.recv().is_ok() {
            let frame = autoreleasepool(|_| Frame(self.0.nextDrawable()));
            if frames.send(frame).is_err() {
                break;
            }
        }
    }
}

/// At most one request is outstanding. No polling or prefetch while idle.
/// The next pen batch or dirty-canvas retry consumes the response.
pub(super) struct Drawables {
    requests: Sender<()>,
    frames: Receiver<Frame>,
    pending: bool,
}
impl Drawables {
    pub(super) fn new(layer: Retained<CAMetalLayer>) -> std::io::Result<Self> {
        let source = Source(layer);
        let (requests, rx) = channel();
        let (tx, frames) = channel();
        std::thread::Builder::new()
            .name("Metal drawable".into())
            .spawn(move || source.run(rx, tx))?;
        Ok(Self {
            requests,
            frames,
            pending: false,
        })
    }

    pub(super) fn pending(&self) -> bool {
        self.pending
    }

    pub(super) fn request(&mut self) {
        if !self.pending {
            self.pending = self.requests.send(()).is_ok();
        }
    }

    pub(super) fn acquire(&mut self) -> Option<Drawable> {
        match self.frames.try_recv() {
            Ok(frame) => {
                self.pending = false;
                frame.0
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = false;
                None
            }
        }
    }
}
