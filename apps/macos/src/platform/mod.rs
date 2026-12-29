//! The services the view asks for, on macOS, and the assembly of them.

pub mod bench;
pub mod canvas;
mod drawables;
pub mod ghost;
pub mod metal;
pub mod pen;
pub mod pointer;
pub mod power;
pub mod vitals;

use std::sync::Arc;

use gpui_kit::{Window, WindowBackgroundAppearance};
use note_ui::platform::{GhostFeed, Installer, Platform, SystemPointer};

use crate::platform::canvas::InkCanvas;
use crate::platform::ghost::Ghost;
use crate::platform::pen::PenService;
use crate::platform::pointer::SystemCursor;
use crate::platform::vitals::ProcessStats;

/// What this platform hands the view.
pub static INSTALLER: Installer = install;

/// Installs the services on a window that has just been made.
fn install(window: &mut Window) -> Platform {
    // The window's own surface has to be transparent before a view of ours can be seen under it: GPUI
    // then makes its own layer non-opaque and the window clear, which is what the canvas needs. Without
    // this the canvas is painted behind an opaque surface and nothing shows.
    window.set_background_appearance(WindowBackgroundAppearance::Transparent);

    // The pen's mark first: the pen's tap is handed it, and the tap has to exist when the capture starts.
    let ghost = Arc::new(Ghost::new());

    // The capture must be attached on the thread that owns the window, which is this one: the monitor's
    // block is AppKit's to call, on that thread, and it converts coordinates with the window's view.
    let pen = PenService::attach(window, Arc::clone(&ghost));

    // After the capture, so the pointer has the last word on a window that is activated or entered.
    let pointer = SystemCursor::install(window, Arc::clone(&ghost))
        .map(|pointer| Box::new(pointer) as Box<dyn SystemPointer>);

    // The canvas, which is the platform's own renderer here rather than the frame's. The app cannot run
    // without one: the frame leaves the desk to it (see `NoteApp::render`).
    // with the stroke under the pen.
    let ink = Some(Box::new(
        InkCanvas::install(window, Arc::clone(&ghost)).expect("a canvas for the window"),
    ) as Box<_>);

    Platform {
        ink,
        ghost: Some(Arc::clone(&ghost) as Arc<dyn GhostFeed>),
        pointer,
        // The trackpad is the pointer this app was written for, and a wheel stays unread: the rule
        // is a choice about this machine and not a capability (`NoteApp::on_scroll`).
        wheel_pans: false,
        pen: Box::new(pen),
        // What the note costs this machine. Always installable: the counters are the process's own and
        // reading them needs no permission, so this is `Some` unless the platform genuinely cannot say.
        stats: ProcessStats::install().map(|stats| Box::new(stats) as Box<_>),
    }
}
