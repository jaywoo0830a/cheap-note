//! A page's history: the edits its ink has been through, in the form that can be taken back.
//!
//! ## Why an edit is a *value*
//!
//! The page used to keep its history as a list of strokes that undo popped and redo pushed back. That is
//! enough for a pen and nothing else: a list of strokes can only be *shortened*, so the eraser — which takes
//! several strokes away and keeps no record of them — could not be undone, and neither could a lasso's drag
//! or a cleared page. Undo is not "give me the last stroke back"; it is "put back what I did", and what the
//! user did has to be a thing the model can hold.
//!
//! So an [`Edit`] is a value with two directions: [`Edit::apply`] (what redo does, and what a command does
//! when it is first made) and [`Edit::revert`] (what undo does). Every change to a page's ink is one of these,
//! which is what makes the rules uniform: no command is special, and there is nothing to remember about which
//! ones "cannot be undone".
//!
//! * **A `Written` edit holds the strokes it wrote**, so undo takes the line back and redo puts it back
//!   exactly as it was drawn.
//! * **An `Erased` edit holds the strokes it removed *and where they were*.** This is the whole reason the
//!   eraser can be undone now: the ink it took away is not thrown away, it is filed.
//! * **A `Shifted` edit holds which strokes moved and by how much**, so a lasso's drag — which changes the
//!   geometry of a page without adding or removing a stroke — reverses exactly.
//!
//! ## The two rules a stack has
//!
//! * **A new edit ends the redo branch.** Anything done after an undo makes the drawing a *new* one, so what
//!   was taken back is no longer something to put forward. This is the rule every editor has, and the reason
//!   redo can be trusted.
//! * **The history is bounded.** [`History`] keeps the most recent [`HISTORY_EDITS`] edits and drops the
//!   oldest, because a session that has been writing for an hour must not hold an hour of ink in memory. The
//!   *note* keeps a deeper log on disk (see [`crate::store`]), and a page reads one more edit out of it when
//!   the session's own history runs out (see `NoteApp::deepen`).
//!
//! ## What is not here
//!
//! The file. This module owns what an edit *is* and how a page's history moves; [`crate::store`] owns the
//! table the same edits are written to, and [`crate::note`] owns the job that carries them. What crosses
//! between the two is [`HistoryUpdate`]: what the ink did since the note was last told, which is the only
//! thing a write path can say about a history without naming an ordinal.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::chunk;
use crate::error::{Error, Result, Variant};
use crate::ink::Stroke;

/// How many edits a page's history keeps in memory.
///
/// The cost of an edit is the ink it holds — one stroke for a `Written` edit, every stroke a *Clear* removed
/// for that one — so this is a bound on how much ink a page can hold twice: once as the page, once as
/// undoable history. A few hundred edits is many minutes of writing by a hand, and the note's own log is
/// deeper than this for the case that matters after a restart.
pub const HISTORY_EDITS: usize = 256;

/// The part of a page an edit acts on: the strokes, the flags over them, and the shift count.
///
/// A view rather than the page itself, so that the two halves of an undo — *what happened* (an [`Edit`]) and
/// *what it happened to* — can be borrowed at the same time without either of them knowing about the other.
/// It is also the whole of what an edit may touch: nothing through here can reach the stroke under the nib,
/// the page's history, or the note.
pub struct Page<'a> {
    /// The finished strokes, in the order they were drawn.
    pub strokes: &'a mut Arc<Vec<Arc<Stroke>>>,
    /// Which of them are in hand, one flag each, in the same order.
    pub selected: &'a mut Arc<Vec<bool>>,
    /// How many times the page has been shifted in place: what the note's write path counts, because a move
    /// is the one edit a stroke *count* cannot see (see `NoteApp::persist`).
    pub shifts: &'a mut u64,
    /// The detail the strokes' outlines are built for, for the strokes an edit rebuilds.
    pub detail: f32,
}

