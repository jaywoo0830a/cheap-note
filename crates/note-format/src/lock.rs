//! One note, one editor: the lock that keeps two windows from writing the same note.
//!
//! ## Why a note needs a lock at all
//!
//! SQLite keeps the *file* safe when two processes write it — a write is a transaction, the write-ahead
//! log serialises them, and `busy_timeout` makes one wait rather than fail. What SQLite cannot keep safe
//! is the *idea* each process has of the note: a page's shape — its chunks, their order, the history
//! cursor — is read once, when the page is opened, and every append, rewrite and compaction is written
//! against that idea. A second process that read the same page before the first one compacted writes its
//! own compaction over the first one's result, and one of them loses ink that both believed was safe.
//! That is the app's invariant, not the file's, so the app has to hold the door itself.
//!
//! ## Where the lock lives
//!
//! ```text
//! <notes root>/chapter-3-9f2a1c44/       the note
//! <notes root>/.cheap-note-locks/        beside the notes, never inside them
//! <notes root>/.cheap-note-locks/chapter-3-9f2a1c44
//! ```
//!
//! **Beside a note and not inside it**, because a note's *folder* is replaced by the things that happen
//! to a note: an import unpacks beside it and renames onto it, a note is moved, a folder is put in the
//! Trash. A lock file inside the folder would be replaced with the folder, and then two processes would
//! be holding two different files that both claim to be the same note's lock. A file beside the notes,
//! named after the folder the note has, is the same file for as long as the folder keeps its name — and
//! the folder's name *is* the note's identity ([`crate::note::folder_name`]).
//!
//! ## What the lock *is*
//!
//! An open file handle with an exclusive lock on it (`File::try_lock`, the API Rust 1.89 built on
//! `flock`/`LockFileEx`). Three properties follow from that, and each one is the reason for the choice:
//!
//! * **It is either taken or not, at once.** There is no waiting: a note that is being edited answers
//!   "another window has it" in the same frame it was asked for.
//! * **The handle is the lock.** Nothing needs to be cleaned up, because the operating system drops the
//!   lock when the last handle to the file closes — which is what makes a crash, a kill, a power cut
//!   release the note at the same moment the process stops. A second window can open it the next time it
//!   tries.
//! * **The file outlives the lock.** The file is never deleted and never recreated. Deleting and
//!   recreating it is how a lock stops being a lock: a process that still holds the old file's lock and a
//!   process that locked the new one are both convinced they own the note, and the file was never the
//!   thing they agreed on. So a lock file left behind by a crash — every note's lock file is, after its
//!   first open — is *normal*, and opening the note just locks it again.
//!
//! This rule only holds between processes that agree on it, so a build of this app that predates the
//! lock must not be run beside one that has it: the two would not exclude each other.
//!
//! ## Which path the lock is for
//!
//! A note can be reached by two names — a path and a symbolic link to it, a relative and an absolute
//! path — and two names must be one lock. So everything handed to this module is resolved: symbolic
//! links in the path itself, and a note folder that is itself a link, with the parent directory
//! resolved first. A note that does not exist yet is locked by the name it is about to have — the
//! resolved parent plus the final folder name — which is the same answer a later process reaches for it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use crate::error::{Error, Result, Variant};
use crate::note::LOCK_DIR;

/// What an attempt to take a note's edit lock came to.
#[derive(Debug)]
pub enum EditLock {
    /// The note is this caller's to write until the handle goes away.
    Acquired(SharedLock),
    /// Another open handle holds it. The note is being edited somewhere else *right now*.
    Busy {
        /// This thread's own guard on the same note, when it was this process that was holding it.
        ///
        /// A second open or move in the same window meets its own lock, and giving the holder back is
        /// what lets a caller tell "somebody is in it" from "I already have it" — the first is shown
        /// to the person and the second is the caller's own state.
        held: Option<SharedLock>,
    },
}

/// A note's edit lock: one handle, shared by every owner within this process.
///
/// The handle is behind an [`Arc`] rather than owned outright because two owners must be able to name
/// the same lock: `try_edit_lock` answers a `Busy` with the holder's guard, and a caller that keeps a
/// note open and the writer it hands the note to both hold it ([`SharedLock::share`]). The registry a
/// `Busy` is answered from keeps only a weak reference.
///
/// **Why a shared handle and not two.** On macOS an `flock` belongs to a *file description*, and a
/// lock is given back when the last description naming the locked file in this process is closed — so
/// each additional open handle to a note's lock file is another thing whose closing releases the lock
/// early. One handle per note, and no more, is the shape that rules that out.
///
/// Dropping the last `SharedLock` closes the handle, which releases the lock — and someone else can
/// open the note on the next attempt.
#[derive(Debug)]
pub struct SharedLock(Arc<EditLockHandle>);

/// The one handle a [`SharedLock`] is: the lock file, held open.
///
/// `Option` because releasing a lock *closes* the descriptor rather than unlocking it ([`SharedLock`]'s
/// `Drop` does it), so the descriptor is given up exactly once — and a shared handle that has been
/// released is empty for every holder at once.
#[derive(Debug)]
pub struct EditLockHandle {
    file: Mutex<Option<File>>,
}

