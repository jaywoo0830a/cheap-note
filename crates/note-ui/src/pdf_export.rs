//! Write the open note in reading order. PDFium stays on the window thread.
//! The worker keeps the source PDF's streams intact and adds vector page content.
use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use anyhow::{ensure, Context, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use note_format::{
    mapped::MappedBytes,
    note::{NOTE_DB, NOTE_PDF},
    pages::{Page, PageEntry, Quarters},
    settings::Settings,
    store::NoteStore,
};
use tempfile::NamedTempFile;

mod paint;

pub(super) fn write(
    folder: &Path,
    requested: &Path,
    layout: &[PageEntry],
    settings: &Settings,
    pending: Receiver<Result<(), String>>,
) -> Result<PathBuf> {
    pending
        .recv()
        .context("The note writer stopped")?
        .map_err(anyhow::Error::msg)?;
    let store = NoteStore::open_snapshot(&folder.join(NOTE_DB))?;
    let saved = store.layout()?;
    ensure!(
        saved.is_empty() || saved == layout,
        "Pages changed. Please export again."
    );
    let mut path = requested.to_owned();
    let exact = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
    if !exact {
        path.as_mut_os_string().push(".pdf");
    }
    let parent = path.parent().context("Choose a destination folder")?;
    let working_pdf = path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(NOTE_PDF))
        && parent.join(NOTE_DB).is_file();
    ensure!(
        !working_pdf && !parent.canonicalize()?.starts_with(folder.canonicalize()?),
        "Choose a location outside the working note"
    );
    if let Some(original) = store.source()? {
        if let (Ok(original), Ok(target)) =
            (Path::new(&original).canonicalize(), path.canonicalize())
        {
            ensure!(
                original != target,
                "Choose a different name to keep the original PDF"
            );
        }
    }

    // Keep an existing destination intact until the complete PDF has been written.
    let mut tmp = NamedTempFile::new_in(parent)?;
    let mut pdf = compose(folder, &store, layout, settings)?;
    drop(store);
    {
        let mut out = BufWriter::new(tmp.as_file_mut());
        pdf.save_to(&mut out)?;
        out.flush()?;
    }
    if exact {
        tmp.persist(&path)?;
    } else {
        // The save panel has not confirmed replacement of the extended name.
        tmp.persist_noclobber(&path)
            .context("Choose a new PDF file name")?;
    }
    Ok(path)
}

fn compose(
    folder: &Path,
    store: &NoteStore,
    layout: &[PageEntry],
    settings: &Settings,
) -> Result<Document> {
    ensure!(!layout.is_empty(), "There are no pages to export");
    let width = settings.page_display_width;
    ensure!(width.is_finite() && width > 0., "Invalid sheet width");
    let selected: HashSet<_> = layout
        .iter()
        .filter_map(|entry| match entry.show {
            Page::Document(i) => Some(i),
            Page::Blank => None,
        })
        .collect();

    let mut pdf = if selected.is_empty() {
        let mut pdf = Document::with_version("1.7");
        let catalog = pdf.add_object(dictionary! { "Type" => "Catalog" });
        pdf.trailer.set("Root", catalog);
        pdf
    } else {
        let bytes =
            MappedBytes::open(&folder.join(NOTE_PDF)).context("Cannot read the original PDF")?;
        let pdf = Document::load_mem(&bytes).context("Cannot open the original PDF")?;
        ensure!(
            !pdf.is_encrypted() && !pdf.was_encrypted(),
            "The source PDF is encrypted"
        );
        pdf
    };
    if pdf.version.as_str() < "1.4" {
        pdf.version = "1.4".into(); // Transparency for highlighters.
    }
    let source: Vec<_> = pdf.page_iter().collect();
    let removed: Vec<_> = (0..source.len())
        .filter(|i| !selected.contains(i))
        .map(|i| i as u32 + 1)
        .collect();
    if !removed.is_empty() {
        pdf.delete_pages(&removed);
    }
    let root = pdf.new_object_id();
    let mut pages = Vec::with_capacity(layout.len());
    let mut paper = None;
    let mut used = HashSet::new();
    for (index, entry) in layout.iter().enumerate() {
        let turns = entry.rotation();
        let (id, mut page) = match entry.show {
            Page::Blank => {
                let background = match paper {
                    Some(id) => id,
                    None => {
                        let id = stream(&mut pdf, paint::paper(settings)?)?;
                        paper = Some(id);
                        id
                    }
                };
                let (w, h) = settings.canvas_size.millimetres();
                let pt = 72.0 / 25.4;
                (
                    pdf.new_object_id(),
                    dictionary! {
                        "Type" => "Page", "MediaBox" => vec![0.into(), 0.into(), (w*pt).into(), (h*pt).into()],
                        "Resources" => Dictionary::new(), "Contents" => background,
                    },
                )
            }
            Page::Document(i) => {
                let id = *source.get(i).context("Missing page in the source PDF")?;
                ensure!(used.insert(id), "Repeated source page {}", i + 1);
                (id, inherited(&pdf, id)?)
            }
        };
        let rotation = if page.has(b"Rotate") {
            let degrees = page.get_deref(b"Rotate", &pdf)?.as_i64()?;
            ensure!(degrees % 90 == 0, "Invalid PDF rotation");
            Quarters::from_turns((degrees.rem_euclid(360) / 90) as i32)
        } else {
            Quarters::UPRIGHT
        };
        let total = rotation.turned(turns.turns().into());
        let strokes = store
            .load(index as u64)
            .with_context(|| format!("Cannot load ink on page {}", index + 1))?;
        if !strokes.is_empty() {
            let bounds = visible_box(&pdf, &page)?;
            // PDF pages fit their turned width. A blank sheet keeps its own
            // scale when turned, just like NoteApp::page_layout.
            let fit = if entry.show == Page::Blank {
                Quarters::UPRIGHT
            } else {
                total
            };
            let scale = fit.draws((bounds[2] - bounds[0], bounds[3] - bounds[1])).0 / width;
            let transform = matrix(bounds, rotation, scale);
            paint::overlay(&mut pdf, &mut page, transform, strokes)?;
        }
        page.set("Rotate", i32::from(total.turns()) * 90);
        page.set("Parent", root);
        pdf.set_object(id, page);
        pages.push(Object::Reference(id));
    }
    pdf.set_object(
        root,
        dictionary! {
            "Type" => "Pages", "Count" => pages.len() as i64, "Kids" => pages,
        },
    );
    let catalog = pdf.catalog_mut()?;
    catalog.set("Pages", root);
    if !removed.is_empty() || paper.is_some() {
        catalog.remove(b"PageLabels");
    }
    pdf.prune_objects();
    Ok(pdf)
}

