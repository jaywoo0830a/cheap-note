//! Native services used by the view.
//!
//! The installer connects native input, cursor display and drawing to the view.
//! [`crate::cursor::Ghost`] tracks the pose and [`crate::ink_layer::plan`] tracks
//! reusable ink. The host supplies normalized readings and draws the result.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::Window;

use crate::ink_layer::Canvas;
use crate::input::{PenInbox, PenStats, Reading};

pub use crate::timing::Vitals;

/// What the frame publishes about the screen the ghost is drawn on: everything a reading cannot say.
///
/// These numbers are the whole of what the view knows and the overlay does not. `suppressed` means
/// "there is nothing to draw a ghost for here" — the home list is up, or the app is asking a question
/// the pen must not write under — and it is published rather than inferred because only the frame
/// knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// Physical pixels per logical pixel, as the frame laid the window out.
    pub scale: f32,
    /// The interface scale's factor: `1.0` at 100%, `0.5` at 50%, `2.0` at 200%.
    ///
    /// Distinct from [`Self::scale`], which is the platform's density. The ghost's *body* follows
    /// this — it is an interface hint — while the nib mark keeps the ink's own width.
    pub unit: f32,
    /// The selected tool. An inverted stylus can override it between frames.
    pub tool: crate::ink::Tool,
    /// The colour the ghost's mark is drawn in, as `0xRRGGBB`.
    pub colour: u32,
    /// Determines the contrast of the tip and the shading of the stylus.
    pub dark_paper: bool,
    /// How wide the ghost's nib mark is, in logical pixels: half the width of the line in hand.
    ///
    /// Published for the same reason the colour is — the view is the only thing that knows the pen's
    /// weight — and it is what makes the mark a preview of the ink rather than a point.
    pub nib_radius: f32,
    /// The boxes drawn over the sheet, in physical client pixels: the bar's, and the two pills at the
    /// desk's foot.
    ///
    /// Each carries its own four edges, so the ghost asks the same question the ink does — *is the nib
    /// inside a control's rectangle* — rather than "is the nib below one line and between two others".
    /// That difference is the window-mode bug: a shared line refused the paper between the pills, and a
    /// line remembered from a smaller window refused a band across the middle of the desk.
    ///
    /// `None` while a control has not been measured, and then nothing is refused for it — which is the
    /// safe side, because a frame that has not drawn a control has not drawn its ghost either.
    pub controls: ControlRects,
    /// Whether there is nothing to draw a ghost for on this screen.
    pub suppressed: bool,
}

/// One control's box, in the window's own pixels (see [`Screen::controls`]).
///
/// Named edges, like the app's own [`Rect`](crate::ink_layer::Rect), because the two are converted from one to the other and a
/// tuple would have to be read by position twice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlRect {
    /// The left edge.
    pub left: f32,
    /// The top edge.
    pub top: f32,
    /// The right edge.
    pub right: f32,
    /// The bottom edge.
    pub bottom: f32,
}

impl ControlRect {
    /// Whether a point in the same pixels is inside this box, its edges included.
    #[must_use]
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }
}

/// Every control drawn over the sheet (see [`Screen::controls`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControlRects {
    /// The floating bar's box, `None` while the bar is hidden.
    pub toolbar: Option<ControlRect>,
    /// The page pill's, then the zoom pill's.
    pub pills: [Option<ControlRect>; 2],
}

impl ControlRects {
    /// Whether a point in the window's own pixels is over a control rather than the page.
    #[must_use]
    pub fn held(&self, at: (f32, f32)) -> bool {
        self.toolbar.is_some_and(|bar| bar.contains(at))
            || self.pills.iter().flatten().any(|pill| pill.contains(at))
    }
}

impl Default for Screen {
    /// The state before the first frame has said anything: no ghost, which is the honest answer for a
    /// screen nobody has described yet. The mark is the smallest one, because nothing has said what is
    /// in hand — and it is not drawn at all while `suppressed` is set, which is what this is.
    fn default() -> Self {
        Screen {
            scale: 1.0,
            unit: 1.0,
            colour: 0x00_00_00,
            dark_paper: false,
            tool: crate::ink::Tool::Pen,
            nib_radius: crate::cursor::NIB_RADIUS_MIN,
            controls: ControlRects::default(),
            suppressed: true,
        }
    }
}

