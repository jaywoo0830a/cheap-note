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

#[track_caller]
fn caption(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    Label::new(text.into())
        .text_sm()
        .text_color(cx.theme().muted_foreground)
}

#[track_caller]
fn heading(text: impl Into<SharedString>) -> impl IntoElement {
    Label::new(text.into()).font_weight(FontWeight::SEMIBOLD)
}

impl Cloud {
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
                    .label("Home")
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
                if crate::keys::is_primary(event.keystroke.modifiers, cx)
                    && app.cloud.session.is_some()
                    && app.cloud.pending.is_none()
                {
                    match event.keystroke.key.as_str() {
                        "n" => app.begin_create(window, cx),
                        "r" => app.transfer(Task::Refresh, cx),
                        "f" => app
                            .cloud
                            .fields
                            .as_ref()
                            .unwrap()
                            .search
                            .update(cx, |f, cx| f.focus(window, cx)),
                        "u" => app.switch_browser(true, window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                } else if event.keystroke.key.as_str() == "escape" {
                    if app.cloud.editing.take().is_some() {
                        app.cloud.focus_pending = true;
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
                            .child(Label::new(cloud.description()).id("transfer-status")),
                    )
                    .when(!cloud.queue.is_empty(), |bar| {
                        bar.child(
                            Button::new("stop-batch")
                                .small()
                                .label(if cloud.stopping {
                                    "Stopping…"
                                } else {
                                    "Stop after this note"
                                })
                                .disabled(cloud.stopping)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.cloud.stopping = true;
                                    cx.notify();
                                })),
                        )
                    }),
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
                    .id((
                        "server-content",
                        cloud.page * 4
                            + usize::from(cloud.local) * 2
                            + usize::from(matches!(
                                cloud.editing,
                                Some(Edit::NewCopy(..) | Edit::Create | Edit::UploadCopies)
                            )),
                    ))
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
            .child(caption(
                "Create, edit and transfer notes across computers.",
                cx,
            ))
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

