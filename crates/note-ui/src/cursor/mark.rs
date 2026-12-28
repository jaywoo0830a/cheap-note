//! Cursor geometry in device pixels, shared by Metal and the Windows overlay.
//! Each primitive is borrowed only for the call that draws it. There is no path
//! allocation, animation clock or interpolation of the input position.

use super::{PenCursor, NIB_ALPHA, NIB_RADIUS_MAX, NIB_RADIUS_MIN};
use crate::canvas::relative_luminance;
use crate::ink::{Tool, HIGHLIGHTER_ALPHA};
use crate::paint::finite_or_one;
use crate::platform::Screen;
use crate::theme::PRIMARY_RGB;

type Point = [f32; 2];

/// The colour and opacity of each primitive travel separately, in drawing order.
pub enum Shape<'a> {
    /// A convex, closed polygon with no repeated end point.
    Polygon(&'a [Point]),
    /// A disc when the inner radius is zero, otherwise a hollow ring.
    Circle {
        centre: Point,
        inner: f32,
        outer: f32,
    },
}

fn disc(centre: Point, outer: f32) -> Shape<'static> {
    Shape::Circle {
        centre,
        inner: 0.0,
        outer,
    }
}

/// A snapshot of the active tool and pen. A tool change repaints even if the
/// pointer stays still or both tools use the same ink.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub cursor: PenCursor,
    pub unit: f32,
    pub(super) tool: Tool,
    pub(super) colour: u32,
    pub(super) dark_paper: bool,
    radius: f32,
}

impl Mark {
    pub fn new(cursor: PenCursor, screen: &Screen) -> Self {
        let tool = if cursor.erasing {
            Tool::Eraser
        } else {
            screen.tool
        };
        let unit = finite_or_one(screen.unit);
        // Keep the tip visible at low zoom and avoid a very large solid
        // blot while writing at maximum zoom. Guides follow the UI scale.
        let radius = match tool {
            Tool::Pen => screen.nib_radius.clamp(NIB_RADIUS_MIN, 9.0),
            Tool::Highlighter => screen.nib_radius.clamp(3.0, NIB_RADIUS_MAX),
            Tool::Eraser => screen.eraser_radius.clamp(5.0, NIB_RADIUS_MAX),
            Tool::Lasso => 6.5 * unit.max(0.8),
        };
        Self {
            cursor,
            unit,
            tool,
            colour: screen.colour & 0xFF_FFFF,
            dark_paper: screen.dark_paper,
            radius: if radius.is_finite() {
                radius
            } else {
                NIB_RADIUS_MIN
            },
        }
    }

    /// The overlay can be reused across tools, page zoom and tilt changes.
    pub fn reach(unit: f32) -> f32 {
        let unit = finite_or_one(unit);
        let body = super::stylus::MAX_REACH * unit;
        let tip = NIB_RADIUS_MAX + 6.0 * unit.max(1.0);
        body.max(tip) + 3.0
    }

    /// Draw the contact point and tool guide on top of the stylus.
    /// `nib` is the original subpixel input position in the target surface.
    /// Scale the geometry once, keeping this anchor fixed across every layer.
    pub fn paint_guide(&self, nib: Point, scale: f32, mut draw: impl FnMut(Shape<'_>, u32, f32)) {
        let scale = finite_or_one(scale);
        let unit = self.unit * scale;
        let line = unit.max(0.85 * scale);
        let r = self.radius * scale;
        let down = self.cursor.is_touching();
        let dark = self.dark_paper;
        let blue = if dark { 0x91_C1_FF } else { PRIMARY_RGB };
        let edge = if dark { 0xEF_F6_FF } else { 0x18_26_3C };
        let back = if dark { 0x10_1C_30 } else { 0xFF_FF_FF };
        let ring = |radius: f32, width: f32| Shape::Circle {
            centre: nib,
            inner: (radius - width * 0.5).max(0.0),
            outer: radius + width * 0.5,
        };

        match self.tool {
            Tool::Pen => {
                // A measured upright pen needs the guide on its own. When
                // the barrel is visible keep the contact point unobstructed.
                let visible = self.cursor.tilt().map_or(1., |_| self.cursor.body_fade());
                if !down && visible < 1.0 {
                    draw(
                        ring(r + 3.5 * line, 2.3 * line),
                        back,
                        0.82 * (1. - visible),
                    );
                    draw(
                        ring(r + 3.5 * line, 1.1 * line),
                        blue,
                        0.78 * (1. - visible),
                    );
                }
                // Keep the centre of the ink exactly on the sample. The
                // small contact patch leaves the exposed lead visible.
                let patch = (0.28 * r + line * (0.22 + 0.48 * self.cursor.force))
                    .clamp(0.72 * line, 1.65 * line);
                let r = r + (patch - r) * visible;
                let (rim, contrast) = if (relative_luminance(self.colour) > 0.5) == dark {
                    (back, 0.22)
                } else {
                    (edge, 0.78)
                };
                draw(disc(nib, r + 0.65 * line), rim, contrast);
                draw(
                    disc(nib, r),
                    self.colour,
                    if down { NIB_ALPHA } else { 0.90 },
                );
            }
            Tool::Highlighter => {
                // A single translucent coat in the air. On contact the ink
                // already supplies the colour, so leave the text uncovered.
                if !down {
                    draw(disc(nib, r), self.colour, HIGHLIGHTER_ALPHA);
                }
                draw(ring(r, 2.2 * line), back, 0.60);
                draw(ring(r, 0.9 * line), edge, 0.55);
                for side in [-1.0, 1.0] {
                    let x = nib[0] + side * r;
                    let h = (r * 0.32).min(2.6 * line);
                    draw(
                        Shape::Polygon(&rectangle([x, nib[1]], line * 0.8, h)),
                        edge,
                        0.92,
                    );
                }
            }
            Tool::Eraser => {
                draw(ring(r, 3.0 * line), back, 0.9);
                draw(ring(r, 1.3 * line), edge, if down { 1.0 } else { 0.78 });
                // A minus locates the exact centre without filling the hit area.
                let w = (r * 0.42).min(3.2 * line);
                draw(
                    Shape::Polygon(&rectangle(nib, w + line, 1.65 * line)),
                    back,
                    0.85,
                );
                draw(Shape::Polygon(&rectangle(nib, w, 0.8 * line)), edge, 1.0);
            }
            Tool::Lasso => {
                let radius = if down { r * 0.75 } else { r };
                for i in 0..8 {
                    let (y, x) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    let p = [nib[0] + x * radius, nib[1] + y * radius];
                    draw(disc(p, 1.65 * line), back, 0.9);
                    draw(disc(p, line), blue, 1.0);
                }
                draw(disc(nib, 2.25 * line), back, 0.9);
                draw(disc(nib, 1.5 * line), blue, 1.0);
            }
        }
    }
}

fn rectangle([x, y]: Point, w: f32, h: f32) -> [Point; 4] {
    [
        [x - w, y - h],
        [x + w, y - h],
        [x + w, y + h],
        [x - w, y + h],
    ]
}
