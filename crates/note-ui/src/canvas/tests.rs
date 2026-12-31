// Imported by name, not by glob: `use super::*` would bring GPUI's own `test` macro into
// scope and shadow the attribute this module needs.
use super::{
    build_ruling, contrast_color, mix, place, relative_luminance, rule_ink, rules_that_fit,
    CanvasSize, CanvasStyle, Rect, Ruling, RulingSheet, HIGHLIGHTER_COLORS, INK_COLORS,
    PAPER_COLORS, RULE_COLORS,
};
use gpui_kit::{point, px, rgb, size, Bounds, Pixels};
use note_format::paper::{RuleSettings, RuleWeight, PIXELS_PER_MM};
use std::sync::Arc;

use crate::ink_layer::canvas::Fill;
use crate::pages::Quarters;

/// The highlighter's palette is paler than the pen's, and its own.
///
/// The rule the four colours are chosen by: a highlighter is read *through*, so every one of them has to be a
/// colour there is something to read behind — and a palette of its own is what keeps a reader from having to
/// pick a pen colour to get the marker they meant.
#[test]
fn the_highlighter_palette_is_pale_and_its_own() {
    for swatch in HIGHLIGHTER_COLORS.iter() {
        assert!(
            relative_luminance(swatch.color) > 0.5,
            "the {} highlighter is too dark to read through",
            swatch.name
        );
        assert!(
            !INK_COLORS.iter().any(|pen| pen.color == swatch.color),
            "the {} highlighter is one of the pen's colours",
            swatch.name
        );
    }
}

fn rule_color(paper: u32) -> u32 {
    let (color, opacity) = rule_ink(paper, RuleSettings::default());
    mix(paper, color, opacity as f32 / 100.)
}

/// A sheet at a fixed position, so a test can assert about absolute geometry.
fn sheet(width: f32, height: f32) -> Bounds<Pixels> {
    Bounds {
        origin: point(px(24.0), px(24.0)),
        size: size(px(width), px(height)),
    }
}

/// A ruling request for a sheet nobody has turned.
fn upright(paper: Bounds<Pixels>) -> RulingSheet {
    RulingSheet {
        paper,
        turns: Quarters::UPRIGHT,
    }
}

/// The rectangle of a ruling mark, as plain floats.
fn fill_bounds(fill: &Fill) -> (f32, f32, f32, f32) {
    (fill.rect.x, fill.rect.y, fill.rect.width, fill.rect.height)
}

/// Every size is drawn at one scale, so the sizes are comparable rather than merely
/// differently shaped.
#[test]
fn paper_sizes_share_one_scale() {
    let a4 = CanvasSize::A4;
    let a5 = CanvasSize::A5;

    assert!(
        (a4.display_width() - 720.0).abs() < 0.5,
        "A4 is the width the scale is defined by"
    );
    assert!(
        (a5.display_width() / a4.display_width() - 148.0 / 210.0).abs() < 1e-4,
        "A5 keeps its physical proportion to A4"
    );
    assert!(
        (a4.aspect() - 297.0 / 210.0).abs() < 1e-5,
        "the aspect ratio is the paper's own"
    );
    assert!(
        (CanvasSize::Square.aspect() - 1.0).abs() < 1e-6,
        "a square sheet is square"
    );
    assert!(
        CanvasSize::Wide.aspect() < 1.0,
        "the wide sheet is landscape"
    );

    let (width, height) = a4.display_size(500.0);
    assert!(
        (height / width - a4.aspect()).abs() < 1e-5,
        "the height follows the width"
    );
}

/// A blank sheet has nothing printed on it, and every other style prints something.
#[test]
fn only_the_blank_style_is_left_blank() {
    let sheet = sheet(720.0, 1018.0);

    assert!(build_ruling(
        sheet,
        CanvasStyle::Plain,
        0xFF_FF_FF,
        RuleSettings::default(),
        1.0
    )
    .is_empty());

    for style in CanvasStyle::ALL {
        if style == CanvasStyle::Plain {
            continue;
        }
        assert!(
            !build_ruling(sheet, style, 0xFF_FF_FF, RuleSettings::default(), 1.0).is_empty(),
            "{style:?} prints something"
        );
    }
}

