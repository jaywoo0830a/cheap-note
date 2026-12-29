use super::*;

#[test]
fn only_aligned_pans_within_the_margin_reuse_exact_samples() {
    let old = Transform::WINDOW;
    let mut view = old;
    view.shift = [-20., 30.];
    assert_eq!(displacement(old, view, [20, 30]), Some(view.shift));
    assert!(displacement(old, view, [20, 29]).is_none());
    view.shift[0] = 0.25;
    assert!(displacement(old, view, [20, 30]).is_none());
    view.shift = [0.; 2];
    view.scale = [1.01; 2];
    assert!(displacement(old, view, [20, 30]).is_none());
    assert_eq!(padding(1280, 900), Some([160, 112]));
    assert_eq!(padding(3840, 2160), Some([0, 0]));
    assert_eq!(padding(5120, 2880), None);
    assert_eq!(padding(usize::MAX, usize::MAX), None);
}

// Render the same ink over a non-white background via either path. Include a
// live triangle after the layer to catch a stale pipeline or stencil state.
fn pixels(surface: &mut Surface, view: Transform, cached: Option<Draw>) -> Vec<u8> {
    let (width, height) = (surface.width, surface.height);
    // SAFETY: width and height match the fixed test attachments below.
    let desc = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            MTLPixelFormat::BGRA8Unorm,
            width,
            height,
            false,
        )
    };
    desc.setUsage(MTLTextureUsage::RenderTarget);
    let output = surface.device.newTextureWithDescriptor(&desc).unwrap();
    let descriptor = frame_pass(
        &output,
        &surface.multisample().unwrap(),
        &surface.stencil().unwrap(),
    );
    // SAFETY: frame_pass configures colour attachment zero.
    let target = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
    target.setClearColor(objc2_metal::MTLClearColor {
        red: 0.36,
        green: 0.7,
        blue: 0.82,
        alpha: 1.,
    });
    let command = surface.queue.commandBuffer().unwrap();
    if let Some(draw) = &cached {
        surface.encode_layer(draw, &command).unwrap();
    }
    let encoder = command
        .renderCommandEncoderWithDescriptor(&descriptor)
        .unwrap();
    let mut pass = surface.ink_pass(&encoder, [width as f32, height as f32]);
    if let Some(draw) = &cached {
        surface.composite_layer(&mut pass, draw);
    } else {
        let buffer = Surface::upload(&surface.device, &surface.ink, None)
            .0
            .unwrap();
        pass.vertices(&buffer, surface.ink.len(), &surface.translucent_ink, view);
    }
    let live = triangle(18., [80, 50, 110, 255]);
    let buffer = Surface::upload(&surface.device, &live, None).0.unwrap();
    pass.vertices(&buffer, live.len(), &[], Transform::WINDOW);
    encoder.endEncoding();
    command.commit();
    command.waitUntilCompleted();
    assert_eq!(
        command.status(),
        MTLCommandBufferStatus::Completed,
        "{:?}",
        command.error()
    );
    if let Some(draw) = cached {
        surface.commit_layer(draw);
    }
    let region = MTLRegion {
        origin: MTLOrigin { x: 0, y: 0, z: 0 },
        size: MTLSize {
            width,
            height,
            depth: 1,
        },
    };
    let mut pixels = vec![0u8; width * height * 4];
    // SAFETY: the completed BGRA8 texture fits exactly in this writable slice.
    unsafe {
        output.getBytes_bytesPerRow_bytesPerImage_fromRegion_mipmapLevel_slice(
            NonNull::new(pixels.as_mut_ptr()).unwrap().cast(),
            width * 4,
            pixels.len(),
            region,
            0,
            0,
        );
    }
    pixels
}

fn triangle(x: f32, colour: [u8; 4]) -> [Vertex; 3] {
    [(x, 6.25), (x + 52.75, 38.5), (x + 10.5, 89.)].map(|(x, y)| Vertex { x, y, colour })
}

fn compare(surface: &mut Surface, view: Transform, start: Option<usize>) {
    let draw = surface
        .prepare_layer(view, false)
        .expect("the ink pipeline works");
    assert_eq!(draw.update.as_ref().map(|update| update.0), start);
    let direct = pixels(surface, view, None);
    let cached = pixels(surface, view, Some(draw));
    check_channels(&direct, &cached);
}

fn check_channels(direct: &[u8], cached: &[u8]) {
    assert_eq!(direct.len(), cached.len());
    // Premultiplication into BGRA8 has one extra quantization step.
    let max = direct
        .iter()
        .zip(cached)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(max <= 2, "largest channel difference: {max}");
}

