use super::*;
use crate::history::HISTORY_EDITS;
use crate::input::{Phase, Point, Reading};
use note_format::ink::{densified, outline_of, steadied, steps_for, FACET};
use note_format::settings::{HighlighterWeight, PenWeight};

/// A reading on a turned page is stored in the page's own coordinates, and reads back where it was
/// written.
///
/// The whole of what turning a page means for the pen. The sheet on screen is the paper turned, so a
/// reading is turned *back* into the page's coordinates — and the mapping that does it has to be the
/// one the layer draws the ink through, or the line under the nib is not the line that appears. That
/// agreement is what this checks, against the same function the layer's matrix is tested with.
#[test]
fn a_reading_on_a_turned_page_is_stored_in_the_pages_own_coordinates() {
    let paper = (600.0, 800.0);
    let origin = (100.0, 50.0);

    for turns in Quarters::ALL {
        let transform = InkTransform {
            scale: 1.0,
            zoom: 1.0,
            origin,
            paper,
            bar: 0.0,
            rotation: turns,
        };

        // Points inside the sheet whichever way up it is drawn.
        for window in [(400.0, 300.0), (200.0, 200.0), (650.0, 600.0)] {
            let at = transform.sheet_point(window);

            assert!(
                transform.on_paper(at),
                "turn {turns}: {window:?} landed off the page at {at:?}"
            );

            let (drawn_x, drawn_y) = drawn_of_paper(at, paper, turns);
            let back = (origin.0 + drawn_x, origin.1 + drawn_y);
            assert!(
                (back.0 - window.0).abs() < 0.001 && (back.1 - window.1).abs() < 0.001,
                "turn {turns}: {window:?} was stored at {at:?} and drawn back at {back:?}"
            );
        }
    }
}

/// A reading beside a turned page is beside it, not on it.
///
/// The paper's box is the page's own shape and not the drawn one, which is the half of this that is
/// easy to get wrong: check a reading against the drawn rectangle and a page on its side has a strip
/// of desk that writes.
#[test]
fn a_reading_beside_a_turned_page_is_not_ink() {
    let transform = InkTransform {
        scale: 1.0,
        zoom: 1.0,
        origin: (0.0, 0.0),
        paper: (600.0, 800.0),
        bar: 0.0,
        rotation: Quarters::from_turns(1),
    };

    // The drawn sheet is 800 wide and 600 tall; the page is 600 wide and 800 tall. A reading at
    // (700, 700) is past the *drawn* rectangle's bottom edge, and it is the page's own coordinates
    // that decide: turned back it is (700, 100), which is past the page's right edge too. Reading it
    // against the drawn rectangle instead would call that point paper, because 700 is inside the
    // sheet's 800.
    assert!(transform.on_paper(transform.sheet_point((300.0, 300.0))));
    assert!(
        !transform.on_paper(transform.sheet_point((700.0, 700.0))),
        "the desk beside a page on its side is not paper"
    );
    assert_eq!(
        transform.onto_paper(transform.sheet_point((700.0, 700.0))),
        (600.0, 100.0),
        "and a line that runs off it is pulled back to the page's edge"
    );
}

/// A page the reader has turned is the page's own coordinates the other way round, for all four
/// turns: the two mappings are inverses, and the whole way round is the page it started as.
#[test]
fn the_two_mappings_are_inverses() {
    let paper = (600.0, 800.0);

    for turns in Quarters::ALL {
        for point in [(0.0, 0.0), (600.0, 0.0), (0.0, 800.0), (123.0, 456.0)] {
            let round = paper_of_drawn(drawn_of_paper(point, paper, turns), paper, turns);

            assert!(
                (round.0 - point.0).abs() < 0.001 && (round.1 - point.1).abs() < 0.001,
                "turn {turns}: {point:?} came back as {round:?}"
            );
        }
    }

    assert_eq!(
        drawn_of_paper((100.0, 200.0), paper, Quarters::from_turns(4)),
        (100.0, 200.0),
        "four turns is the page it was"
    );
}

/// A reading at a position, in physical client pixels, with the given phase.
fn reading(id: u32, phase: Phase, x: f32, y: f32, pressure: Option<f32>) -> Reading {
    Reading {
        phase,
        id,
        pixel: Point::new(x, y),
        pressure,
        ..Reading::default()
    }
}

/// A pressure pen without smoothing, so positions are exactly the readings'.
fn settings() -> Settings {
    Settings {
        ballpoint: false,
        smoothing_ms: 0.0,
        ..Settings::default()
    }
}

/// The transform for a test with no window: the reading's own pixels.
fn id() -> InkTransform {
    InkTransform::identity()
}

/// A transform with a DPI scale and no zoom, for the tests about the conversion.
fn scaled(scale: f32) -> InkTransform {
    InkTransform {
        scale,
        ..InkTransform::identity()
    }
}

/// A transform with a zoom and an offset: a sheet drawn inside a window.
fn zoomed(zoom: f32, origin: (f32, f32)) -> InkTransform {
    InkTransform {
        zoom,
        origin,
        ..InkTransform::identity()
    }
}

/// A transform for a sheet that is *paper*: A4, at 1:1, with its edges where the page's are.
fn papered() -> InkTransform {
    InkTransform {
        paper: (595.0, 842.0),
        ..InkTransform::identity()
    }
}

/// That paper with the bar in front of it: the bar reaches down `bar` logical pixels of the
/// window, so the page it hides is from the top of the window to that line.
fn barred(bar: f32) -> InkTransform {
    InkTransform { bar, ..papered() }
}

/// A curved stroke as the resampler leaves one: points a little under a pixel apart, walking a
/// quarter of a circle.
///
/// A hand writing at reading size produces exactly this — the digitizer's readings are dropped
/// until they are `resample_spacing` apart, and what survives follows the curve. It is the case a
/// zoom is unkind to: three quarters of a logical pixel of straight edge is invisible at 1:1 and
/// twelve pixels of it at 16x, with a corner at each end of every piece.
fn curve() -> Stroke {
    /// The radius of the arc, in logical pixels.
    const RADIUS: f32 = 60.0;
    /// How far apart the points are: the resampler's default spacing.
    const SPACING: f32 = 0.75;
    /// How many points to walk.
    const POINTS: usize = 120;

    let step = SPACING / RADIUS;
    let mut stroke = Stroke::new(InkPoint::new(RADIUS, 0.0, 2.0), Stroke::DEFAULT_COLOR);
    for index in 1..POINTS {
        let angle = index as f32 * step;
        stroke.points.push(InkPoint::new(
            RADIUS * angle.cos(),
            RADIUS * angle.sin(),
            2.0,
        ));
    }
    stroke
}

/// A stroke drawn fast: points twenty logical pixels apart, which is what a flick leaves when the
/// hand outruns the readings.
fn flick() -> Stroke {
    let mut stroke = Stroke::new(InkPoint::new(0.0, 0.0, 2.0), Stroke::DEFAULT_COLOR);
    for index in 1..24 {
        let along = index as f32 * 20.0;
        stroke.points.push(InkPoint::new(
            along,
            along * 0.4 + (along * 0.2).sin() * 6.0,
            2.0,
        ));
    }
    stroke
}

/// A stroke that comes back down over itself: the case where the readings on either side of a
/// point are the same place, and the point therefore has no direction of its own.
fn doubled_back() -> Stroke {
    let mut stroke = Stroke::new(InkPoint::new(0.0, 0.0, 4.0), Stroke::DEFAULT_COLOR);
    for index in 1..=20 {
        stroke.points.push(InkPoint::new(0.0, index as f32, 4.0));
    }
    for index in 1..=20 {
        stroke
            .points
            .push(InkPoint::new(0.0, 20.0 - index as f32, 4.0));
    }
    stroke
}

/// Two long segments meeting at a right angle, so the curve through the last of them bulges where
/// the straight line between its points does not.
fn turned() -> Stroke {
    let mut stroke = Stroke::new(InkPoint::new(0.0, 0.0, 2.0), Stroke::DEFAULT_COLOR);
    stroke.points.push(InkPoint::new(40.0, 0.0, 2.0));
    stroke.points.push(InkPoint::new(40.0, 40.0, 2.0));
    stroke
}

/// The outline a frame draws for this stroke at this zoom.
fn drawn(stroke: &Stroke, zoom: f32) -> Vec<[f32; 2]> {
    let mut copy = stroke.clone();
    copy.close_at(zoom);
    copy.outline
}

/// The outline a frame drew *before* the pieces were interpolated: one straight edge per segment,
/// which is what a zoom magnifies into a chain of straight pieces.
///
/// The detail of `0.0` is what asks for exactly one piece a segment (see [`steps_for`]), so this is
/// the geometry this change is measured against — built by the same code that draws the new one,
/// rather than by a copy of the code it replaced.
fn drawn_flat(stroke: &Stroke) -> Vec<[f32; 2]> {
    outline_of(&stroke.points, 0.0, Tip::Curved)
}

/// The arc [`curve`] walks, written by a hand whose digitizer is a little noisy: every reading is
/// off the line by up to a fifth of a pixel, in a direction of its own.
///
/// This is what nearly every panel does, and at 1:1 it is invisible — a fifth of a pixel is not a
/// place an eye can see — while at 16x it is three pixels of wander along the edge of a line.
fn wandering() -> Stroke {
    let mut stroke = curve();
    let mut seed = 0x2545_F491u32;
    let mut jitter = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (((seed >> 8) & 0xFFFF) as f32 / 65_535.0 - 0.5) * 0.4
    };

    for point in &mut stroke.points {
        point.x += jitter();
        point.y += jitter();
    }
    stroke
}

/// The model a stroke is drawn from at a zoom: the discs its nib left, worked out once.
///
/// A test that asks *what the ink is* asks this rather than reading the outline's vertices, because the
/// outline is one way of drawing the model and the model is the claim. An outline's vertices are in a layout
/// — left edge, a cap, right edge, a cap — and a test that counts them is a test about that layout: it breaks
/// when the boundary is drawn in a different order, which says nothing about whether the ink is right. The
/// model has no layout to break.
fn model_of(stroke: &Stroke, zoom: f32) -> note_format::ink::Model {
    note_format::ink::Model::of(&stroke.points, detail_zoom(zoom), Tip::Curved)
}

/// The longest step between two consecutive discs of the nib's path, times the zoom: how far the ink moves
/// between two of the places it is drawn from, in window pixels.
///
/// This is what "how finely is the line cut" means, asked of the model rather than of the outline. The outline
/// answers it only for the readings it was built from, and only if you know which of its vertices are the left
/// edge and which are the caps; the model is the path itself, so the step is the distance between neighbours on
/// it.
fn longest_step(model: &note_format::ink::Model, zoom: f32) -> f32 {
    model
        .discs
        .windows(2)
        .map(|pair| {
            let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);

            (dx * dx + dy * dy).sqrt() * zoom
        })
        .fold(0.0, f32::max)
}

/// The farthest any of these points is from the arc of this radius about the origin, times the
/// zoom: how far the ink wanders from the line the hand meant, in window pixels on screen.
fn wander(points: &[InkPoint], radius: f32, zoom: f32) -> f32 {
    points
        .iter()
        .map(|point| ((point.x * point.x + point.y * point.y).sqrt() - radius).abs())
        .fold(0.0, f32::max)
        * zoom
}

/// The sharpest turn between three consecutive discs of the nib's path, in degrees — the corner the path
/// leaves at the step before, which is what the eye reads as a wobble.
///
/// Asked of the model, so it measures the *line* rather than one side of the band's outline: a turn of the left
/// edge is a turn of the path shifted by the width, and the two disagree wherever the width changes.
fn sharpest_step(model: &note_format::ink::Model) -> f32 {
    let mut sharpest: f32 = 0.0;

    for three in model.discs.windows(3) {
        let (before, after) = (
            (three[1].x - three[0].x, three[1].y - three[0].y),
            (three[2].x - three[1].x, three[2].y - three[1].y),
        );

        let turn = (before.0 * after.1 - before.1 * after.0)
            .atan2(before.0 * after.0 + before.1 * after.1)
            .to_degrees()
            .abs();

        sharpest = sharpest.max(turn);
    }

    sharpest
}

/// The distance from a point to the nearest edge of an outline.
fn distance_to_outline(point: [f32; 2], outline: &[[f32; 2]]) -> f32 {
    let mut nearest = f32::INFINITY;
    for index in 0..outline.len() {
        let from = outline[index];
        let to = outline[(index + 1) % outline.len()];
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length_squared = dx * dx + dy * dy;
        let along = if length_squared <= f32::EPSILON {
            0.0
        } else {
            (((point[0] - from[0]) * dx + (point[1] - from[1]) * dy) / length_squared)
                .clamp(0.0, 1.0)
        };
        let (x, y) = (from[0] + along * dx, from[1] + along * dy);
        nearest = nearest.min(((point[0] - x).powi(2) + (point[1] - y).powi(2)).sqrt());
    }
    nearest
}

/// How far the middle of a run of points leaves the straight line between its two ends.
fn bulge(from: InkPoint, to: InkPoint, run: &[InkPoint]) -> f32 {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = (dx * dx + dy * dy).sqrt();

    run.iter()
        .map(|point| ((point.x - from.x) * dy - (point.y - from.y) * dx).abs() / length)
        .fold(0.0, f32::max)
}

/// The detail a stroke is drawn with moves in rungs, so a pinch across the whole range rebuilds a
/// page a handful of times rather than once per frame — and a rung is stable when it is handed
/// back to itself, which is what keeps a rebuild from happening on every frame of a gesture.
#[test]
fn the_detail_moves_in_rungs() {
    assert_eq!(detail_zoom(1.0), 1.0);
    assert_eq!(detail_zoom(1.5), 1.5);

    // A zoom inside a rung is drawn at the top of the rung: never worse than the zoom asks for, and
    // the same detail for every zoom in it.
    assert_eq!(detail_zoom(1.2), detail_zoom(1.4), "one rung, one detail");
    assert!(detail_zoom(1.2) >= 1.4, "rounded up, not down");

    for rung in [1.0f32, 1.5, 2.25, 5.0625, 11.390_625, 17.085_938] {
        assert!(
            (detail_zoom(rung) - rung).abs() < 1e-3,
            "a rung is its own detail: {rung} -> {}",
            detail_zoom(rung)
        );
    }

    assert_eq!(detail_zoom(0.0), 1.0, "a window with no zoom draws at 1:1");
    assert_eq!(detail_zoom(f32::NAN), 1.0);
}

/// At 1:1 nothing is interpolated: a stroke written at reading size is drawn from exactly the
/// points it came from, which is what keeps writing at reading size as cheap as it ever was — and
/// its geometry what the pen produced. The two ends add a round cap each (see `ink::ribbon_outline`),
/// which is a handful of vertices apiece and no pieces along the line itself.
#[test]
fn the_detail_costs_nothing_at_one_to_one() {
    let stroke = curve();
    let readings = stroke.points.len();

    // Asked of the model: at 1:1 the path is the readings themselves, so it is made of exactly as many discs as
    // there are readings. That is what "costs nothing" means — no disc is inserted between two of them — and it
    // is a statement about the ink rather than about how many vertices the boundary happens to take.
    let at_one = model_of(&stroke, 1.0);
    assert_eq!(
        at_one.discs.len(),
        readings,
        "1:1 inserted discs between the readings: {} for {readings} readings",
        at_one.discs.len()
    );

    // And the outline is still one edge a reading a side, plus the two round ends.
    let mut drawn = stroke;
    drawn.close_at(1.0);
    let ends = drawn.outline.len() - readings * 2;

    assert!(
        ends > 0 && ends <= 2 * END_VERTICES,
        "the two ends added {ends} vertices, and a round end is at most {END_VERTICES}"
    );
}

/// The most vertices one round end adds to an outline.
///
/// Kept here rather than exported, because it is a fact about the shape the model draws and the tests are where
/// that shape is asserted. A half circle drawn in sixteen steps is at most that many points; a corner's arc is
/// a fraction of one, so this bounds every arc the outline can carry.
const END_VERTICES: usize = 16;

/// A zoom buys detail and not shape: the same line, cut finer. Every piece gets shorter and no
/// vertex moves to anywhere it was not already.
#[test]
fn a_zoom_buys_detail_and_not_shape() {
    let stroke = curve();
    let coarse = drawn(&stroke, 1.0);
    let fine = drawn(&stroke, 16.0);

    assert!(
        fine.len() > coarse.len() * 3,
        "16x is cut much finer: {} vertices against {}",
        fine.len(),
        coarse.len()
    );

    for vertex in &coarse {
        let moved = distance_to_outline(*vertex, &fine);
        assert!(moved <= 0.25, "the line moved: {vertex:?} is {moved} away");
    }

    // What is being measured is how finely the *line* is cut, asked of the model: the step between two
    // neighbours on the nib's path, in window pixels. A cap is a fixed arc that never subdivides, and asking the
    // outline would make this a test about where the caps sit in its vertex list.
    let step = longest_step(&model_of(&stroke, 16.0), 16.0);
    assert!(
        step <= FACET * 1.25,
        "the longest step of a 16x line is {step} window pixels"
    );
}

/// The newest segment of a stroke under the nib is the line between its points and not a curve: a
/// curve through the tip needs the reading *after* it, and one drawn without it would move ink the
/// user has already seen, under the pen, as they write. The stroke the pen has left is curved to
/// its very end.
#[test]
fn a_live_stroke_is_straight_at_its_tip() {
    let stroke = turned();
    let detail = detail_zoom(16.0);
    // The line as it is drawn: the points the geometry is built from, which is the readings with
    // the steadier's pass over them (see [`steadied`]).
    let points = steadied(&stroke.points);
    let (from, to) = (points[1], points[2]);

    let steps = steps_for(from, to, detail);
    assert!(
        steps > 4,
        "the test needs a segment cut into pieces: {steps}"
    );

    let live = densified(&points, detail, Tip::Straight);
    let finished = densified(&points, detail, Tip::Curved);
    let live_tip = &live[live.len() - steps..];
    let finished_tip = &finished[finished.len() - steps..];

    let straight = bulge(from, to, live_tip);
    assert!(
        straight < 1e-3,
        "the live tip is the straight line: {straight}"
    );

    let curved = bulge(from, to, finished_tip);
    assert!(curved > 0.5, "and the finished one is a curve: {curved}");

    // Both end on the point the pen was at, exactly: where a stroke's ink stops is not a place to
    // be a floating-point step away from the reading.
    assert_eq!(live.last().unwrap().y, to.y);
    assert_eq!(finished.last().unwrap().x, to.x);
}