/// No rule or dot may fall outside the sheet, because nothing clips it when it is drawn.
#[test]
fn the_ruling_stays_inside_the_sheet() {
    let sheet = sheet(720.0, 1018.0);

    for style in CanvasStyle::ALL {
        for mark in build_ruling(sheet, style, 0xFF_FF_FF, RuleSettings::default(), 1.0) {
            let (x, y, width, height) = fill_bounds(&mark);
            assert!(
                x >= 24.0 - 1e-3 && y >= 24.0 - 1e-3,
                "{style:?} starts outside the sheet at {x},{y}"
            );
            assert!(
                x + width <= 744.0 + 1e-3 && y + height <= 1042.0 + 1e-3,
                "{style:?} ends outside the sheet at {},{}",
                x + width,
                y + height
            );
        }
    }
}

/// Rules are inset from both ends, so one is never mistaken for a border.
#[test]
fn rules_leave_a_margin_at_both_ends() {
    assert_eq!(
        rules_that_fit(0.0, 34.0),
        0,
        "a sheet with no height fits nothing"
    );
    assert_eq!(
        rules_that_fit(34.0, 34.0),
        0,
        "a sheet one spacing tall fits nothing"
    );
    assert_eq!(rules_that_fit(68.0, 34.0), 1);
    assert_eq!(rules_that_fit(102.0, 34.0), 2);
}

/// The ruling survives across frames: rebuilding it per frame would put geometry work on the
/// very frame that is supposed to be showing ink.
#[test]
fn the_ruling_is_rebuilt_only_when_the_sheet_changes() {
    let mut ruling = Ruling::default();
    let sheet = sheet(720.0, 1018.0);

    let first = ruling.rules(
        upright(sheet),
        CanvasStyle::Grid,
        0xFF_FF_FF,
        RuleSettings::default(),
        1.0,
    );
    let again = ruling.rules(
        upright(sheet),
        CanvasStyle::Grid,
        0xFF_FF_FF,
        RuleSettings::default(),
        1.0,
    );
    assert!(
        Arc::ptr_eq(&first, &again),
        "an unchanged sheet is not rebuilt"
    );

    let restyled = ruling.rules(
        upright(sheet),
        CanvasStyle::Dots,
        0xFF_FF_FF,
        RuleSettings::default(),
        1.0,
    );
    assert!(!Arc::ptr_eq(&first, &restyled), "a new style is rebuilt");

    let repapered = ruling.rules(
        upright(sheet),
        CanvasStyle::Dots,
        0x14_16_1A,
        RuleSettings::default(),
        1.0,
    );
    assert!(
        !Arc::ptr_eq(&restyled, &repapered),
        "new paper changes the rule's colour, so it is rebuilt"
    );

    // A page turned is a different ruling, even when the paper and the drawn rectangle are the
    // shapes of a page that has not been: the rules run the other way. (A square, because this test's
    // own `sheet` is the sheet it drew with — the helper has been shadowed.)
    let square = Bounds {
        origin: point(px(24.0), px(24.0)),
        size: size(px(720.0), px(720.0)),
    };
    let turned = RulingSheet {
        turns: Quarters::from_turns(1),
        ..upright(square)
    };
    let upright_ruling = ruling.rules(
        upright(square),
        CanvasStyle::Dots,
        0x14_16_1A,
        RuleSettings::default(),
        1.0,
    );
    let turned_ruling = ruling.rules(
        turned,
        CanvasStyle::Dots,
        0x14_16_1A,
        RuleSettings::default(),
        1.0,
    );
    assert!(
        !Arc::ptr_eq(&upright_ruling, &turned_ruling),
        "a turn is a rebuild"
    );
}

