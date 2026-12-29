//! Orthographic projection of a turned stylus. The nib is the origin.
//! A fixed soft light above the top left of the sheet illuminates the
//! rounded surface and projects a widening shadow onto the paper.

use super::{Mark, PenCursor, BODY_LENGTH, MIN_LEAN_DEGREES};
use crate::ink::Tool;
use crate::input::Tilt;
use crate::theme::PRIMARY_RGB;

type Point = [f32; 2];
type Rgb = [f32; 3];

/// Position in device pixels and unpremultiplied colour, as used by Metal.
#[derive(Clone, Copy, Debug)]
pub struct StylusVertex {
    pub position: Point,
    pub colour: [u8; 4],
}

impl StylusVertex {
    fn new(position: Point, rgb: Rgb, alpha: f32) -> Self {
        let [r, g, b] = rgb.map(|c| c.round() as u8);
        Self {
            position,
            colour: [r, g, b, (255.0 * alpha).round() as u8],
        }
    }
}

const LIGHT_SLOPE: Point = [0.24, 0.33];
const HOVER: f32 = 9.0;
const TRAVEL: f32 = 1.55;
const GRIP: f32 = 4.6;
/// Bounds both the projected barrel and the penumbra for any bearing.
#[cfg(test)]
pub(super) const MAX_REACH: f32 = BODY_LENGTH * 1.10 + GRIP + 7.0;

/// Projected axis, force and lift for one physical pose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    along: Point,
    sin: f32,
    cos: f32,
    unit: f32,
    force: f32,
    lift: f32,
    alpha: f32,
}

impl Body {
    pub(super) fn measured(cursor: PenCursor, unit: f32) -> Option<Self> {
        let angle = cursor.lean_degrees();
        if angle < MIN_LEAN_DEGREES {
            return None;
        }
        let (sin, cos) = angle.to_radians().sin_cos();
        Some(Self {
            along: cursor.lean_direction()?,
            sin,
            cos,
            unit,
            force: cursor.force,
            lift: if cursor.is_touching() { 0.0 } else { HOVER },
            alpha: cursor.body_alpha() * cursor.body_fade(),
        })
    }

    // Near vertical, reduce the slice of the barrel visible around the
    // tip. This keeps adjacent rings ordered even at very shallow projections.
    fn radius(self, radius: f32) -> f32 {
        radius * (self.sin / 0.46).min(1.0)
    }

    fn position(self, nib: Point, axial: f32, transverse: f32) -> Point {
        let [dx, dy] = self.along;
        [
            nib[0] + self.unit * (dx * axial - dy * transverse),
            nib[1] + self.unit * (dy * axial + dx * transverse),
        ]
    }
}

impl Mark {
    /// The input location is never filtered. Only a device without a tilt
    /// axis uses a presentation angle. A measured upright pen stays upright.
    pub(super) fn paint_stylus(
        &self,
        nib: Point,
        scale: f32,
        mut emit: impl FnMut([StylusVertex; 3]),
    ) {
        let mut pose = self.cursor;
        if pose.tilt.is_none() {
            // Only the pen tool uses a synthetic angle for a mouse.
            if self.tool != Tool::Pen {
                return;
            }
            pose.tilt = Some(Tilt::new(35.0, -30.0));
        }
        let Some(body) = pose.body_shape_at(self.unit * scale) else {
            return;
        };
        let rgb = match self.tool {
            Tool::Lasso => PRIMARY_RGB,
            Tool::Eraser => 0xB0_BA_CA,
            Tool::Pen | Tool::Highlighter => self.colour,
        };
        let ink = [16, 8, 0].map(|shift: u32| ((rgb >> shift) & 255) as f32);
        body.shadow(nib, self.dark_paper, &mut emit);
        body.barrel(nib, ink, self.dark_paper, &mut emit);
    }
}

/// Join adjacent cross sections. A shared edge is evaluated once, which
/// also keeps the two renderers in agreement at small display scales.
fn join<const N: usize>(
    a: &[StylusVertex; N],
    b: &[StylusVertex; N],
    emit: &mut impl FnMut([StylusVertex; 3]),
) {
    for i in 1..N {
        emit([a[i - 1], b[i - 1], b[i]]);
        emit([a[i - 1], b[i], a[i]]);
    }
}