/// One change to a page's ink, in the form that can be taken back.
///
/// Cheap to hold: the strokes are behind `Arc`s, so an edit carries pointers to ink the page may still have
/// and is a *second reference* to it rather than a second copy.
#[derive(Clone, Debug)]
pub enum Edit {
    /// Ink written: where in the page it went, and the lines themselves.
    Written {
        /// The index the first stroke took, which is where undo takes it away from.
        at: usize,
        /// The strokes, in the order they were drawn.
        strokes: Vec<Arc<Stroke>>,
    },
    /// Ink taken away, and where it was: what the eraser, a deleted selection, and *Clear* all are.
    ///
    /// The strokes are kept rather than dropped, which is the difference between an eraser that can be undone
    /// and one that cannot. `removed` is in ascending index order, so putting them back is a sequence of
    /// inserts at the places they came from.
    Erased {
        /// Each stroke that went, with the index it held.
        removed: Vec<(usize, Arc<Stroke>)>,
    },
    /// Ink moved in place: which strokes, and by how much. What a lasso's drag is.
    Shifted {
        /// The indices of the strokes that moved, in ascending order.
        strokes: Vec<usize>,
        /// How far they moved, in the paper's own units.
        by: (f32, f32),
    },
}

impl Edit {
    /// What redo does — and what a command does the first time.
    ///
    /// Answers whether the page changed. An edit whose strokes are no longer where it expects them (a log
    /// replayed against ink that has moved on) does nothing rather than something arbitrary, which is what
    /// makes a stale history harmless instead of destructive.
    pub fn apply(&self, page: &mut Page<'_>) -> bool {
        match self {
            Edit::Written { at, strokes } => insert(page, *at, strokes),

            Edit::Erased { removed } => {
                // Validate the entire edit before removing anything. A reloaded
                // stroke can have the same ink but a different Arc.
                if !ordered(removed)
                    || !removed.iter().all(|(i, expected)| {
                        page.strokes.get(*i).is_some_and(|s| s.same_ink(expected))
                    })
                {
                    return false;
                }
                let (strokes, flags) = page.aligned();
                for (index, _) in removed.iter().rev() {
                    strokes.remove(*index);
                    flags.remove(*index);
                }
                true
            }

            Edit::Shifted { strokes, by } => shift(page, strokes, *by),
        }
    }

    /// What undo does: the same edit, the other way round.
    pub fn revert(&self, page: &mut Page<'_>) -> bool {
        match self {
            Edit::Written { at, strokes } => {
                let Some(end) = at.checked_add(strokes.len()) else {
                    return false;
                };
                let Some(actual) = page.strokes.get(*at..end) else {
                    return false;
                };
                if strokes.is_empty() || !actual.iter().zip(strokes).all(|(a, b)| a.same_ink(b)) {
                    return false;
                }
                let (ink, flags) = page.aligned();
                ink.drain(*at..end);
                flags.drain(*at..end);
                true
            }

            Edit::Erased { removed } => {
                // Each successful insertion makes one more position available.
                if !ordered(removed)
                    || removed
                        .iter()
                        .enumerate()
                        .any(|(offset, (i, _))| *i > page.strokes.len() + offset)
                {
                    return false;
                }
                let (ink, flags) = page.aligned();
                for (i, stroke) in removed {
                    ink.insert(*i, Arc::clone(stroke));
                    flags.insert(*i, false);
                }
                true
            }

            Edit::Shifted { strokes, by } => shift(page, strokes, (-by.0, -by.1)),
        }
    }
}

fn ordered(removed: &[(usize, Arc<Stroke>)]) -> bool {
    !removed.is_empty() && removed.is_sorted_by(|a, b| a.0 < b.0)
}

impl Page<'_> {
    /// Selection is transient. Repair missing or excess flags before changing the stroke list.
    fn aligned(&mut self) -> (&mut Vec<Arc<Stroke>>, &mut Vec<bool>) {
        let flags = Arc::make_mut(self.selected);
        flags.resize(self.strokes.len(), false);
        (Arc::make_mut(self.strokes), flags)
    }
}

fn insert(page: &mut Page<'_>, at: usize, strokes: &[Arc<Stroke>]) -> bool {
    if strokes.is_empty() || at > page.strokes.len() {
        return false;
    }
    let (ink, flags) = page.aligned();
    ink.splice(at..at, strokes.iter().cloned());
    flags.splice(at..at, std::iter::repeat_n(false, strokes.len()));
    true
}

