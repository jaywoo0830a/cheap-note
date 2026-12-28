//! Server library. Transfers continue when the user returns to local notes.
mod api;
mod view;

use super::{NoteApp, SaveTrigger};
use crate::{note, recent};
use api::{Conflict, File, Link, Outcome, Progress, Session, Task, Unauthorized, Version};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::PathBuf,
    time::Duration,
};

struct Fields {
    address: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    title: Entity<InputState>,
    search: Entity<InputState>,
    _events: Vec<Subscription>,
}

#[derive(Clone)]
enum Edit {
    Delete(Version),
    Rename(Version),
    Create,
    NewCopy(PathBuf, String),
    UploadCopies,
}

#[derive(Default)]
pub(super) struct Cloud {
    pub open: bool,
    pending: Option<Progress>,
    fields: Option<Fields>,
    session: Option<Session>,
    files: Vec<File>,
    status: String,
    error: bool,
    stale: bool,
    conflict: bool,
    remember: bool,
    editing: Option<Edit>,
    pub(super) editor: Option<PathBuf>,
    local: bool,
    links: HashMap<PathBuf, Link>,
    uploads: BTreeSet<PathBuf>,
    downloads: BTreeSet<String>,
    queue: VecDeque<Task>,
    stopping: bool,
    total: usize,
    opening: bool,
    focus_pending: bool,
    reset_search: bool,
    page: usize,
    focus: Option<FocusHandle>,
}

fn address_path() -> PathBuf {
    recent::path().with_file_name("server-address.txt")
}

impl Cloud {
    pub(super) fn browser(&self) -> Option<bool> {
        self.open.then_some(self.local)
    }

    pub(super) fn file_count(&self) -> Option<usize> {
        self.session
            .as_ref()
            .filter(|_| !self.stale)
            .map(|_| self.files.len())
    }

    pub(super) fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<NoteApp>) {
        if std::mem::take(&mut self.reset_search) {
            self.fields
                .as_ref()
                .unwrap()
                .search
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        if std::mem::take(&mut self.focus_pending) {
            if let Some(handle) = &self.focus {
                handle.focus(window, cx);
            }
        }
    }

    fn notice(&mut self, message: impl Into<String>, error: bool) {
        self.status = message.into();
        self.error = error;
    }

    fn needs_upload_review(&self) -> bool {
        self.uploads.len() > 1 || self.uploads.iter().any(|p| self.links.contains_key(p))
    }

    fn linked(&self, path: &std::path::Path) -> Option<&Version> {
        let link = self.links.get(path)?;
        (self.session.as_ref()?.origin == link.origin).then_some(&link.version)
    }

    fn current(&self, path: &std::path::Path) -> Option<&Version> {
        let version = self.linked(path)?;
        (!self.stale && self.files.iter().any(|f| &f.version == version)).then_some(version)
    }

    fn working_copy(&self, version: &Version) -> Option<&PathBuf> {
        self.links
            .iter()
            .filter(|(_, l)| {
                &l.version == version && self.session.as_ref().is_some_and(|s| s.origin == l.origin)
            })
            .map(|(path, _)| path)
            .min()
    }

    // A job leaves the selection only after success. A stop applies at the next file boundary.
    fn finish_item(&mut self, complete: bool) -> Option<Task> {
        if complete && !self.stopping {
            if let Some(next) = self.queue.pop_front() {
                return Some(next);
            }
        }
        if self.total > 1 {
            let done = self.total - self.queue.len() - usize::from(!complete);
            if !complete {
                self.notice(
                    format!("{done} of {} complete. {}", self.total, self.status),
                    true,
                );
            } else if self.stopping {
                self.notice(
                    format!(
                        "Stopped after {done} of {}. Remaining notes are still selected.",
                        self.total
                    ),
                    false,
                );
            } else {
                self.notice(format!("Transferred {done} notes."), false);
            }
        }
        self.queue.clear();
        self.total = 0;
        self.stopping = false;
        None
    }

    fn description(&self) -> String {
        let Some(progress) = &self.pending else {
            return self.status.clone();
        };
        let (done, total) = progress.counts();
        if total == 0 {
            return self.status.clone();
        }
        if done >= total {
            return format!("{} · Finishing…", self.status);
        }
        format!(
            "{}  {}%  ·  {:.1} / {:.1} MiB",
            self.status,
            100 * done / total,
            done as f64 / 1048576.,
            total as f64 / 1048576.
        )
    }

    fn clear_account(&mut self) {
        self.opening = false;
        self.uploads.clear();
        self.downloads.clear();
        self.links.clear();
        self.local = false;
        self.session = None;
        self.files.clear();
        self.page = 0;
        self.stale = false;
        self.conflict = false;
        self.editing = None;
    }

    fn store_address(&self) -> std::io::Result<()> {
        let path = address_path();
        if self.remember {
            if let Some(session) = &self.session {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, &session.origin)?;
            }
        } else if path.exists() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
}

