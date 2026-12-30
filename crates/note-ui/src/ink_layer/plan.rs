//! Track which part of a page a renderer can reuse across frames.
//!
//! The renderer owns the drawing and reports when it has rebuilt or extended it.
//! Planning needs only the canvas description, never a graphics device.

use std::sync::{Arc, Weak};

use note_format::ink::{Bounds, Stroke};

use super::{Canvas, Ink};
use crate::ink::{InkChange, StrokeId};
use crate::paint::finite_or_one;

#[cfg(test)]
mod tests;

/// Metadata for the finished ink on one surface. Reset it when the drawing is lost.
#[derive(Default)]
pub struct InkState {
    built: Option<BuiltInk>,
}

struct BuiltInk {
    source: Weak<Vec<Arc<Stroke>>>,
    delta: DeltaState,
    coverage: Bounds,
    paint: Paint,
}

impl InkState {
    /// Check whether the stored drawing still represents this page.
    pub fn plan(&self, canvas: &Canvas) -> InkPlan {
        let Some(built) = &self.built else {
            return InkPlan::Rebuild(Demotion::Cold);
        };
        match decide(canvas, &built.delta, built.coverage, &built.paint) {
            // Revisions are local to each page. A weak reference keeps the
            // allocation identifiable without keeping a closed page alive.
            InkPlan::Reuse if built.source.as_ptr() != Arc::as_ptr(&canvas.ink.strokes) => {
                InkPlan::Rebuild(Demotion::Gap)
            }
            plan => plan,
        }
    }

    /// Begin a full build and return the paper bounds the renderer must cover.
    pub fn rebuild(&mut self, canvas: &Canvas) -> Bounds {
        let coverage = cull_of(canvas.ink.visible);
        self.built = Some(BuiltInk {
            source: Arc::downgrade(&canvas.ink.strokes),
            delta: DeltaState::of(canvas),
            coverage,
            paint: Paint::of(&canvas.ink),
        });
        coverage
    }

    /// Advance after an [`InkPlan::Append`]. The original culling region stays
    /// fixed even when the view has moved since the full build.
    pub fn append(&mut self, canvas: &Canvas) -> (usize, Bounds) {
        let built = self
            .built
            .as_mut()
            .expect("append requires a previous build");
        let index = built.delta.covered;
        built.source = Arc::downgrade(&canvas.ink.strokes);
        built.delta = DeltaState::of(canvas);
        (index, built.coverage)
    }
}

// Cover an extra half screen on each side to allow panning without a rebuild.
const CULL_SPAN: f32 = 0.5;

fn cull_of(visible: Bounds) -> Bounds {
    let (width, height) = visible.size();
    visible.grown(width * CULL_SPAN, height * CULL_SPAN)
}

fn fits(visible: Bounds, built_for: Bounds) -> bool {
    visible.within(built_for)
}

/// Selection and drag changes can affect a drawing without changing its revision.
/// Empty masks all draw alike, even when they came from different frames.
#[derive(Debug, PartialEq, Eq)]
enum Paint {
    Nothing,
    Selected {
        mask: Arc<Vec<bool>>,
        tint: [u32; 4],
        offset: [u32; 2],
    },
}

impl Paint {
    fn of(ink: &Ink) -> Self {
        let Some(tint) = ink.selection else {
            return Self::Nothing;
        };
        if ink.lasso.is_none() && !ink.selected.iter().any(|flag| *flag) {
            return Self::Nothing;
        }
        Self::Selected {
            mask: Arc::clone(&ink.selected),
            tint: colour_key(tint),
            offset: [ink.offset.0.to_bits(), ink.offset.1.to_bits()],
        }
    }
}

// A stable comparison key even if a theme supplies a NaN.
fn colour_key(colour: gpui_kit::Hsla) -> [u32; 4] {
    [colour.h, colour.s, colour.l, colour.a]
        .map(|number| if number.is_nan() { f32::NAN } else { number }.to_bits())
}

