use super::*;

#[test]
fn revisions_are_local_to_a_page() {
    let page = crate::bench::page(3);
    let other = crate::bench::page(3);
    let mut state = InkState::default();
    assert_eq!(state.plan(&page), InkPlan::Rebuild(Demotion::Cold));
    state.rebuild(&page);
    assert_eq!(state.plan(&page.clone()), InkPlan::Reuse);
    assert_eq!(state.plan(&other), InkPlan::Rebuild(Demotion::Gap));
}

#[test]
fn an_append_preserves_the_original_coverage() {
    let mut page = crate::bench::page(3);
    let mut state = InkState::default();
    let coverage = state.rebuild(&page);
    let tail = Arc::clone(&page.ink.strokes[1]);
    let id = StrokeId::of(&tail);
    Arc::make_mut(&mut page.ink.strokes).push(tail);
    page.ink.delta = Some(crate::ink::PageDelta::new(
        page.ink.edit,
        vec![InkChange::Append { id, at: 3 }],
    ));
    page.ink.edit += 1;
    page.ink.visible = Bounds::new((10.0, 10.0), (20.0, 20.0));
    assert_eq!(state.plan(&page), InkPlan::Append);
    assert_eq!(state.append(&page), (3, coverage));
    assert_eq!(state.plan(&page), InkPlan::Reuse);
}

/// The region a build covers in these tests: the whole plane, so no view is ever outside it.
const COVERED: Bounds = Bounds::new(
    (f32::NEG_INFINITY, f32::NEG_INFINITY),
    (f32::INFINITY, f32::INFINITY),
);

/// An append is decided from numbers, not from a walk of the page, and every rebuild has a reason.
///
/// The design document's §5 wants each rebuild to say why it was allowed. This pins the decisions
/// themselves: a change that follows the last one and adds exactly one stroke at the end is an
/// append; the same page one revision out of step is a `Gap` — the case that must never be quietly
/// treated as an append, because the stroke that went by unread could have been an erase.
#[test]
fn an_append_is_decided_by_the_revision_and_the_change() {
    use crate::ink::{PageDelta, Stroke};
    use note_format::ink::InkPoint;
    use std::sync::Arc;

    let state = DeltaState {
        revision: 7,
        covered: 3,
        detail: note_format::ink::detail_zoom(1.0).to_bits(),
        rotation: 0,
        paper: [0, 0],
    };

    let mut canvas = Canvas::default();
    canvas.ink.visible = Bounds::new((10.0, 10.0), (400.0, 300.0));
    canvas.ink.edit = 8;
    // Both the page and the surface are at the same rung and the same way up, which is what an
    // append is decided on top of.
    canvas.ink.detail = Some(note_format::ink::detail_zoom(1.0).to_bits());
    canvas.ink.strokes = Arc::new(
        (0..4)
            .map(|_| Arc::new(Stroke::new(InkPoint::new(0.0, 0.0, 1.0), 0)))
            .collect(),
    );
    let id = StrokeId::of(&canvas.ink.strokes[3]);
    let covered = Bounds::new((0.0, 0.0), (800.0, 600.0));

    // `at` is the page's length *before* the change: the fourth stroke landed where three ended.
    canvas.ink.delta = Some(PageDelta::new(7, vec![InkChange::Append { id, at: 3 }]));
    assert_eq!(
        decide(&canvas, &state, covered, &Paint::Nothing),
        InkPlan::Append,
        "one stroke added at the end of the page is an append"
    );

    // The same new stroke, announced a place past where it landed. The count alone would let this
    // through; the append path fills `list[covered]`, which here is not the stroke the change named.
    canvas.ink.delta = Some(PageDelta::new(7, vec![InkChange::Append { id, at: 4 }]));
    assert_eq!(
        decide(&canvas, &state, covered, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::NotAnAppend),
        "an append whose `at` is not where the page ended is not the append path"
    );

    // An append that names some other stroke is the same: the page grew, but not by the stroke the
    // change says it did.
    canvas.ink.delta = Some(PageDelta::new(
        7,
        vec![InkChange::Append {
            id: StrokeId::of(&canvas.ink.strokes[0]),
            at: 3,
        }],
    ));
    assert_eq!(
        decide(&canvas, &state, covered, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::NotAnAppend),
        "an append must name the stroke that is actually last"
    );

    // The same page, but the change that arrived is not the one after the last: something went by
    // unread, and the surface cannot know whether it was this append or an erase.
    canvas.ink.delta = Some(PageDelta::new(5, vec![InkChange::Append { id, at: 3 }]));
    assert_eq!(
        decide(&canvas, &state, covered, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::Gap),
        "a revision that does not follow the last one is never an append"
    );

    // A page that moved with no change to say what it did cannot be appended to either.
    canvas.ink.delta = None;
    assert_eq!(
        decide(&canvas, &state, covered, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::Gap),
        "a page that changed without a delta is a gap, not an append"
    );

    // A transaction that adds more than one stroke is not the append path.
    canvas.ink.delta = Some(PageDelta::new(
        7,
        vec![
            InkChange::Append { id, at: 0 },
            InkChange::Append { id, at: 3 },
        ],
    ));
    assert_eq!(
        decide(&canvas, &state, covered, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::NotAnAppend),
        "a transaction that adds more than one stroke is not the append path"
    );

    // A selection that was not the one below changes what is baked, whatever the edit was. The frame
    // before it baked no selection, so the ink in hand has to be drawn a second time.
    canvas.ink.delta = Some(PageDelta::new(7, vec![InkChange::Append { id, at: 3 }]));
    canvas.ink.selected = Arc::new(vec![false, true, false, false]);
    canvas.ink.selection = Some(gpui_kit::Hsla::default());
    assert_eq!(
        decide(&canvas, &state, covered, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::Paint),
        "a selection re-bakes the ink in hand"
    );

    // The same selection on the next frame is what is already below: a selection standing still is one
    // compare of the mask's `Arc`, and drawing the page again would be the cost this exists to remove.
    // The page is the one that bake left: its change applied, its revision where the state says.
    canvas.ink.delta = None;
    canvas.ink.edit = state.revision;
    canvas.ink.strokes = Arc::new(canvas.ink.strokes[..state.covered].to_vec());
    let painted = Paint::of(&canvas.ink);
    assert_eq!(
        decide(&canvas, &state, covered, &painted),
        InkPlan::Reuse,
        "a selection that did not move asked for the ink to be drawn again"
    );
}