/// A point with no direction of its own — a pen doubling back over its own ink — keeps the stroke
/// its width.
///
/// The claim is about the ink, not about where in the outline a vertex happens to sit: the nib went round the
/// turn, so every place a half width either side of that reading must be ink, and every place much further out
/// must not be. Asking the model that is both what the old index arithmetic was trying to say and a stronger
/// statement than it could make, because it does not depend on how the boundary was cut up.
#[test]
fn a_point_that_doubles_back_keeps_the_stroke_its_width() {
    let stroke = doubled_back();
    let turn = 20usize;
    // The line as it is drawn: the readings after the steadier's pass (see [`steadied`]).
    let points = steadied(&stroke.points);
    let point = points[turn];
    let half = point.width * 0.5;

    let model = note_format::ink::Model::of(&stroke.points, 1.0, Tip::Curved);

    // Across the line, which runs vertically here: a half width either side of the reading is ink, and
    // a quarter of a width further out than that is not.
    for across in [-half, half, -half * 0.5, half * 0.5] {
        assert!(
            model.is_ink(point.x + across, point.y),
            "the ribbon is not a half width wide at the turn: {across} across {}",
            point.x
        );
    }

    for across in [-half * 1.5, half * 1.5] {
        assert!(
            !model.is_ink(point.x + across, point.y),
            "the ribbon is wider than the nib at the turn: {across} across {}",
            point.x
        );
    }
}

/// The edges are what make a stroke: a down, positions, and an up.
#[test]
fn a_down_and_up_make_one_stroke() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Move, 14.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 18.0, 10.0, None)], &id(), &s);

    assert_eq!(ink.stroke_count(), 1);
    assert!(ink.open().is_none(), "the lift closed the stroke");
    let stroke = &ink.finished()[0];
    assert_eq!(stroke.points.len(), 3, "down, move and the lift");
    assert_eq!(stroke.points[2].x, 18.0, "the lift is the last point");
}

/// A page is re-detailed when the detail moves and not when it does not: that is what makes a
/// pinch affordable, and what makes it correct — a page drawn at 16x has to be cut for 16x.
#[test]
fn a_page_is_re_detailed_when_the_detail_moves() {
    let mut page = InkDocument::from_strokes(vec![curve()]);
    let at_one = page.finished()[0].outline.len();

    assert!(!page.set_zoom(1.0), "1:1 is where a loaded page already is");
    assert_eq!(page.finished()[0].outline.len(), at_one);

    assert!(page.set_zoom(8.0), "8x is a new rung");
    let at_eight = page.finished()[0].outline.len();
    assert!(at_eight > at_one, "{at_eight} vertices against {at_one}");

    assert!(
        !page.set_zoom(8.3),
        "inside the same rung there is nothing to build"
    );
    assert_eq!(page.finished()[0].outline.len(), at_eight);

    // Nothing was edited: the page's ink is exactly the ink it holds.
    assert_eq!(page.finished()[0].points.len(), curve().points.len());
    assert_eq!(page.finished()[0].color, Stroke::DEFAULT_COLOR);
}

/// A page waiting in `taken` holds its ink and not its triangles, and comes back whole.
///
/// The polygons a renderer fills from are 83% of what a stroke costs and nothing outside a frame reads them,
/// so a page the reader has left gives them up (see `InkDocument::shed_pieces`). What it must not give up is
/// anything a reader can tell: the points, the bounds the eraser hit-tests, the outline a frame culls and
/// counts by, and the history. And the page turned *back* to has to be the page it was — same strokes, same
/// geometry, same count — not a page that draws nothing because its cache is empty.
#[test]
fn a_page_waiting_in_the_note_holds_its_ink_and_not_its_triangles() {
    let mut notes = Notes::new();
    notes.put_page(1, InkDocument::from_strokes(vec![curve(), curve()]));
    notes.go_to(1);

    let kept = notes_ink(&notes);
    let before: Vec<_> = notes
        .finished()
        .iter()
        .map(|stroke| {
            (
                stroke.points.clone(),
                stroke.bounds,
                stroke.outline.clone(),
                stroke.cached_bytes(),
            )
        })
        .collect();

    assert!(
        before.iter().all(|(_, _, _, bytes)| *bytes > 0),
        "the page in front of the reader has its triangles"
    );

    // Leave the page: it goes into `taken`, and its triangles go with it.
    notes.go_to(0);
    let taken = notes.held(1).expect("the page was given up entirely");

    assert!(
        taken
            .finished()
            .iter()
            .all(|stroke| stroke.pieces.is_none()),
        "a page the reader has left is still holding its triangles"
    );
    assert!(
        taken
            .finished()
            .iter()
            .all(|stroke| !stroke.outline.is_empty()),
        "and it kept the outline a frame culls by"
    );
    assert_eq!(taken.stroke_count(), kept, "the ink itself is untouched");

    // Turn back: the page is the page it was.
    notes.go_to(1);
    let after: Vec<_> = notes
        .finished()
        .iter()
        .map(|stroke| {
            (
                stroke.points.clone(),
                stroke.bounds,
                stroke.outline.clone(),
                stroke.cached_bytes(),
            )
        })
        .collect();

    assert_eq!(
        before, after,
        "the page turned back to is not the page left"
    );
}

/// How many strokes the page in front of the reader holds.
fn notes_ink(notes: &Notes) -> usize {
    notes.finished().len()
}

/// A page turned to is detailed for the sheet in front of the reader rather than for the 1:1 its
/// file was read at: otherwise a reader zoomed in would be shown a page of straightened pieces on
/// every page they turned to, for as long as it took them to touch the zoom.
#[test]
fn a_page_turned_to_is_detailed_at_the_zoom_in_hand() {
    let mut notes = Notes::new();
    notes.set_zoom(16.0);
    notes.put_page(1, InkDocument::from_strokes(vec![curve()]));
    notes.go_to(1);

    let turned_to = notes.finished()[0].outline.len();
    let plain = InkDocument::from_strokes(vec![curve()]);

    assert!(
        turned_to > plain.finished()[0].outline.len(),
        "the page turned to is cut for the zoom in hand: {turned_to} vertices"
    );
}

/// Each stroke keeps the pen it was written with.
///
/// The palette is a set of pens, not a page setting: choosing a different colour has to leave
/// what the previous one wrote exactly as it was, which is only true if the colour is stamped
/// into the stroke when the nib goes down.
///
/// Soft ink is left on, because it is the state a reader's note is usually in, and because it is the harder
/// case: the colour has to survive *under* an alpha as well as on its own, so the check is on the colour bits
/// rather than the whole word.
#[test]
fn a_stroke_keeps_the_colour_it_was_written_in() {
    let mut ink = InkDocument::default();
    let mut s = settings();

    s.ink_color = 0xDC_26_26;
    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 18.0, 10.0, None)], &id(), &s);

    s.ink_color = 0x1D_4E_D8;
    ink.consume(&[reading(7, Phase::Down, 10.0, 40.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 18.0, 40.0, None)], &id(), &s);

    assert_eq!(ink.finished().len(), 2);
    assert_eq!(
        ink.finished()[0].color & 0x00FF_FFFF,
        0xDC_26_26,
        "the red line stays red"
    );
    assert_eq!(
        ink.finished()[1].color & 0x00FF_FFFF,
        0x1D_4E_D8,
        "the blue line is blue"
    );
}

/// The steadier takes the panel's noise out and leaves the line where it was written: the ends of
/// a stroke are exactly the readings, and nothing in the middle moves by more than the noise that
/// was taken out of it. That is the whole trade the filter makes, and this is its size.
#[test]
fn the_steadier_leaves_the_line_where_it_was_written() {
    let written = wandering();
    let points = &written.points;
    let line = steadied(points);

    assert_eq!(
        line.len(),
        points.len(),
        "a pass moves points, never adds one"
    );
    assert_eq!(
        line[0], points[0],
        "where a stroke starts is where it was written"
    );
    assert_eq!(
        line[points.len() - 1],
        points[points.len() - 1],
        "and where it stops"
    );

    for (before, after) in points.iter().zip(&line) {
        let moved = ((after.x - before.x).powi(2) + (after.y - before.y).powi(2)).sqrt();
        assert!(
            moved <= 0.25,
            "a point moved {moved} of a pixel: the noise it is taking out is all it may move"
        );
    }
}

/// The ink under a magnifier, printed: a stroke's pieces as they are drawn for a sheet at 1:1 and
/// at 16x, beside the geometry that was drawn for 1:1 whatever the zoom was.
///
/// Run `cargo test --release -- --nocapture the_magnifier`.
///
/// This is the test the complaint "the ink wobbles when I zoom in" is about. A stroke is a
/// polyline: readings are dropped until they are `resample_spacing` apart, and what is left is
/// joined with straight edges — invisible at 1:1, and a chain of straight pieces with a corner at
/// each end once the sheet is drawn sixteen times larger. One character is one *window* pixel, so
/// the picture is of what the reader sees rather than of what the sheet holds.
#[test]
fn the_magnifier() {
    /// The window shown, in window pixels, one character each.
    const WIDTH: usize = 72;
    const HEIGHT: usize = 36;

    eprintln!("\n── the ink under a magnifier ─────────────────────────────────");

    for (name, stroke, focus) in [
        ("a slow arc: points 0.75 px apart", curve(), 0usize),
        ("a flick: points 20 px apart", flick(), 8usize),
    ] {
        eprintln!("  {name}");

        for zoom in [1.0f32, 16.0] {
            let as_it_was = drawn_flat(&stroke);
            let as_it_is = drawn(&stroke, zoom);
            let modelled = model_of(&stroke, zoom);
            let flat = note_format::ink::Model::of(&stroke.points, 0.0, Tip::Curved);
            let centre = stroke.points[focus];
            let (before, after) = (
                grid(&flat, centre, zoom, WIDTH, HEIGHT),
                grid(&modelled, centre, zoom, WIDTH, HEIGHT),
            );

            for (label, outline, model) in [
                ("as it was:", &as_it_was, &flat),
                ("as it is: ", &as_it_is, &modelled),
            ] {
                eprintln!(
                    "    {zoom:>4.0}x {label} {:>5} vertices · longest step {:>5.1} px · \
                     sharpest turn {:>4.1}°",
                    outline.len(),
                    longest_step(model, zoom),
                    sharpest_step(model)
                );
            }

            for row in 0..HEIGHT {
                eprintln!("    {}  |  {}", before[row], after[row]);
            }
            eprintln!();
        }
    }

    eprintln!("───────────────────────────────────────────────────────────────\n");

    // The numbers the picture is about: at reading size there is nothing to interpolate, and at
    // 16x a step of ink is a pixel long on screen rather than twelve.
    let stroke = curve();
    let at_one = longest_step(&model_of(&stroke, 1.0), 1.0);
    assert!(
        at_one <= FACET,
        "1:1 needs no pieces cut: {at_one} window pixels is a step"
    );

    let at_sixteen = longest_step(&model_of(&stroke, 16.0), 16.0);
    assert!(
        at_sixteen <= FACET * 1.25,
        "16x is drawn from steps {at_sixteen} window pixels long"
    );
}

/// The wobble a zoom shows: a hand whose panel is a little noisy, at three zooms, as its readings
/// came and as this code draws them.
///
/// Run `cargo test --release -- --nocapture the_wobble`.
///
/// This is the other half of the magnifier, and the half a *slow* hand is about. Interpolating the
/// pieces takes the corners out of a stroke, but a corner is not what a reader sees when they zoom
/// into their own handwriting: what they see is that the line is not quite where they meant it to
/// be. That is the digitizer's own noise — a fifth of a pixel, invisible at 1:1 and several pixels
/// of wander at 16x — and nothing that *passes through* the readings can take it out. The steadier
/// (see [`steadied`]) can, and this is what it buys against what it costs.
#[test]
fn the_wobble_a_zoom_shows() {
    /// The radius of the arc the wandering hand was trying to draw.
    const RADIUS: f32 = 60.0;
    /// The window shown, in window pixels, one character each.
    const WIDTH: usize = 72;
    const HEIGHT: usize = 36;

    let written = wandering();
    let once = steadied(&written.points);
    let twice = steadied(&once);

    eprintln!("\n── what a zoom shows of a wandering hand ──────────────────────");
    eprintln!("  the farthest the ink is from the line the hand meant, in window pixels:");

    for zoom in [1.0f32, 4.0, 16.0] {
        eprintln!(
            "    {zoom:>4.0}x   as written {:>5.1}   as drawn {:>5.1}   two passes {:>5.1}",
            wander(&written.points, RADIUS, zoom),
            wander(&once, RADIUS, zoom),
            wander(&twice, RADIUS, zoom)
        );
    }

    // The picture at the zoom the complaint is about: the readings, one straight edge each, against
    // the line this code draws from them. Both are asked of the model, which is the ink either way — the
    // difference between them is how finely the path was cut, not what the mark is.
    let centre = written.points[0];
    let as_written = grid(
        &note_format::ink::Model::of(&written.points, 0.0, Tip::Curved),
        centre,
        16.0,
        WIDTH,
        HEIGHT,
    );
    let as_drawn = grid(&model_of(&written, 16.0), centre, 16.0, WIDTH, HEIGHT);

    eprintln!("    16x      as written  |  as drawn");
    for row in 0..HEIGHT {
        eprintln!("    {}  |  {}", as_written[row], as_drawn[row]);
    }
    eprintln!("───────────────────────────────────────────────────────────────\n");

    // The numbers, pinned: a noisy panel wanders by pixels of screen at 16x, the line this code
    // draws wanders by less, and at reading size there was never anything to see.
    let as_written = wander(&written.points, RADIUS, 16.0);
    assert!(
        as_written > 2.0,
        "a noisy digitizer wanders by more than a pixel at 16x: {as_written}"
    );

    let as_drawn = wander(
        &densified(&written.points, detail_zoom(16.0), Tip::Curved),
        RADIUS,
        16.0,
    );
    assert!(
        as_drawn < as_written * 0.8,
        "the line this code draws is steadier: {as_drawn} against {as_written}"
    );
    assert!(
        wander(&written.points, RADIUS, 1.0) < 0.5,
        "and at 1:1 the readings were always within half a pixel: {}",
        wander(&written.points, RADIUS, 1.0)
    );
}

/// A window of the sheet as characters: one *window* pixel to a character, the ink as `#`.
///
/// Sampled through the model, which is what the ink *is*. Drawing the picture from the outline would answer a
/// question about the triangles rather than about the mark, and the picture is here to show the mark.
fn grid(
    model: &note_format::ink::Model,
    centre: InkPoint,
    zoom: f32,
    width: usize,
    height: usize,
) -> Vec<String> {
    let mut rows = Vec::with_capacity(height);
    for row in 0..height {
        let mut line = String::with_capacity(width);
        for column in 0..width {
            // The window pixel this character stands for, in the sheet's own coordinates.
            let x = centre.x + (column as f32 + 0.5 - width as f32 / 2.0) / zoom;
            let y = centre.y + (row as f32 + 0.5 - height as f32 / 2.0) / zoom;
            line.push(if model.is_ink(x, y) { '#' } else { '.' });
        }
        rows.push(line);
    }
    rows
}

/// A cancel ends the stroke but does not add the position it carries.
#[test]
fn a_cancel_ends_the_stroke_without_its_position() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Move, 20.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Cancel, 999.0, 999.0, None)], &id(), &s);

    assert_eq!(ink.stroke_count(), 1);
    assert_eq!(ink.finished()[0].points.len(), 2);
    assert_eq!(
        ink.finished()[0].points.last().unwrap().x,
        20.0,
        "the cancel position is not ink"
    );
}

/// A reading from another pointer does not extend the open stroke.
#[test]
fn a_second_pointer_does_not_extend_the_open_stroke() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(
        &[reading(9, Phase::Move, 500.0, 10.0, Some(0.5))],
        &id(),
        &s,
    );
    ink.consume(&[reading(7, Phase::Up, 20.0, 10.0, None)], &id(), &s);

    assert_eq!(ink.stroke_count(), 1);
    let xs: Vec<f32> = ink.finished()[0].points.iter().map(|p| p.x).collect();
    assert_eq!(
        xs,
        [10.0, 20.0],
        "the second pointer's reading is not ink here"
    );
}

/// Hover readings move a cursor but never lay ink, and a stray lift closes nothing.
#[test]
fn hovering_lays_no_ink() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(
        &[
            reading(7, Phase::Enter, 0.0, 0.0, None),
            reading(7, Phase::Hover, 10.0, 0.0, None),
            reading(7, Phase::Up, 20.0, 0.0, None),
        ],
        &id(),
        &s,
    );

    assert_eq!(ink.stroke_count(), 0);
    assert!(ink.is_blank());
}

/// The paper's edges are the edges of the ink: a reading outside them is off the paper, and the
/// nearest point that *is* on it is the border.
#[test]
fn the_paper_has_edges() {
    let t = papered();

    assert!(t.on_paper((0.0, 0.0)), "the corner is on the paper");
    assert!(t.on_paper((595.0, 842.0)), "so is the far one");
    assert!(
        !t.on_paper((-0.5, 10.0)),
        "a point past the left edge is not"
    );
    assert!(!t.on_paper((10.0, 842.5)), "nor one past the bottom");
    assert!(
        !t.on_paper((f32::NAN, 10.0)),
        "and a point that is nowhere is not"
    );

    assert_eq!(
        t.onto_paper((-50.0, 900.0)),
        (0.0, 842.0),
        "the nearest point on the paper is a corner"
    );
    assert_eq!(
        t.onto_paper((300.0, 400.0)),
        (300.0, 400.0),
        "a point that is already on it does not move"
    );

    // A transform with no paper — the one a test without a window uses — has no edges at all.
    let none = InkTransform::identity();
    assert!(none.on_paper((f32::INFINITY, f32::NEG_INFINITY)));
    assert_eq!(none.onto_paper((-10.0, -10.0)), (-10.0, -10.0));
}

/// A nib that comes down beside the page draws nothing.
///
/// The canvas is the window and the sheet is a rectangle inside it, so the desk is paintable:
/// without this, a tap beside the page became a stroke — and the ink went into the note, at
/// coordinates the page has no room for and no reader would ever see.
#[test]
fn a_nib_that_comes_down_off_the_paper_draws_nothing() {
    let mut ink = InkDocument::default();
    let s = settings();
    let t = papered();

    // Down on the desk and then dragged across the page: no stroke was opened, so the drag across
    // it is not one either.
    ink.consume(&[reading(7, Phase::Down, 900.0, 400.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Move, 300.0, 400.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Up, 300.0, 400.0, None)], &t, &s);

    assert_eq!(ink.stroke_count(), 0, "the desk is not paper");
    assert!(ink.open().is_none());
    assert_eq!(
        ink.stats().off_paper,
        1,
        "and the nib that landed there is counted"
    );
}

