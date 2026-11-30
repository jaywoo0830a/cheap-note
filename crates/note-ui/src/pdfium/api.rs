//! The raw Pdfium boundary: its opaque handles, its C types, and the symbols this app resolves.
//!
//! ## The declarations follow the vendored header, not a binding
//!
//! `vendor/include` is the header set that ships with the DLL in `vendor/lib`, and it is the
//! contract these declarations follow. That is not a formality: `FPDF_GetPageSizeByIndexF` takes
//! an `FS_SIZEF*`, while the older `FPDF_GetPageSizeByIndex` beside it takes two `double*`s.
//! Declared against the wrong one, Pdfium writes both values through the first pointer — which
//! lands on the second local or does not, depending on where the compiler put it. The header in
//! the repository is the authority; a binding generated for another Pdfium version is not.
//!
//! ## Only what the app uses is named
//!
//! Pdfium's public API is large. This app calls thirty-two entry points, and this module declares
//! exactly those: documents, pages, bitmaps, the progressive render, the outline walk, and page
//! text. Every one is resolved by name when the library is loaded, and a symbol missing from the
//! build is reported with its own name rather than becoming a null call at the worst moment.
//!
//! ## One initialisation, with a versioned configuration
//!
//! `FPDF_InitLibraryWithConfig` takes a `FPDF_LIBRARY_CONFIG` whose layout depends on the
//! `version` field. This module passes a version-2 prefix and nothing experimental: the pointer
//! to the library's own configuration ends there, so the fields that newer releases appended
//! (renderer, font backend, Brotli, per-document isolates) are never read. `FPDF_DestroyLibrary`
//! is deliberately not called: the library lives for the process, documents may still be alive,
//! and Pdfium's own documentation requires every one of them to be closed first.
//!
//! ## Where the library comes from, and where it is looked for
//!
//! The repository does not carry Pdfium: it is downloaded into `vendor/` (see `vendor/README.md`),
//! and `/vendor` is ignored by git. A build copies the platform's library next to the executable it
//! produces (`build.rs`), and that is the first place this module looks — so a release build is a
//! *pair* of files that can be started from anywhere, or carried to another machine, and PDFs
//! open.
//!
//! The rest of the search is for the arrangements a developer has instead: a `vendor/lib` under
//! the working directory (a `cargo run` from the project root), or beside the executable's own
//! directory and the few above it (an executable started from `target/release`, which is how a
//! release build is normally started). A fresh clone has none of this, and that is a state the app
//! is built for: it starts, draws, writes ink, and refuses to open a PDF with a message naming
//! where the library belongs rather than crashing.
//!
//! ## The one invariant every call below shares
//!
//! This workspace's rule (see `tests/unsafe_code.rs`) is that every `unsafe` block carries a
//! `SAFETY` comment. The blocks in `pdfium` are unusual in that they nearly all rest on the *same*
//! invariant rather than on a fresh one each, so it is stated once here and each block refers to it:
//!
//! > **The handle invariant.** A `unsafe` call in this module passes a handle that (a) was returned
//! > by Pdfium for the object named by the receiver's type, (b) has not been closed, and (c) outlives
//! > the call. Each is kept by a type rather than by the call site: [`FpdfDocument`] lives in
//! > `DocumentInner`, which closes it in `Drop`; [`FpdfPage`] lives in `Page`, which holds an `Arc`
//! > of the document's inner state so the document cannot close first and closes the page in its own
//! > `Drop`; [`FpdfBitmap`] lives in `Bitmap`, closed in `Drop` before its buffer is released. So a
//! > block that says "the handle invariant" is saying: *this call is on the object this type owns,
//! > and both are alive because the types say so* — which is the whole of what the FFI call needs.
//!
//! A block that relies on something more than that — a buffer of a given length, a callback that
//! must not unwind, a pointer whose lifetime is not a field of a type — says so itself.
//!
//! ## One loader, three platforms
//!
//! `libloading` is the loader, and it is the whole of what makes this file portable: it is
//! `LoadLibraryW` on Windows and `dlopen` everywhere else, behind one `Library` type and one `get`.
//! Nothing here is `#[cfg]`-ed by platform any more — what changes between Windows, macOS and Linux
//! is the *file name* ([`LIBRARY_NAME`]) and where a build puts it, and both are named rather than
//! guessed. The handle is kept inside [`Api`] for the life of the process, because dropping it would
//! unmap the code while a document is still open (see the initialisation note above).

