//! Floating controls measure their actual positions for pen hit testing.
use super::{icon_button, tool_button, toolbar_divider, EditorLayout, Footer};
use crate::{
    app::{window_px, ControlPlace, NoteApp},
    view::Fit,
};
use gpui_kit::{
    assets::IconName,
    base::ToolbarGroup,
    component::{input::Input, label::Label, ActiveTheme as _, Sizable as _},
    *,
};

impl NoteApp {
    pub(in crate::app) fn bottom_row(
        &self,
        layout: EditorLayout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let margin = px(self.bar_margin());
        let page = self.pill_box(ControlPlace::Page, self.page_pill(cx));
        let zoom = self.pill_box(ControlPlace::Zoom, self.zoom_pill(cx));
        let row = div()
            .absolute()
            .bottom(margin)
            .left_0()
            .w_full()
            .px(margin)
            .flex()
            .items_center()
            .gap_1()
            .child(page);
        match layout.footer {
            Footer::Stacked => row.flex_col().child(zoom),
            Footer::Spread => row.justify_between().child(zoom),
            Footer::CenteredPage => row
                .justify_center()
                .child(div().absolute().right(margin).bottom_0().child(zoom)),
        }
    }

    fn pill_box(&self, place: ControlPlace, pill: impl IntoElement) -> impl IntoElement {
        div()
            .relative()
            .child(pill)
            .child(self.control_probe(place))
    }

    fn page_pill(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let foreground = cx.theme().foreground;

        let total = self.page_total().max(1);
        // Keep the probe tight to the controls so the rest of the row accepts ink.
        div().flex_none().child(
            self.pill_controls("page-navigation", "Page navigation", cx)
                // The page's *previous* sheet, on the side it goes: left of the back arrow.
                .child(icon_button(
                    "page-before",
                    IconName::BetweenVerticalStart,
                    "Add a page before this one (stays on this page)",
                    true,
                    cx,
                    |app, cx| app.add_page(true, cx),
                ))
                .child(icon_button(
                    "page-prev",
                    IconName::ChevronLeft,
                    "Previous page (Left arrow)",
                    self.page_index > 0,
                    cx,
                    |app, cx| app.previous_page(cx),
                ))
                .child(
                    Label::new(format!("{} / {total}", self.page_index + 1))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(self.type_ramp.base))
                        .text_color(foreground)
                        .whitespace_nowrap()
                        .px_1(),
                )
                .child(icon_button(
                    "page-next",
                    IconName::ChevronRight,
                    "Next page (Right arrow)",
                    self.page_index + 1 < total,
                    cx,
                    |app, cx| app.next_page(cx),
                ))
                // And the *next* sheet, on the side it goes: right of the forward arrow, which is
                // the half a hand reaches for when it is adding pages in order.
                .child(icon_button(
                    "page-after",
                    IconName::BetweenVerticalEnd,
                    "Add a page after this one",
                    true,
                    cx,
                    |app, cx| app.add_page(false, cx),
                )),
        )
    }

    fn zoom_pill(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hairline = cx.theme().border;
        let locked = self.settings.zoom_locked;
        self.pill_controls("zoom-controls", "Zoom", cx)
            .child(icon_button(
                "zoom-out",
                IconName::Minus,
                "Zoom out",
                true,
                cx,
                Self::zoom_out,
            ))
            .child(
                div()
                    .w(rems(5.))
                    .child(Input::new(&self.zoom_input).small()),
            )
            .child(icon_button(
                "zoom-in",
                IconName::Plus,
                "Zoom in",
                true,
                cx,
                Self::zoom_in,
            ))
            .child(toolbar_divider(hairline))
            .children(Fit::ALL.map(|fit| {
                let icon = match fit {
                    Fit::Width => IconName::MoveHorizontal,
                    Fit::Height => IconName::MoveVertical,
                };
                icon_button(
                    fit.button_id(),
                    icon,
                    fit.label(),
                    true,
                    cx,
                    move |app, cx| app.fit_sheet(fit, cx),
                )
            }))
            .child(toolbar_divider(hairline))
            .child(tool_button(
                "zoom-lock",
                if locked {
                    IconName::Lock
                } else {
                    IconName::LockOpen
                },
                if locked {
                    "Unlock zoom to use pinch and Fit"
                } else {
                    "Lock zoom to disable pinch and Fit"
                },
                locked,
                cx,
                move |app, cx| app.set_zoom_locked(!locked, cx),
            ))
    }

    /// Same spacing for both floating groups. The outer probe measures their pen exclusion area.
    fn pill_controls(&self, id: &'static str, label: &'static str, cx: &App) -> ToolbarGroup {
        let spacing = rems(0.25);
        ToolbarGroup::new(id)
            .label(label)
            .gap(spacing)
            .p(spacing)
            .rounded(px(window_px(self.metrics.radius_large)))
            .bg(cx.theme().title_bar)
            .border_1()
            .border_color(cx.theme().title_bar_border)
            .shadow_sm()
    }
}
