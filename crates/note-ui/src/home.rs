//! The screen the app opens on: what you were writing, and the way back to it.
//!
//! ## Why a screen rather than a dialog
//!
//! The window is the app: a sheet, a floating bar, and a status line. A list of recent notes is a
//! *place to be* rather than a question to answer, and it is where the app already starts — on an
//! empty sheet, with nothing to write on. Making it a place keeps one window, one pen capture and
//! one set of pumps; a modal would have to be dismissed before the pen had anywhere to go.
//!
//! ## The list is the library's list
//!
//! The rows are a [`List`] with a [`ListDelegate`], not a hand-drawn column: the library's list owns
//! the scrolling, the highlight, the keyboard (arrows, Enter, Escape), the search box, the empty
//! state and the loading state, and it draws them in the theme the app already set. What this module
//! supplies is the *data* — one row per note the app remembers — and what a confirmation means:
//! opening that note.
//!
//! That is why there is no windowing arithmetic here: a virtualised list shows the rows that fit and
//! asks for the ones it needs, so forty notes and four hundred cost the same to open.
//!
//! ## What is read, and when
//!
//! A row needs four facts: what the note is called, which file it came from, how much is in it, and
//! how long ago it was opened. Everything but the counts is in [`crate::recent`]'s index, so a launch
//! costs a `stat` per note rather than a database read; the counts of the notes whose database has
//! changed are read by [`scan`], off the UI thread, and land in the rows when they arrive.
//!
//! ## The keyboard
//!
//! The list takes the keyboard when it has focus: arrows move, Enter opens, Escape cancels, and a
//! typed character lands in the search box the list draws for itself — which is how a screen with no
//! text field of its own is still typed into. The chords that are the *app's* rather than the list's
//! (a new sheet, an open and a save — ⌘N, ⌘O and ⌘S) are bound
//! as actions, the way [`crate::app`]'s undo and redo are.
//!
//! ## The mouse
//!
//! One click *chooses* a row and two open it — the count is the platform's, so a double click is
//! whatever the user's own settings say it is (see [`opens_on_click`]). Choosing is what makes the
//! highlight mean something and what makes the later gestures possible: a right-click acts on the row
//! it was made on, and acting on a row that is not the one on screen would be acting on a guess.
//!
//! A right-click opens a menu: open the note, rename it, or take it out of the list. Renaming puts a
//! field in the row, holding the name it shows now; Enter keeps the name, and Escape — or a click
//! away, or the field losing focus — leaves it as it was, because a half-typed name is not a name.
//!
//! The same menu is available from the ellipsis. Removing an entry from
//! recent notes leaves the file on disk.
//!
//! ## The tick
//!
//! Checked notes can be exported or reviewed for upload. The selection
//! bar counts every checked folder across filters and search results.
//! Successful transfers clear their own ticks.
//!
//! ## Names
//!
//! A note's name is the *note's* (see [`crate::store::META_TITLE`]), not this list's: renaming writes
//! one `meta` row in the note's database and then tells the index what the note answered. So a folder
//! carried to another machine arrives with its name on it, and the index stays what it is — a cache.
//!
//! A name is what a note is *called*, never what it *is*: the folder keeps the name it was made with
//! (a digest of the file, or the moment a blank sheet was made), because that name is what makes
//! importing the same PDF twice find the same note. An empty name is a legitimate answer and the
//! normal state — the row then shows the name the list derives.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::list::{List, ListDelegate, ListItem, ListState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IndexPath, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::library::{selection_count, Layout};
use crate::app::NoteApp;
use crate::error::Result;
use crate::keys;
use crate::note;
use crate::recent::{self, Recent, Recents, Stamp};
use crate::store::{Facts, NoteStore};
use crate::ui::{action, empty, heading, icons, local_mark};

/// How long after a click a confirmation still counts as that click's.
///
/// A click and the confirmation it causes arrive in the same event, so this window is generous — what
/// it is *not* is open-ended: an Enter pressed a moment later is the keyboard's Enter, which opens,
/// and a stamp from a click a second ago must not turn it into a click that only chooses.
const CLICK_WINDOW: Duration = Duration::from_millis(250);

/// Whether a click on a row opens the note.
///
/// One click *chooses* a row — that is what a list does, and what makes the highlight mean something —
/// and two open it. The count comes from the platform, so a double click is whatever the user's own
/// settings say it is, and the first click of a double click arrives as a click of its own: choose,
/// then open. Kept a function of its own because it is the whole of the rule, and because a rule about
/// clicks should be testable without a window.
pub fn opens_on_click(count: usize) -> bool {
    count >= 2
}

