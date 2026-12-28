//! The app installs one light theme before opening its first window.
//! All UI text uses the bundled Google Sans Flex and platform glyph fallback.
//! Paper, ink and highlighter colours belong to the document and stay separate.

/// Primary action colour shared with the native canvas cursor.
pub(crate) const PRIMARY_RGB: u32 = 0x21_5B_BF;

mod palette;
use palette::palette;
use std::borrow::Cow;
use std::rc::Rc;

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;

/// The family every string in the interface is drawn in.
///
/// The name is the font's own, taken from its `name` table, and a test pins the bundled file to it:
/// a font whose family is spelled differently is a font the text system never finds.
pub const FONT_FAMILY: &str = "Google Sans Flex";

/// The bundled font.
///
/// Google Sans Flex, the upstream variable font (`GRAD, ROND, opsz, slnt, wdth, wght`), as fetched
/// from `google/fonts`. Borrowed for the life of the process rather than copied: the bytes live in
/// the binary's read-only data, and the text system keeps them.
pub const FONT: &[u8] = include_bytes!("../assets/fonts/GoogleSansFlex.ttf");

/// Installs the font and the palette, once, before the window opens.
///
/// Before, and not after: the font has to be registered before anything is laid out, or the first
/// frames are shaped with the fallback and every text run is measured twice. GPUI Kit's own
/// initialization runs first — it creates the theme this writes into.
pub fn install(cx: &mut App) {
    let installed = add_font(cx);

    // `Theme::change` is what projects a config onto the layers that read it — the components' state
    // colours, the Base layer's scrollbar and resize handles — and refreshes the windows, so the
    // config is applied by *changing the mode* rather than by writing fields. The first call makes
    // sure the global exists (GPUI Kit's `init` already did, and a second is harmless); the
    // assignment in between is the palette; the last call is what applies it.
    Theme::change(ThemeMode::Light, None, cx);
    Theme::global_mut(cx).light_theme = Rc::new(palette());
    Theme::change(ThemeMode::Light, None, cx);

    // The scrollbar is always shown, not auto-hidden. macOS (and any system set to overlay
    // scrollbars) makes the default fade a scrollbar out a couple of seconds after the last scroll —
    // which on a trackpad means a list you can scroll has no visible sign that it scrolls until you
    // touch it. The home screen's list of notes is exactly such a list, so the app asks for the
    // persistent style instead. The base scrollbar still hides itself when the content fits (see its
    // own render: it draws nothing when the scroll area is not larger than the viewport), so a short
    // list or an empty one shows no bar at all — only a list that can scroll shows one.
    Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);

    if !installed {
        // Said out loud rather than swallowed: the palette names this family unconditionally, so a
        // font that did not register means every string in the window is in the fallback font.
        eprintln!(
            "cheap-note: {FONT_FAMILY:?} did not register; text falls back to the system font"
        );
    }
}

/// Sets the base font size, which GPUI Kit also uses as the window's rem size.
///
/// One number is enough for the rem-based part of the interface: `text_sm`, `text_lg`, icons and
/// the component library's own padding are all rem multiples, and the library's root copies the
/// theme's font size into the window on the next prepare. The few sizes that are written in pixels
/// read [`crate::design::TypeRamp`]'s roles instead.
///
/// `Theme::update` is the write path that refreshes every window; a direct field write would leave
/// the already-laid-out frames on the old rem size.
pub fn set_base_size(size: f32, cx: &mut App) {
    Theme::update(cx, |theme| theme.font_size = px(size));
}

/// Registers the bundled font and reports whether the family is now one the text system knows.
///
/// The question is asked of `all_font_names` rather than assumed from the call succeeding: the
/// loader accepting bytes and the shaper finding a family in them are two different facts.
fn add_font(cx: &mut App) -> bool {
    if let Err(error) = cx.text_system().add_fonts(vec![Cow::Borrowed(FONT)]) {
        eprintln!("cheap-note: could not register the bundled font: {error}");
        return false;
    }

    cx.text_system()
        .all_font_names()
        .iter()
        .any(|name| name == FONT_FAMILY)
}

#[cfg(test)]
mod tests;