/// A line that leaves the paper is pulled back to its edge, rather than drawn beside it.
#[test]
fn a_line_that_leaves_the_paper_stops_at_its_edge() {
    let mut ink = InkDocument::default();
    let s = settings();
    let t = papered();

    ink.consume(&[reading(7, Phase::Down, 100.0, 100.0, Some(0.5))], &t, &s);
    // Past the right edge by 300 px, then back on the page at the same height.
    ink.consume(&[reading(7, Phase::Move, 900.0, 100.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Move, 400.0, 100.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Up, 400.0, 100.0, None)], &t, &s);

    let strokes = ink.finished();
    assert_eq!(strokes.len(), 1);
    let xs: Vec<f32> = strokes[0].points.iter().map(|p| p.x).collect();

    assert!(
        strokes[0].points.iter().all(|p| t.on_paper((p.x, p.y))),
        "every point of it is on the paper: {xs:?}"
    );
    assert!(
        xs.contains(&t.paper.0),
        "the reading past the edge came back as the edge itself: {xs:?}"
    );
    assert_eq!(
        ink.stats().off_paper,
        1,
        "the one reading past the edge is counted"
    );
}

/// The bar is not paper either: a nib that comes down on it opens nothing, because the pen
/// there is pressing a control rather than writing on the page behind it.
#[test]
fn the_bar_is_not_paper() {
    let mut ink = InkDocument::default();
    let s = settings();
    let t = barred(100.0);

    // A tap on a control: down and up, both on the bar.
    ink.consume(&[reading(7, Phase::Down, 200.0, 40.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Up, 200.0, 40.0, None)], &t, &s);

    assert_eq!(
        ink.stroke_count(),
        0,
        "the tap leaves no dot behind the bar"
    );
    assert!(ink.is_blank());
    assert_eq!(
        ink.stats().off_paper,
        0,
        "it is the bar and not the desk: nothing was off the page"
    );

    // The same nib, below the bar, is a pen again.
    ink.consume(&[reading(7, Phase::Down, 200.0, 140.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Up, 200.0, 140.0, None)], &t, &s);

    assert_eq!(
        ink.stroke_count(),
        1,
        "the page below the bar still takes ink"
    );
}

/// A line that runs up behind the bar keeps the ink it has: only a `Down` on the bar is refused,
/// so no stroke is ever cut in two at a line the user cannot see.
#[test]
fn a_line_that_runs_up_behind_the_bar_keeps_its_ink() {
    let mut ink = InkDocument::default();
    let s = settings();
    let t = barred(100.0);

    ink.consume(&[reading(7, Phase::Down, 200.0, 140.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Move, 200.0, 40.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Up, 200.0, 20.0, None)], &t, &s);

    assert_eq!(ink.stroke_count(), 1);
    let stroke = &ink.finished()[0];
    assert!(
        stroke.bounds.min.1 < 100.0,
        "the reading behind the bar is part of the line: {:?}",
        stroke.bounds
    );
}

/// The eraser is refused by the bar too: erasing a page behind a button is erasing a page the
/// user is not looking at.
#[test]
fn the_eraser_is_refused_by_the_bar_too() {
    let mut ink = InkDocument::default();
    let s = settings();
    let t = barred(100.0);

    // A line written up behind the bar, where a stroke to be erased has to be.
    ink.consume(&[reading(7, Phase::Down, 200.0, 140.0, Some(0.5))], &t, &s);
    ink.consume(&[reading(7, Phase::Up, 200.0, 20.0, None)], &t, &s);
    assert_eq!(ink.stroke_count(), 1);

    // The eraser nib comes down on the bar, over the line the bar is hiding.
    let mut eraser = reading(7, Phase::Down, 200.0, 60.0, None);
    eraser.eraser = true;
    ink.consume(&[eraser], &t, &s);

    assert_eq!(
        ink.stroke_count(),
        1,
        "the stroke behind the bar is still there"
    );
    assert_eq!(ink.stats().erased_strokes, 0);
}

/// The bar's line is the window's, in logical pixels: a reading is measured against it whatever
/// the panel's scale factor is, and a window with no bar refuses nothing at all.
#[test]
fn the_bar_is_a_line_in_the_window() {
    let scaled = InkTransform {
        scale: 2.0,
        ..barred(100.0)
    };

    assert!(scaled.on_bar(200.0), "200 physical pixels is 100 logical");
    assert!(!scaled.on_bar(210.0), "and the pixel below the line is not");
    assert!(
        !InkTransform::identity().on_bar(0.0),
        "no bar refuses nothing, not even the top pixel"
    );
}

/// The desk's foot is **not** a line in the window: nothing below the row's top is refused by the model.
///
/// It used to be one, symmetric with the bar, and that is the window-mode bug: the page and zoom pills
/// float in a full-width row, so a line at the row's top refused the paper between them too. The pills are
/// two boxes, and a box is the app's to ask (`NoteApp::ui_at`); the model is left with the bar — so a
/// reading there is paper, whatever its height, and no field of the transform could say otherwise.
///
/// The stroke this used to refuse is the one a reader draws *from* the bottom of the page: no app-side box
/// is near it, so it has to reach the model and finish as one stroke. See
/// [`a_line_from_the_bottom_of_the_page_finishes_as_one_stroke`].
#[test]
fn the_bottom_row_is_not_a_line_in_the_window() {
    let scaled = InkTransform {
        scale: 2.0,
        ..papered()
    };

    assert!(
        !scaled.on_bar(1398.0),
        "1398 physical pixels is 699 logical, a pixel above the row"
    );
    assert!(
        !scaled.on_bar(1400.0),
        "and the row's own first pixel is not refused: no row is a line"
    );
    assert!(
        !papered().on_bar(2000.0),
        "however far down the window the reading is: the paper at the foot is paper"
    );
    assert!(
        !InkTransform::identity().on_bar(0.0),
        "and no bar refuses nothing"
    );
}

/// A stroke begun at the bottom of the page is one stroke when the pen lifts.
///
/// The contract the removed line was standing in for, kept at the level the input takes it: a `Down`,
/// readings along the paper's foot, and the `Up` that closes them are one stroke with its own end — and so
/// are a reading and a lift with nothing in between, which is the tap a line at the row's top used to
/// swallow whole.
#[test]
fn a_line_from_the_bottom_of_the_page_finishes_as_one_stroke() {
    let mut ink = InkDocument::default();
    let s = settings();
    // The page's own bottom row: inside the paper (595 × 842), at the foot of the desk.
    let t = papered();

    ink.consume(&[reading(7, Phase::Down, 100.0, 790.0, Some(0.5))], &t, &s);
    assert!(ink.consume(&[reading(7, Phase::Move, 300.0, 795.0, Some(0.5))], &t, &s));
    ink.consume(&[reading(7, Phase::Up, 500.0, 700.0, None)], &t, &s);

    assert_eq!(ink.stroke_count(), 1, "the line at the foot is one stroke");
    let stroke = &ink.finished()[0];
    assert!(
        stroke.bounds.max.1 >= 790.0,
        "and it keeps its own readings, the lowest ones included: {:?}",
        stroke.bounds
    );

    let mut tap = InkDocument::default();
    tap.consume(&[reading(7, Phase::Down, 100.0, 790.0, Some(0.5))], &t, &s);
    tap.consume(&[reading(7, Phase::Up, 100.0, 790.0, None)], &t, &s);

    assert_eq!(
        tap.stroke_count(),
        1,
        "a tap at the foot is a stroke, not a press on a row"
    );
}

/// The bar is the one edge the model keeps: the sheet is everything below it, to the bottom of the desk.
///
/// The desk's row is deliberately left out of this, because it is not a line — see
/// [`the_bottom_row_is_not_a_line_in_the_window`].
#[test]
fn the_sheet_is_below_the_bar() {
    let both = barred(100.0);

    assert!(both.on_bar(100.0), "the bar's own last pixel");
    assert!(!both.on_bar(101.0));
    assert!(
        !both.on_bar(699.0),
        "the page just above where the row begins"
    );
    assert!(
        !both.on_bar(700.0),
        "and the row's own first pixel is the app's to refuse, not the model's"
    );
}

/// A pen with no pressure sensor draws at the constant width, not at zero.
#[test]
fn a_pen_with_no_sensor_draws_a_constant_width() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 0.0, 0.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Move, 20.0, 0.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 40.0, 0.0, None)], &id(), &s);

    for point in &ink.finished()[0].points {
        assert_eq!(point.width, s.no_pressure_width);
    }
}

/// The resampler drops points that are too close, but never the lift.
#[test]
fn the_resampler_keeps_the_lift_and_drops_the_clutter() {
    let mut ink = InkDocument::default();
    let s = Settings {
        resample_spacing: 10.0,
        smoothing_ms: 0.0,
        ..Settings::default()
    };

    ink.consume(&[reading(7, Phase::Down, 0.0, 0.0, Some(0.5))], &id(), &s);
    for step in 1..=9 {
        // Each reading is 1 px from the last: all of them are below the spacing.
        ink.consume(
            &[reading(7, Phase::Move, step as f32, 0.0, Some(0.5))],
            &id(),
            &s,
        );
    }
    ink.consume(&[reading(7, Phase::Up, 9.5, 0.0, None)], &id(), &s);

    let stroke = &ink.finished()[0];
    assert_eq!(stroke.points.len(), 2, "the down and the lift");
    assert_eq!(
        stroke.points[1].x, 9.5,
        "the stroke ends where the pen lifted"
    );
    assert!(
        ink.stats().resampled >= 8,
        "the clutter was counted, not drawn"
    );
}

/// Undo removes the most recent stroke and nothing else.
#[test]
fn undo_removes_the_most_recent_stroke() {
    let mut ink = page_with(3);
    assert_eq!(ink.stroke_count(), 3);

    assert!(ink.can_undo(), "there is something to take back");
    assert!(ink.undo());
    assert_eq!(ink.stroke_count(), 2);
    assert!(ink.undo());
    assert!(ink.undo());
    assert!(!ink.undo(), "there is nothing left to undo");
    assert!(ink.is_blank());
    assert!(!ink.can_undo(), "and the interface can say so beforehand");
}

/// Redo puts back exactly what undo took away, in the order they went, and never doubles back
/// further than the undos reached.
#[test]
fn redo_puts_back_what_undo_took_away() {
    let mut ink = page_with(3);
    assert!(!ink.can_redo(), "nothing has been taken back yet");

    ink.undo();
    ink.undo();
    assert_eq!(ink.stroke_count(), 1);
    assert!(ink.can_redo());

    assert!(ink.redo());
    assert_eq!(ink.stroke_count(), 2);
    assert_eq!(
        ink.finished()[1].points[0].x,
        10.0,
        "the stroke that came back is the one that went"
    );

    assert!(ink.redo());
    assert_eq!(ink.stroke_count(), 3);
    assert!(!ink.redo(), "and there is nothing left to put forward");
    assert!(!ink.can_redo());
}

/// A stroke drawn after an undo is a new drawing: what was taken back is not put forward again.
#[test]
fn a_stroke_drawn_after_an_undo_ends_the_branch() {
    let mut ink = page_with(2);
    let s = settings();

    ink.undo();
    assert!(ink.can_redo());

    ink.consume(&[reading(7, Phase::Down, 900.0, 0.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 940.0, 0.0, None)], &id(), &s);

    assert!(
        !ink.can_redo(),
        "the new stroke ended the branch the undo left"
    );
    assert!(!ink.redo(), "and there is nothing to put forward");
    assert_eq!(ink.stroke_count(), 2, "the page is what was drawn on it");
}

/// The stroke under the nib is not history: undo takes the stroke before it and leaves the
/// pen's own line — and the pen — exactly as they were.
#[test]
fn undo_leaves_the_line_under_the_nib_alone() {
    let mut ink = page_with(1);
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 500.0, 0.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Move, 600.0, 0.0, Some(0.5))], &id(), &s);
    assert!(ink.open().is_some(), "the pen is drawing");

    assert!(ink.undo());
    assert_eq!(ink.stroke_count(), 1, "the finished stroke was taken back");
    assert_eq!(
        ink.open().map(|open| open.points.len()),
        Some(2),
        "the line being drawn was not touched"
    );

    // The stroke keeps growing: an undo must not leave the model thinking the pen was lifted.
    ink.consume(&[reading(7, Phase::Move, 700.0, 0.0, Some(0.5))], &id(), &s);
    assert_eq!(
        ink.open().map(|open| open.points.len()),
        Some(3),
        "the pen went on drawing"
    );

    ink.consume(&[reading(7, Phase::Up, 700.0, 0.0, None)], &id(), &s);
    assert_eq!(
        ink.stroke_count(),
        1,
        "the stroke the pen was drawing was finished on the page"
    );
    assert!(ink.open().is_none());
}

/// The open stroke's id changes when a new stroke begins, and not as the stroke grows: a layer
/// appends to the geometry it already built only while the id is the same.
#[test]
fn the_open_id_changes_only_when_a_new_stroke_begins() {
    let mut ink = InkDocument::blank();
    let s = settings();

    assert_eq!(ink.open_id(), 0, "no stroke has begun");

    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    let first = ink.open_id();
    assert_ne!(first, 0, "the first stroke has an id");

    ink.consume(&[reading(7, Phase::Move, 20.0, 10.0, Some(0.5))], &id(), &s);
    assert_eq!(ink.open_id(), first, "growing the stroke keeps its id");

    ink.consume(&[reading(7, Phase::Up, 20.0, 10.0, None)], &id(), &s);
    assert_eq!(ink.open_id(), first, "lifting does not change the id");

    ink.consume(&[reading(7, Phase::Down, 30.0, 10.0, Some(0.5))], &id(), &s);
    assert_ne!(ink.open_id(), first, "a new stroke has a new id");
}

/// With nothing finished on the page there is nothing to take back, even while the pen is down.
#[test]
fn a_page_with_no_finished_stroke_has_nothing_to_undo() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);

    assert!(!ink.can_undo());
    assert!(!ink.undo(), "the pen's own line is not history");
    assert!(ink.open().is_some(), "and it is still there");
}

/// Erasing is a change of its own, so it ends the branch an undo left open.
#[test]
fn erasing_ends_the_branch() {
    let mut ink = page_with(2);
    let s = settings();

    ink.undo();
    assert!(ink.can_redo());
    assert_eq!(ink.stroke_count(), 1);

    // The eraser nib passes over the stroke that is still there.
    let mut eraser = reading(7, Phase::Down, 0.0, 0.0, None);
    eraser.eraser = true;
    ink.consume(&[eraser], &id(), &s);

    assert_eq!(
        ink.stroke_count(),
        0,
        "the stroke the eraser touched is gone"
    );
    assert!(!ink.can_redo(), "and the eraser ended the branch");
}

/// Clearing is an edit like any other: undo puts the page back, and what came before it is still behind it.
#[test]
fn clearing_is_an_edit_like_any_other() {
    let mut ink = page_with(3);

    ink.undo();
    assert!(ink.can_undo() && ink.can_redo());

    ink.clear();
    assert!(ink.is_blank());
    assert!(ink.can_undo(), "the page can be put back");

    // And the ink that came back is the ink that was there, with the earlier undo still behind it: the edits
    // made *before* a clear are history too, which is what a list of strokes could never have said.
    assert!(ink.undo());
    assert_eq!(
        ink.stroke_count(),
        2,
        "the page as it was when it was cleared"
    );
    assert!(ink.can_undo(), "and the undo before the clear is there");
    assert!(ink.can_redo());

    assert!(ink.redo());
    assert!(ink.is_blank(), "and the page can be emptied again");
}

/// Turning the page and turning back keeps a page's redo, even though the page itself is empty:
/// a page turn is not an edit.
#[test]
fn a_page_turn_keeps_what_can_be_redone() {
    let mut notes = Notes::new();
    let s = settings();

    notes.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    notes.consume(&[reading(7, Phase::Up, 30.0, 30.0, None)], &id(), &s);
    notes.undo();
    assert!(notes.is_blank(), "the page it was drawn on is empty again");

    notes.go_to(1);
    notes.go_to(0);

    assert!(notes.can_redo(), "the way back survived the page turn");
    assert!(notes.redo());
    assert_eq!(notes.stroke_count(), 1);
    assert_eq!(
        inked(&notes),
        vec![0],
        "and the page counts as written on again"
    );
}

/// Physical pixels are divided by the window's scale exactly once.
#[test]
fn the_dpi_scale_is_applied_once() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(
        &[reading(7, Phase::Down, 150.0, 90.0, Some(0.5))],
        &scaled(1.5),
        &s,
    );
    ink.consume(
        &[reading(7, Phase::Up, 300.0, 180.0, None)],
        &scaled(1.5),
        &s,
    );

    assert_eq!(ink.finished()[0].points[0].x, 100.0);
    assert_eq!(ink.finished()[0].points[1].y, 120.0);
}

/// The eraser removes the strokes it passes over and leaves the rest alone.
#[test]
fn the_eraser_removes_only_what_it_touches() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 0.0, 0.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 40.0, 0.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Down, 500.0, 0.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 540.0, 0.0, None)], &id(), &s);
    assert_eq!(ink.stroke_count(), 2);

    // The eraser nib touches the first stroke only.
    let mut eraser = reading(7, Phase::Down, 20.0, 0.0, None);
    eraser.eraser = true;
    ink.consume(&[eraser], &id(), &s);

    assert_eq!(ink.stroke_count(), 1);
    assert_eq!(ink.finished()[0].points[0].x, 500.0);
    assert_eq!(ink.stats().erased_strokes, 1);
}

#[test]
fn eraser_hits_the_edge_of_its_preview_even_on_a_short_drag() {
    for hardware in [false, true] {
        let mut ink = InkDocument::default();
        let mut s = settings();
        s.erase_radius = 10.;
        let transform = InkTransform {
            scale: 2.,
            zoom: 3.,
            ..id()
        };
        // One page pixel spans six physical pixels. The stroke is 11 page pixels away.
        ink.consume(
            &[
                reading(7, Phase::Down, 180., 246., Some(0.5)),
                reading(7, Phase::Up, 300., 246., None),
            ],
            &transform,
            &s,
        );
        if !hardware {
            ink.set_mode(Tool::Eraser);
        }
        let erase = |phase, y| Reading {
            eraser: hardware,
            ..reading(7, phase, 240., y, None)
        };
        ink.consume(&[erase(Phase::Down, 180.)], &transform, &s);
        assert_eq!(ink.stroke_count(), 1);
        ink.consume(&[erase(Phase::Move, 186.)], &transform, &s);
        assert_eq!(ink.stroke_count(), 0);
        ink.consume(&[erase(Phase::Up, 186.)], &transform, &s);
        assert!(ink.undo());
        s.erase_radius = 11.;
        ink.consume(&[erase(Phase::Down, 180.)], &transform, &s);
        assert_eq!(ink.stroke_count(), 0);
    }
}