/// The ruling turns with the page: a rule that runs across the paper runs down it once the page is on
/// its side, inside the rectangle the sheet is drawn in.
#[test]
fn the_ruling_turns_with_the_page() {
    let paper = sheet(720.0, 1018.0);
    let rule = vec![Fill::new(
        Rect {
            x: 30.0,
            y: 40.0,
            width: 200.0,
            height: 2.0,
        },
        rgb(0x00_00_00).into(),
    )];

    // The corner the sheet is drawn at. The ruling is placed relative to it, so this is the whole of the
    // placement's input: the pen's own pan is added later, when the marks are drawn.
    let at = (10.0, 20.0);

    // The shape the paper is drawn in, for a page at `turns`: the paper's shape, or that shape on its side.
    // Written out per turn because it is part of the input and not something the mapping can guess — a page
    // and its drawn shape always agree.
    let drawn = |turns: Quarters| Rect {
        x: 10.0,
        y: 20.0,
        width: if turns.swaps_axes() { 1018.0 } else { 720.0 },
        height: if turns.swaps_axes() { 720.0 } else { 1018.0 },
    };

    let once = place(
        rule.clone(),
        RulingSheet {
            paper,
            turns: Quarters::from_turns(1),
        },
        at,
    );
    assert_eq!(
        fill_bounds(&once[0]),
        (986.0, 50.0, 2.0, 200.0),
        "the rule lies the other way, inside the drawn rectangle"
    );

    // Every turn places the mark inside the sheet that is drawn, which is the whole of what the mapping has
    // to get right: a ruling outside its paper is a grid on the desk instead.
    for turns in Quarters::ALL {
        let placed = place(rule.clone(), RulingSheet { paper, turns }, at);
        let (x, y, width, height) = fill_bounds(&placed[0]);
        let rect = drawn(turns);

        assert!(
            x >= rect.x
                && y >= rect.y
                && x + width <= rect.x + rect.width
                && y + height <= rect.y + rect.height,
            "turn {turns} put the rule at {x}, {y} ({width}x{height})"
        );
    }

    // And the whole way round is where it started.
    let round = place(
        rule.clone(),
        RulingSheet {
            paper,
            turns: Quarters::from_turns(4),
        },
        at,
    );
    assert_eq!(
        fill_bounds(&round[0]),
        (40.0, 60.0, 200.0, 2.0),
        "four turns is the page it was"
    );
}

/// A pan does not rebuild the ruling: the marks move by the pan and nothing else is recomputed.
///
/// This is the frame cost a pan used to pay. The pan was part of the cache key, so every frame of every pan
/// missed and rebuilt the grid — a few hundred marks re-laid, per frame, on a 144 Hz panel where a frame is
/// 6.9 ms. The key is now the paper and its turns, which a pan does not touch, and the pan is one offset
/// applied as the marks are drawn. The test is the shape of that: the same request twice is one build, and a
/// second origin moves the same marks without another.
#[test]
fn a_pan_does_not_rebuild_the_ruling() {
    let paper = sheet(720.0, 1018.0);
    let at = upright(paper);

    let mut ruling = Ruling::default();
    let first = ruling.rules(
        at,
        CanvasStyle::Grid,
        0xF5_F0_E6,
        RuleSettings::default(),
        1.0,
    );
    let builds = ruling.rebuilds();

    let again = ruling.rules(
        at,
        CanvasStyle::Grid,
        0xF5_F0_E6,
        RuleSettings::default(),
        1.0,
    );
    assert_eq!(ruling.rebuilds(), builds, "the same sheet is one build");
    assert!(
        Arc::ptr_eq(&first, &again),
        "and the same geometry is handed back"
    );

    // The pan: the same cached marks, moved by the offset, with no rebuild.
    let panned: Vec<Fill> = Ruling::rules_at(&first, (37.0, -12.0), (1024., 1200.)).collect();
    assert_eq!(ruling.rebuilds(), builds, "a pan never misses the cache");
    assert_eq!(
        panned.len(),
        first.len(),
        "the pan moves the marks rather than making more"
    );

    for (moved, still) in panned.iter().zip(first.iter()) {
        assert!(
            (moved.rect.x - still.rect.x - 37.0).abs() < 1e-4
                && (moved.rect.y - still.rect.y + 12.0).abs() < 1e-4,
            "every mark moved by exactly the pan"
        );
    }
}

/// A rule has to be visible on every sheet the toolbar offers, including the dark ones.
#[test]
fn a_rule_reads_on_every_paper() {
    for swatch in PAPER_COLORS.iter() {
        let paper = relative_luminance(swatch.color);
        let rule = rule_color(swatch.color);

        assert_ne!(
            rule, swatch.color,
            "a rule the colour of the {} paper is not a rule",
            swatch.name
        );
        assert!(
            (relative_luminance(rule) - paper).abs() > 0.04,
            "the rule on the {} paper is too faint to see",
            swatch.name
        );
    }
}

