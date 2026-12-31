use super::*;
use crate::ink::InkDocument;
use crate::input::Point;
use crate::pages::Quarters;
use crate::settings::Settings;
use note_format::paper::PIXELS_PER_MM as MM;
use std::time::Duration;

fn sample(phase: Phase, x: f32, y: f32, us: u64) -> Reading {
    Reading {
        at_us: us,
        ..Reading::at(phase, Point::new(x, y))
    }
}

fn straight() -> [Reading; 3] {
    [
        sample(Phase::Down, 10., 20., 0),
        sample(Phase::Move, 12., 20., 4000),
        sample(Phase::Move, 14., 20., 8000),
    ]
}

#[test]
fn preview_vanishes_on_corners_stops_gaps_and_page_edges() {
    let map = InkTransform::identity();
    let now = Instant::now();
    let mut doc = InkDocument::blank();
    doc.consume(&straight(), &map, &Settings::default());
    let original = doc.open().unwrap();
    let mut m = Motion::default();
    for r in [
        sample(Phase::Move, 14., 22., 12000),
        sample(Phase::Move, 12., 20., 12000),
        sample(Phase::Move, 14., 20., 12000),
        sample(Phase::Move, 14.3, 20., 12000),
        sample(Phase::Move, 15., 20., 12000),
        sample(Phase::Cancel, 16., 20., 12000),
        sample(Phase::Move, 16., 20., 8000),
        sample(Phase::Move, 16., 20., 60000),
        sample(Phase::Leave, 16., 20., 12000),
        sample(Phase::Up, 16., 20., 12000),
    ] {
        m.track(&straight(), Some(0), &map, InkPrediction::Ms4, now);
        assert_eq!(
            m.display(original, &map, now).points.len(),
            original.points.len() + 1
        );
        m.track(&[r], Some(0), &map, InkPrediction::Ms4, now);
        assert_eq!(m.display(original, &map, now).points, original.points);
    }
    let edge = InkTransform {
        paper: (15., 25.),
        ..map
    };
    m.track(&straight(), Some(0), &edge, InkPrediction::Ms4, now);
    assert_eq!(m.display(original, &edge, now).points, original.points);
    m.track(&straight(), Some(0), &map, InkPrediction::Ms4, now);
    assert!(m.expire(now + Duration::from_millis(19)));
    assert!(!m.expire(now + Duration::from_millis(20)));
    assert_eq!(m.display(original, &map, now).points, original.points);
}

#[test]
fn predicted_tip_stays_on_the_display_copy_at_every_rotation() {
    for rotation in Quarters::ALL {
        let map = InkTransform {
            scale: 2.,
            zoom: 1.25,
            origin: (-30., -50.),
            paper: (400., 600.),
            rotation,
            bar: 0.,
        };
        let mut doc = InkDocument::blank();
        // Keep the motion above the low-speed taper even with Retina scale.
        let input = straight().map(|mut r| {
            r.pixel.x *= 2.;
            r
        });
        let settings = Settings::default();
        let now = Instant::now();
        let mut motion = Motion::default();
        doc.consume(&input, &map, &settings);
        motion.track(
            &input,
            doc.pen_pointer(),
            &map,
            settings.ink_prediction,
            now,
        );
        let visible = motion.display(doc.open().unwrap(), &map, now);
        let tip = crate::app::tablet::tip(&visible, &map).unwrap();
        let [x, y] = tip;
        let raw = crate::app::tablet::tip(doc.open().unwrap(), &map).unwrap();
        assert!((raw[0] - 14.).abs() < 0.001 && (raw[1] - 10.).abs() < 0.001);
        assert!(
            (x - 16.).abs() < 0.001 && (y - 10.).abs() < 0.001,
            "{rotation:?} {tip:?}"
        );
        assert_eq!(visible.points.len(), doc.open().unwrap().points.len() + 1);
        let lift = sample(Phase::Up, 28., 20., 12000);
        doc.consume(&[lift], &map, &settings);
        motion.track(
            &[lift],
            doc.pen_pointer(),
            &map,
            settings.ink_prediction,
            now,
        );
        assert!(motion.preview.is_none());
        let mut baseline = InkDocument::blank();
        baseline.consume(&input, &map, &settings);
        baseline.consume(&[lift], &map, &settings);
        assert_eq!(doc.finished()[0].points, baseline.finished()[0].points);
        assert_eq!(doc.finished()[0].bounds, baseline.finished()[0].bounds);
        assert!(doc.undo());
        assert!(doc.finished().is_empty());
        assert!(doc.redo());
        assert_eq!(doc.finished()[0].points, baseline.finished()[0].points);
    }
}