/// The two directions of the conversion are inverses: a paper point placed on the sheet comes back
/// as itself, at every zoom, every turn, and with the window's scale in it.
///
/// This is the invariant that lets one function be the definition and the other be derived from it —
/// `sheet_point` is what a pen's readings take and `drawn_point` is what a renderer places things with,
/// and a page turned the wrong way by one of them would show as ink off the page rather than as a
/// failure here.
#[test]
fn placing_a_paper_point_and_reading_it_back_is_the_same_point() {
    let paper = (600.0, 800.0);

    for turns in crate::pages::Quarters::ALL {
        for zoom in [0.5, 1.0, 1.5, 4.0] {
            let transform = InkTransform {
                scale: 2.0,
                zoom,
                origin: (40.0, -120.0),
                paper,
                bar: 0.0,
                rotation: turns,
            };

            for point in [(0.0, 0.0), (12.5, 40.0), (599.0, 799.0), (300.0, 400.0)] {
                // Where it is drawn, in logical pixels, and then in the window's physical ones.
                let placed =
                    transform.drawn_point(crate::paint::drawn_of_paper(point, paper, turns));
                let physical = (placed.0 * transform.scale, placed.1 * transform.scale);
                let back = transform.sheet_point(physical);

                assert!(
                    (back.0 - point.0).abs() < 1e-3 && (back.1 - point.1).abs() < 1e-3,
                    "{point:?} at {turns} turns and {zoom}x came back as {back:?}"
                );
            }
        }
    }
}

/// A renderer's basis and the transform's own point conversion agree about which way up the page is.
///
/// Two renderers build their transforms from `basis` and the ink model maps every reading through
/// `sheet_point`; if the two disagreed, ink would be drawn beside where it was written.
#[test]
fn the_basis_and_the_point_conversion_are_one_mapping() {
    let paper = (600.0, 800.0);

    for turns in crate::pages::Quarters::ALL {
        let transform = InkTransform {
            zoom: 1.0,
            origin: (0.0, 0.0),
            paper,
            rotation: turns,
            ..InkTransform::identity()
        };
        let (base, along_x, along_y) = transform.basis();

        for point in [(0.0, 0.0), (37.5, 12.25), (599.0, 799.0)] {
            let through = (
                base.0 + point.0 * along_x.0 + point.1 * along_y.0,
                base.1 + point.0 * along_x.1 + point.1 * along_y.1,
            );
            let expected = crate::paint::drawn_of_paper(point, paper, turns);

            assert!(
                (through.0 - expected.0).abs() < 1e-3 && (through.1 - expected.1).abs() < 1e-3,
                "{point:?} at {turns} turns: {through:?} against {expected:?}"
            );
        }
    }
}

/// Ink belongs to the paper, not to the window: a reading becomes the place on the sheet that
/// the reader sees the nib at, so zooming moves the ink with the page it was written on.
#[test]
fn ink_lands_where_the_sheet_is_drawn() {
    let mut ink = InkDocument::default();
    let s = settings();

    // A sheet drawn at 2x, its top-left corner 100 px into the window.
    let sheet = zoomed(2.0, (100.0, 60.0));
    ink.consume(
        &[reading(7, Phase::Down, 300.0, 160.0, Some(0.5))],
        &sheet,
        &s,
    );

    let point = ink.open().expect("a stroke").points[0];
    assert_eq!((point.x, point.y), (100.0, 50.0), "(300-100)/2, (160-60)/2");

    // The same reading on a sheet at its own size, drawn at the origin, is the reading.
    let mut flat = InkDocument::default();
    flat.consume(
        &[reading(7, Phase::Down, 300.0, 160.0, Some(0.5))],
        &id(),
        &s,
    );
    let point = flat.open().expect("a stroke").points[0];
    assert_eq!((point.x, point.y), (300.0, 160.0));
}

/// A transform that cannot divide draws the ink where the pen is rather than nowhere.
#[test]
fn a_broken_transform_is_the_identity() {
    let broken = InkTransform {
        scale: 0.0,
        zoom: f32::NAN,
        origin: (10.0, 10.0),
        ..InkTransform::identity()
    };

    assert_eq!(broken.sheet_point((30.0, 30.0)), (20.0, 20.0));
}

/// A stroke's bounds follow it as it grows, so a frame can ask whether the stroke being drawn
/// is on screen before the stroke has ever been closed.
#[test]
fn a_growing_stroke_knows_where_it_is() {
    let mut ink = InkDocument::default();
    let s = settings();

    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Move, 90.0, 70.0, Some(0.5))], &id(), &s);

    let open = ink.open().expect("a stroke");
    assert_eq!(open.bounds, Bounds::new((10.0, 10.0), (90.0, 70.0)));
    assert!(
        open.visible_in(Bounds::new((0.0, 0.0), (50.0, 50.0))),
        "the corner overlaps"
    );
    assert!(
        !open.visible_in(Bounds::new((200.0, 200.0), (300.0, 300.0))),
        "and away does not"
    );
}

/// Off-screen ink is rejected by four comparisons rather than turned into a polygon.
#[test]
fn a_stroke_outside_the_view_is_not_visible() {
    let mut stroke = Stroke::new(InkPoint::new(500.0, 500.0, 2.0), Stroke::DEFAULT_COLOR);
    stroke.points.push(InkPoint::new(540.0, 520.0, 2.0));
    stroke.close();

    assert!(stroke.visible_in(Bounds::new((400.0, 400.0), (600.0, 600.0))));
    assert!(
        stroke.visible_in(Bounds::new((520.0, 480.0), (700.0, 700.0))),
        "overlapping counts"
    );
    assert!(!stroke.visible_in(Bounds::new((0.0, 0.0), (100.0, 100.0))));
    assert!(
        !stroke.visible_in(Bounds::new((600.0, 0.0), (700.0, 100.0))),
        "beside it"
    );
}

/// Ending a stroke must not copy the page's ink.
///
/// The strokes are behind their own `Arc`s precisely so that growing the vector of them is a
/// pointer copy; with the strokes inline, a page holding a thousand of them deep-copied all
/// thousand at every lift. The pointers are the assertion: a copy would move them.
#[test]
fn ending_a_stroke_does_not_copy_the_page() {
    let mut ink = InkDocument::default();
    let s = settings();

    let mut pointers: Vec<*const Stroke> = Vec::new();
    for index in 0..64 {
        let x = index as f32 * 10.0;
        ink.consume(&[reading(7, Phase::Down, x, 0.0, Some(0.5))], &id(), &s);
        ink.consume(&[reading(7, Phase::Up, x + 4.0, 0.0, None)], &id(), &s);

        if index < 63 {
            pointers = ink.finished().iter().map(Arc::as_ptr).collect();
        }
    }

    let after: Vec<*const Stroke> = ink.finished().iter().map(Arc::as_ptr).collect();
    assert_eq!(after.len(), 64);
    assert_eq!(
        &after[..63],
        &pointers[..],
        "the first sixty-three strokes are the same allocations they were"
    );
}

/// A reading that erases nothing must not copy the page — and it is the common one: a drag
/// spends most of its readings over blank paper.
#[test]
fn erasing_blank_paper_does_not_copy_the_page() {
    let mut ink = page_with(200);
    let s = settings();

    // A frame holding a snapshot, exactly as the render path does.
    let frame = Arc::clone(ink.finished());
    assert_eq!(Arc::strong_count(&frame), 2);

    let mut eraser = reading(7, Phase::Move, 0.0, 0.0, None);
    eraser.eraser = true;
    ink.consume(&[eraser], &id(), &s);

    assert_eq!(
        Arc::strong_count(&frame),
        2,
        "the page was copied for a reading that touched nothing"
    );
    assert_eq!(ink.finished().len(), 200);
}

/// Ink stays on the page it was written on.
///
/// This is the bug the per-page model exists for: with one document for the whole note, writing
/// on page one and turning to page two left the writing on screen — laid over a page it was
/// never drawn on, and appended to by the pen.
#[test]
fn ink_stays_on_the_page_it_was_written_on() {
    let mut notes = Notes::new();
    let s = settings();

    notes.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    notes.consume(&[reading(7, Phase::Up, 30.0, 30.0, None)], &id(), &s);

    assert_eq!(notes.stroke_count(), 1, "page one has the stroke");

    notes.go_to(1);
    assert!(notes.is_blank(), "page two is empty");
    assert_eq!(notes.stroke_count(), 0);

    notes.consume(&[reading(7, Phase::Down, 50.0, 50.0, Some(0.5))], &id(), &s);
    notes.consume(&[reading(7, Phase::Up, 70.0, 70.0, None)], &id(), &s);
    assert_eq!(notes.stroke_count(), 1, "page two has its own stroke");

    notes.go_to(0);
    assert_eq!(
        notes.stroke_count(),
        1,
        "page one still has exactly its own"
    );
    assert_eq!(inked(&notes), vec![0, 1], "and both pages are written on");

    // The stroke on page two is the one that starts at (50, 50): erasing where page one's ink
    // is must leave page two alone, and vice versa.
    let first = notes.finished()[0].points[0];
    assert_eq!(
        (first.x, first.y),
        (10.0, 10.0),
        "page one's stroke is its own"
    );
}

/// A page that was written on and left keeps its ink; a page that was never touched stays out
/// of the note.
#[test]
fn a_page_keeps_its_ink_and_a_blank_page_is_not_kept() {
    let mut notes = Notes::new();
    let s = settings();

    notes.go_to(3);
    assert!(notes.is_blank());
    notes.consume(&[reading(7, Phase::Down, 5.0, 5.0, Some(0.5))], &id(), &s);
    notes.consume(&[reading(7, Phase::Up, 9.0, 9.0, None)], &id(), &s);

    // Visiting pages that are not written on must not invent pages.
    notes.go_to(1);
    notes.go_to(2);
    notes.go_to(3);
    assert_eq!(inked(&notes), vec![3], "only the page with ink");
    assert_eq!(notes.stroke_count(), 1, "and its ink came back with it");
    assert_eq!(
        inked(&notes).last().map_or(1, |page| page + 1),
        4,
        "pages 0..=3 exist for turning"
    );
}

/// One stroke written on the page the notes are on, starting at `x`: how a test says which page
/// holds what.
fn write(notes: &mut Notes, s: &Settings, x: f32) {
    notes.consume(&[reading(7, Phase::Down, x, x, Some(0.5))], &id(), s);
    notes.consume(&[reading(7, Phase::Up, x + 4.0, x, None)], &id(), s);
}

/// The tool in hand goes with the *reader*, and not with the page: turning a page does not reach for a
/// different pen.
///
/// The failure this pins down is quiet and compound. The tool is kept on the page's document, because that is
/// where the pen's path reads it, so a page turn that simply swapped documents handed the reader back the tool
/// that page was *last written with* — and the next stroke, on the new page, was laid with it. Highlighting a page
/// and then turning to the next one to take notes put the marker in hand on that page.
#[test]
fn the_tool_in_hand_goes_with_the_reader_from_page_to_page() {
    let s = settings();
    let mut notes = Notes::new();

    notes.set_mode(Tool::Highlighter);
    write(&mut notes, &s, 20.0);

    notes.go_to(1);
    assert_eq!(
        notes.mode(),
        Tool::Highlighter,
        "the page turned to is written on with the tool that was already in hand"
    );

    write(&mut notes, &s, 40.0);
    assert!(
        (alpha_of(notes.finished()[0].color) - HIGHLIGHTER_ALPHA).abs() < 0.01,
        "and the stroke it lays is the marker's"
    );

    // The reader's, both ways round: a page does not remember a tool to hand back, and the reader's
    // choice is the only one there is.
    notes.set_mode(Tool::Pen);
    notes.go_to(0);
    assert_eq!(notes.mode(), Tool::Pen);
    notes.go_to(1);
    assert_eq!(
        notes.mode(),
        Tool::Pen,
        "so the pen stays in hand even back on the page that was highlighted"
    );
}

/// A page read out of the note arrives with its ink and its history — and with no tool of its own, because a
/// document built from a file has none: what is in hand is the reader's, and stays.
///
/// The same rule as the turn above, on the other path that puts a page in front: opening a note, or turning to a
/// page whose ink has not been read yet, builds a document and hands it over (`NoteApp::load_page_ink` →
/// [`Notes::put_page`]), which is a wholesale replacement of the page — the ink comes back, and the pen in hand is
/// still the one the reader was holding.
#[test]
fn a_page_read_out_of_the_note_keeps_the_tool_in_hand() {
    let mut notes = Notes::new();

    notes.set_mode(Tool::Eraser);
    notes.put_page(0, page_with(2));

    assert_eq!(notes.stroke_count(), 2, "the page's ink is what arrived");
    assert_eq!(
        notes.mode(),
        Tool::Eraser,
        "and the tool in hand is the one the reader left it in"
    );
}

/// Deleting the page in front of the reader hands over what followed it *with the tool that was in hand*.
///
/// The page that follows is one the reader may never have been on, so there is nothing of its own to carry — and
/// what the arriving document holds is whatever it was last written with, which is exactly the answer a reader who
/// has just deleted a page does not want ([`Notes::show`]).
#[test]
fn the_page_that_follows_a_deleted_one_keeps_the_tool_in_hand() {
    let s = settings();
    let mut notes = Notes::new();

    write(&mut notes, &s, 10.0);
    notes.go_to(1);
    write(&mut notes, &s, 30.0);
    // What page 1's own document will be left holding: not the reader's answer.
    notes.set_mode(Tool::Lasso);

    notes.go_to(0);
    notes.set_mode(Tool::Eraser);
    notes.remove_at(0);

    assert_eq!(notes.page(), 0, "the reader lands on what followed");
    assert_eq!(notes.stroke_count(), 1, "which is the page written on");
    assert_eq!(
        notes.mode(),
        Tool::Eraser,
        "with the eraser still in hand, rather than the tool that page was last written with"
    );
}

/// Inserting a page renames the pages after it, and the ink moves with the names.
#[test]
fn inserting_a_page_moves_the_ink_with_the_names() {
    let mut notes = Notes::new();
    let s = settings();

    // Page 0 and page 2 written on, page 1 left alone.
    write(&mut notes, &s, 1.0);
    notes.go_to(2);
    write(&mut notes, &s, 50.0);
    assert_eq!(inked(&notes), vec![0, 2]);

    // A page is inserted where page 1 was, and the reader turns to it.
    notes.insert_at(1);
    notes.go_to(1);

    assert!(notes.is_blank(), "the inserted page has no ink");
    assert_eq!(
        inked(&notes),
        vec![0, 3],
        "the page that was at 2 is now at 3"
    );

    notes.go_to(3);
    assert_eq!(notes.stroke_count(), 1, "and its ink moved with it");
    assert_eq!(notes.finished()[0].points[0].x, 50.0);
}

/// The page the ink is on is the page a write is *about*, and it moves with the pages rather
/// than staying at the number the view used to be at.
///
/// This is the number `NoteApp::persist` reads when it asks the ink which page it holds. The two
/// commands that move the page list close the page they are leaving *before* the list moves, so
/// between the move and the turn the view's index is a page nobody is on while the ink is still
/// on the page it was written on: a write that trusted the index filed that page's whole ink
/// under the page that took its place, and the reader met it as the previous page's writing on
/// the new page's sheet.
#[test]
fn a_write_follows_the_ink_and_not_the_page_that_took_its_place() {
    let mut notes = Notes::new();
    let s = settings();

    // A page written on, and a page put in *before* it: the two moves `add_page` makes.
    write(&mut notes, &s, 1.0);
    notes.insert_at(0);

    assert_eq!(
        notes.page(),
        1,
        "the ink says page 1, which is where the note moved it to"
    );
    assert_eq!(
        inked(&notes),
        vec![1],
        "and it is the only page that holds ink"
    );
    assert_eq!(
        notes.stroke_count(),
        1,
        "which is still the stroke that page holds"
    );

    // The page that took its place is a page of its own: blank paper, and a write on it belongs
    // to it rather than to the page that moved along.
    notes.go_to(0);
    assert!(notes.is_blank(), "the page now at 0 is blank paper");
    assert_eq!(notes.page(), 0, "and it is the page the pen is on");
    assert_eq!(
        inked(&notes),
        vec![1],
        "the ink is still only on the page it was written on"
    );
}

/// Deleting a page takes its ink with it, and shows the page that followed.
#[test]
fn deleting_a_page_takes_its_ink_and_shows_the_next_one() {
    let mut notes = Notes::new();
    let s = settings();

    write(&mut notes, &s, 1.0);
    notes.go_to(1);
    write(&mut notes, &s, 20.0);
    notes.go_to(2);
    write(&mut notes, &s, 40.0);
    assert_eq!(inked(&notes), vec![0, 1, 2]);

    // The page being shown is the one deleted: the reader lands on what followed it.
    notes.remove_at(1);

    assert_eq!(inked(&notes), vec![0, 1]);
    assert_eq!(
        notes.stroke_count(),
        1,
        "the page that followed is on screen"
    );
    assert_eq!(
        notes.finished()[0].points[0].x,
        40.0,
        "and it is the page that followed, not the one deleted"
    );

    // Deleting a page *before* the one being read keeps the reader on the same ink.
    notes.go_to(1);
    notes.remove_at(0);
    assert_eq!(notes.stroke_count(), 1);
    assert_eq!(notes.finished()[0].points[0].x, 40.0);
}

/// Reading a note back puts each page's ink where it was written, and the page that was open is
/// the page on screen.
///
/// This is what the app does when it opens a note: pages are *put* into the model one at a time
/// as they are turned to, rather than the whole note being loaded at once — see
/// `NoteApp::load_page_ink` — so the model has to put a page where a page belongs.
#[test]
fn putting_pages_back_restores_a_note() {
    let mut notes = Notes::new();

    // Two pages read out of the note, and the pen is turned to the second of them.
    notes.go_to(5);
    notes.put_page(5, page_with(4));
    notes.put_page(2, page_with(3));

    assert_eq!(
        notes.stroke_count(),
        4,
        "the page that was open is the one on screen"
    );
    assert_eq!(inked(&notes), vec![2, 5]);

    notes.go_to(2);
    assert_eq!(
        notes.stroke_count(),
        3,
        "and the other page is where it was read from"
    );
}

/// The pages that hold ink, in page order: what a save would write out.
///
/// The model used to answer this itself — `Notes::written_pages` — and the *note* answers it now,
/// out of its database (see [`crate::store::NoteStore::pages`]), so the tests read the model's own
/// map directly: this module is the model, and what it is holding is what is being tested.
fn inked(notes: &Notes) -> Vec<usize> {
    let mut pages: Vec<usize> = notes
        .taken
        .iter()
        .filter(|(_, ink)| !ink.is_blank())
        .map(|(page, _)| *page)
        .collect();

    if !notes.current.is_blank() {
        pages.push(notes.page);
    }

    pages.sort_unstable();
    pages.dedup();
    pages
}

