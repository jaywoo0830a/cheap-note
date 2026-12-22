//! Shared inputs and report contract for the native canvas benchmarks.
use crate::ink_layer::canvas::{Canvas, Fill, Ink, Rect};
use crate::report::{Budget, Command, Report, Row, Value, Verdict};
use gpui_kit::{rgb, rgba, Hsla};
use note_format::ink::{Bounds, InkPoint, Stroke};
use std::sync::Arc;
use std::time::Duration;

/// The canvas the benchmark asks for, in device pixels.
pub const CANVAS: (usize, usize) = (1_280, 900);

/// The sheet the page is drawn on, in the paper's own units — the same figures Windows uses.
const SHEET: (f32, f32) = (720.0, 1_000.0);

/// Where the sheet sits on the desk.
const MARGIN: f32 = 40.0;

/// Empty baseline followed by powers of two from 2^0 through 2^13.
const DEFAULT_STROKES: [usize; 15] = [
    0, 1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192,
];

/// How many warm frames each page is measured over.
const DEFAULT_FRAMES: u32 = 30;

/// Usage is identical on both platforms, including the two budgeted columns.
pub const USAGE: &str = "usage: cheap-note --bench [--format table|json] [--strokes 0,1,2,4,8,16,32,64,128,256,512,1024,2048,4096,8192] [--frames 30] [--max-ms N]\n\n\
    Draws synthetic pages with the application's native renderer. Reports first, warm, worst, rebuild, pan, present and frame times.\n\
    --max-ms N fails the run (exit 1) if any row's `rebuild_work` or `present` exceeds N milliseconds. For 120 Hz use 8.33.\n";

/// What the command line asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub strokes: Vec<usize>,
    pub frames: u32,
    /// `--max-ms`, when a gate was asked for.
    pub budget: Option<Budget>,
}

impl Options {
    pub fn parse(args: &[String]) -> Result<Option<Self>, String> {
        let mut strokes = DEFAULT_STROKES.to_vec();
        let mut frames = DEFAULT_FRAMES;
        let mut budget = None;
        let mut at = 0;

        while at < args.len() {
            match args[at].as_str() {
                "--help" | "-h" => {
                    return Ok(None);
                }
                "--strokes" => {
                    at += 1;
                    let list = args
                        .get(at)
                        .ok_or("--strokes needs a comma-separated list of counts")?;
                    strokes = parse_strokes(list)?;
                }
                "--frames" => {
                    at += 1;
                    let count = args
                        .get(at)
                        .ok_or("--frames needs a count")?
                        .parse::<u32>()
                        .map_err(|_| "--frames must be a whole number")?;
                    if count == 0 {
                        return Err(String::from("--frames must be at least one"));
                    }
                    frames = count;
                }
                "--max-ms" => {
                    at += 1;
                    let value = args
                        .get(at)
                        .ok_or("--max-ms needs a number of milliseconds")?;
                    budget = Some(Budget::from_name(value)?);
                }
                other if other.starts_with("--max-ms=") => {
                    budget = Some(Budget::from_name(&other["--max-ms=".len()..])?);
                }
                other => return Err(format!("unknown argument: {other}")),
            }

            at += 1;
        }

        Ok(Some(Options {
            strokes,
            frames,
            budget,
        }))
    }
}

/// A comma-separated list of stroke counts.
pub(crate) fn parse_strokes(text: &str) -> Result<Vec<usize>, String> {
    let mut counts = Vec::new();

    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }

        let count = part
            .parse::<usize>()
            .map_err(|_| format!("--strokes must be a whole number: {part}"))?;
        counts.push(count);
    }

    if counts.is_empty() {
        return Err(String::from("--strokes named no counts"));
    }

    Ok(counts)
}

/// One page's measurements.
#[derive(Clone, Copy, Debug)]
pub struct PageCost {
    pub strokes: usize,
    pub first: Duration,
    pub warm: Duration,
    pub worst: Duration,
    pub rebuild: Duration,
    pub rebuild_work: Duration,
    pub pan: Duration,
    pub present: Duration,
    /// Mean elapsed frame time, including any overlapping GPU work only once.
    pub frame: Duration,
}

