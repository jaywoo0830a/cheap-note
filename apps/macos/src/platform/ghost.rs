//! One visibility decision for both cursor paths. AppKit moves the mouse image,
//! while Metal draws the changing pose and pressure of a tablet pen.

use std::sync::Mutex;

use note_ui::cursor::{Mark, PenCursor};
use note_ui::input::{Point, Reading};
use note_ui::platform::{GhostFeed, Screen};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

#[derive(Default)]
struct State {
    sample: Option<Reading>,
    screen: Screen,
}

#[derive(Default)]
pub struct Ghost {
    state: Mutex<State>,
}

impl Ghost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Test controls in physical pixels before translating the mouse image to
    /// its hot spot. Only a tablet needs a position in the canvas description.
    fn visible(&self) -> Option<(Reading, Screen)> {
        let state = self.state.lock().ok()?;
        let sample = state.sample?;
        let screen = state.screen;
        if screen.suppressed || screen.controls.held((sample.pixel.x, sample.pixel.y)) {
            return None;
        }
        Some((sample, screen))
    }

    /// Device zero is the mouse in pen-macos. Keep sensor readings on Metal
    /// even if a driver supplies a zero device ID.
    fn mouse(sample: Reading) -> bool {
        sample.id == 0
            && sample.tilt.is_none()
            && sample.pressure.is_none()
            && !sample.eraser
            && !sample.inverted
    }

    pub fn mark(&self) -> Option<Mark> {
        let (sample, screen) = self.visible()?;
        if Self::mouse(sample) {
            return None;
        }
        Some(Mark::new(
            PenCursor::from_sample(sample, screen.scale)?,
            &screen,
        ))
    }

    /// Motion alone must leave the cached cursor image unchanged.
    pub(super) fn mouse_mark(&self) -> Option<Mark> {
        let (mut sample, screen) = self.visible()?;
        if !Self::mouse(sample) {
            return None;
        }
        sample.pixel = Point::default();
        Some(Mark::new(
            PenCursor::from_sample(sample, screen.scale)?,
            &screen,
        ))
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

        let sample = Self::app_is_active().then_some(*reading);
        if let Ok(mut state) = self.state.lock() {
            state.sample = sample;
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
    use note_ui::input::Phase;
    use note_ui::platform::ControlRect;
    let ghost = Ghost::new();
    let mut screen = Screen {
        suppressed: false,
        scale: 2.0,
        ..Screen::default()
    };
    let sample = Reading {
        id: 1,
        phase: Phase::Hover,
        pixel: Point::new(250.0, 300.0),
        ..Reading::default()
    };
    ghost.state.lock().unwrap().sample = Some(sample);
    for suppressed in [false, false, true, true, false, true, false] {
        screen.suppressed = suppressed;
        ghost.set_screen(screen);
        assert_eq!(ghost.canvas_cursor(), Some(!suppressed));
    }
    let pen = ghost.mark().unwrap();
    screen.tool = note_ui::ink::Tool::Lasso;
    ghost.set_screen(screen);
    let lasso = ghost.mark().unwrap();
    assert_eq!(pen.cursor, lasso.cursor);
    assert_ne!(pen, lasso);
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
    ghost.state.lock().unwrap().sample = None;
    assert_eq!(ghost.canvas_cursor(), Some(false));
}

#[test]
fn mouse_motion_reuses_the_pose_and_hit_tests_at_the_real_position() {
    use note_ui::input::Phase;
    use note_ui::platform::ControlRect;
    let ghost = Ghost::new();
    let mut screen = Screen {
        suppressed: false,
        scale: 2.,
        ..Screen::default()
    };
    screen.controls.toolbar = Some(ControlRect {
        left: 0.,
        top: 0.,
        right: 500.,
        bottom: 100.,
    });
    ghost.set_screen(screen);
    let mouse = |phase, y| {
        ghost.state.lock().unwrap().sample = Some(Reading::at(phase, Point::new(120., y)));
        assert_eq!(ghost.canvas_cursor(), Some(false));
        ghost.mouse_mark()
    };
    let hover = mouse(Phase::Hover, 101.).unwrap();
    assert_eq!(mouse(Phase::Hover, 390.25), Some(hover));
    assert_eq!(mouse(Phase::Hover, 100.), None);
    let down = mouse(Phase::Down, 200.).unwrap();
    assert_ne!(hover, down);
    assert_eq!(mouse(Phase::Move, 210.), Some(down));
    assert_eq!(mouse(Phase::Up, 220.), Some(hover));
    screen.tool = note_ui::ink::Tool::Highlighter;
    ghost.set_screen(screen);
    assert_ne!(ghost.mouse_mark().unwrap(), hover);
    screen.suppressed = true;
    ghost.set_screen(screen);
    assert_eq!(ghost.mouse_mark(), None);
    screen.suppressed = false;
    ghost.set_screen(screen);
    assert!(ghost.mouse_mark().is_some());
    for phase in [Phase::Cancel, Phase::Leave, Phase::Idle] {
        assert_eq!(mouse(phase, 250.), None);
    }
}

#[test]
fn tablet_readings_stay_on_metal_with_their_fractional_position() {
    use note_ui::input::{Phase, Tilt};
    let ghost = Ghost::new();
    ghost.set_screen(Screen {
        scale: 2.,
        suppressed: false,
        ..Screen::default()
    });
    for sample in [
        Reading {
            id: 3,
            ..Reading::default()
        },
        Reading {
            tilt: Some(Tilt::new(0., 0.)),
            ..Reading::default()
        },
        Reading {
            pressure: Some(0.8),
            ..Reading::default()
        },
        Reading {
            eraser: true,
            ..Reading::default()
        },
    ] {
        ghost.state.lock().unwrap().sample = Some(Reading {
            phase: Phase::Move,
            pixel: Point::new(123.5, 456.25),
            ..sample
        });
        assert_eq!(ghost.mouse_mark(), None);
        assert_eq!(ghost.mark().unwrap().cursor.position(), [61.75, 228.125]);
    }
}
