//! CPU rasterisation for AppKit cursor images.

use super::{Mark, StylusVertex};

/// A premultiplied `0xAARRGGBB` surface for native cursor images.
pub struct Surface {
    /// The surface's size in physical pixels.
    width: usize,
    height: usize,
    /// The pixels, row by row from the top, each premultiplied `0xAARRGGBB`.
    pixels: Vec<u32>,
    /// Four independent samples prevent seams between translucent triangles.
    samples: Vec<[u32; 4]>,
    touched: Vec<usize>,
}

impl Surface {
    /// A transparent surface of the given size.
    pub fn new(width: usize, height: usize) -> Self {
        let pixels = vec![0; width * height];

        Surface {
            width,
            height,
            samples: vec![[0; 4]; width * height],
            touched: Vec::with_capacity(width * 12),
            pixels,
        }
    }

    /// The pixels, premultiplied `0xAARRGGBB`, row by row.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn draw(&mut self, mark: &Mark, scale: f32, nib: [f32; 2]) {
        mark.paint(nib, scale, |triangle| self.triangle(triangle));
        for i in self.touched.drain(..) {
            let samples = std::mem::take(&mut self.samples[i]);
            let channel = |shift: u32| {
                let sum: u32 = samples.iter().map(|s| (s >> shift) & 255).sum();
                ((sum + 2) / 4) << shift
            };
            self.pixels[i] = channel(24) | channel(16) | channel(8) | channel(0);
        }
    }

    /// Interpolate RGBA at the same four subpixel positions for every
    /// triangle. Half-open spans assign each shared edge to one face only.
    fn triangle(&mut self, mut triangle: [StylusVertex; 3]) {
        triangle.sort_unstable_by(|a, b| a.position[1].total_cmp(&b.position[1]));
        let [a, b, c] = triangle;
        let sample = |v: f32| (v * 2.0 - 0.5).ceil().max(0.0) as usize;
        let centre = |i: usize| (i as f32 + 0.5) * 0.5;
        let first = sample(a.position[1]);
        let last = sample(c.position[1]).min(self.height * 2);
        for row in first..last {
            let y = centre(row);
            let intersect = |p: StylusVertex, q: StylusVertex| {
                let t = (y - p.position[1]) / (q.position[1] - p.position[1]);
                let x = p.position[0] + (q.position[0] - p.position[0]) * t;
                let rgba = std::array::from_fn::<_, 4, _>(|i| {
                    p.colour[i] as f32 * (1.0 - t) + q.colour[i] as f32 * t
                });
                (x, rgba)
            };
            let mut left = intersect(a, c);
            let mut right = if y < b.position[1] {
                intersect(a, b)
            } else {
                intersect(b, c)
            };
            if left.0 > right.0 {
                std::mem::swap(&mut left, &mut right);
            }
            let (start, end) = (sample(left.0), sample(right.0).min(self.width * 2));
            for col in start..end {
                let t = (centre(col) - left.0) / (right.0 - left.0);
                let rgba =
                    std::array::from_fn::<_, 4, _>(|i| left.1[i] * (1.0 - t) + right.1[i] * t);
                let rgb = [rgba[0], rgba[1], rgba[2]].map(|v| v.round() as u8);
                let index = row / 2 * self.width + col / 2;
                let slot = (row % 2) * 2 + col % 2;
                let samples = &mut self.samples[index];
                let value = over(samples[slot], rgb, rgba[3] / 255.0);
                if value != 0 && *samples == [0; 4] {
                    self.touched.push(index);
                }
                samples[slot] = value;
            }
        }
    }
}

/// Composite one sample into a premultiplied pixel.
fn over(destination: u32, colour: [u8; 3], opacity: f32) -> u32 {
    let opacity = opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return destination;
    }

    let under = 1.0 - opacity;
    let channel = |value: f32| value.round().clamp(0.0, 255.0) as u32;
    let existing = |shift: u32| (((destination >> shift) & 0xFF) as f32) * under;

    (channel(opacity * 255.0 + existing(24)) << 24)
        | (channel(colour[0] as f32 * opacity + existing(16)) << 16)
        | (channel(colour[1] as f32 * opacity + existing(8)) << 8)
        | channel(colour[2] as f32 * opacity + existing(0))
}

