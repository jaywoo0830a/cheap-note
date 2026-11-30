# How cheap-note is put together

This document is the *shape* of the program: what runs where, which thread owns what, what crosses a
thread boundary, and where each kind of work is allowed to happen. It is written to be read before
changing something structural — the reasoning behind the view is in [VIEW.md](VIEW.md), and one
stroke's journey to the disk and back is in [STORE.md](STORE.md). The diagrams are Mermaid, so they
render where the file is read on GitHub.

If you read only one paragraph, read this one:

> **One window, three renderers, and nothing waiting on a clock.** GPUI draws the interface; a Direct2D
> layer of the app's own draws the desk, the paper and the ink *behind* it; the pen's ghost cursor is a
> layered window *above* everything, fed straight from the pen thread. Each is woken by what actually
> changed — a pen reading, a key, a page arriving — rather than by a display, and every path that could
> block is on a thread of its own: the pen has one, and the note's SQLite file has one.

## 1. The shape, in one picture

```mermaid
flowchart TB
    pen(["the pen reporting: WM_POINTER"]) --> capture
    user(["the mouse and the keyboard"]) --> tree
    file(["a PDF on disk"]) --> slice

    subgraph WT["the window thread — GPUI's main thread"]
        capture["the pen capture<br/>in the WndProc, 2-5 µs a message"]
        pump["the pen pump<br/>an async task that waits on the inbox"]
        model["InkDocument<br/>strokes, undo, erase"]
        describe["the canvas description<br/>desk, paper, page, ink"]
        tree["the element tree<br/>bar, pills, screens"]
        slice["the page being rasterised<br/>one slice a wake"]
        house["the housekeeping pump<br/>every 1 ms"]
        layer["the ink layer's draw"]
        guirend["GPUI's renderer"]
    end

    subgraph PT["the pen thread — pen-windows"]
        stream["the stream reader<br/>parks on the pen's ring"]
        tap["the tap"]
        inbox["the inbox"]
    end

    writer["the note writer thread<br/>SQLite: append, compact, checkpoint, export"]
    ghost["the ghost cursor's window<br/>a layered window, above everything"]
    screen["the screen"]

    capture -- a ring --> stream
    stream --> inbox
    stream --> tap
    tap -. the pen's position, now .-> ghost
    inbox -- an Arc --> pump
    pump --> model
    model -- a batch of strokes --> writer
    model --> describe
    describe --> layer
    tree --> guirend
    layer --> screen
    guirend --> screen
    slice --> describe
    house --> slice
    house -- ink still in memory --> writer
    writer -. reports, an export done or a failure .-> house
```

Four things run the whole app:

| Thread | Owns | What it must never do |
|---|---|---|
| **The window thread** (GPUI's main thread) | the window procedure — including the pen capture — every element tree, the ink model, the canvas description, the ink layer's draw and present, PDF slices, the note's in-memory state | touch the disk; wait for a display; wait for a frame |
| **The pen thread** (`pen-windows`) | the pen stream: parks on it, groups readings into batches, hands each batch to whoever taps, fills the inbox | draw anything but the ghost cursor |
| **The note writer thread** (`note::NoteWriter`) | the note's SQLite connection: batch writes, compaction, checkpoints, exports | touch anything the window thread owns |
| **Rayon's pool** | decompressing a page's chunks on the read path | anything else |

What crosses between them is deliberately dull, because every crossing is a place a frame could wait:

| Crossing | What is handed over | How |
|---|---|---|
| pen thread → window thread | one batch of readings and how long its newest waited | an `Arc` inbox and an async `wait()`, never a poll |
| pen thread → the ghost cursor | the same batch, before the inbox | one `Arc` tap, called from the pen thread |
| window thread → note writer | an append, a compaction, a checkpoint, an export | a queue of jobs; the caller never waits |
| note writer → window thread | what the writer has to say — an export finished, a write that failed | drained by the housekeeping pump, shown in the status line |
| window thread → GPU | the canvas: rectangles, colours, and the strokes | an `Arc` of finished strokes, plus one description per draw |

## 2. One window, three renderers

The window is a single GPUI window, and it is asked for with a **transparent** background
(`main.rs`). That is not decoration: the canvas is not painted by GPUI at all, so the pixels GPUI
leaves alone have to be see-through for the layer behind them to show.

GPUI draws its window into a swap chain of its own and hands it to DirectComposition as the
**topmost** visual of a target made for the window handle. The window carries
`WS_EX_NOREDIRECTIONBITMAP`, so that visual is the whole of the window's content. The canvas layer
makes a *second* target for the same handle, with `topmost = false`, and its visual lands **behind**
GPUI's. That one assumption — a `topmost = false` target renders behind a window whose content is a
topmost one — is what the whole canvas rests on (see `apps/windows/src/platform/ink_layer/device.rs`).

```mermaid
flowchart TB
    surface["the ink layer's visual<br/>the desk, the paper, the ink<br/>a second target for the same window, topmost = false"] --> gui["GPUI's visual<br/>the bar, the pills, the lists, the text<br/>the window's own content"]
    gui --> ghost["the ghost cursor's window<br/>a layered window of its own"]
    ghost --> eyes(["what the eye sees"])
```

Painted back to front, in that order:

| What | Drawn by | Where it is | Why there |
|---|---|---|---|
| the bar, the pills, the lists, the dialogs, the text | GPUI (lyon, every frame) | the window's own content | an interface is a handful of rectangles and a line of text; a frame is the right unit for it |
| the desk, the page's shadow, the sheet, the ruling, the page's bitmap, the ink | the app's own Direct2D layer | composed *behind* GPUI's content | the ink is not re-submitted per frame: a stroke is built once when it closes and baked once into a geometry realization |
| the pen's ghost cursor | `UpdateLayeredWindow`, over a 32-bit DIB | a layered window of its own, above the app window | a cursor is a position, and a frame is one frame too late for one |

Three renderers rather than one, because their costs are not comparable — and both departures were
measured before they were made:

* **The canvas left.** With the ink painted as GPUI elements, a page of 370 strokes held ~33 fps with
  `paint` at 9.3 ms where an empty page held 143 fps at 0.0 ms; a cached scene moved `paint` to `0.00`
  and left the frame rate where it was, because the engine still replays and re-uploads whatever the
  cache hands it. The cost was in the engine's per-frame work, not in this app's paint callback — so
  the fix was to stop asking it to paint the ink at all.
* **The cursor left.** A pointer that follows the pen is the one thing on screen whose whole meaning is
  *now*; inside the frame it moved at the frame rate, behind the pen's own reporting rate.

What the arrangement costs is stated plainly in `main.rs`: a window whose background it does not own
cannot have subpixel text rendering, so the interface is drawn in grayscale antialiasing.

### The canvas layer's own pieces

| File | Job |
|---|---|
| `apps/windows/src/platform/ink_layer/device.rs` | the Direct3D 11 device, the composition swap chain, the visual behind GPUI's, and the resize |
| `apps/windows/src/platform/ink_layer/render.rs` | Direct2D: the geometry each stroke is baked into, the ruling, the page's bitmap, and the present |
| `crates/note-ui/src/ink_layer/canvas.rs` | what the app hands over: rectangles, colours, and the ink — all in *logical* window pixels, with the scale travelling alongside |
| `apps/windows/src/platform/ink_layer/mod.rs` | the layer as the view sees it through the seam: install it, describe a canvas to it (`InkSurface::draw`), and the window plugin that leaves the surface unpainted |

A GPU is **required**: there is no software renderer here and no WARP device to make. A machine that
cannot give Direct3D 11 a hardware device cannot run this app at all — which is already true of the
window itself, since GPUI asks for the same device and has no software path either. What
`InkLayer::install` reports in that case is why, once, at startup.

## 3. A reading, from the digitizer to the screen

```mermaid
sequenceDiagram
    autonumber
    participant D as the digitizer
    participant W as the window thread
    participant P as the pen thread
    participant G as the ghost cursor's window
    participant U as the pen pump
    participant L as the ink layer
    participant C as the compositor
    participant N as the note writer

    D->>W: WM_POINTER, 2-5 µs a message
    W->>W: the capture copies it into a ring
    P->>P: read parks until the pen reports
    P->>P: group the readings into a batch, stamp its wait
    P->>G: the tap, so the ghost is where the pen is now
    G-->>C: UpdateLayeredWindow
    P->>U: fill the inbox
    U->>U: take the batch whole, and record pump and pen latency
    U->>U: the ink model consumes the readings, by edges, resampling and width
    U->>N: append the finished strokes: 200 strokes or 500 ms
    U->>L: draw the canvas
    L->>C: Present
    Note over C: the newest canvas it is given is the one it shows, and the rest are dropped
    U->>U: cx.notify, so a frame is scheduled too
    Note over W: the frame redraws the chrome, and the canvas with it
```

Four things about that path are deliberate, and each one is a number:

* **The pump waits on the inbox, not on a timer.** A batch is acted on the instant it lands, so the
  app is woken by the pen and by nothing else — 133 Hz, 240 Hz, whatever the digitizer sends. `pump`
  in the status line is the gap between two wakes, and it is the honest measure of the ink's rate.
  Measured while writing: `pump 11.73 ms (85/s)` against a digitizer reporting ~500 readings a
  second, which is what a pump sharing a thread with the interface's own redrawing looks like.
* **The pump draws the canvas itself.** The ink is the one part of a canvas that changes between
  readings, and a frame on this stack is redrawn on every vblank *and* carries the whole interface
  with it: measured at 0.89 ms of this app's own work inside a 9.6 ms interval, the rest of the
  interval being the window's own drawing. A present of the canvas alone is about a millisecond
  (`canvas 0.77 ms` while writing), and `present` — the gap between two presents — is the rate the
  ink actually reaches the screen at.
* **The ink is handed over as soon as it is drawn, never after waiting for the compositor.** A
  waitable frame-latency object was tried and made the ink *worse*: it made every present wait for the
  compositor to take the last one, which measured `present 21.16 ms (47/s)` where the frames it
  replaced had reached the screen a hundred times a second on a 165 Hz panel. The compositor shows the
  newest canvas it is given and drops the rest, and a dropped frame costs its own draw — 0.3–1 ms —
  which is far cheaper than a wait on every present.
* **Nothing in that path touches the disk.** The strokes go to the writer's queue; a commit is
  invisible from here (see [STORE.md](STORE.md)).

### What the *frame* is still for

The canvas layer draws the ink, but a frame is not redundant: it is what redraws everything the layer
does not own — the bar, the pills, the lists — and it is what re-describes the *sheet*, because the
sheet's geometry (zoom, pan, page, paper) is decided while an element tree is being built. So a frame
draws the canvas too, with the same description the pump would have built, and the two calls are the
same function (`NoteApp::draw_canvas`).

What a frame is *not* for is the ghost cursor, and it never has been since the overlay moved out: a
reading that lays no ink — a pen in range, a hover, a resample that dropped everything — changes
nothing on screen, and no frame is drawn for it. That is what stopped the top of the window flickering
while writing.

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
| repaint, if any of that changed what is on screen | a page arriving does; the counters do not — the status line is rebuilt by the change that makes it stale, never by a clock |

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

There is one rule that decides what a piece of interface is allowed to be, and the pen is why:

> **The pen obeys a line or a state — never a rectangle.** `pen-windows` delivers a raw `WM_POINTER`
> stream, and nothing in the drawing layer can stand between it and the page, so the app refuses the
> pen itself.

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
* The **palette at the pen** (`Ctrl+Shift+C`) is the fourth kind, and the one that is neither a line nor a
  screen: the frame draws it over the sheet — a ring of the tool's colours around the tools in hand — and it
  is a *state* like a screen, because the pen writes nothing while it is up and a reading that lands on a
  colour is the choice. It is the one control the pen is aimed at rather than written on, which is why the
  tap is answered by distance from the reading's own position rather than by the element under the pointer:
  the pen is captured by the window and never reaches the element tree ([VIEW.md](VIEW.md), §6).
* The **ghost cursor** is neither: it is a layered window of its own, drawn from the pen thread the
  instant a reading lands, and the system pointer is hidden exactly while it is on screen. What it draws is a
  *preview of the next stroke* — the ink's colour and the ink's own width, so a heavier pen has a heavier dot and a
  marker's dot is its band, with a cast shadow under the rod that says which way the pen leans ([VIEW.md](VIEW.md),
  §5, *The ghost cursor*). The two states are driven from the same answer (`follow_pen_with_pointer` /
  `publish_screen`) so that a window with neither cannot happen — a hidden pointer with nothing drawn in its place is a
  window with no cursor at all.