/// A scroll moves the paper and leaves the strokes exactly as they were, so the ink is *not* drawn
/// again: the triangles are in the paper's own units and the scroll is a [`Transform`]. That difference
/// is the whole of why scrolling stutters or does not — the triangles used to be in device pixels, and
/// every reading of a trackpad rebuilt them.
#[test]
fn a_scroll_is_a_transform_and_not_a_build() {
    let mut canvas = Canvas::default();
    let state = DeltaState::of(&canvas);
    let placed = Transform::of(&canvas);

    canvas.ink.origin = (0.0, -120.0);

    assert_eq!(
        decide(&canvas, &state, COVERED, &Paint::Nothing),
        InkPlan::Reuse,
        "a scroll asked for the ink to be drawn again"
    );
    assert!(
        placed.shift != Transform::of(&canvas).shift,
        "a scroll left the sheet where it was"
    );
}

/// A zoom is the same story, and so is the screen's own scale: how large the paper is drawn is the
/// transform. The *rung* a zoom asks for is another matter — a new one rebuilds every outline — so the
/// two are told apart by the detail the page reports, not by its size.
#[test]
fn a_zoom_is_a_transform_unless_it_crosses_a_rung() {
    let mut canvas = Canvas::default();
    let state = DeltaState::of(&canvas);
    let placed = Transform::of(&canvas);

    canvas.ink.zoom = 1.5;

    assert_eq!(
        decide(&canvas, &state, COVERED, &Paint::Nothing),
        InkPlan::Reuse,
        "a zoom asked for the ink to be drawn again"
    );
    assert!(
        placed.scale != Transform::of(&canvas).scale,
        "a zoom left the sheet its own size"
    );

    // The pump finished a rebuild for a larger rung: every outline is new, so every triangle is.
    canvas.ink.detail = Some(note_format::ink::detail_zoom(2.0).to_bits());
    assert_eq!(
        decide(&canvas, &state, COVERED, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::Rung),
        "a new detail left the ink alone"
    );
}

/// A turn of the page *is* a change to the ink: the paper's own units are turned with it, and every
/// triangle moves.
#[test]
fn a_turn_of_the_page_is_a_build() {
    let mut canvas = Canvas::default();
    let state = DeltaState::of(&canvas);

    canvas.ink.rotation = note_format::pages::Quarters::from_turns(1);
    assert_eq!(
        decide(&canvas, &state, COVERED, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::Rotation),
        "a turn left the ink alone"
    );
}

