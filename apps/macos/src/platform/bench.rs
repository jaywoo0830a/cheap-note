//! What the macOS canvas costs: the benchmark behind `cheap-note --bench`.
//!
//! ## How a window is avoided
//!
//! [`Surface`] is installed *into an `NSView`*, not into a window — the app reaches its view through
//! GPUI's window handle, but the surface itself needs only the view. So the benchmark makes a bare
//! `NSView` of its own and gives it a Metal layer. `draw` never needs a window either: it asks the layer
//! for a drawable, and an offscreen layer still supplies one.
//!
//! ## Timing boundaries
//!
//! The shared columns are defined in `note_ui::bench` and documented in `doc/CLI.md`.
//! On Metal the warm interval ends at GPU completion. The GPU timestamp
//! interval is reported separately and never added to elapsed time.
//! `rebuild_work` excludes detail generation, drawable acquisition waits and GPU completion.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::platform::metal::Surface;
use note_ui::bench::{ms, page, report, Options, PageCost, CANVAS};
use note_ui::ink_layer::Canvas;
use note_ui::report::Format;

/// The zoom the rebuild's page is re-derived at: a rung above the 1.0 the page is drawn at.
///
/// `detail_zoom` rungs a sheet at 1.5× steps, so 1.5 is the next rung up and crossing into it is exactly
/// what a pinch does when it doubles. A rebuild at the *same* zoom is not a rebuild — `Stroke::freeze`
/// returns immediately — so timing one would measure nothing.
const REBUILD_ZOOM: f32 = 1.5;

/// Runs the benchmark over the arguments it owns, writing the report in `format`.
///
/// `args` is what is left after the shared flags are taken — `--strokes`, `--frames`, `--help` — so this
/// function never sees `--format`, and there is one place that decides what it means.
pub fn run(args: &[String], format: Format) -> i32 {
    let options = match Options::parse(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            print!("{}", note_ui::bench::USAGE);
            return 0;
        }
        Err(error) => {
            eprintln!("cheap-note: {error}");
            print!("{}", note_ui::bench::USAGE);
            return 2;
        }
    };

    match measure(&options, format) {
        Ok(code) => code,
        Err(error) => {
            // A machine with no Metal device, or a layer that will not make a drawable: this is a
            // measurement that could not be taken, which is `skipped` and never a pass.
            println!("cheap-note --bench: {error}");
            2
        }
    }
}

fn measure(options: &Options, format: Format) -> Result<i32, String> {
    let mut surface = offscreen().ok_or_else(|| {
        String::from("no Metal device, or the offscreen layer would not make a drawable")
    })?;

    let mut costs = Vec::with_capacity(options.strokes.len());
    for &strokes in &options.strokes {
        costs.push(measure_page(&mut surface, strokes, options.frames)?);
    }

    let note = match format {
        Format::Table => Some(format!(
            "{} warm frames per page · `present` measures GPU execution within the frame",
            options.frames
        )),
        Format::Json => None,
    };

    let report = report(
        options,
        "macos",
        format!("Metal · {}×{} at 1.0x", CANVAS.0, CANVAS.1),
        &costs,
        note,
    );
    Ok(note_ui::report::emit(
        &report,
        format,
        &mut std::io::stdout(),
    ))
}

/// A surface of the benchmark's own, not in any window.
///
/// The app reaches its view through GPUI's window handle; the surface takes the view. So a bare
/// `NSView` with a frame and a Metal layer is the whole of what a canvas needs to exist.
fn offscreen() -> Option<Surface> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSView;

    let marker = MainThreadMarker::new()?;
    let view = NSView::new(marker);

    // The frame the surface is made for: the view's own, which is what `Surface::install` reads. An
    // `NSView` with no superview starts with a zero frame, so it is set to the canvas's size here.
    view.setFrame(objc2_core_foundation::CGRect {
        origin: objc2_core_foundation::CGPoint { x: 0.0, y: 0.0 },
        size: objc2_core_foundation::CGSize {
            width: CANVAS.0 as f64,
            height: CANVAS.1 as f64,
        },
    });

    let mut surface = Surface::install(&view, 1.0)?;
    surface.resize(CANVAS.0, CANVAS.1, 1.0);

    // The view has to outlive the surface it lent its layer to. Leaking it is deliberate: the benchmark
    // runs once and exits, and a view kept alive by Objective-C's own reference count would otherwise be
    // released while the layer still points at it.
    std::mem::forget(view);

    Some(surface)
}

