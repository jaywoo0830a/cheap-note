use super::{Cloud, Edit, File, NoteApp, Task};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    assets::IconName,
    base::{h_flex, v_flex},
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        input::Input,
        label::Label,
        ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    },
    *,
};

const PAGE: usize = 25;

fn size_label(bytes: u64) -> String {
    if bytes < 1048576 {
        format!("{} KiB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MiB", bytes as f64 / 1048576.)
    }
}

fn caption(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    Label::new(text.into())
        .text_sm()
        .text_color(cx.theme().muted_foreground)
}

fn heading(text: impl Into<SharedString>) -> impl IntoElement {
    Label::new(text.into()).font_weight(FontWeight::SEMIBOLD)
}

impl Cloud {
    fn selection_help(&self) -> String {
        let Some((_, _, link)) = &self.selected else {
            return "To upload, tick one note in Local notes and return here.".into();
        };
        let Some(link) = link else {
            return "Upload to create a linked server copy.".into();
        };
        if self
            .session
            .as_ref()
            .is_none_or(|session| session.origin != link.origin)
        {
            return "Linked to another server. Upload as new to switch.".into();
        }
        if self.stale {
            return "Refresh to verify the linked copy.".into();
        }
        let Some(remote) = self
            .files
            .iter()
            .find(|file| file.version.id == link.version.id)
        else {
            return "The linked copy is missing. You can upload as new.".into();
        };
        if !self.can_update() {
            return format!(
                "Local v{} · Server v{}. Download the latest copy or upload as new.",
                link.version.rev, remote.version.rev
            );
        }
        format!("Linked to v{} · Updates are manual.", link.version.rev)
    }

    fn matching(&self, query: &str) -> Vec<&File> {
        let query = query.trim().to_lowercase();
        self.files
            .iter()
            .filter(|f| {
                query.is_empty()
                    || f.title.to_lowercase().contains(&query)
                    || f.version.id.starts_with(&query)
            })
            .collect()
    }
}

