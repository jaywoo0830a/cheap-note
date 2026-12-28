//! One source of colour values for native GPUI Kit controls and custom views.
//! Use the corresponding ActiveTheme field in the view.

use super::FONT_FAMILY;
use crate::design::{TypeRamp, RADIUS_LARGE, RADIUS_MEDIUM};
use gpui_kit::component::theme::{ThemeConfig, ThemeMode};

pub(super) fn palette() -> ThemeConfig {
    let mut theme = ThemeConfig::default();
    theme.name = "cheap-note".into();
    theme.mode = ThemeMode::Light;
    theme.font_family = Some(FONT_FAMILY.into());
    theme.font_size = Some(TypeRamp::SHIPPED.base);
    theme.radius = Some(RADIUS_MEDIUM.get() as usize);
    theme.radius_lg = Some(RADIUS_LARGE.get() as usize);
    theme.shadow = Some(true);

    // ThemeConfig is non-exhaustive. Group fields by role while retaining
    // compile-time checks for every GPUI Kit field.
    let c = &mut theme.colors;
    macro_rules! roles {
        ($hex:expr => $($field:ident),+ $(,)?) => {
            $(c.$field = Some($hex.into());)+
        };
    }

    // Paper and navigation
    roles!("#EDF2F8" => background);
    roles!("#FFFFFF" =>
        title_bar, list, popover, button, secondary, tab_active, status_bar, primary_foreground,
        button_primary_foreground, danger_foreground, button_danger_foreground, switch_thumb,
        slider_thumb, button_secondary,
    );
    roles!("#F4F7FB" => sidebar, group_box, tab_bar, muted);
    roles!("#E0E7F0" => border, title_bar_border, sidebar_border, status_bar_border);
    roles!("#CED9E7" => input, switch, slider_bar);
    roles!("#18263C" =>
        foreground, sidebar_foreground, button_foreground, secondary_foreground,
        button_secondary_foreground, group_box_foreground, tab_active_foreground,
        popover_foreground,
    );
    roles!("#586980" => muted_foreground, tab_foreground, group_box_title_foreground);
    roles!("#18263C52" => overlay);

    // Interactive states
    roles!(format!("#{:06X}", super::PRIMARY_RGB) =>
        primary, button_primary, accent_foreground, sidebar_accent_foreground, sidebar_primary,
        ring, caret, info, list_highlight_foreground,
    );
    roles!("#1B4FA9" => primary_hover, button_primary_hover);
    roles!("#163E87" => primary_active, button_primary_active);
    roles!("#E3EEFF" => accent, sidebar_accent, list_active, button_active);
    roles!("#ECF1F8" => list_hover, secondary_hover, button_secondary_hover, button_hover);
    roles!("#D6E6FC" => secondary_active, button_secondary_active);
    roles!(format!("#{:06X}30", super::PRIMARY_RGB) => selection);
    roles!("#00000000" => scrollbar, tab, list_active_border);
    roles!("#58698040" => scrollbar_thumb);
    roles!("#58698070" => scrollbar_thumb_hover);

    // Feedback and document type
    roles!("#10705A" => success);
    roles!("#B3492E" => warning);
    roles!("#B13129" => danger, button_danger);
    roles!("#982920" => danger_hover, button_danger_hover);
    roles!("#80211B" => danger_active, button_danger_active);

    theme
}
