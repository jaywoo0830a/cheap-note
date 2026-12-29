//! GPUI resolves the secondary modifier to Command on macOS. The bindings
//! and their labels share the same chord specifications.

use gpui_kit::{App, Keystroke, Modifiers};

/// The chords, spelled once each: the strings a [`KeyBinding`](gpui_kit::KeyBinding) takes.
///
/// A module of constants rather than literals at the call sites, so that a chord which is bound in
/// one place and named in another cannot drift apart — and so that the tests can check that every one
/// of them still parses.
pub mod chord {
    /// Undo the last stroke or edit.
    pub const UNDO: &str = "secondary-z";
    /// Alternate redo shortcut, ⌘Y.
    pub const REDO: &str = "secondary-y";
    /// Standard redo shortcut, ⇧⌘Z.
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
    /// Show or hide the bar across the top of the window.
    pub const BAR: &str = "secondary-\\";

    /// Every chord above, for the test that none of them is misspelled.
    ///
    /// Test-only on purpose: the interface names these chords one at a time, and a list nothing reads
    /// would be a list that drifts out of date. Only a test reads it, so only a test gets it.
    #[cfg(test)]
    pub const ALL: [&str; 13] = [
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

/// Whether this platform's command key is `⌘` rather than `Ctrl`.
///
/// The same question as [`is_primary`] asked of a *key* rather than of a keystroke, which is what a
/// label needs: it decides the glyphs and the word "Redo" is spelt with (`⇧⌘Z` or `Ctrl+Y`).
///
/// It is answered from a *parsed chord* rather than from the app, because its callers are the tooltip
/// texts — `LazyLock`s built once, with no `App` in reach. `gpui`'s parser resolves `secondary` per
/// target (`platform` on macOS, `control` elsewhere), so a parsed `secondary-…` chord is the
/// platform's own answer, and no `cfg` is needed to read it.
fn command_is_glyph() -> bool {
    cfg!(target_os = "macos")
}

/// The shortcut label used in tooltips.
///
/// The spec is the same string a binding takes, so a chord is spelled once in this program and
/// *named* wherever it is shown. An unparseable spec comes back as it was written: a label is not
/// worth a panic, and a spec that does not parse is a broken binding too — which
/// [`tests::every_chord_parses`] is there to catch.
///
/// The spec is `&'static str` because that is what `Keystroke::parse` takes since gpui-pre 0.3.10: a
/// parsed chord keeps the source it came from, so it may only borrow text that outlives it. Nothing
/// here loses anything by that — every spec in this program is a constant in [`chord`], and one built
/// at run time never reaches a tooltip.
///
/// ## Why `secondary` is taken off before the parser sees it
///
/// Since gpui-pre 0.3.10 `Keystroke::parse` refuses `secondary-…`: resolving it means being *told* which
/// platform this is, and only `parse_with_os` is told — with an `OperatingSystem` that `gpui-kit` does not
/// re-export. A tooltip has no `App` to ask either, since the texts are `LazyLock`s built once.
///
/// So `secondary` is answered here, from the target this is compiled for, and the *rest* of the chord is
/// left to `parse`. That is the same answer `gpui` gives (`platform` on macOS, `control` everywhere else,
/// see the module docs), and it is the one question this module is allowed to answer by itself: which
/// platform's command key the program is spelling. Handlers never come through here — they ask
/// [`is_primary`], which asks the app — so the two cannot drift apart.
pub fn label(spec: &'static str) -> String {
    let macos = command_is_glyph();

    // `secondary-` is a prefix of the spec rather than a real modifier name, so it comes off here and the
    // remainder is a chord `parse` understands (`alt-shift-r`, `z`, …).
    let (secondary, rest) = match spec.strip_prefix("secondary-") {
        Some(rest) => (true, rest),
        None => (false, spec),
    };

    let Ok(keystroke) = Keystroke::parse(rest) else {
        return spec.to_string();
    };

    let mut words: Vec<&str> = Vec::with_capacity(5);

    // Modifier order follows the platform convention.
    if keystroke.modifiers.control || (secondary && !macos) {
        words.push(if macos { "⌃" } else { "Ctrl" });
    }
    if keystroke.modifiers.alt {
        words.push(if macos { "⌥" } else { "Alt" });
    }
    if keystroke.modifiers.shift {
        words.push(if macos { "⇧" } else { "Shift" });
    }
    if keystroke.modifiers.platform || (secondary && macos) {
        words.push("⌘");
    }

    let key = keystroke.key.to_uppercase();

    if words.is_empty() {
        return key;
    }

    let separator = if macos { "" } else { "+" };

    format!("{}{separator}{key}", words.join(separator))
}

/// The bar's tooltips that name a chord: the words, with the chord in this platform's own spelling.
///
/// The wording lives here rather than at the call sites because the *chord* has to be written by
/// [`label`] — a tooltip is a sentence with a key in it, and only one part of that sentence may be
/// hard-coded.
///
/// Each is a `LazyLock<String>` rather than a `format!` at the call site because the bar names nine
/// chords on **every frame**: a tooltip that allocated per frame would cost more than the key it
/// describes. The first frame pays for the text, and every later frame borrows it.
pub mod tooltip {
    use std::sync::LazyLock;

    use super::{chord, command_is_glyph, label};

    /// `Undo (Ctrl+Z)`.
    pub static UNDO: LazyLock<String> = LazyLock::new(|| named("Undo", chord::UNDO));
    /// `Redo (Ctrl+Y)`, or `Redo (⇧⌘Z)` where that is the convention.
    pub static REDO: LazyLock<String> = LazyLock::new(|| named("Redo", redo()));
    /// `Turn this page counter-clockwise (Ctrl+Shift+R)`.
    pub static TURN_PAGE_CCW: LazyLock<String> =
        LazyLock::new(|| named("Turn this page counter-clockwise", chord::TURN_PAGE_CCW));
    /// `Turn this page clockwise (Ctrl+R)`.
    pub static TURN_PAGE_CW: LazyLock<String> =
        LazyLock::new(|| named("Turn this page clockwise", chord::TURN_PAGE_CW));
    /// `Turn every page counter-clockwise (Ctrl+Alt+Shift+R)`.
    pub static TURN_PAGES_CCW: LazyLock<String> =
        LazyLock::new(|| named("Turn every page counter-clockwise", chord::TURN_PAGES_CCW));
    /// `Turn every page clockwise (Ctrl+Alt+R)`.
    pub static TURN_PAGES_CW: LazyLock<String> =
        LazyLock::new(|| named("Turn every page clockwise", chord::TURN_PAGES_CW));
    /// `Bookmark this page (Ctrl+B)`.
    pub static MARK: LazyLock<String> = LazyLock::new(|| named("Bookmark this page", chord::MARK));
    /// `The bookmarked pages (Ctrl+Shift+B)`.
    pub static MARKED: LazyLock<String> =
        LazyLock::new(|| named("The bookmarked pages", chord::MARKED));
    /// `The document's own contents (Ctrl+Shift+O)`.
    pub static CONTENTS: LazyLock<String> =
        LazyLock::new(|| named("The document's own contents", chord::CONTENTS));
    /// `Show or hide the bar (Ctrl+\)`.
    pub static BAR: LazyLock<String> = LazyLock::new(|| named("Show or hide the bar", chord::BAR));

    /// The chord this platform spells redo with: `⇧⌘Z` on a Mac, `Ctrl+Y` everywhere else.
    fn redo() -> &'static str {
        if command_is_glyph() {
            chord::REDO_ALT
        } else {
            chord::REDO
        }
    }

    /// `what (chord)`.
    fn named(what: &str, spec: &'static str) -> String {
        format!("{what} ({})", label(spec))
    }
}

#[cfg(test)]
mod tests;
