//! Cursor geometry in device pixels, shared by Metal and the Windows overlay.
//! Each primitive is borrowed only for the call that draws it. There is no path
//! allocation, animation clock or interpolation of the input position.

use super::{
    Body, PenCursor, BODY_HALO_ALPHA, BODY_HALO_GROW, BODY_LENGTH, BODY_TAIL_WIDTH, NIB_ALPHA,
    NIB_RADIUS_MAX, NIB_RADIUS_MIN,
};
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
    tool: Tool,
    colour: u32,
    dark_paper: bool,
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
        let body = (BODY_LENGTH + BODY_TAIL_WIDTH * 0.5 + BODY_HALO_GROW) * unit;
        let tip = NIB_RADIUS_MAX + 6.0 * unit.max(1.0);
        body.max(tip) + 3.0
    }

    /// `nib` is the original subpixel input position in the target surface.
    /// Scale the geometry once, keeping this anchor fixed across every layer.
    pub fn paint(&self, nib: Point, scale: f32, mut draw: impl FnMut(Shape<'_>, u32, f32)) {
        let scale = finite_or_one(scale);
        let unit = self.unit * scale;
        let line = unit.max(0.85 * scale);
        let r = self.radius * scale;
        let down = self.cursor.is_touching();
        let dark = self.dark_paper;
        let blue = if dark { 0x91_C1_FF } else { PRIMARY_RGB };
        let edge = if dark { 0xEF_F6_FF } else { 0x18_26_3C };
        let back = if dark { 0x10_1C_30 } else { 0xFF_FF_FF };
        let tint = match self.tool {
            Tool::Pen | Tool::Highlighter => self.colour,
            Tool::Eraser => edge,
            Tool::Lasso => blue,
        };
        // Use the light edge for dark ink, including over dark PDFs.
        let rim = if (relative_luminance(tint) > 0.5) == dark {
            back
        } else {
            edge
        };
        let ring = |radius: f32, width: f32| Shape::Circle {
            centre: nib,
            inner: (radius - width * 0.5).max(0.0),
            outer: radius + width * 0.5,
        };

        let extent = match self.tool {
            Tool::Pen => {
                // Lift the guide away from the ink. Only the tip and its
                // contrast edge stay on the paper during a stroke.
                if !down {
                    draw(ring(r + 3.5 * line, 2.3 * line), back, 0.82);
                    draw(ring(r + 3.5 * line, 1.1 * line), blue, 0.78);
                }
                draw(disc(nib, r + 0.85 * line), rim, 0.78);
                draw(disc(nib, r), self.colour, NIB_ALPHA);
                r + if down { line } else { 4.65 * line }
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
                r + line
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
                r + 1.5 * line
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
                radius + 1.65 * line
            }
        };

        self.paint_body(nib, unit, extent + 1.5 * line, tint, rim, draw);
    }

    fn paint_body(
        &self,
        nib: Point,
        unit: f32,
        gap: f32,
        tint: u32,
        rim: u32,
        mut draw: impl FnMut(Shape<'_>, u32, f32),
    ) {
        let Some(mut body) = self.cursor.body_shape_at(unit) else {
            return;
        };
        // Reserve a clear gap around the guide. Fade in only the part of
        // the projected stylus that fits, keeping the tail at its true angle.
        body.length -= gap;
        if body.length <= 0.0 {
            return;
        }
        body.nib = [nib[0] + gap * body.along[0], nib[1] + gap * body.along[1]];
        let fade = self.cursor.body_fade() * (body.length / (7.0 * unit)).min(1.0);
        for (grow, colour, alpha) in [
            (BODY_HALO_GROW * unit, rim, BODY_HALO_ALPHA),
            (0.0, tint, self.cursor.body_alpha()),
        ] {
            draw(Shape::Polygon(&contour(body, grow)), colour, alpha * fade);
        }
        draw(disc(body.far(), 1.1 * unit), rim, 0.88 * fade);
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

// Sample each quadratic once. Both backends see the same curved flanks and cap.
const STEPS: usize = 12;

fn contour(body: Body, grow: f32) -> [Point; 3 * STEPS + 1] {
    let path = body.outline(grow);
    let mut points = [path[0]; 3 * STEPS + 1];
    for (curve, triple) in path.windows(3).step_by(2).enumerate() {
        for i in 1..=STEPS {
            let t = i as f32 / STEPS as f32;
            let s = 1.0 - t;
            points[curve * STEPS + i] = std::array::from_fn(|axis| {
                s * s * triple[0][axis] + 2.0 * s * t * triple[1][axis] + t * t * triple[2][axis]
            });
        }
    }
    points
}