fn valid_shift(indices: &[usize], by: (f32, f32)) -> bool {
    by.0.is_finite()
        && by.1.is_finite()
        && !indices.is_empty()
        && indices.is_sorted_by(|a, b| a < b)
}

/// Moves the strokes at `indices` by `by`, rebuilding the geometry a move invalidates.
fn shift(page: &mut Page<'_>, indices: &[usize], by: (f32, f32)) -> bool {
    if by == (0.0, 0.0)
        || !valid_shift(indices, by)
        || indices.last().is_some_and(|i| *i >= page.strokes.len())
    {
        return false;
    }
    let strokes = Arc::make_mut(page.strokes);
    for &index in indices {
        Arc::make_mut(&mut strokes[index]).translate(by, page.detail);
    }

    // A move is the one edit a stroke count cannot see, so the page counts it: this is what tells the note
    // that what is on disk is not what is in hand (see `NoteApp::persist`).
    *page.shifts += 1;
    true
}

/// What a page's history went through since the note was last told about it.
///
/// The contract between the model and the note's file, and the reason the store keeps no cursor of its own to
/// argue with: the app says where the applied history *ends* ([`Self::applied`], the ordinal of its last edit),
/// and the note writes what it is told. A tail and a number, and the two sides cannot come to disagree about
/// where they are.
#[derive(Clone, Debug, Default)]
pub struct HistoryUpdate {
    /// The edits to append to the log, oldest first: the tail of the applied history the note has not been told
    /// about. They take the place of everything the note holds from their own first ordinal onwards — which is
    /// how a branch of undone edits is dropped when a new edit is made over it.
    pub appended: Vec<Edit>,
    /// How many edits have been applied: the ordinal of the last one, and the page's cursor.
    pub applied: u64,
    /// How many strokes the page has now.
    pub count: usize,
}

/// A page's history: the edits that have been made, and the ones taken back.
///
/// The applied history is a *run*, and the note knows it by ordinal: the app counts the edits it has applied and
/// tells the note where the run now ends, so neither side has to keep a position in the other's list. The tail
/// the note has not heard about is a slice of `done` rather than a second copy of anything, which is also what
/// makes an edit that was undone and then replaced — a stroke drawn over an undone one — come out right: what is
/// not in `done` is not in the log.
#[derive(Debug, Default)]
pub struct History {
    /// The edits the page's ink has, oldest first. Bounded by [`HISTORY_EDITS`]: the oldest are dropped.
    done: VecDeque<Edit>,
    /// Undo order, with the next edit to redo at the back.
    undone: VecDeque<Edit>,
    /// Offset from the oldest in-memory edit to the cursor sent to the writer.
    saved_cursor: usize,
    /// Length of the saved prefix, including edits still available for redo.
    /// Moving the cursor alone must never overwrite the rest of the redo branch.
    saved_len: usize,
    /// How many edits have been applied: the cursor's own value.
    applied: u64,
}

impl History {
    /// A history that has seen nothing: a page nothing has been done to.
    pub fn new() -> Self {
        History::default()
    }

    /// Restore the two stacks. The last entry in `done` is the next undo and the last
    /// entry in `undone` is the next redo. `applied` is the absolute cursor on disk.
    pub fn loaded(done: Vec<Edit>, undone: Vec<Edit>, applied: u64) -> Self {
        // The note's own log can be deeper than a session's memory, in the redo direction as much as the
        // undo one — and an edit one direction holds is ink the page has written twice. The newest are the
        // ones a reader is walking towards, so the oldest of them go first, exactly as `undo` sheds its own.
        let mut done = VecDeque::from(done);
        let mut undone = VecDeque::from(undone);

        while done.len() > HISTORY_EDITS {
            done.pop_front();
        }

        while undone.len() > HISTORY_EDITS {
            undone.pop_front();
        }

        History {
            saved_cursor: done.len(),
            saved_len: done.len() + undone.len(),
            done,
            undone,
            applied,
        }
    }

    /// How many edits the page's ink has, in memory.
    pub fn depth(&self) -> usize {
        self.done.len()
    }