/// A page of `count` two-point strokes, each 10 px apart, for the tests above.
fn page_with(count: usize) -> InkDocument {
    let mut ink = InkDocument::default();
    let s = settings();

    for index in 0..count {
        let x = (index % 40) as f32 * 10.0;
        let y = (index / 40) as f32 * 10.0;
        ink.consume(&[reading(7, Phase::Down, x, y, Some(0.5))], &id(), &s);
        ink.consume(&[reading(7, Phase::Up, x + 4.0, y, None)], &id(), &s);
    }

    ink
}

/// The first point of every stroke, which is what says whether an order held.
fn first_x(ink: &InkDocument) -> Vec<f32> {
    ink.finished()
        .iter()
        .map(|stroke| stroke.points.first().map(|point| point.x).unwrap_or(0.0))
        .collect()
}

/// A page of `count` strokes of 40 points each: enough ink to look like a written page.
fn written_page(count: usize) -> InkDocument {
    let mut ink = InkDocument::default();

    for index in 0..count {
        let mut samples = Vec::with_capacity(41);
        let x = (index % 20) as f32 * 40.0;
        let y = (index / 20) as f32 * 60.0;
        samples.push(reading(7, Phase::Down, x, y, Some(0.5)));

        for step in 1..40 {
            // Two pixels apart: above the resampler's spacing, so every one is kept.
            samples.push(reading(
                7,
                Phase::Move,
                x + step as f32 * 2.0,
                y + (step % 7) as f32,
                Some(0.5),
            ));
        }
        samples.push(reading(7, Phase::Up, x + 80.0, y, None));
        ink.consume(&samples, &id(), &settings());
    }

    ink
}

/// `count` readings along a wave, 2 px apart, as one batch.
fn a_wave(count: usize) -> Vec<Reading> {
    let mut samples = Vec::with_capacity(count + 2);
    samples.push(reading(7, Phase::Down, 0.0, 0.0, Some(0.5)));

    for step in 1..count {
        let angle = step as f32 * 0.05;
        samples.push(reading(
            7,
            Phase::Move,
            step as f32 * 2.0,
            angle.sin() * 20.0,
            Some(0.5),
        ));
    }

    samples.push(reading(7, Phase::Up, count as f32 * 2.0, 0.0, None));
    samples
}

/// What the ink model costs, measured rather than guessed.
///
/// The budgets here are deliberately loose — an order of magnitude above what this machine
/// measures, and they have to hold in a debug build too. They are not a speed target; they
/// guard the *shape* of the hot paths. A copy that used to be a move, or a rebuild that used
/// to be a cache hit, changes the order of magnitude and fails here rather than in somebody's
/// hand.
///
/// Run `cargo test --release -- --nocapture measures_the_ink_costs` for the numbers.
#[test]
fn measures_the_ink_costs() {
    let s = settings();
    let call = |elapsed: std::time::Duration, calls: u32| {
        elapsed.as_secs_f64() * 1_000_000.0 / f64::from(calls)
    };

    // ── Reading a batch into ink: one pump wake of the writing loop ──────
    let batch = a_wave(240);
    let mut ink = InkDocument::default();
    let rounds = 200;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        ink.clear();
        ink.consume(&batch, &id(), &s);
    }
    let consumed = started.elapsed();

    // ── Closing a stroke: the ribbon geometry ────────────────────────────
    let mut closings = Vec::new();
    for points in [100usize, 1_000, 3_000] {
        let mut stroke = Stroke::new(InkPoint::new(0.0, 0.0, 2.0), Stroke::DEFAULT_COLOR);
        for step in 1..points {
            stroke
                .points
                .push(InkPoint::new(step as f32 * 2.0, (step % 11) as f32, 2.0));
        }

        let rounds = 20;
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            stroke.close();
        }
        closings.push((points, started.elapsed() / rounds));
    }

    // ── The detail a zoom asks for: what a frame pays at 16x ─────────────
    //
    // The stroke under the nib is closed on *every* frame, and a zoomed sheet is what asks for the
    // most pieces (see `FACET` and `MAX_STEPS`) — so this is the number that says whether writing
    // while zoomed in still fits in a frame. A shape of the same size as a note's own writing: a
    // thousand points three quarters of a pixel apart.
    let mut zoomed = Vec::new();
    for zoom in [1.0f32, 4.0, 16.0] {
        let mut stroke = Stroke::new(InkPoint::new(0.0, 0.0, 2.0), Stroke::DEFAULT_COLOR);
        for step in 1..1_000 {
            let angle = step as f32 * 0.0125;
            stroke
                .points
                .push(InkPoint::new(60.0 * angle.cos(), 60.0 * angle.sin(), 2.0));
        }

        let rounds = 20;
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            stroke.close_at(zoom);
        }
        zoomed.push((zoom, stroke.outline.len(), started.elapsed() / rounds));
    }

    // ── Ending a stroke on a page that is already full ───────────────────
    let mut page = written_page(2_000);
    let rounds = 100;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        page.consume(&[reading(7, Phase::Down, 5.0, 5.0, Some(0.5))], &id(), &s);
        page.consume(&[reading(7, Phase::Up, 9.0, 5.0, None)], &id(), &s);
    }
    let appended = started.elapsed() / rounds;

    // ── An eraser reading that actually erases something ────────────────
    let mut hit_page = written_page(2_000);
    let mut eraser = reading(7, Phase::Move, 0.0, 0.0, None);
    eraser.eraser = true;
    let stroke_point = hit_page.finished()[1].points[0];
    let hits = 100u32;
    let started = std::time::Instant::now();
    for _ in 0..hits {
        eraser.pixel = Point::new(stroke_point.x, stroke_point.y);
        hit_page.consume(&[eraser], &id(), &s);
    }
    let erased_hit = started.elapsed();

    // ── What the eraser used to cost, kept as the reason it does not ─────
    //
    // Every reading — hit or miss — used to deep-copy the whole page: one `Stroke` clone per
    // stroke on it, points and ribbon outline and all. Nothing calls this path any more; it is
    // measured so that the reason the strokes are behind their own `Arc`s is a number rather
    // than a memory.
    let page = written_page(2_000);
    let rounds = 50;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        let deep: Vec<Stroke> = page
            .finished()
            .iter()
            .map(|stroke| (**stroke).clone())
            .collect();
        std::hint::black_box(deep);
    }
    let used_to_be = started.elapsed() / rounds;

    // ── An eraser dragged over blank paper, which is most of a drag ──────
    let mut page = written_page(2_000);
    let mut eraser = reading(7, Phase::Move, 0.0, 0.0, None);
    eraser.eraser = true;
    let drags = 500u32;
    let started = std::time::Instant::now();
    for step in 0..drags {
        eraser.pixel = Point::new(-500.0 - step as f32, -500.0);
        page.consume(&[eraser], &id(), &s);
    }
    let erased = started.elapsed();

    // ── Culling: asking a full page whether each stroke is on screen ─────
    let rect = Bounds::new((0.0, 0.0), (800.0, 600.0));
    let rounds = 200;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        for stroke in page.finished().iter() {
            std::hint::black_box(stroke.visible_in(rect));
        }
    }
    let culled = started.elapsed() / rounds;

    eprintln!("\n── ink, measured ──────────────────────────────────────────────");
    eprintln!(
        "  240 readings, one pump wake          {:>9.1} us",
        call(consumed / rounds, 1)
    );
    for (points, elapsed) in &closings {
        eprintln!("  close a {points:>4}-point stroke         {elapsed:>9.1?}");
    }
    for (zoom, vertices, elapsed) in &zoomed {
        eprintln!(
            "  close 1000 points for a {zoom:>4.0}x sheet {elapsed:>9.1?}   ({} vertices)",
            vertices / 2
        );
    }
    eprintln!("  end a stroke on a 2000-stroke page   {appended:>9.1?}");
    eprintln!(
        "  one erase reading, blank paper       {:>9.1} us",
        call(erased, drags)
    );
    eprintln!("  cull a 2000-stroke page              {culled:>9.1?}");
    eprintln!(
        "  one erase reading, hitting ink       {:>9.1} us",
        call(erased_hit, hits)
    );
    eprintln!(
        "  ...the copy that used to happen      {used_to_be:>9.1?}   (per reading, hit or miss)"
    );
    eprintln!("───────────────────────────────────────────────────────────────\n");

    // ── The budgets ──────────────────────────────────────────────────────
    assert!(
        call(consumed / rounds, 1) < 20_000.0,
        "240 readings taking over 20 ms is not a real-time ink model"
    );
    for (points, elapsed) in &closings {
        assert!(
            elapsed.as_millis() < 200,
            "closing a {points}-point stroke took {elapsed:?}"
        );
    }
    for (zoom, _, elapsed) in &zoomed {
        assert!(
            elapsed.as_millis() < 20,
            "closing a stroke for a {zoom}x sheet took {elapsed:?}, which is not a frame"
        );
    }
    assert!(
        appended.as_millis() < 50,
        "ending a stroke on a full page took {appended:?}"
    );
    assert!(
        call(erased, drags) < 500.0,
        "an erase reading that touched nothing took {:?}",
        erased / drags
    );
    assert!(
        culled.as_micros() < 2_000,
        "culling a full page took {culled:?}"
    );
}

/// A zoom crossing a rung boundary rebuilds every stroke on the page, and that rebuild is the whole
/// of what a pinch's frame pays at the moment it crosses.
///
/// It is measured because it is the one cost a zoom cannot spread across frames cheaply: the rung moves
/// in steps, so the step lands in whichever frame the hand happens to cross it in — and a page of eight
/// thousand strokes is a page whose crossing someone would feel. The number is what decided two things:
/// to take the rebuild out of the frame that crosses it (`request_detail` records the ask, the pump
/// builds it between frames), and to spread the build over the pool rather than run it in a `for` loop.
/// The pool turned 23.6 ms into 5.0 ms on a twelve-core M6, which is the difference between three and a
/// half frames at 144 Hz and one third of one.
///
/// Run `cargo test --release -- --nocapture measures_the_rung_costs` for the numbers.
#[test]
fn measures_the_rung_costs() {
    eprintln!("\n── a zoom rung, measured ──────────────────────────────────────");

    // How many threads the rung rebuild actually spreads over, which is the claim the timing rests on:
    // a build that ran on one core would show 1 here however fast the machine is.
    {
        use std::collections::BTreeSet;
        use std::sync::Mutex;

        let seen = Mutex::new(BTreeSet::new());
        let mut page = written_page(8_182);
        page.request_detail(2.25);
        Arc::make_mut(&mut page.finished)
            .par_iter_mut()
            .for_each(|stroke| {
                seen.lock()
                    .expect("no panic")
                    .insert(format!("{:?}", std::thread::current().id()));
                Arc::make_mut(stroke).freeze(detail_zoom(2.25), Tip::Curved);
            });
        let threads = seen.lock().expect("no panic").len();
        eprintln!("  threads the rebuild spread over      {threads:>9}");
        assert!(
            threads > 1 || std::thread::available_parallelism().map_or(true, |n| n.get() == 1),
            "the rung rebuild ran on one core, so the pool was not used"
        );
    }

    for count in [500usize, 2_000, 8_182] {
        // The page as written: every stroke is already detailed for the zoom it was written at.
        let mut page = written_page(count);
        let at_one = page.finished()[0].outline.len();

        // Two rungs a step apart, alternated so that every call is a real rebuild and never a cache
        // hit — `detail_zoom` rounds up, so 1.0 and 2.25 are two different rungs.
        let rounds = 6u32;
        let started = std::time::Instant::now();
        for step in 0..rounds {
            let zoom = if step % 2 == 0 { 2.25 } else { 1.0 };
            page.set_zoom(zoom);
        }
        let elapsed = started.elapsed() / rounds;

        eprintln!(
            "  {count:>5} strokes, one rung            {elapsed:>9.1?}   ({} vertices at 1:1)",
            at_one / 2
        );
    }

    // ── What a *frame* now pays for that rung ────────────────────────────
    //
    // The request is what `render` does; the build is what the pump does. The first must be free — it
    // is a comparison and a store — and the second is the whole of the 23.7 ms above. That split is
    // the fix, so it is measured rather than asserted about.
    let mut page = written_page(8_182);
    let rounds = 20u32;
    let started = std::time::Instant::now();
    for step in 0..rounds {
        let zoom = if step % 2 == 0 { 2.25 } else { 1.0 };
        std::hint::black_box(page.request_detail(zoom));
    }
    let requested = started.elapsed() / rounds;

    eprintln!("  ...what a frame pays (the request)   {requested:>9.1?}");

    // ── A pan, for comparison ────────────────────────────────────────────
    //
    // A pan rebuild is *not* the rung rebuild: nothing re-derives an outline. It is the cull — asking each
    // stroke whether it is on screen — plus turning the survivors' already-built outlines into triangles.
    // The cull is what the surface's `refresh_ink` pays when a scroll leaves the region it built for, so
    // this is the number that says whether a pan needs the same treatment a zoom got. It is two orders of
    // magnitude cheaper, which is why it does not.
    let page = written_page(8_182);
    let rect = Bounds::new((0.0, 0.0), (800.0, 600.0));
    let rounds = 50u32;

    let started = std::time::Instant::now();
    for _ in 0..rounds {
        let mut on_screen = 0usize;
        for stroke in page.finished().iter() {
            if stroke.visible_in(rect) {
                on_screen += stroke.outline.len();
            }
        }
        std::hint::black_box(on_screen);
    }
    let pan_cull = started.elapsed() / rounds;

    eprintln!("  a pan's cull, 8,182 strokes         {pan_cull:>9.1?}");
    eprintln!("───────────────────────────────────────────────────────────────\n");

    assert!(
        requested.as_micros() < 1_000 || cfg!(debug_assertions),
        "asking for a rung took {requested:?}, which is not free"
    );

    // A pan's cull is not a rung: a thousandth of the work, so it has no need of the pump. If this ever
    // grows to a frame's worth, a pan will want the same split a zoom got — this is the number that
    // decides it.
    assert!(
        pan_cull.as_micros() < 2_000 || cfg!(debug_assertions),
        "culling a page for a pan took {pan_cull:?}, which is a frame's budget"
    );
}

/// The pool rebuilds a page into exactly the geometry a single loop would have.
///
/// `build_detail` runs one stroke per core now, and the stakes of getting that wrong are silent: a
/// stroke rebuilt on the wrong detail draws at the wrong fineness, and a stroke missed altogether draws
/// as nothing. So the parallel build is checked against the same page rebuilt one stroke at a time
/// through the public path a single stroke has — not against itself with `par_iter` swapped out, which
/// would only prove the two calls agree.
#[test]
fn a_parallel_rung_build_matches_a_serial_one() {
    let mut page = written_page(300);

    // Build one rung in parallel, the way the pump does.
    assert!(page.set_zoom(8.0), "8x is a new rung");
    let parallel: Vec<(Vec<[f32; 2]>, Vec<note_format::ink::InkPoint>)> = page
        .finished()
        .iter()
        .map(|stroke| (stroke.outline.clone(), stroke.points.clone()))
        .collect();

    // Every stroke carries the detail it was built for, and none was left behind at the old one.
    let detail = detail_zoom(8.0);
    for stroke in page.finished().iter() {
        let mut alone = stroke.as_ref().clone();
        alone.freeze(detail, Tip::Curved);
        assert_eq!(
            stroke.outline, alone.outline,
            "a stroke rebuilt in the pool differs from the same stroke rebuilt alone"
        );
    }

    // And going back to 1:1 rebuilds all of them again, rather than leaving any at 8x.
    assert!(page.set_zoom(1.0), "1:1 is another rung");
    for (index, stroke) in page.finished().iter().enumerate() {
        let (before, points) = &parallel[index];
        assert_eq!(&stroke.points, points, "a rebuild moved the ink itself");
        assert_ne!(
            &stroke.outline, before,
            "stroke {index} kept its 8x outline after a 1:1 rebuild"
        );
    }
}

/// A zoom's new detail is asked for by the frame and built by the pump, and the page keeps drawing the
/// detail it has until then.
///
/// This is the whole of why a pinch on a long page is smooth: the frame that crosses a rung used to
/// rebuild every stroke inside itself — 23.7 ms on a page of 8,182 — and now it records the ask.
#[test]
fn a_zoom_asks_for_a_rung_and_the_pump_builds_it() {
    let mut page = written_page(40);
    let at_one = page.finished()[0].outline.len();

    // A page the pen wrote and nothing has drawn yet: its strokes were closed at 1:1 (see `Stroke::close`)
    // but the page has never been *detailed*, so the first ask is real work.
    assert_eq!(page.detail().0, None, "nothing has detailed this page yet");

    // The frame asks, and pays nothing but the ask: the page is still drawn at the detail it had.
    assert!(page.request_detail(8.0), "8x is a new rung");
    assert_eq!(
        page.finished()[0].outline.len(),
        at_one,
        "the frame that asked must not have rebuilt anything"
    );
    assert_eq!(
        page.detail(),
        (None, Some(detail_zoom(8.0))),
        "not detailed yet, and asked for 8x"
    );

    // Asking again for the same rung is free: a pinch that stays inside a rung owes nothing.
    assert!(!page.request_detail(8.2), "the same rung is not a new ask");

    // The pump builds it, and the page is now drawn for what was asked.
    assert!(page.build_detail(), "the ask was owed");
    assert_eq!(
        page.detail(),
        (Some(detail_zoom(8.0)), Some(detail_zoom(8.0))),
        "drawn at the rung asked for"
    );

    // And nothing is owed any more, so a still page asks the pump for nothing.
    assert!(!page.build_detail(), "there is nothing left to build");

    // A second zoom to a different rung is the case that matters for a pinch: the page keeps drawing
    // 8x while 1:1 is asked for, which is the whole point of not building in the frame.
    let at_eight = page.finished()[0].outline.len();
    assert!(page.request_detail(1.0), "1:1 is another rung");
    assert_eq!(
        page.finished()[0].outline.len(),
        at_eight,
        "still drawn at 8x while 1:1 is built"
    );
    assert_eq!(
        page.detail(),
        (Some(detail_zoom(8.0)), Some(detail_zoom(1.0))),
        "drawn at one rung, asked for another"
    );
}

/// A straight stroke written from one point to another, as one batch.
///
/// Laid down with the pen, so the tests below start from a page of ordinary writing: the lasso's job is
/// to take ink that is already there. (The older `write` above is one tap, for the tests about which
/// page holds what.)
fn write_line(ink: &mut InkDocument, from: (f32, f32), to: (f32, f32), steps: usize) {
    let mut samples = vec![reading(7, Phase::Down, from.0, from.1, Some(0.5))];

    for step in 1..steps {
        let t = step as f32 / steps as f32;
        samples.push(reading(
            7,
            Phase::Move,
            from.0 + (to.0 - from.0) * t,
            from.1 + (to.1 - from.1) * t,
            Some(0.5),
        ));
    }

    samples.push(reading(7, Phase::Up, to.0, to.1, None));
    ink.consume(&samples, &id(), &settings());
}