/// Which entries a query keeps, in the order they are drawn.
///
/// Kept a function of its own — and a pure one — so that what the search box does is testable
/// without a window: the delegate's `perform_search` is this, plus telling the list to redraw.
pub fn visible_indices(entries: &[Recent], query: &str) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches(entry, query))
        .map(|(index, _)| index)
        .collect()
}

/// Whether an entry is kept by the query.
///
/// Everything a row *says* is searchable, because a row's words are how a person remembers which note
/// it is: the name, the document, the folder, and the file it came from.
///
/// The *name* searched is the one the row shows, which is not always one the note carries: an unnamed
/// note shows the words the list derives from its folder ("Blank sheet"), and searching for those
/// words has to find it — a person searching for what is on screen is asking a fair question.
///
/// The file is searched only when there *is* one. A row with no file says "written in cheap-note",
/// and searching that sentence would make every note in the list match half the alphabet — a search
/// that keeps everything is worse than no search at all.
pub(crate) fn matches(entry: &Recent, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }

    let needle = query.to_lowercase();
    let folder = entry
        .folder
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let shown = entry.shown_title();
    let mut haystacks = vec![
        shown.to_lowercase(),
        entry.document.clone().unwrap_or_default().to_lowercase(),
        folder.to_lowercase(),
    ];

    if let Some(source) = &entry.source {
        haystacks.push(source.to_string_lossy().to_lowercase());
    }

    haystacks.iter().any(|text| text.contains(&needle))
}

/// What a scan sees, off the UI thread.
///
/// Two things: the folders in the notes folder that are notes — so that one carried in from another
/// machine is adopted — and the counts of the entries whose database has changed since the last
/// scan, so that a launch normally reads no database at all.
///
/// The counts are read with a write-capable connection because that is the only kind this app knows
/// how to open: `note.db` may be in WAL mode, whose readers need the `-shm` file to exist. Nothing
/// is written — the store is dropped as soon as its summary is taken, and a summary is two counts
/// and one small read.
pub fn scan(
    root: &Path,
    known: &[(PathBuf, Option<Stamp>)],
) -> (Vec<PathBuf>, Vec<(PathBuf, Stamp, Facts)>) {
    let found = note::notes_in(root).unwrap_or_default();
    let mut articles = Vec::new();

    for (folder, stamp) in known {
        let database = folder.join(note::NOTE_DB);
        let Some(fresh) = Stamp::of(&database) else {
            // The note is gone; `reconcile` is what says so.
            continue;
        };

        if *stamp == Some(fresh) {
            continue;
        }

        if let Ok(store) = NoteStore::open(&database) {
            if let Ok(facts) = store.facts() {
                articles.push((folder.clone(), fresh, facts));
            }
        }
    }

    (found, articles)
}

/// The right-click menu for one row: what can be done with the note it names.
///
/// Three things, in the order a person reaches for them: open it, rename it, and take it out of this
/// list. *Remove from recent notes* is last — the note itself is a folder with the writing in it
/// and is not touched, and the words are the only place that can be said.
///
/// The menu acts on the row it was opened on — the `entry` is captured, not looked up by highlight —
/// so a menu opened on a row acts on that row even if the highlight has moved since.
fn row_menu(menu: PopupMenu, app: WeakEntity<NoteApp>, entry: Recent) -> PopupMenu {
    let open = {
        let app = app.clone();
        let entry = entry.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            app.update(cx, |app, cx| app.open_entry(entry.clone(), cx))
                .ok();
        }
    };

    let rename = {
        let app = app.clone();
        let entry = entry.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            app.update(cx, |app, cx| app.rename_entry(entry.clone(), cx))
                .ok();
        }
    };

    let forget = {
        let app = app.clone();
        let entry = entry.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            app.update(cx, |app, cx| app.forget_entry(entry.clone(), cx))
                .ok();
        }
    };

    menu.item(
        PopupMenuItem::new("Open")
            .icon(IconName::BookOpen)
            .on_click(open),
    )
    .separator()
    .item(
        PopupMenuItem::new("Rename")
            .icon(IconName::PencilLine)
            // A note that is not on disk cannot be renamed: the name lives *in* the note.
            .disabled(entry.gone)
            .on_click(rename),
    )
    .item(
        PopupMenuItem::new("Remove from recent notes")
            .icon(IconName::ListMinus)
            .on_click(forget),
    )
}

