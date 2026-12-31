//! AppKit moves the custom mouse image at pointer speed, independently of
//! Metal presentation. Tablet poses and oversized erasers are drawn on the
//! canvas, with a transparent system cursor once the mark is submitted.
//!
//! GPUI installs cursor rects over the view. Suspend them while we own the
//! pointer and answer cursor updates with the active image. On release,
//! restore the rects so AppKit can choose a hand or I-beam over controls.

mod image;

use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use block2::RcBlock;
use note_ui::platform::SystemPointer;
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{NSCursor, NSEvent, NSEventMask, NSImage, NSView, NSWindow};
use objc2_foundation::{NSPoint, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use image::Images;
use note_ui::cursor::Ghost;

// The monitor and the pointer hook both run on the main thread.
type ActiveCursor = Rc<RefCell<Option<Retained<NSCursor>>>>;

pub struct SystemCursor {
    window: Weak<NSWindow>,
    suspended_rects: bool,
    ghost: Arc<Ghost>,
    images: Images,
    transparent: Retained<NSCursor>,
    active: ActiveCursor,
    monitor: Option<Retained<AnyObject>>,
}

impl SystemCursor {
    pub fn install(window: &gpui_kit::Window, ghost: Arc<Ghost>) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI owns this live content view on the main thread.
        let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?;
        let active = ActiveCursor::default();
        let monitor = watch_cursor_updates(Rc::clone(&active), Weak::from_retained(&window));
        let empty = NSImage::initWithSize(NSImage::alloc(), NSSize::new(1.0, 1.0));

        Some(SystemCursor {
            window: Weak::from_retained(&window),
            suspended_rects: false,
            ghost,
            images: Images::default(),
            transparent: NSCursor::initWithImage_hotSpot(NSCursor::alloc(), &empty, NSPoint::ZERO),
            active,
            monitor,
        })
    }

    fn restore(&mut self, window: Option<&NSWindow>) {
        if self.active.take().is_none() {
            return;
        }
        if let Some(w) = window {
            if w.isKeyWindow() {
                NSCursor::arrowCursor().set();
            }
            if self.suspended_rects {
                w.enableCursorRects();
                w.resetCursorRects();
            }
        }
        self.suspended_rects = false;
        if std::env::var_os("CHEAP_NOTE_TRACE").is_some() {
            eprintln!("pointer: system cursor");
        }
    }
}

fn watch_cursor_updates(
    active: ActiveCursor,
    window: Weak<NSWindow>,
) -> Option<Retained<AnyObject>> {
    let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        let cursor = active.borrow().clone();
        if let Some(cursor) = cursor {
            if window.load().is_some_and(|w| {
                // SAFETY: AppKit keeps this event alive throughout the callback.
                w.isKeyWindow() && w.windowNumber() == unsafe { event.as_ref() }.windowNumber()
            }) {
                cursor.set();
                return std::ptr::null_mut();
            }
        }
        event.as_ptr()
    });

    // SAFETY: the copied block owns its state and only receives local events on the main thread.
    unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::CursorUpdate, &block)
    }
}

impl SystemPointer for SystemCursor {
    fn follow(&mut self, canvas_cursor: bool) {
        let window = self.window.load();
        let Some(w) = window.as_deref().filter(|w| w.isKeyWindow()) else {
            return self.restore(window.as_deref());
        };
        let next = if canvas_cursor {
            Some(self.transparent.clone())
        } else {
            self.ghost
                .mouse_mark()
                .and_then(|mark| self.images.cursor(mark))
        };
        let Some(cursor) = next else {
            return self.restore(Some(w));
        };

        let changed = self
            .active
            .borrow()
            .as_deref()
            .is_none_or(|last| !std::ptr::eq(last, &*cursor));
        if changed {
            if self.active.replace(Some(cursor.clone())).is_none() && w.areCursorRectsEnabled() {
                w.disableCursorRects();
                self.suspended_rects = true;
            }
            if std::env::var_os("CHEAP_NOTE_TRACE").is_some() {
                eprintln!("pointer: canvas cursor active = {canvas_cursor}");
            }
        }

        // A style change in GPUI can still replace the cursor between two
        // readings. Only set it when the active image actually changed.
        if changed || !std::ptr::eq(&*NSCursor::currentCursor(), &*cursor) {
            cursor.set();
        }
    }
}

impl Drop for SystemCursor {
    fn drop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            // SAFETY: this is the object the monitor registration returned, and it is still installed.
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
        self.restore(self.window.load().as_deref());
    }
}