/// Sweeps a lasso around a rectangle: down at one corner, round the other three, lift.
///
/// The loop is closed by its last edge back to the first point (see [`inside_loop`]), so three corners
/// are a rectangle. The lasso is put in hand first, because the readings alone cannot say which tool they
/// are: the *model's* mode decides that, exactly as a real pen's does.
fn sweep(ink: &mut InkDocument, from: (f32, f32), to: (f32, f32)) {
    ink.set_mode(Tool::Lasso);

    let (x0, y0) = from;
    let (x1, y1) = to;
    let corners = [(x1, y0), (x1, y1), (x0, y1)];

    let mut samples = vec![reading(7, Phase::Down, x0, y0, Some(0.5))];
    let mut at = from;

    for corner in corners {
        for step in 1..=20 {
            let t = step as f32 / 20.0;
            let x = at.0 + (corner.0 - at.0) * t;
            let y = at.1 + (corner.1 - at.1) * t;
            samples.push(reading(7, Phase::Move, x, y, Some(0.5)));
        }

        at = corner;
    }

    samples.push(reading(7, Phase::Up, x0, y1, None));
    ink.consume(&samples, &id(), &settings());
}

/// A page with three strokes written side by side, and the lasso in hand.
fn three_strokes() -> InkDocument {
    let mut ink = InkDocument::default();
    write_line(&mut ink, (100.0, 100.0), (200.0, 140.0), 20);
    write_line(&mut ink, (300.0, 100.0), (400.0, 140.0), 20);
    write_line(&mut ink, (500.0, 100.0), (600.0, 140.0), 20);
    ink.set_mode(Tool::Lasso);
    ink
}

/// The lasso takes the ink its loop encloses, and only that ink.
#[test]
fn a_loop_takes_the_ink_it_encloses() {
    let mut ink = InkDocument::default();
    write_line(&mut ink, (100.0, 100.0), (200.0, 140.0), 20);
    write_line(&mut ink, (400.0, 100.0), (500.0, 140.0), 20);
    ink.set_mode(Tool::Lasso);

    sweep(&mut ink, (80.0, 80.0), (300.0, 300.0));

    assert_eq!(ink.selected_count(), 1, "the writing inside the loop");
    assert!(ink.selected()[0], "which is the first stroke");
    assert!(!ink.selected()[1], "and not the one beside it");
    assert!(ink.lasso().is_none(), "the loop is gone once it is closed");
}

/// A second loop takes the place of the first, and a loop around nothing leaves nothing in hand.
#[test]
fn a_loop_replaces_the_selection_it_follows() {
    let mut ink = three_strokes();

    sweep(&mut ink, (80.0, 80.0), (250.0, 200.0));
    assert_eq!(ink.selected_count(), 1, "the first stroke");

    // Swept around the *last* stroke: what the first loop took is let go of, not added to.
    sweep(&mut ink, (480.0, 80.0), (650.0, 200.0));
    assert_eq!(ink.selected_count(), 1);
    assert_eq!(
        ink.selected().iter().position(|flag| *flag),
        Some(2),
        "and it is the third stroke now"
    );

    sweep(&mut ink, (900.0, 900.0), (1000.0, 1000.0));
    assert_eq!(ink.selected_count(), 0, "a loop around nothing");
    assert!(!ink.has_selection());
}

/// A press on the ink in hand takes hold of it, and a press beside it sweeps a new loop.
#[test]
fn a_press_on_the_selection_takes_hold_of_it() {
    let mut ink = three_strokes();
    sweep(&mut ink, (80.0, 80.0), (250.0, 200.0));
    assert_eq!(ink.selected_count(), 1);

    // Down on the selected stroke, and a hand that moves: the offset follows, the ink does not.
    ink.consume(
        &[reading(7, Phase::Down, 150.0, 120.0, Some(0.5))],
        &id(),
        &settings(),
    );
    assert_eq!(ink.drag_offset(), (0.0, 0.0), "a press is not yet a drag");

    ink.consume(
        &[reading(7, Phase::Move, 170.0, 130.0, Some(0.5))],
        &id(),
        &settings(),
    );
    assert_eq!(ink.drag_offset(), (20.0, 10.0), "the hand has moved");
    assert_eq!(
        (ink.finished()[0].points[0].x, ink.finished()[0].points[0].y),
        (100.0, 100.0),
        "and the ink has not moved at all: only where it is drawn"
    );
    assert_eq!(ink.shifted(), 0, "nothing has been put down yet");

    // Beside the selected ink instead: a new loop, which lets the selection go.
    ink.consume(
        &[reading(7, Phase::Down, 550.0, 120.0, Some(0.5))],
        &id(),
        &settings(),
    );
    assert_eq!(ink.drag_offset(), (0.0, 0.0));
    assert!(ink.lasso().is_some(), "a loop is being swept");
    assert_eq!(
        ink.selected_count(),
        0,
        "and the old selection is let go of"
    );
}

/// Putting a drag down moves the ink once, keeps it in hand, and counts as an edit to save.
#[test]
fn putting_a_drag_down_moves_the_ink() {
    let mut ink = three_strokes();
    sweep(&mut ink, (80.0, 80.0), (250.0, 200.0));

    let changed = ink.consume(
        &[
            reading(7, Phase::Down, 150.0, 120.0, Some(0.5)),
            reading(7, Phase::Move, 170.0, 140.0, Some(0.5)),
            reading(7, Phase::Up, 190.0, 160.0, None),
        ],
        &id(),
        &settings(),
    );

    assert!(changed, "the readings changed the page");
    assert_eq!(ink.drag_offset(), (0.0, 0.0), "the drag is over");
    assert_eq!(ink.shifted(), 1, "and the page has been shifted once");

    let stroke = &ink.finished()[0];
    assert_eq!((stroke.points[0].x, stroke.points[0].y), (140.0, 140.0));
    assert_eq!(
        stroke.bounds,
        Bounds::new((140.0, 140.0), (240.0, 180.0)),
        "the bounds moved with the points, which is what the eraser hit-tests"
    );
    assert_eq!(
        ink.finished()[1].points[0].x,
        300.0,
        "and the ink beside it did not move"
    );
    assert_eq!(ink.selected_count(), 1, "what was dragged is still in hand");
}

/// A drag nobody finished is put down where the hand got to: a lift that never arrived loses nothing.
#[test]
fn a_drag_that_never_lifts_is_put_down_where_it_got_to() {
    let mut ink = three_strokes();
    sweep(&mut ink, (80.0, 80.0), (250.0, 200.0));

    ink.consume(
        &[
            reading(7, Phase::Down, 150.0, 120.0, Some(0.5)),
            reading(7, Phase::Move, 170.0, 140.0, Some(0.5)),
            reading(7, Phase::Leave, 190.0, 160.0, None),
        ],
        &id(),
        &settings(),
    );

    // Moved to where the hand *got* to — the last reading that moved it, by `(20.0, 20.0)` — and not to
    // where the leaving reading says the pointer was: that position is not somewhere the reader took the
    // ink, which is the rule the pen's own `Leave` follows too.
    assert_eq!(ink.finished()[0].points[0].x, 120.0, "moved, not lost");
    assert_eq!(ink.shifted(), 1);
}

/// Deleting the selection removes exactly those strokes, and leaves the rest in order.
#[test]
fn deleting_the_selection_removes_those_strokes() {
    let mut ink = three_strokes();
    sweep(&mut ink, (280.0, 80.0), (450.0, 200.0));
    assert_eq!(ink.selected_count(), 1, "the second stroke");

    assert_eq!(ink.delete_selected(), 1);
    assert_eq!(ink.finished().len(), 2);
    assert_eq!(
        ink.finished()[0].points[0].x,
        100.0,
        "the first is untouched"
    );
    assert_eq!(
        ink.finished()[1].points[0].x,
        500.0,
        "the third took its place"
    );
    assert!(!ink.has_selection(), "the selection went with the ink");
    assert_eq!(
        ink.delete_selected(),
        0,
        "and there is nothing to delete twice"
    );

    // And it can be taken back, which is the difference between an edit and a list of strokes: the removal is
    // *filed*, so undo puts the stroke back where it was rather than taking the newest survivor away.
    assert!(ink.can_undo());
    assert!(ink.undo());
    assert_eq!(ink.finished().len(), 3, "the deleted stroke is back");
    assert_eq!(
        ink.finished()[1].points[0].x,
        300.0,
        "and it is back in its own place, not at the end"
    );
}

/// The flags stay in step with the strokes through every edit that renumbers them.
///
/// The whole point of a mask: it is one list in two halves, and a half that drifted would highlight — or
/// delete — the wrong lines. Every edit that changes the stroke list is walked here: a finished stroke, an
/// undo, a redo, an erase, and a delete.
#[test]
fn the_selection_is_kept_in_step_with_the_strokes() {
    let mut ink = three_strokes();

    // The *last* stroke in hand, so an undo of it has a flag to let go of.
    sweep(&mut ink, (480.0, 80.0), (650.0, 200.0));
    assert_eq!(ink.selected_count(), 1);

    assert!(ink.undo());
    assert_eq!(ink.selected().len(), 2, "a flag per stroke, still");
    assert_eq!(ink.selected_count(), 0, "and the flag went with the stroke");

    assert!(ink.redo());
    assert_eq!(ink.selected().len(), 3);
    assert_eq!(
        ink.selected_count(),
        0,
        "a stroke put back is new ink, and not in hand"
    );

    // A stroke written afterwards grows both lists.
    ink.set_mode(Tool::Pen);
    write_line(&mut ink, (700.0, 300.0), (760.0, 320.0), 10);
    assert_eq!(ink.selected().len(), 4, "the flags followed the new stroke");
    assert_eq!(ink.selected_count(), 0);

    // An erase filters both: the flags of the strokes that went go with them.
    sweep(&mut ink, (80.0, 80.0), (650.0, 200.0));
    assert_eq!(ink.selected_count(), 3, "everything but the newest stroke");
    ink.set_mode(Tool::Eraser);
    ink.consume(
        &[reading(7, Phase::Down, 150.0, 120.0, Some(0.5))],
        &id(),
        &settings(),
    );
    assert_eq!(ink.finished().len(), 3, "the first stroke was erased");
    assert_eq!(ink.selected().len(), ink.finished().len());
    assert_eq!(
        ink.selected_count(),
        2,
        "and the flag of the erased stroke went with it"
    );

    // And a command lets the lot go.
    assert!(ink.deselect());
    assert_eq!(ink.selected_count(), 0);
    assert!(!ink.deselect(), "asking twice does nothing");
}

/// A selection belongs to its page: turning away and back leaves the same strokes in hand.
#[test]
fn a_selection_belongs_to_its_page() {
    let mut notes = Notes::default();
    write_line(&mut notes, (100.0, 100.0), (200.0, 140.0), 20);
    notes.set_mode(Tool::Lasso);
    sweep(&mut notes, (80.0, 80.0), (250.0, 200.0));
    assert_eq!(notes.selected_count(), 1);

    notes.go_to(1);
    assert_eq!(
        notes.selected_count(),
        0,
        "the page turned to has nothing in hand"
    );

    notes.go_to(0);
    assert_eq!(
        notes.selected_count(),
        1,
        "and the one turned back to still has"
    );
}

/// A page turned away from is left with its selection, and without a gesture nobody finished.
#[test]
fn a_page_turn_ends_a_gesture_in_flight() {
    let mut notes = Notes::default();
    write_line(&mut notes, (100.0, 100.0), (200.0, 140.0), 20);
    notes.set_mode(Tool::Lasso);

    // A *drag* in flight: the selection is in hand and has been taken somewhere.
    sweep(&mut notes, (80.0, 80.0), (250.0, 200.0));
    notes.consume(
        &[
            reading(7, Phase::Down, 150.0, 120.0, Some(0.5)),
            reading(7, Phase::Move, 170.0, 140.0, Some(0.5)),
        ],
        &id(),
        &settings(),
    );
    assert_eq!(notes.drag_offset(), (20.0, 20.0));

    notes.go_to(1);
    notes.go_to(0);

    assert_eq!(
        notes.drag_offset(),
        (0.0, 0.0),
        "a drag nobody put down did not come back with the page"
    );
    assert_eq!(
        notes.selected_count(),
        1,
        "and the selection — which is a fact about the writing — did"
    );
    assert_eq!(
        notes.finished()[0].points[0].x,
        100.0,
        "and nothing was moved by it either, because a drag moves nothing until it is put down"
    );

    // A *sweep* in flight, on its own page: the loop is not ink and did not come back. It had also already
    // let the old selection go when it began — a press beside the ink starts a new region.
    let mut notes = Notes::default();
    write_line(&mut notes, (100.0, 100.0), (200.0, 140.0), 20);
    notes.set_mode(Tool::Lasso);
    sweep(&mut notes, (80.0, 80.0), (250.0, 200.0));
    notes.consume(
        &[reading(7, Phase::Down, 400.0, 400.0, Some(0.5))],
        &id(),
        &settings(),
    );
    assert!(notes.lasso().is_some(), "a loop is in flight");

    notes.go_to(1);
    notes.go_to(0);

    assert!(
        notes.lasso().is_none(),
        "a half-swept loop did not come back with the page"
    );
    assert_eq!(
        notes.selected_count(),
        0,
        "nor the selection it had let go of"
    );
}

/// The loop's rule: a point inside is inside, a point outside is not, and the loop closes itself.
///
/// Asked of [`Loop`], which is what the lasso actually uses: the prepared form sorts the edges so a question
/// only visits the ones that can reach its row, and a test that exercised the plain walk instead would pass
/// while the real one was wrong.
#[test]
fn a_point_is_inside_a_loop_by_the_even_odd_rule() {
    // A square of four points: the closing edge runs from the last point back to the first.
    let square: Vec<InkPoint> = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]
        .iter()
        .map(|(x, y)| InkPoint::new(*x, *y, 1.0))
        .collect();
    let square = Loop::of(&square);

    assert!(square.contains((50.0, 50.0)));
    assert!(!square.contains((150.0, 50.0)), "beside it");
    assert!(!square.contains((-10.0, 50.0)), "on the other side");
    assert!(!square.contains((50.0, 150.0)), "above it");
    assert!(!square.contains((50.0, -10.0)), "below it");

    // A loop with a bite taken out of it: a point in the bite is outside, by the same rule.
    let bitten: Vec<InkPoint> = [
        (0.0, 0.0),
        (100.0, 0.0),
        (100.0, 100.0),
        (60.0, 100.0),
        (60.0, 40.0),
        (40.0, 40.0),
        (40.0, 100.0),
        (0.0, 100.0),
    ]
    .iter()
    .map(|(x, y)| InkPoint::new(*x, *y, 1.0))
    .collect();
    let bitten = Loop::of(&bitten);

    assert!(bitten.contains((20.0, 20.0)));
    assert!(bitten.contains((80.0, 20.0)));
    assert!(!bitten.contains((50.0, 80.0)), "the bite is not enclosed");

    // A line is not a region: two readings enclose nothing, so nothing is inside them.
    let line: Vec<InkPoint> = [(0.0, 0.0), (100.0, 0.0)]
        .iter()
        .map(|(x, y)| InkPoint::new(*x, *y, 1.0))
        .collect();

    assert!(!Loop::of(&line).contains((50.0, 50.0)));
}

/// The eraser can be undone, which is the whole reason an edit is a value.
///
/// The stroke the nib passed over is *held* by the edit that removed it, so undo puts it back — in its own
/// place, in the middle of the page — rather than taking the newest survivor away, which is what a history
/// kept as a list of strokes could do and no more.
#[test]
fn the_eraser_can_be_undone() {
    let mut ink = three_strokes();
    ink.set_mode(Tool::Eraser);
    assert_eq!(ink.stroke_count(), 3);

    // The eraser over the middle of the three, which are written a hundred pixels apart.
    let mut eraser = reading(7, Phase::Down, 350.0, 120.0, None);
    eraser.eraser = true;
    ink.consume(&[eraser], &id(), &settings());

    assert_eq!(ink.stroke_count(), 2, "the nib took one stroke");
    assert_eq!(first_x(&ink), vec![100.0, 500.0], "and it was the middle");
    assert!(ink.can_undo());

    assert!(ink.undo());
    assert_eq!(ink.stroke_count(), 3, "and it is back");
    assert_eq!(
        first_x(&ink),
        vec![100.0, 300.0, 500.0],
        "in its own place, not at the end"
    );

    assert!(ink.redo());
    assert_eq!(ink.stroke_count(), 2, "and it can be taken away again");
}

/// A lasso's drag can be undone: the one edit that changes a page without changing how much ink is on it.
#[test]
fn a_drag_can_be_undone() {
    let mut ink = three_strokes();
    sweep(&mut ink, (80.0, 80.0), (250.0, 200.0));
    assert_eq!(ink.selected_count(), 1);

    let before = ink.shifted();
    assert!(ink.move_selected((40.0, 25.0)));
    assert_eq!(ink.finished()[0].points[0].x, 140.0);
    assert_eq!(ink.shifted(), before + 1, "a move is counted");

    assert!(ink.undo());
    assert_eq!(ink.finished()[0].points[0].x, 100.0, "the line is back");
    assert_eq!(
        ink.finished()[0].bounds.min.0,
        100.0,
        "and its bounds came back with it"
    );
    assert_eq!(
        ink.shifted(),
        before + 2,
        "an undo of a move is a shift too: the note has to be told"
    );

    assert!(ink.redo());
    assert_eq!(ink.finished()[0].points[0].x, 140.0);
}

/// A highlighter lays down a wide band in a colour the page shows through, and it is a stroke like any other.
///
/// The whole of what a highlighter *is*: the alpha is the tool's, the colour is the setting's, the width does
/// not follow the pressure — and the result is an ordinary [`Stroke`], which is why it can be erased, dragged,
/// undone and stored without anything else in the app knowing what a highlighter is.
#[test]
fn a_highlighter_lays_down_a_wide_translucent_band() {
    let mut s = settings();
    s.highlighter_color = 0xFF_EB_3B;

    let mut ink = InkDocument::default();
    ink.set_mode(Tool::Highlighter);
    ink.consume(
        &[reading(7, Phase::Down, 10.0, 10.0, Some(0.15))],
        &id(),
        &s,
    );
    ink.consume(&[reading(7, Phase::Up, 60.0, 12.0, None)], &id(), &s);

    let stroke = &ink.finished()[0];

    assert_eq!(
        stroke.color & 0x00FF_FFFF,
        0xFF_EB_3B,
        "the colour is the one the reader chose"
    );
    assert!(
        (alpha_of(stroke.color) - HIGHLIGHTER_ALPHA).abs() < 0.01,
        "and the alpha is the tool's, so the page shows through it"
    );
    assert!(
        stroke
            .points
            .iter()
            .all(|point| point.width == s.highlighter_weight.width()),
        "one width from the first point to the last: a marker has one tip"
    );
    assert!(
        stroke.points[0].width > s.max_width,
        "and a band is wider than any line the pen draws"
    );
}