/// Latest input and screen state for the native mouse and tablet cursors.
pub trait GhostFeed: Send + Sync {
    fn offer(&self, readings: &[Reading]);
    fn set_screen(&self, screen: Screen);
    /// Whether the next canvas submission contains a tablet mark.
    fn canvas_cursor(&self) -> bool;
    /// Next redraw for animation or expiry if no new input arrives.
    fn next_cursor_frame(&self, last: Instant) -> Option<Instant>;
}

/// Hides the system pointer while the pen has a cursor of its own, and gives it back when it does not.
///
/// Driven by the ghost rather than by the pen's range on purpose: hiding the pointer with nothing
/// drawn in its place would leave the window with no cursor at all.
pub trait SystemPointer {
    /// Keep the pointer hidden while a tablet cursor is on the canvas.
    fn follow(&mut self, pen_has_its_own_cursor: bool);
}

/// The machine, as far as this process can see it.
///
/// The fourth thing a platform knows and the view cannot: how much memory and processor the app is
/// actually using. Everything about what those numbers *mean* stays in the view (see
/// [`Vitals`](crate::timing::Vitals)), so this trait is deliberately as small as it can be — one call,
/// one optional answer, no configuration.
///
/// ## Why it is a trait rather than a crate the view depends on
///
/// Because gathering these figures is an operating-system job and `note-ui` may not name one
/// (`doc/MACOS.md` §6). A crate that wraps both platforms would still have to be listed in *this*
/// manifest, which is the thing the rule forbids: the view would be carrying an OS dependency even
/// though it never calls it directly. So the platform answers the question and the view decides what to
/// do with the answer.
///
/// ## Cost, and why the caller must not call it often
///
/// This reads the process's own counters, which is cheap but not free — measured at
/// tens to a couple of hundred microseconds depending on the platform's bookkeeping. It is therefore
/// sampled on the once-a-second status refresh (`STATUS_REFRESH_INTERVAL`) and never per frame, and the
/// app does not ask at all while the status line is hidden.
pub trait SystemStats {
    /// What this process is using, or `None` when the platform cannot say.
    ///
    /// `None` is *nothing to report* — a sandbox, a platform without the counters, a process the system
    /// will not describe — rather than an error. A status line with no hardware clause is the correct
    /// response, and it is what a build with no implementation of this trait gets automatically.
    fn vitals(&mut self) -> Option<Vitals>;

    /// How much memory this process has lent the GPU, when the platform can say.
    ///
    /// The one part of a process's footprint that [`Self::vitals`] cannot see: a page bitmap handed to
    /// the compositor is copied into a GPU texture, and that copy is counted against the process without
    /// being in its malloc space. On macOS it is `IOSurface`, and it is the largest single region this
    /// app holds — 111 MiB with a page of a textbook on screen at full detail, against 81 MiB with the
    /// lean memory mode on.
    ///
    /// `None` is *nothing to report*, the same rule [`Self::vitals`] follows: a platform that cannot
    /// measure it leaves the figure out rather than printing a zero that looks like an empty GPU.
    ///
    /// Read only by the memory report (see `crate::memory_report`), which is the caller that exists to
    /// say where the megabytes are. Nothing on the frame path asks, and a build with no implementation
    /// answers `None` and loses one column of a table.
    fn surface_bytes(&mut self) -> Option<u64> {
        None
    }

    /// The package's cumulative energy use, in microjoules, when the platform can meter it.
    ///
    /// The energy half of the seam (see `crate::power_report`). Like [`Self::surface_bytes`], `None` is
    /// *nothing to report* — there is no package-energy counter this process may read — rather than a
    /// zero, which would be a claim about an idle machine. A `Some` here is a *cumulative* figure that
    /// only ever rises (until the hardware's own counter wraps); the power report differences two
    /// samples around a measurement window to learn what the window cost.
    ///
    /// The figure covers the **package**, not the process, which is why the report names its scope
    /// separately from the meter's: a package counter sees every core whether or not this process used
    /// them, and a meter at the wall sees the whole machine.
    fn energy_uj(&mut self) -> Option<u64> {
        None
    }
}