use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use libloading::Library;

use crate::error::{AppError, Result};

/// An opaque handle Pdfium hands out.
pub(super) type FpdfDocument = *mut c_void;
/// An open page.
pub(super) type FpdfPage = *mut c_void;
/// A device-independent bitmap Pdfium renders into.
pub(super) type FpdfBitmap = *mut c_void;
/// One entry of a document's outline. Pdfium calls these bookmarks; the PDF specification calls
/// the whole tree the *outline*, and this module follows the specification because the app has its
/// own meaning for the word "bookmark" (see [`crate::bookmarks`]).
pub(super) type FpdfBookmark = *mut c_void;
/// Where an entry points, before it has been turned into a page index.
pub(super) type FpdfDest = *mut c_void;
/// What an entry does instead of pointing somewhere in this document.
pub(super) type FpdfAction = *mut c_void;
/// Pdfium's `FS_SIZEF`: a width and a height, in points.
///
/// The size lookup takes this *struct* rather than two `double*`s on the build this app ships.
/// The vendored header is the contract — a bindgen snapshot for a different Pdfium version is
/// not — and getting it wrong is invisible until it is not.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SizeF {
    /// Width, in points.
    pub(super) width: f32,
    /// Height, in points.
    pub(super) height: f32,
}

/// Pdfium's `FPDF_BOOL`: a C `int` that means yes or no, not a boolean subscript.
///
/// Named rather than written as `c_int` because the distinction matters at the call site: `0` is
/// false and every other value is true, so a `!= 0` is the test — an `== 1` would be a guess about
/// which true Pdfium returns.
pub(super) type FpdfBool = c_int;

/// Pdfium's `FPDF_DWORD`: an `unsigned long`, which is 32 bits on Windows and 64 on macOS.
///
/// A colour passed to a fill is one of these, and `PAPER` in `render` is a `u32` widened to it at
/// the call site. Naming it rather than writing `c_ulong` there is what keeps the header's own
/// word — `unsigned long`, not `unsigned int` — visible where the declaration is checked.
pub(super) type FpdfDword = c_ulong;

/// Pdfium's `IFSDK_PAUSE`: the callback that decides when a render may stop.
///
/// `user` is the hook the render job hangs its own control block on, which is why that block is
/// boxed: the callback receives a pointer to *this* struct, and the address must not move while a
/// render is in flight.
#[repr(C)]
pub(super) struct Pause {
    /// The interface version. Pdfium currently requires 1.
    pub(super) version: c_int,
    /// Called between the pieces of a page; non-zero means "stop here".
    pub(super) need_to_pause_now: Option<unsafe extern "C" fn(*mut Pause) -> c_int>,
    /// The app's own control block, as `render::Control`.
    pub(super) user: *mut c_void,
}

/// Pdfium's `FPDF_LIBRARY_CONFIG`, as far as version 2 defines it.
///
/// Deliberately a prefix rather than the whole struct: the version field tells Pdfium how much of
/// the structure it may read, and versions 3 and up added experimental fields whose layout this
/// app has no opinion about. Keeping the prefix means a new Pdfium release can add fields to the
/// end without changing what is passed here.
#[repr(C)]
pub(super) struct LibraryConfig {
    /// The interface version. `2` is the current stable one; version 1 is being retired.
    version: c_int,
    /// Font directories, or null for Pdfium's defaults.
    user_font_paths: *const *const c_char,
    /// A V8 isolate to reuse, or null to let Pdfium make its own (this build has no V8).
    isolate: *mut c_void,
    /// The embedder data slot in that isolate. Zero is the usual choice.
    v8_embedder_slot: c_uint,
}

/// The file name Pdfium is built as on this platform.
///
/// The one platform-shaped fact in this file, and it is a *name* rather than a call: `libloading`
/// loads whichever of these the build put beside the executable, so Windows, macOS and Linux differ
/// here and nowhere else.
#[cfg(windows)]
const LIBRARY_NAME: &str = "pdfium.dll";
/// The same library, built for macOS.
#[cfg(target_os = "macos")]
const LIBRARY_NAME: &str = "libpdfium.dylib";
/// The same library, built for everything else.
#[cfg(not(any(windows, target_os = "macos")))]
const LIBRARY_NAME: &str = "libpdfium.so";

