//! Cursor visibility, proximity and tilt from normalized pen readings.
//! The host supplies focus and maps native events into physical client pixels.

mod tilt;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use tilt::Motion;

use crate::cursor::{Mark, PenCursor};
use crate::ink::Tool;
use crate::input::{Phase, Point, Reading, Tilt};
use crate::platform::{GhostFeed, Screen};

const TILT_FRAME_INTERVAL: Duration = Duration::from_millis(8);
/// Avoid allocating and rebuilding large native mouse bitmaps during zoom.
const MAX_MOUSE_RADIUS: f32 = 48.0;
/// Suppress brief out/in cycles at the digitizer boundary. The pen inbox
/// still receives Leave immediately and closes the stroke.
const PROXIMITY_GRACE: Duration = Duration::from_millis(50);

#[derive(Default)]
struct State {
    sample: Option<Reading>,
    screen: Screen,
    motion: Option<Motion>,
    leave_at: Option<Instant>,
}

impl State {
    fn set_sample(&mut self, sample: Option<Reading>, now: Instant) {
        let Some(mut new) = sample.filter(|s| !matches!(s.phase, Phase::Idle | Phase::Cancel))
        else {
            self.clear();
            return;
        };

        // Proximity has no pose. Restoring native cursor regions after a
        // real departure also generates MouseEntered with a stationary
        // pointer. Only an actual mouse move or click can take over then.
        if new.phase == Phase::Enter
            && (!Ghost::mouse(new) || self.sample.is_some_and(|last| !Ghost::mouse(last)))
        {
            return;
        }
        if new.phase == Phase::Leave {
            self.leave(new.id, now);
            return;
        }

        let expired = self.leave_at.take().is_some_and(|end| now >= end);
        let previous = self.sample.filter(|old| !expired && old.id == new.id);
        if Ghost::mouse(new) {
            self.motion = None;
            self.sample = Some(new);
            return;
        }

        // A partial packet can update position and pressure without
        // resetting the angle. A measured zero is a real upright pose.
        new.tilt = new
            .tilt
            .filter(|t| t.x.is_finite() && t.y.is_finite())
            .or_else(|| previous.and_then(|old| old.tilt));
        self.sample = Some(new);
        let Some(old) = previous else {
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

    fn clear(&mut self) {
        self.sample = None;
        self.motion = None;
        self.leave_at = None;
    }

    fn leave(&mut self, id: u32, now: Instant) {
        if self.sample.is_some_and(|s| s.id != id) {
            return;
        }
        let Some(mut last) = self.canvas_at(now).filter(|s| !Ghost::mouse(*s)) else {
            self.clear();
            return;
        };
        // Freeze the displayed pose once. Repeated edges cannot extend
        // the deadline or cause a jump to the unfiltered target angle.
        if let Some(pose) = self.motion.take().and_then(|motion| motion.at(now)) {
            last.tilt = Some(pose.into());
        }
        self.sample = Some(last);
        self.leave_at.get_or_insert(now + PROXIMITY_GRACE);
    }

    fn visible(&self) -> Option<Reading> {
        let sample = self.sample?;
        if self.screen.suppressed || self.screen.controls.held((sample.pixel.x, sample.pixel.y)) {
            return None;
        }
        Some(sample)
    }

    fn native_mouse(&self, sample: Reading) -> bool {
        Ghost::mouse(sample)
            && match self.screen.tool {
                Tool::Eraser => self.screen.erase_radius <= MAX_MOUSE_RADIUS,
                Tool::Highlighter => self.screen.nib_radius <= MAX_MOUSE_RADIUS,
                Tool::Pen => !(self.screen.sync_tip && sample.phase.is_touching()),
                Tool::Lasso => true,
            }
    }

    fn canvas_at(&self, now: Instant) -> Option<Reading> {
        if self.leave_at.is_some_and(|end| now >= end) {
            return None;
        }
        self.visible().filter(|s| !self.native_mouse(*s))
    }

    fn mark_at(&mut self, now: Instant) -> Option<Mark> {
        let mut sample = self.canvas_at(now)?;
        // Until the first measured tilt only the nib has a known shape.
        sample.tilt.get_or_insert(Tilt::default());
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

    /// Device zero is reserved for the mouse. Sensor readings always use the canvas.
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
    pub fn mouse_mark(&self) -> Option<Mark> {
        let state = self.state.lock().ok()?;
        let mut sample = state.visible()?;
        let screen = state.screen;
        if !state.native_mouse(sample) {
            return None;
        }
        sample.pixel = Point::default();
        Some(Mark::new(
            PenCursor::from_sample(sample, screen.scale)?,
            &screen,
        ))
    }

    /// Discard the last pose and any scheduled animation after focus loss.
    pub fn clear(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.clear();
        }
    }
}

impl GhostFeed for Ghost {
    fn offer(&self, readings: &[Reading]) {
        if let Ok(mut state) = self.state.lock() {
            let now = Instant::now();
            for &reading in readings {
                state.set_sample(Some(reading), now);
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
            .is_ok_and(|state| state.canvas_at(Instant::now()).is_some())
    }

    fn next_cursor_frame(&self, last: Instant) -> Option<Instant> {
        let state = self.state.lock().ok()?;
        state
            .leave_at
            .or_else(|| state.motion.as_ref().map(|_| last + TILT_FRAME_INTERVAL))
    }
}

#[test]
fn stationary_pen_survives_page_and_palette_transitions() {
    use crate::platform::ControlRect;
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
    screen.tool = crate::ink::Tool::Lasso;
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
    use crate::platform::ControlRect;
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
    screen.tool = crate::ink::Tool::Highlighter;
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
fn zooming_an_eraser_moves_a_large_mouse_cursor_to_the_canvas_and_back() {
    let ghost = Ghost::new();
    ghost.offer(&[Reading::at(Phase::Hover, Point::new(46., 128.))]);
    let screen = |erase_radius| Screen {
        tool: Tool::Eraser,
        erase_radius,
        scale: 2.,
        suppressed: false,
        ..Screen::default()
    };
    ghost.set_screen(screen(14.));
    let mouse = ghost.mouse_mark().unwrap();
    assert!(!ghost.canvas_cursor());
    ghost.set_screen(screen(21.));
    assert_ne!(ghost.mouse_mark().unwrap(), mouse);
    ghost.set_screen(screen(224.));
    assert!(ghost.mouse_mark().is_none());
    assert!(ghost.canvas_cursor());
    assert_eq!(ghost.mark().unwrap().cursor.position(), [23., 64.]);
    ghost.set_screen(screen(14.));
    assert_eq!(ghost.mouse_mark(), Some(mouse));
    assert!(!ghost.canvas_cursor());
    assert!(ghost.mark().is_none());
}

#[test]
fn oversized_marker_preview_does_not_allocate_a_native_mouse_bitmap() {
    let ghost = Ghost::new();
    ghost.offer(&[Reading::at(Phase::Hover, Point::new(120., 100.))]);
    ghost.set_screen(Screen {
        tool: Tool::Highlighter,
        nib_radius: 90.,
        suppressed: false,
        ..Screen::default()
    });
    assert!(ghost.mouse_mark().is_none());
    let mut right = 0.0f32;
    ghost.mark().unwrap().paint_tip([120., 100.], 1., |tri| {
        for v in tri {
            right = right.max(v.position[0]);
        }
    });
    assert_eq!(right, 210.);
}

#[test]
fn tablet_readings_stay_on_the_canvas_with_their_fractional_position() {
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

    fn edge(phase: Phase) -> Reading {
        Reading {
            id: 7,
            phase,
            ..Reading::default()
        }
    }

    #[test]
    fn losing_focus_clears_both_motion_and_proximity_grace() {
        let ghost = Ghost::new();
        ghost.set_screen(state().screen);
        ghost.offer(&[pen(6., 2.), pen(-6., 2.)]);
        assert!(ghost.next_cursor_frame(Instant::now()).is_some());
        ghost.clear();
        assert_eq!(ghost.mark(), None);
        assert_eq!(ghost.next_cursor_frame(Instant::now()), None);

        ghost.offer(&[pen(2., 6.), edge(Phase::Leave)]);
        assert!(ghost.next_cursor_frame(Instant::now()).is_some());
        ghost.clear();
        assert_eq!(ghost.next_cursor_frame(Instant::now()), None);
        assert!(!ghost.canvas_cursor());
        ghost.offer(&[edge(Phase::Enter)]);
        assert_eq!(ghost.mark(), None);
    }

    #[test]
    fn entry_waits_for_the_real_point_without_installing_a_mouse_pose() {
        let ghost = Ghost::new();
        let now = Instant::now();
        ghost.set_screen(state().screen);
        let offer = |sample| ghost.state.lock().unwrap().set_sample(Some(sample), now);
        offer(edge(Phase::Enter));
        assert_eq!(ghost.mouse_mark(), None);
        assert!(!ghost.canvas_cursor());
        offer(pen(6., 2.));
        let measured = ghost.mark().unwrap();
        assert_eq!(measured.cursor.tilt(), Some(Tilt::new(6., 2.)));
        // A duplicate entry may come after the point, even as MouseEntered.
        for id in [7, 0] {
            offer(Reading {
                id,
                ..edge(Phase::Enter)
            });
            assert_eq!(ghost.mark(), Some(measured));
            assert_eq!(ghost.mouse_mark(), None);
        }
        assert_eq!(ghost.next_cursor_frame(now), None);
    }

    #[test]
    fn missing_axes_keep_the_last_tilt_and_the_new_position() {
        let now = Instant::now();
        let mut s = state();
        s.set_sample(Some(edge(Phase::Hover)), now);
        assert_eq!(s.mark_at(now).unwrap().cursor.body_shape(), None);
        let pen = pen(7., 9.);
        s.set_sample(Some(pen), now);
        assert_eq!(s.mark_at(now).unwrap().cursor.tilt(), pen.tilt);
        for tilt in [None, Some(Tilt::new(f32::NAN, 2.))] {
            let sample = Reading {
                tilt,
                phase: Phase::Move,
                pixel: Point::new(123.5, 222.5),
                pressure: Some(0.73),
                ..pen
            };
            s.set_sample(Some(sample), now);
            let expected = Reading {
                tilt: pen.tilt,
                ..sample
            };
            assert_eq!(
                Some(s.mark_at(now).unwrap().cursor),
                PenCursor::from_sample(expected, 2.)
            );
        }
        s.set_sample(
            Some(Reading {
                id: 8,
                ..edge(Phase::Hover)
            }),
            now,
        );
        assert_eq!(s.mark_at(now).unwrap().cursor.body_shape(), None);
    }

    #[test]
    fn brief_range_losses_hold_the_pose_without_extending_the_expiry() {
        let ghost = Ghost::new();
        let now = Instant::now();
        ghost.set_screen(state().screen);
        let offer = |sample, at| ghost.state.lock().unwrap().set_sample(Some(sample), at);
        let draw = |at| ghost.state.lock().unwrap().mark_at(at);
        offer(pen(14., 0.), now);
        offer(pen(-14., 0.), now);
        let leave = now + Duration::from_millis(12);
        let held = draw(leave).unwrap();
        offer(edge(Phase::Leave), leave);
        let until = leave + PROXIMITY_GRACE;
        let before = until - Duration::from_millis(1);
        for phase in [Phase::Enter, Phase::Leave, Phase::Enter] {
            offer(edge(phase), before);
            assert_eq!(draw(before), Some(held));
            assert_eq!(ghost.mouse_mark(), None);
            assert_eq!(ghost.next_cursor_frame(before), Some(until));
        }
        assert_eq!(draw(until), None);
        // A host may refresh tracking areas when the arrow returns.
        offer(Reading::at(Phase::Enter, Point::new(10., 20.)), until);
        assert_eq!(ghost.mouse_mark(), None);
        assert_eq!(draw(until), None);
        offer(pen(0., 8.), until);
        assert_eq!(draw(until).unwrap().cursor.tilt(), Some(Tilt::new(0., 8.)));
        assert_eq!(ghost.next_cursor_frame(until), None);
    }

    #[test]
    fn a_new_point_or_mouse_or_window_exit_takes_effect_immediately() {
        let now = Instant::now();
        let mut s = state();
        s.set_sample(Some(pen(5., 0.)), now);
        s.set_sample(Some(edge(Phase::Leave)), now);
        s.set_sample(Some(edge(Phase::Enter)), now);
        let next = Reading {
            phase: Phase::Down,
            pixel: Point::new(40., 90.),
            ..pen(6., 0.)
        };
        s.set_sample(Some(next), now);
        let mark = s.mark_at(now).unwrap();
        assert!(mark.cursor.is_touching());
        assert_eq!(mark.cursor.position(), [20., 45.]);
        assert_eq!(s.leave_at, None);
        for change in [
            Some(Reading::at(Phase::Hover, Point::default())),
            Some(edge(Phase::Cancel)),
            None,
        ] {
            s.set_sample(Some(next), now);
            s.set_sample(Some(edge(Phase::Leave)), now);
            s.set_sample(change, now);
            assert_eq!(s.mark_at(now), None);
            assert_eq!(s.leave_at, None);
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
        ] {
            let mut s = state();
            s.set_sample(Some(pen(0., 35.)), now);
            assert!(s.motion.is_none());
            s.set_sample(Some(pen(0., 0.)), now);
            let at = now + Duration::from_millis(20);
            let c = s.mark_at(at).unwrap().cursor;
            assert!(c.lean_direction().unwrap()[1] > 0.999);
            assert!(c.lean_degrees() < 35.);
            s.set_sample(reset, at);
            assert!(s.motion.is_none());
            let later = at + PROXIMITY_GRACE;
            let next = pen(10., 0.);
            s.set_sample(Some(next), later);
            assert_eq!(s.mark_at(later).unwrap().cursor.tilt(), next.tilt);
            assert!(s.motion.is_none());
        }
    }
}

#[test]
fn tip_sync_handles_tablet_and_mouse_contact_without_changing_hover_or_eraser() {
    let ghost = Ghost::new();
    let mut screen = Screen {
        suppressed: false,
        sync_tip: true,
        ..Screen::default()
    };
    ghost.set_screen(screen);
    let mut r = Reading::at(Phase::Hover, Point::new(50., 60.));
    let tip = Some([55., 63.]);
    ghost.offer(&[r]);
    assert!(ghost.mouse_mark().is_some());
    r.phase = Phase::Down;
    ghost.offer(&[r]);
    assert!(ghost.mouse_mark().is_none());
    let contact = ghost.mark().unwrap().at_ink_tip(tip);
    assert_eq!(contact.cursor.position(), tip.unwrap());
    assert_eq!(ghost.mark().unwrap().cursor.position(), [50., 60.]);
    r.phase = Phase::Up;
    ghost.offer(&[r]);
    assert!(ghost.mouse_mark().is_some());
    r.id = 1;
    r.tilt = Some(Tilt::new(25., 45.));
    r.phase = Phase::Hover;
    ghost.offer(&[r]);
    let hover = ghost.mark().unwrap();
    assert_eq!(hover, hover.at_ink_tip(tip));
    r.phase = Phase::Down;
    ghost.offer(&[r]);
    let preset = ghost.mark().unwrap();
    let mut before = 0;
    let mut after = 0;
    preset.paint([0.; 2], 1., |_| before += 1);
    preset.at_ink_tip(tip).paint([0.; 2], 1., |_| after += 1);
    assert!(after > 0 && after < before);
    screen.tool = Tool::Eraser;
    ghost.set_screen(screen);
    let eraser = ghost.mark().unwrap();
    assert_eq!(eraser, eraser.at_ink_tip(tip));
}
