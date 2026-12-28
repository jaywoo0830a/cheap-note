use super::*;
use crate::input::{Phase, Point, Reading, Tilt};

/// A reading at a position with the given phase and lean.
fn reading(phase: Phase, tilt: Option<(f32, f32)>) -> Reading {
    Reading {
        phase,
        id: 1,
        pixel: Point::new(100.0, 200.0),
        tilt: tilt.map(|(x, y)| Tilt::new(x, y)),
        ..Reading::default()
    }
}

/// The cursor for a reading.
fn cursor(phase: Phase, tilt: Option<(f32, f32)>) -> Option<PenCursor> {
    PenCursor::from_sample(reading(phase, tilt), 1.0)
}

/// The distance between two points.
fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// A cursor left behind where the pen was last seen would be a lie, so the phases that end a
/// visit draw nothing.
#[test]
fn a_cursor_is_only_drawn_while_the_pen_is_here() {
    for phase in [
        Phase::Enter,
        Phase::Hover,
        Phase::Down,
        Phase::Move,
        Phase::Up,
    ] {
        assert!(
            cursor(phase, None).is_some(),
            "{phase:?} is a pen to draw a cursor for"
        );
    }

    for phase in [Phase::Idle, Phase::Leave, Phase::Cancel] {
        assert!(
            cursor(phase, None).is_none(),
            "{phase:?} leaves no cursor behind"
        );
    }
}

/// The body lies in the direction the pen leans, in window coordinates.
///
/// The signs are the convention the whole feature rests on: `tilt_x` positive is a lean to the
/// right, and `tilt_y` positive is a lean toward the user, which in window coordinates is
/// *down*.
#[test]
fn the_body_lies_where_the_pen_leans() {
    let cases = [
        ((45.0, 0.0), [1.0, 0.0]),
        ((-45.0, 0.0), [-1.0, 0.0]),
        ((0.0, 45.0), [0.0, 1.0]),
        ((0.0, -45.0), [0.0, -1.0]),
    ];

    for (tilt, expected) in cases {
        let direction = cursor(Phase::Hover, Some(tilt))
            .expect("a hovering pen has a cursor")
            .lean_direction()
            .expect("a leaning pen has a direction");

        assert!(
            (direction[0] - expected[0]).abs() < 1e-4 && (direction[1] - expected[1]).abs() < 1e-4,
            "a lean of {tilt:?} points {direction:?}, not {expected:?}"
        );
    }
}

/// A lean of 45 degrees on both axes lies between the two, and is a unit vector.
#[test]
fn a_lean_on_both_axes_points_between_them() {
    let direction = cursor(Phase::Hover, Some((45.0, 45.0)))
        .expect("a hovering pen has a cursor")
        .lean_direction()
        .expect("a leaning pen has a direction");

    let diagonal = 1.0 / 2.0_f32.sqrt();
    assert!((direction[0] - diagonal).abs() < 1e-4);
    assert!((direction[1] - diagonal).abs() < 1e-4);

    let length = (direction[0] * direction[0] + direction[1] * direction[1]).sqrt();
    assert!(
        (length - 1.0).abs() < 1e-4,
        "the direction is a unit vector"
    );
}

/// A pen standing straight up has no body to draw: an upright stick projects to a point.
///
/// The noise floor is the only lean exempt, and it is a hair: two degrees is the least a digitizer's own jitter can be
/// told from a hand. A pen a fraction off vertical is *not* exempt — see `a_slight_lean_still_draws_a_body`.
#[test]
fn an_upright_pen_shows_no_body() {
    for tilt in [(0.0, 0.0), (1.5, -0.5)] {
        let cursor = cursor(Phase::Hover, Some(tilt)).expect("a hovering pen has a cursor");

        assert!(
            cursor.body_shape().is_none(),
            "a lean of {tilt:?} is too upright to draw"
        );
        assert_eq!(cursor.body_length(), 0.0);
        assert_eq!(
            cursor.body_fade(),
            0.0,
            "and an upright pen's body has no weight to fade in from"
        );
    }
}

/// A pen held only a little off vertical is the ordinary grip, so it draws a body — faintly, as the ramp's first step,
/// but a body. The floor used to sit at four degrees, which is past what a hand actually does.
#[test]
fn a_slight_lean_still_draws_a_body() {
    let cursor = cursor(Phase::Hover, Some((2.0, -1.0))).expect("a hovering pen has a cursor");

    assert!(
        cursor.lean_degrees() > MIN_LEAN_DEGREES,
        "this is above the noise floor"
    );
    let body = cursor
        .body_shape()
        .expect("a pen a hair off vertical still has a body to draw");
    assert!(body.length > 0.0, "however short");
    assert!(
        cursor.body_fade() < 0.25,
        "and it arrives as a faint stub rather than at full weight: {}",
        cursor.body_fade()
    );
}

