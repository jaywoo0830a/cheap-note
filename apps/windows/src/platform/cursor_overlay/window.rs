//! Native window and input thread. The portable rasteriser lives in the parent module.
//!
//! ## SAFETY: module-wide
//!
//! The `unsafe` blocks here are Win32 and GDI calls, plus one raw copy, and they rest on three
//! invariants kept by the `Overlay` type this file is built around:
//!
//! * **One thread owns every handle.** The window, its device context and its bitmap are created on
//!   the overlay's own thread and touched only there — `Overlay` is not `Send` — so no handle is used
//!   from a thread that does not own it, which is what the Win32 calls assume.
//! * **The device context always holds a bitmap it owns.** `resize` selects the new bitmap, and the
//!   one the context came with is put back in `Drop` before `DeleteDC`; a bitseq is freed only after
//!   it has been selected out, which is why the selection order is written out rather than implied.
//! * **The bits belong to the current bitmap, and the surface matches it.** `resize` sets `bits`,
//!   `span` and the surface's width and height from one argument, so the two are the same size; the
//!   copy block below carries the fuller note, because that is where it matters.
//!
//! The window procedure crosses a C boundary and must not unwind; it is written to return without a
//! panic, and `PostMessageW` is the only way it reaches the overlay's state.
//!
//! ## When it is not there
//!
//! Installing one is optional, and failing to install one is not an error — exactly as with the
//! pointer hook. Without an overlay the app keeps the system pointer and the pen simply has no
//! ghost of its own; [`CursorFeed::is_alive`] is what says so, and it goes quiet if the window is
//! ever lost.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use super::{cursor_for, nib_offset, surface_span, surface_span_at, window_origin, Surface};
use note_ui::input::Reading;
use note_ui::platform::Screen;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW, PostQuitMessage,
    RegisterClassW, ShowWindow, UnregisterClassW, UpdateLayeredWindow, HTTRANSPARENT,
    MA_NOACTIVATE, MSG, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_DESTROY,
    WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW, WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

/// The message the pen thread uses to wake the overlay's own thread.
///
/// A private message rather than an event: that thread is in a message loop for its window anyway,
/// and one posted message per reading collapses on its own — the handler draws whatever is latest
/// and ignores how many wakes announced it, which is the same coalescing the ink queue gets from
/// being a queue.
const WM_PEN_CURSOR: u32 = WM_APP + 1;

/// The window class the overlay registers. Recognisable in a debugger, and unique enough for one.
const CLASS_NAME: PCWSTR = windows::core::w!("cheap-note-pen-cursor");

/// The newest reading, and what the frame last said about the screen.
#[derive(Clone, Copy, Debug)]
struct Pending {
    /// The newest reading the pen thread offered, if any.
    sample: Option<Reading>,
    /// What the frame published.
    screen: Screen,
}

/// The state the overlay's three threads share.
///
/// One lock rather than a handful of atomics: the pen thread takes it once per batch and the frame
/// once per paint, both for the few instructions it takes to copy a value out. The drawing never
/// holds it, either — a reader waiting on a lock while pixels were rasterised would be a stutter in
/// the very thing this module exists to make smooth.
struct Shared {
    /// What the pen thread last saw, and what the frame last said.
    pending: Mutex<Pending>,
    /// The overlay's window, once its thread has one; zero until then, and zero again when it goes.
    window: AtomicIsize,
    /// Whether the overlay's thread is still there to draw.
    alive: AtomicBool,
    /// The app window, whose client area pen coordinates are relative to.
    owner: isize,
}

