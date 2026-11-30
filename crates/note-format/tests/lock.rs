//! The lock, between real processes.
//!
//! ## Why this test starts a process to hold a lock
//!
//! A second window is a second *process*, and the whole point of a note's lock is that two processes
//! exclude each other. A lock taken twice inside one process proves nothing about that: it is a test of
//! one process against itself, where the operating system can answer "busy" for reasons of its own. So
//! the lock that must refuse this process is taken by another one.
//!
//! ## How the second process is made
//!
//! The test binary *is* the second process. `hold` below does nothing when it is run as an ordinary
//! test, and takes a note's lock, says so, and holds it when the binary is run with `CHEAP_NOTE_LOCK_CHILD`
//! set — which is how this file runs it:
//!
//! ```text
//! <the test binary> --exact hold --nocapture
//! ```
//!
//! The child is this exact binary rather than `cargo run` or a helper program, so there is nothing to
//! build that a person running `cargo test` does not already have, and no second compiler invocation
//! inside a test. Its handshake is read from its standard *error* — `ready` once the lock is held,
//! `busy` if somebody else had it, `failed: …` if the lock could not be opened — because libtest owns
//! this process's standard output, and a child it starts inherits descriptors that lead to the same
//! capture. `say` states the rule in one place. The parent kills the child to simulate the window that
//! did not close.

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::time::{Duration, Instant};

use note_format::lock::{self, EditLock, LockSet};
use note_format::note;

mod common;

/// The environment variable that turns this binary into the process that holds a lock.
const CHILD: &str = "CHEAP_NOTE_LOCK_CHILD";

/// How long the child is given to take the lock before the test calls it a failure.
///
/// Generous, because the first thing a freshly started binary does is the operating system's, not this
/// code's; what it is not is a wait for the *lock*, which is taken without waiting.
const READY: Duration = Duration::from_secs(20);

/// The child: takes a note's lock, says so, and keeps holding it until it is killed.
///
/// Nothing happens when this runs as an ordinary test — `cargo test` must not leave a process behind —
/// and the parent refuses to move on unless it says `ready`, so a child that could not lock the note
/// is a failed test rather than a test that silently passes.
#[test]
fn hold() {
    let Some(folder) = std::env::var_os(CHILD).map(PathBuf::from) else {
        // Run as an ordinary test. This line is only ever seen by a person running it by hand, and it
        // says what the test is for rather than failing as an empty pass.
        eprintln!("this test is the lock's second process; it needs {CHILD} and a folder");
        return;
    };

    let line = match lock::try_edit_lock(&folder) {
        Ok(EditLock::Acquired(held)) => {
            // Deliberately never dropped, and the reason is worth more than the memory: the lock is
            // released when the *last descriptor* to the file in this process closes, so a guard that
            // went away — even one nobody could see any more — would quietly give the note back while
            // this process is still saying it holds it. Only the kill that ends the test ends the lock,
            // which is exactly the situation a crashed window leaves behind.
            std::mem::forget(held);
            String::from("ready")
        }
        Ok(EditLock::Busy { .. }) => String::from("busy"),
        Err(error) => format!("failed: {error}"),
    };

    say(&line);

    // The lock is held by the open handle, and the process is what holds the handle: sleeping is how
    // it stays held. Killing the child is the test's way of ending it.
    std::thread::sleep(Duration::from_secs(300));
}

/// The child's one line, on the stream the parent is reading: its standard error.
///
/// Not its standard output, although that is where a line belongs. Under `cargo test` libtest points
/// the test process's standard output at a capture pipe, and every *descriptor that names that pipe*
/// reaches the same capture — a child the test starts included. The parent is reading a pipe of its own,
/// so a line written to the inherited standard output can be delivered to the capture and never to it.
/// Standard error is the stream this file controls end to end, and a handshake is a message rather than
/// a report: the parent reads it from there, and the child's `--nocapture` is not asked to sort it out.
#[cfg(windows)]
fn say(line: &str) {
    use std::io::Write as _;
    let mut error = std::io::stderr();
    let _ = writeln!(error, "{line}");
    let _ = error.flush();
}