impl NoteApp {
    fn create_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = std::fs::read_to_string(address_path())
            .ok()
            .and_then(|s| api::origin(&s).ok());
        self.cloud.remember = saved.is_some();
        let address = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("notes.example.com")
                .default_value(saved.unwrap_or_default())
        });
        let username = cx.new(|cx| InputState::new(window, cx).placeholder("Username"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Note name"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search notes"));
        let mut events = Vec::new();
        for (i, field) in [&address, &username, &password, &title, &search]
            .into_iter()
            .enumerate()
        {
            events.push(cx.subscribe_in(
                field,
                window,
                move |app, _, event: &InputEvent, window, cx| {
                    if !app.cloud.open {
                        return;
                    }
                    if i == 4 && matches!(event, InputEvent::Change) {
                        app.cloud.page = 0;
                        app.cloud.editing = None;
                        cx.notify();
                    }
                    if matches!(event, InputEvent::PressEnter { .. }) && app.cloud.pending.is_none()
                    {
                        let fields = app.cloud.fields.as_ref().unwrap();
                        match i {
                            0 => fields.username.update(cx, |f, cx| f.focus(window, cx)),
                            1 => fields.password.update(cx, |f, cx| f.focus(window, cx)),
                            2 if app.cloud.session.is_none() => app.sign_in(window, cx),
                            3 if matches!(
                                app.cloud.editing,
                                Some(Edit::Rename(_) | Edit::Create)
                            ) =>
                            {
                                app.confirm_cloud(cx)
                            }
                            _ => {}
                        }
                    }
                },
            ));
        }
        self.cloud.focus = Some(cx.focus_handle());
        self.cloud.fields = Some(Fields {
            address,
            username,
            password,
            title,
            search,
            _events: events,
        });
    }

    pub(crate) fn show_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browse_server(self.home.ticked_count(cx) > 0, window, cx);
    }

    /// A navigation click chooses the destination explicitly. Entering from
    /// Home also seeds the upload selection, without starting any transfers.
    pub(super) fn browse_server(
        &mut self,
        local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cloud.open {
            self.switch_browser(local, window, cx);
            return;
        }
        if self.cloud.fields.is_none() {
            self.create_fields(window, cx)
        }
        self.cloud.open = true;
        self.cloud.local = local;
        if self.cloud.pending.is_none() {
            self.cloud.uploads = self.home.ticked(cx).into_iter().collect();
            self.cloud.downloads.clear();
            self.cloud.page = 0;
            self.cloud
                .fields
                .as_ref()
                .unwrap()
                .search
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.cloud.focus.as_ref().unwrap().focus(window, cx);
        if self.cloud.pending.is_none() {
            if self.cloud.session.is_some() {
                self.transfer(Task::Refresh, cx);
            } else {
                let f = self.cloud.fields.as_ref().unwrap();
                let first = if f.address.read(cx).value().is_empty() {
                    &f.address
                } else {
                    &f.username
                };
                first.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        cx.notify();
    }

    pub(super) fn local_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud.open = false;
        self.cloud.focus_pending = false;
        self.cloud.opening = false;
        self.cloud.editing = None;
        self.cloud
            .fields
            .as_ref()
            .unwrap()
            .password
            .update(cx, |p, cx| p.set_value("", window, cx));
        self.home.show();
        cx.notify();
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud.pending.is_some() {
            return;
        }
        let fields = self.cloud.fields.as_ref().unwrap();
        let username = fields.username.read(cx).value().trim().to_string();
        let password = fields.password.read(cx).value().to_string();
        let address = match api::origin(&fields.address.read(cx).value()) {
            Ok(a) => a,
            Err(e) => {
                self.cloud.notice(e.to_string(), true);
                cx.notify();
                return;
            }
        };
        if username.is_empty() || password.is_empty() {
            self.cloud.notice("Enter your username and password.", true);
            cx.notify();
            return;
        }
        fields
            .address
            .update(cx, |f, cx| f.set_value(address.clone(), window, cx));
        fields
            .password
            .update(cx, |f, cx| f.set_value("", window, cx));
        fields
            .search
            .update(cx, |f, cx| f.set_value("", window, cx));
        self.cloud.focus.as_ref().unwrap().focus(window, cx);
        self.transfer(Task::Login(address, username, password), cx);
    }

    fn switch_browser(&mut self, local: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud.local == local {
            if self.cloud.editing.is_some() {
                self.cancel_cloud_edit(cx);
            }
            return;
        }
        self.cloud.local = local;
        self.cloud.focus_pending = self.cloud.session.is_some();
        self.cloud.page = 0;
        self.cloud.editing = None;
        self.cloud
            .fields
            .as_ref()
            .unwrap()
            .search
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn begin_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud.stale || self.cloud.pending.is_some() {
            return;
        }
        self.switch_browser(false, window, cx);
        self.cloud.focus_pending = false;
        self.cloud.editing = Some(Edit::Create);
        self.cloud
            .fields
            .as_ref()
            .unwrap()
            .title
            .update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.focus(window, cx);
            });
        cx.notify();
    }

    fn batch(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        if self.cloud.pending.is_some() || self.cloud.stale {
            return;
        }
        let mut tasks: VecDeque<_> = if self.cloud.local {
            if !confirmed && self.cloud.needs_upload_review() {
                self.cloud.editing = Some(Edit::UploadCopies);
                self.cloud.focus_pending = true;
                cx.notify();
                return;
            }
            self.home
                .entries()
                .iter()
                .filter(|e| !e.gone && self.cloud.uploads.contains(&e.folder))
                .map(|e| Task::Upload(e.folder.clone(), e.shown_title(), None))
                .collect()
        } else {
            self.cloud
                .files
                .iter()
                .filter(|f| self.cloud.downloads.contains(&f.version.id))
                .cloned()
                .map(Task::Download)
                .collect()
        };
        if let Some(first) = tasks.pop_front() {
            self.cloud.total = tasks.len() + 1;
            self.cloud.stopping = false;
            self.cloud.queue = tasks;
            self.transfer(first, cx);
        }
    }

    fn open_remote(&mut self, file: File, cx: &mut Context<Self>) {
        let path = self
            .home
            .entries()
            .iter()
            .find(|e| !e.gone && self.cloud.current(&e.folder) == Some(&file.version))
            .map(|e| e.folder.clone());
        if let Some(path) = path.filter(|p| p.join(note::NOTE_DB).is_file()) {
            self.start_server_editor(path, cx);
        } else {
            self.cloud.opening = true;
            self.transfer(Task::Download(file), cx);
        }
    }

    fn start_server_editor(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let opened = if self.note.as_ref().is_some_and(|n| n.dir() == path) {
            self.home.hide();
            self.publish_cursor();
            Ok(String::new())
        } else {
            let source = self
                .home
                .entries()
                .iter()
                .find(|e| e.folder == path)
                .and_then(|e| e.source.clone());
            self.open_folder(&path, source.as_deref())
        };
        match opened {
            Ok(_) => {
                self.cloud.editor = Some(path);
                self.cloud.open = false;
                self.message = "Local working copy · Save to server to publish edits".into();
            }
            Err(e) => self.cloud.notice(format!("Cannot open note: {e}"), true),
        }
        self.touch_status();
        cx.notify();
    }

    pub(super) fn return_from_server_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.cloud.editor.take() {
            self.cloud.open = true;
            self.cloud.focus_pending = true;
            // Resume the list the editor was opened from, including its search
            // and page. Only a conflict needs the local recovery actions.
            if !self.cloud.local && self.cloud.current(&folder).is_none() {
                self.cloud.local = true;
                self.cloud.page = 0;
                self.cloud.reset_search = true;
            }
            self.cloud.editing = None;
            if self.cloud.pending.is_none() && !self.cloud.error {
                self.cloud.notice(
                    "Edits stay on this computer until you save to the server.",
                    false,
                );
            }
            cx.notify();
        }
    }

    pub(super) fn save_server_note(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.cloud.editor.clone() else {
            return;
        };
        if self.cloud.pending.is_some() {
            return;
        }
        if let Some(version) = self.cloud.current(&folder).cloned() {
            let title = if self.note_title.trim().is_empty() {
                self.cloud
                    .files
                    .iter()
                    .find(|f| f.version == version)
                    .map(|f| f.title.clone())
                    .unwrap_or_else(|| "Untitled".into())
            } else {
                self.note_title.clone()
            };
            self.transfer(Task::Upload(folder, title, Some(version)), cx);
        } else {
            self.cloud.notice(
                "Your local work is safe. Refresh and check the server version before saving.",
                true,
            );
            self.show_home(cx);
        }
    }

    fn confirm_cloud(&mut self, cx: &mut Context<Self>) {
        match self.cloud.editing.clone() {
            Some(Edit::NewCopy(path, title)) => self.transfer(Task::Upload(path, title, None), cx),
            Some(Edit::UploadCopies) => self.batch(true, cx),
            Some(Edit::Delete(v)) => self.transfer(Task::Delete(v), cx),
            Some(edit @ (Edit::Rename(_) | Edit::Create)) => {
                let title = self
                    .cloud
                    .fields
                    .as_ref()
                    .unwrap()
                    .title
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                if title.is_empty()
                    || title.chars().count() > 256
                    || title.chars().any(char::is_control)
                {
                    self.cloud
                        .notice("Enter a name with 1–256 printable characters.", true);
                    cx.notify();
                    return;
                }
                if let Edit::Rename(v) = edit {
                    self.transfer(Task::Rename(v, title), cx)
                } else {
                    self.cloud.opening = true;
                    self.cloud.reset_search = true;
                    self.cloud.page = 0;
                    self.transfer(Task::Create(title), cx)
                }
            }
            None => {}
        }
    }

    fn transfer(&mut self, task: Task, cx: &mut Context<Self>) {
        if self.cloud.pending.is_some() {
            return;
        }
        let progress = Progress::default();
        self.cloud.pending = Some(progress.clone());
        let label = match &task {
            Task::Login(..) => "Signing in…".into(),
            Task::Logout => "Signing out…".into(),
            Task::Refresh => "Refreshing library…".into(),
            Task::Create(title) => format!("Creating {title}…"),
            Task::Download(file) => format!("Downloading {}…", file.title),
            Task::Upload(_, title, _) => format!("Saving {title}…"),
            Task::Rename(..) => "Renaming…".into(),
            Task::Delete(_) => "Deleting…".into(),
        };
        let total = self.cloud.total;
        let message = if total > 1 {
            format!("{} of {total}  ·  {label}", total - self.cloud.queue.len())
        } else {
            label
        };
        self.cloud.notice(message, false);
        if self.cloud.editor.is_some() {
            self.message = self.cloud.status.clone();
            self.touch_status();
        }
        let session = self.cloud.session.clone();
        let logout = matches!(task, Task::Logout);
        let login = matches!(task, Task::Login(..));
        let downloaded = if let Task::Download(f) = &task {
            Some(f.version.id.clone())
        } else {
            None
        };
        let uploaded = if let Task::Upload(path, ..) = &task {
            Some(path.clone())
        } else {
            None
        };
        let fence = if uploaded
            .as_deref()
            .is_some_and(|path| self.note.as_ref().is_some_and(|n| n.dir() == path))
        {
            self.persist(std::time::Instant::now(), SaveTrigger::Flush);
            self.writer.as_ref().map(|w| w.before_read())
        } else {
            None
        };
        if uploaded.is_some() || downloaded.is_some() {
            let watch = progress.clone();
            cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if !this
                    .update(cx, |app, cx| {
                        if app.home_is_open() {
                            cx.notify()
                        }
                        app.cloud.pending.as_ref().is_some_and(|p| p.same(&watch))
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            })
            .detach();
        }
        let reload_links = login || matches!(task, Task::Refresh);
        let folders: Vec<_> = if reload_links {
            self.home
                .entries()
                .iter()
                .filter(|e| !e.gone)
                .map(|e| e.folder.clone())
                .collect()
        } else {
            Vec::new()
        };
        self.cloud.editing = None;
        self.cloud.focus_pending = self.cloud.open;
        let completion = Completion {
            logout,
            login,
            reload_links,
            uploaded,
            downloaded,
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (result, links) = cx
                .background_executor()
                .spawn(async move {
                    let result = (|| -> anyhow::Result<Outcome> {
                        if let Some(fence) = fence {
                            fence
                                .recv_timeout(Duration::from_secs(30))?
                                .map_err(anyhow::Error::msg)?;
                        }
                        api::execute(session, task, &note::root(), &progress)
                    })();
                    let links = folders
                        .into_iter()
                        .filter_map(|p| Some((p.clone(), api::link(&p)?)))
                        .collect::<HashMap<_, _>>();
                    (result, links)
                })
                .await;
            this.update(cx, |app, cx| {
                app.finish_transfer(completion, result, links, cx);
            })
            .ok();
        })
        .detach();
    }

    fn finish_transfer(
        &mut self,
        completion: Completion,
        result: anyhow::Result<Outcome>,
        links: HashMap<PathBuf, Link>,
        cx: &mut Context<Self>,
    ) {
        let Completion {
            logout,
            login,
            reload_links,
            uploaded,
            downloaded,
        } = completion;
        let cloud = &mut self.cloud;
        cloud.pending = None;
        let opening = std::mem::take(&mut cloud.opening) && cloud.open;
        let mut open_path = None;
        let mut refresh = false;
        let mut complete = false;
        if logout || result.as_ref().is_err_and(|e| e.is::<Unauthorized>()) {
            cloud.clear_account();
        }
        if reload_links && result.is_ok() {
            cloud.links = links;
        }
        let upload_acknowledged = uploaded.is_some() && matches!(result, Ok(Outcome::Stale(..)));
        match result {
            Ok(Outcome::SignedOut) => cloud.notice(
                "Signed out. Downloaded notes remain on this computer.",
                false,
            ),
            Ok(Outcome::Library(session, files, status)) => {
                cloud.session = Some(session);
                cloud
                    .downloads
                    .retain(|id| files.iter().any(|f| &f.version.id == id));
                cloud.files = files;
                cloud.stale = false;
                complete = true;
                if cloud.conflict {
                    cloud.conflict = false;
                    cloud.notice("Server version changed. Your edits are local. Upload as a new note or open the latest server version.",true);
                } else if uploaded.is_some() {
                    cloud.notice("Saved to server. Later edits need another save.", false);
                } else {
                    cloud.notice(status, false)
                }
            }
            Ok(Outcome::Stale(session, status)) => {
                cloud.session = Some(session);
                cloud.stale = true;
                cloud.notice(status, true);
            }
            Ok(outcome @ (Outcome::Created(..) | Outcome::Downloaded(_))) => {
                let entry = match outcome {
                    Outcome::Created(entry, file) => {
                        cloud.files.insert(0, file);
                        entry
                    }
                    Outcome::Downloaded(entry) => entry,
                    _ => unreachable!(),
                };
                let path = entry.folder.clone();
                let title = entry.shown_title();
                if let Some(link) = api::link(&path) {
                    cloud.links.insert(path.clone(), link);
                }
                if let Some(id) = downloaded {
                    cloud.downloads.remove(&id);
                }
                match self.home.record(entry) {
                    Ok(()) => {
                        complete = true;
                        cloud.notice(format!("{title} saved on this computer."), false);
                        if opening {
                            open_path = Some(path);
                        }
                    }
                    Err(e) => cloud.notice(
                        format!("Saved locally but could not update the list: {e}"),
                        true,
                    ),
                }
            }
            Err(error) => {
                if error.is::<Conflict>() {
                    cloud.stale = true;
                    cloud.conflict = true;
                    refresh = true;
                } else if error.is::<Unauthorized>() {
                    cloud.notice(
                        if login {
                            "Check your username and password."
                        } else {
                            "Session expired. Sign in to continue."
                        },
                        true,
                    );
                } else if logout {
                    cloud.notice(
                        "Signed out locally. Server session could not be revoked.",
                        true,
                    );
                } else {
                    cloud.stale = cloud.session.is_some();
                    cloud.notice(format!("{error:#}"), true);
                }
            }
        }
        if login && cloud.session.is_some() && cloud.store_address().is_err() {
            cloud.notice("Signed in but could not save the address preference.", true);
        }
        if let Some(path) = uploaded {
            let committed = complete || upload_acknowledged;
            if let Some(link) = api::link(&path) {
                cloud.links.insert(path.clone(), link);
            }
            if committed {
                cloud.uploads.remove(&path);
                self.home.set_ticked(&path, false, cx);
            }
        }
        let next = cloud.finish_item(complete);
        if !cloud.open && !cloud.status.is_empty() {
            self.message = cloud.status.clone();
        }
        if let Some(path) = open_path {
            self.start_server_editor(path, cx);
        } else if refresh {
            self.transfer(Task::Refresh, cx);
        } else if let Some(task) = next {
            self.transfer(task, cx);
        } else if self.cloud.error && self.cloud.editor.is_some() {
            self.show_home(cx);
        }
        self.touch_status();
        cx.notify();
    }
}
struct Completion {
    login: bool,
    logout: bool,
    reload_links: bool,
    uploaded: Option<PathBuf>,
    downloaded: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{Cloud, Link, Task, Version};

