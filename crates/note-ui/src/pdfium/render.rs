//! Pdfium's progressive render: a job that owns a page and a bitmap, and stops on a budget.
//!
//! ## Why progressive rather than one call
//!
//! A full-quality page at the top of the app's quality ladder costs tens of milliseconds — a
//! measured 17 ms at 2880 px wide and 67 ms at 5760. Synchronous, that is a frame that never
//! arrives; sliced by [`RenderJob::advance`] with a few-millisecond budget, it is the same work
//! spread over a few pump wakes, with the frames in between showing the rung that is already
//! cached. `NeedToPauseNow` is what makes the slices real: Pdfium asks it between the pieces of a
//! page, so a slice ends when its budget does rather than when the page does.
//!
//! Cancellation follows from the slicing, and needs no flag of its own: the app owns the job, and a
//! render only runs *inside* an `advance` call — so a view that has moved on simply never advances
//! again and drops the job, which is where Pdfium releases the page and the unfinished bitmap.
//!
//! ## Every handle has one owner
//!
//! The job owns the page (through a [`Page`], which keeps the document alive as well), the bitmap
//! and the pause interface. Dropping the job closes the render, destroys the bitmap, closes the
//! page, and only then releases the document — in that order. The explicit `FPDF_RenderPage_Close`
//! is not decoration: Pdfium keeps resources for a progressive render until it is called, whether
//! the render finished or was abandoned, and a job that skipped it would leak them on every
//! cancelled zoom.
//!
//! ## SAFETY: module-wide
//!
//! Every `unsafe` block here is one call through `super::api` on a handle this module owns, and each
//! rests on the invariant stated in [`super::api`]: *the handle is the one Pdfium returned for this
//! object, it has not been closed, and it outlives the call.* The paragraph above is why: the job
//! owns the page, the bitmap and the pause interface, and its `Drop` closes them in the order that
//! keeps the document last.
//!
//! The external bitmap storage lives through close and destruction, even
//! across multiple calls to Start and Continue.

pub use crate::ink_layer::PageFormat as Format;
use crate::ink_layer::{PageImage, PageLayout};
use std::ffi::c_int;
use std::time::{Duration, Instant};

use super::api::{api, FpdfBitmap, Pause};
use super::document::{Document, Page};
use crate::error::{AppError, Result};
use crate::pages::Quarters;

/// What one call to [`RenderJob::advance`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// The slice ended on its budget. Call `advance` again to carry on.
    Unfinished,
    /// The page is complete and can be taken with [`RenderJob::into_image`].
    Finished,
    /// Pdfium refused, or the render failed. The message says which.
    Failed(String),
}

/// Pdfium's progressive status codes, from `fpdf_progressive.h`.
const RENDER_TO_BE_CONTINUED: c_int = 1;
/// The page is fully rendered.
const RENDER_DONE: c_int = 2;
/// The render failed and cannot be continued.
const RENDER_FAILED: c_int = 3;

/// The two Pdfium calls a slice can be, named so that a failure says which one it was.
const CALL_START: &str = "FPDF_RenderPageBitmap_Start";
/// Every slice after the first.
const CALL_CONTINUE: &str = "FPDF_RenderPage_Continue";

/// Draw the page's own annotations into the bitmap.
const RENDER_ANNOTATIONS: c_int = 1;
/// FPDF_RENDER_LIMITEDIMAGECACHE bounds decoded source images on illustrated pages.
const LIMITED_IMAGE_CACHE: c_int = 0x200;

/// Pdfium's bitmap formats, as `FPDFBitmap_*` defines them.
const BITMAP_GRAY: c_int = 1;
/// Blue-green-red-alpha, the format GPUI's renderer uploads.
const BITMAP_BGRA: c_int = 4;

/// Refuse unreasonably large dimensions before allocating a raster.
const MAX_BITMAP_BYTES: u64 = 512 * 1024 * 1024;

/// What `NeedToPauseNow` reads: when this slice of work is over.
///
/// A single field behind a single pointer on purpose: the callback cannot allocate, cannot block,
/// and has to answer from one load, because it runs inside Pdfium's render loop.
struct Control {
    /// The moment this slice of work is over.
    deadline: Instant,
}

/// The callback Pdfium calls between the pieces of a page.
unsafe extern "C" fn need_to_pause_now(pause: *mut Pause) -> c_int {
    if pause.is_null() {
        return 0;
    }

    let pause = unsafe { &mut *pause };
    if pause.user.is_null() {
        return 0;
    }

    let control = unsafe { &*(pause.user as *const Control) };
    if Instant::now() >= control.deadline {
        1
    } else {
        0
    }
}