/// The ticked notes' folders, in the order the list shows them.
///
/// The list's order rather than the order they were clicked: two exports of the same three notes should
/// be the same file, and a person ticking rows from bottom to top has not asked for a different order
/// from one ticking them from the top down. A row whose note is no longer on disk is left out — there is
/// nothing to pack — rather than being an error at the last moment.
///
/// A free function over the entries rather than a method, so the rule is testable without a window: the
/// delegate needs a list and an input field, and the rule needs neither.
fn ticked_in_list_order(entries: &[Recent], ticked: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
    entries
        .iter()
        .filter(|entry| ticked.contains(&entry.folder) && !entry.gone)
        .map(|entry| entry.folder.clone())
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Filter {
    #[default]
    All,
    Notebooks,
    Pdfs,
}

impl Filter {
    fn title(self) -> &'static str {
        match self {
            Self::All => "Recent notes",
            Self::Notebooks => "Notebooks",
            Self::Pdfs => "PDFs",
        }
    }

    fn indices(self, entries: &[Recent], query: &str) -> Vec<usize> {
        let mut visible = visible_indices(entries, query);
        if self != Self::All {
            visible.retain(|&i| entries[i].document.is_some() == (self == Self::Pdfs));
        }
        visible
    }
}

/// What the list draws: one row per note the app remembers, narrowed by what has been typed.
///
/// The list asks this for a count, for a row, and for what a confirmation means. It owns everything
/// else — the highlight, the scrolling, the search box, the keys — see [`ListDelegate`].
pub struct RecentsDelegate {
    /// Every entry the app remembers, newest first.
    all: Vec<Recent>,
    /// The entries the query keeps, as indices into [`Self::all`], in the order they are drawn.
    visible: Vec<usize>,
    /// What the search box currently holds, so that new entries are filtered by it too.
    query: String,
    filter: Filter,
    /// The row the list has highlighted.
    selected: Option<IndexPath>,
    /// The last click on a row, and when it happened.
    ///
    /// The list confirms on *every* click, and by then the click count is no longer in hand: this is
    /// where it is kept. See [`RecentsDelegate::confirm`].
    last_click: Option<(usize, Instant)>,
    /// The row whose name is being typed, if any.
    ///
    /// The *folder* rather than the row number, because a row number means something different every
    /// time the search box changes.
    renaming: Option<PathBuf>,
    /// The field the name is typed into: one field, put in whichever row is being renamed.
    ///
    /// One field rather than one per row, because a virtualised list draws rows that come and go, and
    /// a field that scrolled out of the window would take the half-typed name with it.
    name_input: Entity<InputState>,
    /// The notes whose rows are ticked, by folder.
    ///
    /// A folder rather than a row index, because a row index is a position in a list that searches and
    /// rescans: a tick that survived a search would be a tick on whatever row happened to land at that
    /// number. The folder is the note's identity everywhere else in the app (see [`crate::recent`]), so a
    /// tick means the note rather than the place it was drawn.
    ///
    /// The selection stays in memory and never changes a note.
    ticked: BTreeSet<PathBuf>,
    /// The app, for the one thing a confirmation does. Weak: this does not own the app.
    app: WeakEntity<NoteApp>,
}

impl RecentsDelegate {
    /// A delegate over `entries`.
    pub fn new(
        entries: Vec<Recent>,
        name_input: Entity<InputState>,
        app: WeakEntity<NoteApp>,
    ) -> Self {
        let visible = visible_indices(&entries, "");

        // The first row starts highlighted, which is what makes Enter mean something the moment the
        // screen appears — and what gives a right-click a row to act on. A list with no rows has
        // nothing to highlight, and nothing to open.
        let selected = visible.first().map(|_| IndexPath::new(0));

        RecentsDelegate {
            all: entries,
            visible,
            query: String::new(),
            filter: Filter::All,
            selected,
            last_click: None,
            renaming: None,
            name_input,
            ticked: BTreeSet::new(),
            app,
        }
    }

    /// Ticks or unticks the note in `folder`.
    pub fn set_ticked(&mut self, folder: &Path, ticked: bool) {
        if ticked {
            self.ticked.insert(folder.to_path_buf());
        } else {
            self.ticked.remove(folder);
        }
    }

    /// How many notes are ticked.
    pub fn ticked_count(&self) -> usize {
        self.ticked.len()
    }

    /// The ticked notes' folders, in the order the list shows them.
    pub fn ticked_folders(&self) -> Vec<PathBuf> {
        ticked_in_list_order(&self.all, &self.ticked)
    }

    /// Clears every tick, which is what a finished export does.
    pub fn clear_ticks(&mut self) {
        self.ticked.clear();
    }

    /// Records a click on a row, for [`Self::confirm`] to read a moment later.
    ///
    /// Called from the row's own click handler, which is a *child* of the list's: the two run on the
    /// same event, this one first.
    pub fn noted_click(&mut self, count: usize) {
        self.last_click = Some((count, Instant::now()));
    }