impl Shared {
    /// The state, with a poisoned lock read through rather than refused: the payload is a reading
    /// and four numbers, so a panic elsewhere cannot leave it inconsistent.
    fn pending(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Asks the overlay's thread to draw whatever is latest.
    ///
    /// One message per reading, and no queue behind them: a handler that draws the newest state
    /// makes a wake announcing a reading it has already drawn cost nothing, which is what lets the
    /// pen report faster than the overlay draws without anything backing up.
    fn wake(&self) {
        let window = self.window.load(Ordering::Relaxed);
        if window == 0 {
            return;
        }

        let posted = unsafe {
            PostMessageW(
                Some(HWND(window as *mut core::ffi::c_void)),
                WM_PEN_CURSOR,
                WPARAM(0),
                LPARAM(0),
            )
        };

        // A window that will not take a message is a window that is gone, and the app has to be told
        // so that it can give the system pointer back.
        if posted.is_err() {
            self.alive.store(false, Ordering::Relaxed);
            self.window.store(0, Ordering::Relaxed);
        }
    }
}

/// The application's handle on the ghost cursor's window: what the pen thread offers readings to,
/// and what the frame tells about the screen.
///
/// `Clone` because more than one thread holds it and none owns it — the pen thread offers, the frame
/// publishes, and the overlay's own thread draws.
#[derive(Clone)]
pub struct CursorFeed {
    shared: Arc<Shared>,
}

impl CursorFeed {
    /// Installs an overlay owned by a window, or answers `None` if it cannot be installed.
    ///
    /// The window is created on a thread of its own, because that is what owning a window means: it
    /// has a message loop, it draws when it is told to, and nothing about it touches GPUI's thread.
    /// A handle that is not a Win32 one, or a class the system refuses, both mean "no overlay": the
    /// app keeps the system pointer and the pen has no ghost of its own, which is the state the app
    /// was in before any of this existed.
    pub fn install<W: HasWindowHandle>(window: &W) -> Option<Self> {
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return None;
        };

        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending {
                sample: None,
                screen: Screen::default(),
            }),
            window: AtomicIsize::new(0),
            alive: AtomicBool::new(false),
            owner: handle.hwnd.get(),
        });

        let thread = Arc::clone(&shared);
        std::thread::Builder::new()
            .name(String::from("cheap-note-cursor"))
            .spawn(move || run(thread))
            .ok()?;

        Some(CursorFeed { shared })
    }

    /// Whether the ghost is on screen: the overlay has a window, and a thread still drawing into it.
    ///
    /// This is what the app asks before it hides the system pointer, so a lost overlay gives the
    /// pointer back rather than leaving a window with no cursor at all.
    pub fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::Relaxed)
    }

    /// Publishes what the frame knows about the screen the ghost is drawn on.
    ///
    /// Called from the frame, and only when something in here has changed: a scale factor that
    /// moved, the paper's colour, where the bar ends, and whether this screen wants a ghost at all.
    /// Publishing is what makes a change take effect at once — a suppressed ghost is hidden here
    /// rather than left on screen until the pen next moves.
    pub fn set_screen(&self, screen: Screen) {
        let hidden = screen.suppressed;

        {
            let mut pending = self.shared.pending();
            if pending.screen == screen {
                return;
            }

            pending.screen = screen;
            if hidden {
                pending.sample = None;
            }
        }

        self.shared.wake();
    }

    /// Offers the newest reading to the overlay. Called by the pen thread.
    ///
    /// Nothing is decided here: the reading is kept, and the overlay's own thread decides whether
    /// there is a ghost in it — that thread is the one with the scale factor and the sheet's edge to
    /// hand. A batch is taken by its newest reading, because the ones behind it describe a position
    /// the pen has already left.
    pub fn offer(&self, readings: &[Reading]) {
        let Some(sample) = readings.last() else {
            return;
        };

        // The reading is kept whether or not there is a window to draw it in yet — a wake with no
        // window does nothing — because a pen that reported once and then held still has to be drawn
        // when the window arrives.
        self.shared.pending().sample = Some(*sample);
        self.shared.wake();
    }
}

/// What the view asks of the ghost: the three methods above, under the seam's names.
///
/// The view holds an `Arc<dyn GhostFeed>` and never learns whether the ghost is a layered window of its
/// own (as it is here), a view inside the frame, or nothing at all — that is the whole of what a
/// platform chooses.
impl note_ui::platform::GhostFeed for CursorFeed {
    fn offer(&self, readings: &[Reading]) {
        CursorFeed::offer(self, readings)
    }

    fn set_screen(&self, screen: Screen) {
        CursorFeed::set_screen(self, screen)
    }

    fn is_alive(&self) -> bool {
        CursorFeed::is_alive(self)
    }
}

/// Everything the overlay's thread owns: the window, and the pixels it is made of.
struct Overlay {
    /// The state, for the reading to draw and the window to post to.
    shared: Arc<Shared>,
    /// The window this thread created and owns.
    window: HWND,
    /// A memory device context, holding whichever bitmap is current.
    device: HDC,
    /// The bitmap `UpdateLayeredWindow` is handed: 32 bits per pixel, top-down, premultiplied.
    bitmap: HBITMAP,
    /// The bitmap the device context came with, to be put back before the context is freed.
    stock: HGDIOBJ,
    /// Where the bitmap's bits are, or null before the first one is made.
    bits: *mut u32,
    /// The side the current bitmap was made for, in pixels; zero before the first one is made.
    span: i32,
    /// The pixels being painted, kept between readings.
    surface: Surface,
    /// Whether the window is on screen, so that hiding it is a transition rather than a habit.
    shown: bool,
}

