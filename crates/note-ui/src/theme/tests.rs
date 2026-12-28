use super::{palette, FONT, FONT_FAMILY};
use crate::design::TypeRamp;
use gpui_kit::component::theme::ThemeMode;

#[test]
fn standard_controls_and_custom_views_share_the_brand() {
    let theme = palette();
    assert_eq!(theme.name.as_ref(), "cheap-note");
    assert!(matches!(theme.mode, ThemeMode::Light));
    assert_eq!(theme.font_family.as_deref(), Some(FONT_FAMILY));
    assert_eq!(theme.font_size, Some(TypeRamp::default().base));
    assert_eq!(theme.radius, Some(8));
    assert_eq!(theme.radius_lg, Some(16));
    let c = theme.colors;
    assert_eq!(c.primary.as_deref(), Some("#215BBF"));
    assert_eq!(c.ring, c.primary);
    assert_eq!(c.caret, c.primary);
    assert_eq!(c.button_primary, c.primary);
    assert_eq!(c.accent_foreground, c.primary);
    assert_eq!(c.sidebar_accent, c.accent);
    assert_eq!(c.list_active, c.accent);
    assert_eq!(c.button_active, c.accent);
    assert_eq!(c.button_primary_hover, c.primary_hover);
    assert_eq!(c.button_danger, c.danger);
    assert_eq!(c.title_bar_border, c.border);
    assert_eq!(c.sidebar_border, c.border);
    assert_eq!(c.title_bar, c.list);
    assert_eq!(c.list, c.popover);
    assert_eq!(c.foreground, c.button_foreground);
    assert_eq!(c.button_foreground, c.popover_foreground);
}

#[test]
fn small_type_has_contrast_on_its_actual_surfaces() {
    let c = palette().colors;
    // Convert sRGB channels to linear light before computing the contrast.
    fn luminance(hex: &str) -> f32 {
        let channel = |start| {
            let s = u8::from_str_radix(&hex[start..start + 2], 16).unwrap() as f32 / 255.;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    }
    for (text, surface) in [
        (&c.foreground, &c.title_bar),
        (&c.muted_foreground, &c.background),
        (&c.muted_foreground, &c.sidebar),
        (&c.muted_foreground, &c.accent),
        (&c.primary, &c.accent),
        (&c.primary_foreground, &c.primary),
        (&c.danger_foreground, &c.danger),
        (&c.warning, &c.title_bar),
        (&c.success, &c.title_bar),
    ] {
        let a = luminance(text.as_deref().unwrap());
        let b = luminance(surface.as_deref().unwrap());
        let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(
            contrast >= 4.5,
            "{text:?} on {surface:?} only reaches {contrast:.2}"
        );
    }
}

/// The bundled file is the font the palette names.
///
/// A TrueType file's `name` table stores its family in UTF-16, big endian, so the family name
/// appears in the bytes exactly as encoded here. A crude check, and enough: it fails if the
/// wrong file is committed, if the file is not a font at all, and if [`FONT_FAMILY`] drifts away
/// from the family the file actually carries — the three ways this can be wrong, none of which
/// a compiler can see.
#[test]
fn the_bundled_font_is_the_family_the_palette_names() {
    assert_eq!(
        &FONT[..4],
        &[0x00, 0x01, 0x00, 0x00],
        "a TrueType outline file begins with version 1.0"
    );

    let family: Vec<u8> = FONT_FAMILY
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();

    assert!(
        FONT.windows(family.len()).any(|window| window == family),
        "{FONT_FAMILY:?} is not a family in the bundled font"
    );
}
