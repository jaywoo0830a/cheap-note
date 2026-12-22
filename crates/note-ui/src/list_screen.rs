//! Focus and layout shared by the bookmark and document outline screens.
use gpui_kit::base::v_flex;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::label::Label;
use gpui_kit::component::list::{List, ListDelegate, ListEvent, ListState};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::app::{window_px, NoteApp};
use crate::design::LayoutMetrics;

/// Keep the same heading and description hierarchy across searchable lists.
pub(crate) fn empty_list(title: impl IntoElement, description: impl IntoElement) -> Empty {
    Empty::new().header(
        EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(description)),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visibility {
    Hidden,
    AwaitingFocus,
    Visible,
}

pub(crate) struct ListText {
    pub heading: String,
    pub caption: String,
    pub hint: &'static str,
}

pub struct ListScreen<D: ListDelegate> {
    pub(crate) list: Entity<ListState<D>>,
    visibility: Visibility,
}

impl<D: ListDelegate> ListScreen<D> {
    pub(crate) fn with_delegate(
        delegate: D,
        cancel: fn(&mut NoteApp, &mut Context<NoteApp>),
        window: &mut Window,
        cx: &mut Context<NoteApp>,
    ) -> Self {
        let list = cx.new(|cx| ListState::new(delegate, window, cx));
        // Escape reaches the focused list before the screen.
        cx.subscribe(&list, move |app, _, event: &ListEvent, cx| {
            if matches!(event, ListEvent::Cancel) {
                cancel(app, cx);
            }
        })
        .detach();
        Self {
            list,
            visibility: Visibility::Hidden,
        }
    }

    pub fn is_open(&self) -> bool {
        self.visibility != Visibility::Hidden
    }

    pub(crate) fn open(&mut self, cx: &mut Context<NoteApp>, start: impl FnOnce(&mut D)) {
        self.update_rows(cx, start);
        self.visibility = Visibility::AwaitingFocus;
    }

    pub(crate) fn update_rows(&self, cx: &mut Context<NoteApp>, update: impl FnOnce(&mut D)) {
        self.list.update(cx, |state, cx| {
            update(state.delegate_mut());
            cx.notify();
        });
    }

    pub fn hide(&mut self) {
        self.visibility = Visibility::Hidden;
    }

    pub fn settle(&mut self, window: &mut Window, cx: &mut Context<NoteApp>) {
        if self.visibility == Visibility::AwaitingFocus {
            self.visibility = Visibility::Visible;
            self.list.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn layout(
        &self,
        id: &'static str,
        key_down: fn(&mut NoteApp, &KeyDownEvent, &mut Window, &mut Context<NoteApp>),
        text: ListText,
        message: &str,
        metrics: LayoutMetrics,
        cx: &mut Context<NoteApp>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (desk, ink, card, hairline, radius) = (
            theme.background,
            theme.foreground,
            theme.title_bar,
            theme.border,
            px(window_px(metrics.radius_large)),
        );

        let muted = theme.muted_foreground;
        let header = v_flex()
            .gap(px(window_px(metrics.space_1)))
            .px(px(window_px(metrics.screen_margin)))
            .pt(px(40.0))
            .pb(px(18.0))
            .child(
                Label::new(text.heading)
                    .text_lg()
                    .font_weight(FontWeight::BOLD),
            )
            .child(Label::new(text.caption).text_sm().text_color(muted));

        let mut footer = StatusBar::new()
            .w_full()
            .px(px(window_px(metrics.screen_margin)))
            .py(px(window_px(metrics.space_2)))
            .bg(theme.transparent)
            .border_t_1()
            .border_color(hairline)
            .left(Label::new(text.hint).text_sm().text_color(muted));
        if !message.is_empty() {
            footer = footer.right(Label::new(message.to_string()).text_sm().text_color(muted));
        }

        v_flex()
            .id(id)
            .size_full()
            .bg(desk)
            .text_color(ink)
            .on_key_down(cx.listener(key_down))
            .child(header)
            // The rows are a card on the desk, as they are on the home screen: one surface with a
            // hairline round it, so a list of places reads as a page rather than as another menu.
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .px(px(window_px(metrics.screen_margin)))
                    .child(
                        v_flex()
                            .size_full()
                            .rounded(radius)
                            .bg(card)
                            .border_1()
                            .border_color(hairline)
                            .shadow_md()
                            .child(List::new(&self.list).size_full()),
                    ),
            )
            .child(footer)
            .into_any_element()
    }
}