/// PDFium borrows this allocation until bitmap_destroy, including between
/// slices and while closing a failed or cancelled job.
struct Bitmap {
    handle: FpdfBitmap,
    layout: PageLayout,
    pixels: Vec<u8>,
}

impl Bitmap {
    fn new(width: c_int, height: c_int, format: Format) -> Option<Self> {
        let api = api().ok()?;
        let layout = PageLayout::new(width.try_into().ok()?, height.try_into().ok()?, format)?;
        let stride = c_int::try_from(layout.stride).ok()?;
        let code = match format {
            Format::Bgra => BITMAP_BGRA,
            Format::Grayscale => BITMAP_GRAY,
        };
        // Both native formats use all ones for opaque white paper.
        let len = layout.stride * layout.height;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).ok()?;
        pixels.resize(len, 0xff);
        // SAFETY: layout checks row stride and total size. No operation resizes
        // or reads the buffer while PDFium can write to this bitmap.
        let handle = unsafe {
            (api.bitmap_create_ex)(width, height, code, pixels.as_mut_ptr().cast(), stride)
        };
        if handle.is_null() {
            return None;
        }
        Some(Self {
            handle,
            layout,
            pixels,
        })
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        if let Ok(api) = api() {
            // SAFETY: the job closes the render before this field is dropped.
            // The external pixels remain allocated until this call returns.
            unsafe { (api.bitmap_destroy)(self.handle) }
        }
    }
}

enum State {
    /// Nothing has been rendered yet.
    Ready,
    /// Pdfium returned "continue"; another `advance` carries on.
    InProgress,
    /// The page is complete.
    Finished,
    /// The render failed, with the sentence to repeat.
    Failed(String),
}

/// A page being rendered in pieces.
///
/// The job owns everything Pdfium needs between calls — the page, the bitmap, and the pause
/// interface — and hands the finished pixels over exactly once. Dropping it abandons a render that
/// has not finished, which is what makes cancellation cheap: Pdfium's render close, bitmap destructor
/// and page close release the partial work, and no further `Continue` call has to be made.
///
/// It holds the page through a [`Page`], which in turn owns the document: a job can outlive the
/// [`Document`] value it was made from, and that is what lets the app store the two in one struct
/// without a self-referential lifetime.
pub struct RenderJob {
    /// The bitmap the page is rendered into.
    ///
    /// Declared before the page on purpose: Rust drops fields in declaration order, and a
    /// progressive render's bitmap has to go before the page it belongs to.
    bitmap: Bitmap,
    /// The page being rendered, and the document that owns it.
    page: Page,
    /// What the pause callback reads. Boxed, because its address is handed to Pdfium.
    control: Box<Control>,
    /// The pause interface itself. Boxed for the same reason.
    pause: Box<Pause>,
    /// The size of the bitmap, which is the size the page was asked to fill.
    size: (c_int, c_int),
    /// Which page of which document this is, for a failure that has to name them.
    ///
    /// The index is Pdfium's (zero-based) and the name is the document's own, kept as two values
    /// rather than as a borrow of the document: a job outlives the value the caller opened it from,
    /// and the failure sentence is written long after that.
    page_index: usize,
    page_name: String,
    /// The page's rotation, in quarter turns, as Pdfium wants it.
    rotation: c_int,
    /// The render flags: whether the page's own annotations are drawn in.
    flags: c_int,
    /// Whether `FPDF_RenderPageBitmap_Start` has been called.
    started: bool,
    /// Where the render has got to.
    state: State,
}

