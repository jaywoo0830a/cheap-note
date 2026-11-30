//! The lock's own tests: the rules a second process depends on, checked inside one.
//!
//! A second window is a second *process*, and nothing here can start one — the tests that do are in
//! `tests/lock.rs`, which runs a copy of this test binary as a real process. What is checked here is
//! what one process can see for itself: that a second handle on the same note is refused, that another
//! note is not, that two names of one folder are one lock, and that a lock file left behind by somebody
//! else is not a note that is locked.

use super::*;

use std::io::Write as _;

/// A fresh directory in the temp directory, named after the test that wants it.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cheap-note-lock-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

/// A note folder: the directory, with a `note.db`-shaped file in it, so it looks like a note.
fn a_note(root: &Path, name: &str) -> PathBuf {
    let folder = root.join(name);
    std::fs::create_dir_all(&folder).expect("a note folder");
    let mut database = File::create(folder.join(crate::note::NOTE_DB)).expect("a database");
    database.write_all(b"SQLite format 3").expect("a header");
    folder
}

/// The second handle on one note is refused at once, and the first is still the one that has it.
#[test]
fn a_note_has_one_editor_at_a_time() {
    let root = scratch("one-editor");
    let folder = a_note(&root, "chapter-3-9f2a1c44");

    let first = try_edit_lock(&folder).expect("the lock is taken");
    assert!(
        matches!(first, EditLock::Acquired(_)),
        "the first handle has the note"
    );

    let second = try_edit_lock(&folder).expect("a lock attempt, not a failure");
    match second {
        // The note is this window's already: the second attempt is told so, and is handed the guard
        // rather than a refusal nobody could act on.
        EditLock::Busy { held: Some(own) } => drop(own),
        EditLock::Busy { held: None } => {
            panic!("a note this window holds is not another window's note")
        }
        EditLock::Acquired(_) => panic!("a second handle on the same note is refused"),
    }

    // Given back, it is taken again — and by the same file, which is what makes the next holder the
    // same holder as far as every other process is concerned.
    drop(first);
    let again = try_edit_lock(&folder).expect("the lock is taken again");
    assert!(matches!(again, EditLock::Acquired(_)));

    let _ = std::fs::remove_dir_all(&root);
}