impl Overlay {
    /// Makes the pixels the size the surface should be, if they are not already.
    ///
    /// Only the scale factor moves this, so it happens when a window is dragged to a monitor with a
    /// different DPI — not once per reading.
    fn resize(&mut self, span: i32) -> anyhow::Result<()> {
        if span == self.span {
            return Ok(());
        }

        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: span,
                // Negative: rows from the top down, which is the order the drawing is in and the
                // order `UpdateLayeredWindow` is handed.
                biHeight: -span,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits = std::ptr::null_mut();
        let bitmap = unsafe {
            CreateDIBSection(
                Some(self.device),
                &header,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )?
        };
        let previous = unsafe { SelectObject(self.device, HGDIOBJ(bitmap.0)) };

        // The first bitmap selected is the one the device context came with, and it is not ours to
        // free: it is kept until the end, when it goes back where it was. Every one after it is a
        // surface this thread made and is done with.
        if self.span == 0 {
            self.stock = previous;
        } else {
            let _ = unsafe { DeleteObject(previous) };
        }

        self.bitmap = bitmap;
        self.bits = bits as *mut u32;
        self.span = span;
        self.surface = Surface::new(span as usize, span as usize);

        Ok(())
    }

    /// Draws whatever is latest, or hides the window when the latest reading is not one to draw.
    ///
    /// Everything the drawing needs is taken from the state in one lock and then let go: rasterising
    /// a cursor while holding the lock the pen thread wants would make the pen wait for a picture.
    fn paint(&mut self) -> anyhow::Result<()> {
        let (sample, screen) = {
            let pending = self.shared.pending();
            (pending.sample, pending.screen)
        };

        let Some((sample, shape)) = sample.and_then(|sample| cursor_for(sample, &screen)) else {
            return self.hide();
        };

        // Where the pen is *on screen*: the reading is in client pixels, and the overlay is placed in
        // screen ones. The client area's own corner is what is converted — a whole pixel — and the
        // reading's fraction is added on top, so a pen between two pixels is drawn between two.
        let mut corner = POINT { x: 0, y: 0 };
        let owner = HWND(self.shared.owner as *mut core::ffi::c_void);
        if !unsafe { ClientToScreen(owner, &mut corner) }.as_bool() {
            // The app window has gone. The next reading will find the same, and the app is already
            // closing, so there is nothing to report and nothing to draw.
            return Ok(());
        }

        let nib_screen = [
            corner.x as f32 + sample.pixel.x,
            corner.y as f32 + sample.pixel.y,
        ];

        let span = surface_span_at(shape.scale, shape.mark.unit);
        self.resize(span)?;

        let origin = window_origin(nib_screen, span);
        let nib = nib_offset(nib_screen, origin);

        self.surface.clear();
        self.surface
            .paint(&shape, nib, [sample.pixel.x, sample.pixel.y]);

        // The surface's pixels *are* a 32-bit DIB's pixels, byte for byte: `0xAARRGGBB` in a `u32` is
        // B, G, R, A in memory, which is the order a `BI_RGB` bitmap at 32 bits is stored in.
        if self.bits.is_null() {
            return Ok(());
        }
        // SAFETY: three things have to hold, and each is kept by the code above rather than assumed.
        //
        //   1. `self.bits` is valid for writes of `span * span` `u32`s. It is the pointer
        //      `CreateDIBSection` filled in, for the bitmap this overlay made at `span` by `span`
        //      (see `Self::resize`), and `CreateDIBSection` guarantees a non-null pointer is the
        //      bits of the section it created, writable for the lifetime of that bitmap. The null
        //      case is the early return above.
        //   2. `self.surface` has the same extent: `resize` sets both the DIB's `span` and the
        //      surface's width and height from the same argument, and `span` only changes there.
        //   3. The two regions cannot overlap. `self.surface.pixels()` is a `Vec<u32>` owned by this
        //      struct on the Rust heap; `self.bits` is a GDI section's memory. One is not an alias of
        //      the other, which is what `copy_nonoverlapping` requires over `copy`.
        //
        // The copy is `len()` elements because (1) and (2) make the destination at least that long;
        // writing past it would be the bug this invariant exists to prevent.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.surface.pixels().as_ptr(),
                self.bits,
                self.surface.pixels().len(),
            );
        }

        let destination = POINT {
            x: origin[0],
            y: origin[1],
        };
        let size = SIZE { cx: span, cy: span };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        // One call moves the window and replaces its pixels: two would be a frame with the ghost in
        // the old place, drawn at the new one.
        unsafe {
            UpdateLayeredWindow(
                self.window,
                None,
                Some(&destination),
                Some(&size),
                Some(self.device),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?
        };

        // Shown without being activated: the app keeps the keyboard, and the pen keeps writing.
        if !self.shown {
            let _ = unsafe { ShowWindow(self.window, SW_SHOWNOACTIVATE) };
            self.shown = true;
        }

        Ok(())
    }

    /// Takes the ghost off the screen, if it was on it.
    fn hide(&mut self) -> anyhow::Result<()> {
        if self.shown {
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
            self.shown = false;
        }

        Ok(())
    }

    /// Gives back what the thread borrowed: the pixels, the device context, and the window.
    ///
    /// The stock bitmap goes back into the context before the context is freed, and the surface is
    /// deleted after it: a bitmap still selected into a live context cannot be destroyed, and a
    /// resource this small freed this rarely is not worth the ambiguity of deleting it anyway.
    fn retire(&mut self) {
        let _ = self.hide();

        if self.span != 0 {
            let _ = unsafe { SelectObject(self.device, self.stock) };
            let _ = unsafe { DeleteObject(HGDIOBJ(self.bitmap.0)) };
        }

        let _ = unsafe { DeleteDC(self.device) };
    }
}