The keyboard follows the same idea: the app has no focusable canvas and no text field, so the chords
that are the *app's* (undo, redo, `Ctrl+N`, `Ctrl+O`, `Ctrl+S`, `Ctrl+B`, `Ctrl+M` — written here in
Windows spelling, because the bindings are on GPUI's *secondary* modifier, which is `⌘` on macOS) are
registered as
actions and global handlers, while the keys a *list* needs (arrows, Enter, Escape, typing into its
search box) belong to the list that has the focus. One rule hands the focus over —
`claim_sheet_keyboard`, which runs on the single frame that a screen changed — because the alternative
was every transition having to remember it, and a window whose focus is left on a node that went away
swallows the note's keys entirely (it did, from opening a note until a rename).

## 9. The modules, by job

The modules live in two portable crates (`note-format`, `note-ui`) and one platform crate per machine
(`apps/windows`, `apps/macos`). This table is the portable ones — what the application *is* — followed by
the seam the platforms implement.

| Module (`crates/note-ui`) | Job |
|---|---|
| **The hand** | |
| `input` | one pen reading and the queue it arrives through: `Reading`, `PenInbox`, phase, tilt |
| `ink` | readings in, strokes out: edges, pointer identity, resampling, width, the lasso's selection |
| `history` | what an edit *is* (apply and revert), a page's history, and the bytes the note's log holds |
| `cursor` | the ghost's shape: where the pen is, and how it leans |
| `pen_gesture` | what a held key makes the pen do: space pans the sheet, option zooms it |
| **What is written on** | |
| `canvas` | the sheet: its size (physical), its colour, its ruling |
| `view` | zoom, the two fits, and where the sheet sits in the window |
| `pages` | what a note's pages are, and what each one shows |
| **The drawing** | |
| `ink_layer` | the canvas's own renderer *interface*: the description the app hands over (`Canvas`), in logical pixels |
| `paint` | what a canvas may call back into — the seam the layer and a frame's own painting share, and the one place a point is converted between physical pixels, logical ones and the paper |
| `app` | every screen, the two pumps, and the canvas description — see [VIEW.md](VIEW.md) |
| **The document** | |
| `pdf` | the Pdfium document, page rendering, and the page cache |
| `pdfium` | Pdfium's own C API, including the sliced render the wrapper does not expose, and a page's text |
| `outline` | the document's own table of contents, and the screen that lists it |
| `bookmarks` | the pages the note has marked, and the screen that lists them |
| **The note, on disk** | |
| `note`, `store`, `chunk`, `recent`, `settings`, `history` | re-exports of `crates/note-format`'s modules — the note as a folder and its writer thread, its SQLite file, a page of ink as one blob, the index of what was opened, every choice a person can make |
| **The screens** | |
| `home` | the screen the app opens on: the notes that were opened, and what a row can do |
| **Cross-cutting** | |
| `design` | the interface's one scale: four-unit layout tokens to exact whole logical pixels, and the separate type ramp at the same step — see [DESIGN.md](DESIGN.md) |
| `prefs` | the one machine preference: the interface scale's index in `prefs.json` beside the notes |
| `keys` | the chords, written once per platform (`⌘` vs `Ctrl`) |
| `status_log` | the status line: what the meters read, and the messages the writers report |
| `timing` | what every hot path costs, measured rather than guessed |
| `theme` | the palette, the bundled font, and the icons' asset source |
| `error` | the error type every fallible boundary returns |
| `platform` | the seam: `PenSource`, `GhostFeed`, `SystemPointer`, `InkSurface`, `Platform`, `Installer` |

