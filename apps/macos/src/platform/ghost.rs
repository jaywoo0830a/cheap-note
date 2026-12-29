//! One visibility decision for both cursor paths. AppKit moves the mouse image,
//! while Metal draws the changing pose and pressure of a tablet pen.

mod tilt;

use std::sync::Mutex;
use std::time::Instant;

use tilt::Motion;

use note_ui::cursor::{Mark, PenCursor};
use note_ui::input::{Phase, Point, Reading};
use note_ui::platform::{GhostFeed, Screen};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

#[derive(Default)]
struct State {
    sample: Option<Reading>,
    screen: Screen,
    motion: Option<Motion>,
}

impl State {
    fn set_sample(&mut self, sample: Option<Reading>, now: Instant) {
        let previous = self.sample;
        self.sample = sample;
        let Some((old, new)) = previous.zip(sample).filter(|(old, new)| {
            old.id == new.id
                && new.phase != Phase::Enter
                && old.tilt.is_some()
                && new.tilt.is_some()
                && !matches!(new.phase, Phase::Idle | Phase::Leave | Phase::Cancel)
        }) else {
            self.motion = None;
            return;
        };
        if old.tilt == new.tilt {
            return;
        }
        // Use the same finite, pole-clamped angles as the renderer. A new
        // target starts where the previous motion has reached right now.
        let pose = |reading| {
            PenCursor::from_sample(reading, 1.)?
                .tilt()
                .map(tilt::Pose::from)
        };
        let from = self
            .motion
            .as_ref()
            .and_then(|m| m.at(now))
            .or_else(|| pose(old));
        self.motion = from.zip(pose(new)).map(|(a, b)| Motion::new(a, b, now));
    }

    fn visible(&self) -> Option<Reading> {
        let sample = self.sample?;
        if self.screen.suppressed || self.screen.controls.held((sample.pixel.x, sample.pixel.y)) {
            return None;
        }
        Some(sample)
    }

    fn tablet(&self) -> Option<Reading> {
        self.visible().filter(|s| {
            !Ghost::mouse(*s) && !matches!(s.phase, Phase::Idle | Phase::Leave | Phase::Cancel)
        })
    }

    fn mark_at(&mut self, now: Instant) -> Option<Mark> {
        let mut sample = self.tablet()?;
        if let Some(motion) = &self.motion {
            if let Some(pose) = motion.at(now) {
                // Only this temporary display copy gets a filtered tilt.
                sample.tilt = Some(pose.into());
            } else {
                self.motion = None;
            }
        }
        Some(Mark::new(
            PenCursor::from_sample(sample, self.screen.scale)?,
            &self.screen,
        ))
    }
}

#[derive(Default)]
pub struct Ghost {
    state: Mutex<State>,
}

impl Ghost {
    pub fn new() -> Self {
        Self::default()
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
        self.state.lock().ok()?.mark_at(Instant::now())
    }

    /// Motion alone must leave the cached cursor image unchanged.
    pub(super) fn mouse_mark(&self) -> Option<Mark> {
        let state = self.state.lock().ok()?;
        let mut sample = state.visible()?;
        let screen = state.screen;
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
        let active = Self::app_is_active();
        if let Ok(mut state) = self.state.lock() {
            let now = Instant::now();
            for &reading in readings {
                state.set_sample(active.then_some(reading), now);
            }
        }
    }

    fn set_screen(&self, screen: Screen) {
        if let Ok(mut state) = self.state.lock() {
            state.screen = screen;
        }
    }

    fn canvas_cursor(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.tablet().is_some())
    }

    fn cursor_animating(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.motion.is_some() && state.tablet().is_some())
    }
}

#[test]
fn stationary_pen_survives_page_and_palette_transitions() {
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
        assert_eq!(ghost.canvas_cursor(), !suppressed);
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
    assert!(!ghost.canvas_cursor());
    screen.controls.pills[0] = None;
    ghost.set_screen(screen);
    assert!(ghost.canvas_cursor());
    ghost.state.lock().unwrap().sample = None;
    assert!(!ghost.canvas_cursor());
}

