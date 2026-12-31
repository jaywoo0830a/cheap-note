//! The parts of Pdfium that belong to a document: its bytes, its pages, its outline, and its text.
//!
//! ## A document owns the bytes Pdfium reads
//!
//! `FPDF_LoadMemDocument64` does not copy the buffer it is given: Pdfium reads the file from that
//! memory for as long as the document is open. [`DocumentInner`] therefore keeps the bytes beside
//! the handle, and closes the handle before the vector is freed.
//!
//! ## A page keeps its document alive
//!
//! A page handle belongs to a document, and closing the document underneath it leaves Pdfium with
//! a pointer it must not use. [`Page`] holds an `Arc` clone of the document's inner state, so this
//! is a fact of the types rather than a rule every caller has to remember: a page — and the render
//! job that owns one — cannot outlive the document it came from. This is what lets the app keep a
//! job and its document in one struct without a self-referential lifetime.
//!
//! ## Text and outline are copies, not handles
//!
//! Both readers release every Pdfium handle before returning: what comes back is plain Rust data.
//! That is deliberate. A page's chars are read when the page is turned to, and an outline is read
//! when the document is opened, so neither may hold a handle across frames — and a caller cannot
//! accidentally keep one alive.
//!
//! ## SAFETY: module-wide
//!
//! Almost every `unsafe` block here is one call through `super::api` on a handle this module owns,
//! and all of them rest on the invariant stated in [`super::api`]: *the handle is the one Pdfium
//! returned for this object, it has not been closed, and it outlives the call.* The three types
//! above are what keep it —
//!
//! * `DocumentInner::handle` is closed once, by its own `Drop`, and nothing else closes it;
//! * `Page::handle` belongs to a `Page` that holds an `Arc` of the document's inner state, so the
//!   document outlives every page and the page closes its handle in its own `Drop`;
//! * the outline and text walkers take scratch handles from Pdfium and release each one before the
//!   iteration moves on, so no handle outlives the loop that made it.
//!
//! Two blocks need more than that and say so themselves: the `load_memory_document` call, whose
//! buffer belongs to a field the type keeps, and the `from_raw_parts` over that buffer.

use std::ffi::{c_int, c_ulong};
use std::marker::PhantomData;
use std::sync::Arc;

use super::api::{api, FpdfAction, FpdfBookmark, FpdfDest, FpdfDocument, FpdfPage, SizeF};
use crate::error::{AppError, Result};
use note_format::mapped::MappedBytes;

/// Pdfium's `PDFACTION_GOTO`: an action that jumps to a destination in this document.
///
/// The other kinds — a URI, a file, another document — are the ones an outline entry can carry and
/// this app cannot follow, and they are why an entry's page is an `Option`.
const ACTION_GOTO: c_ulong = 1;

/// How deep an outline is followed.
///
/// A real table of contents is two or three levels; a malformed file can describe a tree that never
/// ends, and Pdfium's own documentation puts the handling of circular bookmark references on the
/// caller. A cap is therefore not a formatting opinion — it is what keeps a broken document from
/// being an unbounded walk.
const OUTLINE_DEPTH: usize = 32;

/// How many entries an outline may hold, across the whole tree.
///
/// The second bound on the same walk: depth catches a cycle that goes *down*, and this catches one that
/// goes *sideways* — a sibling chain that loops, or a file that simply describes a hundred thousand
/// entries. A table of contents larger than this is not a table of contents.
const OUTLINE_ENTRIES: usize = 4096;

/// The most bytes a single outline title may occupy, including its UTF-16 terminator.
///
/// A title is a line in a list, not a document of its own. The cap is generous enough for a chapter
/// heading in any language, and it keeps a malformed length field from becoming an allocation the
/// size of the file.
const OUTLINE_TITLE_BYTES: c_ulong = 64 * 1024;

