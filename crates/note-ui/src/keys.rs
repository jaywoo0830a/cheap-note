//! Bindings and their labels use the same chord and GPUI host conventions.

use gpui_kit::{App, Keystroke, Modifiers, OperatingSystem, SharedString};

/// The chords, spelled once each: the strings a [`KeyBinding`](gpui_kit::KeyBinding) takes.
///
/// A module of constants rather than literals at the call sites, so that a chord which is bound in
/// one place and named in another cannot drift apart — and so that the tests can check that every one
/// of them still parses.
pub mod chord {
    /// Undo the last stroke or edit.
    pub const UNDO: &str = "secondary-z";
    /// Redo with the primary modifier and Y.
    pub const REDO: &str = "secondary-y";
    /// Redo with the primary modifier, Shift and Z.
    pub const REDO_ALT: &str = "secondary-shift-z";
    /// Start or stop a measurement session.
    pub const MEASURE: &str = "secondary-m";
    /// The palette at the pen.
    pub const PALETTE: &str = "secondary-shift-c";
    /// Turn the page in front counter-clockwise.
    pub const TURN_PAGE_CCW: &str = "secondary-shift-r";
    /// Turn the page in front clockwise.
    pub const TURN_PAGE_CW: &str = "secondary-r";
    /// Turn every page counter-clockwise.
    pub const TURN_PAGES_CCW: &str = "secondary-alt-shift-r";
    /// Turn every page clockwise.
    pub const TURN_PAGES_CW: &str = "secondary-alt-r";
    /// Mark the page in front.
    pub const MARK: &str = "secondary-b";
    /// The pages that are marked.
    pub const MARKED: &str = "secondary-shift-b";
    /// The document's own table of contents.
    pub const CONTENTS: &str = "secondary-shift-o";
    pub const EXPORT_PDF: &str = "secondary-e";
    /// Show or hide the bar across the top of the window.
    pub const BAR: &str = "secondary-\\";

    /// Every chord above, for the test that none of them is misspelled.
    ///
    /// Test-only on purpose: the interface names these chords one at a time, and a list nothing reads
    /// would be a list that drifts out of date. Only a test reads it, so only a test gets it.
    #[cfg(test)]
    pub const ALL: [&str; 14] = [
        UNDO,
        REDO,
        REDO_ALT,
        MEASURE,
        PALETTE,
        TURN_PAGE_CCW,
        TURN_PAGE_CW,
        TURN_PAGES_CCW,
        TURN_PAGES_CW,
        MARK,
        MARKED,
        CONTENTS,
        EXPORT_PDF,
        BAR,
    ];
}

/// Whether the platform's command modifier is down.
///
/// `gpui`'s own answer, not this crate's (see the module docs): a handler that asked `control`
/// directly would stop working the day this was built for a Mac. It is asked of the app rather than
/// of the modifiers alone because which key *is* `secondary` is a fact about the platform the app is
/// running on, and `gpui` keeps that on itself (since gpui-pre 0.3.10, where `Modifiers::secondary`
/// grew the argument this passes).
pub fn is_primary(modifiers: Modifiers, cx: &App) -> bool {
    modifiers.secondary(cx)
}

/// Resolve the shortcut with the same host information as the keymap.
/// Preserve the compact modifier order used by the toolbar.
pub fn label(spec: &str, os: OperatingSystem) -> String {
    let Ok(keystroke) = Keystroke::parse_with_os(spec, os) else {
        return spec.to_string();
    };
    let glyphs = os == OperatingSystem::Mac;
    let mut words: Vec<&str> = Vec::with_capacity(5);

    // Modifier order follows the platform convention.
    if keystroke.modifiers.control {
        words.push(if glyphs { "⌃" } else { "Ctrl" });
    }
    if keystroke.modifiers.alt {
        words.push(if glyphs { "⌥" } else { "Alt" });
    }
    if keystroke.modifiers.shift {
        words.push(if glyphs { "⇧" } else { "Shift" });
    }
    if keystroke.modifiers.platform {
        words.push("⌘");
    }

    let key = keystroke.key.to_uppercase();

    if words.is_empty() {
        return key;
    }

    let separator = if glyphs { "" } else { "+" };

    format!("{}{separator}{key}", words.join(separator))
}

/// Localized shortcut labels, shared by the buttons for the life of a window.
pub struct Shortcuts {
    os: OperatingSystem,
    pub undo: SharedString,
    pub redo: SharedString,
    pub turn_page_ccw: SharedString,
    pub turn_page_cw: SharedString,
    pub turn_pages_ccw: SharedString,
    pub turn_pages_cw: SharedString,
    pub mark: SharedString,
    pub marked: SharedString,
    pub contents: SharedString,
    pub export_pdf: SharedString,
    pub bar: SharedString,
}

impl Shortcuts {
    pub fn new(os: OperatingSystem) -> Self {
        let named =
            |what: &str, spec: &str| SharedString::from(format!("{what} ({})", label(spec, os)));
        let redo = if os == OperatingSystem::Mac {
            chord::REDO_ALT
        } else {
            chord::REDO
        };
        Self {
            os,
            undo: named("Undo", chord::UNDO),
            redo: named("Redo", redo),
            turn_page_ccw: named("Turn this page counter-clockwise", chord::TURN_PAGE_CCW),
            turn_page_cw: named("Turn this page clockwise", chord::TURN_PAGE_CW),
            turn_pages_ccw: named("Turn every page counter-clockwise", chord::TURN_PAGES_CCW),
            turn_pages_cw: named("Turn every page clockwise", chord::TURN_PAGES_CW),
            mark: named("Bookmark this page", chord::MARK),
            marked: named("The bookmarked pages", chord::MARKED),
            contents: named("The document's own contents", chord::CONTENTS),
            export_pdf: named("Export PDF", chord::EXPORT_PDF),
            bar: named("Show or hide the bar", chord::BAR),
        }
    }

    pub fn label(&self, spec: &str) -> String {
        label(spec, self.os)
    }
}

#[cfg(test)]
mod tests;