impl SharedLock {
    /// Another owner of the same lock.
    pub fn share(&self) -> SharedLock {
        SharedLock(Arc::clone(&self.0))
    }
}

impl std::ops::Deref for SharedLock {
    type Target = EditLockHandle;

    fn deref(&self) -> &EditLockHandle {
        &self.0
    }
}

impl Drop for SharedLock {
    /// The release, which is a close.
    ///
    /// `File::unlock` is deliberately not called. The lock is given back when the **descriptor is
    /// closed**, and that is the one thing this does: on macOS an `flock` belongs to the file's
    /// description, dropping an ordinary `File` closes the description, and if it was the last one
    /// naming a locked file in this process the lock goes with it. Asking for an explicit unlock would
    /// add a second rule about the same lock, and the simpler statement is the one that can be checked
    /// against the operating system rather than against a wrapper.
    fn drop(&mut self) {
        // The last owner is the only one still holding the `Arc`: this is where the handle goes.
        if Arc::strong_count(&self.0) == 1 {
            let Ok(mut file) = self.0.file.lock() else {
                // Nothing in this process panics while holding this mutex — the guard is taken, read,
                // and given back within a statement — but a poisoned one is released by the close below
                // either way if the `File` is still in it.
                return;
            };

            // Taken out and dropped here, so the close happens at this moment rather than whenever the
            // interior of a released lock happens to fall out of scope. It is the moment a note is
            // closed, and the moment a test asks whether it was.
            let released = file.take();
            drop(released);
        }
    }
}

/// Takes the lock for the note in `folder`, resolved as the module docs describe.
///
/// `Busy` is the ordinary answer when the note is open in another window; an `Err` is a lock file that
/// could not be opened at all (permissions, a filesystem that will not lock), which is a different
/// problem from being busy and is reported separately.
///
/// A `Busy` met from *this* window comes with the holder's guard back (`EditLock::Busy::held`), because
/// the registry below is this process's own record of what it holds; a note another process holds is
/// found by asking the filesystem, and `held` is `None` for it.
pub fn try_edit_lock(folder: &Path) -> Result<EditLock> {
    let folder = resolve_note(folder);
    let path = lock_path(&folder)?;

    // This thread's own lock on the same note: the holder is this process, and saying so is cheaper and
    // more exact than asking the filesystem a question whose answer would be "busy" either way.
    if let Some(held) = LIVE.with(|live| live.borrow_mut().held(&path)) {
        return Ok(EditLock::Busy { held: Some(held) });
    }

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| {
            Error::Note(format!(
                "the lock for {} could not be opened ({}): {error}",
                folder.display(),
                path.display()
            ))
        })?;

    match file.try_lock() {
        Ok(()) => {
            let lock = SharedLock(Arc::new(EditLockHandle {
                file: Mutex::new(Some(file)),
            }));

            LIVE.with(|live| live.borrow_mut().register(path, &lock));
            Ok(EditLock::Acquired(lock))
        }
        // The descriptor that asked is closed here, before the answer leaves: there is no lock to give
        // back, and a description of this file outliving the question is exactly what a lock must not
        // have (see `SharedLock`).
        Err(TryLockError::WouldBlock) => {
            drop(file);
            Ok(EditLock::Busy { held: None })
        }
        Err(TryLockError::Error(error)) => Err(Error::Note(format!(
            "{} could not be locked ({}): {error}",
            folder.display(),
            path.display()
        ))),
    }
}

/// What this thread holds, by lock file.
///
/// **Weak references**, because holding a strong one here would keep a note locked after every owner
/// let go of it. One record per thread rather than one per process is deliberate: it says what *this*
/// thread took, so a second open on the same thread meets its own lock and is told so — while the
/// writer thread and any other ask the filesystem, which is what refuses them.
#[derive(Debug, Default)]
struct LiveLocks {
    /// The guards this thread has taken, in the order they were taken.
    ///
    /// A `Vec` rather than one guard per file, because a lock file can be locked more than once by one
    /// thread over time; entries whose owners are all gone are dropped here rather than when the file
    /// is asked for again.
    guards: HashMap<PathBuf, Vec<Weak<EditLockHandle>>>,
}

impl LiveLocks {
    /// This thread's guard on `path`, if it still holds one.
    fn held(&mut self, path: &Path) -> Option<SharedLock> {
        self.forget();
        let guards = self.guards.get(path)?;
        guards.iter().find_map(Weak::upgrade).map(SharedLock)
    }

    /// Records a lock this thread has just taken.
    fn register(&mut self, path: PathBuf, lock: &SharedLock) {
        self.guards
            .entry(path)
            .or_default()
            .push(Arc::downgrade(&lock.0));
    }

    /// Drops the notes whose locks have all been let go.
    fn forget(&mut self) {
        self.guards.retain(|_, guards| {
            guards.retain(|guard| guard.strong_count() > 0);
            !guards.is_empty()
        });
    }
}

