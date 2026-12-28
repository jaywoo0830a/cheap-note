//! Shared visual elements for the library, editor and document lists.
//! Colour always comes from the installed GPUI Kit theme.
use gpui_kit::{
    assets::IconName,
    base::{h_flex, v_flex},
    component::{
        button::{Button, ButtonCustomVariant},
        label::Label,
        ActiveTheme as _, Icon,
    },
    prelude::FluentBuilder as _,
    *,
};

/// Use the same Lucide glyph for a destination and for its controls.
pub(crate) mod icons {
    use gpui_kit::assets::IconName;
    pub const HOME: IconName = IconName::House;
    pub const NOTE: IconName = IconName::NotebookPen;
    pub const PDF: IconName = IconName::FileText;
    pub const SERVER: IconName = IconName::Cloud;
    pub const UPLOAD: IconName = IconName::CloudUpload;
    pub const OPEN: IconName = IconName::FolderOpen;
    pub const BOOKMARKS: IconName = IconName::BookMarked;
    pub const CONTENTS: IconName = IconName::ListTree;
}

pub(crate) fn action(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    compact: bool,
) -> Button {
    Button::new(id)
        .icon(icon)
        .h_10()
        .accessibility_label(label)
        .when(!compact, |b| b.label(label).px_4())
        .when(compact, |b| b.w_10().tooltip(label))
}

/// A selected location, toolbar tab or drawing tool has the same states.
pub(crate) fn choice(active: bool, cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .color(if active {
            theme.accent
        } else {
            theme.transparent
        })
        .foreground(if active {
            theme.primary
        } else {
            theme.foreground
        })
        .hover(if active {
            theme.secondary_active
        } else {
            theme.secondary_hover
        })
        .active(if active {
            theme.accent
        } else {
            theme.secondary_active
        })
}

// GPUI labels use the caller location to identify accessibility nodes.
#[track_caller]
pub(crate) fn heading(text: impl Into<SharedString>) -> Label {
    Label::new(text.into()).font_weight(FontWeight::SEMIBOLD)
}

#[track_caller]
pub(crate) fn caption(text: impl Into<SharedString>, cx: &App) -> Label {
    Label::new(text.into())
        .text_sm()
        .text_color(cx.theme().muted_foreground)
}

#[track_caller]
pub(crate) fn screen_title(text: &'static str, narrow: bool) -> Label {
    heading(text)
        .min_w_0()
        .truncate()
        .text_size(rems(if narrow { 1.3 } else { 1.75 }))
        .line_height(rems(2.25))
        .font_weight(FontWeight::BOLD)
}

pub(crate) fn mark(icon: IconName, color: Hsla) -> Div {
    h_flex()
        .flex_none()
        .size_10()
        .rounded_lg()
        .items_center()
        .justify_center()
        .bg(color.opacity(0.10))
        .child(Icon::new(icon).size(rems(1.4)).text_color(color))
}

pub(crate) fn local_mark(pdf: bool, gone: bool, cx: &App) -> Div {
    let theme = cx.theme();
    if gone {
        mark(IconName::FileQuestionMark, theme.danger)
    } else if pdf {
        mark(icons::PDF, theme.warning)
    } else {
        mark(icons::NOTE, theme.primary)
    }
}

pub(crate) fn empty(
    dense: bool,
    icon: IconName,
    title: &'static str,
    detail: impl Into<SharedString>,
    cx: &App,
) -> Div {
    v_flex()
        .size_full()
        .justify_center()
        .items_center()
        .gap_2()
        .px_3()
        .text_center()
        .when(!dense, |panel| panel.child(mark(icon, cx.theme().primary)))
        .child(heading(title).text_lg())
        .child(
            Label::new(detail.into())
                .max_w(rems(30.))
                .text_color(cx.theme().muted_foreground),
        )
}
