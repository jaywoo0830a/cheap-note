//! Static mouse poses use the same triangles as the tablet. Build the two
//! display densities once, with the nib at the same hot spot in points.

use note_ui::cursor::raster::{Band, Surface};
use note_ui::cursor::Mark;
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::{NSBitmapImageRep, NSCursor, NSDeviceRGBColorSpace, NSImage};
use objc2_foundation::{NSPoint, NSSize};

#[derive(Default)]
pub(super) struct Images {
    // Keep contact and hover warm across strokes. Tool, colour, page zoom
    // and UI scale changes are already represented in the resolved mark.
    poses: [Option<(Mark, Retained<NSCursor>)>; 2],
}

impl Images {
    pub(super) fn cursor(&mut self, mark: Mark) -> Option<Retained<NSCursor>> {
        let slot = &mut self.poses[usize::from(mark.cursor.is_touching())];
        if let Some((cached, cursor)) = slot {
            if *cached == mark {
                return Some(cursor.clone());
            }
        }
        let cursor = make_cursor(&mark)?;
        *slot = Some((mark, cursor.clone()));
        Some(cursor)
    }
}

/// The barrel and its shadow extend different distances around the nib.
/// Round outwards in points so both bitmap sizes have an integer anchor.
fn bounds(mark: &Mark) -> (NSSize, NSPoint) {
    let mut lo = [0.0_f32; 2];
    let mut hi = lo;
    mark.paint([0.; 2], 1., |triangle| {
        for vertex in triangle {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(vertex.position[axis]);
                hi[axis] = hi[axis].max(vertex.position[axis]);
            }
        }
    });
    let [x, y] = lo.map(|v| f64::from(1.0 - v.floor()));
    let [right, bottom] = hi.map(|v| f64::from(v.ceil() + 1.0));
    (NSSize::new(x + right, y + bottom), NSPoint::new(x, y))
}

fn raster(mark: &Mark, size: NSSize, tip: NSPoint, density: usize) -> Surface {
    let scale = density as f32;
    let nib = [tip.x as f32 * scale, tip.y as f32 * scale];
    let width = size.width as usize * density;
    let height = size.height as usize * density;
    let mut surface = Surface::new(width, height);
    surface.draw(
        mark,
        scale,
        nib,
        Band {
            top: 0.,
            bottom: height as f32,
        },
    );
    surface
}

fn make_cursor(mark: &Mark) -> Option<Retained<NSCursor>> {
    let (size, tip) = bounds(mark);
    let image = NSImage::initWithSize(NSImage::alloc(), size);
    for density in [1, 2] {
        let surface = raster(mark, size, tip, density);
        let width = surface.width();
        let height = surface.height();

        // SAFETY: null planes ask AppKit to own the storage. Specify packed,
        // premultiplied RGBA rows with four bytes per pixel.
        let rep = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), std::ptr::null_mut(), width as isize,
                height as isize, 8, 4, true, false, NSDeviceRGBColorSpace, (4 * width) as isize, 32,
            )
        }?;
        let data = rep.bitmapData();
        if data.is_null() || rep.bytesPerRow() != (4 * width) as isize {
            return None;
        }
        for (index, pixel) in surface.pixels().iter().enumerate() {
            let [a, r, g, b] = pixel.to_be_bytes();
            // SAFETY: the fresh representation has height rows of the
            // checked stride. Each write initializes one packed RGBA pixel.
            unsafe { data.cast::<[u8; 4]>().add(index).write([r, g, b, a]) };
        }
        rep.setSize(size);
        image.addRepresentation(&rep);
    }
    Some(NSCursor::initWithImage_hotSpot(
        NSCursor::alloc(),
        &image,
        tip,
    ))
}

#[test]
fn both_densities_cover_the_nib_and_leave_a_clear_border() {
    use note_ui::cursor::{PenCursor, NIB_RADIUS_MAX};
    use note_ui::ink::Tool;
    use note_ui::input::{Phase, Point, Reading};
    use note_ui::platform::Screen;
    for tool in [Tool::Pen, Tool::Highlighter, Tool::Eraser, Tool::Lasso] {
        for phase in [Phase::Hover, Phase::Down] {
            let cursor = PenCursor::from_sample(Reading::at(phase, Point::default()), 1.).unwrap();
            for unit in [0.5, 1., 2.] {
                let mark = Mark::new(
                    cursor,
                    &Screen {
                        tool,
                        unit,
                        nib_radius: NIB_RADIUS_MAX,
                        ..Screen::default()
                    },
                );
                let (size, tip) = bounds(&mark);
                for density in [1, 2] {
                    let width = size.width as usize * density;
                    let height = size.height as usize * density;
                    let x = tip.x as usize * density;
                    let y = tip.y as usize * density;
                    let surface = raster(&mark, size, tip, density);
                    let pixels = surface.pixels();
                    assert!(pixels[y * width + x] >> 24 > 0);
                    assert!(pixels[..width].iter().all(|p| *p == 0));
                    assert!(pixels[(height - 1) * width..].iter().all(|p| *p == 0));
                    for row in pixels.chunks_exact(width) {
                        assert_eq!((row[0], row[width - 1]), (0, 0));
                    }
                }
            }
        }
    }
}