#[test]
fn cached_ink_matches_direct_after_skipped_frames_appends_and_pans() {
    let Some(mut surface) = Surface::with_device() else {
        return;
    };
    surface.width = 128;
    surface.height = 96;
    let mut view = Transform::WINDOW;
    assert!(surface.prepare_layer(view, false).is_none());
    let blank = Vertex {
        x: 0.,
        y: 0.,
        colour: [0; 4],
    };
    surface.ink.resize(MIN_VERTICES.next_multiple_of(3), blank);
    surface.ink.extend(triangle(2., [10, 22, 90, 255]));
    let band = surface.ink.len();
    surface
        .ink
        .extend(triangle(11., [226, 195, 0, 92]).repeat(2));
    surface.translucent_ink.push(band..surface.ink.len());
    compare(&mut surface, view, Some(0));
    surface.take_stages();
    compare(&mut surface, view, None);
    assert_eq!(surface.take_stages().2, 0);
    let base = surface.ink.len();
    surface.ink.extend(triangle(9., [217, 45, 25, 255]));
    drop(surface.prepare_layer(view, false).unwrap()); // No command was committed.
    surface.take_stages();
    let second = surface.ink.len();
    surface.ink.extend(triangle(27., [84, 51, 120, 102]));
    surface.translucent_ink.push(second..surface.ink.len());
    view.shift = [5., -4.];
    compare(&mut surface, view, Some(base));
    assert_eq!(
        surface.take_stages().2 as usize,
        6 * std::mem::size_of::<Vertex>()
    );
    view.shift = [-3., 2.];
    compare(&mut surface, view, None);
    view.shift[1] += 0.5;
    compare(&mut surface, view, Some(0));
    view.scale = [1.25; 2];
    compare(&mut surface, view, Some(0));
    surface.ink_layer.as_mut().unwrap().invalidate();
    surface.ink[second..].copy_from_slice(&triangle(44., [128, 23, 5, 150]));
    compare(&mut surface, view, Some(0));
}

#[test]
fn compact_ink_and_appended_bands_match_the_original_triangles() {
    use note_format::ink::{InkPoint, Stroke};
    use note_ui::ink::PageDelta;
    let Some(mut surface) = Surface::with_device() else {
        return;
    };
    let mut reference = Surface::with_device().unwrap();
    reference.stamps = None;
    for s in [&mut surface, &mut reference] {
        s.width = 128;
        s.height = 96;
    }
    let mut canvas = note_ui::bench::page(220);
    let line = |colour| {
        Arc::new(Stroke::from_points(
            vec![
                InkPoint::new(4., 40., 7.),
                InkPoint::new(92., 33., 9.),
                InkPoint::new(30., 8., 3.),
                InkPoint::new(16., 47., 6.),
            ],
            colour,
        ))
    };
    let strokes = Arc::make_mut(&mut canvas.ink.strokes);
    strokes.push(line(0x672ab7c1));
    strokes.push(Arc::new(Stroke::from_points(
        vec![InkPoint::new(55., 36., 10.)],
        0x123456,
    )));
    strokes.push(line(0x57a31223));
    let view = Transform::WINDOW;
    for i in 0..3 {
        if i == 1 {
            let added = line(0x98ffaa00);
            let change = InkChange::Append {
                id: StrokeId::of(&added),
                at: canvas.ink.strokes.len(),
            };
            Arc::make_mut(&mut canvas.ink.strokes).push(added);
            canvas.ink.delta = Some(PageDelta::new(canvas.ink.edit, vec![change]));
            canvas.ink.edit += 1;
        } else if i == 2 {
            // A different page can share both the edit number and length.
            canvas.ink.delta = None;
            *Arc::make_mut(&mut canvas.ink.strokes).last_mut().unwrap() = line(0x222222);
        }
        for s in [&mut surface, &mut reference] {
            assert!(s.refresh_ink(&canvas));
        }
        assert!(surface.batch.is_some());
        assert_eq!(surface.vertices(), reference.vertices());
        assert_eq!(surface.builds(), if i == 2 { 2 } else { 1 });
        let draw = surface.prepare_layer(view, true).unwrap();
        assert_eq!(draw.repaint, i != 1);
        let original = pixels(&mut reference, view, None);
        let result = pixels(&mut surface, view, Some(draw));
        check_channels(&original, &result);
    }
    let moved = Transform {
        scale: [1.04; 2],
        shift: [-2.5, -1.],
    };
    let preview = surface.prepare_layer(moved, true).unwrap();
    assert!(preview.preview.is_some() && !preview.repaint);
    assert!(surface.prepare_layer(moved, false).unwrap().repaint);
    pixels(&mut surface, moved, Some(preview));
    let now = Instant::now();
    surface
        .ink_layer
        .as_mut()
        .unwrap()
        .preview
        .as_mut()
        .unwrap()
        .due = now;
    assert!(surface.refinement_due(now));
    let exact = surface.prepare_layer(moved, true).unwrap();
    assert!(exact.preview.is_none() && exact.repaint);
    pixels(&mut surface, moved, Some(exact));
    assert!(!surface.refinement_due(Instant::now()));
}