/// The ghost cursor's colour has to sit on the opposite side of mid-grey from the sheet, and
/// be stronger than the ruling on that sheet.
///
/// Both halves matter: on the same side of mid-grey it would be invisible on some sheet the
/// toolbar offers, and a cursor no stronger than a rule is a cursor that cannot be found.
#[test]
fn a_cursor_reads_on_every_paper_and_beats_a_rule() {
    for swatch in PAPER_COLORS.iter() {
        let paper = relative_luminance(swatch.color);
        let cursor = relative_luminance(contrast_color(swatch.color));
        let rule = relative_luminance(rule_color(swatch.color));

        assert!(
            (cursor > 0.5) != (paper > 0.5),
            "the cursor on the {} paper is not across mid-grey from it",
            swatch.name
        );
        assert!(
            (cursor - paper).abs() > (rule - paper).abs(),
            "the cursor on the {} paper is no stronger than its ruling",
            swatch.name
        );
    }
}

/// Every label a chooser can show leads back to the choice it stood for.
///
/// The toolbar's selects hold their options as the strings they draw, so a label is the *only*
/// thing that comes back out of them: a size whose label did not resolve would leave the sheet
/// unchanged while the box showed the new name, and two sizes sharing a label would resolve to
/// whichever came first in the list rather than to the one that was picked.
#[test]
fn a_label_leads_back_to_its_choice() {
    let mut seen: Vec<&str> = Vec::new();

    for size in CanvasSize::ALL {
        assert!(
            !seen.contains(&size.label()),
            "two sizes are labelled {}",
            size.label()
        );
        seen.push(size.label());
        assert_eq!(CanvasSize::from_label(size.label()), Some(size));
    }

    for style in CanvasStyle::ALL {
        assert_eq!(CanvasStyle::from_label(style.label()), Some(style));
        assert!(
            CanvasSize::from_label(style.label()).is_none(),
            "a ruling is not a paper size: {}",
            style.label()
        );
    }

    assert_eq!(CanvasSize::from_label("A0"), None);
    assert_eq!(CanvasStyle::from_label("graph"), None);
    assert_eq!(CanvasSize::from_label(""), None);
}

/// Element ids address the element tree, so two swatches sharing one would silently share
/// their hover and press state.
#[test]
fn every_control_has_its_own_element_id() {
    let mut ids: Vec<&str> = Vec::new();

    let controls = PAPER_COLORS
        .iter()
        .chain(RULE_COLORS.iter())
        .chain(INK_COLORS.iter())
        .chain(HIGHLIGHTER_COLORS.iter())
        .map(|swatch| swatch.id);

    for id in controls {
        assert!(!ids.contains(&id), "duplicate element id {id}");
        ids.push(id);
    }

    assert_eq!(
        ids.len(),
        PAPER_COLORS.len() + RULE_COLORS.len() + INK_COLORS.len() + HIGHLIGHTER_COLORS.len()
    );
}

/// What building a sheet's ruling costs.
///
/// A zoom rebuilds it — the ruling is printed on the paper, so it grows with the zoom — and
/// this is the price of the gesture steps that move it enough to matter. A dot grid is the
/// worst of the four styles: its quad count is the product of the rules on both axes rather
/// than their sum.
///
/// Run `cargo test --release -- --nocapture measures_the_ruling_costs`.
#[test]
fn measures_the_ruling_costs() {
    eprintln!("\n── ruling, measured ───────────────────────────────────────────");
    for zoom in [1.0f32, 2.0, 4.0] {
        let sheet = sheet(720.0 * zoom, 1_018.0 * zoom);

        for style in CanvasStyle::ALL {
            // Warm up, then measure what one zoom step pays.
            for _ in 0..8 {
                std::hint::black_box(build_ruling(
                    sheet,
                    style,
                    0xFF_FF_FF,
                    RuleSettings::default(),
                    zoom,
                ));
            }

            let rounds = 20;
            let started = std::time::Instant::now();
            for _ in 0..rounds {
                std::hint::black_box(build_ruling(
                    sheet,
                    style,
                    0xFF_FF_FF,
                    RuleSettings::default(),
                    zoom,
                ));
            }
            let built = started.elapsed() / rounds;
            let quads = build_ruling(sheet, style, 0xFF_FF_FF, RuleSettings::default(), zoom).len();

            eprintln!(
                "  at {zoom:>3.0}x   {:<6} {:>5} quads   {:>8.1?}",
                style.label(),
                quads,
                built
            );
        }
    }
    eprintln!("───────────────────────────────────────────────────────────────\n");
}