impl Body {
    fn shadow(self, nib: Point, dark: bool, emit: &mut impl FnMut([StylusVertex; 3])) {
        // A point at height z casts at xy + z * slope. The penumbra
        // grows with z while its peak density drops. No sampled height
        // exists on these inputs, so hover uses a small fixed clearance.
        let [sx, sy] = LIGHT_SLOPE;
        let dx = self.along[0] * self.sin + self.cos * sx;
        let dy = self.along[1] * self.sin + self.cos * sy;
        let span = dx.hypot(dy);
        if span < 0.01 {
            return;
        }
        let normal = [-dy / span, dx / span];
        let strength = self.alpha * (if dark { 0.85 } else { 0.60 }) * (span / 0.25).min(1.0);
        let section = |t: f32, radius: f32, opacity: f32| {
            let height = self.lift + t.max(0.0) * self.cos;
            let blur = 0.55 + height * 0.15;
            let density = strength * opacity * radius / (radius + blur);
            let width = radius + 2.2 * blur;
            // Samples of the soft edge across the projected shadow.
            [-1.0_f32, -0.75, -0.50, -0.25, 0.0, 0.25, 0.50, 0.75, 1.0].map(|s| {
                let offset = width * s;
                let point = [
                    nib[0] + self.unit * (dx * t + self.lift * sx + normal[0] * offset),
                    nib[1] + self.unit * (dy * t + self.lift * sy + normal[1] * offset),
                ];
                let falloff = (1.0 - s * s).powi(3);
                StylusVertex::new(point, [6., 13., 26.], density * falloff)
            })
        };
        let mut prev = section(-1.3 - self.lift * 0.5, 0.75, 0.0);
        for (t, radius, opacity) in [
            (0.0, 0.85, 0.85 + self.force * 0.15),
            (4.0, 1.2, 0.85),
            (11.0, 2.6, 0.73),
            (18.0, 4.0, 0.64),
            (28.0, GRIP, 0.46),
            (42.0, GRIP, 0.20),
            (BODY_LENGTH, GRIP, 0.0),
        ] {
            let travel = self.force * TRAVEL * (t / 5.0_f32).min(1.0);
            let next = section(t - travel, radius, opacity);
            join(&prev, &next, emit);
            prev = next;
        }
    }