thread_local! {
    /// This thread's locks. See [`LiveLocks`].
    static LIVE: RefCell<LiveLocks> = RefCell::new(LiveLocks::default());
}

/// The path of a note's lock file: `<parent>/.cheap-note-locks/<folder name>`.
///
/// `folder` is expected already resolved ([`resolve_note`], which [`try_edit_lock`] does first), so the
/// name is looked up without following it again. The name is the folder's, so two folders are two locks
/// and a folder renamed is a lock renamed — which is exactly the identity being protected. The directory
/// is made here, because every lock needs it and nothing else does.
pub fn lock_path(folder: &Path) -> Result<PathBuf> {
    let folder = resolve_note(folder);
    let name = folder
        .file_name()
        .ok_or_else(|| Error::Note(format!("{} is not a note folder", folder.display())))?;
    let parent = folder
        .parent()
        .ok_or_else(|| Error::Note(format!("{} is not a note folder", folder.display())))?;

    let locks = parent.join(LOCK_DIR);
    std::fs::create_dir_all(&locks).map_err(|error| {
        Error::Note(format!(
            "{} could not be made, so no note here can be locked: {error}",
            locks.display()
        ))
    })?;

    Ok(locks.join(name))
}

/// Several notes' locks, taken in one order, all or nothing.
///
/// The operations that touch several notes at once — a selection restored over the notes it names, a
/// note moved from one folder to another — need every note they will write. Taking them one at a time
/// and giving each back on a refusal is a deadlock waiting to happen: two processes taking A then B and
/// B then A each hold what the other is waiting for. This takes them **in name order** and refuses the
/// whole set at the first note that is busy — so a refusal has written nothing, and two processes asking
/// for overlapping sets cannot both be partly done.
#[derive(Debug)]
pub struct LockSet {
    /// The locks taken so far. Dropped with the set, which is what releases them.
    held: Vec<SharedLock>,
}

impl LockSet {
    /// Takes the locks for every note in `folders`, in name order, or none of them.
    ///
    /// `Ok(Err(folder))` names the note someone else is editing; the locks taken before it were released
    /// as this function's own list went out of scope, so a refusal holds nothing and has written nothing.
    ///
    /// A note *this thread already holds* is not a refusal: a set that includes the open note — a restore
    /// that replaces it, a move of it — is entitled to it, and the set takes another share of the guard
    /// it already has.
    pub fn take(folders: &[PathBuf]) -> Result<std::result::Result<LockSet, PathBuf>> {
        let mut wanted: Vec<PathBuf> = folders.iter().map(|folder| resolve_note(folder)).collect();
        wanted.sort();
        wanted.dedup();

        let mut held = Vec::with_capacity(wanted.len());
        for folder in wanted {
            match try_edit_lock(&folder)? {
                EditLock::Acquired(lock) => held.push(lock),
                EditLock::Busy {
                    held: Some(own), ..
                } => held.push(own),
                EditLock::Busy { held: None } => return Ok(Err(folder)),
            }
        }

        Ok(Ok(LockSet { held }))
    }

    /// How many notes are locked.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    /// Whether nothing is locked.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

/// The one path a note folder goes by, whichever path a caller reached it with.
///
/// Symbolic links in the *parent* are resolved first and through the parent when there is one (so a
/// note's name is never followed to some other folder), and a note folder that is itself a symbolic
/// link is followed to the folder it names — two names for one folder have to be one lock. A folder
/// that does not exist is `canonicalize`'s error, so the parent-and-name answer is built by hand:
/// `/a/link/notes` (where `link` is a link) resolves to `/a/real/notes` whether or not `notes` is there.
pub fn resolve_note(folder: &Path) -> PathBuf {
    let name = match folder.file_name() {
        Some(name) => name,
        None => return folder.to_path_buf(),
    };

    let parent = folder
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        // A bare name: `.` is where it is.
        .unwrap_or_else(|| Path::new("."));

    let joined = resolve_dir(parent).join(name);

    // A note folder that is a symbolic link is the folder it points at. On a folder that does not
    // exist, or a path the operating system refuses, the joined answer is already the best there is.
    match joined.symlink_metadata() {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            std::fs::canonicalize(&joined).unwrap_or(joined)
        }
        _ => joined,
    }
}

/// A directory with its symbolic links resolved, as far as the operating system will.
fn resolve_dir(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// The refusal a person is shown when a note is open in another window.
pub fn busy_sentence(folder: &Path) -> Error {
    Variant::NoteBusy.said(format!(
        "{} is being edited in another window \u{2014} a note is written by one window at a time",
        folder.display()
    ))
}

#[cfg(test)]
mod tests;

/// Whether `path` is the directory the lock files live in.
///
/// A scan of a notes folder already skips anything without a [`crate::note::NOTE_DB`] in it, so this
/// exists for the places that list a folder's *entries* rather than its notes.
pub fn is_lock_dir(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == LOCK_DIR)
}
