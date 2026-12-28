//! The pen's ghost cursor, in a window of its own.
//!
//! ## Why it left the frame
//!
//! [`note_ui::cursor`] describes the shape, and it used to be painted into the canvas: the ghost was
//! one more element of the frame the ink is drawn in. That made the cursor as late as the frame is
//! — and a frame is the wrong place for it, because the two do not cost the same thing. The ink is
//! the frame's job: the element tree, the text, the page, the strokes. The cursor is a position,
//! and it is the one thing on screen whose whole meaning is *now*.
//!
//! A Windows pointer moves on its own path — the system draws it, above a window's contents — and
//! no composited window can match that from inside its own swap chain. So the ghost is drawn in a
//! window of its own, above the app window, updated from the pen thread the instant a reading
//! lands, and the frame never hears about it. What is left is the composed path: the reading, the
//! overlay's own present, and the compositor's next tick.
//!
//! ## What it draws, and with what
//!
//! The view supplies a `Mark` in device pixels. Rasterise it into the same
//! premultiplied buffer that `UpdateLayeredWindow` displays. Only the native
//! window needs Win32, so the pixel tests run on both platforms.
//!
//! ## The window must never take input
//!
//! The overlay sits under the pen, so anything it did with a pointer message would be a stroke
//! that never lands. Three things say "not me": `WS_EX_TRANSPARENT`, `WS_DISABLED`, and answering
//! `WM_NCHITTEST` with `HTTRANSPARENT`. Any one of them is enough; together they mean the pen
//! cannot reach this window even if one of them turns out to be wrong on some future Windows.
//!
//! ## What it is not
//!
//! It is not a second cursor: the system pointer is hidden by [`crate::system_cursor`] exactly
//! while the ghost is on screen, and the same rule decides both — a window with neither would be a
//! window with no cursor at all. And it is not part of the note: nothing about the ghost is
//! persisted, and the next launch starts with the system pointer.
//!

#[cfg(windows)]
mod window;
#[cfg(windows)]
pub use window::CursorFeed;

use note_ui::cursor::{Mark, PenCursor, StylusVertex};
use note_ui::input::Reading;
use note_ui::platform::{ControlRects, Screen};

/// One reading with the control bounds in physical client pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorShape {
    pub mark: Mark,
    pub scale: f32,
    /// The line the ghost is drawn below, in physical client pixels.
    pub sheet_top: f32,
    /// The boxes drawn over the sheet, in physical client pixels: the bar's, and the two pills at the desk's
    /// foot.
    ///
    /// Each carries its own four edges, so the ghost asks the same question the ink does — *is the nib
    /// inside a control's rectangle* — rather than "is the nib below one line and between two others". The
    /// shared line refused the paper between the pills and left a band of dead desk behind after a window
    /// was resized.
    pub controls: ControlRects,
}

/// An odd diameter leaves a centre pixel for the tip.
pub fn surface_span(scale: f32) -> i32 {
    surface_span_at(scale, 1.0)
}

/// The side of the overlay's window at a platform scale **and** an interface scale.
///
/// The body grows with [`Screen::unit`], so the window has to grow with it or a leaning pen's far
/// end is clipped. `unit` is the factor of the interface scale, not the display's density.
pub fn surface_span_at(scale: f32, unit: f32) -> i32 {
    let scale = sane_scale(scale);

    ((Mark::reach(unit) * 2.0 * scale).ceil() as i32).max(16) | 1
}

/// Where the overlay's window goes so that the nib lands on the centre of its surface, in screen
/// pixels.
///
/// The *floor* is deliberate: the window is placed on whole screen pixels and the nib is drawn at
/// the fraction that is left over, so a pen between two pixels is drawn between two pixels instead
/// of being snapped to one. [`nib_offset`] is the other half of this.
pub fn window_origin(nib_screen: [f32; 2], span: i32) -> [i32; 2] {
    let half = span as f32 / 2.0;

    [
        (nib_screen[0] - half).floor() as i32,
        (nib_screen[1] - half).floor() as i32,
    ]
}

