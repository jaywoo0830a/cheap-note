//! Manual, revision-checked transfers of ordinary single-note exports.
use crate::{
    note,
    recent::{self, Recent},
};
use anyhow::{bail, ensure, Context as _, Result};
use reqwest::{
    blocking::{Client, RequestBuilder, Response},
    redirect::Policy,
    Url,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Version {
    pub id: String,
    pub rev: u64,
}

#[derive(Clone, Deserialize)]
pub(super) struct File {
    #[serde(flatten)]
    pub version: Version,
    pub title: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize)]
struct Link {
    origin: String,
    version: Version,
}

#[derive(Clone)]
pub(super) struct Session {
    pub origin: String,
    pub username: String,
    token: String,
}

pub(super) enum Task {
    Login(String, String, String),
    Refresh,
    Logout,
    Upload(PathBuf, String, bool),
    Download(File),
    Rename(Version, String),
    Delete(Version),
}

pub(super) enum Outcome {
    Library(Session, Vec<File>, String),
    Downloaded(Recent),
    SignedOut,
}

fn origin(address: &str) -> Result<String> {
    let url = Url::parse(address.trim())?;
    ensure!(
        url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.host().is_some(),
        "Enter just the server address, without a path or credentials."
    );
    ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))),
        "Use HTTPS for a remote server."
    );
    Ok(url.origin().ascii_serialization())
}

#[derive(Debug, thiserror::Error)]
#[error("Sign in again. Check your username and password.")]
struct Unauthorized;

fn send(request: RequestBuilder) -> Result<Response> {
    let response = request.send().map_err(|e| e.without_url())?;
    match response.status().as_u16() {
        200 => Ok(response),
        401 => return Err(Unauthorized.into()),
        409 => bail!(
            "Server copy changed or was deleted. Refresh and download a copy, or upload as new."
        ),
        429 => bail!("Wait a second before signing in again."),
        422 => bail!("Invalid or oversized note archive."),
        code => bail!("Server returned HTTP {code}. Check the address, title and file size."),
    }
}

fn endpoint(base: &str, version: &Version) -> Result<String> {
    ensure!(
        version.id.len() == 32 && version.id.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid file ID"
    );
    Ok(format!("{base}/{}", version.id))
}

fn save_link(folder: &Path, server: &str, version: Version) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer(
        &mut tmp,
        &Link {
            origin: server.into(),
            version,
        },
    )?;
    tmp.persist(folder.join(".cheap-note-cloud.json"))?;
    Ok(())
}

fn import(response: Response, file: File, server: &str, root: &Path) -> Result<Recent> {
    let tmp = tempfile::tempdir()?;
    let archive = tmp.path().join("note.zip");
    let limit = 128 * 1024 * 1024;
    let size = std::io::copy(
        &mut response.take(limit + 1),
        &mut fs::File::create(&archive)?,
    )?;
    ensure!(
        size == file.size && size <= limit,
        "Incomplete or oversized download"
    );
    // Stage outside the scanned notes directory. Never unpack over a working copy.
    let parent = root.parent().context("Missing notes directory")?;
    fs::create_dir_all(root)?;
    let stage = tempfile::tempdir_in(parent)?;
    let folder = stage.path().join("note");
    let mut note = note::Note::placed_from(&archive, &folder)?;
    note.store_mut().set_source(None)?;
    note.store_mut().set_title(&file.title)?;
    let document = note.store().facts()?.document;
    drop(note);
    save_link(&folder, server, file.version)?;
    let dest = root.join(format!(
        "cloud-{}",
        stage.path().file_name().unwrap().to_string_lossy()
    ));
    ensure!(!dest.exists(), "Local name already in use");
    fs::rename(folder, &dest)?;
    Ok(Recent::note(
        dest,
        None,
        file.title,
        document,
        recent::now_ms(),
    ))
}