    /// How many edits have been taken back, in memory.
    pub fn forward(&self) -> usize {
        self.undone.len()
    }

    /// How many edits have been applied, in the log's own terms: the cursor.
    ///
    /// Read by the tests that check where a cursor is after a write, a reopen, and a step backwards — the numbers a
    /// person never sees, because the *status line* says what a page's history holds instead.
    #[cfg(test)]
    pub fn applied(&self) -> u64 {
        self.applied
    }

    /// Whether [`History::undo`] would do anything.
    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    /// Whether [`History::redo`] would do anything.
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// How many of the applied edits the note already holds: where the tail the note has not heard about begins.
    ///
    /// What the app asks before reading *deeper* into the note's log: the edits below the cursor are the applied
    /// history, and the newest of them are the ones memory holds — so this is how far past them to look (see
    /// `NoteApp::deepen`).
    pub fn in_note(&self) -> usize {
        self.saved_cursor
    }

    /// Records an edit the page has already been given: what a command does with it once it has happened.
    ///
    /// The edit is *not* applied here. Applying is the page's job (see `InkDocument::record`), because the two
    /// directions of an edit have to be one piece of code, and an undo has to run the same `revert` a record
    /// runs.
    pub fn record(&mut self, edit: Edit) {
        // A new edit ends the redo branch: what was taken back is no longer something to put forward. The note is
        // told the same thing by the cursor it is given — the tail it is sent takes the place of everything it
        // holds from the first of those edits onwards — so nothing here has to count what was dropped.
        // An undo and a new edit can both happen before the next save.
        self.saved_len = self.saved_len.min(self.done.len());
        self.done.push_back(edit);
        self.applied += 1;
        self.undone.clear();

        // Bounded, and never at the expense of what the note has not been told: the oldest edit goes, so only the
        // *deepest* undo is lost. What is left is still a run of edits that follow one another, which is all a
        // stack needs — and while a write is in hand the run may stand over the limit rather than dropping an
        // edit the log would then never hear about (a write is a fraction of a second away).
        while self.done.len() > HISTORY_EDITS && self.saved_len > 0 {
            self.done.pop_front();
            self.saved_len -= 1;
            self.saved_cursor = self.saved_cursor.saturating_sub(1);
        }
    }

    /// Takes the most recent edit back: the stack's half of an undo, where the edit's own [`Edit::revert`] is
    /// the page's half.
    ///
    /// Answers whether it went. An edit whose strokes are no longer where it recorded them does nothing and
    /// stays on the stack, which is what keeps a history that no longer fits its page from quietly corrupting
    /// it.
    pub fn undo(&mut self, page: &mut Page<'_>) -> bool {
        let Some(edit) = self.done.pop_back() else {
            return false;
        };

        if self.applied == 0 || !edit.revert(page) {
            self.done.push_back(edit);
            return false;
        }

        self.undone.push_back(edit);
        self.applied -= 1;

        // The redo branch is bounded too, and for the same reason `done` is: an edit that was taken back is
        // still holding the ink it was made of, so an undo held open — a key held down, a loop in a script —
        // would grow it without limit. What goes is the **farthest forward** redo, and that is the safe end:
        // undo never reaches it at all (it works from `done`), so dropping it takes away something the page
        // cannot be put forward to rather than something it could be put back from, and what is left is still
        // the *newest* run of edits, which is the run a reader pressing undo-then-redo walks. The edit's own
        // revert stays the only thing that decides whether a page can be put forward, so a page whose redo
        // branch is shorter than it was still has every redo that is left working exactly as it did.
        while self.undone.len() > HISTORY_EDITS {
            self.undone.pop_front();
            self.saved_len = self.saved_len.min(self.done.len() + self.undone.len());
        }

        true
    }

    /// Puts the most recently taken-back edit forward again.
    pub fn redo(&mut self, page: &mut Page<'_>) -> bool {
        let Some(edit) = self.undone.pop_back() else {
            return false;
        };

        if !edit.apply(page) {
            self.undone.push_back(edit);
            return false;
        }

        self.done.push_back(edit);
        self.applied += 1;
        true
    }

