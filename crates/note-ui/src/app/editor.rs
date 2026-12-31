//! Editor chrome. The measured toolbar and footer bounds are also the pen's
//! exclusion zones. Keep the probes on the actual surfaces at every size.

use super::{
    palette_colours, swatch_button, tool_face, window_px, Confirmation, ControlPlace, NoteApp,
    SizeControl, SwatchGeometry, PALETTE_TOOLS, STATUS_PILL_WIDTH,
};
use crate::{
    canvas::{CanvasStyle, PAPER_COLORS},
    ink::Tool,
    ui::{caption, choice, heading, icons, mark},
};
use gpui_kit::{
    assets::IconName,
    base::{h_flex, v_flex, Disableable as _, Selectable as _, ToolbarGroup},
    component::{
        button::{Button, ButtonVariants as _},
        input::Input,
        scroll::ScrollableElement as _,
        select::{Select, SelectState},
        separator::Separator,
        switch::Switch,
        tooltip::Tooltip,
        ActiveTheme as _, Icon, Sizable as _,
    },
    prelude::FluentBuilder as _,
    *,
};

mod footer;
mod paper;
mod tablet;
mod tool_size;
pub(super) use paper::PaperEditor;
pub(super) use tool_size::SizePicker;

/// Temporary view state, independent of note settings and the current tool.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    #[default]
    Ink,
    Page,
    View,
}

impl Panel {
    const ALL: [Self; 3] = [Self::Ink, Self::Page, Self::View];