/// One entry of a document's outline: the table of contents the document itself carries.
///
/// A tree rather than a list, because that is what a table of contents is: chapters with sections under
/// them, and the depth is the document's meaning rather than a formatting choice. The app draws it
/// indented and flattened (see [`outline`](mod@crate::outline)), which is the one thing this type does not do for
/// itself.
///
/// `page` is `None` for an entry this app cannot follow: one that opens a link, a file, or a destination
/// in another document. Such an entry is still *kept* — it is a line of the document's own contents, and
/// dropping it would quietly shorten what the document says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutlineEntry {
    /// The title the document gives the entry, in its own words.
    pub title: String,
    /// The page of *this* document the entry opens, when it opens one.
    pub page: Option<usize>,
    /// What is nested under it, in the document's order.
    pub children: Vec<OutlineEntry>,
}

/// An open PDF document, and the bytes it was opened from.
///
/// Cloning the outer value is not offered: one document is one Pdfium handle, shared only with the
/// pages and render jobs that keep it alive internally.
pub struct Document {
    /// Shared with every [`Page`] the document hands out, so a page cannot outlive the document.
    inner: Arc<DocumentInner>,
}

/// The state that must live exactly as long as Pdfium's document handle.
pub(super) struct DocumentInner {
    /// The handle Pdfium handed out.
    handle: FpdfDocument,
    /// The name to show for it.
    name: String,
    /// The bytes the document was opened from, held for as long as the handle lives.
    ///
    /// Underscored because nothing in this crate *reads* it: it is not a cache, it is the storage
    /// Pdfium reads from in place. Dropping it while the document is open would leave Pdfium
    /// reading freed memory, which is why it is a field of the inner state rather than a local.
    ///
    /// A mapping rather than a `Vec` when it came from a note — see [`MappedBytes`], which is where
    /// the reason for that lives.
    _buffer: MappedBytes,
    /// Pdfium is not thread-safe, and a handle is only meaningful on the thread that made it.
    ///
    /// A raw pointer would already make this type `!Send` and `!Sync`; the marker states the
    /// reason in one place, so a future field cannot accidentally make it movable.
    _not_send_or_sync: PhantomData<*mut ()>,
}

impl Drop for DocumentInner {
    fn drop(&mut self) {
        if let Ok(api) = api() {
            unsafe { (api.close_document)(self.handle) }
        }
    }
}

impl Document {
    /// Opens a document from bytes read elsewhere.
    ///
    /// The bytes are moved into the document rather than copied: Pdfium reads them in place for as long
    /// as the handle is open, and the app already has exactly one owned copy. Coming from a note they
    /// are a **mapping** rather than a heap buffer (see [`MappedBytes`]), which is what lets closing the
    /// note give the memory back to the machine.
    pub fn open(name: String, bytes: MappedBytes) -> Result<Self> {
        let api = api()?;

        if bytes.is_empty() {
            return Err(AppError::Pdf(format!("{name} is empty")));
        }

        let handle = unsafe {
            (api.load_memory_document)(bytes.as_ptr().cast(), bytes.len(), std::ptr::null())
        };

        if handle.is_null() {
            // The one place an error code is worth asking for: the header names `FPDF_GetLastError`
            // for the *document loaders*, so a code read here is the code for *this* failure. Read
            // immediately, because the next Pdfium call may well overwrite it.
            return Err(AppError::Pdf(format!(
                "{name} could not be read ({})",
                super::api::error_name(unsafe { (api.last_error)() })
            )));
        }

        // The `Arc` is a lifetime handle, not a thread-sharing one: it exists so a page can keep
        // its document open, and the inner value is deliberately `!Send` because Pdfium is not
        // thread-safe. Clippy reads `Arc` as "shared between threads" and warns; that is the
        // property this code is avoiding on purpose.
        #[allow(clippy::arc_with_non_send_sync)]
        let inner = Arc::new(DocumentInner {
            handle,
            name,
            _buffer: bytes,
            _not_send_or_sync: PhantomData,
        });

        Ok(Document { inner })
    }

    /// The name to show for the document.
    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// How many pages the document has.
    pub fn page_count(&self) -> usize {
        self.inner.page_count()
    }