The **platform** modules are the other half — each implements those traits and is imported by nothing
above the seam:

| Module (`apps/windows`) | Module (`apps/macos`) | Job |
|---|---|---|
| `pen` | `platform::pen` | the pen capture and its thread/inbox |
| `cursor_overlay` | `platform::ghost` + `platform::metal` | where the ghost is, and drawing it above the ink |
| `system_cursor` | `platform::pointer` | putting the system pointer away while the ghost is up |
| `ink_layer` (Direct2D) | `platform::canvas` + `platform::metal` (Metal) | the desk, the sheet, the page and the ink |
| `main` | `main` | the window, the theme, the key bindings, and the command line |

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
| `ruling` | building the ruling for a sheet that changed |
| `session` | the stretch of time a person chose to measure: fastest, slowest and mean waits, live |

Two rules about the line, both learned the hard way: **it is rebuilt by the change that makes it
stale, never by a clock** (a line that moves on its own is a line nobody can read, and rebuilding it
every frame is what made the top of the window flicker while writing), and **what needs a clock to be
readable is a session a person starts and stops** (`Ctrl+M`), which reports the stretch they chose.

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
9. **The pen obeys a line or a state, never a rectangle** (§8), and the same is true of the menu that
   decides whether the ghost cursor is drawn.
10. **A screen is a place, not a question.** There is one window and no modal: a list is somewhere to
    be, and Escape is always the way back from it.
11. **Anything that cannot attach is not an error.** No tablet, no ghost overlay, an old Windows: each
    leaves a working app that says so in its status line.
12. **A setting is added with four small edits and no migration** (`settings.rs`), and a fact a note
    carries that this build does not know is left in the file untouched.