fn stream(pdf: &mut Document, bytes: Vec<u8>) -> Result<ObjectId> {
    let mut stream = Stream::new(Dictionary::new(), bytes);
    stream.compress()?;
    Ok(pdf.add_object(stream))
}

/// A page moved under the new root loses its ancestors. Resolve the four
/// inheritable entries first, taking the nearest ancestor for each.
fn inherited(pdf: &Document, id: ObjectId) -> Result<Dictionary> {
    let mut parent = pdf.get_dictionary(id)?;
    let mut page = parent.clone();
    let mut seen = HashSet::new();
    while parent.has(b"Parent") {
        let id = parent.get(b"Parent")?.as_reference()?;
        ensure!(seen.insert(id), "Circular PDF page tree");
        parent = pdf.get_dictionary(id)?;
        for key in ["MediaBox", "CropBox", "Rotate", "Resources"] {
            if !page.has(key.as_bytes()) {
                if let Ok(value) = parent.get(key.as_bytes()) {
                    page.set(key, value.clone());
                }
            }
        }
    }
    Ok(page)
}

fn visible_box(pdf: &Document, page: &Dictionary) -> Result<[f32; 4]> {
    let rect = |key: &[u8]| -> Result<[f32; 4]> {
        let coords = page.get_deref(key, pdf)?.as_array()?;
        ensure!(coords.len() == 4, "Invalid PDF page box");
        let mut values = [0.; 4];
        for (v, item) in values.iter_mut().zip(coords) {
            *v = pdf.dereference(item)?.1.as_float()?;
            ensure!(v.is_finite(), "Invalid PDF page coordinate");
        }
        let [x, y, u, v] = values;
        Ok([x.min(u), y.min(v), x.max(u), y.max(v)])
    };
    let [mut l, mut b, mut r, mut t] = rect(b"MediaBox")?;
    if page.has(b"CropBox") {
        let [x, y, u, v] = rect(b"CropBox")?;
        l = l.max(x);
        b = b.max(y);
        r = r.min(u);
        t = t.min(v);
    }
    ensure!(r > l && t > b, "The PDF page has no visible area");
    Ok([l, b, r, t])
}

/// Ink starts at the top left of the visible, intrinsically rotated page.
/// Map back to PDF user space. The note's extra turn is applied by /Rotate.
fn matrix([l, b, r, t]: [f32; 4], rotation: Quarters, s: f32) -> [f32; 6] {
    match rotation.turns() {
        1 => [0., s, s, 0., l, b],
        2 => [-s, 0., 0., s, r, b],
        3 => [0., -s, -s, 0., r, t],
        _ => [s, 0., 0., -s, l, t],
    }
}

#[cfg(test)]
mod tests;
