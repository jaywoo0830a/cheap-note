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

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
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

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Link {
    pub origin: String,
    pub version: Version,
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
    Upload(PathBuf, String, Option<Version>),
    Download(File),
    Create(String),
    Rename(Version, String),
    Delete(Version),
}

pub(super) enum Outcome {
    Library(Session, Vec<File>, String),
    Downloaded(Recent),
    Created(Recent, File),
    SignedOut,
    Stale(Session, String),
}

pub(super) fn origin(address: &str) -> Result<String> {
    let address = address.trim();
    ensure!(
        !address.is_empty()
            && !address.contains(['\\', '@'])
            && !address.chars().any(char::is_whitespace),
        "Enter the server hostname, for example notes.example.com."
    );
    let address = if address.contains("://") {
        address.to_string()
    } else {
        format!("https://{address}")
    };
    let url = Url::parse(&address).context("Check the server address.")?;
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
pub(super) struct Unauthorized;

#[derive(Debug, thiserror::Error)]
#[error("The server copy changed or was deleted. Refresh before continuing.")]
pub(super) struct Conflict;

pub(super) fn link(folder: &Path) -> Option<Link> {
    serde_json::from_slice(&fs::read(folder.join(".cheap-note-cloud.json")).ok()?).ok()
}

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

#[derive(Default, Clone)]
pub(super) struct Progress(Arc<(AtomicU64, AtomicU64)>);

impl Progress {
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn counts(&self) -> (u64, u64) {
        (
            self.0 .0.load(Ordering::Relaxed),
            self.0 .1.load(Ordering::Relaxed),
        )
    }

    fn track<R: Read>(&self, input: R, total: u64) -> Tracked<R> {
        self.0 .1.store(total, Ordering::Relaxed);
        Tracked {
            input,
            progress: self.clone(),
        }
    }
}

struct Tracked<R> {
    input: R,
    progress: Progress,
}

impl<R: Read> Read for Tracked<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.input.read(buffer)?;
        self.progress.0 .0.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

fn send(request: RequestBuilder) -> Result<Response> {
    let response = request.send().map_err(|e| {
        if e.is_timeout() {
            anyhow::anyhow!("Request timed out. Refresh before repeating a change.")
        } else if e.is_connect() {
            anyhow::anyhow!("Cannot connect. Check the hostname, network and HTTPS certificate.")
        } else {
            anyhow::anyhow!("Connection interrupted. Refresh to check for changes.")
        }
    })?;
    match response.status().as_u16() {
        200 => Ok(response),
        401 => return Err(Unauthorized.into()),
        409 => Err(Conflict.into()),
        400 => bail!("Invalid request. Check the title and server address."),
        413 => bail!("Upload too large. Check the proxy limit and 128 MiB server limit."),
        301..=308 | 404 => {
            bail!("Check the server hostname. The proxy must serve /v1 directly without redirects.")
        }
        502..=504 => bail!("Server unavailable or busy. Wait a moment, then refresh."),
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

fn import(
    response: Response,
    file: File,
    server: &str,
    root: &Path,
    progress: &Progress,
) -> Result<Recent> {
    let tmp = tempfile::tempdir()?;
    let archive = tmp.path().join("note.zip");
    let limit = 128 * 1024 * 1024;
    let size = std::io::copy(
        &mut progress.track(response.take(limit + 1), file.size),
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
    let facts = note.store().facts()?;
    drop(note);
    save_link(&folder, server, file.version)?;
    let dest = root.join(format!(
        "cloud-{}",
        stage.path().file_name().unwrap().to_string_lossy()
    ));
    ensure!(!dest.exists(), "Local name already in use");
    fs::rename(folder, &dest)?;
    let mut entry = Recent::note(dest, None, file.title, facts.document, recent::now_ms());
    entry.summary = facts.summary;
    entry.stamp = recent::Stamp::of(&entry.folder.join(note::NOTE_DB));
    Ok(entry)
}

#[cfg(test)]
fn run(session: Option<Session>, task: Task, root: &Path) -> Result<Outcome> {
    execute(session, task, root, &Progress::default())
}

pub(super) fn execute(
    session: Option<Session>,
    task: Task,
    root: &Path,
    progress: &Progress,
) -> Result<Outcome> {
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(
            if matches!(task, Task::Upload(..) | Task::Download(_)) {
                180
            } else {
                20
            },
        ))
        .build()?;
    let (session, task) = match task {
        Task::Login(address, username, password) => {
            let origin = origin(&address)?;
            ensure!(
                !username.is_empty() && !password.is_empty(),
                "Enter your username and password."
            );
            #[derive(Deserialize)]
            struct Auth {
                token: String,
            }
            let auth: Auth = send(
                client
                    .post(format!("{origin}/v1/login"))
                    .json(&serde_json::json!({"username":username,"password":password})),
            )?
            .json()
            .context("Unexpected sign-in response. Check the reverse proxy.")?;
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
        Task::Create(title) => {
            // Build the same portable note as a normal upload. No server migration required.
            fs::create_dir_all(root)?;
            let stage = tempfile::tempdir_in(root.parent().context("Missing local storage")?)?;
            let folder = stage.path().join("blank");
            let mut note = note::Note::open(&folder)?;
            note.store_mut().set_title(&title)?;
            let summary = note.store().facts()?.summary;
            drop(note);
            let archive = stage.path().join("blank.zip");
            note::export_selection(std::slice::from_ref(&folder), &archive)?;
            let size = archive.metadata()?.len();
            let version: Version = send(
                auth(client.post(&base))
                    .query(&[("title", &title)])
                    .body(fs::File::open(archive)?),
            )?
            .json()
            .context("Refresh to check whether the note was created.")?;
            let dest = root.join(format!(
                "cloud-{}",
                stage.path().file_name().unwrap().to_string_lossy()
            ));
            let publish = || -> Result<()> {
                endpoint(&base, &version)?;
                ensure!(!dest.exists(), "Local name already in use");
                save_link(&folder, &session.origin, version.clone())?;
                fs::rename(&folder, &dest)?;
                Ok(())
            };
            publish().context("Created on server. Refresh and download to open it.")?;
            let mut entry = Recent::note(dest, None, title.clone(), None, recent::now_ms());
            entry.summary = summary;
            entry.stamp = recent::Stamp::of(&entry.folder.join(note::NOTE_DB));
            return Ok(Outcome::Created(
                entry,
                File {
                    version,
                    title,
                    size,
                },
            ));
        }
        Task::Download(file) => {
            let v = &file.version;
            let response = send(checked(client.get(endpoint(&base, v)?), v))?;
            return Ok(Outcome::Downloaded(import(
                response,
                file,
                &session.origin,
                root,
                progress,
            )?));
        }
        Task::Upload(folder, title, expected) => {
            ensure!(
                folder.join(note::NOTE_DB).is_file(),
                "The selected local note is missing."
            );
            let req = if let Some(expected) = expected {
                let current = link(&folder)
                    .context("Local link missing. Reopen Server to check this note.")?;
                ensure!(
                    current.origin == session.origin && current.version == expected,
                    "The local link changed. Reopen Server to review the linked copy."
                );
                checked(client.put(endpoint(&base, &expected)?), &expected)
            } else {
                auth(client.post(&base))
            };
            let tmp = tempfile::tempdir()?;
            let path = tmp.path().join("note.zip");
            note::export_selection(std::slice::from_ref(&folder), &path)?;
            ensure!(
                path.metadata()?.len() <= 128 * 1024 * 1024,
                "Note exceeds 128 MiB"
            );
            let size = path.metadata()?.len();
            let body =
                reqwest::blocking::Body::sized(progress.track(fs::File::open(path)?, size), size);
            let v = send(req.query(&[("title", title)]).body(body))?
                .json()
                .context("Upload response was unreadable. Refresh before retrying.")?;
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
    match send(auth(client.get(base).timeout(Duration::from_secs(20)))).and_then(|r| {
        Ok(r.json()
            .context("Expected a note list. Check the proxy configuration.")?)
    }) {
        Ok(files) => Ok(Outcome::Library(session, files, message.into())),
        Err(error) if error.is::<Unauthorized>() => {
            Err(error.context(format!("{message} Please sign in again.")))
        }
        Err(error) => Ok(Outcome::Stale(
            session,
            format!("{message} Could not refresh. {error}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{fs, note, origin, run, Duration, Outcome, Session, Task};

    #[test]
    fn server_address_restricts_plaintext_and_credentials() {
        assert_eq!(
            origin(" Notes.Example.com:8443/ ").unwrap(),
            "https://notes.example.com:8443"
        );
        assert!(origin("https://notes.example.com?test").is_err());
        assert!(origin("wrong host").is_err());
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
    fn progress_counts_only_bytes_read() {
        use std::io::Read;
        let progress = super::Progress::default();
        let mut stream = progress.track(&b"note"[..], 4);
        assert_eq!(progress.counts(), (0, 4));
        let mut buf = [0; 2];
        stream.read_exact(&mut buf).unwrap();
        assert_eq!(progress.counts(), (2, 4));
        stream.read_exact(&mut buf).unwrap();
        assert_eq!(progress.counts(), (4, 4));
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
        let Outcome::Created(blank, file) =
            run(Some(a.clone()), Task::Create("서버 노트".into()), &root).unwrap()
        else {
            panic!()
        };
        assert_eq!(file.title, "서버 노트");
        let mut document = note::Note::open(&blank.folder).unwrap();
        document.put_document("edit.pdf", b"%PDF-edited").unwrap();
        drop(document);
        let Outcome::Library(_, files, _) = run(
            Some(a.clone()),
            Task::Upload(blank.folder.clone(), file.title, Some(file.version)),
            &root,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(files[0].version.rev, 2);
        let Outcome::Downloaded(copy) =
            run(Some(a.clone()), Task::Download(files[0].clone()), &root).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            fs::read(copy.folder.join("source.pdf")).unwrap(),
            b"%PDF-edited"
        );
        assert_ne!(copy.folder, blank.folder);
        assert_eq!(blank.summary.pages, 1);
        assert!(copy.counted());
        assert_eq!(copy.summary.pages, 1);
        run(
            Some(a.clone()),
            Task::Delete(files[0].version.clone()),
            &root,
        )
        .unwrap();
        let act = |s: &Session, t| run(Some(s.clone()), t, &root);
        assert!(act(
            &a,
            Task::Upload(root.join("missing"), "Missing".into(), None)
        )
        .is_err());
        let Outcome::Library(_, list, _) = act(
            &a,
            Task::Upload(original.clone(), "원본 & copy".into(), None),
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(list.len(), 1);
        let original_version = list[0].version.clone();
        let mut wrong = original_version.clone();
        wrong.rev += 1;
        assert!(act(
            &a,
            Task::Upload(original.clone(), "Changed".into(), Some(wrong))
        )
        .err()
        .unwrap()
        .to_string()
        .contains("local link changed"));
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
        let Outcome::Library(_, list, _) = act(
            &b,
            Task::Upload(copy.folder, "Second".into(), Some(original_version.clone())),
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(list[0].version.rev, 2);
        assert!(act(
            &a,
            Task::Upload(original.clone(), "Stale".into(), Some(original_version))
        )
        .err()
        .unwrap()
        .to_string()
        .contains("changed"));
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