/// Measures one page: its first frame, its settled frames, a rebuild and a pan.
fn measure_page(surface: &mut Surface, strokes: usize, frames: u32) -> Result<PageCost, String> {
    let mut canvas = page(strokes);

    // The first frame is the one that bakes every realization. It is timed before any other frame has
    // touched the cache, which is what makes it the page's cold cost.
    let first = time_frame(surface, &canvas)?;

    let mut warm = Duration::ZERO;
    let mut worst = Duration::ZERO;
    let mut gpu = Duration::ZERO;

    for _ in 0..frames {
        let started = Instant::now();
        draw(surface, &canvas)?;
        surface.settle();
        let elapsed = started.elapsed();
        gpu += surface
            .gpu_duration()
            .ok_or("Metal GPU timestamps unavailable")?;
        warm += elapsed;
        worst = worst.max(elapsed);
    }

    // A detail rebuild: a zoom crossed into another rung, so every stroke's outline is made again and
    // the next frame builds every triangle on the page. This is the cost a frame must be able to absorb,
    // and it has two halves: the `freeze` below, which the app does between frames, and the frame that
    // draws the new triangles. Only the second is a frame, so only it is timed against the budget — but
    // both are real work a reader waits on, and `rebuild` reports what the pair costs.
    //
    // The strokes are re-derived here, not just the counter bumped. `Ink::revision` is what the layer
    // watches, but what makes a rebuild expensive is the `freeze` below — the ribbon walk, the pieces —
    // and timing a rebuild that skipped it would measure a page that never has to happen.
    //
    // The zoom crosses a rung rather than repeating `page`'s. A rebuild *is* a rung change: `Stroke::freeze`
    // returns at once for a detail it was already built for, so re-freezing at 1.0 would time nothing at
    // all and report a rebuild that costs 0.07 ms.
    let regrow = Instant::now();
    let list = Arc::make_mut(&mut canvas.ink.strokes);
    for stroke in list.iter_mut() {
        Arc::make_mut(stroke).close_at(REBUILD_ZOOM);
    }
    let freeze = regrow.elapsed();
    canvas.ink.revision = canvas.ink.revision.wrapping_add(1);
    surface.take_stages();
    let started = Instant::now();
    let (drawn, waited) = surface.draw_with_wait(&canvas, None);
    if !drawn {
        return Err(String::from(
            "the layer had no drawable ready for the rebuild",
        ));
    }
    // The frame's own work ends where `draw` returns; the settle after it is the GPU, as in `warm`.
    let work = started.elapsed().saturating_sub(waited);
    let (refresh, upload, bytes, allocations) = surface.take_stages();

    if std::env::var_os("CHEAP_NOTE_BENCH_BREAKDOWN").is_some() {
        let count = surface.vertices();

        eprintln!(
            "    rebuild: freeze {:.2} ms, then rebuild_work {:.2} ms = refresh {:.2} ms + upload \
             {:.2} ms ({:.1} MB, {} vertices, {:.1} bytes/vertex, {allocations} new buffers)",
            ms(freeze),
            ms(work),
            ms(refresh),
            ms(upload),
            bytes as f64 / (1024.0 * 1024.0),
            count,
            bytes as f64 / count.max(1) as f64,
        );
    }

    surface.settle();
    let rebuild = freeze + started.elapsed();
    let rebuild_work = work;

    // A pan: the same ink and the same detail, moved. It must rebuild nothing; the difference between
    // this and `warm` is what a pan costs over a still page.
    canvas.ink.origin.0 += 1.0;
    let pan = time_frame(surface, &canvas)?;

    Ok(PageCost {
        strokes,
        first,
        warm: warm / frames,
        worst,
        rebuild,
        rebuild_work,
        pan,
        present: gpu / frames,
        frame: warm / frames,
    })
}

/// Cold and pan costs include GPU completion. Only warm frames need the split.
fn time_frame(surface: &mut Surface, canvas: &Canvas) -> Result<Duration, String> {
    let started = Instant::now();
    draw(surface, canvas)?;
    surface.settle();
    Ok(started.elapsed())
}

/// Draws one frame, or says why the layer would not take it.
fn draw(surface: &mut Surface, canvas: &Canvas) -> Result<(), String> {
    if surface.draw(canvas, None) {
        Ok(())
    } else {
        Err(String::from(
            "the layer had no drawable ready — offscreen surfaces still need one to draw into",
        ))
    }
}
