//! Direct2D measurements for `cheap-note --bench`. The app routes the report
//! through [`super::console`] to the parent console or a fallback file.
//!
//! The shared columns are defined in `note_ui::bench` and documented in `doc/CLI.md`.
//! Direct2D draws into a hidden window. `warm` times the CPU draw, `present` times the
//! compositor handoff, and `frame` adds those intervals. Invalidating the revision
//! forces a fresh draw, so `rebuild` and `rebuild_work` cover the same interval.
//!
//! ## SAFETY: module-wide
//!
//! Two Win32 calls — `CreateWindowExW` for the hidden window the benchmark draws into, and
//! `DestroyWindow` when it is finished with. Both take plain values plus one string literal that
//! outlives the call, so the invariant is the ordinary one: the window is created and destroyed on
//! this thread, and the handle is not used after it is destroyed.

use std::time::{Duration, Instant};

use note_ui::bench::{page, report, Options, PageCost, CANVAS};
use note_ui::ink_layer::Canvas;
use note_ui::report::Format;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_OVERLAPPED};

use super::ink_layer::device::Device;

/// The hidden window's client area at 100% scale: the size the app opens at.
const WINDOW: (i32, i32) = (CANVAS.0 as i32, CANVAS.1 as i32);

/// The name of the fallback report, beside the executable or in the temporary directory.
pub const FALLBACK_FILE: &str = "cheap-note-bench.txt";

/// Write the benchmark report and return the command exit code.
pub fn run(args: &[String], format: Format, out: &mut impl std::io::Write) -> i32 {
    let options = match Options::parse(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            let _ = out.write_all(note_ui::bench::USAGE.as_bytes());
            return 0;
        }
        Err(error) => {
            let _ = writeln!(out, "cheap-note: {error}");
            let _ = out.write_all(note_ui::bench::USAGE.as_bytes());
            return 2;
        }
    };

    match measure_all(&options, format, out) {
        Ok(code) => code,
        Err(error) => {
            // The error is written to the same place as the report, so a release run with no console
            // still leaves a sentence in `cheap-note-bench.txt` rather than failing silently.
            let _ = writeln!(out, "cheap-note --bench: {error}");
            2
        }
    }
}

fn measure_all(
    options: &Options,
    format: Format,
    out: &mut impl std::io::Write,
) -> Result<i32, String> {
    let hwnd = hidden_window()?;
    let result = measure_on(hwnd, options, format, out);

    unsafe {
        let _ = DestroyWindow(hwnd);
    }

    result
}

fn measure_on(
    hwnd: HWND,
    options: &Options,
    format: Format,
    out: &mut impl std::io::Write,
) -> Result<i32, String> {
    let mut device = Device::new(hwnd)
        .map_err(|error| format!("this machine has no Direct3D 11 canvas: {error:#}"))?;

    let mut rows = Vec::new();

    for &strokes in &options.strokes {
        rows.push(measure_page(&mut device, strokes, options.frames)?);
    }

    let note = match format {
        Format::Table => Some(format!("{} warm frames per page", options.frames)),
        Format::Json => None,
    };

    let report = report(
        options,
        "windows",
        format!("Direct2D canvas · {}×{} at 1.0x", WINDOW.0, WINDOW.1),
        &rows,
        note,
    );
    Ok(note_ui::report::emit(&report, format, out))
}

/// Measures one page: its first frame, its settled frames, a rebuild and a pan.
fn measure_page(device: &mut Device, strokes: usize, frames: u32) -> Result<PageCost, String> {
    let mut canvas = page(strokes);

    // The first frame is the one that bakes every realization. It is timed before any other frame
    // has touched the cache, which is what makes it the page's cold cost.
    let first = time_draw(device, &canvas)?;
    device.present().map_err(|error| format!("{error:#}"))?;

    let mut warm = Duration::ZERO;
    let mut worst = Duration::ZERO;
    let mut present = Duration::ZERO;

    for _ in 0..frames {
        let draw = time_draw(device, &canvas)?;
        warm += draw;
        worst = worst.max(draw);

        let started = Instant::now();
        device.present().map_err(|error| format!("{error:#}"))?;
        present += started.elapsed();
    }

    // A detail rebuild: the revision changes, so every realization is stale and the next frame
    // builds all of them. This is the cost `build_detail` moves out of the frame.
    //
    // `rebuild_work` is the same figure on this platform. Windows' `draw` is the CPU work alone — there
    // is no drawable to wait for before it, and the present is timed after it — so unlike macOS's
    // `rebuild` there is no display clock inside this number to take back out.
    canvas.ink.revision += 1;
    let rebuild = time_draw(device, &canvas)?;
    let rebuild_work = rebuild;
    device.present().map_err(|error| format!("{error:#}"))?;

    // A pan: the same ink and the same detail, moved. It must rebuild nothing; the difference
    // between this and `warm` is what a pan costs over a still page.
    canvas.ink.origin.0 += 1.0;
    let pan = time_draw(device, &canvas)?;
    device.present().map_err(|error| format!("{error:#}"))?;

    Ok(PageCost {
        strokes,
        first,
        warm: warm / frames,
        worst,
        rebuild,
        rebuild_work,
        pan,
        present: present / frames,
        frame: warm / frames + present / frames,
    })
}

fn time_draw(device: &mut Device, canvas: &Canvas) -> Result<Duration, String> {
    let started = Instant::now();
    device.draw(canvas).map_err(|error| format!("{error:#}"))?;
    Ok(started.elapsed())
}

/// A window the canvas can be made for, never shown.
///
/// The same shape the canvas's own device tests use: a stock `STATIC` window is enough for a
/// composition target and for `GetClientRect`, and no message loop is needed because nothing is
/// waiting for one.
fn hidden_window() -> Result<HWND, String> {
    use windows::core::w;

    unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("cheap-note bench"),
            WS_OVERLAPPED,
            0,
            0,
            WINDOW.0,
            WINDOW.1,
            None,
            None,
            None,
            None,
        )
    }
    .map_err(|error| format!("the benchmark could not make a window: {error}"))
}
