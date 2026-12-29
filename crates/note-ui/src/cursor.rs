//! The on-screen cursor: where the pen is, and the way it leans.
//!
//! The UI resolves the tool and geometry once for both native backends.
//! macOS uses a native mouse cursor and draws tablet poses in Metal.
//! Windows rasterises to a layered window.
//! Neither backend needs to infer which tool the pen represents.
//!
//! ## The convention, which is the whole design
//!
//! `pen-windows` says what each axis means: `tilt_x` is positive to the right and `tilt_y` is
//! positive toward the user, and the pen's axis is `(tan tilt_x, tan tilt_y, 1)`. So the body of
//! the pen extends from the nib along
//!
//! ```text
//!     direction = normalize(tan(tilt_x), tan(tilt_y))
//! ```
//!
//! in **window** coordinates — where x grows to the right and y grows *down*, toward the user,
//! which is the same way round as the reading. There is no sign flip and no mirror: lean the pen
//! to the right and the ghost extends to the right of the nib, which is where the hand is.
//!
//! The lean from the vertical is `Tilt::from_normal` — the tangents, not a sum of angles — and the
//! drawn length is a pen's projection onto the screen, `length * sin(lean)`. Standing straight up,
//! no body shows at all; laid flat, the body is at its longest. So the *direction* of the ghost is
//! the compass bearing of the lean, and its *length* is the angle.
//!
mod mark;
pub mod raster;
mod stylus;
pub use mark::Mark;
pub use stylus::{Body, StylusVertex};

use crate::input::{Phase, Reading, Tilt};

/// Maximum projected stylus length in logical pixels at 100% UI scale.
pub const BODY_LENGTH: f32 = 60.0;

/// The least lean that draws a body, in degrees.
///
/// Below this the direction is dominated by the digitizer's own noise, and a stub of a pen that swings around the nib is
/// worse than no body at all: the nib mark already says where the ink is.
const MIN_LEAN_DEGREES: f32 = 2.0;

/// The lean at which the body is drawn at full strength, in degrees.
///
/// Between [`MIN_LEAN_DEGREES`] and this the body gains its weight as it gains its length, so there is no lean at which
/// a shape appears out of nothing: it arrives as the faintest of stubs and settles into a pen. The span is short
/// because a pen is almost never more than a little off vertical in the hand, and a ramp that only resolved at 16
/// degrees left an ordinary grip drawn at half its weight — which is the same thing as not being seen. See
/// [`PenCursor::body_fade`].
const FULL_LEAN_DEGREES: f32 = 8.0;

/// Keep the finest nib visible and cap the preview at extreme page zoom.
/// Every marker width fits at 100% and 200% page zoom.
pub const NIB_RADIUS_MIN: f32 = 1.2;
pub const NIB_RADIUS_MAX: f32 = 36.0;

/// Half the projected stroke width in logical window pixels.
pub fn nib_radius_for_width(width: f32) -> f32 {
    if !width.is_finite() {
        return NIB_RADIUS_MIN;
    }

    (width * 0.5).clamp(NIB_RADIUS_MIN, NIB_RADIUS_MAX)
}

const NIB_ALPHA: f32 = 0.95;
const BODY_ALPHA: f32 = 0.93;
const BODY_AIR_ALPHA: f32 = 0.84;

/// Where the pen is and how it leans: everything needed to draw a cursor for it.
///
/// `Copy` and `PartialEq` so the frame loop can ask whether the cursor moved without asking the
/// ink model to report it. A pen in range but not touching lays no ink, and yet its cursor still
/// has to follow it around the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PenCursor {
    /// The nib's position, in logical window pixels.
    x: f32,
    y: f32,
    /// The lean, or `None` when the device reports no tilt.
    tilt: Option<Tilt>,
    touching: bool,
    erasing: bool,
    /// Normalized contact force for the spring travel of the lead.
    force: f32,
}

impl PenCursor {
    /// The cursor a reading asks for, or `None` when there is no pen to draw one for.
    ///
    /// `scale` is the window's DPI scale factor, because `pen-windows` reports **physical** client
    /// pixels and GPUI paints in **logical** ones. This is the same division ink does in
    /// `InkDocument::consume`, and for the same reason: if the two ever differed, the ghost would
    /// float away from the ink it is meant to describe.
    ///
    /// The phases that end a visit yield `None`. The pen has left detection range, or the system
    /// has taken the pointer away, and a cursor left behind at the last position it was seen would
    /// be a lie about where the pen is.
    pub fn from_sample(sample: Reading, scale: f32) -> Option<Self> {
        match sample.phase {
            Phase::Idle | Phase::Leave | Phase::Cancel => None,
            _ => {
                let scale = crate::paint::finite_or_one(scale);

                Some(PenCursor {
                    x: sample.pixel.x / scale,
                    y: sample.pixel.y / scale,
                    tilt: sample
                        .tilt
                        .filter(|t| t.x.is_finite() && t.y.is_finite())
                        .map(|t| {
                            // tan(90°) in f32 crosses the pole and reverses the azimuth.
                            Tilt::new(t.x.clamp(-89.95, 89.95), t.y.clamp(-89.95, 89.95))
                        }),
                    force: if sample.phase.is_touching() {
                        sample
                            .applied_pressure()
                            .filter(|p| p.is_finite())
                            .unwrap_or(0.4)
                            .clamp(0.0, 1.0)
                    } else {
                        0.0
                    },
                    touching: sample.phase.is_touching(),
                    erasing: sample.uses_eraser(),
                })
            }
        }
    }