/// The Pdfium release these declarations were written against, from `vendor/VERSION`.
///
/// Pdfium's public API has no version function, so a mismatch cannot be detected by calling the
/// library. Naming the intended release in a load failure is the next best thing: it tells a person
/// looking at a missing symbol that the headers and the DLL have to come from the same archive.
/// The Pdfium release this build was made against, or a sentence saying it is unpinned.
///
/// The app's build script prints the version from `vendor/VERSION`; a build of *this* crate on its own
/// has no vendor directory and no library to load either, so the message it produces says the one thing
/// that is true rather than a version it does not know.
const VENDORED_VERSION: &str = match option_env!("CHEAP_NOTE_PDFIUM_VERSION") {
    Some(version) => version,
    None => "an unpinned build",
};

/// What `FPDF_GetLastError` answered, as a sentence a reader can act on.
///
/// Pdfium's codes are a small closed set (`FPDF_ERR_*` in `fpdfview.h`), and a number alone says
/// nothing to whoever opened the file: "Pdfium error 4" is a password prompt the app never showed,
/// while "it needs a password" is the answer. The number is kept beside the words for a report that
/// has to be matched to the header, and an unknown code keeps only the number.
pub(super) fn error_name(code: c_ulong) -> String {
    let meaning = match code {
        // FPDF_ERR_SUCCESS — the loader said no and left no reason, which is worth saying plainly.
        0 => "no error was recorded, so the file was refused without a reason",
        // FPDF_ERR_UNKNOWN.
        1 => "an unknown error",
        // FPDF_ERR_FILE.
        2 => "the file could not be opened",
        // FPDF_ERR_FORMAT.
        3 => "it is not a PDF, or it is damaged",
        // FPDF_ERR_PASSWORD.
        4 => "it needs a password",
        // FPDF_ERR_SECURITY.
        5 => "its security scheme is not supported",
        // FPDF_ERR_PAGE.
        6 => "a page in it is missing or its content is damaged",
        // FPDF_ERR_XFALOAD, FPDF_ERR_XFALAYOUT — the two XFA codes, which this build of Pdfium has
        // no XFA in and so should never produce.
        7 => "its XFA form could not be loaded",
        8 => "its XFA form could not be laid out",
        _ => return format!("Pdfium error {code}"),
    };

    format!("{meaning} (Pdfium error {code})")
}