    /// Puts an older edit at the bottom of what undo can reach: how a page goes deeper than a session's memory.
    ///
    /// The cursor does not move. This edit has *already* been applied — it is one the note knows about and
    /// memory had dropped — so putting it back at the bottom of the stack restores an undo that had been lost
    /// to the limit, and nothing about the page changes.
    pub fn deepened(&mut self, edit: Edit) -> bool {
        if self.done.len() >= HISTORY_EDITS {
            return false;
        }

        self.done.push_front(edit);
        // The front moved, so where the note's unseen tail begins moved with it.
        self.saved_len += 1;
        self.saved_cursor += 1;
        true
    }

    /// What to tell the note, for a write that is about to be handed over.
    ///
    /// Takes the news as it goes, because the caller sends this in the same job as the ink it describes: there is
    /// then no moment where the note has heard about an edit the ink has not, or the other way round.
    pub fn take_update(&mut self, count: usize) -> HistoryUpdate {
        let update = HistoryUpdate {
            appended: self.done.iter().skip(self.saved_len).cloned().collect(),
            applied: self.applied,
            count,
        };

        self.saved_cursor = self.done.len();
        self.saved_len = self.saved_len.max(self.saved_cursor);
        update
    }
}

/// The kind byte at the front of an edit's bytes, so that a build meeting an edit it does not know can say so
/// rather than read it as one of its own.
const WRITTEN: u8 = 1;
const ERASED: u8 = 2;
const SHIFTED: u8 = 3;

impl Edit {
    /// The edit as the bytes a note's log holds.
    ///
    /// A header, then one sealed chunk of every stroke the edit holds (see [`chunk::seal`]). The strokes go
    /// through the *same* codec a page's ink goes through, which is what makes a logged edit hold **ink** rather
    /// than a description of an operation: a build that has changed what an edit *means* can still read
    /// yesterday's strokes, and a payload cannot describe a change the page is not in a position to make.
    pub fn encode(&self) -> Result<Vec<u8>> {
        fn word(value: usize) -> Result<[u8; 4]> {
            u32::try_from(value).map(u32::to_le_bytes).map_err(|_| {
                Variant::Misfiled.said("a history index or count exceeds the file format")
            })
        }

        let mut out = Vec::new();

        match self {
            Edit::Written { at, strokes } => {
                out.push(WRITTEN);
                out.extend_from_slice(&word(*at)?);
                out.extend_from_slice(&chunk::seal(&chunk::encode(strokes)?));
            }

            Edit::Erased { removed } => {
                if !ordered(removed) {
                    return Err(
                        Variant::Misfiled.said("erased strokes need strictly increasing indices")
                    );
                }
                out.push(ERASED);
                out.extend_from_slice(&word(removed.len())?);
                for (index, _) in removed {
                    out.extend_from_slice(&word(*index)?);
                }

                let strokes: Vec<_> = removed.iter().map(|(_, stroke)| stroke.as_ref()).collect();
                out.extend_from_slice(&chunk::seal(&chunk::encode(&strokes)?));
            }

            Edit::Shifted { strokes, by } => {
                if !valid_shift(strokes, *by) {
                    return Err(Variant::Misfiled.said("invalid shift in a history row"));
                }
                out.push(SHIFTED);
                out.extend_from_slice(&word(strokes.len())?);
                for index in strokes {
                    out.extend_from_slice(&word(*index)?);
                }

                out.extend_from_slice(&by.0.to_le_bytes());
                out.extend_from_slice(&by.1.to_le_bytes());
            }
        }

        Ok(out)
    }

