//! CPU rasterisation shared by the Windows overlay and macOS pointer images.

use super::{Mark, StylusVertex};

/// A premultiplied `0xAARRGGBB` surface for native cursor images.
///
/// The buffers are kept rather than allocated per reading — a pen reports at up to a few hundred
/// hertz, and a `Vec` per reading would be a malloc and a free in the middle of a stroke — and the
/// drawing is a pure function of the shape it is given, so the whole of it can be tested by
/// looking at pixels.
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

    /// Empties the surface: every pixel transparent, so that a reading draws only what it draws.
    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// Erase an overlay control's bounds in surface pixels.
    pub fn clear_rect(&mut self, left: f32, top: f32, right: f32, bottom: f32) {
        let left = left.floor().max(0.0) as usize;
        let right = (right.ceil().max(0.0) as usize).min(self.width);
        if left >= right {
            return;
        }
        let top = top.floor().max(0.0) as usize;
        let bottom = (bottom.ceil().max(0.0) as usize).min(self.height);
        for row in top..bottom {
            let start = row * self.width;
            self.pixels[start + left..start + right].fill(0);
        }
    }

    pub fn draw(&mut self, mark: &Mark, scale: f32, nib: [f32; 2], band: Band) {
        mark.paint(nib, scale, |triangle| self.triangle(triangle, band));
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
    fn triangle(&mut self, mut triangle: [StylusVertex; 3], band: Band) {
        triangle.sort_unstable_by(|a, b| a.position[1].total_cmp(&b.position[1]));
        let [a, b, c] = triangle;
        let sample = |v: f32| (v * 2.0 - 0.5).ceil().max(0.0) as usize;
        let centre = |i: usize| (i as f32 + 0.5) * 0.5;
        let first = sample(a.position[1].max(band.top));
        let last = sample(c.position[1].min(band.bottom)).min(self.height * 2);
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

/// Vertical clipping in surface pixels, sampled at each sub-row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub top: f32,
    pub bottom: f32,
}

/// Composite one sample into a premultiplied pixel for UpdateLayeredWindow.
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

/// The blend is what `UpdateLayeredWindow` asks for: premultiplied, so no channel outruns its
/// own alpha, and half of a colour is half of the colour rather than all of it at half alpha.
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
