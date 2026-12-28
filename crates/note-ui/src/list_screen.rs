//! Focus and layout shared by the bookmark and document outline screens.
use crate::app::{library::Layout, NoteApp};
use crate::ui::{caption, heading, mark};
use gpui_kit::{
    assets::IconName,
    base::{h_flex, v_flex},
    component::{
        button::{Button, ButtonVariants as _},
        list::{List, ListDelegate, ListEvent, ListItem, ListState},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu},
        tooltip::Tooltip,
        ActiveTheme as _, IndexPath,
    },
    prelude::FluentBuilder as _,
    *,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visibility {
    Hidden,
    AwaitingFocus,
    Visible,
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
        title: &'static str,
        subtitle: String,
        message: &str,
        layout: Layout,
        cx: &mut Context<NoteApp>,
    ) -> AnyElement {
        let hint = if !message.is_empty() {
            message
        } else if layout.width < 36. {
            "Enter to open  ·  Esc to return"
        } else {
            "Enter to open a page  ·  Esc to return to the note"
        };
        v_flex()
            .id(title)
            .size_full()
            .on_key_down(cx.listener(NoteApp::document_list_key_down))
            .child(layout.header(title))
            .child(
                caption(subtitle, cx)
                    .w_full()
                    .truncate()
                    .pb_3()
                    .border_b_1()
                    .border_color(cx.theme().border),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(List::new(&self.list).size_full()),
            )
            .child(
                caption(hint.to_string(), cx)
                    .truncate()
                    .w_full()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border),
            )
            .into_any_element()
    }
}

/// A document location shares one menu between right-click and the visible
/// action button. The highlighted row and the open page can be different.
pub(crate) struct DocumentRow {
    pub title: String,
    pub detail: String,
    pub icon: IconName,
    pub depth: usize,
    pub current: bool,
    pub available: bool,
}

impl DocumentRow {
    pub fn item(
        self,
        ix: IndexPath,
        selected: bool,
        layout: Layout,
        menu: impl Fn(PopupMenu) -> PopupMenu + Clone + 'static,
        cx: &App,
    ) -> ListItem {
        let theme = cx.theme();
        let color = if !self.available {
            theme.muted_foreground
        } else if selected || self.current {
            theme.primary
        } else {
            theme.foreground
        };
        let narrow = layout.width < 34.;
        let depth = self.depth.min(if narrow { 3 } else { 6 });
        let popup = menu.clone();
        let full = format!("{} · {}", self.title, self.detail);
        let more = Button::new(("page-menu", ix.row))
            .ghost()
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("Actions for {}", self.title))
            .tooltip("Page actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |m, _, _| menu(m));
        let row = h_flex()
            .id(("location", ix.row))
            .w_full()
            .h(rems(4.25))
            .items_center()
            .gap_3()
            .pl(rems(depth as f32 * if narrow { 0.5 } else { 1.25 }))
            .context_menu(move |m, _, _| popup(m))
            .when(!narrow, |row| {
                row.child(mark(
                    self.icon,
                    if self.available { theme.primary } else { color },
                ))
            })
            .child(
                v_flex()
                    .id("location-info")
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(heading(self.title).text_color(color).truncate().w_full())
                    .child(caption(self.detail, cx).truncate().w_full()),
            )
            .when(self.current, |row| {
                row.child(
                    caption(if narrow { "Here" } else { "Current page" }, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.primary)
                        .bg(theme.accent)
                        .rounded_md()
                        .px_2()
                        .py_1(),
                )
            })
            .when(self.available, |row| row.child(more));
        ListItem::new(ix).selected(selected).child(row)
    }
}