    /// The edit a log row holds, from the bytes [`Self::encode`] wrote.
    ///
    /// Every length is checked against what is actually there, and the strokes are checked by their own CRC on
    /// the way out (see [`chunk::open_sealed`]): a row that cannot be read is an error the app reports, and never
    /// a page with the wrong ink on it.
    pub fn decode(bytes: &[u8]) -> Result<Edit> {
        let (&kind, bytes) = bytes
            .split_first()
            .ok_or_else(|| Error::Note("a history row of this note is empty".into()))?;
        let mut read = Reading { bytes };

        match kind {
            WRITTEN => {
                let at = read.count()?;
                let strokes = open_strokes(read.bytes, None)?;

                Ok(Edit::Written { at, strokes })
            }

            ERASED => {
                let count = read.count()?;
                let indices = read.indices(count)?;
                if !indices.is_sorted_by(|a, b| a < b) {
                    return Err(
                        Variant::Misfiled.said("erased strokes need strictly increasing indices")
                    );
                }
                let strokes = open_strokes(read.bytes, Some(count))?;

                Ok(Edit::Erased {
                    removed: indices.into_iter().zip(strokes).collect(),
                })
            }

            SHIFTED => {
                let count = read.count()?;
                let indices = read.indices(count)?;

                let by = (read.decimal()?, read.decimal()?);
                if !read.bytes.is_empty() || !valid_shift(&indices, by) {
                    return Err(Variant::Misfiled.said("invalid shift in a history row"));
                }
                Ok(Edit::Shifted {
                    strokes: indices,
                    by,
                })
            }

            other => Err(Variant::NewerBuild.said(format!(
                "this note's history holds an edit of kind {other}, which this build does not know"
            ))),
        }
    }
}

/// The strokes at the end of an edit's bytes, from the sealed chunk that carries them.
///
/// Only an erased edit has an external count, one stroke for each recorded index.
fn open_strokes(blob: &[u8], expected: Option<usize>) -> Result<Vec<Arc<Stroke>>> {
    let strokes = chunk::open_with_count(blob, expected)?;
    if strokes.is_empty() {
        return Err(Variant::Misfiled.said("an edit of this note's history holds no ink"));
    }
    Ok(strokes.into_iter().map(Arc::new).collect())
}

struct Reading<'a> {
    bytes: &'a [u8],
}

