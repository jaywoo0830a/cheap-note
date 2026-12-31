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
    assert!(cursor.body_shape().is_some());
    assert!(cursor.body_length() > 0.0);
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

    let mut screen = crate::platform::Screen::default();
    let mesh = |screen: &crate::platform::Screen| {
        let mut vertices = Vec::new();
        Mark::new(cursor, screen).paint_stylus([0.; 2], 1., |tri| vertices.extend(tri));
        vertices
    };
    let normal = mesh(&screen);
    screen.unit = 2.;
    let large = mesh(&screen);
    assert!(!normal.is_empty());
    assert_eq!(normal.len(), large.len());
    for (a, b) in normal.iter().zip(large) {
        assert_eq!(a.position.map(|v| 2. * v), b.position);
        assert_eq!(a.colour, b.colour);
    }
    assert!((cursor.body_length_at(2.0) - cursor.body_length() * 2.0).abs() < 1e-4);

    assert_eq!(cursor.body_shape_at(0.0), Some(one));
    assert_eq!(cursor.body_shape_at(f32::NAN), Some(one));
    assert_eq!(cursor.body_shape_at(-1.0), Some(one));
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

/// Isolate the contact mark from lighting and the shadow of the stylus.
fn tip(sample: Reading, screen: &crate::platform::Screen) -> Vec<StylusVertex> {
    let cursor = PenCursor::from_sample(sample, screen.scale).unwrap();
    let mut vertices = Vec::new();
    let nib = cursor.position().map(|x| x * screen.scale);
    Mark::new(cursor, screen).paint_tip(nib, screen.scale, |tri| vertices.extend(tri));
    vertices
}

#[test]
fn ink_and_eraser_tips_are_centred_circles_at_any_angle() {
    use crate::{ink::Tool, platform::Screen};
    for tool in [Tool::Pen, Tool::Highlighter, Tool::Eraser] {
        let screen = Screen {
            tool,
            nib_radius: 5.0,
            ..Screen::default()
        };
        for tilt in [None, Some((0., 0.)), Some((4., 1.)), Some((35., -30.))] {
            for phase in [
                Phase::Enter,
                Phase::Hover,
                Phase::Down,
                Phase::Move,
                Phase::Up,
            ] {
                let sample = reading(phase, tilt);
                let Point { x, y } = sample.pixel;
                let mesh = tip(sample, &screen);
                let colour = mesh[0].colour;
                assert!(colour[3] > 0);
                assert!(mesh.iter().all(|v| v.colour == colour));
                let distance = |[px, py]: [f32; 2]| (px - x).hypot(py - y);
                let radius = distance(mesh[1].position);
                assert!(radius > 0.);
                for [centre, a, b] in mesh.as_chunks::<3>().0 {
                    assert_eq!(centre.position, [x, y]);
                    for edge in [a, b] {
                        assert!(
                            (distance(edge.position) - radius).abs() < 0.0001,
                            "{tool:?} {phase:?} {tilt:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_hardware_eraser_has_the_same_tip_as_the_toolbar_eraser() {
    use crate::{ink::Tool, platform::Screen};
    let screen = Screen {
        tool: Tool::Lasso,
        erase_radius: 25.5,
        ..Screen::default()
    };
    let sample = reading(Phase::Hover, None);
    let expected = tip(
        sample,
        &Screen {
            tool: Tool::Eraser,
            ..screen
        },
    );
    for (inverted, eraser) in [(true, false), (false, true), (true, true)] {
        let actual = tip(
            Reading {
                inverted,
                eraser,
                ..sample
            },
            &screen,
        );
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(&expected) {
            assert_eq!(a.position, b.position);
            assert_eq!(a.colour, b.colour);
        }
    }
}

#[test]
fn lasso_has_no_disk_and_leaves_only_the_barrel_when_tilted() {
    let screen = crate::platform::Screen {
        tool: crate::ink::Tool::Lasso,
        ..Default::default()
    };
    for phase in [Phase::Hover, Phase::Down, Phase::Move, Phase::Up] {
        let missing = tip(reading(phase, None), &screen);
        let upright = tip(reading(phase, Some((0., 0.))), &screen);
        for cross in [missing, upright] {
            assert!(!cross.is_empty());
            assert!(cross.iter().all(|v| {
                let [x, y] = v.position;
                (x - 100.).abs() < 1. || (y - 200.).abs() < 1.
            }));
        }
        assert!(tip(reading(phase, Some((30., 20.))), &screen).is_empty());
    }
}

#[test]
fn eraser_radius_follows_page_zoom_and_density_independently_of_ui_scale() {
    use crate::{ink::Tool, platform::Screen};
    for zoom in [0.05, 1., 4., 16.] {
        for scale in [1., 1.5, 2.] {
            for unit in [0.5, 1., 2.] {
                let screen = Screen {
                    tool: Tool::Eraser,
                    erase_radius: 28. * zoom,
                    scale,
                    unit,
                    ..Default::default()
                };
                for phase in [Phase::Hover, Phase::Down, Phase::Move] {
                    let sample = reading(phase, Some((25., -40.)));
                    let mesh = tip(sample, &screen);
                    let right = mesh.iter().map(|v| v.position[0]).reduce(f32::max).unwrap();
                    assert!((right - sample.pixel.x - 28. * zoom * scale).abs() < 0.001);
                }
            }
        }
    }
}

#[test]
fn matching_ink_and_paper_keep_a_visible_tip() {
    use crate::platform::Screen;
    for (dark_paper, colour) in [(true, 0), (false, 0xFF_FF_FF)] {
        let screen = Screen {
            dark_paper,
            colour,
            ..Screen::default()
        };
        let mesh = tip(reading(Phase::Hover, Some((0., 0.))), &screen);
        assert_eq!(mesh[0].colour[0] > 128, dark_paper);
        assert!(mesh.iter().all(|v| v.colour == mesh[0].colour));
    }
}

#[test]
fn highlighter_preview_diameter_tracks_stroke_width_at_every_density() {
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
                let preview = tip(sample, &screen);
                let radius = width * scale * 0.5;
                for axis in 0..2 {
                    let centre = [sample.pixel.x, sample.pixel.y][axis];
                    let positions = preview.iter().map(|v| v.position[axis]);
                    assert_eq!(positions.clone().reduce(f32::min), Some(centre - radius));
                    assert_eq!(positions.reduce(f32::max), Some(centre + radius));
                }
            }
        }
    }
}
