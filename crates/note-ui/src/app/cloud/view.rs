use super::{Cloud, Edit, File, NoteApp, Task};
use crate::app::library::{selection_count, Layout};
use crate::ui::{action, caption, empty, heading, icons, local_mark, mark};
use crate::{home, keys};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    assets::IconName,
    base::{h_flex, v_flex},
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        input::Input,
        label::Label,
        menu::{DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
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
    pub(in crate::app) fn server_account(
        &self,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.cloud.session.as_ref()?;
        let logout = Button::new("logout")
            .ghost()
            .icon(IconName::LogOut)
            .accessibility_label("Sign out")
            .tooltip(format!(
                "Sign out · {} at {}",
                session.username, session.origin
            ))
            .disabled(self.cloud.pending.is_some())
            .on_click(cx.listener(|app, _, _, cx| app.transfer(Task::Logout, cx)));
        if !sidebar {
            return Some(logout.into_any_element());
        }
        Some(
            h_flex()
                .items_center()
                .w_full()
                .pt_4()
                .gap_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    Icon::new(IconName::CircleCheck)
                        .size_5()
                        .text_color(cx.theme().success),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(heading(session.username.clone()).truncate())
                        .child(
                            caption(
                                session.origin.trim_start_matches("https://").to_string(),
                                cx,
                            )
                            .truncate(),
                        ),
                )
                .child(logout)
                .into_any_element(),
        )
    }

    pub(in crate::app) fn cloud_view(&self, layout: Layout, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let body = if cloud.session.is_none() {
            self.login_card(layout, cx)
        } else if let Some(edit) = &cloud.editing {
            self.edit_panel(edit, layout, cx)
        } else {
            self.library(layout, cx)
        };
        v_flex()
            .id("server-screen")
            .size_full()
            .track_focus(cloud.focus.as_ref().unwrap())
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" {
                    if app.cloud.editing.is_some() {
                        app.cancel_cloud_edit(cx);
                    } else {
                        app.local_notes(window, cx);
                    }
                } else if keys::is_primary(key.modifiers, cx)
                    && app.cloud.session.is_some()
                    && app.cloud.pending.is_none()
                    && app.cloud.editing.is_none()
                {
                    match key.key.as_str() {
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
                } else {
                    return;
                }
                cx.stop_propagation();
            }))
            .child(body)
            .into_any_element()
    }

    pub(in crate::app) fn background_transfer(
        &self,
        layout: Layout,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.cloud.pending.as_ref()?;
        self.status_line(layout, cx)
    }

    fn status_line(&self, layout: Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cloud = &self.cloud;
        if cloud.status.is_empty() {
            return None;
        }
        let busy = cloud.pending.is_some();
        let (icon, color, fill) = if cloud.error {
            (
                IconName::CloudAlert,
                cx.theme().danger,
                cx.theme().danger.opacity(0.1),
            )
        } else if busy {
            (IconName::RefreshCw, cx.theme().primary, cx.theme().accent)
        } else {
            (
                IconName::Check,
                cx.theme().success,
                cx.theme().success.opacity(0.1),
            )
        };
        Some(
            h_flex()
                .flex_none()
                .gap_2()
                .items_center()
                .w_full()
                .rounded_lg()
                .px_3()
                .py(if layout.dense { rems(0.15) } else { rems(0.5) })
                .bg(fill)
                .child(Icon::new(icon).text_color(color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_h(rems(if layout.dense {
                            1.5
                        } else if layout.short {
                            2.75
                        } else {
                            5.
                        }))
                        .child(
                            Label::new(cloud.description())
                                .id("transfer-status")
                                .text_sm()
                                .text_color(color),
                        )
                        .overflow_y_scrollbar()
                        .id("status-text"),
                )
                .when(!cloud.queue.is_empty(), |bar| {
                    bar.child(
                        action(
                            "stop-batch",
                            IconName::Square,
                            if cloud.stopping {
                                "Stopping…"
                            } else {
                                "Stop after this note"
                            },
                            layout.width < 33.,
                        )
                        .small()
                        .disabled(cloud.stopping)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.cloud.stopping = true;
                            cx.notify();
                        })),
                    )
                })
                .into_any_element(),
        )
    }

    fn login_card(&self, layout: Layout, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let fields = cloud.fields.as_ref().unwrap();
        let busy = cloud.pending.is_some();
        let weak = cx.weak_entity();
        let explanation = if cloud.local && !cloud.uploads.is_empty() {
            let n = cloud.uploads.len();
            format!(
                "Sign in to review {n} selected note{} before uploading.",
                if n == 1 { "" } else { "s" }
            )
        } else if cloud.local {
            "Sign in to choose notes from this computer to upload.".into()
        } else {
            "Sign in to open and download notes from your server.".into()
        };
        let form = v_flex()
            .w_full()
            .max_w(rems(30.))
            .flex_none()
            .gap(if layout.short { rems(0.5) } else { rems(1.) })
            .when(!layout.short, |form| {
                form.child(mark(icons::SERVER, cx.theme().primary))
            })
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        heading(if layout.dense {
                            "Sign in to server"
                        } else {
                            "Server library"
                        })
                        .text_size(rems(if layout.short { 1.3 } else { 1.7 }))
                        .line_height(rems(if layout.short { 1.6 } else { 2.25 })),
                    )
                    .when(!layout.dense, |form| {
                        form.child(Label::new(explanation).text_color(cx.theme().muted_foreground))
                    }),
            )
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
                    .when(!layout.short, |group| {
                        group.child(caption("Use a hostname or an HTTPS address.", cx))
                    }),
            )
            .child(
                v_flex()
                    .gap_1()
                    .when(!layout.dense, |g| g.child(heading("Username")))
                    .child(
                        Input::new(&fields.username)
                            .aria_label("Username")
                            .disabled(busy)
                            .tab_index(1),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .when(!layout.dense, |g| g.child(heading("Password")))
                    .child(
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
                    .label(if layout.short {
                        "Remember address only"
                    } else {
                        "Remember only the server address"
                    })
                    .on_change(move |checked, _, cx| {
                        let _ = weak.update(cx, |app, cx| {
                            app.cloud.remember = *checked;
                            if !checked && app.cloud.store_address().is_err() {
                                app.cloud
                                    .notice("Could not remove the saved address.", true);
                            }
                            cx.notify();
                        });
                    }),
            )
            .children(self.status_line(layout, cx))
            .child(
                Button::new("login")
                    .primary()
                    .label("Sign in")
                    .w_full()
                    .h_11()
                    .loading(busy)
                    .disabled(busy)
                    .on_click(cx.listener(|app, _, window, cx| app.sign_in(window, cx))),
            );
        centered(form, "server-login")
    }

    pub(in crate::app) fn server_save_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let busy = self.cloud.pending.is_some();
        let label = if busy { "Saving…" } else { "Save to server" };
        Button::new("server-save")
            .primary()
            .icon(icons::UPLOAD)
            .accessibility_label(label)
            .when(compact, |b| b.size_8().px_0().tooltip(label))
            .when(!compact, |b| b.h_8().label(label))
            .disabled(busy)
            .on_click(cx.listener(|app, _, _, cx| app.save_server_note(cx)))
    }

    pub(super) fn cancel_cloud_edit(&mut self, cx: &mut Context<Self>) {
        self.cloud.editing = None;
        self.cloud.focus_pending = true;
        cx.notify();
    }

    // Confirmation always replaces the list in its pane. Even the last row
    // on a long page can be renamed or removed without scrolling to find it.
    fn edit_panel(&self, edit: &Edit, layout: Layout, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let (icon, title, detail, confirm) = match edit {
            Edit::Create => (icons::NOTE, "New server note",
                "A local copy opens for writing. Use Save to server to publish changes.", "Create and open"),
            Edit::Rename(_) => (IconName::PencilLine, "Rename server note",
                "Renaming creates a new version. Download it before your next update.", "Save name"),
            Edit::Delete(_) => (IconName::Trash, "Delete server note?",
                "This permanently removes the note from the server. Local copies are kept.", "Delete permanently"),
            Edit::NewCopy(..) | Edit::UploadCopies => (IconName::CopyPlus, "Save as new?",
                "Each local note will link to a new server copy. Existing server notes stay unchanged.", "Save as new"),
        };
        let target = match edit {
            Edit::Rename(v) | Edit::Delete(v) => cloud
                .files
                .iter()
                .find(|f| f.version == *v)
                .map(|f| f.title.clone()),
            Edit::NewCopy(_, title) => Some(title.clone()),
            Edit::UploadCopies => None,
            Edit::Create => None,
        };
        let destructive = matches!(edit, Edit::Delete(_));
        let save = Button::new("cloud-confirm")
            .label(confirm)
            .h_10()
            .disabled(cloud.pending.is_some() || cloud.stale)
            .on_click(cx.listener(|app, _, _, cx| app.confirm_cloud(cx)));
        let form = v_flex()
            .flex_none()
            .w_full()
            .max_w(rems(34.))
            .gap(if layout.short { rems(0.5) } else { rems(1.) })
            .when(!layout.short, |form| {
                form.child(if destructive {
                    mark(icon, cx.theme().danger)
                } else {
                    mark(icon, cx.theme().primary)
                })
            })
            .child(heading(title).text_size(rems(1.5)).line_height(rems(2.)))
            .when_some(target, |form, name| {
                form.child(
                    Label::new(name)
                        .p_3()
                        .bg(cx.theme().muted)
                        .rounded_lg()
                        .text_color(cx.theme().foreground),
                )
            })
            .when(matches!(edit, Edit::UploadCopies), |form| {
                let names = self
                    .home
                    .entries()
                    .iter()
                    .filter(|e| !e.gone && cloud.uploads.contains(&e.folder))
                    .map(|entry| entry.shown_title())
                    .collect::<Vec<_>>();
                form.child(heading(format!("{} selected", names.len())))
                    .child(
                        div()
                            .max_h(rems(if layout.short { 3.5 } else { 12. }))
                            .px_3()
                            .py_2()
                            .bg(cx.theme().muted)
                            .rounded_lg()
                            .child(Label::new(names.join("\n")).text_color(cx.theme().foreground))
                            .overflow_y_scrollbar()
                            .id("upload-preview"),
                    )
            })
            .child(Label::new(detail).text_color(cx.theme().muted_foreground))
            .when(matches!(edit, Edit::Create | Edit::Rename(_)), |form| {
                form.child(
                    Input::new(&cloud.fields.as_ref().unwrap().title)
                        .aria_label("Server note name"),
                )
            })
            .when(cloud.error, |form| {
                form.children(self.status_line(layout, cx))
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cloud-cancel")
                            .h_10()
                            .label("Cancel")
                            .on_click(cx.listener(|app, _, _, cx| app.cancel_cloud_edit(cx))),
                    )
                    .child(if destructive {
                        save.danger()
                    } else {
                        save.primary()
                    }),
            );
        centered(form, "server-edit")
    }

    fn library(&self, layout: Layout, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let fields = cloud.fields.as_ref().unwrap();
        let local = cloud.local;
        let busy = cloud.pending.is_some();
        let blocked = busy || cloud.stale;
        let query = fields.search.read(cx).value().trim().to_lowercase();
        let locals: Vec<_> = if local {
            self.home
                .entries()
                .iter()
                .filter(|e| !e.gone && home::matches(e, &query))
                .collect()
        } else {
            Vec::new()
        };
        let files = if local {
            Vec::new()
        } else {
            cloud.matching(&query)
        };
        let count = locals.len() + files.len();
        let pages = count.div_ceil(PAGE).max(1);
        let page = cloud.page.min(pages - 1);
        let selected = if local {
            cloud.uploads.len()
        } else {
            cloud.downloads.len()
        };
        let compact = layout.width < 38.;
        let refresh = action("refresh", IconName::RefreshCw, "Refresh", compact)
            .ghost()
            .disabled(busy)
            .tooltip(format!(
                "Refresh server notes  {}",
                keys::label("secondary-r", cx.platform_info().os)
            ))
            .on_click(cx.listener(|app, _, _, cx| app.transfer(Task::Refresh, cx)));
        let mut header = layout
            .header(if local {
                "Upload notes"
            } else {
                "Server notes"
            })
            .child(refresh);
        if !local {
            header = header.child(
                action(
                    "create-server-note",
                    IconName::Plus,
                    "New server note",
                    layout.width < 31.,
                )
                .primary()
                .tooltip(format!(
                    "New server note  {}",
                    keys::label("secondary-n", cx.platform_info().os)
                ))
                .disabled(blocked)
                .on_click(cx.listener(|app, _, window, cx| app.begin_create(window, cx))),
            );
        }
        let mut screen = v_flex().size_full().child(header);
        if !cloud.status.is_empty() {
            screen = screen.child(
                div()
                    .flex_none()
                    .w_full()
                    .pb_2()
                    .children(self.status_line(layout, cx)),
            );
        } else if !layout.short && count > 0 {
            let hint = if local {
                "Save to server updates a linked note. Save as new creates a separate copy."
            } else {
                "Open a note to edit it, or download a separate copy to this computer."
            };
            screen = screen.child(caption(hint, cx).pb_3());
        }
        let paths: Vec<_> = locals.iter().map(|e| e.folder.clone()).collect();
        let ids: Vec<_> = files.iter().map(|f| f.version.id.clone()).collect();
        let matching = if local {
            paths.iter().filter(|p| cloud.uploads.contains(*p)).count()
        } else {
            ids.iter()
                .filter(|id| cloud.downloads.contains(*id))
                .count()
        };
        let tools = h_flex()
            .w_full()
            .flex_none()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .pb_1()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&fields.search)
                        .aria_label("Search notes")
                        .prefix(Icon::new(IconName::Search).text_color(cx.theme().muted_foreground))
                        .appearance(false)
                        .cleanable(true),
                ),
            )
            .when(count > 0, |bar| {
                bar.child(
                    Button::new("select-all")
                        .ghost()
                        .when(layout.dense && pages > 1, |b| {
                            b.icon(IconName::ListChecks)
                                .accessibility_label("Select all")
                                .tooltip("Select all matching notes")
                        })
                        .when(!layout.dense || pages == 1, |b| {
                            b.label(if query.is_empty() {
                                "Select all"
                            } else {
                                "Select results"
                            })
                        })
                        .disabled(blocked)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if local {
                                app.cloud.uploads.extend(paths.iter().cloned());
                            } else {
                                app.cloud.downloads.extend(ids.iter().cloned());
                            }
                            cx.notify();
                        })),
                )
            });
        screen = screen.child(tools.when(layout.dense && pages > 1, |bar| {
            bar.child(self.pager(page, pages, cx))
        }));
        let rows = v_flex().w_full().flex_1().min_h_0();
        if count == 0 {
            let (icon, title, detail) = if !query.is_empty() {
                (
                    IconName::SearchX,
                    "No matching notes",
                    "Clear the search to see all notes.",
                )
            } else if local {
                (
                    IconName::Notebook,
                    "No local notes",
                    "Create a note on Home or download a copy from Server notes.",
                )
            } else if cloud.stale {
                (
                    IconName::CloudAlert,
                    "Library unavailable",
                    "Refresh to try again.",
                )
            } else if busy {
                (IconName::RefreshCw, "Loading…", "")
            } else {
                (
                    icons::SERVER,
                    "No server notes yet",
                    "Create a server note or upload notes from this computer.",
                )
            };
            let content = empty(layout.dense, icon, title, detail, cx).when(
                !layout.dense && !local && !blocked && query.is_empty(),
                |panel| {
                    panel.child(
                        action("empty-upload", icons::UPLOAD, "Upload notes", false)
                            .mt_2()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.switch_browser(true, window, cx)
                            })),
                    )
                },
            );
            screen = screen.child(rows.child(content).overflow_hidden());
        } else {
            let mut list = rows;
            for (i, entry) in locals.into_iter().enumerate().skip(page * PAGE).take(PAGE) {
                list = list.child(self.local_row(entry, i, layout, cx));
            }
            for file in files.into_iter().skip(page * PAGE).take(PAGE) {
                list = list.child(self.server_row(file, layout, cx));
            }
            screen = screen.child(
                list.overflow_y_scrollbar()
                    .id(("server-rows", page * 2 + usize::from(local))),
            );
        }
        if selected > 0 {
            screen = screen.child(self.selection_bar(selected, matching, layout, cx));
        }
        if (pages > 1 && !layout.dense) || (selected == 0 && !layout.short) {
            let footer = h_flex()
                .w_full()
                .flex_none()
                .gap_2()
                .items_center()
                .py_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(caption(
                    format!("{count} note{}", if count == 1 { "" } else { "s" }),
                    cx,
                ))
                .child(div().flex_1());
            screen =
                screen.child(footer.when(pages > 1, |bar| bar.child(self.pager(page, pages, cx))));
        }
        screen.into_any_element()
    }

    fn pager(&self, page: usize, pages: usize, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_1()
            .items_center()
            .child(
                Button::new("prev")
                    .ghost()
                    .icon(IconName::ChevronLeft)
                    .accessibility_label("Previous page")
                    .disabled(page == 0)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.cloud.page = page.saturating_sub(1);
                        cx.notify();
                    })),
            )
            .child(caption(format!("{} / {pages}", page + 1), cx))
            .child(
                Button::new("next")
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .accessibility_label("Next page")
                    .disabled(page + 1 >= pages)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.cloud.page = page + 1;
                        cx.notify();
                    })),
            )
    }

    fn selection_bar(
        &self,
        selected: usize,
        matching: usize,
        layout: Layout,
        cx: &mut Context<Self>,
    ) -> Div {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some();
        let (icon, label) = if cloud.local {
            (IconName::CopyPlus, "Save as new")
        } else {
            (IconName::CloudDownload, "Download copies")
        };
        h_flex()
            .w_full()
            .flex_none()
            .items_center()
            .gap_2()
            .p_2()
            .mb_1()
            .rounded_lg()
            .bg(cx.theme().accent)
            .child(selection_count(selected, matching, layout, cx))
            .child(
                action("clear-selection", IconName::X, "Clear", layout.width < 32.)
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener(|app, _, _, cx| {
                        if app.cloud.local {
                            app.cloud.uploads.clear()
                        } else {
                            app.cloud.downloads.clear()
                        }
                        cx.notify();
                    })),
            )
            .child(
                action("transfer-selected", icon, label, layout.width < 25.)
                    .when(layout.width < 25., |b| {
                        b.w_auto()
                            .label(if cloud.local {
                                "Save as new"
                            } else {
                                "Download"
                            })
                            .px_2()
                    })
                    .primary()
                    .disabled(busy || cloud.stale)
                    .on_click(cx.listener(|app, _, _, cx| app.batch(false, cx))),
            )
    }

    fn local_row(
        &self,
        entry: &crate::recent::Recent,
        i: usize,
        layout: Layout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some() || cloud.stale;
        let path = &entry.folder;
        let linked = cloud.links.contains_key(path);
        let version = cloud.current(path).cloned();
        let (status, color) = if let Some(v) = &version {
            (
                format!("Linked · v{} · {}", v.rev, entry.counts()),
                cx.theme().success,
            )
        } else if let Some(v) = cloud.linked(path) {
            let message = if cloud.stale {
                "Refresh to check version".into()
            } else if let Some(f) = cloud.files.iter().find(|f| f.version.id == v.id) {
                format!(
                    "Local v{} · Server v{} · Update blocked",
                    v.rev, f.version.rev
                )
            } else {
                "Server note missing · Local copy kept".into()
            };
            (message, cx.theme().danger)
        } else if linked {
            (
                "Linked to another server".into(),
                cx.theme().muted_foreground,
            )
        } else {
            (
                format!("Local only · {}", entry.counts()),
                cx.theme().muted_foreground,
            )
        };
        let weak = cx.weak_entity();
        let folder = path.clone();
        let title = entry.shown_title();
        let checked = cloud.uploads.contains(path);
        let pick = Checkbox::new(("pick-local", i))
            .checked(checked)
            .disabled(busy)
            .accessibility_label(format!("Select {title}"))
            .on_change(move |checked, _, cx| {
                let _ = weak.update(cx, |app, cx| {
                    if *checked {
                        app.cloud.uploads.insert(folder.clone());
                    } else {
                        app.cloud.uploads.remove(&folder);
                    }
                    cx.notify();
                });
            });
        let mut row = note_row(checked, layout, cx)
            .id(("local-row", i))
            .child(pick)
            .when(layout.width >= 30., |row| {
                row.child(local_mark(entry.document.is_some(), false, cx))
            })
            .child(note_name(title.clone(), status, color));
        if let Some(v) = version {
            let folder = path.clone();
            let title = title.clone();
            let edit_path = path.clone();
            row = row
                .child(
                    action(
                        ("edit-local", i),
                        IconName::PencilLine,
                        "Edit",
                        layout.width < 44.,
                    )
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.start_server_editor(edit_path.clone(), cx)
                    })),
                )
                .child(
                    action(
                        ("push", i),
                        icons::UPLOAD,
                        "Save to server",
                        layout.width < 36.,
                    )
                    .tooltip("Save changes to the linked server note")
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
        let upload = if linked {
            action(
                ("upload", i),
                IconName::CopyPlus,
                "Save as new",
                layout.width < 48.,
            )
            .ghost()
            .tooltip("Save as new and link this local note to the new server copy")
        } else {
            action(
                ("upload", i),
                icons::UPLOAD,
                "Save to server",
                layout.width < 32.,
            )
            .tooltip("Save this local note to the server")
        };
        row.child(
            upload
                .disabled(busy)
                .on_click(cx.listener(move |app, _, _, cx| {
                    if linked {
                        app.cloud.editing = Some(Edit::NewCopy(folder.clone(), title.clone()));
                        app.cloud.focus_pending = true;
                        cx.notify();
                    } else {
                        app.transfer(Task::Upload(folder.clone(), title.clone(), None), cx)
                    }
                })),
        )
        .into_any_element()
    }

    fn server_row(&self, file: &File, layout: Layout, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let busy = cloud.pending.is_some() || cloud.stale;
        let id = &file.version.id;
        let linked = cloud.working_copy(&file.version).is_some();
        let checked = cloud.downloads.contains(id);
        let weak = cx.weak_entity();
        let key = id.clone();
        let pick = Checkbox::new(ElementId::Name(format!("pick-{id}").into()))
            .checked(checked)
            .disabled(busy)
            .accessibility_label(format!("Select {}", file.title))
            .on_change(move |checked, _, cx| {
                let _ = weak.update(cx, |app, cx| {
                    if *checked {
                        app.cloud.downloads.insert(key.clone());
                    } else {
                        app.cloud.downloads.remove(&key);
                    }
                    cx.notify();
                });
            });
        let description = format!(
            "{}v{}  ·  {}  ·  {}",
            if linked { "Linked  ·  " } else { "" },
            file.version.rev,
            size_label(file.size),
            id.chars().take(8).collect::<String>()
        );
        let open = file.clone();
        let download = file.clone();
        let weak = cx.weak_entity();
        let item = file.clone();
        let more = Button::new(ElementId::Name(format!("more-{id}").into()))
            .icon(IconName::Ellipsis)
            .ghost()
            .tooltip("Rename or delete")
            .accessibility_label(format!("Actions for {}", file.title))
            .disabled(busy)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = menu;
                for (label, icon, delete) in [
                    ("Rename", IconName::PencilLine, false),
                    ("Delete", IconName::Trash, true),
                ] {
                    let app = weak.clone();
                    let file = item.clone();
                    let option =
                        PopupMenuItem::new(label)
                            .icon(icon)
                            .on_click(move |_, window, cx| {
                                let _ = app.update(cx, |app, cx| {
                                    if app.cloud.pending.is_some() || app.cloud.stale {
                                        return;
                                    }
                                    if delete {
                                        app.cloud.editing =
                                            Some(Edit::Delete(file.version.clone()));
                                        app.cloud.focus_pending = true;
                                    } else {
                                        app.cloud.editing =
                                            Some(Edit::Rename(file.version.clone()));
                                        app.cloud.fields.as_ref().unwrap().title.update(
                                            cx,
                                            |f, cx| {
                                                f.set_value(file.title.clone(), window, cx);
                                                f.select_all(window, cx);
                                                f.focus(window, cx);
                                            },
                                        );
                                    }
                                    cx.notify();
                                });
                            });
                    menu = if delete {
                        menu.separator().item(option.danger())
                    } else {
                        menu.item(option)
                    };
                }
                menu
            });
        note_row(checked, layout, cx)
            .id(ElementId::Name(format!("remote-row-{id}").into()))
            .child(pick)
            .when(layout.width >= 30., |row| {
                row.child(if linked {
                    mark(IconName::CloudCheck, cx.theme().success)
                } else {
                    mark(icons::SERVER, cx.theme().primary)
                })
            })
            .child(note_name(
                file.title.clone(),
                description,
                if linked {
                    cx.theme().success
                } else {
                    cx.theme().muted_foreground
                },
            ))
            .child(
                action(
                    ElementId::Name(format!("open-{id}").into()),
                    IconName::BookOpen,
                    if linked { "Resume" } else { "Open" },
                    layout.width < 25.,
                )
                .disabled(busy)
                .on_click(cx.listener(move |app, _, _, cx| app.open_remote(open.clone(), cx))),
            )
            .child(
                action(
                    ElementId::Name(format!("get-{id}").into()),
                    IconName::CloudDownload,
                    "Download copy",
                    layout.width < 42.,
                )
                .ghost()
                .tooltip("Download a separate copy to this computer")
                .disabled(busy)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.transfer(Task::Download(download.clone()), cx)
                })),
            )
            .child(more)
            .into_any_element()
    }
}

fn note_row(checked: bool, layout: Layout, cx: &App) -> Div {
    h_flex()
        .w_full()
        .flex_none()
        .items_center()
        .h(rems(4.5))
        .gap(if layout.width < 32. {
            rems(0.35)
        } else {
            rems(0.85)
        })
        .px(if layout.width < 32. {
            rems(0.25)
        } else {
            rems(0.75)
        })
        .rounded_lg()
        .when(checked, |r| r.bg(cx.theme().accent))
        .when(!checked, |r| r.hover(|s| s.bg(cx.theme().list_hover)))
}

fn note_name(title: String, status: String, color: Hsla) -> impl IntoElement {
    let full = format!("{title} · {status}");
    v_flex()
        .id("note-info")
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(heading(title).w_full().truncate())
        .child(
            Label::new(status)
                .text_sm()
                .w_full()
                .truncate()
                .text_color(color),
        )
}

fn centered(form: Div, id: &'static str) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .child(div().flex_1().min_h_2())
        .child(form)
        .child(div().flex_1().min_h_2())
        .overflow_y_scrollbar()
        .id(id)
        .into_any_element()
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
