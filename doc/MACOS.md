# macOS setup and native services

[Documentation](README.md) · [Project home](../README.md)

For a first build, go to [setup and packaging](#2-build-and-run-on-the-mac).
For a code change, find the [native service](#4-the-platform-services-one-each) and run through
the [acceptance checklist](#7-acceptance-checklist-for-the-mac).
[Known issues](#8-known-snags-found-on-the-mac) and [port history](#10-how-we-got-here-the-history-in-order)
give context for past decisions.

## 1. What runs on macOS

[The macOS app](../apps/macos) connects AppKit input and Metal drawing to the
[shared UI](../crates/note-ui). [pen-macos](../apps/macos/pen-macos) translates tablet events.
AppKit moves the custom mouse and trackpad cursor. Metal draws the tablet pen with the ink.

See the [workspace map](../README.md#workspace-members) for shared packages and the
[storage guide](STORE.md) for the note format.

## 2. Build and run on the Mac

```bash
xcode-select --install            # libsqlite3-sys compiles SQLite with the C compiler
git clone <this repository> cheap-note
cd cheap-note                     # rustup installs the pinned toolchain on the first cargo run

cargo run -p cheap-note-macos --bin cheap-note  # the app: it opens on the home list, and Escape returns to it
cargo test --workspace
```

`rust-toolchain.toml` pins Rust 1.100.1. The UI and app require
Rust 1.100 because GPUI 0.3.0 macros call `str::trim_prefix`. The standalone format and
pen crates retain their own minimum versions.

Run `cargo test --workspace` to test all packages. To test one package, use
`cargo test -p note-format`, `-p note-ui`, `-p cheap-note-macos`, or `-p pen-macos`.

The package contains two binaries. Select `cheap-note` for the app and `cheap-note-adapter`
for the [long-note test harness](../tests/long_note.py). The [desktop installer](../scripts/macos/install-desktop.sh)
builds, tests and packages the app, then verifies the installed copy.

```bash
scripts/macos/install-desktop.sh                   # release build, workspace tests, Metal bench, install
scripts/macos/install-desktop.sh --fast            # test cheap-note-macos and pen-macos, then bench
scripts/macos/install-desktop.sh --no-build        # reuse the release binary, run tests and bench
scripts/macos/install-desktop.sh --app-only        # skip tests and bench
scripts/macos/install-desktop.sh --no-install      # publish the app and ZIP in dist/ only
scripts/macos/install-desktop.sh --require-pdfium  # fetch missing PDFium, verify and bundle it
scripts/macos/install-desktop.sh --dry-run         # preview the plan without writing files
scripts/macos/install-desktop.sh --binary target/aarch64-apple-darwin/release/cheap-note
```

**Metal benchmark.** The installer runs three passes, each with 30 warm frames per page.
Each pass starts at zero strokes, then doubles from 1 to 8192. Python 3 reads the JSON reports
and prints the arithmetic mean of each timing for each page, including the mean of the three
per-run maxima in `worst`. The FPS estimate uses 1000 divided by mean `frame` in milliseconds.
See the [MacBook Neo results](MEASUREMENTS.md#metal-benchmark). The `--fast` option shortens
the test suite and keeps all three passes.

**Choosing a binary.** Builds use `--locked` and Python 3 to read the executable path from
Cargo's JSON output. With `--no-build`, the default is `target/release/cheap-note`. The script
honors `CARGO_TARGET_DIR` and `CARGO_BUILD_TARGET`. Use `--binary` for any other path, relative to
your current directory. It skips compilation, tests and the benchmark. The ZIP name uses the
executable's architecture. A prebuilt path under an Apple target triple retains the conventional
`-pgo` suffix. The path alone cannot confirm profile-guided optimization.

**Packaging.** The script checks the executable and any adjacent `libpdfium.dylib` for compatible
architectures. Missing Pdfium triggers a warning unless you request `--require-pdfium`. The script
signs the staged library and app, then extracts the ZIP and verifies the unpacked app. The ad-hoc
signature is for local use. Distribution requires a Developer ID and notarization.

**Replacing an installation.** Quit Cheap Note first. The installer checks for a running
`cheap-note` process before replacing an existing desktop copy. It refuses symlinks at output
paths and app bundles with a different identifier. It stages each replacement beside its destination
and keeps backups until both the published and installed apps pass signature checks.

**Recovery.** On failure or a handled interrupt, the installer restores the previous outputs.
If restoration fails, it prints the recovery directories. Look in their `old/` subdirectories for
backups. A power loss or forced kill can leave `.cheap-note.*` staging directories and an empty
`.cheap-note-install.lock` in `dist/` or `~/Desktop/`. Confirm no installer is running and inspect
the backups before removing a stale lock with `rmdir`.

Run `python3 tests/test_install_desktop.py -v` on macOS to exercise installation and rollback
in temporary folders. Run `shellcheck scripts/macos/install-desktop.sh` for static checks.

One caution about a green run: the pdf tests that need a real Pdfium skip themselves when none is on the
machine (`crates/note-ui/src/pdfium/api.rs`'s `available()`), so green is *not* proof that a page renders.
The next subsection puts the library in place, and §7 is where rendering is actually checked.

### Pdfium's `libpdfium.dylib`

Run `./scripts/macos/install-desktop.sh --require-pdfium` to install with PDF support.
The installer reuses a local library beside the executable or in `vendor/lib/`. If neither exists,
it downloads the matching macOS archive from `bblanchon/pdfium-binaries` (chromium/8179),
checks SHA-256 before extraction and caches the library, headers and notices under `vendor/`.
The first download needs network access. A failed download or checksum check stops installation
before the existing app is replaced. Without the flag, the installer never downloads PDFium.

`apps/macos/build.rs` stages `libpdfium.dylib` next to the executable. The app can
still open blank notes when the library is missing.

## 3. Shared crates and native dependencies

* **The data lives where a Mac keeps it.** `note_format::note::root` answers
  `~/Library/Application Support/cheap-note/notes` on macOS (and `$XDG_DATA_HOME` on Linux), with the
  temp directory as the last resort. The note's three names — `note.db`, `source.pdf`,
  `attachments/` — are the same on every platform, which is the point of the format crate.
* **Native dependencies** live in `apps/macos`. The UI describes the canvas through `InkSurface`.
* **The toolkit has a mac backend.** `gpui-kit` `1.1.0` → `gpui_platform` (GPUI 0.3.0), which selects
  `gpui_platform_macos` + `gpui_platform_apple` for macOS (both published, 0.3.x).
* **The chords are the platform's.** Bindings are `secondary-z`/`secondary-shift-c`/… and handlers ask
  `keys::is_primary`, which calls `Modifiers::secondary(cx)` — gpui resolves it per target: `⌘` on macOS,
  `Ctrl` everywhere else. Since the 0.9.0 move the argument matters twice over: the resolution needs the
  `App` to know which platform this is, and the *binding* has to be loaded with `KeyBinding::load(…, cx)`
  rather than `KeyBinding::new`, because only `load` is handed the platform's keyboard mapper and
  `parse_with_os` — `new` parses `secondary-z` with a dummy mapper and panics.
  The window caches shortcut labels such as `⌘Z` and `⇧⌘C` using GPUI's runtime OS.
* **PDFium** loads through `libloading`. The API owns the library handle for the lifetime of the process.


## 4. The platform services, one each

`apps/macos/src/main.rs` is deliberately almost empty — it sets a panic hook (the release profile is
`panic = "abort"`, and a panic inside an AppKit callback cannot unwind, so the message would otherwise
be lost) and calls `note_ui::run(platform::INSTALLER)`. Everything else is `platform::`, one module per
service the view asks for.

`platform/mod.rs` installs the services in this order.

1. **the ghost** — so the pen's tap exists before the capture starts;
2. **the pen** — attached on the thread that owns the window;
3. **the pointer** — after the pen, so it has the last word (on the Mac that is a cursor rect plus a
   re-assert, not a window-procedure hook);
4. **the canvas** — the one thing the app requires: a machine that cannot give a Metal device fails at
   startup, once, with the reason.

```rust
pub static INSTALLER: Installer = install;
```

### 4.1 `platform/pen.rs` — `PenSource`

The reading is nine fields (`crates/note-ui/src/input.rs`). `pen-macos` reads `NSEvent`'s tablet fields
and offers each reading to a tap on the main thread; the mapping is:

| `Reading` | Where it comes from in AppKit |
|---|---|
| `phase` | `.leftMouseDown` / `.leftMouseDragged` / `.leftMouseUp` with `subtype == .tabletPoint`; `Hover` from `.mouseMoved`; `Enter`/`Leave` from `.tabletProximity`; `Cancel` on `.mouseExited` or a deactivated window |
| `pixel` | `locationInWindow` (window base coordinates, origin **bottom**-left) → flip with the content view's height → × `window.backingScaleFactor`. `Reading::pixel` is **physical** client pixels; the view divides by the scale itself |
| `pressure` | `NSEvent.pressure`, `0.0`–`1.0`. A device with no sensor (a mouse) stays `None`, not `0.0` — the ink model treats "no sensor" and "no force" as different widths |
| `tilt` | `NSEvent.tilt` — the same two angles, in degrees (`x` positive right, `y` positive toward the user) |
| `inverted` / `eraser` | `pointingDeviceType == .eraser` |
| `at_us` | `NSEvent.timestamp` (seconds since boot) × 1e6 |
| `delay_ms` | `0` — macOS does not stamp the digitizer, and the pump's own `waited` still measures the app's half |
| `id` | `deviceID` for both tablet proximity and point events. Zero is reserved for the mouse, so a tablet reporting zero uses `u32::MAX`. |

* **Tablet events arrive on the main thread.** The local monitor delivers each reading to
  the cursor feed and publishes it unchanged to the ink queue. Proximity and position reports
  are deduplicated independently so the first point survives a shared timestamp.
* **A *local* event monitor** (`NSEvent.addLocalMonitorForEvents(matching:handler:)`) sees this
  application's events only and needs no permission. A *global* monitor would need Accessibility — the
  trap `rdev` was rejected for.

### 4.2 `platform/pointer.rs` — `SystemPointer`

For a mouse or trackpad, AppKit moves a custom `NSCursor` independently of the canvas frame
cap and drawable queue. The image uses the shared cursor rasteriser at 1× and 2×, with the
nib as its hot spot. The cache holds a hover image and a contact image. Position changes
reuse them. Changes to the tool, colour, size or paper contrast update the affected image.

A tablet's pose changes with pressure and tilt. Once Metal submits the pen, AppKit switches
to a transparent cursor until a frame clears that pose. The window suspends its cursor rects
while either custom cursor is active. A local `NSEventTypeCursorUpdate` monitor keeps the
selected image in place if GPUI updates the cursor. Returning to a control restores the rects.

### 4.3 Shared cursor state and `GhostFeed`

The [shared cursor](../crates/note-ui/src/cursor/ghost.rs) consumes normalized
readings from `platform/pen.rs`. The pen service checks AppKit activation and
clears the cursor when a reading arrives while the app is inactive.

`Ghost` checks the latest physical position against the toolbar and both bottom controls
before selecting the cursor. An open palette, chooser or library suppresses both paths.
The shared `Screen` supplies the active tool and appearance even when the pointer is still.

A mouse uses device ID zero and has no pressure, tilt or eraser sensor. Tablet samples
retain their fractional position in Metal. `pen.rs` negates the AppKit tilt's vertical
component to match the shared convention of positive y towards the bottom of the window.

A tablet proximity event carries no tilt. The cursor waits for a point and retains the last
valid tilt if an axis goes missing. A brief range loss holds the displayed pose for up to 50 ms.
The ink queue receives the exit immediately. A new point, actual mouse movement or window exit
ends the hold. AppKit can send an extra mouse entry when cursor rectangles are restored, which
leaves the cursor unchanged until the next point.

The [tilt filter](../crates/note-ui/src/cursor/ghost/tilt.rs) eases the displayed bearing along the shortest arc. Large changes turn at up
to 600°/s. Small changes ease with a 45 ms time constant for bearing and 30 ms for lean.
The nib, force and contact state use the latest sample. After the last event the display pump
finishes the turn under the normal frame cap, then stops requesting cursor frames.

`cursor_vertices` submits the shared `note_ui::cursor::Mark` in the existing solid
pass. Metal interpolates the stylus lighting and cast shadow across the triangles.
The last triangles form a single filled tip at the input position.
[The ghost cursor](VIEW.md#the-ghost-cursor) describes the four tools.

### 4.4 `platform/canvas.rs` + `platform/metal.rs` — `InkSurface`

`canvas.rs` owns the view below GPUI. `metal.rs` draws the desk, paper and PDF,
then the finished ink, live stroke and tablet cursor in that order. Each
translucent stroke uses the stencil to colour each covered sample once.

For dense pages, [the batch renderer](../apps/macos/src/platform/metal/batch.rs)
sends one 48-byte record per disc. The vertex shader expands the disc and
its adjoining quad using the same rim offsets as the CPU. Taps keep their
swept outlines. Small pages, rotations and active selections use the original
triangles. Either representation can use [the ink cache](../apps/macos/src/platform/metal/cache.rs).

Above 262,144 equivalent vertices the renderer retains finished ink on a
transparent, four-sample Metal texture. It composites each sample over the
current paper before drawing the live stroke and cursor. A validated append
loads the previous ink and draws only the new triangles. Only a committed
command advances the cached vertex and band counts. A change to the geometry,
selection, detail or drawable size invalidates the layer. The colour texture
has a 128 MiB budget. Larger targets or unavailable resources use direct drawing.

The texture includes a margin when space permits. Whole-pixel pans within it
reuse the original samples. During a pinch or fractional pan, a filtered preview
can cover the viewport at 0.8–1.25 times the cached scale. The pump requests
a fresh rasterisation after 40 ms without view changes. Pen contact, edits
and moves outside the covered area require exact samples immediately.
Offscreen draws always use exact coverage.

The app's `CAMetalLayer` sits under GPUI's view, so a batch of pen events can submit
ink independently of the interface frame.

#### What that renderer must not do: rebuild the ink to scroll

The canvas keeps every stroke's geometry in the **paper's own units** and says separately where the paper
is drawn and how large. That split is what lets a pan be a *transform* rather than a redraw, and a
renderer that bakes the origin into its triangles throws it away: on a Magic Trackpad, which reports its
movement a hundred times a second, every reading then costs a full tessellation of the page. Measured on
this port, in a release build with a page of 300 strokes: **27 ms and 2.8 million vertices per reading** —
a second of scrolling cost more than a second of CPU, and the canvas stuttered for exactly as long.

So: bake in the paper's units, and pass the placement to the shader as one uniform. `platform/metal.rs`
does this in `Mapping` (paper → drawn) and `Transform` (drawn → window); the ink's cache key deliberately
leaves `origin`, `zoom` and `scale` out. The one thing that can move while the ink stays valid is the
*culling* rectangle, grown by `CULL_SPAN` before the cull and re-culled once the sheet has scrolled that
far. Each of three slots keeps its last command buffer. The renderer checks completion before
writing the slot's ink, desk and cursor buffers. A busy slot leaves the canvas dirty for a retry.

A worker requests one drawable while the UI thread prepares the ink and page. On a retry
the UI thread checks the pending request before repeating the uploads. It builds the pen
mesh only after a drawable of the current size is available. Offscreen benchmarks acquire
synchronously to measure the wait.

The macOS build embeds a compiled `canvas.metallib` when Xcode provides both `metal` and
`metallib`. With Command Line Tools alone, or with `CHEAP_NOTE_METAL_SOURCE=1` set at build time,
the renderer compiles `canvas.metal` at runtime. To check the render path, run
`MTL_DEBUG_LAYER=1 MTL_DEBUG_LAYER_WARNING_MODE=nslog target/release/cheap-note --bench`.

The app takes an edit when submitting a frame. A drawable retry keeps that
edit available until the surface can accept it. An edit that supersedes the
pending change can still cause a rebuild if the renderer sees a revision gap.

The same rule applies above the seam: `note-ui` collects a frame's worth of scroll readings and spends
them once (`NoteApp::spend_scroll`), and holds the pan inside the layout's bounds (`Viewport::hold_pan`),
so a scroll taken past the end of a sheet leaves no invisible offset for the next one to pay off.

## 5. Interface scale and rendering

The [design module](DESIGN.md) supplies one scale for the toolbar and palette.
The view describes the canvas in logical coordinates. Metal uses the backing scale
to project the ink and cursor onto the display.

## 6. What must not change

* **The format.** Exported notes must open with their original ink and attachments.
* **`note-ui` stays free of platform APIs.** If a mac module wants something from the view, the answer
  is a trait method or `paint.rs`, never a `cfg(target_os)` inside `note-ui`. The check is that the view's
  manifest keeps no `[target.…]` section, and that no crate on its *own* dependency edges needs one.
* **The chords stay `secondary`.** Labels display the resolved Command shortcuts.
* **`Reading` conversions live in the platform crate** (`apps/macos/src/platform/pen.rs`). The view never
  learns what an `NSEvent` is.

## 7. Acceptance checklist for the Mac

The platform builds and its tests pass; a few of the items below are checked by hand on a real Mac with a
pen, and stay unchecked in the repository because they need the hardware in hand:

- [x] `cargo test -p note-format` — 154
- [x] `cargo test -p note-ui` — 234 (no window needed)
- [x] `cargo test -p cheap-note-macos -p pen-macos` — 10 + 5
- [x] `cargo check -p cheap-note-macos` compiles
- [ ] the app opens on the home list, and Escape returns to it
- [ ] a new note lands under `~/Library/Application Support/cheap-note/notes`, holding `note.db` — and
      `source.pdf` / `attachments/` once those exist — rather than in the repository's folder
- [ ] a PDF opens and renders (dylib in `vendor/lib`, and `build.rs` copied it)
- [ ] pressure and tilt change the line, and the line lands *under* the nib — the scale factor and the
      y-flip are the two places a port goes wrong
- [x] the ghost follows the nib and leans, above the ink and below the interface; the system pointer is
      hidden exactly while it is on screen
- [ ] ink reaches the disk while writing; killing the app mid-stroke loses at most half a second
- [ ] Save a note as a zip and reopen it with the same ink.
- [ ] zoom, pan, page turn, bookmark, outline, and the palette (`⌘⇧C`)

## 8. Known snags (found on the Mac)

| Snag | What it is | The fix |
|---|---|---|
| bundled SQLite | `libsqlite3-sys` compiles C | `xcode-select --install` |
| `vendor/` | The arm64 app needs `libpdfium.dylib` | Keep the library and headers from the same [release](../vendor/README.md) |
| `apps/macos/build.rs` | filters `.dylib`, no icon step | a release build now carries its Pdfium beside it |
| AppKit's "valid only for this event kind" properties | `-[NSEvent subtype]` and `isEnteringProximity` raise `NSInternalInconsistencyException` for kinds that have no such field — a `MouseEntered` did it | ask them only of the kinds that carry one (`subtype_of` in `pen-macos`) |
| a release crash says nothing | `panic = "abort"` drops the message of a panic inside an AppKit callback | `std::panic::set_hook` in `main` prints it before the abort (and a backtrace with `RUST_BACKTRACE`) |
| scrolling stuttered | baking the origin into the triangles re-tessellated the page per trackpad reading | bake in the paper's units, place with a uniform (§4.4) |
| the ghost eased instead of tracking | a layer animates `frame`/`contents` by default | `CATransaction.setDisableActions(true)` (§4.3) |
| the benchmark's `warm` looked page-independent | drawable acquisition can wait for the display | compare `present` for GPU execution and `frame` for elapsed time including waits (see `doc/CLI.md`) |

### Profiling a release build

`[profile.release-sym]` in the root `Cargo.toml` inherits the release profile and adds `debug = 1` — line
tables and function names, with `lto` and `codegen-units` untouched, because a profile of a differently
inlined binary points at code that is not the code that ships. It is never bundled.

```sh
cargo build --profile release-sym -p cheap-note-macos
samply record --save-only -o /tmp/warm.json.gz -- ./target/release-sym/cheap-note --bench --format json --strokes 512 --frames 400
```

Check that the profiled binary reproduces the release `warm` before believing a profile: the same
8.16 ms on both is what makes the samples worth reading. `samply` writes addresses rather than names for
frames inside the dyld shared cache (`IOSurface`, `Metal`), which is why the method behind them is named
by what the stack is doing rather than by a symbol.


## 9. Where the pieces are

| To change… | Look at |
|---|---|
| the traits, and `Platform`/`Installer` | `crates/note-ui/src/platform.rs` |
| one pen reading, and the queue it arrives through | `crates/note-ui/src/input.rs` |
| the chords, and how they are written | `crates/note-ui/src/keys.rs` |
| what a canvas may call back into | `crates/note-ui/src/paint.rs` |
| the canvas description | `crates/note-ui/src/ink_layer/canvas.rs` |
| the pen reading on macOS | `apps/macos/pen-macos/src/lib.rs` |
| the pen service | `apps/macos/src/platform/pen.rs` |
| the system pointer | `apps/macos/src/platform/pointer.rs` |
| the ghost's state, and when it shows | `crates/note-ui/src/cursor/ghost.rs` |
| ink reuse, append, rebuild and page transforms | `crates/note-ui/src/ink_layer/plan.rs` |
| what the process costs the machine | `apps/macos/src/platform/vitals.rs` |
| the canvas view, and the Metal renderer | `apps/macos/src/platform/canvas.rs`, `metal.rs` |
| Pdfium loading, and its search path | `crates/note-ui/src/pdfium/api.rs` |
| the note itself | `crates/note-format/`, and [`doc/STORE.md`](STORE.md) |

## 10. How we got here (the history, in order)

1. **The format became a crate** (`crates/note-format`): SQLite, the ink's byte format, the page list,
   the settings, the zip — no window, no pen, no GPU, no PDF renderer. 154 tests, including a black-box
   suite that opens the files with SQLite, a zip reader and a JSON parser rather than with the crate
   itself.
2. **The view became a crate** (`crates/note-ui`). Native input is converted to `Reading` before
   the model sees it. Storage and history live in `note_format`.
3. **The chords became the platform's** (`⌘` vs `Ctrl`), computed from the binding rather than typed into
   strings — `keys.rs`.
4. **Pdfium's loader became cross-platform** (`libloading`), which removed the last platform crate from
   the view's manifest.
5. **The Mac app** combines AppKit input, a native mouse cursor and a Metal canvas with tablet poses.