/// The surface the desk, the paper and the ink are painted on: the view says what, this says how.
pub trait InkSurface {
    /// Paints one frame of the canvas.
    ///
    /// `Ok(true)` means a frame was handed to the compositor. `Ok(false)` means the surface had no
    /// drawable ready — a frame to skip rather than a thread to park, so the next wake tries again
    /// (see [`crate::app`]). The error is a sentence rather than a type: it is shown in the status
    /// line, once, and the app keeps running without a canvas rather than failing to start.
    fn draw(&mut self, canvas: &Canvas) -> Result<bool, String>;

    /// A gesture preview needs one full-resolution frame when movement stops.
    fn refinement_due(&self, _now: Instant) -> bool {
        false
    }

    /// Whether frames wait for the display's own clock before they are shown.
    ///
    fn set_vsync(&mut self, on: bool);
}

/// Actions requested by held keys during one pen batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GestureKeys {
    pub pan: bool,
    pub zoom: bool,
}

/// Where the pen's readings come from.
pub trait PenSource {
    /// A host with global keyboard access can override the local Space state.
    fn gesture_keys(&self, local_space: bool) -> GestureKeys {
        GestureKeys {
            pan: local_space,
            zoom: false,
        }
    }

    /// The queue the view parks on and drains.
    fn inbox(&self) -> Arc<PenInbox>;
    /// What to tell the user about the pen when it cannot be read; empty when it can.
    ///
    /// The status line shows this only as a *problem* — a capture that attached says nothing — and a
    /// line that names the platform is the one thing a person can act on when the pen is silent.
    fn status(&self) -> &str;
    /// What the capture can report about the digitizer, or `None` when there is no capture.
    ///
    /// Diagnostic rather than data: it is the platform's own report — how the capture is attached, how
    /// coarsely it batches, which axes the digitizer has — and it is read under `CHEAP_NOTE_TRACE`
    /// rather than in the status line, which is the same sentence on every OS without it.
    fn stats(&self) -> Option<PenStats>;
}

/// Everything the platform gave the view, in one place: what the window is built with.
///
/// Assembled by the installer and dropped with the app.
pub struct Platform {
    /// The canvas the ink is drawn on, when one could be installed.
    ///
    /// `None` is a build that has no canvas of its own: the window then draws the sheet itself, which
    /// is slower and correct, rather than the app failing to start.
    pub ink: Option<Box<dyn InkSurface>>,
    /// The pen's ghost cursor, when one could be installed.
    pub ghost: Option<Arc<dyn GhostFeed>>,
    /// The pointer hook, when one could be installed.
    pub pointer: Option<Box<dyn SystemPointer>>,
    /// The pen. Always there, because a pen that cannot be read is a pen that draws with the mouse —
    /// a service that says so in its status rather than an absence to handle everywhere.
    pub pen: Box<dyn PenSource>,
    /// What this process is using, when the platform can say.
    ///
    /// `None` is a platform with no implementation of [`SystemStats`], which is a build that shows no
    /// hardware clause rather than one that fails to load. Boxed and optional rather than a required
    /// field so that a new platform is not obliged to write a counter it does not need in order to
    /// compile — the same shape the canvas and the ghost already have.
    pub stats: Option<Box<dyn SystemStats>>,
}

/// A build-time check that every seam trait can still be used as `dyn` (Item 12).
///
/// The seam's whole design rests on these being object safe, and each one is written so it stays that
/// way — no `Self` in a return position, no generic method, no `self` by value. That is easy to break by
/// accident: a convenience method returning `Self` compiles fine *until* the day one of these is boxed,
/// which is every day, and the error would land in whichever platform crate was built first rather than
/// on the line that broke it. These functions never run; they exist so the compiler answers the
/// question at the definition rather than at a use site three crates away.
#[allow(dead_code)]
mod object_safety {
    use super::{GhostFeed, InkSurface, PenSource, SystemPointer, SystemStats};

    fn each_is_a_trait_object(
        _: &dyn GhostFeed,
        _: &dyn SystemPointer,
        _: &mut dyn SystemStats,
        _: &mut dyn InkSurface,
        _: &dyn PenSource,
    ) {
    }
}

/// Installs the native services on the window thread when the view is built.
pub type Installer = fn(&mut Window) -> Platform;