/// The other half: a frame that changed nothing needs nothing, so the ink is not rebuilt for being
/// asked twice — the page's triangles are tens of thousands of vertices. A reuse, not an append: the
/// page's length did not move, so there is no stroke to add.
#[test]
fn the_same_page_needs_nothing() {
    let canvas = Canvas::default();

    assert_eq!(
        decide(&canvas, &DeltaState::of(&canvas), COVERED, &Paint::Nothing),
        InkPlan::Reuse
    );
}

/// The transform places the paper exactly where the old mapping did: a point of the paper lands at
/// `(origin + drawn * zoom) * scale`, which is the arithmetic that drew the sheet when the triangles
/// were in device pixels. Baking them in the paper's units must not move anything.
#[test]
fn the_transform_lands_the_paper_where_the_mapping_did() {
    // Built in the initializer rather than field by field: `Canvas`'s `Default` is what a frame starts
    // from, and everything this needs is `scale`, a paper, a zoom and an origin — the rest staying at
    // their defaults is the point, since a transform that depended on them would be a bug.
    let mut canvas = Canvas {
        scale: 2.0,
        ..Canvas::default()
    };
    canvas.ink.paper = (720.0, 1018.0);
    canvas.ink.zoom = 1.5;
    canvas.ink.origin = (24.0, -120.0);

    let mapping = Mapping::of(&canvas);
    let transform = Transform::of(&canvas);

    for point in [[0.0, 0.0], [10.0, 20.0], [719.0, 1017.0]] {
        let drawn = mapping.point(point, (0.0, 0.0));
        let placed = (
            drawn.0 * transform.scale[0] + transform.shift[0],
            drawn.1 * transform.scale[1] + transform.shift[1],
        );
        let expected = (
            (canvas.ink.origin.0 + point[0] * canvas.ink.zoom) * canvas.scale,
            (canvas.ink.origin.1 + point[1] * canvas.ink.zoom) * canvas.scale,
        );

        assert!(
            (placed.0 - expected.0).abs() < 0.001 && (placed.1 - expected.1).abs() < 0.001,
            "{point:?} landed at {placed:?}, not {expected:?}"
        );
    }
}

/// A build covers the screen plus a margin, and a frame reuses it while the screen still fits inside.
///
/// The model in one test: the ink is built for a *region*, and the question each frame asks is whether the
/// visible rectangle is still inside it. A scroll within the margin fits; a zoom inward fits, because the
/// screen it shows is smaller; a zoom outward does not, because it shows paper the build never covered.
#[test]
fn a_build_is_reused_while_the_screen_fits_inside_it() {
    let screen = Bounds::new((100.0, 200.0), (1100.0, 1000.0));
    let covered = cull_of(screen);

    assert!(
        fits(screen, covered),
        "the screen it was built for always fits"
    );

    // A scroll of half the margin, in every direction at once.
    let scrolled = screen.grown(100.0, 100.0);
    assert!(
        fits(scrolled, covered),
        "a scroll inside the margin is free"
    );

    // Out past the margin: the ink does not cover it.
    let away = screen.grown(1000.0, 0.0);
    assert!(!fits(away, covered), "a scroll out of the margin builds");

    // A zoom in, around the middle: a smaller rectangle inside the same place.
    let closer = Bounds::new((400.0, 400.0), (800.0, 800.0));
    assert!(fits(closer, covered), "zooming in fits inside the build");

    // A zoom out, around the middle: smaller numbers on the paper, so a *larger* rectangle.
    let further = Bounds::new((-600.0, -400.0), (1800.0, 1600.0));
    assert!(
        !fits(further, covered),
        "zooming out shows paper the build never covered"
    );
}

/// A build always covers the rectangle it was asked for, so a frame never builds twice in a row.
///
/// The bug this rules out is subtle and was real: a build that stored a rectangle *smaller* than the one
/// it had just been given would fail its own containment test on the very next frame, and rebuild forever.
#[test]
fn a_build_covers_the_rectangle_it_was_asked_for() {
    for visible in [
        Bounds::new((0.0, 0.0), (640.0, 906.0)),
        Bounds::new((-2000.0, 500.0), (-1000.0, 700.0)),
        Bounds::new((0.0, 0.0), (0.0, 0.0)),
    ] {
        let covered = cull_of(visible);

        assert!(
            fits(visible, covered),
            "{visible:?} is not inside the region built for it, {covered:?}"
        );
        // And the region is larger, never smaller, unless the box had no extent at all.
        if !visible.is_empty() && visible.size() != (0.0, 0.0) {
            assert!(
                covered.min.0 < visible.min.0 && covered.max.0 > visible.max.0,
                "{covered:?} did not grow past {visible:?} sideways"
            );
            assert!(
                covered.min.1 < visible.min.1 && covered.max.1 > visible.max.1,
                "{covered:?} did not grow past {visible:?} downwards"
            );
        }
    }
}