/// The functions this app calls, resolved once and kept for the process.
/// Typed as the C API declares them rather than as the loader's untyped pointer: the cast in
/// [`resolve`] is the one place the two are made to agree, and every call site after it looks like
/// an ordinary call.
pub(super) struct Api {
    pub(super) init_library: unsafe extern "C" fn(*const LibraryConfig),
    pub(super) load_memory_document:
        unsafe extern "C" fn(*const c_void, usize, *const c_char) -> FpdfDocument,
    pub(super) close_document: unsafe extern "C" fn(FpdfDocument),
    pub(super) page_count: unsafe extern "C" fn(FpdfDocument) -> c_int,
    pub(super) page_size: unsafe extern "C" fn(FpdfDocument, c_int, *mut SizeF) -> c_int,
    pub(super) load_page: unsafe extern "C" fn(FpdfDocument, c_int) -> FpdfPage,
    pub(super) close_page: unsafe extern "C" fn(FpdfPage),
    pub(super) page_rotation: unsafe extern "C" fn(FpdfPage) -> c_int,
    pub(super) bitmap_create_ex:
        unsafe extern "C" fn(c_int, c_int, c_int, *mut c_void, c_int) -> FpdfBitmap,
    /// `FPDFBitmap_FillRect`, whose colour is a `FPDF_DWORD` and whose answer is a `FPDF_BOOL`.
    ///
    /// `FPDF_DWORD` is `unsigned long` in the vendored header — 32 bits on Windows and 64 on macOS —
    /// rather than `unsigned int`, so the parameter is named for what the header says. The return is
    /// `int`, and `0` is the only false (`fpdfview.h`).
    pub(super) bitmap_fill:
        unsafe extern "C" fn(FpdfBitmap, c_int, c_int, c_int, c_int, FpdfDword) -> FpdfBool,
    pub(super) bitmap_buffer: unsafe extern "C" fn(FpdfBitmap) -> *mut c_void,
    pub(super) bitmap_stride: unsafe extern "C" fn(FpdfBitmap) -> c_int,
    /// `FPDFBitmap_GetFormat`, which answers one of the `FPDFBitmap_*` format constants.
    pub(super) bitmap_format: unsafe extern "C" fn(FpdfBitmap) -> c_int,
    pub(super) bitmap_width: unsafe extern "C" fn(FpdfBitmap) -> c_int,
    pub(super) bitmap_height: unsafe extern "C" fn(FpdfBitmap) -> c_int,
    pub(super) bitmap_destroy: unsafe extern "C" fn(FpdfBitmap),
    pub(super) render_start: unsafe extern "C" fn(
        FpdfBitmap,
        FpdfPage,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        *mut Pause,
    ) -> c_int,
    pub(super) render_continue: unsafe extern "C" fn(FpdfPage, *mut Pause) -> c_int,
    pub(super) render_page_close: unsafe extern "C" fn(FpdfPage),
    /// `FPDF_GetLastError`, for the calls whose header documents it — the document loaders.
    ///
    /// **Not** for a render or a page load: the header names this function only for
    /// `FPDF_LoadDocument`/`FPDF_LoadMemDocument64` and their siblings (`fpdfview.h`), so a code read
    /// after any other failure is whatever the last such call left behind. `document.rs` is the only
    /// caller, immediately after a document that would not open (see [`error_name`]).
    pub(super) last_error: unsafe extern "C" fn() -> c_ulong,
    pub(super) bookmark_first_child:
        unsafe extern "C" fn(FpdfDocument, FpdfBookmark) -> FpdfBookmark,
    pub(super) bookmark_next_sibling:
        unsafe extern "C" fn(FpdfDocument, FpdfBookmark) -> FpdfBookmark,
    pub(super) bookmark_title: unsafe extern "C" fn(FpdfBookmark, *mut c_void, c_ulong) -> c_ulong,
    pub(super) bookmark_dest: unsafe extern "C" fn(FpdfDocument, FpdfBookmark) -> FpdfDest,
    pub(super) bookmark_action: unsafe extern "C" fn(FpdfBookmark) -> FpdfAction,
    pub(super) action_type: unsafe extern "C" fn(FpdfAction) -> c_ulong,
    pub(super) action_dest: unsafe extern "C" fn(FpdfDocument, FpdfAction) -> FpdfDest,
    pub(super) dest_page_index: unsafe extern "C" fn(FpdfDocument, FpdfDest) -> c_int,
    /// The library those functions came from, held so that it is never unmapped.
    ///
    /// Every pointer in this struct points *into* this mapping, so dropping it would leave the app
    /// with functions that no longer exist — and Pdfium's own documentation forbids unloading while a
    /// document is alive. [`API`] is a `OnceLock`, so holding it here is exactly the lifetime the
    /// library asks for: the process.
    _library: Library,
}

/// The process-wide library, or the message explaining why there is none.
///
/// The failure is cached as well as the success: a missing `pdfium.dll` is a state the app is
/// designed to run in, and looking for it again on every frame would be a per-frame scan of the
/// filesystem to reach the same answer.
static API: OnceLock<std::result::Result<Api, String>> = OnceLock::new();

/// The library, loaded and initialised on first use.
pub(super) fn api() -> Result<&'static Api> {
    match API.get_or_init(|| load_api().map_err(|error| error.to_string())) {
        Ok(api) => Ok(api),
        Err(message) => Err(AppError::PdfiumLibrary(message.clone())),
    }
}

/// Whether Pdfium is available, for the tests that skip work without it.
///
/// Loading the library is the check: it happens once for the process either way, so asking is not
/// a second attempt, and a missing `pdfium.dll` is a supported state the app reports rather than a
/// reason not to start.
#[cfg(test)]
pub(crate) fn available() -> bool {
    api().is_ok()
}

/// The right to use Pdfium, for a test that rasterises.
///
/// One process, one Pdfium library, and `cargo test` runs tests on parallel threads: Pdfium is
/// not thread-safe, so every test that touches a document takes this, wherever it lives. Without
/// it the failures are intermittent and look like bugs in the renderer.
#[cfg(test)]
pub(crate) fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    // A test that panicked while holding the lock must not poison it for the others: the panic is
    // reported by the test that caused it, and the rest still have to run.
    LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Finds the library, resolves the functions, and initialises Pdfium.