impl NoteApp {
    pub(in crate::app) fn cloud_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some();
        let bar = h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(
                Button::new("local")
                    .ghost()
                    .icon(IconName::ArrowLeft)
                    .label("Local notes")
                    .on_click(cx.listener(|app, _, window, cx| app.local_notes(window, cx))),
            )
            .child(div().flex_1())
            .when_some(cloud.session.as_ref(), |bar, s| {
                bar.child(
                    div()
                        .max_w(px(400.))
                        .truncate()
                        .text_sm()
                        .child(format!("{}  ·  {}", s.username, s.origin)),
                )
                .child(
                    Button::new("refresh")
                        .ghost()
                        .icon(IconName::RefreshCw)
                        .label("Refresh")
                        .disabled(busy)
                        .on_click(cx.listener(|app, _, _, cx| app.transfer(Task::Refresh, cx))),
                )
                .child(
                    Button::new("logout")
                        .ghost()
                        .icon(IconName::LogOut)
                        .label("Sign out")
                        .disabled(busy)
                        .on_click(cx.listener(|app, _, _, cx| app.transfer(Task::Logout, cx))),
                )
            });
        let mut panel = v_flex()
            .id("server-screen")
            .size_full()
            .pt(px(38.))
            .px_5()
            .pb_4()
            .gap_3()
            .track_focus(cloud.focus.as_ref().unwrap())
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    if app.cloud.editing.take().is_some() {
                        cx.notify()
                    } else {
                        app.local_notes(window, cx)
                    }
                    cx.stop_propagation();
                }
            }))
            .child(bar);
        if !cloud.status.is_empty() {
            let color = if cloud.error {
                cx.theme().danger
            } else {
                cx.theme().foreground
            };
            let icon = if busy {
                IconName::RefreshCw
            } else if cloud.error {
                IconName::CloudAlert
            } else {
                IconName::Check
            };
            panel = panel.child(
                h_flex()
                    .gap_2()
                    .w_full()
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .bg(cx.theme().muted)
                    .child(Icon::new(icon).text_color(color))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(color)
                            .child(cloud.description()),
                    ),
            );
        }
        let body = if cloud.session.is_none() {
            self.login_card(cx)
        } else {
            self.library(cx)
        };
        panel
            .child(
                div()
                    .id("server-content")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn login_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let fields = cloud.fields.as_ref().unwrap();
        let busy = cloud.pending.is_some();
        let weak = cx.weak_entity();
        let card = v_flex()
            .w_full()
            .max_w(px(440.))
            .p_6()
            .gap_3()
            .rounded_xl()
            .bg(cx.theme().title_bar)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .child(
                h_flex().gap_2().child(Icon::new(IconName::Cloud)).child(
                    Label::new("Server library")
                        .text_lg()
                        .font_weight(FontWeight::BOLD),
                ),
            )
            .child(caption("Sign in to transfer notes between computers.", cx))
            .child(
                v_flex()
                    .gap_1()
                    .child(heading("Server address"))
                    .child(
                        Input::new(&fields.address)
                            .aria_label("Server address")
                            .disabled(busy)
                            .tab_index(0),
                    )
                    .child(caption(
                        "HTTPS is added to hostnames. For local testing use http://127.0.0.1:8765.",
                        cx,
                    )),
            )
            .child(
                v_flex().gap_1().child(heading("Username")).child(
                    Input::new(&fields.username)
                        .aria_label("Username")
                        .disabled(busy)
                        .tab_index(1),
                ),
            )
            .child(
                v_flex().gap_1().child(heading("Password")).child(
                    Input::new(&fields.password)
                        .aria_label("Password")
                        .disabled(busy)
                        .tab_index(2),
                ),
            )
            .child(
                Checkbox::new("remember-server")
                    .checked(cloud.remember)
                    .disabled(busy)
                    .label("Remember only the server address")
                    .on_change(move |checked, _, cx| {
                        weak.update(cx, |app, cx| {
                            app.cloud.remember = *checked;
                            if !checked && app.cloud.store_address().is_err() {
                                app.cloud
                                    .notice("Could not remove the saved address.", true);
                            }
                            cx.notify();
                        })
                        .ok();
                    }),
            )
            .child(
                Button::new("login")
                    .primary()
                    .label("Sign in")
                    .w_full()
                    .loading(busy)
                    .disabled(busy)
                    .on_click(cx.listener(|app, _, window, cx| app.sign_in(window, cx))),
            );
        v_flex()
            .w_full()
            .items_center()
            .py_4()
            .child(card)
            .into_any_element()
    }

    fn selection_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some() || cloud.stale;
        let mut card = v_flex()
            .w_full()
            .gap_2()
            .p_3()
            .rounded_lg()
            .bg(cx.theme().muted);
        if let Some((_, title, _)) = &cloud.selected {
            card = card.child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::CloudUpload))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.clone()),
                    ),
            );
            if matches!(cloud.editing, Some(Edit::NewCopy)) {
                return card.child(caption("Create a separate server file and link this local note to it? The old server file will remain.",cx))
                    .child(self.confirm_buttons("Create copy",false,cx)).into_any_element();
            }
            let mut actions = h_flex().gap_2().flex_wrap();
            if cloud.can_update() {
                actions = actions.child(
                    Button::new("update")
                        .primary()
                        .label("Update linked copy")
                        .disabled(busy)
                        .on_click(cx.listener(|app, _, _, cx| app.upload(false, cx))),
                );
            }
            card = card.child(caption(cloud.selection_help(), cx)).child(
                actions.child(
                    Button::new("new-copy")
                        .label("Upload as new")
                        .disabled(busy)
                        .on_click(cx.listener(|app, _, _, cx| app.upload(true, cx))),
                ),
            );
        } else {
            card = card.child(caption(cloud.selection_help(), cx));
        }
        card.into_any_element()
    }

    fn library(&self, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let search = &cloud.fields.as_ref().unwrap().search;
        let matches = cloud.matching(&search.read(cx).value());
        let pages = matches.len().div_ceil(PAGE).max(1);
        let page = cloud.page.min(pages - 1);
        let mut content = v_flex()
            .w_full()
            .gap_3()
            .child(self.selection_card(cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .justify_between()
                    .child(
                        Label::new(format!("Server library  ·  {}", matches.len()))
                            .text_lg()
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(
                        div().w(px(260.)).child(
                            Input::new(search)
                                .aria_label("Search server notes")
                                .prefix(Icon::new(IconName::Search))
                                .cleanable(true),
                        ),
                    ),
            );
        if matches.is_empty() {
            let (title, help) = if cloud.stale {
                ("Library unavailable", "Refresh to load server notes.")
            } else if cloud.pending.is_some() {
                ("Loading notes…", "")
            } else if cloud.files.is_empty() {
                (
                    "No server notes yet",
                    "Select a local note to make your first upload.",
                )
            } else {
                (
                    "No matching notes",
                    "Try a different title or clear the search.",
                )
            };
            content = content.child(
                v_flex()
                    .items_center()
                    .py_8()
                    .gap_2()
                    .child(Icon::new(IconName::Cloud))
                    .child(heading(title))
                    .child(caption(help, cx)),
            );
        }
        let mut rows = v_flex().w_full().rounded_lg().bg(cx.theme().title_bar);
        for file in matches.into_iter().skip(page * PAGE).take(PAGE) {
            rows = rows.child(self.server_row(file, cx));
        }
        content = content.child(rows);
        if pages > 1 {
            content = content.child(
                h_flex()
                    .gap_2()
                    .justify_center()
                    .child(
                        Button::new("prev")
                            .label("Previous")
                            .disabled(page == 0)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.cloud.page = page.saturating_sub(1);
                                app.cloud.editing = None;
                                cx.notify();
                            })),
                    )
                    .child(caption(format!("{} / {pages}", page + 1), cx))
                    .child(
                        Button::new("next")
                            .label("Next")
                            .disabled(page + 1 >= pages)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.cloud.page = page + 1;
                                app.cloud.editing = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        content.into_any_element()
    }

    fn confirm_buttons(
        &self,
        label: &'static str,
        danger: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.cloud.pending.is_some();
        let button = Button::new("cloud-confirm")
            .label(label)
            .disabled(busy)
            .on_click(cx.listener(|app, _, _, cx| app.confirm_cloud(cx)));
        h_flex()
            .gap_2()
            .child(if danger {
                button.danger()
            } else {
                button.primary()
            })
            .child(
                Button::new("cloud-cancel")
                    .label("Cancel")
                    .disabled(busy)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.cloud.editing = None;
                        cx.notify()
                    })),
            )
            .into_any_element()
    }

    fn server_row(&self, file: &File, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some() || cloud.stale;
        let id = &file.version.id;
        let linked = cloud.selected.as_ref().is_some_and(|(_, _, l)| {
            l.as_ref().is_some_and(|l| {
                l.version.id == *id && cloud.session.as_ref().is_some_and(|s| s.origin == l.origin)
            })
        });
        let description = format!(
            "{}v{}  ·  {}  ·  {}",
            if linked { "Linked  ·  " } else { "" },
            file.version.rev,
            size_label(file.size),
            id.chars().take(8).collect::<String>()
        );
        let title = h_flex()
            .gap_2()
            .flex_1()
            .min_w(px(175.))
            .child(Icon::new(if linked {
                IconName::CloudCheck
            } else {
                IconName::FileText
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(file.title.clone()),
                    )
                    .child(caption(description, cx)),
            );
        let mut row = v_flex()
            .w_full()
            .flex_none()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(cx.theme().border);
        match &cloud.editing {
            Some(Edit::Delete(v)) if v.id == *id => row
                .child(title)
                .child(caption(
                    "Permanently delete this server note? Local copies stay on the computer.",
                    cx,
                ))
                .child(self.confirm_buttons("Delete permanently", true, cx))
                .into_any_element(),
            Some(Edit::Rename(v)) if v.id == *id => row
                .child(title)
                .child(
                    Input::new(&cloud.fields.as_ref().unwrap().title)
                        .aria_label("Server note name")
                        .disabled(busy),
                )
                .child(caption(
                    "Renaming creates a new version. Download it before your next update.",
                    cx,
                ))
                .child(self.confirm_buttons("Save name", false, cx))
                .into_any_element(),
            _ => {
                let download = file.clone();
                let mut actions = h_flex().gap_1().flex_wrap().child(
                    Button::new(ElementId::Name(format!("get-{id}").into()))
                        .small()
                        .icon(IconName::Download)
                        .label("Download copy")
                        .disabled(busy)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.transfer(Task::Download(download.clone()), cx)
                        })),
                );
                for (label, delete) in [("Rename", false), ("Delete", true)] {
                    let v = file.version.clone();
                    let text = file.title.clone();
                    actions =
                        actions.child(
                            Button::new(ElementId::Name(format!("{label}-{id}").into()))
                                .small()
                                .ghost()
                                .disabled(busy)
                                .label(label)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    if !delete {
                                        app.cloud.fields.as_ref().unwrap().title.update(
                                            cx,
                                            |f, cx| {
                                                f.set_value(text.clone(), window, cx);
                                                f.focus(window, cx);
                                            },
                                        );
                                    }
                                    app.cloud.editing = Some(if delete {
                                        Edit::Delete(v.clone())
                                    } else {
                                        Edit::Rename(v.clone())
                                    });
                                    cx.notify();
                                })),
                        );
                }
                row = row.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(title)
                        .child(actions),
                );
                row.into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Version;
    use super::{size_label, Cloud, File};

    #[test]
    fn library_search_by_title_and_id() {
        let cloud = Cloud {
            files: vec![File {
                version: Version {
                    id: "a00f".into(),
                    rev: 1,
                },
                title: "Study 강의".into(),
                size: 1024,
            }],
            ..Default::default()
        };
        for q in [" STUDY ", "강의", "A00", ""] {
            assert_eq!(cloud.matching(q).len(), 1)
        }
        assert!(cloud.matching("none").is_empty());
        assert_eq!(size_label(1025), "2 KiB");
        assert_eq!(size_label(1048576), "1.0 MiB");
    }
}