#[test]
fn mouse_motion_reuses_the_pose_and_hit_tests_at_the_real_position() {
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
        assert!(!ghost.canvas_cursor());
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
    use note_ui::input::Tilt;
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

#[cfg(test)]
mod motion_tests {
    use super::*;
    use note_ui::input::Tilt;
    use std::time::Duration;

    fn pen(x: f32, y: f32) -> Reading {
        Reading {
            id: 7,
            phase: Phase::Hover,
            tilt: Some(Tilt::new(x, y)),
            ..Reading::default()
        }
    }

    fn state() -> State {
        State {
            screen: Screen {
                scale: 2.,
                suppressed: false,
                ..Screen::default()
            },
            ..State::default()
        }
    }

    #[test]
    fn only_the_display_tilt_eases_and_it_finishes_without_another_reading() {
        let mut state = state();
        let now = Instant::now();
        let start = pen(45., 0.);
        state.set_sample(Some(start), now);
        assert_eq!(state.mark_at(now).unwrap().cursor.tilt(), start.tilt);
        let target = Reading {
            phase: Phase::Down,
            pressure: Some(0.91),
            pixel: Point::new(221.25, 904.5),
            ..pen(0., 30.)
        };
        state.set_sample(Some(target), now);
        let halfway = state
            .mark_at(now + Duration::from_millis(10))
            .unwrap()
            .cursor;
        let [x, y] = halfway.lean_direction().unwrap();
        assert!((y.atan2(x).to_degrees() - 6.).abs() < 0.01);
        assert!((30.0..45.0).contains(&halfway.lean_degrees()));
        let expected = Reading {
            tilt: halfway.tilt(),
            ..target
        };
        // Equality includes exact subpixel position, force and contact.
        assert_eq!(Some(halfway), PenCursor::from_sample(expected, 2.));
        assert_eq!(state.sample, Some(target));
        assert!(state.motion.is_some());
        let end = state
            .mark_at(now + Duration::from_millis(500))
            .unwrap()
            .cursor;
        assert_eq!(Some(end), PenCursor::from_sample(target, 2.));
        assert!(state.motion.is_none());
    }

    #[test]
    fn seam_crossing_takes_the_short_arc_and_repeated_packets_do_not_restart_it() {
        let now = Instant::now();
        let mut state = state();
        state.set_sample(Some(pen(-45., 1.)), now);
        let target = pen(-45., -1.);
        state.set_sample(Some(target), now);
        for ms in 1..=160 {
            let at = now + Duration::from_millis(ms);
            state.set_sample(Some(target), at);
            let [x, _] = state.mark_at(at).unwrap().cursor.lean_direction().unwrap();
            assert!(x < -0.999);
        }
        assert!(state.motion.is_none());
    }

    #[test]
    fn reversal_and_retargeting_are_continuous_even_at_different_frame_rates() {
        let now = Instant::now();
        let mut a = state();
        let mut b = state();
        for s in [&mut a, &mut b] {
            s.set_sample(Some(pen(45., 0.)), now);
            s.set_sample(Some(pen(-45., 0.)), now);
        }
        for ms in 1..20 {
            a.mark_at(now + Duration::from_millis(ms));
        }
        let later = now + Duration::from_millis(20);
        let tip = a.mark_at(later).unwrap().cursor;
        assert_eq!(tip, b.mark_at(later).unwrap().cursor);
        let [x, y] = tip.lean_direction().unwrap();
        assert!((y.atan2(x).to_degrees().abs() - 12.).abs() < 0.01);
        a.set_sample(Some(pen(0., 35.)), later);
        assert_eq!(tip, a.mark_at(later).unwrap().cursor);
    }

    #[test]
    fn an_upright_pen_retracts_without_spinning_and_new_visits_start_fresh() {
        let now = Instant::now();
        let mut s = state();
        for reset in [
            None,
            Some(Reading::at(Phase::Hover, Point::default())),
            Some(Reading {
                id: 8,
                ..pen(30., 0.)
            }),
            Some(Reading {
                phase: Phase::Cancel,
                ..pen(30., 0.)
            }),
            Some(Reading {
                phase: Phase::Leave,
                ..pen(30., 0.)
            }),
            Some(pen(f32::NAN, 0.)),
        ] {
            s.set_sample(Some(pen(0., 35.)), now);
            assert!(s.motion.is_none());
            s.set_sample(Some(pen(0., 0.)), now);
            let at = now + Duration::from_millis(20);
            let c = s.mark_at(at).unwrap().cursor;
            assert!(c.lean_direction().unwrap()[1] > 0.999);
            assert!(c.lean_degrees() < 35.);
            s.set_sample(reset, at);
            assert!(s.motion.is_none());
        }
    }
}