/// Work required to bring finished ink up to date.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InkPlan {
    /// The page is the one below, at the same rung, the same way up, and still inside the build.
    Reuse,
    /// The page is the one below plus one stroke at its end.
    Append,
    /// Every triangle has to be made again, and this names why ([`Demotion`]).
    Rebuild(Demotion),
}

/// A single verified tail insertion can extend the drawing. Any gap
/// could hide an erase, so the next build must read the full page.
fn decide(canvas: &Canvas, state: &DeltaState, built_for: Bounds, painted: &Paint) -> InkPlan {
    let ink = &canvas.ink;

    // The detail or the turn moved: every triangle is stale, whatever the edit was.
    if state.detail != detail_of(ink) {
        return InkPlan::Rebuild(Demotion::Rung);
    }
    if state.rotation != u8::from(ink.rotation) {
        return InkPlan::Rebuild(Demotion::Rotation);
    }
    if state.paper != paper_of(canvas) {
        return InkPlan::Rebuild(Demotion::Paper);
    }

    // A moving lasso changes every sample. A completed selection can be reused.
    if ink.lasso.is_some() || *painted != Paint::of(ink) {
        return InkPlan::Rebuild(Demotion::Paint);
    }

    // The region the build covers has to still hold the screen, or the append would add a stroke nothing
    // can see and leave paper the view now shows with no triangles at all.
    if !fits(ink.visible, built_for) {
        return InkPlan::Rebuild(Demotion::Uncovered);
    }

    // The page is the one below: the same revision, the same strokes, and every one of them is already
    // drawn. A pan, a zoom that stayed inside a rung, a second frame of one edit.
    if state.revision == ink.edit && state.covered == ink.strokes.len() {
        return InkPlan::Reuse;
    }

    // The change has to follow the one that was applied: it takes the page this surface drew to the one
    // after it. A revision that is not the next one — or no delta at all for a page that moved — is a
    // change that went by unread, and what it did cannot be guessed: rebuild.
    let Some(delta) = ink.delta.as_ref() else {
        return InkPlan::Rebuild(Demotion::Gap);
    };
    if delta.before != state.revision || delta.before.wrapping_add(1) != ink.edit {
        return InkPlan::Rebuild(Demotion::Gap);
    }

    // And it has to be exactly one append at the end — the page's last stroke, where the page already
    // ended. Anything else — a removal, a stroke put back in the middle, a drag — moves ink the
    // triangles below were built from. A redo of an erase that lands in the middle is the case a count
    // alone let through: the page grew by one, but at a place the append path cannot reach.
    match delta.changes.as_slice() {
        [InkChange::Append { id, at }]
            if *at == state.covered
                && state.covered.checked_add(1) == Some(ink.strokes.len())
                && ink.strokes.last().map(StrokeId::of) == Some(*id) =>
        {
            InkPlan::Append
        }
        _ => InkPlan::Rebuild(Demotion::NotAnAppend),
    }
}

/// What this surface knows about the page it drew, without looking at it.
///
/// The explicit-rebuild design's state, and the thing that decides whether a frame costs anything:
///
/// * `revision` is the page's own edit count as of the last build. A frame whose page has the same
///   revision and a covering rectangle that still fits has nothing to do (see [`decide`]).
/// * `covered` is how many strokes at the front of the page the triangles below already are. An
///   append extends it; any other edit shortens it to the place the edit started.
/// * `detail` and `paper` are the two things the triangles are a function of *besides* the strokes.
///   A rung change or a page turn rebuilds every triangle, and no delta can avoid it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DeltaState {
    revision: u64,
    covered: usize,
    detail: u32,
    rotation: u8,
    paper: [u32; 2],
}

impl DeltaState {
    fn of(canvas: &Canvas) -> Self {
        DeltaState {
            revision: canvas.ink.edit,
            covered: canvas.ink.strokes.len(),
            detail: detail_of(&canvas.ink),
            rotation: canvas.ink.rotation.into(),
            paper: paper_of(canvas),
        }
    }
}