/// The overlay's own thread: a window, a message loop, and the drawing.
///
/// Nothing is reported when the window cannot be made: the app asks [`CursorFeed::is_alive`] at its
/// next frame and gives the system pointer back, which is a visible answer where a log line is not.
fn run(shared: Arc<Shared>) {
    let _ = serve(&shared);

    // Whatever happened, the overlay is not drawing into a window any more, and the app has to be
    // able to find that out.
    shared.alive.store(false, Ordering::Relaxed);
    shared.window.store(0, Ordering::Relaxed);
}

/// Makes the window and runs its message loop until it is destroyed.
fn serve(shared: &Arc<Shared>) -> anyhow::Result<()> {
    let instance = unsafe { GetModuleHandleW(None)? };

    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };

    if unsafe { RegisterClassW(&class) } == 0 {
        anyhow::bail!("the pen cursor's window class was refused");
    }

    // Created hidden and at the size a first draw would want: `UpdateLayeredWindow` moves and resizes
    // it per reading, and nothing is shown until there is a ghost to show.
    let span = surface_span(1.0);
    let window = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            CLASS_NAME,
            windows::core::w!("cheap-note pen cursor"),
            WS_POPUP | WS_DISABLED,
            0,
            0,
            span,
            span,
            // Owned by the app window, so that it stays above it, follows it through minimize, and
            // dies with it — no topmost window of its own to leave behind.
            Some(HWND(shared.owner as *mut core::ffi::c_void)),
            None,
            Some(instance.into()),
            None,
        )?
    };

    let device = unsafe { CreateCompatibleDC(None) };
    let mut overlay = Overlay {
        shared: Arc::clone(shared),
        window,
        device,
        bitmap: HBITMAP(std::ptr::null_mut()),
        stock: HGDIOBJ(std::ptr::null_mut()),
        bits: std::ptr::null_mut(),
        span: 0,
        surface: Surface::new(1, 1),
        shown: false,
    };

    // Published only now: a reading offered before this is one the app knows has nowhere to go.
    shared.window.store(window.0 as isize, Ordering::Relaxed);
    shared.alive.store(true, Ordering::Relaxed);

    // And a first draw, in case a reading arrived while the window was being made: the pen thread
    // offers them whether or not there is anywhere to put them, and one that landed in that gap
    // would otherwise wait for the pen to move again.
    shared.wake();

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        if message.message == WM_PEN_CURSOR {
            // A failed draw ends the thread: the window is gone, or the device is lost, and the app
            // will notice at its next frame and give the pointer back.
            if overlay.paint().is_err() {
                break;
            }
        } else {
            unsafe { DispatchMessageW(&message) };
        }
    }

    overlay.retire();
    let _ = unsafe { UnregisterClassW(CLASS_NAME, Some(instance.into())) };

    Ok(())
}

/// The overlay's window procedure: the answers that keep the pen away from it, and a clean end.
///
/// # Safety
///
/// Called by Windows on the thread that owns the window. Nothing is read from the window's user data
/// — there is none — so there is no state here that a message can find stale.
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // Under the pen, and never the window it is talking to. Three styles already say so — the
        // layered one, `WS_EX_TRANSPARENT`, and `WS_DISABLED` — and this is the fourth: answering
        // `HTTRANSPARENT` makes the system hand the message to the window underneath, which is the
        // app's, where the stroke belongs.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        // Nor by activating: a click that made the overlay the active window would take the pen
        // away from the note.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}