/// A pen that reports no tilt at all still gets a cursor: the nib mark does not depend on it.
#[test]
fn a_pen_without_a_tilt_sensor_still_has_a_cursor() {
    let cursor = cursor(Phase::Hover, None).expect("a hovering pen has a cursor");

    assert!(cursor.tilt().is_none());
    assert_eq!(
        cursor.lean_degrees(),
        0.0,
        "nothing measured is a zero lean"
    );
    assert!(cursor.body_shape().is_none());
    assert_eq!(cursor.position(), [100.0, 200.0]);
}

/// The drawn length is the lean: longer the flatter the pen lies, and never longer than a pen.
#[test]
fn the_body_grows_as_the_pen_lies_down() {
    let lengths: Vec<f32> = [10.0, 30.0, 60.0, 85.0]
        .into_iter()
        .map(|lean| {
            cursor(Phase::Hover, Some((lean, 0.0)))
                .expect("a hovering pen has a cursor")
                .body_length()
        })
        .collect();

    for pair in lengths.windows(2) {
        assert!(
            pair[1] > pair[0],
            "a flatter pen draws a longer body: {lengths:?}"
        );
    }

    assert!(
        lengths[3] <= BODY_LENGTH,
        "the body never exceeds the pen's own length"
    );
}

/// The interface scale multiplies the body's length and both of its widths, so the rod keeps its
/// proportions; a scale that cannot be multiplied by is the shipped 100% one.
#[test]
fn the_body_follows_the_interface_scale() {
    let cursor = cursor(Phase::Hover, Some((60.0, 0.0))).expect("a hovering pen has one");
    let one = cursor.body_shape_at(1.0).expect("a leaning pen has a body");
    let two = cursor.body_shape_at(2.0).expect("a leaning pen has a body");

    assert!((two.length - one.length * 2.0).abs() < 1e-4);
    assert!((two.nib_half - one.nib_half * 2.0).abs() < 1e-4);
    assert!((two.tail_half - one.tail_half * 2.0).abs() < 1e-4);
    assert!((cursor.body_length_at(2.0) - cursor.body_length() * 2.0).abs() < 1e-4);

    assert_eq!(cursor.body_shape_at(0.0), Some(one));
    assert_eq!(cursor.body_shape_at(f32::NAN), Some(one));
    assert_eq!(cursor.body_shape_at(-1.0), Some(one));
}

/// Where the drawn shape actually ends: a quadratic comes halfway to its control point at the
/// middle of itself, which is the apex of the cap.
fn apex(outline: &[[f32; 2]; 7], far: [f32; 2]) -> [f32; 2] {
    [
        far[0] + (outline[3][0] - far[0]) / 2.0,
        far[1] + (outline[3][1] - far[1]) / 2.0,
    ]
}

/// The body starts at the nib and widens away from it, and its far end is round rather than cut
/// off: the direction cannot be misread, and there is no corner left to catch the eye.
#[test]
fn the_body_is_a_taper_with_a_round_far_end() {
    let cursor = cursor(Phase::Hover, Some((60.0, 0.0))).expect("a hovering pen has one");
    let body = cursor.body_shape().expect("a leaning pen has a body");
    let outline = body.outline(0.0);
    let far = body.far();

    // Points 0 and 6 straddle the nib; points 2 and 4 straddle the far end.
    let nib_span = distance(outline[0], outline[6]);
    let tail_span = distance(outline[2], outline[4]);

    assert!(
        (nib_span - BODY_NIB_WIDTH).abs() < 1e-4,
        "the narrow end is the nib"
    );
    assert!(
        (tail_span - BODY_TAIL_WIDTH).abs() < 1e-4,
        "the far end is the width the shape is drawn at"
    );
    assert!(tail_span > nib_span, "the body widens away from the nib");

    // The flanks are curves through a control point out at the far end's width, most of the way
    // along: the edge leaves the nib almost straight and swells toward the far end, so the curve
    // passes outside the straight edge between the two ends. The control point alone would not
    // say that — a control exactly on that line still draws a straight edge — so what is pinned
    // is the side of the line the control fell on.
    let straight_mid = (outline[0][1] + outline[2][1]) / 2.0;
    assert!(
        outline[1][1] > straight_mid,
        "the flank bows outward rather than running straight"
    );

    // With a lean straight to the right, the body extends toward the lean, and the cap reaches
    // past that far end — the end is round, not cut off.
    assert!(
        outline[2][0] > outline[0][0],
        "the body extends toward the lean, not away from it"
    );
    assert!(
        apex(&outline, far)[0] > far[0],
        "the round end reaches past the far end instead of stopping at it"
    );
}