#[test]
fn graph_emphasizes_every_fifth_line_on_both_axes_at_any_zoom() {
    for zoom in [0.5, 1., 3.] {
        let marks = build_ruling(
            sheet(720. * zoom, 1018. * zoom),
            CanvasStyle::Graph,
            0xFFFFFF,
            RuleSettings::default(),
            zoom,
        );
        for horizontal in [true, false] {
            let mut axis: Vec<_> = marks
                .iter()
                .filter(|m| (m.rect.width > m.rect.height) == horizontal)
                .collect();
            assert!(axis.len() > 10);
            let at = |m: &Fill| if horizontal { m.rect.y } else { m.rect.x };
            axis.sort_by(|a, b| at(a).total_cmp(&at(b)));
            for (i, m) in axis.iter().enumerate() {
                let (position, thickness) = if horizontal {
                    (m.rect.y, m.rect.height)
                } else {
                    (m.rect.x, m.rect.width)
                };
                assert!(
                    (position - 24. - (i + 1) as f32 * 5. * PIXELS_PER_MM * zoom).abs() < 0.001
                );
                assert_eq!(thickness > zoom, (i + 1) % 5 == 0);
                assert_eq!(m.colour != axis[0].colour, (i + 1) % 5 == 0);
            }
        }
    }
}

#[test]
fn cornell_cues_heading_and_summary_have_no_writing_guides() {
    let marks = build_ruling(
        sheet(700., 1000.),
        CanvasStyle::Cornell,
        0x171521,
        RuleSettings::default(),
        1.,
    );
    let (guides, frame) = marks.split_at(marks.len() - 3);
    assert!(guides.len() > 20);
    let [column, header, summary] = frame else {
        unreachable!()
    };
    assert!((column.rect.x - 234.).abs() < 0.001);
    assert!((header.rect.y - 144.).abs() < 0.001);
    assert!((summary.rect.y - 824.).abs() < 0.001);
    for guide in guides {
        assert_eq!(guide.rect.x, column.rect.x);
        assert!(guide.rect.y > header.rect.y && guide.rect.y < summary.rect.y);
        let end = |mark: &Fill| mark.rect.x + mark.rect.width;
        assert!((end(guide) - end(header)).abs() < 0.001);
    }
}

#[test]
fn custom_dot_settings_are_physical_cached_and_culled_after_panning() {
    let at = upright(sheet(720., 1018.));
    let mut cache = Ruling::default();
    let mut rules = RuleSettings::default();
    let mut draw = |rules| cache.rules(at, CanvasStyle::Dots, 0xFFFFFF, rules, 2.);
    let original = draw(rules);
    rules.spacing_mm = Some(3.5);
    let dense = draw(rules);
    assert!(dense.len() > original.len());
    assert!((dense[1].rect.x - dense[0].rect.x - 24.).abs() < 0.001);
    rules.weight = RuleWeight::Bold;
    let bold = draw(rules);
    assert_eq!(bold[0].rect.width, dense[0].rect.width * 1.5);
    rules.color = Some(0x334455);
    let tinted = draw(rules);
    assert_ne!(tinted[0].colour, bold[0].colour);
    rules.opacity = Some(100);
    let solid = draw(rules);
    assert_eq!(solid[0].colour, rgb(0x334455).into());
    assert!(Arc::ptr_eq(&solid, &draw(rules)));
    // First dot straddles the window corner. Do not discard a partial mark.
    let visible: Vec<_> = Ruling::rules_at(&solid, (-49., -49.), (10., 10.)).collect();
    assert_eq!(visible.len(), 1);
    assert!(visible[0].rect.x < 0. && visible[0].rect.y < 0.);
    assert_eq!(cache.rebuilds(), 5);
}

#[test]
fn automatic_rules_match_existing_sheets_and_ignore_invalid_spacing() {
    assert_eq!(rule_color(0xFFFFFF), mix(0xFFFFFF, 0x5A7C9E, 0.25));
    assert_eq!(rule_color(0x15171B), mix(0x15171B, 0xFFFFFF, 0.22));
    for value in 0..=255 {
        let grey = value * 0x010101;
        assert!((relative_luminance(rule_color(grey)) - relative_luminance(grey)).abs() > 0.04);
    }
    for mm in [f32::NAN, f32::INFINITY, 0., 0.0001, 21.] {
        let rules = RuleSettings {
            spacing_mm: Some(mm),
            ..Default::default()
        };
        assert_eq!(rules.spacing(CanvasStyle::Grid), Some(28.));
        assert_eq!(rules.spacing(CanvasStyle::Ruled), Some(34.));
        assert_eq!(rules.spacing(CanvasStyle::Plain), None);
    }
}