fn detail_of(ink: &Ink) -> u32 {
    ink.detail
        .unwrap_or_else(|| note_format::ink::detail_zoom(1.0).to_bits())
}

/// The paper's own shape, as bits: the triangles are baked in the paper's units, so a different paper is
/// a different set of triangles.
fn paper_of(canvas: &Canvas) -> [u32; 2] {
    let paper = canvas.ink.paper;
    [paper.0.to_bits(), paper.1.to_bits()]
}

/// Why the cached drawing needs a full build. These reasons also feed diagnostics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Demotion {
    /// Nothing to append to: the surface has never built this page.
    Cold,
    /// The page's revision is not the one after the last one seen: a change went by unread.
    Gap,
    /// The edit was not an append — a removal, a stroke put back in the middle, a drag, or an append
    /// that did not name the page's last stroke.
    NotAnAppend,
    /// The detail rung the zoom asks for moved, so every outline is stale whatever the edit was.
    Rung,
    /// The page was turned, so the mapping the triangles were baked through is not this one.
    Rotation,
    /// The paper's own shape changed: a page was read, or the sheet's units did.
    Paper,
    /// The view shows paper the build never covered.
    Uncovered,
    /// The stroke in hand, the selection or the lasso changed what is drawn.
    Paint,
}

/// Rotation from ink coordinates to the sheet, independent of pan and zoom.
pub struct Mapping {
    pub base: (f32, f32),
    pub step_x: (f32, f32),
    pub step_y: (f32, f32),
}

impl Mapping {
    pub fn of(canvas: &Canvas) -> Self {
        // The paper's origin and its two unit steps, turned the way the page is turned: the one
        // conversion, asked of the view rather than worked out here (see `InkTransform::basis`).
        let (base, step_x, step_y) = canvas.ink.transform().basis();

        Mapping {
            base,
            step_x,
            step_y,
        }
    }

    pub fn point(&self, [x, y]: [f32; 2], shift: (f32, f32)) -> (f32, f32) {
        let (x, y) = (x + shift.0, y + shift.1);
        let across = self.base.0 + x * self.step_x.0 + y * self.step_y.0;
        let down = self.base.1 + x * self.step_x.1 + y * self.step_y.1;

        (across, down)
    }

    /// Whether the map leaves a corner where it is, so a caller can skip the arithmetic entirely.
    ///
    /// The common page is unturned and unmoved: `drawn_of_paper` is the identity for no turns, so
    /// `base`/`step_x`/`step_y` are `(0,0)`, `(1,0)`, `(0,1)` and every corner is already the answer.
    /// A rebuild that asked `point` anyway would spend two multiplies and an add per axis per corner —
    /// about 11.5 million corners at 8 182 strokes — to compute a value it already had.
    pub fn is_identity(&self) -> bool {
        self.base == (0.0, 0.0) && self.step_x == (1.0, 0.0) && self.step_y == (0.0, 1.0)
    }
}

/// Map the rotated sheet to device pixels. The C layout allows a renderer to
/// supply the same two vectors directly to a shader.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Transform {
    pub scale: [f32; 2],
    pub shift: [f32; 2],
}

impl Transform {
    /// Window pixels as they are: the desk, the page's quad, the pen's mark — everything already placed.
    pub const WINDOW: Transform = Transform {
        scale: [1.0, 1.0],
        shift: [0.0, 0.0],
    };

    /// The sheet, where the view has put it and as large as it is drawn.
    pub fn of(canvas: &Canvas) -> Self {
        let scale = finite_or_one(canvas.scale);
        let ink = &canvas.ink;

        Transform {
            scale: [ink.zoom * scale, ink.zoom * scale],
            shift: [ink.origin.0 * scale, ink.origin.1 * scale],
        }
    }
}