/// The soft edge is the same outline, a pixel wider all round, so the two shapes painted
/// together are one shape with a soft edge rather than two shapes.
#[test]
fn the_soft_edge_wraps_the_body() {
    let body = cursor(Phase::Hover, Some((50.0, 0.0)))
        .expect("a hovering pen has one")
        .body_shape()
        .expect("a leaning pen has a body");

    let tight = body.outline(0.0);
    let soft = body.outline(BODY_HALO_GROW);
    let far = body.far();

    let nib_grown = distance(soft[0], soft[6]) - distance(tight[0], tight[6]);
    let tail_grown = distance(soft[2], soft[4]) - distance(tight[2], tight[4]);
    let reached = distance(apex(&soft, far), apex(&tight, far));

    assert!(
        (nib_grown - BODY_HALO_GROW * 2.0).abs() < 1e-4,
        "the nib end moves out by the width of the soft edge"
    );
    assert!(
        (tail_grown - BODY_HALO_GROW * 2.0).abs() < 1e-4,
        "and so does the far end"
    );
    assert!(
        (reached - BODY_HALO_GROW).abs() < 1e-4,
        "the round end reaches that much further as well"
    );
}

#[test]
fn the_body_darkens_when_the_pen_lands() {
    // Read into bindings rather than compared in place: these are constants, and a comparison the compiler folds is one
    // clippy rejects as an assertion on nothing.
    let (air, paper, nib) = (BODY_AIR_ALPHA, BODY_ALPHA, NIB_ALPHA);

    assert!(
        air < paper,
        "the rod gets heavier as the pen lands: {air} in the air against {paper} on the paper"
    );
    assert!(
        paper - air > paper / 3.0,
        "and the two are far enough apart to be told apart at a glance: {air} then {paper}"
    );
    assert!(
        air >= 0.3,
        "a hovering pen's rod is still a rod a reader can find, not a rumour: {air}"
    );
    assert!(
        paper > (air + paper) / 2.0,
        "the landed weight is the stronger of the two, by most of the way — that is the landing"
    );
    assert!(
        paper < nib,
        "and the landed rod still never takes the nib mark's place: {paper} against {nib}"
    );

    // The state is read from the reading, so it is decided on a reading and never on a timer.
    let in_air = cursor(Phase::Hover, None).expect("a hovering pen has a cursor");
    let entering = cursor(Phase::Enter, None).expect("a pen arriving has a cursor");
    assert!(!in_air.is_touching(), "a hover is not a landing");
    assert!(
        !entering.is_touching(),
        "nor is a pen that has only arrived"
    );
    assert_eq!(in_air.body_alpha(), BODY_AIR_ALPHA);
    assert_eq!(entering.body_alpha(), BODY_AIR_ALPHA);

    // Every reading of a stroke is on the paper, so the rod stays heavy for as long as the pen is down.
    for phase in [Phase::Down, Phase::Move] {
        let on_paper = cursor(phase, None).expect("a landing pen has a cursor");
        assert!(on_paper.is_touching(), "{phase:?} is the nib on the paper");
        assert_eq!(on_paper.body_alpha(), BODY_ALPHA);
    }

    // `Up` reports where the pen *left*, which is a point that is no longer on the paper.
    let leaving = cursor(Phase::Up, None).expect("a pen lifting has a cursor");
    assert!(!leaving.is_touching());
    assert_eq!(leaving.body_alpha(), BODY_AIR_ALPHA);
}

/// A pen is almost never held more than a little off vertical, so the body has to be at its weight by then — a ramp that
/// only resolved at sixteen degrees left an ordinary grip drawn at half strength.
#[test]
fn an_ordinary_grip_draws_a_body_at_its_full_weight() {
    let fade = |lean: f32| {
        cursor(Phase::Hover, Some((lean, 0.0)))
            .expect("a hovering pen has one")
            .body_fade()
    };

    for lean in [8.0, 12.0, 20.0, 45.0] {
        assert_eq!(fade(lean), 1.0, "a lean of {lean} degrees is a full body");
    }

    // And the smallest lean still arrives gradually rather than appearing: the first step off the noise floor is a
    // stub at a fraction of the weight, not a pen at all of it.
    assert_eq!(fade(MIN_LEAN_DEGREES), 0.0);
    let steps: Vec<f32> = [2.5, 4.0, 6.0].into_iter().map(fade).collect();
    assert!(
        steps.windows(2).all(|pair| pair[1] > pair[0]),
        "the weight still grows with the lean: {steps:?}"
    );
    assert!(
        steps[0] > 0.0 && steps[0] < 0.25,
        "and a one-hair lean is a faint stub rather than a full rod: {}",
        steps[0]
    );
}