    /// The nib's position, in logical window pixels.
    pub fn position(self) -> [f32; 2] {
        [self.x, self.y]
    }

    /// The lean, or `None` when the device reports no tilt.
    pub fn tilt(self) -> Option<Tilt> {
        self.tilt
    }

    /// The angle between the pen and the surface normal, in degrees.
    ///
    /// `0` is straight up and `90` is flat on the paper. A pen that reports no tilt is reported as
    /// straight up, which is the only honest answer: nothing was measured.
    pub fn lean_degrees(self) -> f32 {
        self.tilt.map(Tilt::from_normal).unwrap_or(0.0)
    }

    /// The direction the pen's body lies in, as a unit vector in window coordinates.
    pub fn lean_direction(self) -> Option<[f32; 2]> {
        let tilt = self.tilt?;
        let (x, y) = (tilt.x.to_radians().tan(), tilt.y.to_radians().tan());
        let length = (x * x + y * y).sqrt();

        // A pen reported as perfectly upright has no direction to point in.
        (length > 0.0).then(|| [x / length, y / length])
    }

    /// How long the drawn body is, in logical pixels at 100%.
    pub fn body_length(self) -> f32 {
        self.body_length_at(1.0)
    }

    /// How long the drawn body is after the interface scale has been applied.
    ///
    /// `unit` is the interface scale's factor — `1.0` at 100%, `0.5` at 50% — not the window's DPI
    /// scale. The body is an interface hint, so it follows the person's own scale; the nib mark is
    /// not, because it previews the ink's width (see [`nib_radius_for_width`]).
    pub fn body_length_at(self, unit: f32) -> f32 {
        let lean = self.lean_degrees();
        if lean < MIN_LEAN_DEGREES {
            return 0.0;
        }

        // A pen of length L leaning by `lean` from the normal projects to `L * sin(lean)` on the
        // screen, so the drawn length *is* the angle rather than a decoration of it.
        BODY_LENGTH * sane_unit(unit) * lean.to_radians().sin()
    }

    /// How strongly the body is drawn, from nothing at [`MIN_LEAN_DEGREES`] to full at
    /// [`FULL_LEAN_DEGREES`].
    ///
    /// The drawn length already ramps with the lean, but a length of eight pixels is still a shape
    /// that was not there a moment ago. Ramping the weight too means the body arrives instead of
    /// appearing: a caller multiplies its alphas by this.
    pub fn body_fade(self) -> f32 {
        let lean = self.lean_degrees();

        ((lean - MIN_LEAN_DEGREES) / (FULL_LEAN_DEGREES - MIN_LEAN_DEGREES)).clamp(0.0, 1.0)
    }

    /// Whether the nib is on the paper for this cursor.
    pub fn is_touching(self) -> bool {
        self.touching
    }

    /// Touching down strengthens the stylus.
    pub fn body_alpha(self) -> f32 {
        if self.touching {
            BODY_ALPHA
        } else {
            BODY_AIR_ALPHA
        }
    }

    /// The pen's body as a shape to draw at 100%, or `None` when the pen is too upright to show one.
    pub fn body_shape(self) -> Option<Body> {
        self.body_shape_at(1.0)
    }

    /// Pose measured by the device. A mouse has no measured pose.
    pub fn body_shape_at(self, unit: f32) -> Option<Body> {
        Body::measured(self, sane_unit(unit))
    }
}

/// A scale factor of nought, a negative, or a NaN is a scale of one.
///
/// One bad number should leave the cursor at its shipped size rather than erase it or fill the
/// window with it. [`crate::paint::finite_or_one`]'s rule, and the same one the ghost and the overlay
/// apply to the scale they draw at — so a bad number leaves the pen where the ink is rather than where
/// a second opinion put it.
fn sane_unit(unit: f32) -> f32 {
    crate::paint::finite_or_one(unit)
}

#[cfg(test)]
mod tests;
