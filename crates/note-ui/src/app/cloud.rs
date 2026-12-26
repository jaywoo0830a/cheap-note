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
use std::{path::PathBuf, time::Duration};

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
    NewCopy,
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
    selected: Option<(PathBuf, String, Option<Link>)>,
    page: usize,
    focus: Option<FocusHandle>,
}

fn address_path() -> PathBuf {
    recent::path().with_file_name("server-address.txt")
}

impl Cloud {
    fn notice(&mut self, message: impl Into<String>, error: bool) {
        self.status = message.into();
        self.error = error;
    }

    fn can_update(&self) -> bool {
        let Some((_, _, Some(link))) = &self.selected else {
            return false;
        };
        !self.stale
            && self
                .session
                .as_ref()
                .is_some_and(|s| s.origin == link.origin)
            && self.files.iter().any(|file| file.version == link.version)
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
            return "Finishing transfer…".into();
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search server notes"));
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
                            3 if matches!(app.cloud.editing, Some(Edit::Rename(_))) => {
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
        if self.cloud.fields.is_none() {
            self.create_fields(window, cx)
        }
        self.cloud.open = true;
        self.cloud.selected = match self.home.ticked(cx).as_slice() {
            [folder] => self
                .home
                .entries()
                .iter()
                .find(|e| &e.folder == folder && !e.gone)
                .map(|e| (folder.clone(), e.shown_title(), api::link(folder))),
            _ => None,
        };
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

    fn local_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud.open = false;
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

    fn upload(&mut self, new: bool, cx: &mut Context<Self>) {
        if !new && !self.cloud.can_update() {
            return;
        }
        let Some((folder, title, link)) = &self.cloud.selected else {
            return;
        };
        if new && link.is_some() && !matches!(self.cloud.editing, Some(Edit::NewCopy)) {
            self.cloud.editing = Some(Edit::NewCopy);
            cx.notify();
            return;
        }
        let expected = if new {
            None
        } else {
            link.as_ref().map(|link| link.version.clone())
        };
        self.transfer(Task::Upload(folder.clone(), title.clone(), expected), cx);
    }

    fn confirm_cloud(&mut self, cx: &mut Context<Self>) {
        match self.cloud.editing.clone() {
            Some(Edit::NewCopy) => self.upload(true, cx),
            Some(Edit::Delete(v)) => self.transfer(Task::Delete(v), cx),
            Some(Edit::Rename(v)) => {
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
                self.transfer(Task::Rename(v, title), cx);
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
            Task::Login(..) => "Signing in…",
            Task::Logout => "Signing out…",
            Task::Refresh => "Refreshing notes…",
            Task::Download(_) => "Downloading…",
            Task::Upload(..) => "Uploading…",
            Task::Rename(..) => "Renaming…",
            Task::Delete(_) => "Deleting…",
        };
        self.cloud.notice(label, false);
        let session = self.cloud.session.clone();
        let logout = matches!(task, Task::Logout);
        let login = matches!(task, Task::Login(..));
        let download = matches!(task, Task::Download(_));
        if matches!(task, Task::Upload(..)) {
            self.persist(std::time::Instant::now(), SaveTrigger::Flush);
        }
        if matches!(task, Task::Upload(..) | Task::Download(_)) {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if !this
                    .update(cx, |app, cx| {
                        if app.cloud.open {
                            cx.notify()
                        }
                        app.cloud.pending.is_some()
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            })
            .detach();
        }
        cx.notify();
        cx.spawn(async move |this,cx|{
            let result=cx.background_executor().spawn(async move{
                api::execute(session,task,&note::root(),&progress)
            }).await;
            this.update(cx,|app,cx|{
                let cloud=&mut app.cloud;
                cloud.pending=None;
                let mut refresh=false;
                if logout || result.as_ref().is_err_and(|e|e.is::<Unauthorized>()){
                    cloud.clear_account();
                }
                match result {
                    Ok(Outcome::SignedOut)=>cloud.notice("Signed out on this computer.",false),
                    Ok(Outcome::Library(session,files,status))=>{
                        cloud.session=Some(session);
                        cloud.files=files;
                        cloud.stale=false;
                        cloud.editing=None;
                        if cloud.conflict {
                            cloud.conflict=false;
                            cloud.notice("The server copy changed or was deleted. Your local note is safe. Review the refreshed list.",true);
                        }else{cloud.notice(status,false);}
                    }
                    Ok(Outcome::Stale(session,status))=>{
                        cloud.session=Some(session);
                        cloud.stale=true;
                        cloud.editing=None;
                        cloud.notice(status,true);
                    }
                    Ok(Outcome::Downloaded(entry))=>{
                        let path=entry.folder.clone();
                        let result=app.home.record(entry);
                        if cloud.open {
                            app.home.clear_ticks(cx);
                            app.home.reveal(&path);
                            app.home.show();
                            cloud.open=false;
                        }
                        cloud.notice("Downloaded a new local copy.",false);
                        app.message=match result{
                            Ok(())=>cloud.status.clone(),
                            Err(e)=>format!("Downloaded, but could not save recent notes: {e}"),
                        };
                    }
                    Err(error)=>{
                        if error.is::<Conflict>() {
                            cloud.editing=None;
                            cloud.stale=true;
                            cloud.conflict=true;
                            refresh=true;
                        }else if error.is::<Unauthorized>(){
                            cloud.notice(if login {"Check your username and password."}else{"Session expired. Sign in to continue."},true);
                        }else if logout{
                            cloud.notice("Signed out locally. Server session could not be revoked.",true);
                        }else{
                            cloud.stale=cloud.session.is_some();
                            cloud.notice(format!("{error:#}"),true);
                            if download && !cloud.open {app.message=cloud.status.clone();}
                        }
                    }
                }
                if login && cloud.session.is_some() && cloud.store_address().is_err(){
                    cloud.notice("Signed in, but could not save the server preference.",true);
                }
                if let Some((folder,_,link))=&mut cloud.selected {
                    *link=api::link(folder);
                }
                if !cloud.open && !cloud.status.is_empty() && !download{app.message=cloud.status.clone();}
                if refresh {
                    app.transfer(Task::Refresh,cx);
                    app.cloud.notice("Server changed. Refreshing…",true);
                }else if cloud.stale {
                    cloud.editing=None;
                }
                cx.notify();
            }).ok();
        }).detach();
    }
}