/// Whatever the window's DPI, the ghost lands on the ink.
#[test]
fn the_dpi_scale_is_applied_once() {
    let physical = Reading {
        phase: Phase::Hover,
        pixel: Point::new(200.0, 400.0),
        ..Reading::default()
    };

    let doubled = PenCursor::from_sample(physical, 2.0).expect("a hovering pen has one");
    assert_eq!(doubled.position(), [100.0, 200.0], "physical pixels halve");

    let nonsense = PenCursor::from_sample(physical, 0.0).expect("a hovering pen has one");
    assert_eq!(
        nonsense.position(),
        [200.0, 400.0],
        "a scale that makes no sense is 1:1 rather than a division by zero"
    );
}

/// The nib mark is half the line in hand, held between the two sizes the shape declares: the dot is the pen's
/// weight made visible, and no setting can make it invisible or fill the window.
#[test]
fn the_mark_is_half_the_line_in_hand() {
    assert!(
        (nib_radius_for_width(4.5) - 2.25).abs() < 1e-6,
        "half of the widest press the shipped pen has"
    );
    assert!(
        nib_radius_for_width(18.0) > nib_radius_for_width(4.5),
        "a heavier pen has a heavier dot"
    );
    assert_eq!(
        nib_radius_for_width(18.0),
        9.0,
        "and a highlighter's mark is half its own band"
    );
    assert_eq!(
        nib_radius_for_width(0.1),
        NIB_RADIUS_MIN,
        "a pen of nothing still has a dot"
    );
    assert_eq!(
        nib_radius_for_width(f32::NAN),
        NIB_RADIUS_MIN,
        "and a width that arrived as nonsense is not a hole in the window"
    );
}

#[derive(Debug, PartialEq)]
struct Circle {
    centre: [f32; 2],
    inner: f32,
    outer: f32,
    rgb: u32,
    alpha: f32,
}

/// Compare rendered circles even when the device supplies no tilt.
fn circles(sample: Reading, screen: &crate::platform::Screen) -> Vec<Circle> {
    let cursor = PenCursor::from_sample(sample, screen.scale).unwrap();
    let mut result = Vec::new();
    let nib = cursor.position().map(|x| x * screen.scale);
    Mark::new(cursor, screen).paint(nib, screen.scale, |shape, rgb, alpha| {
        if let Shape::Circle {
            centre,
            inner,
            outer,
        } = shape
        {
            result.push(Circle {
                centre,
                inner,
                outer,
                rgb,
                alpha,
            });
        }
    });
    result
}

#[test]
fn tools_and_contact_are_distinct_without_tilt() {
    use crate::{ink::Tool, platform::Screen};
    let mut seen = Vec::new();
    for tool in [Tool::Pen, Tool::Highlighter, Tool::Eraser, Tool::Lasso] {
        let screen = Screen {
            tool,
            nib_radius: 5.0,
            eraser_radius: 14.0,
            ..Screen::default()
        };
        for phase in [Phase::Hover, Phase::Move] {
            let guide = circles(reading(phase, None), &screen);
            assert!(!guide.is_empty());
            assert!(!seen.contains(&guide), "{tool:?} {phase:?}");
            seen.push(guide);
        }
    }
}

#[test]
fn a_hardware_eraser_previews_the_same_radius_as_the_toolbar() {
    use crate::{ink::Tool, platform::Screen};
    let screen = Screen {
        tool: Tool::Lasso,
        eraser_radius: 17.5,
        ..Screen::default()
    };
    let sample = reading(Phase::Hover, None);
    let expected = circles(
        sample,
        &Screen {
            tool: Tool::Eraser,
            ..screen
        },
    );
    for (inverted, eraser) in [(true, false), (false, true), (true, true)] {
        let actual = circles(
            Reading {
                inverted,
                eraser,
                ..sample
            },
            &screen,
        );
        assert_eq!(actual, expected);
        assert!(actual
            .iter()
            .any(|circle| (circle.inner + circle.outer) * 0.5 == 17.5));
    }
}

#[test]
fn every_marker_band_scales_with_density_and_keeps_its_anchor() {
    use crate::{ink::Tool, platform::Screen};
    let sample = Reading {
        pixel: Point::new(83.25, 57.75),
        ..reading(Phase::Hover, None)
    };
    for unit in [0.5, 1.0, 2.0] {
        for scale in [1.0, 1.5, 2.0] {
            for width in [13.5, 18.0, 27.0, 36.0, 72.0] {
                let screen = Screen {
                    tool: Tool::Highlighter,
                    scale,
                    unit,
                    nib_radius: nib_radius_for_width(width),
                    ..Screen::default()
                };
                let guide = circles(sample, &screen);
                let band = guide.iter().find(|c| c.inner == 0.0).unwrap();
                assert_eq!(band.centre, [83.25, 57.75]);
                assert_eq!(band.outer, width * scale * 0.5);
            }
        }
    }
}