/// The margin is a fraction of the screen, so it is the same *screenful* of scrolling at every zoom.
///
/// A distance in device pixels would make the margin a different fraction at every zoom — and the test
/// that matters is what a zoom does to it. At 400% the paper is four times as large, so the screen shows a
/// quarter of it if the visible rectangle is in paper units: the margin shrinks by the same factor and
/// stays half a screen of scrolling.
#[test]
fn the_margin_is_a_screenful_at_every_zoom() {
    // The same screen, at two zooms, in the paper's units.
    let near = Bounds::new((0.0, 0.0), (720.0, 1018.0));
    let far = Bounds::new((0.0, 0.0), (180.0, 254.5));

    for visible in [near, far] {
        let covered = cull_of(visible);
        let margin = visible.min.0 - covered.min.0;
        let (width, _) = visible.size();

        assert!(
            (margin - width * CULL_SPAN).abs() < 1e-3,
            "the margin is a fraction of the screen at every zoom: {margin} against {width}"
        );
    }
}
/// Erasing a stroke from the *middle* of a page is a rebuild, and says why.
///
/// This is the case a length-and-ends fingerprint got wrong: an erase in the middle leaves the count
/// one lower and both ends where they were, so a key built from those says "nothing changed" and the
/// next frame draws the stroke the reader just removed. Here the page itself says otherwise — its
/// revision moved, and so did what the edit was.
#[test]
fn erasing_inside_a_page_is_a_rebuild() {
    let full = crate::bench::page(3);
    let state = DeltaState::of(&full);

    let mut erased = full.clone();
    erased.ink.edit += 1;
    erased.ink.delta = Some(crate::ink::PageDelta::new(
        state.revision,
        vec![crate::ink::InkChange::Remove {
            id: crate::ink::StrokeId::of(&full.ink.strokes[1]),
            at: 1,
            old_bounds: full.ink.strokes[1].bounds,
        }],
    ));
    erased.ink.strokes = Arc::new(
        [0usize, 2]
            .iter()
            .map(|index| full.ink.strokes[*index].clone())
            .collect::<Vec<_>>(),
    );

    assert_eq!(
        decide(&erased, &state, COVERED, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::NotAnAppend),
        "an erase is never an append, wherever on the page it was"
    );
}

/// Undoing an erase from the *middle* of a page is a rebuild too, and for the same reason the erase
/// was.
///
/// The other direction of [`erasing_inside_a_page_is_a_rebuild`], and the case a length-and-count
/// decision got wrong. With `[A, B, C]` erased to `[A, C]` and drawn that way, an undo puts `B` back
/// in the middle and the page grows from 2 to 3 — one more stroke, which the count alone read as the
/// append path. But the append path fills the page's *last* stroke (`C`), which was already there, so
/// `B` would have been drawn nowhere, or out of the paint order it belongs in. The same `Arc` is kept
/// across the erase, so this is `B` coming back where it was, not a new stroke at the end.
#[test]
fn undoing_a_middle_erase_preserves_paint_order() {
    let mut restored = crate::bench::page(3);
    let mut erased = restored.clone();
    let strokes = &restored.ink.strokes;
    erased.ink.strokes = Arc::new(vec![strokes[0].clone(), strokes[2].clone()]);
    let state = DeltaState::of(&erased);

    let middle = &strokes[1];
    restored.ink.edit = state.revision + 1;
    restored.ink.delta = Some(crate::ink::PageDelta::new(
        state.revision,
        vec![crate::ink::InkChange::Insert {
            id: crate::ink::StrokeId::of(middle),
            at: 1,
            bounds: middle.bounds,
        }],
    ));

    assert_eq!(
        decide(&restored, &state, COVERED, &Paint::Nothing),
        InkPlan::Rebuild(Demotion::NotAnAppend),
        "a stroke put back in the middle is not an append, and must not be drawn at the end"
    );
}
