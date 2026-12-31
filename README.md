# cheap-note

Write on blank pages or annotate PDFs with a pen on macOS. Ink saves locally as
you write. **Save** exports a ZIP. For a linked server note, **Save to server**
publishes your edits and **⇧⌘S** exports a ZIP.
Use **Export PDF** (**⌘E**) in the editor to share or print the entire note with its handwriting.

[사용법과 단축키](doc/README.md) · [Architecture](doc/ARCHITECTURE.md) · [Benchmarks and diagnostics](doc/CLI.md)

## Run on macOS

Use a Metal-capable Mac with Xcode Command Line Tools and rustup. The repository
[pins the Rust toolchain](rust-toolchain.toml). Blank notes work without PDFium.
For PDFs, [set up PDFium](vendor/README.md) before building or use the installer below.

```sh
cargo run --locked --release -p cheap-note-macos --bin cheap-note
```

From **Home**, press **⌘N** for a blank note or **⌘O** to open a file.
Hold **Space** and drag to pan. Hold **Option** and drag vertically to zoom.
Press **Esc** to leave the editor. **Import ZIP** replaces matching local notes,
so export a backup first.

## Package the app

From the repository root, run the [installer](scripts/macos/install-desktop.sh)
with Python 3 available. This command builds, tests and benchmarks the app,
downloads missing PDFium if necessary, and writes the app and ZIP to `dist/`.

```sh
./scripts/macos/install-desktop.sh --require-pdfium --no-install
```

To install on the Desktop, quit Cheap Note and omit `--no-install`. Use
`--dry-run` to preview the steps. The bundle is ad hoc signed for local use.

## Test

```sh
cargo test --locked --workspace
python3 -m unittest discover -s tests -p 'test_*.py'
```

PDF tests can skip when PDFium is missing. After a packaging change, open an
actual PDF in the packaged app, add ink, close the note and reopen it.