#[test]
fn translucent_samples_are_premultiplied() {
    assert_eq!(over(0, [255, 0, 0], 0.5), 0x80_80_00_00);
    assert_eq!(over(0, [255; 3], 0.0), 0);
    let white = over(0, [255; 3], 0.5);
    assert_eq!(white, 0x80_80_80_80);
    assert_eq!(over(white, [0; 3], 0.5), 0xC0_40_40_40);
    assert_eq!(over(0xFFFF_FFFF, [255; 3], 0.5), 0xFFFF_FFFF);
    let pixel = over(0, [200, 100, 50], 0.2);
    let alpha = pixel >> 24;
    for shift in [16, 8, 0] {
        assert!(
            (pixel >> shift) & 0xFF <= alpha,
            "a channel is at most the alpha it was premultiplied by: {pixel:#010x}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{nib_radius_for_width, PenCursor};
    use crate::ink::Tool;
    use crate::input::{Phase, Point, Reading, Tilt};
    use crate::platform::Screen;

    fn screen() -> Screen {
        Screen {
            nib_radius: nib_radius_for_width(4.5),
            suppressed: false,
            ..Screen::default()
        }
    }

    fn render(screen: Screen, phase: Phase) -> Surface {
        let mut surface = Surface::new(121, 121);
        // An upright pen isolates the tip from the projected barrel.
        let sample = Reading {
            tilt: Some(Tilt::default()),
            ..Reading::at(phase, Point::new(60.5, 60.5))
        };
        let cursor = PenCursor::from_sample(sample, 1.).unwrap();
        surface.draw(&Mark::new(cursor, &screen), 1., cursor.position());
        surface
    }

    #[test]
    fn upright_pen_has_only_a_filled_ink_point_in_every_phase() {
        for dark_paper in [false, true] {
            let screen = Screen {
                dark_paper,
                colour: 0xFF4000,
                ..screen()
            };
            for phase in [
                Phase::Enter,
                Phase::Hover,
                Phase::Down,
                Phase::Move,
                Phase::Up,
            ] {
                let surface = render(screen, phase);
                assert_eq!(drawn(&surface), Some((58, 58, 62, 62)));
                let centre = surface.pixels()[60 * 121 + 60];
                assert!((centre >> 16) & 255 > 220);
                // Any non-ink backing stroke would introduce blue.
                assert!(surface.pixels().iter().all(|p| p & 255 == 0));
            }
        }
    }

    #[test]
    fn wider_ink_keeps_the_same_centre() {
        let bounds = |nib_radius| {
            let s = render(
                Screen {
                    nib_radius,
                    ..screen()
                },
                Phase::Down,
            );
            drawn(&s).unwrap()
        };
        let narrow = bounds(2.25);
        let wide = bounds(8.0);
        assert_eq!(narrow.0 + narrow.2, 120);
        assert_eq!(wide.0 + wide.2, 120);
        assert!(wide.2 > narrow.2 + 4);
    }

    #[test]
    fn highlighter_has_a_round_preview_and_a_small_round_contact_point() {
        let marker = Screen {
            tool: Tool::Highlighter,
            nib_radius: 18.,
            ..screen()
        };
        let hover = render(marker, Phase::Hover);
        let down = render(marker, Phase::Move);
        let centre = 60 * 121 + 60;
        assert_eq!(hover.pixels()[centre] >> 24, 89);
        assert_eq!(hover.pixels()[centre + 17], hover.pixels()[centre]);
        assert_eq!(hover.pixels()[centre + 17 * 121], hover.pixels()[centre]);
        assert_eq!(hover.pixels()[centre + 15 * 121 + 15], 0);
        assert_eq!(drawn(&hover), Some((42, 42, 78, 78)));
        assert_eq!(drawn(&down), Some((58, 58, 62, 62)));
    }

    #[test]
    fn eraser_is_one_translucent_gray_disk_throughout_contact() {
        for phase in [
            Phase::Enter,
            Phase::Hover,
            Phase::Down,
            Phase::Move,
            Phase::Up,
        ] {
            for dark_paper in [false, true] {
                let surface = render(
                    Screen {
                        tool: Tool::Eraser,
                        erase_radius: 14.,
                        dark_paper,
                        ..screen()
                    },
                    phase,
                );
                assert_eq!(drawn(&surface), Some((46, 46, 74, 74)));
                let centre = 60 * 121 + 60;
                let [alpha, r, g, b] = surface.pixels()[centre].to_be_bytes();
                assert_eq!(alpha, 89);
                assert!(r > 0 && r == g && g == b);
                assert_eq!(surface.pixels()[centre + 13], surface.pixels()[centre]);
                assert_eq!(surface.pixels()[centre + 12 * 121 + 12], 0);
            }
        }
    }

    /// The bounding box of everything drawn on a surface, or `None` when nothing was.
    fn drawn(surface: &Surface) -> Option<(usize, usize, usize, usize)> {
        let (mut left, mut top, mut right, mut bottom) = (usize::MAX, usize::MAX, 0, 0);

        for (index, pixel) in surface.pixels().iter().enumerate() {
            if *pixel == 0 {
                continue;
            }

            let (x, y) = (index % surface.width(), index / surface.width());
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }

        (left != usize::MAX).then_some((left, top, right, bottom))
    }
}
