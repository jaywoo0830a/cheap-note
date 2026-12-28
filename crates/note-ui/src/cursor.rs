//! The on-screen cursor: where the pen is, and the way it leans.
//!
//! The UI resolves the tool and geometry once for both native backends.
//! macOS draws on the Metal canvas. Windows rasterises to a layered window.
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
pub use mark::{Mark, Shape};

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

/// How wide the drawn body is at the nib, in logical pixels at 100%.
const BODY_NIB_WIDTH: f32 = 1.4;

/// How wide the drawn body is at its far end, in logical pixels at 100%.
///
/// The taper is what makes the shape read as a pen rather than as a smudge, and it is also what
/// carries the direction: the narrow end is the nib, so the ghost cannot be read the wrong way
/// round.
const BODY_TAIL_WIDTH: f32 = 4.6;

/// Where the body's edge swells, as a fraction of its length from the nib.
///
/// The flanks are curves through a control point here, rather than straight edges between the nib
/// and the far end. That is the whole difference between a body that rounds outward toward its far
/// end and a wedge: a wedge has an apex pointing at the nib, and an apex is the one shape a pen is
/// not.
const BODY_BULGE: f32 = 0.72;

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
const BODY_HALO_GROW: f32 = 0.85;
const BODY_HALO_ALPHA: f32 = 0.24;
const BODY_ALPHA: f32 = 0.68;
const BODY_AIR_ALPHA: f32 = 0.42;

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
                    tilt: sample.tilt,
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

    /// Touching down strengthens the stylus and clears the hover guide.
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

    /// The pen's body as a shape to draw after the interface scale has been applied.
    ///
    /// `Body` is `Copy` and its outline is a fixed array rather than a path, so building it costs
    /// no allocation: this is rebuilt whenever the pen moves.
    ///
    /// `unit` scales the body's length and its two widths, so the whole rod keeps its proportions.
    pub fn body_shape_at(self, unit: f32) -> Option<Body> {
        let along = self.lean_direction()?;
        let length = self.body_length_at(unit);
        if length <= 0.0 {
            return None;
        }

        let unit = sane_unit(unit);

        Some(Body {
            nib: [self.x, self.y],
            along,
            across: [-along[1], along[0]],
            length,
            nib_half: BODY_NIB_WIDTH * unit / 2.0,
            tail_half: BODY_TAIL_WIDTH * unit / 2.0,
        })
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

/// The pen's body: a slender spindle from the nib, swelling to a round far end.
///
/// Seven points rather than four, because the flanks are curves and the end is a cap. A quad cannot
/// be rotated and pointing somewhere is the entire point of the shape, but a quad *drawn as*
/// straight edges leaves two corners at the far end and a narrower one at the nib — a wedge. Three
/// quadratic curves swell the flanks and round the far end, and the shape then reads as a body seen
/// at an angle rather than as an arrowhead painted over the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// The centre of the nib end.
    nib: [f32; 2],
    /// A unit vector from the nib end toward the far end.
    along: [f32; 2],
    /// A unit vector across the body, so that `+1` is one flank and `-1` the other.
    across: [f32; 2],
    /// The distance from the nib end to the far end's centre, in logical pixels.
    length: f32,
    /// Half the body's width at the nib end.
    nib_half: f32,
    /// Half the body's width at the far end.
    tail_half: f32,
}

impl Body {
    /// The seven points the outline is drawn through, each edge pushed out by `grow` pixels.
    ///
    /// The order is the order they are drawn in, and it is the whole contract: nib-left, flank
    /// control, far-left, cap control, far-right, flank control, nib-right. Every control point is
    /// the single one of a quadratic, so a caller draws three curves and closes the shape.
    ///
    /// `grow` is what makes the soft edge: the same outline, a pixel wider all round, painted first
    /// and fainter — one step of the trick the page's shadow uses. It grows the shape *outward*, so
    /// the far end reaches `grow` further while the nib end stays where the pen is: the halo sits
    /// behind the nib mark, and a soft edge that pushed the tip of the body out by twice as much as
    /// its flanks would be a shape being stretched rather than enlarged.
    pub fn outline(self, grow: f32) -> [[f32; 2]; 7] {
        let grow = grow.max(0.0);
        let (along, across) = (self.along, self.across);
        let nib_half = self.nib_half + grow;
        let tail_half = self.tail_half + grow;
        let far = self.far();

        // A point beside `base`: `side` is which flank, and the width is measured from the body's
        // own axis at that place.
        let beside = |base: [f32; 2], half: f32, side: f32| {
            [
                base[0] + across[0] * half * side,
                base[1] + across[1] * half * side,
            ]
        };

        // Where the flank swells: most of the way along, already at the far end's width. The curve
        // through it leaves the nib almost straight and bulges near the far end, which is what a
        // body seen looking down its own length does.
        let swell = [
            self.nib[0] + along[0] * self.length * BODY_BULGE,
            self.nib[1] + along[1] * self.length * BODY_BULGE,
        ];

        // A quadratic reaches half of the distance to its control point, so a control twice the
        // cap's radius puts the drawn end exactly one radius beyond the far end.
        let cap = [
            far[0] + along[0] * tail_half * 2.0,
            far[1] + along[1] * tail_half * 2.0,
        ];

        [
            beside(self.nib, nib_half, 1.0),
            beside(swell, tail_half, 1.0),
            beside(far, tail_half, 1.0),
            cap,
            beside(far, tail_half, -1.0),
            beside(swell, tail_half, -1.0),
            beside(self.nib, nib_half, -1.0),
        ]
    }

    /// The centre of the round far end.
    pub fn far(self) -> [f32; 2] {
        [
            self.nib[0] + self.along[0] * self.length,
            self.nib[1] + self.along[1] * self.length,
        ]
    }
}

#[cfg(test)]
mod tests;
