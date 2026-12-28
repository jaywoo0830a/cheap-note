//! Local notes, server notes and in-document lists use the same navigation shell. All breakpoints are
//! measured in rems, so larger interface text also gets the compact layout.
use super::NoteApp;
use crate::home::Filter;
use crate::ui::{choice, icons, screen_title};
use gpui_kit::{
    assets::IconName,
    base::{h_flex, v_flex, Selectable as _},
    component::{
        button::{Button, ButtonVariants as _},
        label::Label,
        ActiveTheme as _, Icon,
    },
    prelude::FluentBuilder as _,
    *,
};

use std::sync::{Arc, LazyLock};

const SIDE: f32 = 16.;

// Keep a single small image for all library screens, even when the list redraws.
static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../assets/app-icon.png").to_vec(),
    ))
});

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub sidebar: bool,
    pub short: bool,
    pub dense: bool,
    pub width: f32,
    pub inset: Rems,
}

impl Layout {
    pub fn new(window: &Window) -> Self {
        let size = window.viewport_size();
        let unit = f32::from(window.rem_size());
        Self::at(f32::from(size.width) / unit, f32::from(size.height) / unit)
    }

    fn at(width: f32, height: f32) -> Self {
        let sidebar = width >= 62. && height >= 34.;
        let body = width - if sidebar { SIDE } else { 0. };
        let margin = if body < 32. {
            0.75
        } else if sidebar {
            2.
        } else {
            1.25
        };
        Self {
            sidebar,
            short: height < 32.,
            dense: height < 25.,
            width: body - 2. * margin,
            inset: rems(margin),
        }
    }

    pub fn header(self, text: &'static str) -> Div {
        h_flex()
            .w_full()
            .flex_none()
            .gap_2()
            .items_center()
            .pt(if self.short { rems(0.5) } else { self.inset })
            .pb(if self.short { rems(0.5) } else { rems(1.25) })
            .child(screen_title(text, self.width < 32.).flex_1())
    }
}