/// Two notes are two locks: one being edited is no reason the other cannot be.
#[test]
fn another_note_is_not_held_by_the_first() {
    let root = scratch("two-notes");
    let first = a_note(&root, "a-00000001");
    let second = a_note(&root, "b-00000002");

    let held = try_edit_lock(&first).expect("the first note");
    assert!(matches!(held, EditLock::Acquired(_)));
    assert!(
        matches!(
            try_edit_lock(&second).expect("the second note"),
            EditLock::Acquired(_)
        ),
        "a note is locked by the note, not by the app"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Lock files live beside the notes, in one folder of their own — never inside a note.
#[test]
fn the_lock_file_is_beside_the_note_and_not_in_it() {
    let root = scratch("where");
    let folder = a_note(&root, "a-00000001");

    let lock = lock_path(&folder).expect("a lock path");
    assert_eq!(
        lock,
        resolve_note(&root)
            .join(crate::note::LOCK_DIR)
            .join("a-00000001"),
        "the file is beside the notes' own folder, under the note's name"
    );
    assert!(
        lock.parent().is_some_and(Path::is_dir),
        "the folder the lock lives in is made when it is asked for: {lock:?}"
    );
    assert!(
        is_lock_dir(&root.join(crate::note::LOCK_DIR)),
        "and the folder it is in is the lock folder a scan skips"
    );
    assert!(
        !folder.join(crate::note::LOCK_DIR).exists(),
        "a note's own folder holds its ink and its document, and nothing of the lock's"
    );

    // Taking and giving the lock leaves the file exactly where it was: it is never removed, because a
    // removed-and-recreated file is a second file that the lock on the first no longer protects.
    let held = try_edit_lock(&folder).expect("the lock");
    assert!(matches!(held, EditLock::Acquired(_)));
    drop(held);
    assert!(lock.is_file(), "a released lock leaves its file behind");

    let _ = std::fs::remove_dir_all(&root);
}

/// One folder reached by two names is one lock.
///
/// The two names are the ones a filesystem actually produces: a parent that is a link, and a note folder
/// that is itself a link. Both have to land on the same lock file, or two windows could be told the note
/// is theirs.
#[cfg(unix)]
#[test]
fn two_names_for_one_note_are_one_lock() {
    let root = scratch("names");
    let folder = a_note(&root, "a-00000001");

    // A link to the notes folder, beside it.
    let linked_root = root.with_file_name("cheap-note-lock-names-link");
    let _ = std::fs::remove_file(&linked_root);
    std::os::unix::fs::symlink(&root, &linked_root).expect("a link to the notes folder");

    // And a link *to the note*, named like a note of its own.
    let linked_note = root.join("b-00000002");
    std::os::unix::fs::symlink(&folder, &linked_note).expect("a link to the note");

    let direct = resolve_note(&folder);
    assert_eq!(
        resolve_note(&linked_note),
        direct,
        "a note reached through a link is the note it points at"
    );
    assert_eq!(
        resolve_note(&linked_root.join("a-00000001")),
        direct,
        "and so is one reached through a link to the folder it is in"
    );

    // Which is the point: the direct name and the linked name exclude each other.
    let held = try_edit_lock(&folder).expect("the note");
    assert!(matches!(held, EditLock::Acquired(_)));
    assert!(
        matches!(
            try_edit_lock(&linked_note).expect("the linked name"),
            EditLock::Busy { .. }
        ),
        "and the linked name does not open it a second time"
    );

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_file(&linked_root);
}

/// A lock file left behind — by a crash, by a process that has gone — is not a note that is locked.
#[test]
fn a_lock_file_left_behind_does_not_close_a_note() {
    let root = scratch("left-behind");
    let folder = a_note(&root, "a-00000001");

    // What a killed process leaves: the file, and no handle to it.
    let path = lock_path(&folder).expect("a lock path");
    let mut stale = File::create(&path).expect("a file");
    stale.write_all(b"a lock nobody holds").expect("bytes");
    drop(stale);

    assert!(
        matches!(
            try_edit_lock(&folder).expect("the note"),
            EditLock::Acquired(_)
        ),
        "the file is the lock's home, not the lock"
    );
    assert_eq!(
        std::fs::read(&path).expect("the file"),
        b"a lock nobody holds",
        "and locking it does not rewrite it"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// A set is taken whole or not at all, and a set that is refused holds nothing.
#[test]
fn a_set_of_locks_is_all_or_nothing() {
    let root = scratch("set");
    let first = a_note(&root, "a-00000001");
    let second = a_note(&root, "b-00000002");
    let third = a_note(&root, "c-00000003");

    // Every note, taken by one process.
    let all = LockSet::take(&[third.clone(), first.clone(), second.clone()])
        .expect("every note")
        .expect("none of them is busy");
    assert_eq!(all.len(), 3);
    assert!(!all.is_empty());

    // The set gives every note back when it goes: the next holder is whoever asks next.
    drop(all);

    // A set that includes a note somebody else holds is refused, and names it. "Somebody else" is
    // another thread here: a second window is a second process, and this is the same lock.
    let busy = std::thread::scope(|scope| {
        scope
            .spawn(|| try_edit_lock(&second))
            .join()
            .expect("the thread finished")
    })
    .expect("the note");
    assert!(matches!(busy, EditLock::Acquired(_)));

    let refused = LockSet::take(&[first.clone(), second.clone()])
        .expect("a set attempt")
        .expect_err("the second note is held");
    assert_eq!(refused, resolve_note(&second), "the refusal names the note");

    // Nothing in the refused set is held: the first note of it is free again.
    assert!(
        matches!(
            try_edit_lock(&first).expect("the first note"),
            EditLock::Acquired(_)
        ),
        "a refused set gave back everything it had taken"
    );
    drop(busy);

    let _ = std::fs::remove_dir_all(&root);
}

/// A note named twice in one set is one lock, not a conflict with itself.
#[test]
fn a_set_of_one_note_named_twice_is_one_lock() {
    let root = scratch("set-twice");
    let folder = a_note(&root, "a-00000001");

    let set = LockSet::take(&[folder.clone(), folder.clone()])
        .expect("one note")
        .expect("named twice is not busy with itself");
    assert_eq!(set.len(), 1);

    let _ = std::fs::remove_dir_all(&root);
}

/// The refusal a person sees names the note, and says it is the other window's.
#[test]
fn the_busy_refusal_is_a_sentence_about_the_note() {
    let folder = Path::new("/notes/a-00000001");
    let said = busy_sentence(folder).to_string();

    assert!(said.contains("/notes/a-00000001"), "{said}");
    assert!(said.contains("another window"), "{said}");
    assert_eq!(
        busy_sentence(folder).variant(),
        Some(Variant::NoteBusy),
        "and a caller can tell it apart from a note that is damaged or newer"
    );
}

/// A note stays locked while *any* owner holds it — the session and its writer are two.
///
/// The app holds the note open and hands the same lock to the writer thread, because the writer may
/// still be committing the last strokes after the window has let go. A share is the same lock, so the
/// note is not released until the last owner does.
#[test]
fn a_shared_lock_is_held_until_the_last_owner_lets_go() {
    let root = scratch("share");
    let folder = a_note(&root, "a-00000001");

    let session = match try_edit_lock(&folder).expect("the note") {
        EditLock::Acquired(lock) => lock,
        EditLock::Busy { .. } => panic!("the first attempt has the note"),
    };
    let writer = session.share();

    drop(session);
    assert!(
        matches!(
            try_edit_lock(&folder).expect("the note"),
            EditLock::Busy { .. }
        ),
        "the writer still holds it after the session let go"
    );

    drop(writer);
    assert!(
        matches!(
            try_edit_lock(&folder).expect("the note"),
            EditLock::Acquired(_)
        ),
        "and the note is free once the last owner closes it"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Another thread's attempt is refused by the filesystem, not told it is its own.
///
/// This is the case that makes the per-thread registry worth having: the writer thread asking for a
/// note the window holds must be refused, and cannot be given the window's guard to reuse.
#[test]
fn another_thread_names_the_note_as_busy_and_not_its_own() {
    let root = scratch("thread");
    let folder = a_note(&root, "a-00000001");

    let held = try_edit_lock(&folder).expect("the note");
    assert!(matches!(held, EditLock::Acquired(_)));

    let refusal = std::thread::scope(|scope| {
        scope
            .spawn(|| try_edit_lock(&folder))
            .join()
            .expect("the thread finished")
    });
    let refusal = refusal.expect("a lock attempt, not a failure");

    match refusal {
        EditLock::Busy { held: None } => {}
        EditLock::Busy { held: Some(_) } => {
            panic!("another thread's attempt is not this thread's own lock")
        }
        EditLock::Acquired(_) => panic!("a note one thread holds is not another thread's"),
    }

    let _ = std::fs::remove_dir_all(&root);
}

/// Asking for a note that is already this window's does not keep the next attempt from failing.
///
/// Every "is it busy?" answer comes from the registry rather than from a second handle, so none of them
/// leaves a description of the lock file behind. Two refusals must not turn the process into a holder of
/// the note *after* the real owner has let go — which, on a filesystem where a lock belongs to the file's
/// description, is exactly what a leftover description would do.
#[test]
fn questions_about_a_lock_leave_nothing_behind() {
    let root = scratch("questions");
    let folder = a_note(&root, "a-00000001");

    let held = match try_edit_lock(&folder).expect("the note") {
        EditLock::Acquired(lock) => lock,
        EditLock::Busy { .. } => panic!("the first attempt has the note"),
    };

    for _ in 0..3 {
        assert!(matches!(
            try_edit_lock(&folder).expect("the note"),
            EditLock::Busy { .. }
        ));
    }

    drop(held);

    // Another thread asks the filesystem, which is the answer no registry of this one can fake: if a
    // description had outlived the questions, this would answer "busy" or "acquired" for a note nobody
    // holds.
    let after = std::thread::scope(|scope| {
        scope
            .spawn(|| try_edit_lock(&folder))
            .join()
            .expect("the thread finished")
    })
    .expect("the note");
    assert!(
        matches!(after, EditLock::Acquired(_)),
        "a let-go note is free for everybody"
    );

    let _ = std::fs::remove_dir_all(&root);
}