/// Both backends report the same columns. Each backend owns its timing boundaries.
pub fn report(
    options: &Options,
    platform: &'static str,
    tool: String,
    costs: &[PageCost],
    note: Option<String>,
) -> Report {
    let mut report = Report::new(Command::Bench, platform, tool).columns(&[
        "strokes",
        "first",
        "warm",
        "worst",
        "rebuild",
        "rebuild_work",
        "pan",
        "present",
        "frame",
    ]);

    for cost in costs {
        report.push(Row::new(
            format!("{} strokes", cost.strokes),
            vec![
                Value::Count(cost.strokes as u64),
                Value::Millis(ms(cost.first)),
                Value::Millis(ms(cost.warm)),
                Value::Millis(ms(cost.worst)),
                Value::Millis(ms(cost.rebuild)),
                Value::Millis(ms(cost.rebuild_work)),
                Value::Millis(ms(cost.pan)),
                Value::Millis(ms(cost.present)),
                Value::Millis(ms(cost.frame)),
            ],
        ));
    }

    let report = report.conclude(Verdict::Ok, note.clone());

    // A budget, when one was asked for, replaces the unconditional `ok` with its own verdict. It is
    // applied last so the gate cannot be forgotten by a path that returns early.
    match options.budget {
        None => report,
        Some(budget) => {
            let (verdict, sentence) = budget.judge(&report.columns, &report.rows);
            report.conclude(verdict, sentence.or(note))
        }
    }
}

/// A duration as milliseconds, in the one unit the contract uses.
pub fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

/// Deterministic handwriting shared by the Metal and Direct2D benchmarks.
pub fn page(strokes: usize) -> Canvas {
    let mut list = Vec::with_capacity(strokes);
    for index in 0..strokes {
        let x = 70.0 + ((index * 37) % 580) as f32;
        let y = 70.0 + ((index * 53) % 880) as f32;
        let points = (0..24)
            .map(|step| {
                let step = step as f32;
                InkPoint::new(x + step * 2.0, y + (step * 0.45).sin() * 6.0, 2.0)
            })
            .collect();

        let stroke = Stroke::from_points(points, Stroke::DEFAULT_COLOR);
        list.push(Arc::new(stroke));
    }
    canvas(Arc::new(list))
}