    #[test]
    fn multiple_notes_and_linked_copies_require_upload_review() {
        let mut cloud = Cloud::default();
        cloud.uploads.insert("first".into());
        assert!(!cloud.needs_upload_review());
        cloud.uploads.insert("second".into());
        assert!(cloud.needs_upload_review());
        cloud.uploads.remove(std::path::Path::new("second"));
        cloud.links.insert(
            "first".into(),
            Link {
                origin: "https://notes.example.com".into(),
                version: Version {
                    id: "one".into(),
                    rev: 1,
                },
            },
        );
        assert!(cloud.needs_upload_review());
    }

    #[test]
    fn stop_after_current_keeps_unfinished_selection() {
        let mut cloud = Cloud {
            total: 3,
            queue: [Task::Refresh, Task::Refresh].into(),
            ..Default::default()
        };
        cloud.downloads.insert("pending".into());
        assert!(cloud.finish_item(true).is_some());
        cloud.stopping = true;
        assert!(cloud.finish_item(true).is_none());
        assert!(cloud.downloads.contains("pending"));
        assert!(cloud.status.contains("2 of 3"));
        assert!(cloud.queue.is_empty());
        assert!(!cloud.stopping);
    }
    #[test]
    fn failed_batch_does_not_start_next_file() {
        let mut cloud = Cloud {
            total: 3,
            queue: [Task::Refresh].into(),
            ..Default::default()
        };
        cloud.notice("Link interrupted", true);
        assert!(cloud.finish_item(false).is_none());
        assert_eq!(cloud.status, "1 of 3 complete. Link interrupted");
        assert!(cloud.error);
    }
}
