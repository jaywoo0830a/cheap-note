//! Projected stylus and tool feedback shared by both native renderers.

use super::{PenCursor, StylusVertex, NIB_ALPHA, NIB_RADIUS_MIN};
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
    tip_only: bool,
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
            Tool::Highlighter => screen.nib_radius.max(0.75),
            Tool::Eraser => screen.erase_radius,
            Tool::Lasso => 0.0,
        };
        Self {
            cursor,
            tip_only: false,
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

    /// Lock only this frame's contact mark to the visible stroke. The next
    /// hover keeps the original sensor pose and its tilt filter history.
    pub fn at_ink_tip(mut self, tip: Option<Point>) -> Self {
        if self.tool == Tool::Pen && self.cursor.is_touching() {
            if let Some([x, y]) = tip {
                self.cursor.x = x;
                self.cursor.y = y;
                self.radius = self.radius.min(1.0);
                self.tip_only = true;
            }
        }
        self
    }

    #[cfg(test)]
    pub(super) fn reach(unit: f32) -> f32 {
        (super::stylus::MAX_REACH * finite_or_one(unit)).max(super::NIB_RADIUS_MAX) + 3.0
    }

    /// Both layers share the original subpixel input position in device pixels.
    pub fn paint(&self, nib: Point, scale: f32, mut emit: impl FnMut([StylusVertex; 3])) {
        let scale = finite_or_one(scale);
        if !self.tip_only {
            self.paint_stylus(nib, scale, &mut emit);
        }
        self.paint_tip(nib, scale, emit);
    }

    /// The lasso has no nib. Fade out its mouse crosshair as the pen becomes visible.
    fn paint_lasso_pointer(&self, nib: Point, scale: f32, mut emit: impl FnMut([StylusVertex; 3])) {
        let alpha = (255.0 * (1.0 - self.cursor.body_fade())).round() as u8;
        if alpha == 0 {
            return;
        }
        let rgb = if self.dark_paper {
            0x91_C1_FF
        } else {
            PRIMARY_RGB
        };
        let [_, r, g, b] = rgb.to_be_bytes();
        let unit = self.unit.max(0.85) * scale;
        let vertex = |x: f32, y: f32| StylusVertex {
            position: [nib[0] + x * unit, nib[1] + y * unit],
            colour: [r, g, b, alpha],
        };
        let mut rect = |l, t, r, b| {
            emit([vertex(l, t), vertex(r, t), vertex(r, b)]);
            emit([vertex(l, t), vertex(r, b), vertex(l, b)]);
        };
        rect(-5., -0.6, 5., 0.6);
        rect(-0.6, -5., 0.6, -0.6);
        rect(-0.6, 0.6, 0.6, 5.);
    }

    /// Draw the ink preview or the eraser's full hit area at the input position.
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
        let (radius, rgb, alpha) = match self.tool {
            Tool::Pen => {
                let r = self.radius * scale;
                let visible = self.cursor.tilt().map_or(1., |_| self.cursor.body_fade());
                let patch = (0.28 * r + unit * (0.22 + 0.48 * self.cursor.force))
                    .clamp(0.72 * unit, 1.65 * unit);
                (
                    r + (patch - r) * visible,
                    ink(),
                    if down { NIB_ALPHA } else { 0.90 },
                )
            }
            Tool::Highlighter if !down => (self.radius * scale, ink(), HIGHLIGHTER_ALPHA),
            Tool::Highlighter => (1.8 * unit, ink(), NIB_ALPHA),
            Tool::Eraser => {
                let gray = if self.dark_paper {
                    0xBB_BB_BB
                } else {
                    0x80_80_80
                };
                (self.radius * scale, gray, 0.35)
            }
            Tool::Lasso => return self.paint_lasso_pointer(nib, scale, emit),
        };
        let [_, r, g, b] = rgb.to_be_bytes();
        let colour = [r, g, b, (255.0 * alpha).round() as u8];
        let vertex = |x, y| StylusVertex {
            position: [nib[0] + x, nib[1] + y],
            colour,
        };
        // Large zoomed erasers need more edges. Reuse the same unit circle at every size.
        const STEPS: usize = 192;
        static CIRCLE: std::sync::LazyLock<[Point; STEPS]> = std::sync::LazyLock::new(|| {
            std::array::from_fn(|i| {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / STEPS as f32).sin_cos();
                [cos, sin]
            })
        });
        let stride = match radius {
            r if r <= 32. => 8,
            r if r <= 128. => 4,
            r if r <= 512. => 2,
            _ => 1,
        };
        let centre = vertex(0., 0.);
        let [x, y] = CIRCLE[STEPS - stride];
        let mut prev = vertex(x * radius, y * radius);
        for &[x, y] in CIRCLE.iter().step_by(stride) {
            let next = vertex(x * radius, y * radius);
            emit([centre, prev, next]);
            prev = next;
        }
    }
}