fn load_api() -> Result<Api> {
    let library = open_library()?;

    // SAFETY: `resolve` is the only unsafe thing in this block, and it is safe here for the reason
    // it states at its own definition: every `T` is the exact signature the vendored header declares
    // for that name, and the library the pointers come from is moved into the `Api` this block
    // builds, so it outlives every call through them.
    unsafe {
        let api = Api {
            init_library: resolve(&library, "FPDF_InitLibraryWithConfig")?,
            load_memory_document: resolve(&library, "FPDF_LoadMemDocument64")?,
            close_document: resolve(&library, "FPDF_CloseDocument")?,
            page_count: resolve(&library, "FPDF_GetPageCount")?,
            page_size: resolve(&library, "FPDF_GetPageSizeByIndexF")?,
            load_page: resolve(&library, "FPDF_LoadPage")?,
            close_page: resolve(&library, "FPDF_ClosePage")?,
            page_rotation: resolve(&library, "FPDFPage_GetRotation")?,
            bitmap_create_ex: resolve(&library, "FPDFBitmap_CreateEx")?,
            bitmap_fill: resolve(&library, "FPDFBitmap_FillRect")?,
            bitmap_buffer: resolve(&library, "FPDFBitmap_GetBuffer")?,
            bitmap_stride: resolve(&library, "FPDFBitmap_GetStride")?,
            bitmap_format: resolve(&library, "FPDFBitmap_GetFormat")?,
            bitmap_width: resolve(&library, "FPDFBitmap_GetWidth")?,
            bitmap_height: resolve(&library, "FPDFBitmap_GetHeight")?,
            bitmap_destroy: resolve(&library, "FPDFBitmap_Destroy")?,
            render_start: resolve(&library, "FPDF_RenderPageBitmap_Start")?,
            render_continue: resolve(&library, "FPDF_RenderPage_Continue")?,
            // Closing the render is not the same as closing the page: Pdfium keeps resources for
            // a progressive render until this is called, whether it finished or was abandoned.
            render_page_close: resolve(&library, "FPDF_RenderPage_Close")?,
            last_error: resolve(&library, "FPDF_GetLastError")?,
            // The outline: what the document's own table of contents is made of. Reading it is not
            // rendering, so it needs no page handle — a title, a destination, and the two ways of
            // walking the tree.
            bookmark_first_child: resolve(&library, "FPDFBookmark_GetFirstChild")?,
            bookmark_next_sibling: resolve(&library, "FPDFBookmark_GetNextSibling")?,
            bookmark_title: resolve(&library, "FPDFBookmark_GetTitle")?,
            bookmark_dest: resolve(&library, "FPDFBookmark_GetDest")?,
            bookmark_action: resolve(&library, "FPDFBookmark_GetAction")?,
            action_type: resolve(&library, "FPDFAction_GetType")?,
            action_dest: resolve(&library, "FPDFAction_GetDest")?,
            dest_page_index: resolve(&library, "FPDFDest_GetDestPageIndex")?,
            _library: library,
        };

        // Once, for the process: every document lives inside this initialisation, and Pdfium's own
        // documentation is explicit that it is library-wide state rather than a per-document one.
        //
        // Version 2 is passed rather than the whole newer structure: the version field is what
        // tells Pdfium which fields exist, and passing every field a future release adds would
        // make this declaration depend on that release's layout.
        let config = LibraryConfig {
            version: 2,
            user_font_paths: std::ptr::null(),
            isolate: std::ptr::null_mut(),
            v8_embedder_slot: 0,
        };
        (api.init_library)(&config);

        // `FPDF_DestroyLibrary` is deliberately not called (see the module docs), and the handle
        // travels with the API so that the mapping is never unmapped either.
        Ok(api)
    }
}

