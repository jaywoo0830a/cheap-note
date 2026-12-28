# cheap-note

Write on a blank sheet or annotate a PDF with a pen on Windows or macOS. The app writes ink
to the local note as you draw. **Save** exports a portable copy.

[Documentation by task](doc/README.md) · [Keyboard shortcuts](doc/VIEW.md#6-the-keyboard) · [Troubleshooting](doc/STATUS.md#11-what-to-look-at-when-something-feels-wrong)

## Run the app

Use Rust via rustup with the [pinned toolchain](rust-toolchain.toml). The canvas requires
a [Direct3D 11 or Metal GPU](doc/ARCHITECTURE.md#12-requirements-building-running).
For PDF support, [install Pdfium](vendor/README.md#where-it-comes-from) before building.
Blank notes work without it.

Run the command for your platform from the repository root.

```sh
# Windows
cargo run --release -p cheap-note

# macOS
cargo run --release -p cheap-note-macos --bin cheap-note
```

Append `-- "path/to/file.pdf"` to open a document directly. Press **Esc** to return to
the note list. See [macOS setup and packaging](doc/MACOS.md#2-build-and-run-on-the-mac)
or [Windows build and console behavior](doc/WINDOWS.md#build-and-run-on-windows).

## Test and measure

```sh
cargo test --workspace
```

The workspace tests cover shared code and the current platform. Run them on both systems
when changing native code. The [measurement commands](doc/CLI.md) check memory use,
frame times and, on macOS, CPU time or energy.

## Workspace members

| Package | Responsibility |
|---|---|
| [note-format](crates/note-format) | Ink geometry, page history, SQLite storage and portable archives |
| [note-ui](crates/note-ui) | Interaction, page cache, frame loop and measurement reports |
| [Windows app](apps/windows) | Direct2D rendering, pen capture, cursor overlay and Windows entry point |
| [macOS app](apps/macos) | Metal rendering, AppKit integration and macOS entry points |
| [pen-macos](apps/macos/pen-macos) | Tablet events and stroke boundaries |

Both apps implement the [platform interfaces](crates/note-ui/src/platform.rs) and share
[Pdfium staging and process sampling](apps/shared). For module ownership and thread
boundaries, see [Architecture](doc/ARCHITECTURE.md).

## Editing a note

Use **Ink** for drawing settings, **Page** for paper and rotation, and **View** for
interface scale and display options. The page and zoom controls stay visible when you
hide the toolbar. Use **Bookmarks** or a PDF's **Contents** to jump between pages.
The first toolbar button returns to your local or server library.

## Home and server library

**Home** shows recent notes on this computer. Filter by **Notebooks** or **PDFs**,
or search by name, document or path. Double-click a row or press Enter to open it.
Use the row menu to rename a note or remove it from the list. Check notes to
**Export ZIP** or review them in **Upload**. **Import ZIP** replaces matching local notes.

Choose **Server notes** and sign in to the same HTTPS address on each computer.
**New server note** opens a linked working copy. Use **Save to server** to publish edits,
then press Escape to return to the library.

- **Server notes** offers Open or Resume, Download copy, and a menu for Rename and Delete.
- **Upload** lists notes on this computer. Save a local note, update a linked version or save a new copy.
- Check multiple notes to transfer them together. Downloads always create separate local copies.
- A stale version cannot replace a newer server copy. Save local edits as a new note to preserve both.

See the [Korean walkthrough and shortcuts](doc/SERVER-KO.md) and the sibling
cheap-note-server README for Docker setup and backup.