/// The marker's band is as wide as the note says, and every point of it is that same width.
///
/// The pen's weight is a multiplier on a line whose *shape* the hand moves; this one is a multiplier on
/// a tip that does not move at all, so the check is the same at every point. It is asked across the
/// whole set of weights in one test because the property is the same for each of them — what would be
/// wrong is any weight that laid its band at another weight's width, or that let the width drift with the
/// hand as a line's does.
#[test]
fn the_band_is_as_wide_as_the_marker_in_hand() {
    for weight in HighlighterWeight::ALL {
        let mut s = settings();
        s.highlighter_weight = weight;

        let mut ink = InkDocument::default();
        ink.set_mode(Tool::Highlighter);
        // A light press, a heavy one and a lift, so a width that answered pressure would show it.
        ink.consume(
            &[reading(7, Phase::Down, 10.0, 10.0, Some(0.05))],
            &id(),
            &s,
        );
        ink.consume(
            &[reading(7, Phase::Move, 40.0, 10.0, Some(0.95))],
            &id(),
            &s,
        );
        ink.consume(&[reading(7, Phase::Up, 70.0, 10.0, None)], &id(), &s);

        let stroke = &ink.finished()[0];

        assert!(
            stroke
                .points
                .iter()
                .all(|point| (point.width - weight.width()).abs() < 1e-3),
            "{weight:?}: the band is not its own tip's width ({:?}): {:?}",
            weight.width(),
            stroke.points.iter().map(|p| p.width).collect::<Vec<_>>()
        );
    }
}

#[test]
fn custom_marker_uses_its_starting_width_at_every_pressure() {
    let mut s = settings();
    s.highlighter_width_mm = Some(6.25);
    let expected = 6.25 * note_format::paper::PIXELS_PER_MM;
    let mut ink = InkDocument::default();
    ink.set_mode(Tool::Highlighter);
    ink.consume(&[reading(7, Phase::Down, 10., 20., Some(0.1))], &id(), &s);
    s.highlighter_width_mm = Some(2.0);
    ink.consume(
        &[
            reading(7, Phase::Move, 50., 20., Some(1.)),
            reading(7, Phase::Up, 60., 20., None),
        ],
        &id(),
        &s,
    );
    let band = &ink.finished()[0];
    assert!(band.points.len() >= 2);
    assert!(band
        .points
        .iter()
        .all(|point| (point.width - expected).abs() < 1e-4));
    assert!((alpha_of(band.color) - HIGHLIGHTER_ALPHA).abs() < 0.01);
}

/// A highlight keeps the width it was laid at when the marker is changed afterwards.
///
/// The reason the width is stamped per point rather than read from the setting at draw time: a note
/// marked in a fat marker and then marked again in a thin one holds both, and the old bands do not thin
/// out because the tool in hand changed. It is the same rule the pen's weight and its colour follow.
#[test]
fn a_highlight_keeps_the_width_it_was_laid_at() {
    let mut s = settings();
    s.highlighter_weight = HighlighterWeight::Wide;

    let mut ink = InkDocument::default();
    ink.set_mode(Tool::Highlighter);
    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 60.0, 10.0, None)], &id(), &s);

    // The same hand, the same note, a thinner marker.
    s.highlighter_weight = HighlighterWeight::Fine;
    ink.consume(&[reading(8, Phase::Down, 10.0, 40.0, None)], &id(), &s);
    ink.consume(&[reading(8, Phase::Up, 60.0, 40.0, None)], &id(), &s);

    let bands = ink.finished();

    assert_eq!(bands.len(), 2, "two bands were laid");
    assert!(
        bands[0]
            .points
            .iter()
            .all(|point| (point.width - HighlighterWeight::Wide.width()).abs() < 1e-3),
        "the first band kept the wide tip it was laid with"
    );
    assert!(
        bands[1]
            .points
            .iter()
            .all(|point| (point.width - HighlighterWeight::Fine.width()).abs() < 1e-3),
        "and the second was laid with the thin one"
    );
}

/// A pen follows the hand's pressure; a highlighter does not. The two are one stroke type with different ink.
///
/// With soft ink off, that is the whole of the difference — the pen's ink is opaque and only its width moves. The
/// default has it on, so the same stroke is also pale, and this pins the width either way: the point of the pen
/// answering pressure is that the *line* changes shape, which is true whatever the ink is doing.
#[test]
fn the_pen_is_not_a_highlighter() {
    let mut s = settings();
    s.min_width = 2.0;
    s.max_width = 12.0;
    s.pressure_fades = false;

    let mut ink = InkDocument::default();
    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.0))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 60.0, 12.0, None)], &id(), &s);

    let stroke = &ink.finished()[0];

    assert_eq!(
        alpha_of(stroke.color),
        1.0,
        "with soft ink off a pen's ink is opaque"
    );
    assert!(
        (stroke.points[0].width - s.min_width).abs() < 0.01,
        "and a light touch is a thin line"
    );
}

/// The fine pen is the pencil: its line is the colour chosen, laid down grey, and it still answers pressure.
///
/// Two things have to be true of it at once, and they pull against each other. It is *translucent*, which is the
/// only way a line reads as graphite rather than ink — but translucency is also what a highlighter uses to say
/// "do not follow the pressure", and a pencil that stopped answering pressure would be a thin marker. So this
/// pins both halves: the colour carries an alpha, and the widths still move with the hand.
#[test]
fn the_fine_pen_draws_graphite_and_still_answers_pressure() {
    let mut s = settings();
    s.pen_weight = PenWeight::Fine;
    s.ink_color = 0x00_00_00;

    let mut ink = InkDocument::default();

    // A light press, a harder one, and a lift: one stroke whose width is asked to change on the way.
    ink.consume(
        &[reading(7, Phase::Down, 10.0, 10.0, Some(0.05))],
        &id(),
        &s,
    );
    ink.consume(
        &[reading(7, Phase::Move, 40.0, 10.0, Some(0.95))],
        &id(),
        &s,
    );
    ink.consume(&[reading(7, Phase::Up, 70.0, 10.0, None)], &id(), &s);

    let stroke = &ink.finished()[0];

    assert!(
        alpha_of(stroke.color) < 1.0,
        "a pencil's line is graphite: {}",
        alpha_of(stroke.color)
    );
    assert_eq!(
        stroke.color & 0x00FF_FFFF,
        0x000000,
        "and it is still the colour the reader chose, under the alpha"
    );

    let light = stroke.points[0].width;
    let heavy = stroke.points[1].width;

    assert!(
        heavy > light,
        "a pencil that does not thicken under the hand is a marker: {light}px then {heavy}px"
    );
}

/// An opaque pen is written as the plain colour it was set to, with no top byte on it.
///
/// Stamping `0xFF` on a full-strength stroke would draw the same picture and mean something different: every new
/// stroke would be a different number from the colour chosen, and the bytes of a note written before this existed
/// would not match the ones written after. So the no-top-byte encoding is kept for every stroke that is fully
/// opaque, whichever way it got there.
#[test]
fn an_opaque_pen_keeps_its_colour_exactly() {
    let mut s = settings();
    s.pen_weight = PenWeight::Normal;
    s.ink_color = 0xDC_26_26;
    s.pressure_fades = false;

    let mut ink = InkDocument::default();
    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(0.5))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 18.0, 10.0, None)], &id(), &s);

    assert_eq!(
        ink.finished()[0].color,
        0x00DC_2626,
        "a pen's colour is the number it was set to"
    );
}

/// The same pen at full pressure is *also* written with no top byte, even with soft ink on.
///
/// The fade is a ceiling and full pressure reaches the top of it, so the stroke is opaque — and an opaque stroke is
/// the plain number. This is the boundary between the two encodings, and the one a reader crosses every time they
/// press hard: it must not change how the line is stored.
#[test]
fn a_hard_press_stores_the_plain_colour() {
    let mut s = settings();
    s.pen_weight = PenWeight::Normal;
    s.ink_color = 0xDC_26_26;
    s.pressure_fades = true;

    let mut ink = InkDocument::default();
    ink.consume(&[reading(7, Phase::Down, 10.0, 10.0, Some(1.0))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 18.0, 10.0, None)], &id(), &s);

    assert_eq!(
        ink.finished()[0].color,
        0x00DC_2626,
        "a full press reaches the top of the fade, and the top of it is opaque"
    );
}

/// A stroke darkens when the hand presses harder part-way through it.
///
/// This is the reading the ink actually has to answer. A pen *arriving* on the paper is barely pressing — that
/// is what arriving is — so a stroke's first reading is one of its lightest. Deciding the colour there made every
/// line pale however hard the hand pressed afterwards, which is what made "press harder to draw darker" look
/// broken. The colour follows the firmest press the stroke has been laid at, so pressing down mid-stroke darkens
/// the line that is already on the page.
#[test]
fn a_stroke_darkens_as_the_hand_presses_harder() {
    let mut s = settings();
    s.pen_weight = PenWeight::Normal;
    s.ink_color = 0x20_20_20;
    s.pressure_fades = true;

    let mut ink = InkDocument::default();

    // Landed lightly, which is how a pen lands.
    ink.consume(
        &[reading(7, Phase::Down, 10.0, 10.0, Some(0.02))],
        &id(),
        &s,
    );
    ink.consume(
        &[reading(7, Phase::Move, 40.0, 10.0, Some(0.05))],
        &id(),
        &s,
    );

    let landed = ink.open().expect("the stroke is being drawn").color;

    assert!(
        alpha_of(landed) < 1.0,
        "it starts pale: {}",
        alpha_of(landed)
    );

    // Pressing down, without lifting.
    ink.consume(&[reading(7, Phase::Move, 70.0, 10.0, Some(0.8))], &id(), &s);

    let pressed = ink.open().expect("the stroke is still open").color;

    assert!(
        alpha_of(pressed) > alpha_of(landed),
        "pressing harder did not darken the line: {} then {}",
        alpha_of(landed),
        alpha_of(pressed)
    );
    assert_eq!(alpha_of(pressed), 1.0, "a firm press goes solid");

    // Easing off does not take the ink back: the line holds what the hand has already shown it means.
    ink.consume(
        &[reading(7, Phase::Move, 100.0, 10.0, Some(0.03))],
        &id(),
        &s,
    );

    assert_eq!(
        alpha_of(ink.open().expect("still open").color),
        1.0,
        "easing off made the ink paler again"
    );
}

/// A light touch writes pale, and the softer the hand the paler it gets.
///
/// The whole point of the option: two strokes of the same pen and colour, pressed differently, are different
/// numbers — the lighter one letting more of the page through — while both keep the colour that was chosen.
#[test]
fn a_light_touch_writes_pale() {
    let mut s = settings();
    s.pen_weight = PenWeight::Normal;
    s.ink_color = 0x20_20_20;
    s.pressure_fades = true;

    let mut ink = InkDocument::default();

    ink.consume(
        &[reading(7, Phase::Down, 10.0, 10.0, Some(0.05))],
        &id(),
        &s,
    );
    ink.consume(&[reading(7, Phase::Up, 60.0, 10.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Down, 10.0, 40.0, Some(0.9))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 60.0, 40.0, None)], &id(), &s);

    let (soft, firm) = (ink.finished()[0].color, ink.finished()[1].color);

    assert!(
        alpha_of(soft) < alpha_of(firm),
        "the lighter hand is the paler line: {} then {}",
        alpha_of(soft),
        alpha_of(firm)
    );
    assert_eq!(
        soft & 0x00FF_FFFF,
        0x20_20_20,
        "and the colour under the alpha is the one that was chosen"
    );
    assert_eq!(firm & 0x00FF_FFFF, 0x20_20_20);
}

/// Soft ink off leaves a stroke exactly as opaque as it always was, whatever the hand did.
///
/// The switch has to be a real one: with it off, the light and the hard press have to produce the same number, or
/// turning it off would only fade less rather than not at all.
#[test]
fn soft_ink_off_makes_every_press_opaque() {
    let mut s = settings();
    s.pen_weight = PenWeight::Normal;
    s.ink_color = 0x20_20_20;
    s.pressure_fades = false;

    let mut ink = InkDocument::default();

    ink.consume(
        &[reading(7, Phase::Down, 10.0, 10.0, Some(0.05))],
        &id(),
        &s,
    );
    ink.consume(&[reading(7, Phase::Up, 60.0, 10.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Down, 10.0, 40.0, Some(0.9))], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 60.0, 40.0, None)], &id(), &s);

    for stroke in ink.finished().iter() {
        assert_eq!(
            stroke.color, 0x20_20_20,
            "with soft ink off every press is the plain colour"
        );
    }
}

/// Turning soft ink off does not reach back and rewrite what is already on the page.
///
/// The alpha is stamped into a stroke when the nib goes down, so the switch says what the *next* line is laid with.
/// Recolouring the page when a setting changes would make a note's ink depend on its settings rather than on the
/// hand that drew it.
#[test]
fn switching_soft_ink_off_leaves_written_ink_alone() {
    let mut s = settings();
    s.pen_weight = PenWeight::Normal;
    s.ink_color = 0x20_20_20;
    s.pressure_fades = true;

    let mut ink = InkDocument::default();
    ink.consume(
        &[reading(7, Phase::Down, 10.0, 10.0, Some(0.05))],
        &id(),
        &s,
    );
    ink.consume(&[reading(7, Phase::Up, 60.0, 10.0, None)], &id(), &s);

    let written = ink.finished()[0].color;

    assert!(alpha_of(written) < 1.0, "it was laid pale");

    s.pressure_fades = false;
    ink.consume(
        &[reading(7, Phase::Down, 10.0, 40.0, Some(0.05))],
        &id(),
        &s,
    );
    ink.consume(&[reading(7, Phase::Up, 60.0, 40.0, None)], &id(), &s);

    assert_eq!(
        ink.finished()[0].color,
        written,
        "the stroke drawn before the switch is untouched"
    );
    assert_eq!(
        ink.finished()[1].color,
        0x20_20_20,
        "and the one drawn after it is opaque"
    );
}

/// A highlighter is freehand even on a page that has a document's text under it.
///
/// The rule the marker is held to: it lays a band where the nib goes and asks nothing of the page. There is no
/// snapping to characters, no span between two ends and no band per line — a press on a word draws a curve over
/// that word, exactly as it would over a blank sheet.
#[test]
fn a_highlighter_over_a_documents_text_is_still_freehand() {
    let mut s = settings();
    s.highlighter_color = 0xFF_EB_3B;

    let mut ink = InkDocument::default();
    ink.set_mode(Tool::Highlighter);

    // A press on the writing, held and dragged across it in a curve rather than along the line.
    ink.consume(&[reading(7, Phase::Down, 105.0, 205.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Move, 130.0, 235.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Move, 160.0, 210.0, None)], &id(), &s);

    assert!(
        ink.finished().is_empty(),
        "nothing is written until the lift, which is the same as any stroke"
    );
    assert!(ink.open().is_some(), "and it is the band being drawn");

    ink.consume(&[reading(7, Phase::Up, 190.0, 245.0, None)], &id(), &s);

    assert_eq!(
        ink.stroke_count(),
        1,
        "one stroke for one drag, however many lines it crossed"
    );

    let band = &ink.finished()[0];
    assert!(
        (alpha_of(band.color) - HIGHLIGHTER_ALPHA).abs() < 0.01,
        "and it is the marker's ink"
    );
    assert_eq!(
        band.points[0].width, HIGHLIGHTER_WIDTH,
        "with the one width a band has"
    );
}

/// The eraser does not care what a stroke is: a highlight is ink, and it goes the same way as a line.
#[test]
fn the_eraser_takes_a_highlight_like_any_ink() {
    let mut s = settings();
    s.highlighter_color = 0xFF_EB_3B;

    let mut ink = InkDocument::default();
    ink.set_mode(Tool::Highlighter);
    ink.consume(&[reading(7, Phase::Down, 100.0, 100.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 300.0, 100.0, None)], &id(), &s);
    assert_eq!(ink.stroke_count(), 1);

    ink.set_mode(Tool::Eraser);
    let mut eraser = reading(8, Phase::Down, 200.0, 100.0, None);
    eraser.eraser = true;
    ink.consume(&[eraser], &id(), &s);

    assert_eq!(ink.stroke_count(), 0, "the band went with the nib");
    assert!(ink.undo(), "and it comes back like anything else");
    assert_eq!(ink.stroke_count(), 1);
}

/// A page read out of the note takes ink like any other — which used to be fatal, and silently so.
///
/// The reported shape of the bug: open a note, write, come back to it later, write again, and the process went
/// down in `history::insert` inserting a *selection flag* at the 155th stroke of a page whose flag list was
/// empty. The mask is the ink's own length and nothing about it is stored, so a page read back has to rebuild it
/// (see [`InkDocument::from_strokes`]).
#[test]
fn a_page_read_out_of_the_note_can_be_written_on() {
    let s = settings();

    let stored: Vec<Stroke> = (0..154)
        .map(|at| {
            let mut stroke = Stroke::new(InkPoint::new(at as f32, 10.0, 2.0), 0x1C_1C_1E);
            stroke
                .points
                .push(InkPoint::new(at as f32 + 5.0, 12.0, 2.0));
            stroke.close();
            stroke
        })
        .collect();

    let mut ink = InkDocument::from_strokes(stored);

    assert_eq!(ink.stroke_count(), 154);
    assert!(
        !ink.has_selection(),
        "a page read back out of the note has nothing in hand"
    );

    ink.consume(&[reading(7, Phase::Down, 200.0, 300.0, None)], &id(), &s);
    ink.consume(&[reading(7, Phase::Up, 240.0, 300.0, None)], &id(), &s);

    assert_eq!(
        ink.stroke_count(),
        155,
        "and the new stroke landed at the end"
    );
    assert!(ink.undo(), "with its edit in the page's history");
    assert_eq!(ink.stroke_count(), 154);
    assert!(ink.redo());
    assert_eq!(ink.stroke_count(), 155);
}

