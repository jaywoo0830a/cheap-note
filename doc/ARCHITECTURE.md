# Architecture and data flow

[Documentation](README.md) · [Project home](../README.md)

Start with the [system diagram](#1-the-shape-in-one-picture), then follow a
[pen reading](#3-a-reading-from-the-digitizer-to-the-screen) or a [PDF request](#5-the-document-path).
Before changing a thread or a cache, check the [module map](#9-the-modules-by-job) and
[invariants](#11-invariants-worth-knowing-before-touching-anything).

The UI processes input and prepares the canvas. [AppKit](MACOS.md) moves the mouse image,
Metal draws ink and tablet poses, and a background writer stores edits.

For visible behavior see [View](VIEW.md). For the bytes written to disk see [Storage](STORE.md).

## 1. The shape, in one picture

```mermaid
flowchart TD
    events["AppKit events"] --> capture["pen-macos"]
    capture --> pen["PenService"]
    pen --> ghost["Ghost"]
    pen --> queue["PenInbox"]
    queue --> model["NoteApp and InkDocument"]
    model --> writer["Background writer"]
    writer --> db[("SQLite note")]
    model --> canvas["Canvas description"]
    canvas --> plan["InkState"]
    plan --> metal["Metal layer"]
    model --> controls["GPUI controls"]
    controls --> ghost
    ghost --> mouse["AppKit mouse image"]
    ghost --> tilt["Tablet cursor pose"]
    tilt --> metal
    pdf["PDFium page cache"] --> canvas
```

AppKit dispatches events on the main thread. The capture callback wakes the ink pump through
`PenInbox`. The document and writer paths below describe the work kept outside the drawing loop.

## 2. Window and cursor layers

| Content | Owner | Update |
|---|---|---|
| Desk, sheet, PDF, ink and tablet pen | Metal | Canvas submission |
| Toolbar, lists, palette and bottom controls | GPUI | Interface frame |
| Mouse and trackpad pen image | AppKit | Native cursor motion |

The window background is transparent. Metal draws into a `CAMetalLayer` underneath the
interface. The cursor and ink share the sheet's backing scale. Control rectangles are published
in physical pixels, so a hit test uses the original nib position even on a Retina display.

The shared [ink planner](../crates/note-ui/src/ink_layer/plan.rs) tracks page identity,
revision, coverage, selection and rotation. It decides whether to reuse the drawing,
append a single stroke or rebuild. Each surface owns its planner and resets it when
it discards its drawing. Metal owns the buffers, textures and presentation.

### The canvas layer's own pieces

| File under `apps/macos/src/platform/` | Responsibility |
|---|---|
| `canvas.rs` | Attach the layer to the view and pass each canvas and tablet mark to Metal |
| `drawables.rs` | Acquire drawables without blocking the input callback |
| `metal.rs` | Cache ink geometry, draw the page, ink and cursor, and present the frame |
| `pointer/image.rs` | Rasterise and cache native hover and contact images |

## 3. A reading, from the digitizer to the screen

1. `pen.rs` converts each AppKit event into a `Reading`. It offers the same reading to
   `Ghost` and the pen inbox. The ink queue retains the original position, pressure and tilt.
2. The input pump consumes queued samples. The first contact determines whether the nib
   is writing, controlling a gesture or pressing a control.
3. `draw_canvas` describes the latest ink when it changes or a tablet mark needs updating.
   The mouse can move without a canvas submission. When the cursor switches between AppKit
   and Metal, the handoff waits for a successful submission.
4. At draw time `Ghost` uses the newest nib position, pressure and contact state. Its
   [tilt filter](../crates/note-ui/src/cursor/ghost/tilt.rs) smooths only the displayed lean
   and bearing, including turns across the ±180° boundary. A different device starts fresh.
5. A missing drawable leaves the canvas dirty. The display pump retries under the selected
   frame cap and continues a pending tilt change after input stops. Once settled, a still
   cursor requests no further frames.

### What the *frame* is still for

The canvas layer draws the ink, but a frame is not redundant: it is what redraws everything the layer
does not own — the bar, the pills, the lists — and it is what re-describes the *sheet*, because the
sheet's geometry (zoom, pan, page, paper) is decided while an element tree is being built. So a frame
draws the canvas too, with the same description the pump would have built, and the two calls are the
same function (`NoteApp::draw_canvas`).

## 4. The rest of the time: the housekeeping pump

The second async task wakes every `HOUSEKEEPING_INTERVAL` (`crates/note-ui/src/app.rs`) — one millisecond — and
does everything that is not the ink. None of it is on the display's clock, and the point of it being
here is that **a rasterisation can never delay a stroke**:

```mermaid
sequenceDiagram
    autonumber
    participant H as the housekeeping pump
    participant PDF as Pdfium
    participant W as the note writer thread
    participant F as the frame

    loop every 1 ms
        H->>H: is the pen laying ink?
        alt the pen is still
            H->>PDF: advance the pending render
            PDF-->>H: a slice ends when its budget does, not when the page does
            H->>F: a page arrived, so repaint
        else the pen is writing
            H->>H: the sharp page waits, the rung on screen is the right one
        end
        H->>W: hand over ink still in memory, 500 ms or 200 strokes
        W-)H: a report, when there is one
        H->>H: checkpoint, if the pen has been still for 5 s
    end
```

| On every wake | Rule |
|---|---|
| pay for the page the view is waiting for, in slices | a slice is bounded by `pdf::SLICE_BUDGET` (~4 ms); a whole page is 16.9 ms at 2880 px wide, so a synchronous render would be a frame that never arrives |
| skip that page render while the pen is laying ink | the ink pump shares the thread; a page render is paid for out of `PDF_QUIET_INTERVAL` (120 ms) of stillness |
| hand over ink still in memory | `BATCH_INTERVAL` 500 ms / `BATCH_STROKES` 200, whichever comes first |
| write the page being left, at once | a page turn, a page-list move, an undo, a clear, an export: whatever is unsent is written *now* (`SaveTrigger::Flush`), because the page is leaving the screen and the batch that looks only at the clock may never meet it again |
| drain what the writer has to say | an export that finished, or a write that failed — a writer that failed silently would be ink that is not being saved and an app that looks like it is |
| fold the WAL back into the note file | only when the pen has been still for `CHECKPOINT_QUIET_INTERVAL` (5 s) and at most every `CHECKPOINT_INTERVAL` (5 min) |
| repaint after a visible change | A new page or a change to the displayed status requests a repaint. |

## 5. The document path

A PDF is opened once per note and its pages are rasterised on demand, on the window thread, in slices.
Four decisions keep that from being the thing that makes writing stutter:

* **The width is quantised onto a ladder** (`PDF_PIXEL_WIDTHS`: 1024, 1536, 2304, 3456 px), because a
  pinch asks for a new width on every event and a rasterisation costs 1.4 ms at 720 px, 4.7 at 1440,
  16.9 at 2880 and 66.5 at 5760. Four rungs cover 5% to 1600% of zoom in a handful of rasterisations
  per gesture, and a page rendered a rung off is simply a little softer — GPUI scales the bitmap to
  the bounds it is painted into.
* **A render is sliced, not synchronous.** Pdfium's progressive render (`IFSDK_PAUSE`, reached through
  this app's own declarations in `crates/note-ui/src/pdfium/`) stops between the pieces of a page, so a slice ends
  when its budget does rather than when the page does. Cancellation needs no flag: a view that moved
  on simply stops advancing the job, and dropping it closes the render and releases the page and the
  unfinished bitmap. The wrapper exposes no raw handle and declares only the thirty-two public entry
  points it uses; a page keeps its document alive, and every failure to resolve a symbol is reported
  by name when the library is loaded.
* **A colour page is drawn into a buffer this app owns.** `FPDFBitmap_CreateEx` takes an external
  buffer and a stride, so Pdfium writes the page into memory the job allocated rather than into one
  of its own that would then have to be copied out — on a 4K page that copy is about 31.6 MiB, paid
  each time a PDF is opened or zoomed. The buffer outlives the bitmap handle (the job's `Drop`
  destroys the handle before releasing it), and it is already filled with paper before Pdfium is
  handed it, because the progressive renderer draws *over* what it finds. The buffer is a `Box` — sole
  ownership, writable — for exactly as long as Pdfium may write it, and becomes the shared `Arc` the
  renderer gets only after the render call has returned: a `&[u8]` handed to a C writer would promise
  pixels that do not change, and Pdfium changes every one of them. Grayscale stays on the
  other path: one channel becomes four on the way out, so that copy is the conversion rather than an
  avoidable one.
* **A slice's budget is checked before Pdfium is entered.** `advance` answers `Unfinished` without
  calling into the library at all when its budget is zero, and a failed render names the page, the
  size and which of the two calls failed — `FPDF_GetLastError` is asked only after a *document* load
  failure, which is the one case the header promises it for.
* **The cache key is what the bitmap depends on**: page, rung, whether it is grayscale, and which way
  the reader has turned the page. The grayscale toggle therefore invalidates nothing by hand — the
  bitmaps it changed are simply not the bitmaps the cache holds — and a page turned after it was read
  is a second bitmap beside the first rather than a replacement of it, so turning it back costs nothing.
  The rotation in the key is the *drawn* one (the page's own `/Rotate` and the reader's turn, added),
  while what Pdfium is handed to render is the reader's turn alone: Pdfium applies a page's `/Rotate`
  itself, to the size it reports for the page and to the pixels it produces.
* **A page render waits for the pen to stop** (120 ms of stillness), because the pump is on this
  thread and a stroke must not queue behind a rasterisation.

```mermaid
sequenceDiagram
    autonumber
    participant V as the view, a frame
    participant P as the pending request
    participant H as the housekeeping pump
    participant F as Pdfium
    participant C as the page cache

    V->>C: is the rung the zoom asks for here?
    C-->>V: no, but the cheapest one is
    V->>P: remember what the zoom asked for, and render the cheapest rung now
    Note over V: the first frame of a document shows a page rather than an empty desk
    H->>P: take the request, once the pen has been still for 120 ms
    loop until the page is drawn
        H->>F: advance the render, one slice
        F-->>H: NeedToPauseNow, the budget is spent
    end
    H->>C: the finished bitmap, filed under page, rung and grayscale
    H->>V: a page became available, so repaint
    Note over P: a request the view has moved on from is replaced, and an in-flight render is dropped
```

## 6. The note's pages

Three things can disagree about what "page 4" means — a document's own pages, a note written on blank
sheets, and a page inserted or deleted — so `crates/note-format/src/pages.rs` owns one list: one entry per page, in
reading order, saying what it shows. Ink is keyed by the *position in that list*, which is what makes
an insert two small renames rather than a rewrite: **an insert renames the pages after it, and the ink
goes with the sheet it was written on** (in memory and on disk, in one transaction — see `store.rs`).

Two consequences worth knowing before touching the page commands:

* Deleting a page removes it from the **note**, never from the document: the PDF inside a saved note is
  the file that was opened, byte for byte, and this app has no PDF writer. Reopening the original file
  shows every page it always had; the note's list is what says which of them the note is about.
* A PDF's own outline points at *document* pages, so every row of the contents screen carries both the
  document's page (what the contents says) and the note's page (where the row goes). An entry whose
  document page the note does not show is listed, and cannot be opened.

```mermaid
sequenceDiagram
    autonumber
    participant V as the window thread
    participant W as the note writer thread
    participant DB as note.db
    participant R as Rayon's pool

    V-)W: the ink of the page being left
    V-)W: the compaction of that page, queued behind it
    W->>DB: one transaction each, in that order
    V->>DB: read the page being turned to
    R->>R: decompress its chunks in parallel, each checked against its CRC
    Note over V: the ink follows the page it was written on, so nothing is ever in two places
```

## 7. Where the ink is stored

The store is its own document — [STORE.md](STORE.md) walks one stroke all the way to the disk and back
— and from the architecture's side there is only one thing to know: **the write is on another thread
and nothing waits for it.**

`note::NoteWriter` owns its own SQLite connection in a thread of its own. The window thread only ever
*sends* a job — an append of finished strokes, a compaction of a closed page, a checkpoint, an export
— and the writer's answers come back through `NoteWriter::drain`, which the housekeeping pump empties.
WAL is what keeps the two from meeting: a write never blocks the read that is loading the page about
to be shown.

The other half of that is the shape of a note on disk: a note is a **folder** with `note.db` in it,
`source.pdf` beside it and an `attachments` folder, and `Save` writes the one zip a person carries to
another machine. A note is never opened where the user's files are, because an open SQLite file in a
synchronising folder gets copied and corrupted by the synchroniser (see [STORE.md](STORE.md) §1 for
the whole argument).

```mermaid
sequenceDiagram
    autonumber
    participant U as the window thread
    participant W as the note writer thread
    participant DB as note.db and its write-ahead log
    participant Z as the zip a person carries

    U-)W: append, once 200 strokes or 500 ms have passed
    U-)W: compact, when a page closes
    U-)W: checkpoint, when the pen has been still for 5 s
    Note over W: one connection, on this thread and no other
    W->>DB: one transaction a job, one BLOB a stroke
    W->>DB: encode the dirty rows into chunks and delete them, one transaction
    W->>DB: wal_checkpoint, folding the log back into the file
    U-)W: export, when Save is pressed
    W->>Z: VACUUM INTO a standalone copy, then the zip
    W-)U: a report, which the housekeeping pump drains
```

## 8. The bar, the screens, and the ghost cursor

AppKit delivers readings independently of GPUI hit testing. The view publishes the active
screen and measured controls to the cursor feed so the nib and ink use the same boundaries.

* Above `bar_edge()` the reading is a press on a control, below it is ink. The edge is the bar's *real*
  bottom edge, observed from the frame, because only the toolkit knows how the bar wrapped. No ink
  point is ever offset by the bar existing — that is the whole point of the bar floating over the
  canvas rather than taking part in the layout.
* At the top and the foot of the window, over a control: the bar, the page pill and the zoom pill are each
  a **box** the frame measured (`Controls`, `NoteApp::pill_box`), and a reading inside one is a press
  rather than ink. A box and not a line: the pills float in a full-width row, so a line at the row's top
  refused the paper between them — and a line remembered from a smaller window refused a band across the
  middle of the desk. Each box is overwritten by the frame that draws its control, so it cannot outlive the
  layout that produced it, and it is safe because the controls are pinned to the window rather than moving
  over the sheet. The owner of a stroke is decided once, on its `Down` (`NoteApp::nib_owner`).
* Everything that is a *list* is a **screen** rather than a panel floating on the sheet: the home list,
  the note's marked pages, the document's contents. While one is in front, the app is in a state, and
  the pen lays no ink at all. Two of these screens are deliberate twins — same list, same keys, same
  right-click menu — because a person who has used one has used both.
* The **palette at the pen** (`⇧⌘C`) is the fourth kind, and the one that is neither a line nor a
  screen: the frame draws it over the sheet — a ring of the tool's colours around the tools in hand — and it
  is a *state* like a screen, because the pen writes nothing while it is up and a reading that lands on a
  colour is the choice. It is the one control the pen is aimed at rather than written on, which is why the
  tap is answered by distance from the reading's own position rather than by the element under the pointer:
  the pen is captured by the window and never reaches the element tree ([VIEW.md](VIEW.md), §6).
* The **ghost cursor** draws the active tool at the most recent input position.
  `note_ui::cursor::Mark` supplies the geometry for AppKit and Metal. See
  [The ghost cursor](VIEW.md#the-ghost-cursor) for the tool guides.

The app registers global shortcuts (⌘N, ⌘O, ⌘S, ⌘B and ⌘M) as
actions and global handlers, while the keys a *list* needs (arrows, Enter, Escape, typing into its
search box) belong to the list that has the focus. One rule hands the focus over —
`claim_sheet_keyboard`, which runs on the single frame that a screen changed — because the alternative
was every transition having to remember it, and a window whose focus is left on a node that went away
swallows the note's keys entirely (it did, from opening a note until a rename).

## 9. The modules, by job

The macOS app uses the two portable crates and `apps/macos/pen-macos`.
It also uses [Pdfium staging](../apps/shared/pdfium.rs) and [process sampling](../apps/shared/process.rs).

Run `cargo test --locked -p note-format -p note-ui` to exercise the shared code.
The UI crate uses GPUI and needs its host development libraries. On macOS,
`cargo test --locked --workspace` also exercises AppKit and Metal. Cargo restricts
the Apple dependencies and shader build to macOS targets. The other targets can
check the workspace, but launching the native application requires macOS.

| Module (`crates/note-ui`) | Job |
|---|---|
| **The hand** | |
| `input` | one pen reading and the queue it arrives through: `Reading`, `PenInbox`, phase, tilt |
| `ink` | readings in, strokes out: edges, pointer identity, resampling, width, the lasso's selection |
| `history` | what an edit *is* (apply and revert), a page's history, and the bytes the note's log holds |
| `cursor` | [Cursor visibility, proximity and tilt](../crates/note-ui/src/cursor/ghost.rs), plus tool geometry |
| `pen_gesture` | Translate host pan and zoom requests into sheet gestures |
| **What is written on** | |
| `canvas` | the sheet: its size (physical), its colour, its ruling |
| `view` | zoom, the two fits, and where the sheet sits in the window |
| `pages` | what a note's pages are, and what each one shows |
| **The drawing** | |
| `ink_layer` | Canvas description, coordinate transforms and finished ink reuse |
| `paint` | what a canvas may call back into — the seam the layer and a frame's own painting share, and the one place a point is converted between physical pixels, logical ones and the paper |
| `app` | screen state, the two pumps and the canvas description — see [VIEW.md](VIEW.md) |
| **The document** | |
| `pdf` | the Pdfium document, page rendering, and the page cache |
| `pdfium` | Pdfium's own C API, including the sliced render the wrapper does not expose, and a page's text |
| `outline` | the document's own table of contents, and the screen that lists it |
| `bookmarks` | the pages the note has marked, and the screen that lists them |
| **The note, on disk** | |
| `note`, `store`, `settings` | imported from `note_format` along with `pages` and `history`. See [STORE.md](STORE.md). |
| `recent` | the index of recently opened notes |
| **The screens** | |
| `app::editor` | toolbar, Ink, Page and View settings, confirmation dialog and floating footer |
| `app::library` | navigation and layout for the library and document lists |
| `app::cloud` | server library, transfers and server editing |
| `ui` | shared buttons, icons, type styles and empty states |
| `list_screen` | focus, cancellation and layout for bookmarks and the document outline |
| `home` | the screen the app opens on: the notes that were opened, and what a row can do |
| **Cross-cutting** | |
| `bench`, `report` | shared benchmark inputs, timing columns and report contract. See [CLI.md](CLI.md). |
| `design` | the interface's one scale: four-unit layout tokens to exact whole logical pixels, and the separate type ramp at the same step — see [DESIGN.md](DESIGN.md) |
| `prefs` | the one machine preference: the interface scale's index in `prefs.json` beside the notes |
| `keys` | the chords, written once per platform (`⌘` vs `Ctrl`) |
| `status_log` | the status line: what the meters read, and the messages the writers report |
| `timing` | what every hot path costs, measured rather than guessed |
| `theme` | the palette, the bundled font, and the icons' asset source |
| `error` | the error type every fallible boundary returns |
| `platform` | the seam: `PenSource`, `GhostFeed`, `SystemPointer`, `InkSurface`, `Platform`, `Installer` |

The native modules live under `apps/macos/src/`.

| Module | Job |
|---|---|
| `platform::pen` | Pen capture, focus checks, gesture modifiers and input queue |
| `platform::pointer` | Native mouse images and cursor handoffs |
| `platform::canvas` and `platform::metal` | Desk, sheet, page, ink and tablet rendering |
| `main` | Command line and application entry point |

## 10. What is measured

Every hot path records its own duration into a `Meter` (`crates/note-ui/src/timing.rs`), and the status line prints
one line built from all of them, so "the writing feels laggy" is answered with a number rather than an
opinion:

| Meter | What it answers |
|---|---|
| `pen→app` | how responsive this is: the wait between the digitizer producing a reading and this process acting on it, including the system's own delay |
| `ink` | the whole of `InkDocument::consume` — readings in, ink out |
| `render` | building a frame's geometry and element tree |
| `canvas` | describing a frame's canvas *and* the layer drawing it — the number that grows with the ink on the page |
| `present` | the gap between two presents: the rate the ink reaches the screen at, whichever wake drew it |
| `pump` | the gap between two wakes of the pen pump: how often the pen handed the app a batch |
| `pdf` / `pdf_slice` | a page rasterised, and one slice of it — two meters because one is paid on a wake of its own and the other is paid *between* frames |
| `session` | the stretch of time a person chose to measure: fastest, slowest and mean waits, live |

Changes to the note refresh the status line immediately. A one-second timer samples counters
and writes the status log. The timer requests a repaint only when the displayed text changes.
See [the status line](VIEW.md#the-status-line) for scheduling and [STATUS.md](STATUS.md) for the readings.

## 11. Invariants worth knowing before touching anything

1. **Nothing waits for a display.** No pacing, no vblank synchronisation, no waiting for a frame to be
   drawn: work is done when the thing it belongs to changes, and a present is handed over immediately.
2. **Nothing waits for a disk.** The note has a thread of its own, and the window thread only ever
   queues work for it.
3. **Nothing lets a rasterisation delay a stroke.** PDF work is sliced, bounded, and skipped while the
   pen is moving.
4. **The app describes, the layer draws.** Rectangles, colours and strokes cross that boundary, and both
   renderers — the layer, and a frame's own painting when there is no layer — are handed the same
   description, so they cannot drift.
5. **One implementation per command.** A bar button and a keystroke end in the same method; the command
   is never implemented twice.
6. **Every setting about a note belongs to the note.** The one machine preference is the interface
   scale, kept in `prefs.json` beside the notes ([DESIGN.md](DESIGN.md) §7.2); `recent.json` is a
   cache of the notes folder, not a setting. A choice made on a blank sheet is lost with it (the
   alternative is handing one note's paper to another).
7. **A note is a folder, and `Save` exports.** Nothing is *saved* by `Save`: the ink is already in the
   note, and what the button writes is the single file a person carries.
8. **Ink is written as it is laid.** Nothing is ever held only in memory, so there is no unsaved state
   to lose and no command that can lose it.
9. **Ink and cursor visibility share the same control bounds and screen state** (§8).
10. **A screen is a place, not a question.** There is one window and no modal: a list is somewhere to
    be, and Escape is always the way back from it.
11. **A tablet is optional.** A mouse or trackpad can write on the sheet.
12. **A setting is added with four small edits and no migration** (`settings.rs`), and a fact a note
    carries that this build does not know is left in the file untouched.
13. **A page's rotation belongs to the page.** It is a field of the note's own page list, not a transform
    of the window, and the ink written on a turned page is stored in the page's own coordinates — so the
    pen's mapping (`ink::paper_of_drawn`) and the sheet transform (`ink_layer::plan::Mapping`) are the
    same mapping, and a test compares them. A page's own `/Rotate` is *Pdfium's*: it is in the size Pdfium
    reports for the page and in the pixels it draws, so the app hands Pdfium the reader's turn alone
    (`the_rotation_handed_to_pdfium_is_the_readers_turn` pins that down).
14. **A page's selection belongs to the page too**, and to nothing else: a lasso's selection is a mask over
    that page's strokes (`ink::InkDocument::selected`), kept in step with the stroke list by every edit that
    changes it, and the ink it holds is *not touched* while it is being dragged — a drag is one offset in the
    canvas description, exactly as a page's rotation is one number in the same description. The one thing this
    costs is a second number in the write path: a note sees a page by counting strokes, and a *move* leaves the
    count alone, so the page counts its shifts too (see [STORE.md](STORE.md), §6, and `page_owes_a_rewrite`).
15. **Every change to a page is an `Edit`**, and an edit knows how to put itself back: `history::Edit` holds the
    strokes a change is about — written, removed, or moved — and undo is one edit at a time per page. This is
    what replaced a list of strokes that undo popped and redo pushed back, and the difference is the whole of
    why the eraser, a lasso's drag, and *Clear* can be taken back (see `crates/note-format/src/history.rs`, and §7 of
    [VIEW.md](VIEW.md)).
16. **A page's history is written down beside its ink, in one transaction.** `store::NoteStore`'s writes take a
    `history::HistoryUpdate` — the tail of applied edits the note has not heard about, and the cursor that tail
    ends at — and the log row and the ink row commit together, so a crash cannot leave an edit describing ink the
    note does not have. The app's in-memory history is a *session's* worth and the note's is a depth
    ([STORE.md](STORE.md), §3, *The history*).
17. **The marking tools are not new kinds of ink.** A highlighter is one `Stroke` with a wide width and a colour
    whose top byte is an alpha (`ink::with_alpha`, `ink::alpha_of`, and `ink::HIGHLIGHTER_WIDTH`), which is why a
    band can be erased, dragged, undone and stored without one line of the file format changing. A band is written
    exactly where the nib went, over a document's text as much as over a blank sheet — the model never reads a
    page's text, so what is written down is only ever ink ([VIEW.md](VIEW.md), §7, *The highlighter*).

    **A stroke is drawn once, as its outline.** Every renderer fills `Stroke::outline` — one closed polygon,
    tessellated by the nonzero rule — and never a chain of pieces. That is what keeps a translucent stroke the
    colour it was set to: pieces laid side by side overlap, and alpha composes, so a 35% band drawn as a quad
    per segment plus a disc at every joint came out 91-100% opaque, and unevenly enough that a *short* mark read
    as a blot. Metal fills each stroke as one shape
    (`apps/macos/src/platform/metal.rs`, `fill`, and its test `a_highlighter_band_is_painted_exactly_once`).

    **And the outline is the boundary of the discs the nib left.** The model is one sentence — a place is ink exactly
    when it is within the nib's radius of some reading — computed once as `ink::Model`, and `ribbon_outline` walks
    the discs that came out of it: the common outer tangent between two of them, and the arc no other disc covers
    round each. Between a union and a pair of offset edges that is the difference between a shape that has no cases
    and one that has nothing but. Two offset edges need a normal at every reading, kept in step with its neighbours;
    a turn flips it, and the four bugs that model produced — a ring instead of a dot, a slit through a stroke that met
    itself, half a missing end, and one unpainted reading at every sharp corner — were each a flip in a different
    place. A union of discs has no edges to keep in step, so the turning cases do not exist to get wrong
    (`crates/note-format/src/ink.rs`, `Model` and `ribbon_outline`, and the `fill_tests` scenarios in
    `apps/macos/src/platform/metal.rs`).
18. **A page's selection mask is one flag per stroke, and reading a page rebuilds it.** The mask is a *view* of the
    ink — which strokes a lasso has in hand — and it is the one part of a page nothing stores. A page read out of a
    note therefore has to build one (`InkDocument::from_strokes`), and an edit repairs it if it ever arrives out of
    step (`history::Page::aligned`): inserting a flag past the end of a short mask is how the first stroke
    written on a freshly opened page used to end the process, silently and at the worst possible moment.
19. **Clearing ink and deleting a page require confirmation.** Only a positive answer to
    `NoteApp::ask` runs the command through `confirmed`. The dialog blocks pen input.
    Undo restores cleared strokes. Deleting a page discards its history.
    See [confirming a destructive action](VIEW.md#confirming-a-destructive-action).
20. **The page owns its writing; the reader owns the tool and the zoom.** The ink, the selection mask and the history
    belong to the page and travel with it through `ink::Notes::taken`; the tool in hand and the zoom are the reader's
    and are carried across every page turn by `ink::Notes::show`, which is the one path a document comes to the front
    by (the page turned to, the page read out of the file, the page that follows a deleted one). The tool is *not* a
    setting: it is not stored and not restored, so a note always opens with the pen in hand. This is the invariant
    whose failure is silent — a page that hands back the tool it was last written with puts the marker in a reader's
    hand on the page they meant to write on ([VIEW.md](VIEW.md), §7, *Turning a page*).

21. **The palette at the pen is one state read in three places.** `NoteApp::palette` is what refuses the ink
    (`consume_ink`), what takes a pen's tap as a choice (`palette_from_pen`) and what the frame draws
    (`palette_overlay`) — so a palette that is up cannot be a palette the pen writes under, and the colour it
    takes is looked up in the same table the bar's swatch draws (`palette_colours`). Its position is fixed
    where it opened and clamped onto the screen, because a ring that followed the hand could not be aimed at
    and a ring half off the window has half its colours ([VIEW.md](VIEW.md), §6).

## 12. Requirements, building, running

The macOS app needs a Metal GPU. See [macOS setup and packaging](MACOS.md).

For [run and test commands](../README.md#run-the-app), start at the project root.
The [toolchain file](../rust-toolchain.toml) selects the build compiler. The package manifests
declare the minimum Rust version. The app uses the [build helper](../apps/shared/pdfium.rs)
to copy [Pdfium](../vendor/README.md) next to the executable.