13. **A page's rotation belongs to the page.** It is a field of the note's own page list, not a transform
    of the window, and the ink written on a turned page is stored in the page's own coordinates — so the
    pen's mapping (`ink::paper_of_drawn`) and the layer's matrix (`ink_layer::render::ink_matrix`) are the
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
    as a blot. Direct2D has always filled a stroke as one primitive; Metal did not, and now does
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
    step (`history::insert`/`remove_at`): inserting a flag past the end of a short mask is how the first stroke
    written on a freshly opened page used to end the process, silently and at the worst possible moment.
19. **A command with no undo asks first, and only the answer runs it.** Clearing a page's ink and deleting the page
    both go through one box (`NoteApp::ask`) and one place where an answer becomes an action (`confirmed`), so a
    destructive command is reachable only through a "yes" — the button that reaches for it does not act, and neither
    a click off the box nor Escape agrees. The pen is held off while a box is up: nothing is written under a question
    ([VIEW.md](VIEW.md), §7, *The commands that cannot be taken back*).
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

* **Windows**, x64, and **a GPU with Direct3D 11** — see the end of §2; there is no software path.
  The requirement is vendor-neutral: Direct3D 11, Direct2D 1.1 and DirectComposition are Windows APIs, and
  an AMD, Intel or NVIDIA driver provides them alike. What cannot run the Windows app is a machine with no
  hardware Direct3D 11 device at all — a remote session, a virtual machine without a graphics processor, or
  a driver older than WDDM 1.2 — and `InkLayer::install` reports that reason, once, at startup.
* **macOS**, and **a GPU with Metal** — every Mac that runs the supported macOS has one, so this is
  effectively "a Mac". The canvas is `CAMetalLayer` + Metal (`apps/macos/src/platform/metal.rs`); there is
  no software path here either. See [MACOS.md](MACOS.md).
* **Rust 1.90+** (see `Cargo.toml`), and the pinned dependency versions in it.
* **Four workspace members, and the seams face opposite ways.** `crates/note-format` is what a note *is*
  on disk (no window, no pen, no GPU, no PDF renderer); `crates/note-ui` is everything the application
  *does* — the bar, the home screen, the sheet, the page cache, the ink model, the frame loop — with no
  platform's own API in it; and `apps/windows` and `apps/macos` are the platforms: the canvas, the pen
  capture, the ghost cursor, the pointer, Pdfium's entry points, and `main`. The view depends on the
  format and each platform depends on the view, which is what a second platform needed: `note-ui`'s
  `platform.rs` is the seam — a pen, a ghost, a pointer, and a surface — and `apps/macos` is
  `apps/windows` rewritten behind them (Metal instead of Direct2D, `NSEvent` instead of `pen-windows`,
  the ghost drawn in the canvas pass instead of in a window of its own). The view's `store`, `note`,
  `pages`, `settings` and `history` modules are re-exports of the format's, so no path inside the view
  changed.
* **Pdfium is not in the repository.** It is downloaded into `vendor/` (`vendor/README.md`; the current
  build is 160.0.8179.0), and a build copies the platform's library (`pdfium.dll`; the loader also
  knows `libpdfium.dylib` and `libpdfium.so`) from `vendor/lib` next to the executable it produces, so
  a release build is a *pair* of files that work from anywhere. A fresh clone starts, draws and writes
  ink without it; only opening a PDF needs it, and the status line says so when it is missing. The
  loader is `libloading` — one `dlopen`/`LoadLibrary` behind one API — which is why this is the one
  thing in the view that would otherwise have needed a platform crate: there is not one in its manifest
  at all.

```text
cargo run  -p cheap-note --release          # Windows: opens on the home list; Escape returns to it
cargo run  -p cheap-note-macos --release     # macOS:   the same binary, `cheap-note`
cargo test --workspace                       # every crate, on either platform
```

`cargo test --workspace` works on both platforms: the app for the *other* one compiles to a stub (its
platform modules are `#[cfg(windows)]` / only in `apps/macos`), so naming the crates by hand is no longer
necessary. `cargo run` with a path argument opens that file's note and skips the list — which is what a
file association, a shortcut, or a drag onto the executable becomes.

The documents are meant to be read together:

| Document | Answers |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | this one: what runs where, and what may wait for what |
| [VIEW.md](VIEW.md) | why the view is the way it is: the frame loop, the bar, the sheet, the gestures, the pen's rules |
| [DESIGN.md](DESIGN.md) | the interface's one scale: design units, exact quarter steps, and how the view consumes them |
| [STORE.md](STORE.md) | one stroke's journey to the disk and back |
| [MACOS.md](MACOS.md) | the macOS port: what the seam gives you, and what only a Mac can do |






