//! Vector commands in the same top-left coordinates as the canvas.
use super::stream;
use crate::canvas::build_ruling;
use anyhow::Result;
use gpui_kit::{point, px, rgb, size, Bounds};
use lopdf::{dictionary, Dictionary, Document, Object};
use note_format::{
    ink::{alpha_of, Stroke},
    settings::Settings,
};
use std::io::Write;

/// A note's blank pages all use the same sheet. Its compressed content
/// stream is shared by every blank page, even for dense dot grids.
pub(super) fn paper(settings: &Settings) -> Result<Vec<u8>> {
    let (w, h) = settings
        .canvas_size
        .display_size(settings.page_display_width);
    let scale = settings.canvas_size.millimetres().0 * 72. / 25.4 / w;
    let mut out = Vec::new();
    writeln!(out, "q {scale:.8} 0 0 -{scale:.8} 0 {:.5} cm", h * scale)?;
    let mut color = rgb(settings.page_color);
    writeln!(
        out,
        "{:.5} {:.5} {:.5} rg 0 0 {w:.3} {h:.3} re f",
        color.r, color.g, color.b
    )?;
    let bounds = Bounds {
        origin: point(px(0.), px(0.)),
        size: size(px(w), px(h)),
    };
    for fill in build_ruling(
        bounds,
        settings.canvas_style,
        settings.page_color,
        settings.rules,
        1.,
    ) {
        let tint = fill.colour.to_rgb();
        if tint != color {
            color = tint;
            writeln!(out, "{:.5} {:.5} {:.5} rg", color.r, color.g, color.b)?;
        }
        let rect = fill.rect;
        if fill.radius > 0. {
            // A round-capped zero-length segment draws a single dot.
            let x = rect.x + fill.radius;
            let y = rect.y + fill.radius;
            writeln!(
                out,
                "{:.5} {:.5} {:.5} RG 1 J {:.3} w {x:.3} {y:.3} m {x:.3} {y:.3} l S",
                color.r, color.g, color.b, rect.width
            )?;
        } else {
            writeln!(
                out,
                "{:.3} {:.3} {:.3} {:.3} re f",
                rect.x, rect.y, rect.width, rect.height
            )?;
        }
    }
    writeln!(out, "Q")?;
    Ok(out)
}

/// Copy the dictionaries we edit. Many textbook pages share a resource
/// dictionary and might already use the same graphics state names.
fn resources(pdf: &Document, dict: &Dictionary, key: &[u8]) -> Result<Dictionary> {
    Ok(if dict.has(key) {
        dict.get_deref(key, pdf)?.as_dict()?.clone()
    } else {
        Dictionary::new()
    })
}

pub(super) fn overlay(
    pdf: &mut Document,
    page: &mut Dictionary,
    [a, b, c, d, e, f]: [f32; 6],
    strokes: Vec<Stroke>,
) -> Result<()> {
    let mut res = resources(pdf, page, b"Resources")?;
    let mut states = resources(pdf, &res, b"ExtGState")?;
    let mut names = std::collections::HashMap::new();

    // Balance the source's graphics state before drawing. A PDF is allowed
    // to leave its last transform, clip or opacity active across streams.
    let mut contents = Vec::new();
    let mut out = Vec::new();
    if page.has(b"Contents") {
        let original = page.get(b"Contents")?;
        let mut streams = match pdf.dereference(original)?.1 {
            Object::Array(array) => array.clone(),
            Object::Null => vec![],
            Object::Stream(_) => vec![original.clone()],
            _ => anyhow::bail!("Invalid PDF page contents"),
        };
        contents.push(Object::Reference(stream(pdf, b"q\n".to_vec())?));
        contents.append(&mut streams);
        writeln!(out, "\nQ")?;
    }
    writeln!(out, "q {a:.8} {b:.8} {c:.8} {d:.8} {e:.5} {f:.5} cm")?;
    for stroke in strokes {
        let Some(([x, y], rest)) = stroke.outline.split_first() else {
            continue;
        };
        let color = stroke.color;
        let opacity = alpha_of(color);
        if opacity < 1. {
            let name = names.entry(color >> 24).or_insert_with(|| {
                let mut name = format!("Ink{}", color >> 24);
                while states.has(name.as_bytes()) {
                    name.push('_');
                }
                states.set(
                    name.as_bytes(),
                    dictionary! { "Type" => "ExtGState", "ca" => opacity },
                );
                name
            });
            writeln!(out, "q /{name} gs")?;
        }
        let color = rgb(color & 0xFFFFFF);
        writeln!(
            out,
            "{:.5} {:.5} {:.5} rg {x:.3} {y:.3} m",
            color.r, color.g, color.b
        )?;
        for [x, y] in rest {
            writeln!(out, "{x:.3} {y:.3} l")?;
        }
        // Fill the entire pressure-sensitive outline at once, so a single
        // highlighter stroke cannot darken where it crosses itself.
        writeln!(out, "f")?;
        if opacity < 1. {
            writeln!(out, "Q")?;
        }
    }
    writeln!(out, "Q")?;
    if !names.is_empty() {
        res.set("ExtGState", states);
        page.set("Resources", res);
    }
    contents.push(Object::Reference(stream(pdf, out)?));
    page.set("Contents", contents);
    Ok(())
}