pub(super) fn run(session: Option<Session>, task: Task, root: &Path) -> Result<Outcome> {
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()?;
    let (session, task) = match task {
        Task::Login(address, username, password) => {
            let origin = origin(&address)?;
            #[derive(Deserialize)]
            struct Auth {
                token: String,
            }
            let auth: Auth = send(
                client
                    .post(format!("{origin}/v1/login"))
                    .json(&serde_json::json!({"username":username,"password":password})),
            )?
            .json()?;
            (
                Session {
                    origin,
                    username,
                    token: auth.token,
                },
                Task::Refresh,
            )
        }
        task => (session.context("Sign in first")?, task),
    };
    let base = format!("{}/v1/notes", session.origin);
    let auth = |req: RequestBuilder| req.bearer_auth(&session.token);
    let checked =
        |req: RequestBuilder, v: &Version| auth(req).header("If-Match", format!("\"{}\"", v.rev));
    let message = match task {
        Task::Login(..) => unreachable!(),
        Task::Refresh => "",
        Task::Logout => {
            send(auth(client.post(format!("{}/v1/logout", session.origin))))?;
            return Ok(Outcome::SignedOut);
        }
        Task::Download(file) => {
            let v = &file.version;
            let response = send(checked(client.get(endpoint(&base, v)?), v))?;
            return Ok(Outcome::Downloaded(import(
                response,
                file,
                &session.origin,
                root,
            )?));
        }
        Task::Upload(folder, title, new) => {
            ensure!(
                folder.join(note::NOTE_DB).is_file(),
                "The selected local note is missing."
            );
            let req = if new {
                auth(client.post(&base))
            } else {
                let bytes = fs::read(folder.join(".cheap-note-cloud.json"))
                    .context("No linked server copy. Use Upload as new.")?;
                let link: Link = serde_json::from_slice(&bytes)?;
                ensure!(
                    link.origin == session.origin,
                    "Linked to another server. Use Upload as new."
                );
                checked(client.put(endpoint(&base, &link.version)?), &link.version)
            };
            let tmp = tempfile::tempdir()?;
            let path = tmp.path().join("note.zip");
            note::export_selection(std::slice::from_ref(&folder), &path)?;
            ensure!(
                path.metadata()?.len() <= 128 * 1024 * 1024,
                "Note exceeds 128 MiB"
            );
            let v = send(req.query(&[("title", title)]).body(fs::File::open(path)?))?.json()?;
            save_link(&folder, &session.origin, v)
                .context("Uploaded, but local link failed. Download a new copy.")?;
            "Uploaded"
        }
        Task::Delete(v) => {
            send(checked(client.delete(endpoint(&base, &v)?), &v))?;
            "Deleted from server"
        }
        Task::Rename(v, title) => {
            send(checked(client.patch(endpoint(&base, &v)?), &v).query(&[("title", title)]))?;
            "Renamed. Download the new revision before updating."
        }
    };
    let files = send(auth(client.get(base)))
        .and_then(|r| Ok(r.json()?))
        .with_context(|| format!("{message} · Could not refresh the list"))?;
    Ok(Outcome::Library(session, files, message.into()))
}

use super::{NoteApp, SaveTrigger};
use gpui_kit::{
    base::{h_flex, v_flex},
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputState},
        label::Label,
        ActiveTheme as _,
    },
    *,
};

#[derive(Default)]
pub(super) struct Cloud {
    pub open: bool,
    busy: bool,
    fields: Option<[Entity<InputState>; 4]>,
    session: Option<Session>,
    files: Vec<File>,
    status: String,
    editing: Option<(String, bool)>,
}