/// A count always includes every selected note, even if the current
/// search or filter hides some of them.
pub(crate) fn selection_count(total: usize, matching: usize, layout: Layout, cx: &App) -> Div {
    let hidden = total.saturating_sub(matching);
    let count = Label::new(format!("{total} selected"))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().primary)
        .truncate();
    let row = if layout.width < 38. {
        v_flex()
    } else {
        h_flex().items_center().gap_2()
    };
    row.min_w_0().flex_1().child(count).when(hidden > 0, |row| {
        row.child(
            Label::new(format!("{hidden} hidden"))
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .truncate(),
        )
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Home(Filter),
    Server,
    Upload,
    Editor,
    Bookmarks,
    Contents,
}

impl NoteApp {
    fn navigate(&mut self, to: Place, window: &mut Window, cx: &mut Context<Self>) {
        match to {
            Place::Editor if self.marks.is_open() => self.hide_marks(cx),
            Place::Editor => self.hide_outline(cx),
            Place::Bookmarks => self.show_marks(cx),
            Place::Contents => self.show_outline(cx),
            Place::Home(filter) => {
                if self.cloud.open {
                    self.local_notes(window, cx);
                }
                self.home.filter_by(filter, window, cx);
            }
            Place::Server | Place::Upload => self.browse_server(to == Place::Upload, window, cx),
        }
    }

    fn navigation(&self, layout: Layout, cx: &mut Context<Self>) -> AnyElement {
        let in_note = !self.home_is_open();
        let here = if in_note {
            if self.marks.is_open() {
                Place::Bookmarks
            } else {
                Place::Contents
            }
        } else {
            match self.cloud.browser() {
                None => Place::Home(self.home.filter(cx)),
                Some(true) => Place::Upload,
                Some(false) => Place::Server,
            }
        };
        let sidebar = layout.sidebar;
        let icons_only = !sidebar && layout.width < 44.;
        let item = |to: Place, icon: IconName, label: &'static str, count: Option<usize>| {
            let active = to == here;
            let color = if active {
                cx.theme().primary
            } else {
                cx.theme().foreground
            };
            Button::new(label)
                .custom(choice(active, cx))
                .selected(active)
                .aria_selected(active)
                .accessibility_label(label)
                .when(sidebar, |b| b.w_full().h_11().px_3())
                .when(!sidebar, |b| b.h_9())
                .when(icons_only, |b| b.w_9().px_0().tooltip(label))
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .when(sidebar, |r| r.w_full())
                        .child(Icon::new(icon).size(rems(1.25)).text_color(color))
                        .when(!icons_only, |r| {
                            r.child(
                                div()
                                    .text_base()
                                    .when(sidebar, |d| d.flex_1())
                                    .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                                    .child(label),
                            )
                        })
                        .when_some(count.filter(|_| sidebar), |r, n| {
                            r.child(
                                div()
                                    .text_sm()
                                    .text_color(if active {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(n.to_string()),
                            )
                        }),
                )
                .on_click(cx.listener(move |app, _, window, cx| app.navigate(to, window, cx)))
        };
        let section = |label: &'static str| {
            Label::new(label)
                .id(label)
                .pl_3()
                .pb_1()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
        };
        let mut nav = if sidebar {
            v_flex()
                .w(rems(SIDE))
                .h_full()
                .px_4()
                .pt(rems(2.))
                .pb_4()
                .gap_1()
                .border_r_1()
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .px_2()
                        .mb_8()
                        .child(img(Arc::clone(&APP_ICON)).size_11().flex_none())
                        .child(
                            Label::new("cheap-note")
                                .text_size(rems(1.35))
                                .line_height(rems(2.))
                                .text_color(cx.theme().foreground)
                                .font_weight(FontWeight::BOLD),
                        ),
                )
                .child(section(if in_note {
                    "This note"
                } else {
                    "This computer"
                }))
        } else {
            h_flex()
                .w_full()
                .items_center()
                .py_1()
                .px_2()
                .gap_1()
                .border_b_1()
        };
        nav = nav
            .flex_none()
            .bg(cx.theme().sidebar)
            .border_color(cx.theme().border);
        if in_note {
            return nav
                .child(item(
                    Place::Editor,
                    IconName::ArrowLeft,
                    "Back to note",
                    None,
                ))
                .child(item(
                    Place::Bookmarks,
                    icons::BOOKMARKS,
                    "Bookmarks",
                    Some(self.bookmarks.len()),
                ))
                .when(self.pdf.has_outline() || self.outline.is_open(), |bar| {
                    bar.child(item(Place::Contents, icons::CONTENTS, "Contents", None))
                })
                .into_any_element();
        }

        let local = self.home.entries();
        let pdfs = local.iter().filter(|e| e.document.is_some()).count();
        nav = nav
            .child(item(
                Place::Home(Filter::All),
                icons::HOME,
                "Home",
                Some(local.len()),
            ))
            .child(item(
                Place::Home(Filter::Notebooks),
                IconName::Notebook,
                "Notebooks",
                Some(local.len() - pdfs),
            ))
            .child(item(
                Place::Home(Filter::Pdfs),
                icons::PDF,
                "PDFs",
                Some(pdfs),
            ))
            .when(sidebar, |bar| bar.child(section("Server").mt_6()))
            .when(!sidebar, |bar| {
                bar.child(div().w(px(1.)).h_5().mx_1().bg(cx.theme().border))
            })
            .child(item(
                Place::Server,
                icons::SERVER,
                "Server notes",
                self.cloud.file_count(),
            ))
            .child(item(Place::Upload, icons::UPLOAD, "Upload", None))
            .child(div().flex_1());
        if let Some(account) = self.server_account(sidebar, cx) {
            nav = nav.child(account);
        }
        nav.into_any_element()
    }

    pub(super) fn library_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = Layout::new(window);
        let body = if !self.home_is_open() && self.marks.is_open() {
            self.marks.settle(window, cx);
            self.marks
                .view(self.display_title(), &self.message, layout, cx)
        } else if !self.home_is_open() && self.outline.is_open() {
            self.outline.settle(window, cx);
            self.outline
                .view(self.display_title(), &self.message, layout, cx)
        } else if self.cloud.open {
            self.cloud.restore_focus(window, cx);
            self.cloud_view(layout, cx)
        } else {
            self.home.settle(window, cx);
            let progress = self.background_transfer(layout, cx);
            let message = if progress.is_some() {
                ""
            } else {
                &self.message
            };
            v_flex()
                .size_full()
                .children(progress)
                .child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .child(self.home.view(message, layout, cx)),
                )
                .into_any_element()
        };
        let main = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .when(layout.sidebar, |this| this.h_full())
            .when(!layout.sidebar, |this| this.w_full())
            .items_center()
            .child(
                v_flex()
                    .size_full()
                    .max_w(rems(104.))
                    .px(layout.inset)
                    .child(body),
            );
        let shell = if layout.sidebar { h_flex() } else { v_flex() };
        shell
            .size_full()
            .bg(cx.theme().title_bar)
            .text_color(cx.theme().foreground)
            .child(self.navigation(layout, cx))
            .child(main)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Layout;
    use crate::design::{ScaleStep, TypeRamp};

    #[test]
    fn small_windows_leave_room_for_notes_at_every_scale() {
        for step in ScaleStep::ALL {
            let unit = TypeRamp::at(step).base;
            let layout = Layout::at(560. / unit, 488. / unit);
            assert!(!layout.sidebar);
            assert!(layout.width >= 20.);
        }
        assert!(Layout::at(560. / 26., 488. / 26.).dense);
    }

    #[test]
    fn navigation_requires_both_height_and_width() {
        assert!(Layout::at(80., 48.).sidebar);
        assert!(!Layout::at(80., 28.).sidebar);
        assert!(!Layout::at(48., 80.).sidebar);
        for w in 62..=120 {
            let layout = Layout::at(w as f32, 40.);
            assert!(layout.sidebar && layout.width >= 42.);
        }
    }
}
