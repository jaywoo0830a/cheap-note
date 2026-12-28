//! One projected stylus and one solid tip, shared by both native renderers.

use super::{PenCursor, StylusVertex, NIB_ALPHA, NIB_RADIUS_MAX, NIB_RADIUS_MIN};
use crate::canvas::relative_luminance;
use crate::ink::{Tool, HIGHLIGHTER_ALPHA};
use crate::paint::finite_or_one;
use crate::platform::Screen;
use crate::theme::PRIMARY_RGB;

type Point = [f32; 2];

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
        let radius = match tool {
            Tool::Pen => screen.nib_radius.clamp(NIB_RADIUS_MIN, 9.0),
            Tool::Highlighter => screen.nib_radius.clamp(3.0, NIB_RADIUS_MAX),
            Tool::Eraser | Tool::Lasso => 0.0,
        };
        Self {
            cursor,
            unit: finite_or_one(screen.unit),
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
        (super::stylus::MAX_REACH * finite_or_one(unit)).max(NIB_RADIUS_MAX) + 3.0
    }

    /// Both layers share the original subpixel input position in device pixels.
    pub fn paint(&self, nib: Point, scale: f32, mut emit: impl FnMut([StylusVertex; 3])) {
        let scale = finite_or_one(scale);
        self.paint_stylus(nib, scale, &mut emit);
        self.paint_tip(nib, scale, emit);
    }

    /// Keep one filled mark at the sample even with a vertical pen or no tilt sensor.
    pub(super) fn paint_tip(
        &self,
        nib: Point,
        scale: f32,
        mut emit: impl FnMut([StylusVertex; 3]),
    ) {
        let unit = self.unit.max(0.85) * scale;
        let down = self.cursor.is_touching();
        let neutral = if self.dark_paper {
            0xEF_F6_FF
        } else {
            0x18_26_3C
        };
        // If the ink blends into the paper, change only the tip's own colour.
        let ink = || {
            let light = relative_luminance(self.colour);
            if (self.dark_paper && light < 0.25) || (!self.dark_paper && light > 0.93) {
                neutral
            } else {
                self.colour
            }
        };
        let (tip, rgb, alpha) = match self.tool {
            Tool::Pen => {
                let r = self.radius * scale;
                let visible = self.cursor.tilt().map_or(1., |_| self.cursor.body_fade());
                let patch = (0.28 * r + unit * (0.22 + 0.48 * self.cursor.force))
                    .clamp(0.72 * unit, 1.65 * unit);
                (
                    Tip::Dot(r + (patch - r) * visible),
                    ink(),
                    if down { NIB_ALPHA } else { 0.90 },
                )
            }
            Tool::Highlighter if !down => {
                // Preview the width with the flat face of the nib.
                (
                    Tip::Flat(self.radius * scale, 1.5 * unit),
                    ink(),
                    HIGHLIGHTER_ALPHA,
                )
            }
            Tool::Highlighter => (Tip::Flat(1.8 * unit, unit), ink(), NIB_ALPHA),
            Tool::Eraser => (Tip::Flat(3.2 * unit, 0.8 * unit), neutral, 1.0),
            Tool::Lasso => {
                let blue = if self.dark_paper {
                    0x91_C1_FF
                } else {
                    PRIMARY_RGB
                };
                (Tip::Dot(1.5 * unit), blue, 1.0)
            }
        };
        let [_, r, g, b] = rgb.to_be_bytes();
        let colour = [r, g, b, (255.0 * alpha).round() as u8];
        let vertex = |x, y| StylusVertex {
            position: [nib[0] + x, nib[1] + y],
            colour,
        };
        match tip {
            Tip::Flat(w, h) => {
                let a = vertex(-w, -h);
                let b = vertex(w, h);
                emit([a, vertex(w, -h), b]);
                emit([a, b, vertex(-w, h)]);
            }
            Tip::Dot(radius) => {
                const STEPS: usize = 24;
                static CIRCLE: std::sync::LazyLock<[Point; STEPS]> =
                    std::sync::LazyLock::new(|| {
                        std::array::from_fn(|i| {
                            let (sin, cos) =
                                (i as f32 * std::f32::consts::TAU / STEPS as f32).sin_cos();
                            [cos, sin]
                        })
                    });
                let centre = vertex(0., 0.);
                let [x, y] = CIRCLE[STEPS - 1];
                let mut prev = vertex(x * radius, y * radius);
                for &[x, y] in CIRCLE.iter() {
                    let next = vertex(x * radius, y * radius);
                    emit([centre, prev, next]);
                    prev = next;
                }
            }
        }
    }
}

/// Radius or half-extents in device pixels.
enum Tip {
    Dot(f32),
    Flat(f32, f32),
}
