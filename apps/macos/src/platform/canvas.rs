//! The canvas: a view of ours below GPUI's, drawn by Metal.
//!
//! Everything about how the pixels are made lives in [`crate::platform::metal`]; this is the part that
//! belongs to a window — the subview, its size, and the frame's description of what to draw.

use note_ui::ink_layer::Canvas;
use note_ui::input::PenInbox;
use note_ui::platform::{CanvasVisibility, InkSurface};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView, NSWindowOrderingMode};
use objc2_core_foundation::CGFloat;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;

use crate::platform::metal::Surface;
use note_ui::cursor::Ghost;

/// The ink, drawn by the platform.
pub struct InkCanvas {
    /// The view the canvas is shown in: a subview of the window's content view, below GPUI's.
    view: Retained<NSView>,
    /// The GPU surface inside it.
    surface: Surface,
    /// Where the pen is, for the mark this canvas draws over the ink.
    ghost: Arc<Ghost>,
}

impl InkCanvas {
    /// Installs the canvas in a window that has just been made: a view of ours under GPUI's.
    pub fn install(
        window: &gpui_kit::Window,
        ghost: Arc<Ghost>,
        inbox: Arc<PenInbox>,
    ) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };

        // SAFETY: AppKit's own content view, alive for the window's life, used on the main thread.
        let gpui_view = unsafe { appkit.ns_view.as_ptr().cast::<NSView>().as_ref() }?;

        // SAFETY: the view is in a window — it is the one GPUI draws the interface into — and this is the
        // main thread. The parent is the window's content view, which outlives the canvas.
        let parent = unsafe { gpui_view.superview() }?;

        let scale = f64::from(window.scale_factor());
        let frame = gpui_view.frame();

        let view = NSView::new(MainThreadMarker::new()?);
        view.setFrame(frame);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );

        let mut surface = Surface::install(&view, scale)?;
        surface.enable_async_drawables(inbox).ok()?;

        // Below GPUI's view: the interface is painted over the ink, never the other way round.
        parent.addSubview_positioned_relativeTo(
            &view,
            NSWindowOrderingMode::Below,
            Some(gpui_view),
        );

        let mut canvas = InkCanvas {
            view,
            surface,
            ghost,
        };
        canvas.follow(scale);

        Some(canvas)
    }

    /// Matches the surface to the view.
    fn follow(&mut self, scale: f64) {
        let frame = self.view.frame();
        let (width, height) = (
            device(frame.size.width, scale),
            device(frame.size.height, scale),
        );

        self.surface.resize(width, height, scale);
    }
}

impl InkSurface for InkCanvas {
    fn visibility(&self) -> CanvasVisibility {
        let Some(window) = self.view.window() else {
            return CanvasVisibility::Hidden;
        };
        if !window
            .occlusionState()
            .contains(objc2_app_kit::NSWindowOcclusionState::Visible)
        {
            CanvasVisibility::Hidden
        } else if window.isKeyWindow() {
            CanvasVisibility::Active
        } else {
            CanvasVisibility::Inactive
        }
    }

    fn release_hidden_resources(&mut self) {
        self.surface.release_hidden_resources();
    }

    /// Draws one description of the canvas.
    ///
    /// Called twice in a frame's life: once per pen batch, by the pump, and once per UI frame, by the
    /// view. Both are cheap: the ink's triangles are cached by the surface, and a frame that changed
    /// nothing redraws what is already there. `false` is a drawable that was not ready; the app tries
    /// again on its next wake rather than waiting for the compositor here.
    fn draw(&mut self, canvas: &Canvas) -> Result<bool, String> {
        // Nothing has described a canvas yet: a reading that arrived before the first frame.
        if canvas.sheet.is_none() {
            return Ok(false);
        }

        let scale = if canvas.scale > 0.0 {
            f64::from(canvas.scale)
        } else {
            1.0
        };

        self.follow(scale);
        // The pen's mark is part of the frame, now: above the ink, below the interface.
        let mark = self
            .ghost
            .mark()
            .map(|m| m.at_ink_tip(canvas.ink.synced_tip));
        Ok(self.surface.draw_interactive(canvas, mark.as_ref()))
    }

    fn refinement_due(&self, now: std::time::Instant) -> bool {
        self.surface.refinement_due(now)
    }

    /// Waits for the display's clock, or does not.
    ///
    /// `CAMetalLayer.displaySyncEnabled` is the whole of it on this platform: Metal itself has no
    /// present-with-an-interval, and the layer is what turns a frame into a scan-out. Turning it off is
    /// the experiment `CHEAP_NOTE_NO_VSYNC` used to be — a frame goes out the moment it is drawn, which
    /// is lower latency and can tear.
    fn set_vsync(&mut self, on: bool) {
        self.surface.set_vsync(on);
    }
}

/// A length in logical pixels, in device pixels: at least one, because a texture of none is no texture.
fn device(length: CGFloat, scale: f64) -> usize {
    ((length * scale).round() as usize).max(1)
}
