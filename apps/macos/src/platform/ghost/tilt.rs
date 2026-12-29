//! Smooth the displayed barrel in polar coordinates around the live nib.

use std::time::Instant;

use note_ui::cursor::MIN_LEAN_DEGREES;
use note_ui::input::Tilt;

// Ease small changes, and limit large turns to 5 degrees per 120 Hz frame.
const TURN_RATE: f32 = 600.0;
const TURN_TIME: f32 = 0.045;
const LEAN_TIME: f32 = 0.030;
const SETTLED: f32 = 0.1;

#[derive(Clone, Copy)]
pub(super) struct Pose {
    bearing: f32,
    lean: f32,
}

impl From<Tilt> for Pose {
    fn from(tilt: Tilt) -> Self {
        let x = tilt.x.to_radians().tan();
        let y = tilt.y.to_radians().tan();
        Self {
            bearing: y.atan2(x).to_degrees(),
            lean: x.hypot(y).atan().to_degrees(),
        }
    }
}

impl From<Pose> for Tilt {
    fn from(pose: Pose) -> Self {
        let (sin, cos) = pose.bearing.to_radians().sin_cos();
        let slope = pose.lean.to_radians().tan();
        Tilt::new(
            (slope * cos).atan().to_degrees(),
            (slope * sin).atan().to_degrees(),
        )
    }
}

pub(super) struct Motion {
    start: Instant,
    from: Pose,
    to: Pose,
    turn: f32,
}

impl Motion {
    pub(super) fn new(mut from: Pose, mut to: Pose, start: Instant) -> Self {
        // Below the renderer's visibility threshold there is no useful
        // bearing. Collapse or extend the barrel along its visible axis.
        if to.lean < MIN_LEAN_DEGREES {
            to.bearing = from.bearing;
        } else if from.lean < MIN_LEAN_DEGREES {
            from.bearing = to.bearing;
        }
        let turn = (to.bearing - from.bearing + 180.).rem_euclid(360.) - 180.;
        Self {
            start,
            from,
            to,
            turn,
        }
    }

    /// Evaluate from the last change of target. Additional redraws or
    /// repeated packets at the same angle cannot speed up the motion.
    pub(super) fn at(&self, now: Instant) -> Option<Pose> {
        if self.from.lean < MIN_LEAN_DEGREES && self.to.lean < MIN_LEAN_DEGREES {
            return None;
        }
        let dt = now.saturating_duration_since(self.start).as_secs_f32();
        // Switch from constant speed to exponential easing where their
        // velocities match, so the turn slows down without a visible kink.
        let distance = self.turn.abs();
        let cruise = (distance / TURN_RATE - TURN_TIME).max(0.);
        let remaining =
            (distance - TURN_RATE * dt.min(cruise)) * (-(dt - cruise).max(0.) / TURN_TIME).exp();
        let lean_error = (self.from.lean - self.to.lean) * (-dt / LEAN_TIME).exp();
        if remaining < SETTLED && lean_error.abs() < SETTLED {
            return None;
        }
        Some(Pose {
            bearing: self.from.bearing + (distance - remaining).copysign(self.turn),
            lean: self.to.lean + lean_error,
        })
    }
}