    pub(in crate::app) fn server_save_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("server-save")
            .small()
            .primary()
            .icon(IconName::CloudUpload)
            .label(if self.cloud.pending.is_some() {
                "Saving…"
            } else {
                "Save to server"
            })
            .disabled(self.cloud.pending.is_some())
            .on_click(cx.listener(|app, _, _, cx| app.save_server_note(cx)))
            .into_any_element()
    }

    fn library(&self, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some();
        let blocked = busy || cloud.stale;
        let fields = cloud.fields.as_ref().unwrap();
        let query = fields.search.read(cx).value().trim().to_lowercase();
        let locals: Vec<_> = self.home.entries().iter().filter(|e| !e.gone).collect();
        let local_total = locals.len();
        let locals: Vec<_> = locals
            .into_iter()
            .filter(|e| {
                e.shown_title().to_lowercase().contains(&query)
                    || e.document
                        .as_ref()
                        .is_some_and(|d| d.to_lowercase().contains(&query))
            })
            .collect();
        let files = cloud.matching(&query);
        let count = if cloud.local {
            locals.len()
        } else {
            files.len()
        };
        let pages = count.div_ceil(PAGE).max(1);
        let page = cloud.page.min(pages - 1);
        let selected = if cloud.local {
            cloud.uploads.len()
        } else {
            cloud.downloads.len()
        };
        let mut tabs = h_flex().flex_wrap().gap_2().items_center();
        for (key, label, local, icon) in [
            (
                "remote",
                format!("Server notes  ·  {}", cloud.files.len()),
                false,
                IconName::Cloud,
            ),
            (
                "computer",
                format!("This computer  ·  {local_total}"),
                true,
                IconName::FolderOpen,
            ),
        ] {
            let tab = Button::new(key).icon(icon).label(label).on_click(
                cx.listener(move |app, _, window, cx| app.switch_browser(local, window, cx)),
            );
            tabs = tabs.child(if cloud.local == local {
                tab.primary()
            } else {
                tab.ghost()
            });
        }
        tabs = tabs
            .child(div().flex_1())
            .when(!cloud.local && !cloud.files.is_empty(), |bar| {
                bar.child(
                    Button::new("upload-here")
                        .icon(IconName::CloudUpload)
                        .label("Upload")
                        .on_click(
                            cx.listener(|app, _, window, cx| app.switch_browser(true, window, cx)),
                        ),
                )
            })
            .child(
                Button::new("create-server-note")
                    .icon(IconName::Plus)
                    .label("New server note")
                    .disabled(blocked)
                    .on_click(cx.listener(|app, _, window, cx| app.begin_create(window, cx))),
            );
        let mut screen = v_flex().w_full().gap_3().child(tabs);
        match &cloud.editing {
            Some(Edit::Create) => {
                screen=screen.child(v_flex().gap_2().rounded_lg().bg(cx.theme().muted).p_4()
                    .child(heading("New blank server note"))
                    .child(Input::new(&fields.title).aria_label("New server note name"))
                    .child(caption("A linked working copy will open here. Use Save to server to publish edits.",cx))
                    .child(self.confirm_buttons("Create and open",false,cx)));
            }
            Some(Edit::NewCopy(..) | Edit::UploadCopies) => {
                let detail = match &cloud.editing {
                    Some(Edit::NewCopy(_, title)) => {
                        format!("Upload “{title}” as a separate server note?")
                    }
                    _ => format!("Create {selected} separate server notes?"),
                };
                screen=screen.child(v_flex().gap_2().rounded_lg().bg(cx.theme().muted).p_4()
                    .child(heading(detail))
                    .child(caption("The local notes will link to the new copies. Existing server notes stay unchanged.",cx))
                    .child(self.confirm_buttons("Save as new",false,cx)));
            }
            _ => {}
        }
        let help = if cloud.local {
            "Save to server keeps one note. Save as new creates a separate server note."
        } else {
            "Open to edit, or download an additional local copy. Upload from This computer."
        };
        let mut tools = h_flex()
            .w_full()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div().w(px(245.)).child(
                    Input::new(&fields.search)
                        .aria_label("Search notes")
                        .prefix(Icon::new(IconName::Search))
                        .cleanable(true),
                ),
            )
            .child(div().flex_1());
        let paths: Vec<_> = locals.iter().map(|e| e.folder.clone()).collect();
        let ids: Vec<_> = files.iter().map(|f| f.version.id.clone()).collect();
        if count > 0 {
            tools = tools.child(
                Button::new("select-all")
                    .small()
                    .ghost()
                    .label(if query.is_empty() {
                        "Select all"
                    } else {
                        "Select results"
                    })
                    .disabled(busy)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if app.cloud.local {
                            app.cloud.uploads.extend(paths.iter().cloned())
                        } else {
                            app.cloud.downloads.extend(ids.iter().cloned())
                        }
                        app.cloud.editing = None;
                        cx.notify();
                    })),
            );
        }
        if selected > 0 {
            tools = tools
                .child(
                    Button::new("clear-selection")
                        .small()
                        .ghost()
                        .label("Clear")
                        .disabled(busy)
                        .on_click(cx.listener(|app, _, _, cx| {
                            if app.cloud.local {
                                app.cloud.uploads.clear()
                            } else {
                                app.cloud.downloads.clear()
                            }
                            app.cloud.editing = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("transfer-selected")
                        .primary()
                        .small()
                        .disabled(blocked)
                        .icon(if cloud.local {
                            IconName::CopyPlus
                        } else {
                            IconName::CloudDownload
                        })
                        .label(if cloud.local {
                            format!("Save as new ({selected})")
                        } else {
                            format!("Download copies ({selected})")
                        })
                        .on_click(cx.listener(|app, _, _, cx| app.batch(false, cx))),
                );
        }
        screen = screen.child(caption(help, cx)).child(tools);
        let mut rows = v_flex()
            .w_full()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().title_bar);
        if count == 0 {
            let (title, detail) = if !query.is_empty() {
                (
                    "No matching notes",
                    "Clear the search to see the full list.",
                )
            } else if cloud.local {
                (
                    "No local notes",
                    "Download a server note or create a note on this computer.",
                )
            } else if cloud.stale {
                ("Library unavailable", "Refresh to try again.")
            } else if busy {
                ("Loading…", "")
            } else {
                (
                    "Your server library is empty",
                    "Start a blank note or choose notes from this computer.",
                )
            };
            let mut empty = v_flex()
                .items_center()
                .gap_3()
                .py_8()
                .child(Icon::new(IconName::Cloud))
                .child(heading(title))
                .child(caption(detail, cx));
            if !cloud.local && !busy && query.is_empty() {
                empty = empty.child(
                    Button::new("empty-upload")
                        .primary()
                        .label("Upload from this computer")
                        .disabled(blocked)
                        .on_click(
                            cx.listener(|app, _, window, cx| app.switch_browser(true, window, cx)),
                        ),
                );
            }
            rows = rows.child(empty);
        }
        if cloud.local {
            for (i, entry) in locals.into_iter().enumerate().skip(page * PAGE).take(PAGE) {
                rows = rows.child(self.local_row(entry, i, cx));
            }
        } else {
            for file in files.into_iter().skip(page * PAGE).take(PAGE) {
                rows = rows.child(self.server_row(file, cx));
            }
        }
        if pages > 1 {
            screen = screen.child(
                h_flex()
                    .gap_2()
                    .justify_center()
                    .child(
                        Button::new("prev")
                            .small()
                            .label("Previous")
                            .disabled(page == 0)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.cloud.page = page.saturating_sub(1);
                                app.cloud.editing = None;
                                cx.notify();
                            })),
                    )
                    .child(caption(format!("Page {} of {pages}", page + 1), cx))
                    .child(
                        Button::new("next")
                            .small()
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
        screen.child(rows).into_any_element()
    }

    fn local_row(
        &self,
        entry: &crate::recent::Recent,
        i: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some() || cloud.stale;
        let path = &entry.folder;
        let linked = cloud.links.contains_key(path);
        let version = cloud.current(path).cloned();
        let status = if let Some(v) = &version {
            format!("Linked · v{} · {}", v.rev, entry.counts())
        } else if let Some(v) = cloud.linked(path) {
            if cloud.stale {
                "Refresh to check version".into()
            } else if let Some(f) = cloud.files.iter().find(|f| f.version.id == v.id) {
                format!(
                    "Local v{} · Server v{} · Update blocked",
                    v.rev, f.version.rev
                )
            } else {
                "Server note missing · Local copy kept".into()
            }
        } else if linked {
            "Linked to another server".into()
        } else {
            format!("Local only · {}", entry.counts())
        };
        let weak = cx.weak_entity();
        let folder = path.clone();
        let mut row = h_flex()
            .id(("local-row", i))
            .w_full()
            .items_center()
            .flex_wrap()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Checkbox::new(("pick-local", i))
                    .checked(cloud.uploads.contains(path))
                    .disabled(busy)
                    .accessibility_label(entry.shown_title())
                    .on_change(move |checked, _, cx| {
                        weak.update(cx, |app, cx| {
                            if *checked {
                                app.cloud.uploads.insert(folder.clone());
                            } else {
                                app.cloud.uploads.remove(&folder);
                            }
                            app.cloud.editing = None;
                            cx.notify();
                        })
                        .ok();
                    }),
            )
            .child(Icon::new(if version.is_some() {
                IconName::CloudCheck
            } else {
                IconName::FileText
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(170.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(entry.shown_title()),
                    )
                    .child(caption(status, cx)),
            );
        if let Some(v) = version {
            let folder = path.clone();
            let title = entry.shown_title();
            let edit_path = path.clone();
            row = row
                .child(
                    Button::new(("edit-local", i))
                        .small()
                        .ghost()
                        .label("Edit")
                        .disabled(busy)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.start_server_editor(edit_path.clone(), cx)
                        })),
                )
                .child(
                    Button::new(("push", i))
                        .small()
                        .primary()
                        .icon(IconName::CloudUpload)
                        .label("Save to server")
                        .tooltip("Save changes to the linked server note without making a copy.")
                        .disabled(busy)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.transfer(
                                Task::Upload(folder.clone(), title.clone(), Some(v.clone())),
                                cx,
                            )
                        })),
                );
        }
        let folder = path.clone();
        let title = entry.shown_title();
        let button = Button::new(("upload", i))
            .small()
            .icon(if linked {
                IconName::CopyPlus
            } else {
                IconName::CloudUpload
            })
            .disabled(busy)
            .label(if linked {
                "Save as new"
            } else {
                "Save to server"
            })
            .tooltip(if linked {
                "Create a separate server note and link this local copy to it."
            } else {
                "Create a server note from this local note."
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                if linked {
                    app.cloud.editing = Some(Edit::NewCopy(folder.clone(), title.clone()));
                    cx.notify();
                } else {
                    app.transfer(Task::Upload(folder.clone(), title.clone(), None), cx)
                }
            }));
        row.child(if linked {
            button.ghost()
        } else {
            button.primary()
        })
        .into_any_element()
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
        let linked = cloud.working_copy(&file.version).is_some();
        let weak = cx.weak_entity();
        let key = id.clone();
        let check = Checkbox::new(ElementId::Name(format!("pick-{id}").into()))
            .checked(cloud.downloads.contains(id))
            .disabled(busy)
            .accessibility_label(file.title.clone())
            .on_change(move |checked, _, cx| {
                weak.update(cx, |app, cx| {
                    if *checked {
                        app.cloud.downloads.insert(key.clone());
                    } else {
                        app.cloud.downloads.remove(&key);
                    }
                    app.cloud.editing = None;
                    cx.notify();
                })
                .ok();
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
            .child(check)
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
            .id(ElementId::Name(format!("remote-row-{id}").into()))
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
                let open = file.clone();
                let mut actions = h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(
                        Button::new(ElementId::Name(format!("open-{id}").into()))
                            .small()
                            .primary()
                            .label(if linked { "Resume" } else { "Open" })
                            .disabled(busy)
                            .on_click(
                                cx.listener(move |app, _, _, cx| app.open_remote(open.clone(), cx)),
                            ),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("get-{id}").into()))
                            .small()
                            .icon(IconName::CloudDownload)
                            .label("Download copy")
                            .tooltip(
                                "Save a new copy on this computer. Existing notes stay unchanged.",
                            )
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