    fn name(self) -> &'static str {
        match self {
            Self::Ink => "Ink",
            Self::Page => "Page",
            Self::View => "View",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Ink => IconName::Palette,
            Self::Page => IconName::File,
            Self::View => IconName::SlidersHorizontal,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer {
    Stacked,
    Spread,
    CenteredPage,
}

#[derive(Clone, Copy)]
pub(super) struct EditorLayout {
    split_tools: bool,
    compact: bool,
    narrow: bool,
    footer: Footer,
    short: bool,
}

impl EditorLayout {
    pub(super) fn new(window: &Window) -> Self {
        let size = window.viewport_size();
        let unit = f32::from(window.rem_size());
        Self::at(f32::from(size.width) / unit, f32::from(size.height) / unit)
    }

    fn at(width: f32, height: f32) -> Self {
        Self {
            split_tools: width < 57.,
            compact: width < 72.,
            narrow: width < 33.,
            // The zoom controls need about 18 rem. Allow room for long page
            // numbers and both margins before centering the page group.
            footer: if width < 39. {
                Footer::Stacked
            } else if width < 61. {
                Footer::Spread
            } else {
                Footer::CenteredPage
            },
            short: height < 26.,
        }
    }
}

impl NoteApp {
    pub(super) fn top_bar(&self, layout: EditorLayout, cx: &mut Context<Self>) -> impl IntoElement {
        let margin = px(self.bar_margin());
        let tools = self.drawing_tools(cx);
        let mut header = h_flex()
            .w_full()
            .items_center()
            .gap_1()
            .child(self.library_button(cx))
            .child(self.title_chip(layout, cx));
        let theme = cx.theme();
        let mut bar = v_flex()
            .relative()
            .w_full()
            .px_2()
            .pt_2()
            .pb_1()
            .gap_2()
            .rounded(px(window_px(self.metrics.radius_large)))
            .bg(theme.title_bar)
            .border_1()
            .border_color(theme.border)
            .shadow_sm();
        if layout.split_tools {
            bar = bar
                .child(header.child(self.note_actions(layout, cx)))
                .child(h_flex().w_full().justify_center().child(tools));
        } else {
            header = header.child(tools).child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .justify_end()
                    .child(self.note_actions(layout, cx)),
            );
            bar = bar.child(header);
        }
        div()
            .absolute()
            .top(margin)
            .left_0()
            .w_full()
            .px(margin)
            .child(
                bar.child(self.options_row(layout, cx))
                    .when(
                        self.panel == Panel::Page
                            && self.settings.canvas_style != CanvasStyle::Plain,
                        |bar| bar.child(self.rule_options(cx)),
                    )
                    .when(self.panel == Panel::View, |bar| {
                        bar.child(self.tablet_options(cx))
                    })
                    .when(
                        self.settings.show_status && self.panel == Panel::View,
                        |bar| bar.child(self.status_details(layout, cx)),
                    )
                    .child(self.control_probe(ControlPlace::Toolbar)),
            )
    }

    fn library_button(&self, cx: &mut Context<Self>) -> Button {
        let (icon, label) = if self.cloud.editor.is_some() {
            (icons::SERVER, "Back to server library (Esc)")
        } else {
            (icons::HOME, "Home (Esc)")
        };
        icon_button("home", icon, label, true, cx, Self::show_home)
            .custom(choice(true, cx))
            .bg(cx.theme().accent)
    }

    fn title_chip(&self, layout: EditorLayout, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.display_title().to_owned();
        let mut hint = format!("{title}  ·  Double-click to rename");
        if self.settings.show_status && !self.message.is_empty() {
            hint.push('\n');
            hint.push_str(&self.message);
        }
        h_flex()
            .id("note-title")
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_center()
            .px_1()
            .when(!layout.narrow, |row| {
                row.child(
                    Icon::new(if self.pdf.is_loaded() {
                        icons::PDF
                    } else {
                        icons::NOTE
                    })
                    .size(rems(1.3))
                    .text_color(if self.pdf.is_loaded() {
                        cx.theme().warning
                    } else {
                        cx.theme().primary
                    }),
                )
            })
            .map(|row| {
                if self.naming.is_some() {
                    row.child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .max_w(rems(20.))
                            .child(Input::new(&self.name_input).small()),
                    )
                } else {
                    row.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    heading(title)
                                        .line_height(rems(1.35))
                                        .text_size(px(self.type_ramp.title))
                                        .truncate(),
                                )
                                .when(self.settings.show_status, |column| {
                                    column.child(
                                        caption(self.status_summary(), cx)
                                            .text_size(px(self.type_ramp.caption))
                                            .line_height(rems(1.1))
                                            .truncate(),
                                    )
                                }),
                        )
                        .on_click(cx.listener(|app, event: &ClickEvent, _, cx| {
                            if event.click_count() >= 2 {
                                app.ask_note_name(cx);
                            }
                        }))
                }
            })
    }

    fn drawing_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tools = ToolbarGroup::new("drawing-tools")
            .label("Drawing tools")
            .gap_0p5();
        for tool in PALETTE_TOOLS {
            let face = tool_face(tool);
            tools = tools.child(tool_button(
                face.toolbar_id,
                face.icon,
                face.label,
                self.ink.mode() == tool,
                cx,
                move |app, cx| app.set_tool(tool, cx),
            ));
        }
        h_flex()
            .items_center()
            .flex_none()
            .gap_0p5()
            .child(tools)
            .child(toolbar_divider(cx.theme().border))
            .child(icon_button(
                "undo",
                IconName::Undo2,
                self.shortcuts.undo.clone(),
                self.ink.can_undo(),
                cx,
                Self::undo,
            ))
            .child(icon_button(
                "redo",
                IconName::Redo2,
                self.shortcuts.redo.clone(),
                self.ink.can_redo(),
                cx,
                Self::redo,
            ))
            .when(self.ink.has_selection(), |row| {
                row.child(icon_button(
                    "selection-delete",
                    IconName::Scissors,
                    "Delete selected ink (Delete)",
                    true,
                    cx,
                    Self::delete_selection,
                ))
            })
            .child(icon_button(
                "clear",
                IconName::Trash,
                "Clear ink on this page",
                !self.ink.is_blank(),
                cx,
                |app, cx| app.ask(Confirmation::ClearInk, cx),
            ))
    }

    fn note_actions(&self, layout: EditorLayout, cx: &mut Context<Self>) -> impl IntoElement {
        let marked = self.bookmarks.contains(self.page_index);
        let linked = self.cloud.editor.is_some();
        ToolbarGroup::new("note-actions")
            .label("Note actions")
            .gap_0p5()
            .flex_none()
            .child(tool_button(
                "page-mark",
                if marked {
                    IconName::BookmarkCheck
                } else {
                    IconName::Bookmark
                },
                self.shortcuts.mark.clone(),
                marked,
                cx,
                Self::toggle_bookmark,
            ))
            .child(icon_button(
                "page-marks",
                icons::BOOKMARKS,
                self.shortcuts.marked.clone(),
                true,
                cx,
                Self::show_marks,
            ))
            .when(!layout.narrow || self.pdf.has_outline(), |g| {
                g.child(icon_button(
                    "page-contents",
                    icons::CONTENTS,
                    self.shortcuts.contents.clone(),
                    self.pdf.has_outline(),
                    cx,
                    Self::show_outline,
                ))
            })
            .when(!layout.narrow, |g| {
                g.child(toolbar_divider(cx.theme().border))
            })
            .child(icon_button(
                "open-note",
                icons::OPEN,
                "Open file",
                true,
                cx,
                Self::prompt_for_pdf,
            ))
            .when(linked, |g| {
                g.child(self.server_save_button(layout.compact, cx))
            })
            .child(icon_button(
                "show-bar",
                IconName::PanelTopClose,
                self.shortcuts.bar.clone(),
                true,
                cx,
                |app, cx| app.set_toolbar_shown(false, cx),
            ))
    }

    fn options_row(&self, layout: EditorLayout, cx: &mut Context<Self>) -> impl IntoElement {
        let scrollbar_space = px(8.);
        let tabs = h_flex()
            .flex_none()
            .items_center()
            .gap_1()
            .children(Panel::ALL.map(|panel| {
                let active = self.panel == panel;
                Button::new(panel.name())
                    .custom(choice(active, cx))
                    .selected(active)
                    .aria_selected(active)
                    .accessibility_label(panel.name())
                    .h_8()
                    .when(!layout.compact, |b| b.icon(panel.icon()))
                    .when(!layout.narrow, |b| b.label(panel.name()).px_2())
                    .when(layout.narrow, |b| {
                        b.icon(panel.icon()).w_8().px_0().tooltip(panel.name())
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.panel = panel;
                        cx.notify();
                    }))
            }));
        let controls = match self.panel {
            Panel::Ink => self.ink_options(cx),
            Panel::Page => self.page_options(cx),
            Panel::View => self.view_options(cx),
        };
        // Only the options scroll. Tabs and the drawing tools stay reachable
        // even at the minimum window size. A wheel here must not pan the page.
        h_flex()
            .id("editor-options")
            .w_full()
            .items_center()
            .gap_1()
            .pt_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(tabs.mb(scrollbar_space))
            .child(
                div()
                    .mb(scrollbar_space)
                    .child(toolbar_divider(cx.theme().border)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(2.25 * self.type_ramp.base + 4.) + scrollbar_space)
                    .child(
                        controls
                            .w_full()
                            .h_full()
                            // Leave room for the overlay scrollbar at every scale.
                            .pb(scrollbar_space)
                            .items_center()
                            .gap_2()
                            .overflow_x_scrollbar()
                            .id(("editor-panel", self.panel as usize)),
                    ),
            )
    }

    fn ink_options(&self, cx: &mut Context<Self>) -> Div {
        let tool = self.ink.mode();
        let selected = if tool == Tool::Highlighter {
            self.settings.highlighter_color
        } else {
            self.settings.ink_color
        };
        let mut options = h_flex();
        if let Some(control) = SizeControl::of(tool) {
            options = options
                .child(self.tool_size_control(control, cx))
                .child(toolbar_divider(cx.theme().border));
        }
        if tool == Tool::Pen {
            options = options
                .child(setting_switch(
                    "ballpoint",
                    "Ballpoint",
                    self.settings.ballpoint,
                    cx,
                    Self::set_ballpoint,
                ))
                .when(!self.settings.ballpoint, |row| {
                    row.child(setting_switch(
                        "pressure-fades",
                        "Soft ink",
                        self.settings.pressure_fades,
                        cx,
                        Self::set_pressure_fades,
                    ))
                })
                .child(setting_switch(
                    "sync-tip",
                    "Tip sync",
                    self.settings.sync_tip,
                    cx,
                    Self::set_sync_tip,
                ))
                .child(self.chooser(
                    "chooser-prediction",
                    "Predict",
                    "Predictive ink",
                    &self.prediction_select,
                    rems(5.5),
                    cx,
                ))
                .child(toolbar_divider(cx.theme().border));
        }
        options.child(self.colors(
            palette_colours(tool),
            Some(selected),
            true,
            cx,
            Self::choose_ink_color,
        ))
    }

    fn page_options(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .child(self.page_controls(cx))
            .child(toolbar_divider(cx.theme().border))
            .child(self.chooser(
                "chooser-sheet",
                "Sheet",
                "Sheet size",
                &self.sheet_select,
                rems(6.5),
                cx,
            ))
            .child(self.chooser(
                "chooser-rule",
                "Style",
                "Sheet style",
                &self.rule_select,
                rems(7.),
                cx,
            ))
            .child(toolbar_divider(cx.theme().border))
            .child(control_label(
                if self.is_pdf_sheet() {
                    "Blank pages only"
                } else {
                    "Paper"
                },
                cx,
            ))
            .child(self.colors(
                &PAPER_COLORS,
                Some(self.settings.page_color),
                false,
                cx,
                Self::set_paper_color,
            ))
            .child(self.paper_color_control(cx))
    }

    fn view_options(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .child(self.chooser(
                "chooser-scale",
                "Scale",
                "Interface scale",
                &self.scale_select,
                rems(6.),
                cx,
            ))
            .child(setting_switch(
                "show-status",
                "Status",
                self.settings.show_status,
                cx,
                Self::set_status_shown,
            ))
            .child(setting_switch(
                "pen-jitter",
                "Steady gestures",
                self.settings.pen_jitter,
                cx,
                Self::set_pen_jitter,
            ))
            .when(self.pdf.is_loaded(), |row| {
                row.child(toolbar_divider(cx.theme().border))
                    .child(self.chooser(
                        "chooser-pdf-quality",
                        "PDF Quality",
                        "PDF Quality",
                        &self.pdf_quality_select,
                        rems(9.5),
                        cx,
                    ))
                    .when(self.pdf_limits().mode != self.settings.memory_mode, |row| {
                        row.child(control_label("Temporarily reduced", cx))
                    })
                    .child(setting_switch(
                        "gray-pages",
                        "Grayscale PDF",
                        self.settings.grayscale_pages,
                        cx,
                        Self::set_pdf_grayscale,
                    ))
            })
            .child(toolbar_divider(cx.theme().border))
            .child(self.chooser(
                "chooser-frames",
                "FPS limit",
                "Frame limit",
                &self.frame_select,
                rems(7.5),
                cx,
            ))
            .child(setting_switch(
                "vsync",
                "V-Sync",
                self.settings.vsync,
                cx,
                Self::set_vsync,
            ))
    }

    fn colors(
        &self,
        colors: &'static [crate::canvas::Swatch],
        selected: Option<u32>,
        circle: bool,
        cx: &mut Context<Self>,
        apply: fn(&mut Self, u32, &mut Context<Self>),
    ) -> Div {
        let geometry = SwatchGeometry::at(self.metrics.scale);
        let ring = cx.theme().primary;
        let mut row = h_flex().flex_none().items_center().gap_1();
        for swatch in colors {
            row = row.child(swatch_button(
                swatch,
                Some(swatch.color) == selected,
                ring,
                circle,
                geometry,
                cx,
                apply,
            ));
        }
        row
    }

    // Reserve the width of the longest option to keep neighbours still when the value changes.
    fn chooser(
        &self,
        id: &'static str,
        title: &'static str,
        label: &'static str,
        state: &Entity<SelectState<Vec<String>>>,
        width: Rems,
        cx: &App,
    ) -> Div {
        h_flex()
            .items_center()
            .flex_none()
            .gap_2()
            .child(control_label(title, cx))
            .child(
                div()
                    .w(width)
                    .child(Select::new(state).id(id).accessibility_label(label).small()),
            )
    }

    fn page_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        ToolbarGroup::new("page-actions")
            .label("Page actions")
            .gap_1()
            .flex_none()
            .child(icon_button(
                "page-turn-ccw",
                IconName::RotateCcw,
                self.shortcuts.turn_page_ccw.clone(),
                true,
                cx,
                |app, cx| app.turn_page(-1, cx),
            ))
            .child(icon_button(
                "page-turn-cw",
                IconName::RotateCw,
                self.shortcuts.turn_page_cw.clone(),
                true,
                cx,
                |app, cx| app.turn_page(1, cx),
            ))
            .child(toolbar_divider(cx.theme().border))
            .child(icon_button(
                "pages-turn-ccw",
                IconName::RotateCcwSquare,
                self.shortcuts.turn_pages_ccw.clone(),
                true,
                cx,
                |app, cx| app.turn_every_page(-1, cx),
            ))
            .child(icon_button(
                "pages-turn-cw",
                IconName::RotateCwSquare,
                self.shortcuts.turn_pages_cw.clone(),
                true,
                cx,
                |app, cx| app.turn_every_page(1, cx),
            ))
            .child(toolbar_divider(cx.theme().border))
            .child(icon_button(
                "page-delete",
                IconName::FileX,
                "Delete this page",
                self.page_total() > 1,
                cx,
                |app, cx| app.ask(Confirmation::DeletePage, cx),
            ))
    }

    pub(super) fn confirm_box(
        &self,
        what: Confirmation,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let words = what.words();
        let icon = match what {
            Confirmation::ClearInk => IconName::Trash,
            Confirmation::DeletePage => IconName::FileX,
        };
        let keep = Button::new("confirm-keep")
            .label(words.refuse)
            .h_10()
            .on_click(cx.listener(|app, _, _, cx| app.answer(false, cx)));
        let agree = Button::new("confirm-agree")
            .label(words.agree)
            .h_10()
            .danger()
            .on_click(cx.listener(|app, _, _, cx| app.answer(true, cx)));

        div()
            .id("confirm-backdrop")
            .absolute()
            .inset_0()
            .bg(theme.overlay)
            .flex()
            .items_center()
            .justify_center()
            .px_4()
            .on_click(cx.listener(|app, _, _, cx| app.answer(false, cx)))
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(30.))
                    .gap_3()
                    .p_5()
                    .rounded(px(window_px(self.metrics.radius_large)))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_md()
                    .occlude()
                    .child(mark(icon, theme.danger))
                    .child(
                        heading(words.heading)
                            .text_size(rems(1.5))
                            .line_height(rems(2.)),
                    )
                    .child(div().text_color(theme.muted_foreground).child(words.detail))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .flex_wrap()
                            .pt_2()
                            .child(keep)
                            .child(agree),
                    ),
            )
    }

    // The sheet stays clear of performance counters until the reader opens View.
    fn status_summary(&self) -> String {
        if let Some(hint) = self.paper_editor.error() {
            return hint.into();
        }
        if self.session_at.is_some() {
            return "Measuring performance · See View".into();
        }
        if self.ink.has_selection() {
            return format!("{} selected", self.ink.selected_count());
        }
        if !self.message.is_empty() {
            return self.message.clone();
        }
        match self.ink.stroke_count() {
            0 => "Blank page".into(),
            1 => "1 stroke".into(),
            n => format!("{n} strokes"),
        }
    }

    fn status_details(&self, layout: EditorLayout, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("editor-status")
            .w_full()
            .px_2()
            .rounded(px(window_px(self.metrics.radius_medium)))
            .bg(theme.muted)
            .text_color(theme.muted_foreground)
            .text_size(px(self.type_ramp.caption))
            .line_height(rems(1.25))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w_full()
                    .max_h(rems(if layout.short { 1.25 } else { 3.75 }))
                    .overflow_y_scrollbar()
                    .child(self.status.clone()),
            )
    }

    /// Hiding the toolbar keeps feedback visible on one line, away from the handle.
    pub(super) fn status_row(&self, cx: &App) -> impl IntoElement {
        let margin = px(self.bar_margin());
        let theme = cx.theme();
        let message = self.status_summary();
        div()
            .id("floating-status")
            .absolute()
            .top(margin)
            .left(margin)
            .max_w(relative(STATUS_PILL_WIDTH))
            .px_3()
            .py_1p5()
            .rounded(px(window_px(self.metrics.radius_medium)))
            .bg(theme.title_bar.opacity(0.96))
            .text_size(px(self.type_ramp.caption))
            .text_color(theme.muted_foreground)
            .border_1()
            .border_color(theme.border)
            .shadow_sm()
            .truncate()
            .child(message.clone())
            .tooltip(move |window, cx| Tooltip::new(message.clone()).build(window, cx))
    }

    /// The way back when the bar is hidden.
    pub(super) fn bar_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let margin = self.bar_margin();

        div()
            .absolute()
            .top(px(margin))
            .right(px(margin))
            .flex()
            .flex_row()
            .items_center()
            .px(px(window_px(self.metrics.space_1)))
            .py(px(window_px(self.metrics.space_1)))
            .rounded(px(window_px(self.metrics.radius_large)))
            .bg(theme.title_bar)
            .border_1()
            .border_color(theme.title_bar_border)
            .shadow_sm()
            .child(icon_button(
                "show-bar-again",
                IconName::PanelTopOpen,
                "Show toolbar",
                true,
                cx,
                |app, cx| app.set_toolbar_shown(true, cx),
            ))
            .child(self.control_probe(ControlPlace::Toolbar))
    }
}