/// The power report uses the same sheet with its own input-generated strokes.
pub(crate) fn canvas(strokes: Arc<Vec<Arc<Stroke>>>) -> Canvas {
    let ink = Ink {
        origin: (MARGIN, MARGIN),
        zoom: 1.0,
        paper: SHEET,
        visible: Bounds::new((0.0, 0.0), SHEET),
        revision: 1,
        strokes,
        ..Default::default()
    };

    let sheet = Rect {
        x: MARGIN,
        y: MARGIN,
        width: SHEET.0,
        height: SHEET.1,
    };

    let fills = vec![
        Fill::new(
            Rect {
                x: MARGIN + 8.0,
                y: MARGIN + 8.0,
                width: SHEET.0,
                height: SHEET.1,
            },
            Hsla::from(rgba(0x0000_0022)),
        ),
        Fill::new(sheet, Hsla::from(rgb(0xF7_F3_EA))),
    ];

    let rules = (0..40)
        .map(|line| {
            Fill::new(
                Rect {
                    x: MARGIN + 24.0,
                    y: MARGIN + 40.0 + line as f32 * 22.0,
                    width: SHEET.0 - 48.0,
                    height: 1.0,
                },
                Hsla::from(rgba(0x3B6E_A522)),
            )
        })
        .collect();

    Canvas {
        desk: Hsla::from(rgb(0x2A2A2E)),
        scale: 1.0,
        fills,
        sheet: Some(sheet),
        rules,
        page: None,
        ink,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_frame_cost_and_gates_only_rebuild_work_and_present() {
        let options = Options::parse(&args(&["--max-ms=5"])).unwrap().unwrap();
        let mut cost = PageCost {
            strokes: 29,
            first: Duration::from_millis(10),
            warm: Duration::from_millis(8),
            worst: Duration::from_millis(12),
            rebuild: Duration::from_millis(10),
            rebuild_work: Duration::from_millis(4),
            pan: Duration::from_millis(7),
            present: Duration::from_millis(3),
            frame: Duration::from_millis(11),
        };
        let measured = |cost| report(&options, "test", "test".into(), &[cost], None);
        let result = measured(cost);
        assert_eq!(result.verdict, Verdict::Ok);
        assert!(
            matches!(result.rows[0].get(&result.columns, "frame"), Some(Value::Millis(ms)) if (*ms - 11.0).abs() < 1e-9)
        );
        // Metal's GPU interval already falls inside the elapsed frame.
        cost.frame = cost.warm;
        let metal = measured(cost);
        assert!(
            matches!(metal.rows[0].get(&metal.columns, "frame"), Some(Value::Millis(ms)) if (*ms - 8.0).abs() < 1e-9)
        );
        cost.present = Duration::from_millis(6);
        assert_eq!(measured(cost).verdict, Verdict::Failed);
        cost.present = Duration::ZERO;
        cost.rebuild_work = Duration::from_millis(6);
        assert_eq!(measured(cost).verdict, Verdict::Failed);
    }

    #[test]
    fn usage_matches_the_shared_defaults() {
        assert!(USAGE.contains("cheap-note --bench"));
        assert!(USAGE.contains("--format table|json"));
        assert!(USAGE.contains(&format!("--frames {DEFAULT_FRAMES}")));
        assert!(USAGE.contains(&format!(
            "--strokes {}",
            DEFAULT_STROKES.map(|n| n.to_string()).join(",")
        )));
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_stroke_list_is_a_list() {
        assert_eq!(parse_strokes("0, 2,16").unwrap(), vec![0, 2, 16]);
        assert_eq!(parse_strokes("1000").unwrap(), vec![1000]);
    }

    /// The default page set is the one the Windows benchmark uses, so the two tables can be read side by
    /// side. A platform-specific default would make the comparison an exercise in arithmetic.
    #[test]
    fn the_defaults_are_the_shared_page_set() {
        let options = Options::parse(&args(&[])).unwrap().unwrap();

        assert_eq!(
            options.strokes,
            std::iter::once(0)
                .chain((0..=13).map(|n| 1usize << n))
                .collect::<Vec<_>>()
        );
        assert_eq!(options.frames, DEFAULT_FRAMES);
    }

    #[test]
    fn a_stroke_list_and_a_frame_count_are_both_read() {
        let options = Options::parse(&args(&["--strokes", "1,2", "--frames", "5"]))
            .unwrap()
            .unwrap();

        assert_eq!(options.strokes, vec![1, 2]);
        assert_eq!(options.frames, 5);
    }

    #[test]
    fn oversized_frame_counts_cannot_wrap_the_duration_divisor() {
        assert!(Options::parse(&args(&["--frames", "4294967296"])).is_err());
    }

    #[test]
    fn zero_frames_is_a_mistake() {
        let error = Options::parse(&args(&["--frames", "0"])).unwrap_err();
        assert!(error.contains("at least one"), "{error}");
    }

    #[test]
    fn a_stroke_count_that_is_not_a_number_names_itself() {
        let error = Options::parse(&args(&["--strokes", "abc"])).unwrap_err();
        assert!(
            error.contains("abc"),
            "the sentence names what was typed: {error}"
        );
    }

    /// `--help` asks for the usage rather than for a run.
    #[test]
    fn help_asks_for_nothing_to_be_measured() {
        assert_eq!(Options::parse(&args(&["--help"])).unwrap(), None);
    }

    /// A flag the benchmark does not own is refused here rather than passed to `draw`.
    #[test]
    fn an_unknown_argument_is_refused() {
        let error = Options::parse(&args(&["--format", "json"])).unwrap_err();
        assert!(error.contains("--format"), "{error}");
    }

    /// The page the benchmark draws is a whole sheet: a desk, a shadow, ink and ruling.
    ///
    /// A page of ink alone would leave the fills and the rules untimed, and those are most of what a
    /// frame's `behind` list is.
    #[test]
    fn the_page_has_a_sheet_ruling_and_ink() {
        let page = page(29);

        assert_eq!(page.ink.strokes.len(), 29);
        assert!(page
            .ink
            .strokes
            .iter()
            .all(|s| s.points.len() == 24 && !s.outline.is_empty()));
        assert_eq!(page.ink.revision, 1);
        assert_eq!(page.fills.len(), 2, "the shadow and the sheet");
        assert_eq!(page.rules.len(), 40);
        assert!(page.sheet.is_some());
    }

    /// Two runs draw the same page, so a change in the numbers is a change in the renderer.
    #[test]
    fn the_page_is_deterministic() {
        let first = page(316);
        let second = page(316);

        assert_eq!(first.ink.strokes.len(), second.ink.strokes.len());
        assert_eq!(
            first.ink.strokes[7].points.len(),
            second.ink.strokes[7].points.len()
        );
        assert_eq!(
            first.ink.strokes[7].points[3].x,
            second.ink.strokes[7].points[3].x
        );
    }

    /// Durations reach the contract as milliseconds, the one unit both commands use.
    #[test]
    fn durations_are_milliseconds() {
        assert_eq!(ms(Duration::from_millis(4)), 4.0);
        assert!((ms(Duration::from_micros(1_500)) - 1.5).abs() < f64::EPSILON);
    }
}