/// The in-memory history is bounded, and it is the *deepest* undo that a full history costs.
#[test]
fn the_history_is_bounded() {
    let mut ink = page_with(HISTORY_EDITS + 20);

    assert_eq!(
        ink.history_depth().0,
        HISTORY_EDITS + 20,
        "nothing has been written yet, so no edit may be dropped"
    );

    // The note is told about all of them (a write), and the limit applies from the next edit on: what goes is
    // the oldest, so only the deepest undo is lost.
    ink.history_update(ink.stroke_count());
    write_line(&mut ink, (700.0, 300.0), (760.0, 320.0), 10);

    assert_eq!(
        ink.history_depth().0,
        HISTORY_EDITS,
        "memory holds a session's worth of edits, not a page's"
    );

    // What is left is still a run that follows: the newest edits are the ones an undo reaches, and it can be
    // walked all the way back without a gap.
    let mut taken = 0;
    while ink.undo() {
        taken += 1;
    }

    assert_eq!(taken, HISTORY_EDITS, "and every one of them can be undone");
}

/// The prepared loop answers the same question as a plain walk, and answers it from a sorted list.
///
/// This is the test the lasso's speed rests on. `Loop` sorts its edges by where they start so a question only
/// visits the ones that can reach the point's row; if that sorting or the search that uses it were wrong, the
/// lasso would quietly pick the wrong strokes -- which is a wrong answer, not a slow one. So the two forms are
/// run against each other over a loop and a spread of points, and they have to agree everywhere.
#[test]
fn the_prepared_loop_answers_what_a_plain_walk_answers() {
    // A lumpy loop, so the edges are neither axis-aligned nor sorted as they were drawn.
    let loop_points: Vec<InkPoint> = (0..120)
        .map(|step| {
            let angle = step as f32 * std::f32::consts::TAU / 120.0;
            let reach = 100.0 + 30.0 * (angle * 3.0).sin();

            InkPoint::new(
                200.0 + reach * angle.cos(),
                200.0 + reach * angle.sin(),
                1.0,
            )
        })
        .collect();

    let prepared = Loop::of(&loop_points);

    // The plain walk, written out: the same even-odd rule, every edge visited.
    let plain = |point: (f32, f32)| {
        let mut inside = false;
        let mut previous = loop_points[loop_points.len() - 1];

        for current in &loop_points {
            if (current.y > point.1) != (previous.y > point.1) {
                let crossing = current.x
                    + (point.1 - current.y) / (previous.y - current.y) * (previous.x - current.x);

                if point.0 < crossing {
                    inside = !inside;
                }
            }

            previous = *current;
        }

        inside
    };

    let mut agreed = 0;
    let mut within = 0;

    for row in 0..=160 {
        for column in 0..=160 {
            let at = (60.0 + column as f32 * 2.0, 60.0 + row as f32 * 2.0);

            assert_eq!(
                prepared.contains(at),
                plain(at),
                "the two forms disagree at {at:?}"
            );

            agreed += 1;

            if prepared.contains(at) {
                within += 1;
            }
        }
    }

    // Both answers are worth having only if the spread actually lands on both sides of the boundary.
    assert!(
        within > agreed / 10 && within < agreed * 9 / 10,
        "the sample is all one side of the loop: {within} of {agreed} inside"
    );

    // And the prepared form skips what cannot reach the point: the list it walks is shorter than the loop,
    // which is the mechanism the speed comes from. Asserted as that mechanism rather than as a timing, because
    // a test that fails on a busy machine is not a test.
    let centre = (200.0, 200.0);
    let reachable = prepared.reachable(centre.1);

    assert!(
        reachable < loop_points.len(),
        "a question at the centre walked {reachable} of {} edges",
        loop_points.len()
    );
}

/// A note keeps a bounded number of pages, and the one it gives up is the one furthest behind.
///
/// Every page that has been written on is held in memory so a turn back to it is instant. Without a
/// bound that is unbounded: the derived geometry is 71x a stroke's points at 1:1 and 5.6x that again at
/// 8x, so a long note grows without limit. The bound is
/// [`PAGES_KEPT`], and what it gives up is the page left *longest ago* — never the one in front, and
/// never one the reader is about to turn back to.
///
/// The page given up is not lost: it is in the note, and the app reads it back. This test pins the half
/// that is the note's to get right — that it reports exactly which pages it let go of, so the app can
/// forget they are loaded — and that the pages it *keeps* still hold their ink.
#[test]
fn a_note_keeps_a_bounded_number_of_pages_and_gives_up_the_furthest() {
    let mut notes = Notes::new();
    let s = settings();

    // Write one stroke on each of `PAGES_KEPT + 3` pages, turning through them in order.
    let written = PAGES_KEPT + 3;

    for page in 0..written {
        if page > 0 {
            notes.go_to(page);
        }

        notes.consume(
            &[reading(7, Phase::Down, 10.0 + page as f32, 10.0, Some(0.5))],
            &id(),
            &s,
        );
        notes.consume(
            &[reading(7, Phase::Up, 30.0 + page as f32, 30.0, None)],
            &id(),
            &s,
        );

        assert_eq!(notes.page(), page);
        assert_eq!(notes.stroke_count(), 1, "page {page} has its own stroke");
    }

    // Turning back through every page: each is either still held with its ink, or arrives blank because
    // it was given up. A blank arrival is the contract the app relies on — it reads that page back.
    let mut arrived_blank = Vec::new();

    for page in (0..written).rev() {
        let given_up_now = notes.go_to(page);

        // Whatever this turn gave up must not include the page being turned to, or the page left.
        assert!(
            !given_up_now.contains(&page),
            "the page turned to is never the one given up (page {page}): {given_up_now:?}"
        );

        // A page that comes back with no ink is one the note is no longer holding, and the app has to
        // read it. That is the only way a kept page can be empty, since every page had a stroke.
        if notes.stroke_count() == 0 {
            arrived_blank.push(page);
        } else {
            assert_eq!(
                notes.stroke_count(),
                1,
                "page {page} holds its own single stroke"
            );
        }
    }

    assert!(
        !arrived_blank.is_empty(),
        "past {PAGES_KEPT} pages the note gives some up, so a blank arrival must happen"
    );
    assert!(
        arrived_blank.len() <= written - PAGES_KEPT,
        "at most the pages past the budget are given up, saw {arrived_blank:?}"
    );
}

/// What the note keeps is bounded, however many pages are written on.
///
/// The count is the one the memory is proportional to, so it is the one worth pinning: `taken` never
/// grows past [`PAGES_KEPT`], whatever the note's length. A page given up is in the note and comes back
/// on the next turn, which the app does by forgetting it is loaded — so this bound costs a read, never ink.
#[test]
fn a_notes_memory_does_not_grow_with_its_page_count() {
    let mut notes = Notes::new();

    let pages = PAGES_KEPT * 4;

    for page in 0..pages {
        if page > 0 {
            notes.go_to(page);
        }

        notes.put_page(page, InkDocument::from_strokes(vec![curve()]));
    }

    assert_eq!(
        notes.taken_len(),
        PAGES_KEPT,
        "{pages} pages are written on, and the note holds {PAGES_KEPT} of them"
    );

    // Every page in front of the reader is still readable — the ones given up arrive blank, and the
    // note says so rather than handing back something empty that looks drawn on.
    for page in 0..pages {
        notes.go_to(page);

        assert!(
            notes.stroke_count() <= 1,
            "page {page} never holds another page's ink"
        );
    }
}

// ── What changed ────────────────────────────────────────────────────────────────────────────────

/// A change that arrives after the reader has turned the page is renumbered to the new page's own step.
///
/// The one place the revision a change carries cannot be trusted: a document read from a note keeps a
/// revision of its own, so a change it was still holding is numbered against a page no renderer has
/// seen. A renderer compares revisions to find a change it missed, so a stray number would read as
/// exactly that — and it would rebuild a page it had just drawn.
#[test]
fn a_change_from_another_page_is_renumbered() {
    // The note is on page 0, and the page the reader is about to leave is the one that gets held.
    let mut notes = Notes::new();

    // A page the note was holding with a change it still has not published: its own revision, its own
    // numbering, no renderer told yet. The erase is what makes one — three strokes, the middle gone,
    // and the ink it took still held in the history.
    let mut held = three_strokes();
    held.set_mode(Tool::Eraser);
    let mut eraser = reading(7, Phase::Down, 350.0, 120.0, None);
    eraser.eraser = true;
    held.consume(&[eraser], &id(), &settings());
    assert_eq!(held.stroke_count(), 2, "the nib took one stroke");

    // The note holds the page under the key the reader turns back to it by, which is the one it was on.
    // The reader turns away first, so what the note holds for page 0 is this page and not a blank one
    // written over it.
    notes.go_to(1);
    notes.put_page(0, held);
    let kept: &InkDocument = notes.held(0).expect("the note keeps a page it was given");
    assert!(
        kept.revision() > 0,
        "the page the note holds has a revision of its own ({} strokes)",
        kept.finished().len()
    );

    // Turning back brings it to the front with the change it still had, numbered against the revision it
    // was read with. The note re-keys the page as the one it was shown under, so turning back to it is
    // turning to where it now is — `go_to(0)` alone would leave it behind and arrive at a blank sheet.
    notes.go_to(0);
    notes.go_to(1);
    notes.go_to(0);

    let change = notes.published().expect("the arriving page had a change");
    let page = notes.held_page().revision();

    // The page keeps the revision it was written at, so the change that arrives is numbered against
    // that: a renderer holding this page would read `before = 3` as a change it never saw, and rebuild.
    // The one it is handed is stamped for the page in front of the reader instead.
    assert_ne!(
        change.before, 0,
        "the arriving page had a revision of its own, which is what makes this a restamp"
    );
    assert_eq!(
        change.after(),
        page,
        "the change is numbered against the page in front of the reader, not the one it was written on"
    );
    assert!(
        notes.published().is_none(),
        "and it is published once, like any other"
    );
}

/// A pen write is one `Append` of the stroke that landed, and nothing else.
///
/// The whole first step of the explicit-rebuild design rests on this: a renderer told "one stroke
/// arrived at the end" can add it and leave the page alone. An edit that reported the *page* instead
/// — a rebuild, a list of strokes — would put back the very work a change exists to avoid.
#[test]
fn a_written_stroke_is_one_append() {
    let mut page = InkDocument::blank();

    page.consume(
        &[
            reading(1, Phase::Down, 100.0, 100.0, None),
            reading(1, Phase::Move, 140.0, 120.0, None),
            reading(1, Phase::Up, 180.0, 100.0, None),
        ],
        &id(),
        &settings(),
    );

    let delta = page.take_delta().expect("writing a stroke is a change");

    assert_eq!(delta.before, 0, "the page had no edits before this one");
    assert_eq!(delta.after(), 1, "the revision moves by one");
    assert_eq!(delta.changes.len(), 1, "one stroke was written");
    assert!(
        matches!(delta.changes[0], InkChange::Append { id, at: 0 } if id == StrokeId::of(&page.finished()[0])),
        "the change names the stroke that landed, and where: {:?}",
        delta.changes[0]
    );
    assert!(delta.rebuilds(), "an append is new geometry");
}

#[test]
fn a_skipped_submission_preserves_only_the_current_edit() {
    let mut notes = Notes::default();
    write(&mut notes, &settings(), 80.);
    let change = notes.published().unwrap();
    notes.retry_delta(change);
    let retry = notes.published().unwrap();
    assert_eq!(retry.after(), notes.revision());
    assert!(matches!(
        retry.changes.as_slice(),
        [InkChange::Append { at: 0, .. }]
    ));
    write(&mut notes, &settings(), 120.);
    notes.retry_delta(retry);
    let next = notes.published().unwrap();
    assert!(matches!(
        next.changes.as_slice(),
        [InkChange::Append { at: 1, .. }]
    ));
    assert!(notes.published().is_none());
}

/// A delta is taken once: a second frame does not hear about the same edit again.
#[test]
fn a_change_is_reported_once() {
    let mut page = InkDocument::from_strokes(vec![curve()]);

    page.consume(
        &[
            reading(1, Phase::Down, 100.0, 300.0, None),
            reading(1, Phase::Up, 160.0, 300.0, None),
        ],
        &id(),
        &settings(),
    );

    assert!(page.take_delta().is_some(), "the stroke was a change");
    assert!(page.take_delta().is_none(), "and it was reported once");
    assert_eq!(page.revision(), 1, "one edit, one revision");
}

/// A frame that is skipped loses nothing permanent: the revision still says what happened.
///
/// This is the recovery path. Two strokes written between two frames leave the newest delta only,
/// and the gap between the revision a renderer holds and the page's is what tells it to rebuild
/// rather than apply a change it never received.
#[test]
fn a_skipped_frame_shows_as_a_gap_in_the_revisions() {
    let mut page = InkDocument::blank();

    for (down, up) in [(100.0, 160.0), (200.0, 260.0)] {
        page.consume(
            &[
                reading(1, Phase::Down, down, 100.0, None),
                reading(1, Phase::Up, up, 100.0, None),
            ],
            &id(),
            &settings(),
        );
    }

    let delta = page
        .take_delta()
        .expect("the newest edit is still reported");

    assert_eq!(page.revision(), 2, "two edits happened");
    assert_eq!(
        delta.after(),
        page.revision(),
        "the delta is the newest edit, so a renderer holding 0 sees a gap from 1 to 2"
    );
    assert_eq!(
        delta.changes.len(),
        1,
        "one change, and it is the second stroke: {:?}",
        delta.changes
    );
}

/// A redo of a pen stroke reaches a renderer as the same append a pen does.
///
/// The design document's own example: writing a stroke and redoing one are different *actions* and
/// the same *change*. If they were told apart, every renderer would have to decide again which of
/// them appends.
#[test]
fn a_redone_stroke_is_an_append_too() {
    let mut page = InkDocument::from_strokes(vec![curve()]);
    page.take_delta();

    page.consume(
        &[
            reading(1, Phase::Down, 400.0, 600.0, None),
            reading(1, Phase::Up, 460.0, 600.0, None),
        ],
        &id(),
        &settings(),
    );
    assert!(page.take_delta().is_some(), "the stroke is a change");

    assert!(page.undo(), "the stroke can be taken back");
    let undone = page.take_delta().expect("undo is a change");
    assert!(
        matches!(undone.changes.as_slice(), [InkChange::Remove { .. }]),
        "undoing the last stroke takes it away: {:?}",
        undone.changes
    );

    assert!(page.redo(), "and put forward again");
    let redone = page.take_delta().expect("redo is a change");
    assert!(
        matches!(redone.changes.as_slice(), [InkChange::Append { .. }]),
        "redoing it puts a stroke at the end: {:?}",
        redone.changes
    );
}

/// Undoing an erase puts the ink back where it was: an insert, with the index it went back to.
///
/// The other half of the document's example. A highlighter restored in the middle of a page has to be
/// drawn in its original order, and a renderer told only "a stroke is back, somewhere" could not tell
/// a tail insert from a middle one.
#[test]
fn undoing_an_erase_is_an_insert_where_the_ink_was() {
    let middle = flick();
    let mut page = InkDocument::from_strokes(vec![curve(), middle.clone(), doubled_back()]);
    page.take_delta();

    // Erase the one in the middle. `Edit::Erased` is what the eraser, a deleted selection and Clear
    // all file, so this is the same edit a hand makes.
    assert!(
        page.record(Edit::Erased {
            removed: vec![(1, Arc::new(middle))],
        }),
        "the middle stroke was there to erase"
    );

    let erased = page.take_delta().expect("erasing is a change");
    assert!(
        matches!(erased.changes.as_slice(), [InkChange::Remove { .. }]),
        "one stroke left: {:?}",
        erased.changes
    );
    assert!(!erased.rebuilds(), "taking ink away makes no new geometry");

    assert!(page.undo(), "the erase can be taken back");
    let back = page.take_delta().expect("undo is a change");

    assert!(
        matches!(back.changes.as_slice(), [InkChange::Insert { at: 1, .. }]),
        "the ink came back in the middle: {:?}",
        back.changes
    );
}

/// An edit that changes nothing is not a change: it reports nothing and does not move the revision.
#[test]
fn an_edit_that_changes_nothing_is_not_reported() {
    let mut page = InkDocument::from_strokes(vec![curve()]);

    assert!(
        !page.record(Edit::Erased {
            removed: Vec::new()
        }),
        "nothing was removed"
    );

    assert_eq!(page.revision(), 0, "a no-op edit is not a revision");
    assert!(page.take_delta().is_none(), "and it is not a change");
}

/// A drag that is put down tells a renderer both boxes: where the ink was, and where it now is.
#[test]
fn a_piece_of_ink_that_moved_reports_both_places() {
    let mut page = InkDocument::from_strokes(vec![curve()]);
    page.take_delta();

    let before = page.finished()[0].bounds;

    assert!(
        page.record(Edit::Shifted {
            strokes: vec![0],
            by: (30.0, -10.0),
        }),
        "the stroke moved"
    );

    let moved = page.take_delta().expect("moving ink is a change");

    match moved.changes.as_slice() {
        [InkChange::Update {
            old_bounds,
            new_bounds,
            ..
        }] => {
            assert!(
                (old_bounds.min.0 - before.min.0).abs() < 1e-3,
                "the box it came from is the box it had: {old_bounds:?} vs {before:?}"
            );
            assert!(
                ((new_bounds.min.0 - before.min.0) - 30.0).abs() < 1e-3,
                "and the box it went to is moved by as much: {new_bounds:?}"
            );
        }
        other => panic!("a moved stroke is one update: {other:?}"),
    }
}

#[test]
fn ballpoint_has_full_ink_at_contact_and_keeps_its_chosen_width() {
    let mut s = settings();
    s.pressure_fades = true;
    s.pen_width_mm = Some(0.38);
    let width = s.width_for_pressure(None);
    let mut ink = InkDocument::blank();
    let press = [reading(7, Phase::Down, 10., 20., Some(0.01))];
    s.ballpoint = true;
    ink.consume(&press, &id(), &s);
    assert_eq!(ink.pen_pointer(), Some(7));
    assert_eq!(ink.open().unwrap().color, s.ink_color);
    s.ballpoint = false;
    s.pen_width_mm = Some(2.);
    ink.consume(
        &[
            reading(7, Phase::Move, 60., 40., Some(1.)),
            reading(7, Phase::Up, 70., 45., None),
        ],
        &id(),
        &s,
    );
    let line = &ink.finished()[0];
    assert_eq!(line.color, s.ink_color);
    assert!(line.points.iter().all(|p| p.width == width));
    assert_eq!(ink.pen_pointer(), None);
    ink.consume(&press, &id(), &s);
    assert!(alpha_of(ink.open().unwrap().color) < 1.);
    ink.set_mode(Tool::Highlighter);
    s.ballpoint = true;
    ink.consume(&press, &id(), &s);
    assert_eq!(ink.pen_pointer(), None);
    let band = ink.open().unwrap();
    assert_eq!(band.points[0].width, s.highlighter_width());
    assert!((alpha_of(band.color) - HIGHLIGHTER_ALPHA).abs() < 0.01);
}