/// Where the nib is inside the surface, given where the window was put.
///
/// This is what makes the pair lossless: `origin + offset` is the nib's position on screen, to the
/// fraction, whatever the floor left over.
pub fn nib_offset(nib_screen: [f32; 2], origin: [i32; 2]) -> [f32; 2] {
    [
        nib_screen[0] - origin[0] as f32,
        nib_screen[1] - origin[1] as f32,
    ]
}

/// A premultiplied `0xAARRGGBB` surface: what `UpdateLayeredWindow` wants, and what the tests fill
/// without a window at all.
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

    /// How wide the surface is, in pixels.
    ///
    /// Only the tests ask — the drawing reads the fields, which are a few lines above it — so this
    /// exists to make a surface's geometry readable from outside the module's own code. There is no
    /// `height` beside it because a surface is square: it is the ghost's window, and the ghost can
    /// lean in any direction.
    #[cfg(test)]
    pub fn width(&self) -> usize {
        self.width
    }

    /// Empties the surface: every pixel transparent, so that a reading draws only what it draws.
    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// Cut out only the actual pill boxes. The page between them still
    /// accepts input, including points below the top of the pills.
    fn paint(&mut self, shape: &CursorShape, nib: [f32; 2], client: [f32; 2]) {
        let dx = nib[0] - client[0];
        let dy = nib[1] - client[1];
        self.draw(
            shape,
            nib,
            Band {
                top: shape.sheet_top + dy,
                bottom: f32::INFINITY,
            },
        );
        for pill in shape.controls.pills.iter().flatten() {
            let left = (pill.left + dx).floor().max(0.0) as usize;
            let right = ((pill.right + dx).ceil().max(0.0) as usize).min(self.width);
            if left >= right {
                continue;
            }
            let top = (pill.top + dy).floor().max(0.0) as usize;
            let bottom = ((pill.bottom + dy).ceil().max(0.0) as usize).min(self.height);
            for row in top..bottom {
                let start = row * self.width;
                self.pixels[start + left..start + right].fill(0);
            }
        }
    }

    pub fn draw(&mut self, shape: &CursorShape, nib: [f32; 2], band: Band) {
        shape
            .mark
            .paint(nib, shape.scale, |triangle| self.triangle(triangle, band));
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

/// A scale factor that can be multiplied by, and by 1.0 when the window gave one that cannot.
///
/// [`note_ui::paint::finite_or_one`]'s rule, spelled with a name this file reads better with: the same
/// question the view asks of a DPI scale and a zoom is the one an overlay asks of its own scale.
fn sane_scale(scale: f32) -> f32 {
    note_ui::paint::finite_or_one(scale)
}

/// Draws the ghost for one reading, or answers `None` when there is none to draw.
///
/// The whole decision, in one place: the pen has to be on the sheet — below the bar's edge, and on
/// a screen that wants a ghost — and the reading has to be one a cursor exists for at all, which is
/// the same phase rule [`PenCursor::from_sample`] applies to ink and to the system pointer.
///
/// It answers the reading as well as the shape because the drawing still needs the pen's own
/// position: the shape is in logical pixels, and the surface it is drawn on is in physical ones.
fn cursor_for(sample: Reading, screen: &Screen) -> Option<(Reading, CursorShape)> {
    if screen.suppressed {
        return None;
    }

    // The controls are boxes in physical pixels, like the reading: over the bar or over a pill at the foot
    // of the window there is no ghost, and beside them — the paper between the two pills — there is. The
    // same answer the ink gives for the nib (see `note_ui::app`, `Controls::ui_at`).
    if screen.controls.held((sample.pixel.x, sample.pixel.y)) {
        return None;
    }

    let cursor = PenCursor::from_sample(sample, screen.scale)?;
    let shape = CursorShape {
        mark: Mark::new(cursor, screen),
        scale: screen.scale,
        sheet_top: screen.sheet_top,
        controls: screen.controls,
    };

    Some((sample, shape))
}

#[cfg(test)]
mod tests {
    use super::*;
    use note_ui::cursor::NIB_RADIUS_MAX;
    use note_ui::ink::Tool;
    use note_ui::input::{Phase, Point, Tilt};
    use note_ui::platform::ControlRect;

    /// A band of a surface with no interface over it: both lines outside the pixels it has.
    const WHOLE: Band = Band {
        top: f32::NEG_INFINITY,
        bottom: f32::INFINITY,
    };

    /// A reading at a position, with a phase and a lean.
    fn reading(phase: Phase, pixel: (f32, f32), tilt: Option<(f32, f32)>) -> Reading {
        Reading {
            phase,
            id: 1,
            pixel: Point::new(pixel.0, pixel.1),
            tilt: tilt.map(|(x, y)| Tilt::new(x, y)),
            ..Reading::at(phase, Point::new(pixel.0, pixel.1))
        }
    }

    /// A screen that wants a ghost, with nothing in the way.
    ///
    /// The mark is the pen this app ships with — [`note_format::settings::Settings::default`]'s widest press, halved —
    /// because the *size* is the app's answer and these tests are about what the drawing does with one.
    fn screen() -> Screen {
        Screen {
            nib_radius: note_ui::cursor::nib_radius_for_width(4.5),
            suppressed: false,
            ..Screen::default()
        }
    }

    fn shape(pixel: (f32, f32), tilt: Option<(f32, f32)>) -> CursorShape {
        cursor_for(reading(Phase::Hover, pixel, tilt), &screen())
            .expect("a pen on the sheet has a ghost")
            .1
    }

    fn render(screen: Screen, phase: Phase) -> Surface {
        let mut surface = Surface::new(121, 121);
        // An upright pen isolates the tip from the projected barrel.
        let sample = reading(phase, (60.5, 60.5), Some((0.0, 0.0)));
        let (_, shape) = cursor_for(sample, &screen).unwrap();
        surface.paint(&shape, [60.5; 2], [60.5; 2]);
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
    fn highlighter_has_one_flat_preview_and_a_small_contact_point() {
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
        assert_eq!(drawn(&hover), Some((42, 59, 78, 61)));
        assert_eq!(drawn(&down), Some((58, 59, 62, 61)));
    }

    #[test]
    fn eraser_and_lasso_have_no_surrounding_marks() {
        for phase in [
            Phase::Enter,
            Phase::Hover,
            Phase::Down,
            Phase::Move,
            Phase::Up,
        ] {
            for (tool, bounds) in [
                (Tool::Eraser, (57, 59, 63, 61)),
                (Tool::Lasso, (59, 59, 61, 61)),
            ] {
                let surface = render(Screen { tool, ..screen() }, phase);
                assert_eq!(drawn(&surface), Some(bounds));
                assert_ne!(surface.pixels()[60 * 121 + 60], 0);
            }
        }
    }

    #[test]
    fn only_the_pill_clips_a_ghost_beside_it() {
        let mut s = Screen {
            tool: Tool::Highlighter,
            nib_radius: 9.0,
            ..screen()
        };
        s.controls.pills[0] = Some(ControlRect {
            left: 65.,
            right: 100.,
            top: 50.,
            bottom: 80.,
        });
        let surface = render(s, Phase::Hover);
        let centre = 60 * 121 + 60;
        assert_ne!(surface.pixels()[centre], 0);
        assert_ne!(surface.pixels()[centre - 6], 0);
        assert_eq!(surface.pixels()[centre + 6], 0);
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

    /// The window is odd — so that the nib's centre is the centre of a pixel — and wide enough for
    /// the longest body a pen can lean out, whatever the scale factor says.
    #[test]
    fn the_window_is_odd_and_reaches_further_than_the_body() {
        let span = surface_span(1.0);

        assert_eq!(span % 2, 1, "an odd side has a centre pixel: {span}");
        assert!(span as f32 >= Mark::reach(1.0) * 2.0);
        assert!(surface_span(2.0) > span, "a denser screen gets more pixels");
        assert_eq!(
            surface_span(0.0),
            surface_span(1.0),
            "a scale factor that cannot be multiplied by is treated as one"
        );
        assert_eq!(surface_span(f32::NAN), surface_span(1.0));

        assert!(
            surface_span_at(1.0, 2.0) > surface_span_at(1.0, 1.0),
            "a larger interface gets a larger ghost window"
        );
        assert_eq!(
            surface_span_at(1.0, 0.0),
            surface_span_at(1.0, 1.0),
            "an interface scale that cannot be multiplied by is treated as one"
        );
        assert_eq!(surface_span_at(1.0, f32::NAN), surface_span_at(1.0, 1.0));
    }

    /// Placing the window and drawing the nib in it is lossless: the fraction the floor left over is
    /// the fraction the drawing puts back, so a pen between two pixels is drawn between two pixels.
    #[test]
    fn the_nib_keeps_its_fraction() {
        let span = surface_span(1.5);

        for nib in [[100.25, 200.75], [0.0, 0.0], [-12.5, 30.125]] {
            let origin = window_origin(nib, span);
            let offset = nib_offset(nib, origin);

            for axis in 0..2 {
                let placed = origin[axis] as f32 + offset[axis];
                assert!(
                    (placed - nib[axis]).abs() < 0.0001,
                    "the nib is where it was: {placed} against {}",
                    nib[axis]
                );
                assert!(
                    (0.0..span as f32).contains(&offset[axis]),
                    "the nib landed inside the surface it is drawn in: {offset:?} of {span}"
                );
            }
        }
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

    #[test]
    fn a_filled_tip_has_antialiased_edges() {
        let surface = render(
            Screen {
                nib_radius: 4.,
                ..screen()
            },
            Phase::Hover,
        );
        let centre = surface.pixels()[60 * 121 + 60] >> 24;
        assert!(centre > 220);
        assert_eq!(drawn(&surface), Some((56, 56, 64, 64)));
        assert!(surface
            .pixels()
            .iter()
            .any(|p| (1..centre).contains(&(p >> 24))));
    }

    /// The ghost is asked for only where there is a sheet to draw it on.
    #[test]
    fn a_ghost_is_asked_for_only_on_the_sheet() {
        let hidden = |screen: Screen, phase: Phase| {
            cursor_for(reading(phase, (100.0, 300.0), Some((10.0, 10.0))), &screen).is_none()
        };

        assert!(
            !hidden(screen(), Phase::Hover),
            "a pen on the sheet has one"
        );
        assert!(hidden(
            Screen {
                suppressed: true,
                ..screen()
            },
            Phase::Hover
        ));
        assert!(
            hidden(
                Screen {
                    controls: ControlRects {
                        toolbar: Some(ControlRect {
                            left: 0.0,
                            top: 300.0,
                            right: 800.0,
                            bottom: 320.0,
                        }),
                        ..ControlRects::default()
                    },
                    ..screen()
                },
                Phase::Hover
            ),
            "above the bar's edge the pointer is the cursor, not the ghost"
        );
        assert!(
            hidden(
                Screen {
                    controls: ControlRects {
                        pills: [
                            Some(ControlRect {
                                left: 60.0,
                                top: 280.0,
                                right: 140.0,
                                bottom: 320.0,
                            }),
                            None,
                        ],
                        ..ControlRects::default()
                    },
                    ..screen()
                },
                Phase::Hover
            ),
            "and over a pill at the foot of the window the pointer is the cursor there too"
        );
        assert!(
            !hidden(
                Screen {
                    controls: ControlRects {
                        pills: [
                            Some(ControlRect {
                                left: 300.0,
                                top: 280.0,
                                right: 400.0,
                                bottom: 320.0,
                            }),
                            None,
                        ],
                        ..ControlRects::default()
                    },
                    ..screen()
                },
                Phase::Hover
            ),
            "while the desk beside the pill is page, and the ghost is the pen's there"
        );
        assert!(
            hidden(screen(), Phase::Leave),
            "a pen out of range has no position to draw"
        );
        assert!(hidden(screen(), Phase::Cancel));
    }

    /// The body leans up out of a clip and is cut there: nothing above the line, and nothing lost
    /// below it.
    #[test]
    fn the_clip_cuts_the_body_at_the_bar() {
        let span = surface_span(1.0) as usize;
        let mut surface = Surface::new(span, span);
        let middle = span as f32 / 2.0;
        // A lean forty degrees toward the top of the window: `tilt_y` is positive toward the user.
        let shape = shape((100.0, 300.0), Some((0.0, -40.0)));
        let clip = middle - 16.0;
        let band = Band { top: clip, ..WHOLE };

        surface.draw(&shape, [middle, middle], band);
        let (_, cut_top, _, cut_bottom) = drawn(&surface).expect("a ghost was drawn");

        assert!(
            (cut_top as f32 - clip).abs() <= 1.0,
            "the drawing starts in the row the clip passes through: {cut_top} against {clip}"
        );
        assert!(
            cut_bottom as f32 > middle,
            "the nib mark is still drawn below it"
        );

        surface.clear();
        surface.draw(&shape, [middle, middle], WHOLE);
        let (_, free_top, _, free_bottom) = drawn(&surface).expect("a ghost was drawn");

        assert!(
            free_top < cut_top,
            "without the clip the body reaches higher: {free_top} against {cut_top}"
        );
        assert_eq!(
            free_bottom, cut_bottom,
            "and the clip takes nothing away below it"
        );
    }

    /// The body leans down into the desk's own row and is cut there: nothing below the line, and
    /// nothing lost above it — the same rule as the bar, from the other end.
    #[test]
    fn the_band_cuts_the_body_at_the_pills() {
        let span = surface_span(1.0) as usize;
        let mut surface = Surface::new(span, span);
        let middle = span as f32 / 2.0;
        // A lean forty degrees toward the user: the body hangs down the screen from the nib.
        let shape = shape((100.0, 300.0), Some((0.0, 40.0)));
        let cut = middle + 16.0;
        let band = Band {
            bottom: cut,
            ..WHOLE
        };

        surface.draw(&shape, [middle, middle], band);
        let (_, cut_top, _, cut_bottom) = drawn(&surface).expect("a ghost was drawn");

        assert!(
            (cut_bottom as f32 - cut).abs() <= 1.0,
            "the drawing ends in the row the line passes through: {cut_bottom} against {cut}"
        );
        assert!(
            (cut_top as f32) < cut,
            "and the nib mark is still drawn above the cut: {cut_top} against {cut}"
        );

        surface.clear();
        surface.draw(&shape, [middle, middle], WHOLE);
        let (_, free_top, _, free_bottom) = drawn(&surface).expect("a ghost was drawn");

        assert!(
            free_bottom > cut_bottom,
            "without the band the body reaches lower: {free_bottom} against {cut_bottom}"
        );
        assert_eq!(
            free_top, cut_top,
            "and the band takes nothing away above it"
        );
    }

    /// Wherever the pen leans, the ghost fits inside the window it is drawn in with room to spare —
    /// which is the whole reason the window is twice [`Mark::reach`] across.
    #[test]
    fn the_ghost_fits_inside_the_window() {
        let leans = [
            None,
            Some((0.0, 80.0)),
            Some((0.0, -80.0)),
            Some((80.0, 0.0)),
            Some((-80.0, 0.0)),
        ];

        for tilt in leans {
            for scale in [1.0, 1.5, 2.0] {
                let span = surface_span(scale) as usize;
                let mut surface = Surface::new(span, span);
                let middle = span as f32 / 2.0;
                let screen = Screen {
                    scale,
                    tool: Tool::Highlighter,
                    nib_radius: NIB_RADIUS_MAX,
                    ..screen()
                };
                let (_, shape) =
                    cursor_for(reading(Phase::Hover, (100., 300.), tilt), &screen).unwrap();

                surface.draw(&shape, [middle, middle], WHOLE);
                let (left, top, right, bottom) =
                    drawn(&surface).expect("a pen has a nib mark with or without a lean");

                assert!(
                    left > 0 && top > 0 && right + 1 < span && bottom + 1 < span,
                    "a lean of {tilt:?} at {scale} was drawn to the window's edge: \
                     {left},{top}..{right},{bottom} of {span}"
                );
            }
        }
    }

    /// A shape that is off the surface is not drawn at all, rather than wrapped into it.
    #[test]
    fn a_shape_off_the_surface_is_left_alone() {
        let mut surface = Surface::new(8, 8);
        let ghost = shape((100., 300.), Some((30., 30.)));
        for nib in [[-200., 4.], [4., -200.], [200., 4.], [4., 200.]] {
            surface.draw(&ghost, nib, WHOLE);
            assert_eq!(drawn(&surface), None);
        }
        surface.draw(&ghost, [0., 0.], WHOLE);
        assert_ne!(surface.pixels()[0], 0);
    }
}