impl NoteApp {
    pub(crate) fn show_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud.open = true;
        if self.cloud.fields.is_none() {
            self.cloud.fields = Some([
                cx.new(|cx| InputState::new(window, cx).placeholder("https://notes.example.com")),
                cx.new(|cx| InputState::new(window, cx).placeholder("Username")),
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(true)
                        .placeholder("Password")
                }),
                cx.new(|cx| InputState::new(window, cx).placeholder("New title")),
            ]);
        }
        if self.cloud.session.is_some() {
            self.transfer(Task::Refresh, cx);
        }
        cx.notify();
    }

    fn transfer(&mut self, task: Task, cx: &mut Context<Self>) {
        if self.cloud.busy {
            return;
        }
        self.cloud.busy = true;
        self.cloud.editing = None;
        self.cloud.status = "Working…".into();
        let session = self.cloud.session.clone();
        let logout = matches!(task, Task::Logout);
        if matches!(task, Task::Upload(..)) {
            self.persist(std::time::Instant::now(), SaveTrigger::Flush);
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run(session, task, &note::root()) })
                .await;
            this.update(cx, |app, cx| {
                let cloud = &mut app.cloud;
                cloud.busy = false;
                if logout || result.as_ref().is_err_and(|e| e.is::<Unauthorized>()) {
                    cloud.session = None;
                    cloud.files.clear();
                }
                cloud.status = match result {
                    Ok(Outcome::SignedOut) => "Signed out".into(),
                    Ok(Outcome::Library(session, files, status)) => {
                        cloud.session = Some(session);
                        cloud.files = files;
                        status
                    }
                    Ok(Outcome::Downloaded(entry)) => {
                        let path = entry.folder.clone();
                        let result = app.home.record(entry);
                        app.home.clear_ticks(cx);
                        app.home.reveal(&path);
                        app.home.show();
                        cloud.open = false;
                        app.message = match result {
                            Ok(()) => "Downloaded a new local copy".into(),
                            Err(e) => format!("Downloaded, but could not save recent notes: {e}"),
                        };
                        String::new()
                    }
                    Err(error) => format!("{error:#}"),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn cloud_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.cloud;
        let [address, user, password, name] = cloud.fields.as_ref().unwrap();
        let mut panel = v_flex()
            .size_full()
            .p_8()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                Label::new("Server library")
                    .text_lg()
                    .font_weight(FontWeight::BOLD),
            )
            .child(Label::new(cloud.status.clone()).text_sm());
        if cloud.busy {
            return panel.into_any_element();
        }
        let back = Button::new("local")
            .label("Local notes")
            .on_click(cx.listener(|app, _, window, cx| {
                app.cloud.open = false;
                app.cloud.editing = None;
                app.cloud.fields.as_ref().unwrap()[2]
                    .update(cx, |p, cx| p.set_value("", window, cx));
                app.home.show();
                cx.notify();
            }));
        let Some(session) = &cloud.session else {
            return panel
                .child(Label::new("Server address"))
                .child(Input::new(address))
                .child(Input::new(user))
                .child(Input::new(password))
                .child(
                    h_flex().gap_2().child(back).child(
                        Button::new("login")
                            .primary()
                            .label("Sign in")
                            .on_click(cx.listener(|app, _, window, cx| {
                                let [a, u, p, _] = app.cloud.fields.as_ref().unwrap();
                                let task = Task::Login(
                                    a.read(cx).value().to_string(),
                                    u.read(cx).value().trim().into(),
                                    p.read(cx).value().to_string(),
                                );
                                p.update(cx, |p, cx| p.set_value("", window, cx));
                                app.transfer(task, cx);
                            })),
                    ),
                )
                .into_any_element();
        };
        panel = panel
            .child(Label::new(format!(
                "{}  ·  {}",
                session.username, session.origin
            )))
            .child(
                h_flex()
                    .gap_2()
                    .child(back)
                    .child(
                        Button::new("refresh")
                            .label("Refresh")
                            .on_click(cx.listener(|app, _, _, cx| app.transfer(Task::Refresh, cx))),
                    )
                    .child(
                        Button::new("logout")
                            .label("Sign out")
                            .on_click(cx.listener(|app, _, _, cx| app.transfer(Task::Logout, cx))),
                    ),
            );
        let selected = self.home.ticked(cx);
        if let [folder] = selected.as_slice() {
            if let Some(entry) = self.home.entries().iter().find(|e| &e.folder == folder) {
                let title = entry.shown_title();
                let mut actions = h_flex().gap_2();
                for (id, label, new) in [
                    ("create", "Upload as new", true),
                    ("update", "Update linked copy", false),
                ] {
                    let folder = folder.clone();
                    let title = title.clone();
                    actions = actions.child(Button::new(id).label(label).on_click(cx.listener(
                        move |app, _, _, cx| {
                            app.transfer(Task::Upload(folder.clone(), title.clone(), new), cx);
                        },
                    )));
                }
                panel = panel
                    .child(Label::new(format!("Selected local note · {title}")))
                    .child(actions);
            }
        } else {
            panel = panel.child(Label::new(
                "Tick one local note before opening Server to upload it.",
            ));
        }
        let mut list = v_flex()
            .id("remote-files")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2();
        if cloud.files.is_empty() {
            list = list.child(Label::new("No notes on this server yet."));
        }
        for (i, file) in cloud.files.iter().enumerate() {
            let mut row = v_flex()
                .flex_none()
                .gap_1()
                .py_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(Label::new(file.title.clone()))
                .child(
                    Label::new(format!(
                        "Version {} · {} KB · {}",
                        file.version.rev,
                        file.size.div_ceil(1024),
                        file.version.id.chars().take(8).collect::<String>()
                    ))
                    .text_sm(),
                );
            let mut actions = h_flex().gap_2();
            if let Some((_, delete)) = cloud
                .editing
                .as_ref()
                .filter(|(id, _)| id == &file.version.id)
            {
                let delete = *delete;
                let v = file.version.clone();
                if !delete {
                    row = row.child(Input::new(name));
                }
                actions = actions
                    .child(
                        Button::new(("confirm", i))
                            .label(if delete {
                                "Delete permanently"
                            } else {
                                "Save name"
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let task = if delete {
                                    Task::Delete(v.clone())
                                } else {
                                    Task::Rename(
                                        v.clone(),
                                        app.cloud.fields.as_ref().unwrap()[3]
                                            .read(cx)
                                            .value()
                                            .to_string(),
                                    )
                                };
                                app.transfer(task, cx)
                            })),
                    )
                    .child(
                        Button::new(("cancel", i))
                            .label("Cancel")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.cloud.editing = None;
                                cx.notify();
                            })),
                    );
            } else {
                let download = file.clone();
                actions = actions.child(
                    Button::new(("get", i))
                        .primary()
                        .label("Download copy")
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.transfer(Task::Download(download.clone()), cx)
                        })),
                );
                for (id, label, delete) in [("rename", "Rename", false), ("delete", "Delete", true)]
                {
                    let key = file.version.id.clone();
                    let title = file.title.clone();
                    actions = actions.child(Button::new((id, i)).ghost().label(label).on_click(
                        cx.listener(move |app, _, window, cx| {
                            app.cloud.editing = Some((key.clone(), delete));
                            app.cloud.fields.as_ref().unwrap()[3]
                                .update(cx, |n, cx| n.set_value(title.clone(), window, cx));
                            cx.notify();
                        }),
                    ));
                }
            }
            list = list.child(row.child(actions));
        }
        panel.child(list).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{fs, note, origin, run, Duration, Outcome, Session, Task};

    #[test]
    fn server_address_restricts_plaintext_and_credentials() {
        assert!(origin("http://192.168.1.10").is_err());
        assert!(origin("https://user:pwd@example.com").is_err());
        assert!(origin("https://example.com/path").is_err());
        assert_eq!(
            origin("https://example.com/").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            origin("http://127.0.0.1:8765").unwrap(),
            "http://127.0.0.1:8765"
        );
    }

    #[test]
    #[ignore = "Run with cheap-note-server/client_test.py against a disposable library"]
    fn cloud_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("notes");
        let original = root.join("original");
        let mut first = note::Note::open(&original).unwrap();
        first.store_mut().set_title("원본").unwrap();
        first.put_document("sample.pdf", b"%PDF-test").unwrap();
        drop(first);
        let login = || {
            let task = Task::Login(
                std::env::var("TEST_SERVER").unwrap(),
                "tester".into(),
                "test password".into(),
            );
            let Outcome::Library(s, _, _) = run(None, task, &root).unwrap() else {
                panic!()
            };
            s
        };
        let a = login();
        let act = |s: &Session, t| run(Some(s.clone()), t, &root);
        assert!(act(
            &a,
            Task::Upload(root.join("missing"), "Missing".into(), true)
        )
        .is_err());
        let Outcome::Library(_, list, _) = act(
            &a,
            Task::Upload(original.clone(), "원본 & copy".into(), true),
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(list.len(), 1);
        std::thread::sleep(Duration::from_secs(1));
        let b = login();
        let Outcome::Downloaded(copy) = act(&b, Task::Download(list[0].clone())).unwrap() else {
            panic!()
        };
        assert_ne!(copy.folder, original);
        assert_eq!(
            fs::read(copy.folder.join("source.pdf")).unwrap(),
            b"%PDF-test"
        );
        assert_eq!(copy.title, "원본 & copy");
        let Outcome::Library(_, list, _) =
            act(&b, Task::Upload(copy.folder, "Second".into(), false)).unwrap()
        else {
            panic!()
        };
        assert_eq!(list[0].version.rev, 2);
        assert!(
            act(&a, Task::Upload(original.clone(), "Stale".into(), false))
                .err()
                .unwrap()
                .to_string()
                .contains("changed")
        );
        let Outcome::Library(_, list, _) =
            act(&b, Task::Rename(list[0].version.clone(), "Final".into())).unwrap()
        else {
            panic!()
        };
        assert_eq!(list[0].title, "Final");
        let Outcome::Library(_, list, _) = act(&b, Task::Delete(list[0].version.clone())).unwrap()
        else {
            panic!()
        };
        assert!(list.is_empty());
        assert!(original.join("note.db").exists());
        act(&a, Task::Logout).unwrap();
        assert!(act(&a, Task::Refresh).is_err());
        act(&b, Task::Refresh).unwrap();
    }
}