    /// A page's own size in PDF points, without loading it.
    pub fn page_point_size(&self, index: usize) -> Option<(f32, f32)> {
        self.inner.page_point_size(index)
    }

    /// A page's rotation, in quarter turns clockwise.
    ///
    /// Loading the page to ask is the only way Pdfium offers: the rotation belongs to the page
    /// object, not to the document's page table.
    #[cfg(test)]
    pub fn page_rotation(&self, index: usize) -> u8 {
        let Ok(api) = api() else {
            return 0;
        };
        let Some(page) = Page::load(self, index) else {
            return 0;
        };

        unsafe { (api.page_rotation)(page.handle()) }.clamp(0, 3) as u8
    }

    /// The document's outline — the table of contents it carries — as a tree.
    ///
    /// Read once, when the document is opened, rather than when the app asks: an outline is a few dozen
    /// titles and page numbers, walking it is a handful of calls into Pdfium, and asking for it on a
    /// frame (which is when the app wants it) is exactly the kind of work a frame must not do. It is
    /// also read from the *document*, so it needs no page handles and survives any render in flight.
    ///
    /// A document with no outline answers with nothing, which is the common case and not a failure: most
    /// PDFs have no contents. An entry that points out of the document is kept with no page (see
    /// [`OutlineEntry`]), and the walk is bounded twice: Pdfium hands out circular references as easily
    /// as it hands out titles, and the caller is the one who has to notice.
    pub fn outline(&self) -> Vec<OutlineEntry> {
        self.inner.outline()
    }

