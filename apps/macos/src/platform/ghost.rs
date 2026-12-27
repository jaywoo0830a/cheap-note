//! Where the pen is, and whether it has a mark on screen.
//!
//! The mark itself is drawn by the canvas (`platform::metal`), in the same pass as the ink. A cursor belongs
//! above the ink and **below** the interface, and a window of its own could be neither: it floated over the
//! interface, which is what the strategy in `cursor.md` says not to do. What is left here is the state, and
//! the rules for when there is nothing to show.

use std::sync::Mutex;

use note_ui::cursor::PenCursor;
use note_ui::input::Reading;
use note_ui::platform::{GhostFeed, Screen};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

/// What the canvas draws for the pen.
#[derive(Clone, Copy)]
pub struct Mark {
    /// Where the nib is, and how the pen leans — in logical window pixels.
    pub cursor: PenCursor,
    /// The ink in hand, `0xRRGGBB`: what the next stroke will be written in.
    pub colour: u32,
    /// The paper's contrast colour, `0xRRGGBB`: the halo, and the body's faint passes.
    pub halo: u32,
    /// The nib's radius, in logical pixels: how thick the next line will be.
    pub nib_radius: f32,
    /// The interface scale's factor: the ghost's body follows it, the nib mark does not.
    pub unit: f32,
}

/// What the view last said about the screen, and where the pen last was.
struct State {
    /// `None` when there is no pen: out of range, cancelled, or this app is not the one in front.
    cursor: Option<PenCursor>,
    screen: Screen,
}

/// The pen's mark on the screen, as the canvas needs it.
///
/// `Send` is left to the compiler rather than asserted: the only field is a `Mutex`, so it follows from
/// `State` being `Send`, and a field that is not would stop the build instead of being asserted over.
pub struct Ghost {
    state: Mutex<State>,
}

impl Default for Ghost {
    /// The state before any reading has arrived: no pen, and a screen nobody has described.
    fn default() -> Self {
        Ghost {
            state: Mutex::new(State {
                cursor: None,
                screen: Screen::default(),
            }),
        }
    }
}

impl Ghost {
    /// Makes the pen's state. Nothing to install, now that the mark is the canvas's.
    pub fn new() -> Self {
        Self::default()
    }

    /// The mark to draw, or `None` when there is nothing to show.
    ///
    /// Nothing to show means: the pen has not been seen, the view has suppressed it (the home list, a
    /// question on screen), or the nib is above the bar — where a reading belongs to a control, not to the
    /// page.
    pub fn mark(&self) -> Option<Mark> {
        let state = self.state.lock().ok()?;
        let cursor = state.cursor?;
        let screen = state.screen;

        if screen.suppressed {
            return None;
        }

        // The controls are boxes in physical pixels and a cursor is measured in logical ones: over the
        // bar, or over either pill at the foot of the window, the system pointer is the cursor and the
        // ghost is not drawn. Beside a pill is desk — the row is full-width and the pills do not fill it
        // — so the box each pill reported is what decides, not a line across the window. This is the same
        // answer the ink gives for the nib (see `note_ui::app`, `Controls::ui_at`), and the same question
        // the frame asks of the same boxes (`ControlRects::held`).
        let scale = note_ui::paint::finite_or_one(screen.scale);
        let at = cursor.position();

        if screen.controls.held((at[0] * scale, at[1] * scale)) {
            return None;
        }

        Some(Mark {
            cursor,
            colour: screen.colour & 0x00FF_FFFF,
            halo: screen.halo & 0x00FF_FFFF,
            nib_radius: screen.nib_radius,
            unit: screen.unit,
        })
    }

    /// Whether this app is the one in front.
    ///
    /// Read on the reading rather than observed from a notification: the answer is needed then anyway, and
    /// a pen left behind in another app's window is a mark on a page that is not ours.
    fn app_is_active() -> bool {
        MainThreadMarker::new().is_some_and(|mtm| NSApplication::sharedApplication(mtm).isActive())
    }
}

impl GhostFeed for Ghost {
    fn offer(&self, readings: &[Reading]) {
        let Some(reading) = readings.last() else {
            return;
        };

        if let Ok(mut state) = self.state.lock() {
            let scale = note_ui::paint::finite_or_one(state.screen.scale);

            state.cursor = if Ghost::app_is_active() {
                PenCursor::from_sample(*reading, scale)
            } else {
                None
            };
        }
    }

    fn set_screen(&self, screen: Screen) {
        if let Ok(mut state) = self.state.lock() {
            state.screen = screen;
        }
    }

    fn canvas_cursor(&self) -> Option<bool> {
        Some(self.mark().is_some())
    }

    fn is_alive(&self) -> bool {
        true
    }
}

#[test]
fn stationary_pen_survives_page_and_palette_transitions() {
    use note_ui::input::{Phase, Point};
    use note_ui::platform::ControlRect;
    let ghost = Ghost::new();
    let mut screen = Screen {
        suppressed: false,
        scale: 2.0,
        ..Screen::default()
    };
    let sample = Reading {
        phase: Phase::Hover,
        pixel: Point::new(250.0, 300.0),
        ..Reading::default()
    };
    ghost.state.lock().unwrap().cursor = PenCursor::from_sample(sample, screen.scale);
    for suppressed in [false, false, true, true, false, true, false] {
        screen.suppressed = suppressed;
        ghost.set_screen(screen);
        assert_eq!(ghost.canvas_cursor(), Some(!suppressed));
    }
    screen.controls.pills[0] = Some(ControlRect {
        left: 240.,
        top: 290.,
        right: 270.,
        bottom: 320.,
    });
    ghost.set_screen(screen);
    assert_eq!(ghost.canvas_cursor(), Some(false));
    screen.controls.pills[0] = None;
    ghost.set_screen(screen);
    assert_eq!(ghost.canvas_cursor(), Some(true));
    ghost.state.lock().unwrap().cursor = None;
    assert_eq!(ghost.canvas_cursor(), Some(false));
}