fn tool_button(
    id: &'static str,
    icon: IconName,
    label: impl Into<SharedString>,
    active: bool,
    cx: &mut Context<NoteApp>,
    handler: impl Fn(&mut NoteApp, &mut Context<NoteApp>) + 'static,
) -> Button {
    icon_button(id, icon, label, true, cx, handler)
        .custom(choice(active, cx))
        .selected(active)
        .toggled(active)
}

fn icon_button(
    id: &'static str,
    icon: IconName,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &mut Context<NoteApp>,
    handler: impl Fn(&mut NoteApp, &mut Context<NoteApp>) + 'static,
) -> Button {
    let label = label.into();
    Button::new(id)
        .icon(icon)
        .ghost()
        .size_8()
        .px_0()
        .flex_none()
        .disabled(!enabled)
        .accessibility_label(label.clone())
        .tooltip(label)
        .on_click(cx.listener(move |app, _, _, cx| handler(app, cx)))
}

fn toolbar_divider(color: Hsla) -> impl IntoElement {
    Separator::vertical().color(color).h_5().mx_1()
}

fn control_label(text: &'static str, cx: &App) -> impl IntoElement {
    crate::ui::caption(text, cx)
        .id(text)
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
}

fn setting_switch(
    id: &'static str,
    label: &'static str,
    on: bool,
    cx: &mut Context<NoteApp>,
    handler: impl Fn(&mut NoteApp, bool, &mut Context<NoteApp>) + 'static,
) -> Switch {
    Switch::new(id)
        .checked(on)
        .label(label)
        .small()
        .on_change(cx.listener(move |app, checked: &bool, _, cx| handler(app, *checked, cx)))
}

#[cfg(test)]
mod tests {
    use super::{EditorLayout, Footer};
    use crate::design::{ScaleStep, TypeRamp};

    #[test]
    fn minimum_window_keeps_the_editor_controls_apart() {
        for step in ScaleStep::ALL {
            let unit = TypeRamp::at(step).base;
            let layout = EditorLayout::at(560. / unit, 488. / unit);
            assert!(layout.split_tools && layout.compact);
            assert_ne!(layout.footer, Footer::CenteredPage);
            if layout.narrow {
                assert_eq!(layout.footer, Footer::Stacked);
            }
        }
    }

    #[test]
    fn increasing_text_size_reflows_the_same_window() {
        let layout = |scale| {
            let unit = TypeRamp::at(scale).base;
            EditorLayout::at(960. / unit, 600. / unit)
        };
        let regular = layout(ScaleStep::P100);
        assert!(!regular.compact && !regular.split_tools);
        assert_eq!(regular.footer, Footer::CenteredPage);
        let large = layout(ScaleStep::P150);
        assert!(large.compact && large.split_tools);
        assert_eq!(large.footer, Footer::Spread);
        let largest = layout(ScaleStep::P200);
        assert!(largest.short);
        assert_eq!(largest.footer, Footer::Stacked);
    }
}
