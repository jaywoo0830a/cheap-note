# Architecture

[Build and test](../README.md) · [Controls](README.md) · [Diagnostics](CLI.md)

## Where to make a change

| Change | Start here |
|---|---|
| Tablet events and held keys | [pen-macos](../apps/macos/pen-macos/src/lib.rs) and [PenService](../apps/macos/src/platform/pen.rs) |
| Cursor position, tilt or visibility | [Ghost](../crates/note-ui/src/cursor/ghost.rs) and [tilt filter](../crates/note-ui/src/cursor/ghost/tilt.rs) |
| Tools, selection, undo or page coordinates | [InkDocument](../crates/note-ui/src/ink.rs) |
| Drawing reuse and transforms | [InkState](../crates/note-ui/src/ink_layer/plan.rs) and its [tests](../crates/note-ui/src/ink_layer/plan/tests.rs) |
| GPU buffers, textures and presentation | [Metal surface](../apps/macos/src/platform/metal.rs) |
| Controls and shortcuts | [NoteApp](../crates/note-ui/src/app.rs), [layout](../crates/note-ui/src/design) and [bindings](../crates/note-ui/src/keys.rs) |
| PDF rendering and caching | [PDF cache](../crates/note-ui/src/pdf.rs), [page image storage](../crates/note-ui/src/ink_layer/image.rs), [adaptive quality](../crates/note-ui/src/app/pdf_quality.rs) and [PDFium bindings](../crates/note-ui/src/pdfium) |
| Local saves and portable archives | [NoteWriter and export](../crates/note-format/src/note.rs), [SQLite store](../crates/note-format/src/store.rs) and [stroke encoding](../crates/note-format/src/chunk.rs) |
| Server transfers and conflicts | [Cloud state](../crates/note-ui/src/app/cloud.rs) and [API client](../crates/note-ui/src/app/cloud/api.rs) |

## Input and display

The [host interfaces](../crates/note-ui/src/platform.rs) connect native services to
`note-ui`. macOS provides the window, input, pointer and Metal surface. A new host
needs its own implementations. The shared crates can be tested independently with
`cargo test --locked -p note-format -p note-ui`.

1. AppKit captures position, pressure and tilt. `PenService` sends the normalized
   sample to the cursor and the [input queue](../crates/note-ui/src/input.rs).
2. `Ghost` eases only the displayed tilt. It waits for a real point on entry and
   holds a departing pose for up to 50 ms. The ink queue gets the exit immediately.
3. `NoteApp` routes input to controls, gestures or the page. GPUI draws controls.
   AppKit moves the mouse image. Metal draws the tablet cursor with the ink.
4. The pen captures ballpoint mode at contact. [Prediction](../crates/note-ui/src/app/prediction.rs)
   extends only the frame's copy of an open pen stroke. A real sample can replace
   a predicted point at the same point count, so Metal also checks the final point.
5. Tip sync uses the last point of that display copy in logical window coordinates.
   [Tablet calibration](../crates/note-ui/src/app/tablet.rs) consumes ruler strokes before
   the ink model and stores the writing zoom in machine preferences. Switching to it
   leaves the note's reading zoom intact.

Keep interface scale, page zoom and pixel density separate. Control hit tests use
physical client pixels. Strokes stay in page coordinates through pan and rotation.

## Finished ink

Each surface owns an `InkState`. It checks page identity, revision, detail level,
rotation, paper size, selection and coverage before reusing a drawing. Only a
verified single insertion at the end can extend it. An erase, a missed edit or
a view outside the cached region triggers a rebuild.

For dense pages, Metal can [batch geometry](../apps/macos/src/platform/metal/batch.rs)
and [cache finished ink](../apps/macos/src/platform/metal/cache.rs). Reset the
planner when discarding the drawing. Test page switches, undo and selection as well
as unchanged frames.

## Storage and recovery

On macOS, working notes live under `~/Library/Application Support/cheap-note/notes/`.
Each folder contains `note.db` and optionally `source.pdf` and `attachments/`.
`recent.json` indexes notes and `prefs.json` stores app preferences beside `notes/`.

The writer thread queues finished strokes, rewrites edited pages and checkpoints
SQLite. Keep page order intact when undo restores a middle stroke. An open database
may also have `-wal` and `-shm` files. Use ZIP export for transfer and backups.
If a note fails to open, close the app and preserve the whole folder before recovery.