impl Reading<'_> {
    /// One little-endian `u32` read as a count or an index.
    fn count(&mut self) -> Result<usize> {
        Ok(self.number()? as usize)
    }

    /// One little-endian `u32`.
    fn number(&mut self) -> Result<u32> {
        let (&word, rest) = self.bytes.split_first_chunk().ok_or_else(|| {
            Variant::Truncated.said("a history row of this note ends in the middle of a number")
        })?;
        self.bytes = rest;
        Ok(u32::from_le_bytes(word))
    }

    /// One `f32`, for the offset a shifted edit carries.
    fn decimal(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.number()?))
    }

    /// `count` stroke indices.
    fn indices(&mut self, count: usize) -> Result<Vec<usize>> {
        if count > self.bytes.len() / 4 {
            return Err(Variant::Truncated.said("a history row ends in the middle of its indices"));
        }
        (0..count).map(|_| self.count()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::{Bounds, InkPoint};

    /// A finished line of ink, for the tests that have to hold one.
    fn stroke(x: f32, color: u32) -> Arc<Stroke> {
        let mut stroke = Stroke::new(InkPoint::new(x, 10.0, 2.0), color);
        stroke.points.push(InkPoint::new(x + 40.0, 12.0, 2.0));
        stroke.close();
        Arc::new(stroke)
    }

    /// Every kind of edit the model can hold.
    fn edits() -> Vec<Edit> {
        vec![
            Edit::Written {
                at: 3,
                strokes: vec![stroke(0.0, 0x11_11_11), stroke(30.0, 0x22_22_22)],
            },
            Edit::Erased {
                removed: vec![(0, stroke(10.0, 0x22_22_22)), (2, stroke(30.0, 0x33_33_33))],
            },
            Edit::Shifted {
                strokes: vec![1, 4, 9],
                by: (12.5, -3.25),
            },
        ]
    }

    /// An edit is written down as ink and read back as the same edit, to the byte.
    ///
    /// The payload is *strokes* rather than a description of an operation — the same codec a page's ink goes
    /// through — so a round trip is not a re-encoding of something the model meant, it is the same bytes again.
    #[test]
    fn an_edit_round_trips_through_its_bytes() {
        for edit in edits() {
            let bytes = edit.encode().expect("an edit encodes");
            let back = Edit::decode(&bytes).expect("an edit decodes");

            assert_eq!(
                back.encode().expect("it encodes again"),
                bytes,
                "the same edit, to the byte"
            );
        }
    }

    /// An edit applied to a page whose selection mask is out of step repairs it rather than panicking.
    ///
    /// The mask is a flag per stroke, and it is the one part of a page that is *not* stored anywhere: a page read
    /// back out of a note arrives with none of it (see `InkDocument::from_strokes`). Writing the first stroke on such
    /// a page used to index past the end of that empty list and take the process down, which is why the repair is
    /// here as well as at the source — an edit is about *ink*, and a view of it must never be fatal.
    #[test]
    fn an_edit_repairs_a_mask_that_is_out_of_step() {
        let mut strokes: Arc<Vec<Arc<Stroke>>> = Arc::new(vec![
            stroke(0.0, 0x11_11_11),
            stroke(10.0, 0x22_22_22),
            stroke(20.0, 0x33_33_33),
        ]);
        let mut selected: Arc<Vec<bool>> = Arc::new(Vec::new());
        let mut shifts = 0;

        {
            let mut page = Page {
                strokes: &mut strokes,
                selected: &mut selected,
                shifts: &mut shifts,
                detail: 1.0,
            };

            assert!(
                Edit::Written {
                    at: 3,
                    strokes: vec![stroke(30.0, 0x44_44_44)],
                }
                .apply(&mut page),
                "a stroke written at the end of the page"
            );
        }

        assert_eq!(strokes.len(), 4);
        assert_eq!(
            selected.len(),
            4,
            "the mask came into step with the ink rather than past the end of it"
        );
        assert!(selected.iter().all(|flag| !flag), "nothing new is in hand");

        // A mask *longer* than the ink is repaired the same way, and taking a stroke away keeps the two equal.
        selected = Arc::new(vec![true; 9]);

        {
            let mut page = Page {
                strokes: &mut strokes,
                selected: &mut selected,
                shifts: &mut shifts,
                detail: 1.0,
            };

            assert!(Edit::Erased {
                removed: vec![(0, stroke(0.0, 0x11_11_11))],
            }
            .apply(&mut page));
        }

        assert_eq!(strokes.len(), 3);
        assert_eq!(selected.len(), 3, "one flag per stroke, still");
    }

    /// A decoded edit still names its strokes, and holds the ink of them.
    #[test]
    fn a_decoded_edit_still_names_its_strokes() {
        let edit = Edit::Erased {
            removed: vec![(0, stroke(10.0, 0x22_22_22)), (2, stroke(30.0, 0x33_33_33))],
        };

        match Edit::decode(&edit.encode().expect("an edit encodes")).expect("it decodes") {
            Edit::Erased { removed } => {
                assert_eq!(
                    removed.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
                    vec![0, 2],
                    "the places came back"
                );
                assert_eq!(removed[0].1.points[0].x, 10.0, "and the ink with them");
                assert_eq!(removed[1].1.color, 0x33_33_33);

                assert_eq!(
                    removed[0].1.bounds,
                    Bounds::new((10.0, 10.0), (50.0, 12.0)),
                    "with the geometry an edit's strokes are put back by"
                );
            }
            other => panic!("an erased edit came back as {other:?}"),
        }
    }

    /// An edit of a kind this build does not know is refused by name rather than read as one of its own.
    #[test]
    fn what_cannot_be_read_is_refused_by_name() {
        let error = Edit::decode(&[9, 0, 0, 0, 0]).expect_err("kind 9 is not an edit");
        assert!(error.to_string().contains("kind 9"), "{error}");

        let error = Edit::decode(&[WRITTEN, 1, 0]).expect_err("a row that ends mid-number");
        assert!(error.to_string().contains("middle of a number"), "{error}");

        assert!(Edit::decode(&[]).is_err(), "an empty row is not an edit");
    }

    /// A move is the one edit a stroke count cannot see, so the page counts it — and the count is a fact about
    /// the page, not about the history: it is what the note's write path reads.
    #[test]
    fn a_move_is_counted() {
        let strokes = vec![stroke(0.0, 0x11_11_11), stroke(100.0, 0x11_11_11)];
        let mut strokes = std::sync::Arc::new(strokes);
        let mut selected = std::sync::Arc::new(vec![false, false]);
        let mut shifts = 0;

        let mut page = Page {
            strokes: &mut strokes,
            selected: &mut selected,
            shifts: &mut shifts,
            detail: 1.0,
        };

        let move_it = |page: &mut Page<'_>| {
            Edit::Shifted {
                strokes: vec![1],
                by: (10.0, 0.0),
            }
            .apply(page)
        };

        assert!(move_it(&mut page));
        assert_eq!(*page.shifts, 1, "a move is counted");

        assert!(Edit::Shifted {
            strokes: vec![1],
            by: (10.0, 0.0),
        }
        .revert(&mut page));
        assert_eq!(*page.shifts, 2, "and so is the undo of one");
        assert_eq!(page.strokes[1].points[0].x, 100.0, "the line is back");
    }

    #[test]
    fn stale_batches_leave_the_entire_page_and_stack_untouched() {
        let a = stroke(0., 1);
        let b = stroke(20., 2);
        let original = Arc::new(vec![a.clone(), b.clone()]);
        let flags = Arc::new(vec![true, false]);
        let mut page = Page {
            strokes: &mut original.clone(),
            selected: &mut flags.clone(),
            shifts: &mut 0,
            detail: 1.,
        };
        let written = Edit::Written {
            at: 0,
            strokes: vec![b.clone(), b.clone()],
        };
        let mut history = History::loaded(vec![written], vec![], 1);
        assert!(!history.undo(&mut page));
        assert_eq!(
            (history.depth(), history.forward(), history.applied()),
            (1, 0, 1)
        );
        assert!(!Edit::Erased {
            removed: vec![(0, b.clone()), (1, b.clone())]
        }
        .apply(&mut page));
        assert!(!Edit::Erased {
            removed: vec![(0, a), (4, b)]
        }
        .revert(&mut page));
        assert!(!Edit::Shifted {
            strokes: vec![0, 2],
            by: (1., 1.)
        }
        .apply(&mut page));
        assert!(Arc::ptr_eq(page.strokes, &original));
        assert!(Arc::ptr_eq(page.selected, &flags));
        assert_eq!(*page.shifts, 0);
    }

    #[test]
    fn a_branch_before_the_next_save_replaces_the_undone_edit() {
        let a = stroke(0., 1);
        let mut page = Page {
            strokes: &mut Arc::new(vec![a.clone()]),
            selected: &mut Arc::new(vec![true]),
            shifts: &mut 0,
            detail: 1.,
        };
        let mut history = History::loaded(
            vec![Edit::Written {
                at: 0,
                strokes: vec![a],
            }],
            vec![],
            1,
        );
        assert!(history.undo(&mut page));
        let new = Edit::Written {
            at: 0,
            strokes: vec![stroke(2., 3)],
        };
        assert!(new.apply(&mut page));
        history.record(new);
        let update = history.take_update(1);
        assert_eq!(update.applied, 1);
        assert_eq!(update.appended.len(), 1);
        assert!(!history.can_redo());
    }

    #[test]
    fn truncated_edits_and_trailing_data_are_rejected() {
        for edit in edits() {
            let mut bytes = edit.encode().unwrap();
            for n in 0..bytes.len() {
                assert!(Edit::decode(&bytes[..n]).is_err());
            }
            bytes.push(0);
            assert!(Edit::decode(&bytes).is_err());
        }
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn an_index_too_large_for_the_file_is_rejected() {
        assert!(Edit::Written {
            at: usize::MAX,
            strokes: vec![stroke(0., 1)]
        }
        .encode()
        .is_err());
    }

    #[test]
    fn malformed_edits_cannot_be_saved() {
        for edit in [
            Edit::Shifted {
                strokes: vec![1],
                by: (f32::NAN, 0.),
            },
            Edit::Shifted {
                strokes: vec![2, 2],
                by: (1., 0.),
            },
            Edit::Erased {
                removed: vec![(2, stroke(1., 0)), (0, stroke(2., 0))],
            },
        ] {
            assert!(edit.encode().is_err());
        }
    }
}