impl RenderJob {
    /// Prepares a job for one page at a target *bitmap width*.
    ///
    /// `turns` is the *reader's* turn, in quarter turns clockwise: how much the page is turned on top
    /// of the way the document draws it. A page's own `/Rotate` is the document's business and Pdfium
    /// applies it itself — to the size it reports for the page and to what it draws — so the sum is
    /// *not* what goes here. Handing it the sum would draw a `/Rotate 90` page upside down; the test
    /// `the_rotation_handed_to_pdfium_is_the_reader_s_turn` pins that down against a page that carries
    /// one.
    ///
    /// The bitmap is the page as it is *drawn*, so `width` is the width it is drawn at: a page the
    /// reader has turned is the other way round, and the height follows from that shape. The document's
    /// size for the page already has its own `/Rotate` in it, so only the reader's turn is swapped for.
    pub fn new(
        document: &Document,
        index: usize,
        width: u32,
        turns: Quarters,
        format: Format,
        annotations: bool,
    ) -> Result<Self> {
        // Resolved first, so that a machine with no Pdfium says *that* rather than that the page was
        // not found: the lookup below would fail on a missing library for the same shape of reason.
        api()?;

        let (point_width, point_height) = document.page_point_size(index).ok_or_else(|| {
            // No `FPDF_GetLastError` here: the header defines it for the *document* loaders, and a
            // page-size lookup that failed says only that the page is not there. The count beside it
            // is what makes the sentence useful, and it is a number Pdfium is willing to give.
            AppError::Pdf(format!(
                "page {} of {} was not found: it has {} pages",
                index + 1,
                document.name(),
                document.page_count()
            ))
        })?;

        // Which way up it is drawn: the shape the document reports for the page — its own `/Rotate` is
        // already in it — or that shape on its side. Nothing is normalised before this, and nothing
        // needs to be: [`Quarters`] is one of the four turns and cannot be any other number, so a
        // rotation read from a damaged note could never have become a value Pdfium's API does not
        // define.
        let (shown_width, shown_height) = if turns.swaps_axes() {
            (point_height, point_width)
        } else {
            (point_width, point_height)
        };

        let width = width.max(1) as f32;
        let scale = width / shown_width.max(1.0);

        let pixel_width = width.round().max(1.0);
        let pixel_height = (shown_height * scale).round().max(1.0);

        // A page larger than Pdfium's integer coordinates, or one that would allocate a bitmap no
        // reader could use, is refused before anything is allocated.
        if !pixel_width.is_finite()
            || !pixel_height.is_finite()
            || pixel_width > c_int::MAX as f32
            || pixel_height > c_int::MAX as f32
        {
            return Err(AppError::Pdf(format!(
                "page {} of {} is too large to render at this size ({width} px wide)",
                index + 1,
                document.name()
            )));
        }

        let pixel_width = pixel_width as c_int;
        let pixel_height = pixel_height as c_int;
        let bytes = pixel_width as u64 * pixel_height as u64 * 4;

        if bytes > MAX_BITMAP_BYTES {
            return Err(AppError::Pdf(format!(
                "a {pixel_width}×{pixel_height} page is too large to render ({} MB of pixels)",
                bytes / (1024 * 1024)
            )));
        }

        let page = Page::load(document, index).ok_or_else(|| {
            // The same rule as the size lookup above: a page that will not load is reported as that,
            // with its number and the document's name, and with no error code the header never
            // promised for this call.
            AppError::Pdf(format!(
                "page {} of {} could not be loaded",
                index + 1,
                document.name()
            ))
        })?;

        // One bitmap format or the other, asked for directly: Pdfium renders the grayscale
        // conversion itself, which is better and cheaper than doing it to a colour bitmap after.
        let bitmap = Bitmap::new(pixel_width, pixel_height, format).ok_or_else(|| {
            AppError::Pdf(format!(
                "a {pixel_width}×{pixel_height} bitmap could not be allocated for page {}",
                index + 1
            ))
        })?;

        let control = Box::new(Control {
            deadline: Instant::now(),
        });

        let pause = Box::new(Pause {
            version: 1,
            need_to_pause_now: Some(need_to_pause_now),
            user: &*control as *const Control as *mut _,
        });

        Ok(RenderJob {
            bitmap,
            page,
            control,
            pause,
            size: (pixel_width, pixel_height),
            page_index: index,
            page_name: document.name().to_owned(),
            rotation: turns.turns() as c_int,
            flags: LIMITED_IMAGE_CACHE | if annotations { RENDER_ANNOTATIONS } else { 0 },
            started: false,
            state: State::Ready,
        })
    }