    /// Replaces what the list holds, keeping the search and the highlight.
    ///
    /// Used whenever the index changes under the list: a note was opened, an entry was forgotten, or
    /// a scan found notes the list had not been told about.
    pub fn set_entries(&mut self, entries: Vec<Recent>) {
        let previous = self.selected_entry().map(|e| e.folder.clone());
        self.all = entries;
        self.visible = self.filter.indices(&self.all, &self.query);
        self.ticked = self.ticked_folders().into_iter().collect();
        // Scans may reorder or drop rows while the user is choosing a note.
        self.selected = previous
            .as_deref()
            .and_then(|path| self.reveal(path))
            .or_else(|| self.visible.first().map(|_| IndexPath::new(0)));
    }

    /// The entry under the highlight.
    pub fn selected_entry(&self) -> Option<&Recent> {
        let row = self.selected?.row;
        self.entry_at(row)
    }

    /// The row this delegate considers chosen.
    ///
    /// The list draws its highlight from *its* own idea of what is chosen, and the choice is decided
    /// here — Enter opens [`Self::selected_entry`] — so [`Home::settle`] compares the two and hands the
    /// list this one when they differ. Without that, a list that has just been filled shows no highlight
    /// at all, and the row Enter would open looks like every other row.
    pub fn selected_path(&self) -> Option<IndexPath> {
        self.selected
    }

    /// The entry a row of the list shows.
    fn entry_at(&self, row: usize) -> Option<&Recent> {
        let index = *self.visible.get(row)?;
        self.all.get(index)
    }

    /// Highlights the entry for `folder`, if the query keeps it showing.
    pub fn reveal(&mut self, folder: &Path) -> Option<IndexPath> {
        let row = self
            .visible
            .iter()
            .position(|index| self.all[*index].folder == folder)?;

        let index = IndexPath::new(row);
        self.selected = Some(index);
        Some(index)
    }