#[test]
fn prediction_can_be_disabled_and_never_carries_into_other_tools() {
    let now = Instant::now();
    let map = InkTransform::identity();
    let mut motion = Motion::default();
    let mut doc = InkDocument::blank();
    let input = straight();
    let settings = Settings::default();
    for tool in [
        crate::ink::Tool::Pen,
        crate::ink::Tool::Highlighter,
        crate::ink::Tool::Eraser,
        crate::ink::Tool::Lasso,
    ] {
        doc.set_mode(tool);
        doc.consume(&input, &map, &settings);
        motion.track(&input, doc.pen_pointer(), &map, InkPrediction::Ms4, now);
        assert_eq!(motion.preview.is_some(), tool == crate::ink::Tool::Pen);
    }
    motion.track(&input, Some(0), &map, InkPrediction::Ms4, now);
    assert!(motion.preview.is_some());
    motion.track(&input, Some(0), &map, InkPrediction::Off, now);
    assert!(motion.preview.is_none());
    assert!(motion.last.is_none());
}

/// Compare with a held-out position 4 ms later. This measures spatial error,
/// never driver latency or time-to-photon. Run with --nocapture for the table.
#[test]
fn replay_pen_paths() {
    let now = Instant::now();
    let map = InkTransform::identity();
    let settings = Settings::default();
    let position = |path: &str, ms: f32| {
        let d = ms * 0.15; // 150 mm/s
        let (x, y) = match path {
            "line" => (d, 0.),
            "loop" => (3. * (d / 3.).cos(), 3. * (d / 3.).sin()),
            "wave" => (ms * 0.072, 1.4 * (ms * 0.085).sin()),
            _ => {
                // 6 mm side, abrupt corners
                let t = d % 24.;
                (
                    (9. - (t - 9.).abs()).clamp(0., 6.),
                    (9. - (t - 15.).abs()).clamp(0., 6.),
                )
            }
        };
        ((10. + x) * MM, (10. + y) * MM)
    };
    for step in [4, 8] {
        for path in ["line", "loop", "corner", "wave"] {
            let mut errors = Vec::new();
            for prediction in InkPrediction::ALL {
                let mut doc = InkDocument::blank();
                let mut motion = Motion::default();
                let mut sum = 0.;
                for i in 0..120 {
                    let t = (i * step) as f32;
                    let (mut x, mut y) = position(path, t);
                    if path == "wave" {
                        // Variable speed with deterministic +/-0.04 mm position noise.
                        x += 0.04 * MM * (t * 1.71).cos();
                        y += 0.04 * MM * (t * 0.49).sin();
                    }
                    let r = sample(
                        if i == 0 { Phase::Down } else { Phase::Move },
                        x,
                        y,
                        (i * step * 1000) as u64,
                    );
                    doc.consume(&[r], &map, &settings);
                    motion.track(&[r], doc.pen_pointer(), &map, prediction, now);
                    let real = doc.open().unwrap();
                    let visible = motion.display(real, &map, now);
                    let p = visible.points.last().unwrap();
                    let last = real.points.last().unwrap();
                    assert!((p.x - last.x).hypot(p.y - last.y) <= 1.2 * MM + 0.002);
                    let q = position(path, t + 4.);
                    sum += (p.x - q.0).hypot(p.y - q.1) / MM;
                }
                errors.push(sum / 120.);
            }
            println!(
                "{} Hz {path} mean error (mm), Off/2/4/6/8 ms: {errors:.3?}",
                1000 / step
            );
            assert!(errors[2] < errors[0]);
        }
    }
}
