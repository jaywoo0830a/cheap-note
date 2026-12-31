use super::*;
use crate::input::Point;
use note_format::paper::PIXELS_PER_MM as MM;

fn sample(phase: Phase, x: f32, y: f32, us: u64) -> Reading {
    Reading {
        at_us: us,
        ..Reading::at(phase, Point::new(x, y))
    }
}

#[test]
fn ruler_measurements_are_in_logical_pixels_and_reject_unequal_axes() {
    let mut c = Calibration::default();
    let start = sample(Phase::Down, 900., 900., 0);
    let x = sample(Phase::Up, 900. - 200. * MM, 900., 1);
    let y = sample(Phase::Up, 900., 900. - 200. * MM, 1);
    for r in [start, y, start, x, start, sample(Phase::Up, 900., 400., 1)] {
        assert!(c.measure(&r, 2.).is_none());
    }
    assert!(c.prompt().contains("5%"));
    c.measure(&start, 2.);
    c.measure(&sample(Phase::Leave, 0., 0., 1), 2.);
    assert!(c.measure(&x, 2.).is_none());
    for r in [start, x, start] {
        assert!(c.measure(&r, 2.).is_none());
    }
    assert!((c.measure(&y, 2.).unwrap() - 2.).abs() < 1e-5);
}

#[test]
fn shorter_ruler_starts_over_and_ignores_unrelated_pointers() {
    let mut c = Calibration::default();
    let start = sample(Phase::Down, 0., 0., 0);
    c.measure(&start, 1.);
    c.measure(&sample(Phase::Up, 50. * MM, 0., 1), 1.);
    c.switch_length();
    assert!(c.prompt().contains("25 mm"));
    assert!(c.prompt().contains("horizontal"));
    for (x, y) in [(25. * MM, 0.), (0., 25. * MM)] {
        c.measure(&start, 1.);
        let mut end = sample(Phase::Up, x, y, 1);
        end.id = 5;
        c.measure(&Reading { id: 5, ..start }, 1.);
        assert_eq!(c.measure(&end, 1.), None);
        end.id = 0;
        let zoom = c.measure(&end, 1.);
        assert_eq!(zoom, (y > 0.).then_some(1.));
    }
}

#[test]
fn switching_display_density_between_axes_requires_a_fresh_pair() {
    let mut c = Calibration::default();
    let start = sample(Phase::Down, 0., 0., 0);
    c.measure(&start, 1.);
    c.measure(&sample(Phase::Up, 50. * MM, 0., 1), 1.);
    c.measure(&start, 2.);
    assert_eq!(c.measure(&sample(Phase::Up, 0., 100. * MM, 1), 2.), None);
    assert!(c.horizontal.is_none());
    assert!(c.prompt().contains("Display changed"));
}

#[test]
fn interrupted_or_invalid_input_does_not_finish_an_axis() {
    let mut c = Calibration::default();
    let start = sample(Phase::Down, 10., 10., 0);
    for end in [
        sample(Phase::Cancel, 200., 10., 1),
        sample(Phase::Up, 10., 10., 1),
        sample(Phase::Up, 200., 150., 1),
        sample(Phase::Up, f32::NAN, 10., 1),
        sample(Phase::Up, 200., f32::INFINITY, 1),
        Reading {
            eraser: true,
            ..sample(Phase::Up, 200., 10., 1)
        },
    ] {
        c.measure(&start, 1.);
        assert!(c.measure(&end, 1.).is_none());
        assert!(c.horizontal.is_none());
        assert!(c.start.is_none());
    }
}