/// Loads the shared library, from the places the app ships it or a build puts it.
///
/// One implementation for every platform: `libloading` is `LoadLibraryW` on Windows and `dlopen`
/// elsewhere, so the only thing that changes between them is [`LIBRARY_NAME`]. Whichever file is
/// found first wins, and the ones that were found but refused are named in the failure — a library
/// that exists and will not load (a missing C runtime, a wrong architecture) reads differently from
/// one that does not exist at all, and only the first is worth looking for again.
fn open_library() -> Result<Library> {
    let candidates = library_candidates();
    let mut tried: Vec<String> = Vec::new();

    for directory in &candidates {
        let candidate = directory.join(LIBRARY_NAME);
        if !candidate.is_file() {
            continue;
        }

        // SAFETY: the whole of the `unsafe` is this call. The code the loader maps is kept for the
        // life of the process — the handle lives in `Api` — so no pointer taken from it can outlive
        // it. `Library::new` runs the library's own initialisers, which is why it is unsafe at all.
        match unsafe { Library::new(&candidate) } {
            Ok(library) => return Ok(library),
            Err(error) => tried.push(format!("{}: {error}", candidate.display())),
        }
    }

    Err(AppError::PdfiumLibrary(if tried.is_empty() {
        // What was looked *in* rather than only what was found: a missing library is fixed by putting
        // it in one of these places, and this message is what a person has to work from.
        format!(
            "{LIBRARY_NAME} (Pdfium {VENDORED_VERSION}) was not found. It belongs next to the \
             executable ({}) or in a vendor/lib beside it, the working directory, or a project it \
             was built in — see vendor/README.md",
            candidates.first().map_or_else(
                || String::from("an unknown directory"),
                |directory| directory.display().to_string()
            )
        )
    } else {
        tried.join("; ")
    }))
}

/// Where the app looks for the shared library, nearest first.
fn library_candidates() -> Vec<PathBuf> {
    let executable = std::env::current_exe().ok();
    let working_directory = std::env::current_dir().ok();

    candidates_for(executable.as_deref(), working_directory.as_deref())
}

/// The places a library is looked for, given the two things that say where this process is.
///
/// Split out from the search so it can be tested: what is worth pinning is not that a running process
/// knows its own path, but that the layout of a build tree leads the search back to the repository's
/// own `vendor/lib` (see the tests at the foot of this module).
///
/// The order is what makes it work. The executable's **own directory** is first, because a build puts
/// the library there and two files that belong together are the whole of what a release build ships;
/// then the few directories **above** it, which is where a build tree keeps the repository's copy; and
/// then the **working directory**, which is what a `cargo run` from the project root has.
fn candidates_for(executable: Option<&Path>, working_directory: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(directory) = executable.and_then(Path::parent) {
        candidates.push(directory.to_path_buf());

        // `target/release`, `target/debug` and `target/debug/deps` are two or three directories below
        // the project root, which is where `vendor/lib` is.
        for ancestor in directory.ancestors().skip(1).take(4) {
            candidates.push(ancestor.join("vendor").join("lib"));
            candidates.push(ancestor.join("vendor"));
        }
    }

    if let Some(working_directory) = working_directory {
        candidates.push(working_directory.join("vendor").join("lib"));
        candidates.push(working_directory.join("vendor"));
        candidates.push(working_directory.to_path_buf());
    }

    candidates
}

/// One exported function, by the name Pdfium exports it under.
///
/// `T` is the function's own type, and the loader's untyped address is copied into it — the assertion
/// that the declaration above matches the library, which is why every name is spelled out exactly
/// once, in [`load_api`], and checked for existence as it is resolved. A symbol's own lifetime is tied
/// to the library it came from, which is why the copy happens here: what leaves this function is a
/// plain function pointer, and the library it points into is held by [`Api`] for the process.
unsafe fn resolve<T: Copy>(library: &Library, name: &str) -> Result<T> {
    // SAFETY: `T` is the type the vendored header gives this symbol, which is what makes
    // `libloading`'s unchecked cast sound; the caller's own `unsafe` block is where that promise is
    // made. The symbol is immediately dereferenced into a plain function pointer, so nothing here
    // outlives `library` — and `library` is held by [`Api`] for the process.
    match unsafe { library.get::<T>(name.as_bytes()) } {
        Ok(symbol) => Ok(*symbol),
        Err(_) => Err(AppError::PdfiumLibrary(format!(
            "{name} is missing from this build of {LIBRARY_NAME}; the library and vendor/include \
             should both be Pdfium {VENDORED_VERSION}"
        ))),
    }
}

#[cfg(test)]
mod tests;