    /// One more owner of the same document, for a page to keep alive.
    ///
    /// Private and infallible: it is the `Arc` clone, not a second Pdfium handle. A page holds one
    /// of these so that pdfium's page handle can never outlive its document.
    fn shared(&self) -> Self {
        Document {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl DocumentInner {
    /// How many pages the document has.
    pub(super) fn page_count(&self) -> usize {
        match api() {
            Ok(api) => unsafe { (api.page_count)(self.handle) }.max(0) as usize,
            Err(_) => 0,
        }
    }

    /// A page's own size in PDF points, without loading it.
    pub(super) fn page_point_size(&self, index: usize) -> Option<(f32, f32)> {
        let api = api().ok()?;
        let index = c_int::try_from(index).ok()?;

        let mut size = SizeF::default();
        let ok = unsafe { (api.page_size)(self.handle, index, &mut size) };

        (ok != 0
            && size.width.is_finite()
            && size.height.is_finite()
            && size.width > 0.0
            && size.height > 0.0)
            .then_some((size.width, size.height))
    }

    /// The document's outline, as a tree.
    fn outline(&self) -> Vec<OutlineEntry> {
        let Ok(api) = api() else {
            return Vec::new();
        };

        let mut budget = OUTLINE_ENTRIES;
        unsafe { outline_children(api, self.handle, std::ptr::null_mut(), 0, &mut budget) }
    }
}

/// An open page, kept alive by the document it belongs to.
///
/// Private to this module and the renderer: a caller gets a page by asking [`Document`] for
/// something — text, rotation, pixels — and the handle is closed before the answer is returned, or
/// owned by a [`RenderJob`](super::RenderJob) that closes it when the job ends.
pub(super) struct Page {
    /// Not read: the document is held so that the page handle cannot outlive it. Pdfium's API is
    /// explicit that page handles belong to their document.
    _document: Document,
    /// The page handle.
    handle: FpdfPage,
}

impl Page {
    /// Loads one page, keeping the document that owns it alive.
    ///
    /// `None` means Pdfium would not load the page: an index past the end, or a page object a
    /// damaged file describes but cannot open. The caller decides whether that is an empty answer
    /// (a rotation of zero, no text) or an error (a render that was asked for).
    pub(super) fn load(document: &Document, index: usize) -> Option<Self> {
        let api = api().ok()?;
        let index = c_int::try_from(index).ok()?;
        let handle = unsafe { (api.load_page)(document.inner.handle, index) };

        if handle.is_null() {
            return None;
        }

        Some(Page {
            _document: document.shared(),
            handle,
        })
    }

    /// The handle this page owns.
    pub(super) fn handle(&self) -> FpdfPage {
        self.handle
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        if let Ok(api) = api() {
            unsafe { (api.close_page)(self.handle) }
        }
    }
}

/// One level of the outline: the children of `parent`, and everything below them.
///
/// `parent` is null at the top, which is how Pdfium spells "the first top-level entry". The budget is
/// shared across the whole walk rather than per level, so a tree that is wide *and* deep cannot get
/// around it.
unsafe fn outline_children(
    api: &super::api::Api,
    document: FpdfDocument,
    parent: FpdfBookmark,
    depth: usize,
    budget: &mut usize,
) -> Vec<OutlineEntry> {
    let mut entries = Vec::new();
    if depth >= OUTLINE_DEPTH {
        return entries;
    }

    let mut node = unsafe { (api.bookmark_first_child)(document, parent) };
    while !node.is_null() && *budget > 0 {
        *budget -= 1;

        let title = unsafe { bookmark_title(api, node) };
        let page = unsafe { bookmark_page(api, document, node) };
        let children = unsafe { outline_children(api, document, node, depth + 1, budget) };

        entries.push(OutlineEntry {
            title,
            page,
            children,
        });

        node = unsafe { (api.bookmark_next_sibling)(document, node) };
    }

    entries
}

/// One entry's title.
///
/// Pdfium answers in UTF-16LE with the length in *bytes*, including the terminating NUL, and it answers
/// that length whether or not a buffer is handed over — so the title is measured first and collected
/// second, which is what keeps a fixed-size buffer from truncating a long chapter name. The measured
/// length is capped: a title is one line of a list, and a malformed file must not turn its length into
/// an allocation the size of the file.
unsafe fn bookmark_title(api: &super::api::Api, bookmark: FpdfBookmark) -> String {
    let bytes = unsafe { (api.bookmark_title)(bookmark, std::ptr::null_mut(), 0) };
    if bytes == 0 {
        return String::new();
    }

    // The length is a byte count of UTF-16 code units plus a terminator, and a malformed file may make
    // it odd: rounded up, because the buffer has to hold what Pdfium is about to write into it.
    let bytes = bytes.min(OUTLINE_TITLE_BYTES);
    let mut buffer = vec![0u16; bytes.div_ceil(2) as usize];
    let written = unsafe {
        (api.bookmark_title)(
            bookmark,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 2) as c_ulong,
        )
    };

    // Trimming the terminator rather than sizing around it: the two lengths can disagree, and the one
    // that says how much was written is the one to trust. A title with a NUL in the middle keeps it —
    // this only trims the end.
    let units = (written as usize / 2).min(buffer.len());
    buffer.truncate(units);

    while buffer.last() == Some(&0) {
        buffer.pop();
    }

    String::from_utf16_lossy(&buffer)
}

/// The page an entry opens, when it opens one of this document's own pages.
///
/// Two ways to say the same thing, and a table of contents uses both: an entry can carry a
/// *destination*, or an *action* that has one inside it (a link out of the document is the other kind of
/// action, and it is what makes this an `Option`). A destination that resolves to no page — a name that
/// is not in the document, a file that has been edited since its contents were written — is answered the
/// same way, as no page, rather than as page zero.
unsafe fn bookmark_page(
    api: &super::api::Api,
    document: FpdfDocument,
    bookmark: FpdfBookmark,
) -> Option<usize> {
    let dest: FpdfDest = unsafe { (api.bookmark_dest)(document, bookmark) };

    let dest = if dest.is_null() {
        let action: FpdfAction = unsafe { (api.bookmark_action)(bookmark) };
        if action.is_null() || unsafe { (api.action_type)(action) } != ACTION_GOTO {
            return None;
        }

        unsafe { (api.action_dest)(document, action) }
    } else {
        dest
    };

    if dest.is_null() {
        return None;
    }

    let index = unsafe { (api.dest_page_index)(document, dest) };
    (index >= 0).then_some(index as usize)
}