    /// Puts the name field into the row for `folder`, holding the name it has now.
    ///
    /// What it holds is the name the *list shows*, which may be the derived one ("Blank sheet",
    /// "chapter-3"). That is deliberate: a person renaming a note is editing the words they can see,
    /// not an empty box they have to recreate them in.
    pub fn start_rename(
        &mut self,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        let Some(entry) = self.all.iter().find(|entry| entry.folder == folder) else {
            return;
        };

        let written = entry.shown_title();

        self.renaming = Some(folder.to_path_buf());
        self.name_input.update(cx, |input, cx| {
            input.set_value(written, window, cx);
            // Selected, so that the first character typed *replaces* what is showing: a person renaming
            // a note means the new name, not the old one with something appended to it.
            input.select_all(window, cx);
            input.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    /// Whether a row is being renamed.
    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// The folder being renamed, and what the field holds.
    pub fn take_rename(&mut self, cx: &mut App) -> Option<(PathBuf, String)> {
        let folder = self.renaming.take()?;
        let name = self.name_input.read(cx).value().to_string();

        Some((folder, name))
    }

    /// Puts the row back to a row. The name field is left holding what it held.
    pub fn stop_rename(&mut self) {
        self.renaming = None;
    }
}

impl ListDelegate for RecentsDelegate {
    type Item = ListItem;

    /// How many rows the list has.
    fn items_count(&self, _section: usize, _cx: &App) -> usize {
        self.visible.len()
    }

    /// The search box changed: keep the rows whose words match it.
    ///
    /// No task is spawned and nothing is read: forty notes are already in memory, and the answer is a
    /// filter over a handful of strings. A query that *did* have to read something — the notes folder
    /// itself — is the app's business and runs on a worker; see [`Home::scanned`].
    fn perform_search(
        &mut self,
        query: &str,
        _window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        self.last_click = None;
        self.visible = self.filter.indices(&self.all, &self.query);

        // A search that leaves rows showing starts at the top of them, rather than leaving the
        // highlight on a row that may not be there any more.
        self.selected = self.visible.first().map(|_| IndexPath::new(0));
        cx.notify();

        // The containing screen shows the number of matches.
        App::notify(cx, self.app.entity_id());
        Task::ready(())
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let entry = self.entry_at(ix.row)?;
        let layout = Layout::new(window);
        let compact = layout.width < 35.;
        let wide = layout.width >= 52.;
        let renaming = self.renaming.as_ref() == Some(&entry.folder);
        let ticked = self.ticked.contains(&entry.folder);
        let title = entry.shown_title();
        let origin = entry
            .source
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| entry.document.clone())
            .unwrap_or_else(|| "Notebook".into());
        let age = entry.age(recent::now_ms());
        let counts = if entry.counted() {
            entry.counts()
        } else {
            "Counting…".into()
        };
        let detail = if entry.gone {
            format!("Missing on disk · {origin}")
        } else if compact {
            format!("{age} · {counts}")
        } else if wide {
            origin
        } else {
            counts.clone()
        };
        let name = if renaming {
            Input::new(&self.name_input)
                .aria_label("Note name")
                .small()
                .into_any_element()
        } else {
            heading(title.clone())
                .w_full()
                .truncate()
                .into_any_element()
        };
        let tick = Checkbox::new(("note-tick", ix.row))
            .checked(ticked)
            .accessibility_label(format!("Select {title}"))
            .disabled(entry.gone)
            .on_change({
                let app = self.app.clone();
                let folder = entry.folder.clone();
                move |checked, _, cx| {
                    let _ = app.update(cx, |app, cx| app.set_note_ticked(&folder, *checked, cx));
                }
            });
        let more = Button::new(("note-actions", ix.row))
            .ghost()
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("Actions for {title}"))
            .tooltip("Note actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, {
                let app = self.app.clone();
                let entry = entry.clone();
                move |menu, _, _| row_menu(menu, app.clone(), entry.clone())
            });
        let row = h_flex()
            .id(("note-row", ix.row))
            .w_full()
            .h(rems(4.25))
            .items_center()
            .gap(if compact { rems(0.5) } else { rems(1.) })
            // The child sees the click count before the list confirms its selection.
            .on_click({
                let list = cx.entity().downgrade();
                move |event: &ClickEvent, _, cx| {
                    let _ = list.update(cx, |state, _| {
                        state.delegate_mut().noted_click(event.click_count())
                    });
                }
            })
            .context_menu({
                let app = self.app.clone();
                let entry = entry.clone();
                move |menu, _, _| row_menu(menu, app.clone(), entry.clone())
            })
            .child(tick)
            .when(layout.width >= 26., |r| {
                r.child(local_mark(entry.document.is_some(), entry.gone, cx))
            })
            .child(
                v_flex()
                    .id(("note-details", ix.row))
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .tooltip({
                        let full = format!("{} · {}", title, entry.origin());
                        move |window, cx| Tooltip::new(full.clone()).build(window, cx)
                    })
                    .child(name)
                    .child(Label::new(detail).w_full().truncate().text_sm().text_color(
                        if entry.gone {
                            cx.theme().danger
                        } else {
                            cx.theme().muted_foreground
                        },
                    )),
            )
            .when(wide, |r| {
                r.child(
                    Label::new(counts)
                        .w(rems(12.))
                        .truncate()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .when(!compact, |r| {
                r.child(
                    Label::new(age)
                        .w(rems(8.))
                        .text_right()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .child(more);
        Some(
            ListItem::new(ix)
                .py_0()
                .px_3()
                .rounded_lg()
                .when(ticked, |r| r.bg(cx.theme().accent))
                .child(row),
        )
    }

    /// The list moved its highlight.
    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _window: &mut Window,
        _cx: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix;
    }

    /// The row was opened — Enter, or the *second* of two clicks — or the row was chosen.
    ///
    /// The list confirms on every click, and a single click is a *choice* rather than an instruction:
    /// this is where the click count is turned back into the two gestures (see [`opens_on_click`]). A
    /// confirmation that came with no click of its own is the keyboard's, and Enter opens.
    ///
    /// Forgetting a row used to be on the quieter gesture — a ctrl-click — and it is in the right-click
    /// menu now: an action that changes what the list holds should be *named* before it is made, and a
    /// modifier held down while clicking a row says nothing at all.
    fn confirm(
        &mut self,
        _secondary: bool,
        _window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        let clicked_just_now = matches!(
            self.last_click,
            Some((_, at)) if at.elapsed() < CLICK_WINDOW
        );

        if clicked_just_now {
            let count = self.last_click.map(|(count, _)| count).unwrap_or(1);
            if !opens_on_click(count) {
                return;
            }
        }

        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };

        self.app
            .update(cx, |app, cx| app.open_entry(entry, cx))
            .ok();
    }

    fn render_empty(
        &mut self,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let layout = Layout::new(window);
        if !self.query.is_empty() {
            return empty(
                layout.dense,
                IconName::SearchX,
                "No matching notes",
                "Try a different title or file name, or clear the search.",
                cx,
            );
        }
        match self.filter {
            Filter::All => empty(
                layout.dense,
                icons::NOTE,
                "Start your first note",
                "Create a blank note or open a PDF to write on it.",
                cx,
            ),
            Filter::Notebooks => empty(
                layout.dense,
                IconName::Notebook,
                "No notebooks yet",
                "Create a blank note and start writing to save it here.",
                cx,
            ),
            Filter::Pdfs => empty(
                layout.dense,
                icons::PDF,
                "No PDFs yet",
                "Use Open file to start writing on a PDF.",
                cx,
            ),
        }
    }
}

/// The screen the app opens on, and the one Escape returns to.
pub struct Home {
    /// What has been opened, newest first.
    recents: Recents,
    /// The list that draws [`Self::recents`], with its search box and its highlight.
    list: Entity<ListState<RecentsDelegate>>,
    /// Whether the screen is in front of the sheet.
    open: bool,
    /// Whether a scan is running, for the status line.
    scanning: bool,
    /// Whether the list still has to be told what the index holds.
    ///
    /// Recording an entry happens on paths that have no context to notify with — the pen's own path
    /// makes a note, and `persist` runs without a `Context` — so the push is deferred to the frame
    /// that draws the screen, which has both the context and the reason to do it.
    dirty: bool,
    /// Whether the keyboard still has to be put on the list.
    pending: bool,
    /// The note to bring into view when the screen settles.
    reveal: Option<PathBuf>,
    /// The row waiting to be renamed, once there is a window to put the field in.
    ///
    /// A rename is asked for by a menu item, and a menu item has no window to focus a field with — so
    /// the ask is kept here and carried out by [`Self::settle`], on the frame that has one.
    asked: Option<PathBuf>,
    /// What happens when the name field is typed into and answered — Enter, or a click away.
    ///
    /// The subscription is held rather than dropped: dropping it is how a listener stops listening.
    _name_events: Subscription,
}

impl Home {
    /// A screen showing what the index remembers: what the app starts on.
    pub fn open(window: &mut Window, cx: &mut Context<NoteApp>) -> Self {
        let recents = Recents::load();
        let entries = recents.entries().to_vec();
        let app = cx.weak_entity();

        // The name field: one field, put in whichever row is being renamed. Enter is the commit and a
        // click away is a cancel; both arrive as events from the field itself.
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("A name"));
        let _name_events = cx.subscribe_in(
            &name_input,
            window,
            |app, _, event: &InputEvent, window, cx| app.home_name_event(event, window, cx),
        );

        let list =
            cx.new(|cx| ListState::new(RecentsDelegate::new(entries, name_input, app), window, cx));
        list.update(cx, |state, cx| {
            // The search box is the list's own; see `ListDelegate::perform_search`.
            state.set_searchable(true, cx);
            state.focus(window, cx);
        });

        Home {
            recents,
            list,
            open: true,
            scanning: false,
            dirty: false,
            pending: false,
            reveal: None,
            asked: None,
            _name_events,
        }
    }

    /// Whether the screen is in front of the sheet.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Puts the screen in front of the sheet.
    ///
    /// The keyboard is put on the list for real in [`Self::settle`], on the next frame: focus needs
    /// the window, and this is called from places — a keystroke, a button — that have only a context.
    pub fn show(&mut self) {
        self.open = true;
        self.pending = true;
        self.dirty = true;
    }

    /// Gives the window back to the note.
    pub fn hide(&mut self) {
        self.open = false;
    }

    /// Asks for the entry for `folder` to be brought into view, once there is a window to do it in.
    pub fn reveal(&mut self, folder: &Path) {
        self.reveal = Some(folder.to_path_buf());
    }

    /// Asks for `folder`'s row to be renamed, once there is a window.
    ///
    /// The row is also *chosen*, so that the field appears in the row the menu was opened on and the
    /// highlight is where the words are: a menu acts on a row, and a field in a row that is not the one
    /// the highlight is on reads as two different rows.
    pub fn ask_rename(&mut self, folder: &Path, cx: &mut Context<NoteApp>) {
        self.list.update(cx, |state, cx| {
            state.delegate_mut().reveal(folder);
            cx.notify();
        });

        self.asked = Some(folder.to_path_buf());
    }

    /// Whether a row is being renamed.
    pub fn is_renaming(&self, cx: &mut Context<NoteApp>) -> bool {
        self.list.read(cx).delegate().is_renaming()
    }

    /// The folder being renamed, and what the field holds.
    pub fn take_rename(&mut self, cx: &mut Context<NoteApp>) -> Option<(PathBuf, String)> {
        self.list
            .update(cx, |state, cx| state.delegate_mut().take_rename(cx))
    }

    /// Puts the row back to a row, and the keyboard back on the list.
    ///
    /// The keyboard has to be *put back* rather than merely let go: the field went away with the row,
    /// and a window with nothing focused is a screen whose arrows and typing go nowhere.
    pub fn stop_rename(&mut self, window: &mut Window, cx: &mut Context<NoteApp>) {
        self.list.update(cx, |state, cx| {
            state.delegate_mut().stop_rename();
            state.focus(window, cx);
            cx.notify();
        });
    }

    /// Records the name a person gave a note, and writes the index out.
    pub fn rename(&mut self, folder: &Path, title: &str) -> Result<()> {
        self.recents.rename(folder, title);
        self.dirty = true;
        self.recents.save()
    }

    /// Everything the list has to be told before the frame that shows it.
    ///
    /// Called once per frame while the screen is up: it hands the list what the index holds if the
    /// index changed under it, puts the keyboard on the list when the screen has just appeared, and
    /// brings the note the app came from into view.
    pub fn settle(&mut self, window: &mut Window, cx: &mut Context<NoteApp>) {
        if self.dirty {
            self.dirty = false;
            let entries = self.recents.entries().to_vec();
            self.list.update(cx, |state, cx| {
                state.delegate_mut().set_entries(entries);
                cx.notify();
            });
        }

        if self.pending {
            self.pending = false;
            self.list.update(cx, |state, cx| state.focus(window, cx));
        }

        // A rename that was asked for by a menu, carried out now that there is a window to put the
        // keyboard in the field with.
        if let Some(folder) = self.asked.take() {
            self.list.update(cx, |state, cx| {
                state.delegate_mut().start_rename(&folder, window, cx)
            });
        }

        if let Some(folder) = self.reveal.take() {
            self.list.update(cx, |state, cx| {
                if state.delegate_mut().reveal(&folder).is_some() {
                    state.scroll_to_selected_item(window, cx);
                }
            });
        }

        // What is chosen and what is *drawn* as chosen are two things — the delegate decides, the list
        // draws — and they are kept the same here. Cheap enough to do every frame: two reads, and a write
        // only on the frames where they disagree. Without it, a list that has just been filled shows no
        // highlight at all, and the row Enter would open looks like every other row.
        let chosen = self.list.read(cx).delegate().selected_path();
        self.list.update(cx, |state, cx| {
            if state.selected_index() != chosen {
                state.set_selected_index(chosen, window, cx);
                cx.notify();
            }
        });
    }

    /// Every entry the app remembers, in the order the list shows them.
    pub fn entries(&self) -> &[Recent] {
        self.recents.entries()
    }

    /// The ticked notes' folders, in the list's order.
    ///
    /// Read out of the list rather than kept beside it: the list is where a tick is made, and a second
    /// copy of the set here would be a second thing to keep in step.
    pub fn ticked(&self, cx: &mut Context<NoteApp>) -> Vec<PathBuf> {
        self.list.read(cx).delegate().ticked_folders()
    }

    /// How many notes are ticked.
    pub fn ticked_count(&self, cx: &mut Context<NoteApp>) -> usize {
        self.list.read(cx).delegate().ticked_count()
    }

    /// Ticks or unticks the note in `folder`.
    pub fn set_ticked(&self, folder: &Path, ticked: bool, cx: &mut Context<NoteApp>) {
        self.list.update(cx, |state, cx| {
            state.delegate_mut().set_ticked(folder, ticked);
            cx.notify();
        });
    }

    /// Clears every tick, which is what a finished export does.
    pub fn clear_ticks(&self, cx: &mut Context<NoteApp>) {
        self.list.update(cx, |state, cx| {
            state.delegate_mut().clear_ticks();
            cx.notify();
        });
    }

    /// Reads the index again.
    ///
    /// The index is a cache, and a folder that appeared under the notes root is one the next scan
    /// adopts: this makes the screen look again on the next frame, and the scan that runs there is
    /// what fills the rows.
    pub fn reload(&mut self, cx: &mut Context<NoteApp>) {
        self.recents = Recents::load();
        self.dirty = true;
        self.scanning = false;
        cx.notify();
    }

    /// Records that something was opened, and writes the index out.
    ///
    /// The write is one small file at a human-speed event, so it is made here rather than queued:
    /// a list that survives a crash is worth more than the millisecond it costs to rename a file.
    pub fn record(&mut self, entry: Recent) -> Result<()> {
        self.recents.record(entry);
        self.dirty = true;
        self.recents.save()
    }

    /// Takes an entry out of the list. The note is not touched.
    pub fn forget(&mut self, folder: &Path) -> Result<()> {
        self.recents.forget(folder);
        self.dirty = true;
        self.recents.save()
    }

    /// Whether a scan is running.
    pub fn is_scanning(&self) -> bool {
        self.scanning
    }

    /// Says that a scan has started, for the status line.
    pub fn begin_scan(&mut self) {
        self.scanning = true;
    }

    /// Applies what a scan saw, and answers whether the list changed.
    pub fn scanned(&mut self, found: &[PathBuf], articles: &[(PathBuf, Stamp, Facts)]) -> bool {
        let before = self.entries().to_vec();
        self.scanning = false;

        self.recents.reconcile(found, recent::now_ms());
        for (folder, stamp, facts) in articles {
            self.recents.learn(folder, *stamp, facts);
        }

        let changed = before != self.entries();
        self.dirty |= changed;
        changed
    }

    /// Writes the index out, for a change a scan made.
    pub fn save(&self) -> Result<()> {
        self.recents.save()
    }

    pub(crate) fn filter(&self, cx: &App) -> Filter {
        self.list.read(cx).delegate().filter
    }

    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut Context<NoteApp>) {
        self.list.update(cx, |state, cx| state.focus(window, cx));
    }

    pub(crate) fn filter_by(&self, filter: Filter, window: &mut Window, cx: &mut Context<NoteApp>) {
        self.list.update(cx, |state, cx| {
            let delegate = state.delegate_mut();
            if filter != delegate.filter {
                delegate.filter = filter;
                let query = delegate.query.clone();
                state.set_query(&query, window, cx);
            }
            state.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn view(
        &self,
        message: &str,
        layout: Layout,
        cx: &mut Context<NoteApp>,
    ) -> AnyElement {
        let filter = self.filter(cx);
        let compact = layout.width < 42.;
        let header = layout
            .header(filter.title())
            .child(
                action("home-import", IconName::FolderInput, "Import ZIP", compact)
                    .ghost()
                    .tooltip("Import a ZIP archive and replace matching local notes")
                    .on_click(cx.listener(|app, _, _, cx| app.import_selection(cx))),
            )
            .child(
                action("home-open", icons::OPEN, "Open file", compact)
                    .tooltip(format!(
                        "Open a PDF or note  {}",
                        keys::label("secondary-o", cx.platform_info().os)
                    ))
                    .on_click(cx.listener(|app, _, _, cx| app.prompt_for_pdf(cx))),
            )
            .child(
                action("home-new", IconName::Plus, "New note", layout.width < 26.)
                    .primary()
                    .tooltip(format!(
                        "New blank sheet  {}",
                        keys::label("secondary-n", cx.platform_info().os)
                    ))
                    .on_click(cx.listener(|app, _, _, cx| app.new_blank_sheet(cx))),
            );
        let list = self.list.read(cx).delegate();
        let message = if list.is_renaming() {
            "Press Enter to save the name or Esc to cancel."
        } else {
            message
        };
        let selected = list.ticked_count();
        let footer = h_flex()
            .w_full()
            .flex_none()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .py_2()
            .px_2();
        let footer = if selected > 0 {
            let matching = list
                .visible
                .iter()
                .filter(|&&i| list.ticked.contains(&list.all[i].folder))
                .count();
            footer
                .bg(cx.theme().accent)
                .rounded_lg()
                .mb_2()
                .child(selection_count(selected, matching, layout, cx))
                .child(
                    action("clear-home", IconName::X, "Clear", layout.width < 33.)
                        .ghost()
                        .on_click(
                            cx.listener(|app, _, window, cx| app.clear_home_selection(window, cx)),
                        ),
                )
                .child(
                    action(
                        "home-export",
                        IconName::Archive,
                        "Export ZIP",
                        layout.width < 26.,
                    )
                    .on_click(cx.listener(|app, _, _, cx| app.export_selection(cx))),
                )
                .child(
                    action("home-upload", icons::UPLOAD, "Upload", layout.width < 26.)
                        .primary()
                        .tooltip("Review selected notes before uploading")
                        .on_click(cx.listener(|app, _, window, cx| app.show_cloud(window, cx))),
                )
        } else {
            let n = list.visible.len();
            let status = if self.scanning {
                "Reading notes…".into()
            } else if !list.query.is_empty() {
                format!("{n} match{}", if n == 1 { "" } else { "es" })
            } else {
                format!("{n} note{}", if n == 1 { "" } else { "s" })
            };
            footer
                .child(
                    Label::new(status)
                        .text_color(cx.theme().muted_foreground)
                        .text_sm(),
                )
                .child(div().flex_1())
                .when(layout.width >= 36. && message.is_empty() && n > 0, |bar| {
                    bar.child(
                        Label::new(
                            "Double-click or press Enter to open  ·  Check to export or upload",
                        )
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                    )
                })
        };
        v_flex()
            .id("home")
            .size_full()
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                app.home_key_down(event, window, cx)
            }))
            .child(header)
            .child(
                v_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        List::new(&self.list)
                            .size_full()
                            .search_placeholder("Search notes and files"),
                    ),
            )
            .when(!message.is_empty(), |body| {
                let full = message.to_string();
                body.child(
                    div()
                        .id("home-notice")
                        .w_full()
                        .py_1()
                        .child(
                            Label::new(full.clone())
                                .truncate()
                                .text_sm()
                                .text_color(cx.theme().foreground),
                        )
                        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx)),
                )
            })
            .child(footer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