    fn barrel(self, nib: Point, ink: Rgb, dark: bool, emit: &mut impl FnMut([StylusVertex; 3])) {
        let finish = if dark {
            [138., 154., 178.]
        } else {
            [57., 72., 94.]
        };
        let lead = [35., 43., 55.];
        let steel = [176., 187., 201.];
        let groove = [24., 31., 42.];

        // The viewing ray projected into the cross section of the shaft
        // is the second radial basis. Its screen component points back
        // towards the nib. Adjacent seams therefore appear elliptical.
        let [dx, dy] = self.along;
        let [lx, ly] = LIGHT_SLOPE;
        let side = (lx * dy - ly * dx) / lx.hypot(ly);
        let front = self.cos * (dx * lx + dy * ly) + self.sin;
        let cross = side * 0.60;
        let facing = (1.0 - cross * cross).sqrt();
        let lighting = std::array::from_fn::<_, 17, _>(|i| {
            let x = i as f32 / 8.0 - 1.0;
            let z = (1.0 - x * x).sqrt();
            let diffuse = (side * x * 0.64 + z * front * 0.76).max(0.);
            let specular = (x * cross + z * facing).max(0.).powi(32);
            let reflected = (x.abs() - 0.78).max(0.) * 1.65;
            (x, z, 0.29 + 0.45 * z + 0.46 * diffuse, specular + reflected)
        });
        let section = |t: f32, radius: f32, rgb: Rgb, gloss: f32, opacity: f32| {
            let radius = self.radius(radius);
            lighting.map(|(x, z, diffuse, highlight)| {
                let along = t * self.sin - radius * z * self.cos;
                let point = self.position(nib, along, x * radius);
                let colour = rgb.map(|c| c * diffuse + gloss * highlight);
                StylusVertex::new(point, colour, opacity * self.alpha)
            })
        };
        // The exposed lead telescopes under load. The origin stays fixed
        // while the ferrule and grip slide together along the pen axis.
        let travel = self.force * TRAVEL;
        let mut prev = section(0.0, 0.0, lead, 25., 1.);
        for (t, radius, colour, gloss, opacity) in [
            (3.4, 0.72, lead, 46., 1.0),
            (5.5, 0.83, lead, 50., 1.0),
            (6.2, 1.13, steel, 115., 1.0),
            (8.0, 1.65, steel, 104., 1.0),
            (15.7, 3.65, [130., 145., 164.], 114., 1.0),
            (17.1, 3.93, steel, 120., 1.0),
            (17.6, 3.97, groove, 20., 1.0),
            (18.4, 4.00, groove, 20., 1.0),
            (19.0, 4.10, ink, 65., 1.0),
            (21.4, 4.14, ink, 65., 1.0),
            (21.9, 4.16, steel, 125., 1.0),
            (22.7, 4.22, groove, 28., 1.0),
            (24.5, 4.45, finish, 60., 0.99),
            (30.0, GRIP, finish, 55., 0.96),
            (36.0, GRIP, finish, 52., 0.83),
            (46.0, GRIP, finish, 45., 0.43),
            (55.0, GRIP, finish, 42., 0.09),
            (BODY_LENGTH, GRIP, finish, 40., 0.0),
        ] {
            let next = section(t - travel, radius, colour, gloss, opacity);
            join(&prev, &next, emit);
            prev = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Phase, Point, Reading};
    use crate::platform::Screen;

    fn pose(phase: Phase, pressure: Option<f32>, tilt: Option<Tilt>) -> PenCursor {
        let sample = Reading {
            pressure,
            tilt,
            ..Reading::at(phase, Point::new(37.5, 10.25))
        };
        PenCursor::from_sample(sample, 1.).unwrap()
    }

    #[test]
    fn pressure_retracts_the_ferrule_along_the_axis_but_never_moves_the_nib() {
        let at = |pressure| {
            let pen = pose(Phase::Move, Some(pressure), Some(Tilt::new(45., 0.)));
            let body = pen.body_shape().unwrap();
            let mut grip = f32::NEG_INFINITY;
            let mut tip = f32::INFINITY;
            body.barrel(pen.position(), [0.; 3], false, &mut |tri| {
                for vertex in tri {
                    tip = tip.min(vertex.position[0]);
                    grip = grip.max(vertex.position[0]);
                }
            });
            assert_eq!(tip, pen.position()[0]);
            grip
        };
        let (light, heavy) = (at(0.), at(1.));
        assert!((light - heavy - TRAVEL * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
        assert_eq!(at(1.8), heavy);
        assert_eq!(at(-1.), light);
        assert_eq!(at(f32::NAN), at(0.4));
    }

    #[test]
    fn the_shadow_meets_the_contact_point_and_follows_the_light() {
        let strongest = |phase| {
            let body = pose(phase, Some(1.), Some(Tilt::new(45., 0.)))
                .body_shape()
                .unwrap();
            let mut darkest = StylusVertex::new([0.; 2], [0.; 3], 0.);
            body.shadow([0., 0.], false, &mut |tri| {
                for vertex in tri {
                    if vertex.colour[3] > darkest.colour[3] {
                        darkest = vertex;
                    }
                }
            });
            darkest
        };
        let hover = strongest(Phase::Hover);
        let press = strongest(Phase::Down);
        assert_eq!(press.position, [0.; 2]);
        assert!(hover.position.iter().all(|v| *v > 0.));
        assert!(press.colour[3] > hover.colour[3]);
    }

    #[test]
    fn mouse_fallback_preserves_a_measured_upright_pose() {
        let drawn = |tilt| {
            let pen = pose(Phase::Hover, None, tilt);
            let mark = Mark::new(pen, &Screen::default());
            let mut count = 0;
            mark.paint_stylus(pen.position(), 1., |_| count += 1);
            count
        };
        assert_eq!(drawn(Some(Tilt::new(0., 0.))), 0);
        assert!(drawn(None) > 0);
        assert!(drawn(Some(Tilt::new(f32::NAN, 0.))) > 0);
    }

    #[test]
    fn the_whole_mesh_fits_the_overlay_even_at_extreme_tilts() {
        let axes = [-90., -60., -20., 0., 12., 45., 90.];
        for x in axes {
            for y in axes {
                let pen = pose(Phase::Hover, None, Some(Tilt::new(x, y)));
                for unit in [0.5, 1., 2.] {
                    let mark = Mark::new(
                        pen,
                        &Screen {
                            unit,
                            ..Screen::default()
                        },
                    );
                    let limit = Mark::reach(unit) * 1.5;
                    mark.paint_stylus([0.; 2], 1.5, |tri| {
                        for v in tri {
                            assert!(
                                v.position.into_iter().all(|c| c.abs() < limit),
                                "{x} {y} {unit} {v:?}"
                            );
                        }
                    });
                }
            }
        }
        let horizontal = pose(Phase::Hover, None, Some(Tilt::new(90., 0.)));
        assert!(horizontal.lean_direction().unwrap()[0] > 0.99);
    }
}