    /// Renders for up to `budget`, then stops.
    ///
    /// A budget of zero renders nothing and answers [`Progress::Unfinished`] without calling Pdfium
    /// at all. The pause callback would end the slice at the first piece of work anyway, but only
    /// *after* Pdfium had been entered and had done that first piece — a parse, a resource load, a
    /// page's worth of setup — which is work the caller said it had no time for. The check is here
    /// rather than in the callback because the callback cannot see the budget, only the deadline.
    ///
    /// A finished job answers [`Progress::Finished`] for as long as it is asked, and a failed one
    /// repeats its failure: `advance` never restarts work whose answer is already in hand.
    pub fn advance(&mut self, budget: Duration) -> Progress {
        // The terminal answers first, and then the budget: a job that has finished is finished
        // whatever it is asked, and one that is given no time is not entered at all.
        match &self.state {
            State::Finished => return Progress::Finished,
            State::Failed(message) => return Progress::Failed(message.clone()),
            State::Ready | State::InProgress => {}
        }

        if budget.is_zero() {
            return Progress::Unfinished;
        }

        let Ok(api) = api() else {
            let message = String::from("the Pdfium library is not available");
            self.state = State::Failed(message.clone());
            return Progress::Failed(message);
        };

        let now = Instant::now();
        self.control.deadline = now
            .checked_add(budget)
            .unwrap_or_else(|| now + Duration::from_secs(60));

        // Which call this slice was, so a failure can name it: `Start` is the call that sets a render
        // up and `Continue` is every one after it, and a page that fails on the first is a different
        // bug from one that fails half-way through.
        let (call, status) = if self.started {
            let status = unsafe { (api.render_continue)(self.page.handle(), &mut *self.pause) };

            (CALL_CONTINUE, status)
        } else {
            self.started = true;
            let status = unsafe {
                (api.render_start)(
                    self.bitmap.handle,
                    self.page.handle(),
                    0,
                    0,
                    self.size.0,
                    self.size.1,
                    self.rotation,
                    self.flags,
                    &mut *self.pause,
                )
            };

            (CALL_START, status)
        };

        match status {
            RENDER_DONE => {
                self.state = State::Finished;
                Progress::Finished
            }
            RENDER_TO_BE_CONTINUED => {
                self.state = State::InProgress;
                Progress::Unfinished
            }
            // A failed render is *not* looked up in `FPDF_GetLastError`. That function is only
            // defined for the calls whose header says so — the document and page loaders, and the
            // page-size and text lookups — and reading it after a render answers whatever the last
            // such call left behind, or nothing at all. What a render failure can honestly say is
            // which call failed and what it returned, which is what this names.
            RENDER_FAILED => {
                let message = self.failure(call, RENDER_FAILED, "Pdfium could not render the page");
                self.state = State::Failed(message.clone());
                Progress::Failed(message)
            }
            other => {
                let message = self.failure(
                    call,
                    other,
                    "Pdfium returned a status a progressive render does not define",
                );
                self.state = State::Failed(message.clone());
                Progress::Failed(message)
            }
        }
    }

    /// The sentence a failed render is reported with: the page, the size, the call and its status.
    ///
    /// The four things that make a screenful of log useful when a PDF will not draw: which page of
    /// which document, how large it was being drawn, whether it was the `Start` call or a
    /// `Continue`, and the number Pdfium answered with. Deliberately no `FPDF_GetLastError` — that
    /// function is documented only for the calls that name it, and a renderer is not one (see
    /// [`Self::advance`]).
    fn failure(&self, call: &str, status: c_int, what: &str) -> String {
        format!(
            "{what}: page {} of {}, drawn at {}×{} px, failed in {call} with status {status}",
            self.page_index + 1,
            self.page_name,
            self.size.0,
            self.size.1
        )
    }

    /// Move the original allocation into the cache. Close the progressive
    /// render and destroy its bitmap before exposing any bytes to the caller.
    pub fn into_image(mut self) -> Option<PageImage> {
        if !matches!(self.state, State::Finished) {
            return None;
        }
        let layout = self.bitmap.layout;
        let pixels = std::mem::take(&mut self.bitmap.pixels);
        drop(self);
        PageImage::new(layout, pixels)
    }

    #[cfg(test)]
    pub fn pixels(&self) -> Option<(u32, u32, &[u8])> {
        if !matches!(self.state, State::Finished) {
            return None;
        }
        Some((self.size.0 as u32, self.size.1 as u32, &self.bitmap.pixels))
    }
}

impl Drop for RenderJob {
    fn drop(&mut self) {
        let Ok(api) = api() else {
            return;
        };

        // Pdfium holds resources for a progressive render until this call, whether the page
        // finished or is being abandoned. It goes before the bitmap and page are destroyed; those
        // are fields, and Rust drops them after this method returns.
        if self.started {
            unsafe { (api.render_page_close)(self.page.handle()) };
        }
    }
}

#[cfg(test)]
mod tests;