/// See the other `say`: this one points the child's standard output at its standard error, so the line
/// goes down the pipe the parent owns whatever libtest has done with the test's own output.
#[cfg(unix)]
fn say(line: &str) {
    use std::io::Write as _;

    // SAFETY: `2` is the standard error inherited from the parent and is open for the child's whole
    // lifetime, and `1` is the descriptor being replaced. `dup2` returns the new descriptor or -1, and
    // the -1 is ignored on purpose: the line below is then printed nowhere rather than causing a
    // second failure, and the parent reports the silence as the failure it is.
    unsafe {
        libc::dup2(2, 1);
    }

    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// A note folder in a scratch directory, with a `note.db` in it.
fn a_note(name: &str) -> PathBuf {
    let root = common::scratch(name);
    let folder = root.join("a-00000001");
    std::fs::create_dir_all(&folder).expect("a note folder");
    std::fs::write(folder.join(note::NOTE_DB), b"SQLite format 3").expect("a database");
    folder
}

/// A child process holding `folder`'s lock, with its handshake.
///
/// The child is started with its own standard output thrown away and its standard error piped: see `say`
/// for why the handshake arrives on the second and not the first. `--nocapture` is the child's own
/// business — it affects what the *child's* libtest does with its test output, never where a descriptor
/// points — and is passed so that nothing is buffered behind a capture the parent cannot see into.
fn holder(folder: &Path) -> (Child, std::io::Lines<BufReader<ChildStderr>>) {
    let binary = std::env::current_exe().expect("the test binary");

    let mut child = Command::new(binary)
        .args(["--exact", "hold", "--nocapture"])
        .env(CHILD, folder)
        // The handshake arrives here (see `say`), and a report the child prints is of no use to us.
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("a process to hold the lock");

    let stderr = child.stderr.take().expect("its handshake");
    let lines = BufReader::new(stderr).lines();
    (child, lines)
}

/// The handshake's words: the child's `say` writes one of them.
const HAND_SHAKE: [&str; 3] = ["ready", "busy", "failed:"];

/// Waits for the child's handshake, and insists that it says it holds the lock.
///
/// libtest writes to the same stream — "running 1 test", the statuses it prints when a test is slow — so a
/// line that is not the handshake is skipped rather than read as one, and the handshake is looked for as a
/// *word* in a line because libtest's output and the child's can arrive glued together. `busy` and
/// `failed:` are the handshake too, and are failures of the test: they mean the other process could not
/// take a note nobody was holding.
fn ready(lines: &mut std::io::Lines<BufReader<ChildStderr>>) {
    let word = |line: &str| {
        let mut words = line.split_whitespace();
        words.any(|word| HAND_SHAKE.contains(&word))
    };

    let mut line = String::new();
    while !word(&line) {
        line.push_str(
            &lines
                .next()
                .expect("a line from the other process")
                .expect("a line the other process wrote"),
        );
    }

    let spoken = HAND_SHAKE
        .into_iter()
        .find(|candidate| line.contains(candidate));
    assert_eq!(
        spoken,
        Some("ready"),
        "the other process could not take the lock it was given"
    );
}

/// A note another process is writing is refused, at once, and this process's own files stay as they were.
///
/// The acceptance for step 1 of the note's lock: process A holds a note, process B is told it is busy
/// rather than waiting or writing, and the note's files — its database, its document — are byte for byte
/// what they were, because a refused open writes nothing.
#[test]
fn a_note_another_process_is_writing_is_refused_and_left_alone() {
    let folder = a_note("process-busy");
    std::fs::write(folder.join(note::NOTE_PDF), b"%PDF-1.4 a document").expect("a document");
    let database = std::fs::read(folder.join(note::NOTE_DB)).expect("the database");
    let document = std::fs::read(folder.join(note::NOTE_PDF)).expect("the document");

    let (mut child, mut lines) = holder(&folder);
    ready(&mut lines);

    // Refused — and refused *now*: the attempt does not wait for the other process to finish.
    let started = Instant::now();
    let refused = lock::try_edit_lock(&folder).expect("a lock attempt, not a failure");
    assert!(
        started.elapsed() < READY,
        "a busy note is answered at once, not waited on"
    );
    match refused {
        EditLock::Busy { held: None } => {}
        EditLock::Busy { held: Some(_) } => panic!("the holder is the other process, not this one"),
        EditLock::Acquired(_) => panic!("another process is writing this note"),
    }

    // The refusal is a refusal of *that* note: another one is free.
    let other = folder.parent().expect("the scratch").join("b-00000002");
    std::fs::create_dir_all(&other).expect("another note");
    assert!(
        matches!(
            lock::try_edit_lock(&other).expect("another note"),
            EditLock::Acquired(_)
        ),
        "a note nobody is writing is nobody's refusal"
    );

    assert_eq!(
        std::fs::read(folder.join(note::NOTE_DB)).expect("the database"),
        database,
        "a refused open writes nothing"
    );
    assert_eq!(
        std::fs::read(folder.join(note::NOTE_PDF)).expect("the document"),
        document,
        "and nothing beside the database either"
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(folder.parent().expect("the scratch"));
}

/// A note whose holder was killed is free: the lock died with the process, and the lock file did not.
///
/// This is the rule that makes a crash cost ink rather than access: the file every note leaves behind
/// is left behind by every successful open, and is not the lock.
#[test]
fn a_killed_holder_releases_the_note() {
    let folder = a_note("process-killed");

    let (mut child, mut lines) = holder(&folder);
    ready(&mut lines);

    let lock_file = lock::lock_path(&folder).expect("a lock path");
    assert!(lock_file.is_file(), "the holder's lock file is there");
    assert!(
        matches!(
            lock::try_edit_lock(&folder).expect("the note"),
            EditLock::Busy { .. }
        ),
        "and the holder is holding it"
    );

    child.kill().expect("the holder is killed");
    let status = child.wait().expect("the holder has exited");
    assert!(
        !status.success(),
        "a killed process does not report success"
    );

    assert!(
        lock_file.is_file(),
        "the file a killed process leaves is the file every open leaves"
    );
    assert!(
        matches!(
            lock::try_edit_lock(&folder).expect("the note"),
            EditLock::Acquired(_)
        ),
        "the note is free the moment the process holding it is gone"
    );

    let _ = std::fs::remove_dir_all(folder.parent().expect("the scratch"));
}

/// A set of notes is refused whole when another process holds one of them, and holds nothing after.
///
/// The import path: restoring three notes must not place two of them and then find the third somebody
/// else's. The set is taken in one order, and refused at the first note held — so nothing it had taken
/// is still held afterwards, which is checked by asking from this process while the other still holds
/// the note that stopped it.
#[test]
fn a_set_is_refused_whole_and_holds_nothing() {
    let root = common::scratch("process-set");
    let first = root.join("a-00000001");
    let second = root.join("b-00000002");
    let third = root.join("c-00000003");
    for folder in [&first, &second, &third] {
        std::fs::create_dir_all(folder).expect("a note folder");
        std::fs::write(folder.join(note::NOTE_DB), b"SQLite format 3").expect("a database");
    }

    let (mut child, mut lines) = holder(&second);
    ready(&mut lines);

    let refused = LockSet::take(&[first.clone(), second.clone(), third.clone()])
        .expect("a set attempt")
        .expect_err("the second note is held");
    assert_eq!(
        refused,
        lock::resolve_note(&second),
        "the refusal names the note that is held"
    );

    // Nothing the refused set touched is held: the notes it had taken before it reached the busy one
    // are theirs again, which is visible to *this* process asking for them.
    for folder in [&first, &third] {
        assert!(
            matches!(
                lock::try_edit_lock(folder).expect("the note"),
                EditLock::Acquired(_)
            ),
            "a refused set holds nothing afterwards"
        );
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&root);
}
