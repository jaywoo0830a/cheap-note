use super::*;
use crate::pdfium::{self, Format, Progress, RenderJob};
use note_format::{
    history::HistoryUpdate,
    ink::{with_alpha, InkPoint, Stroke},
    note::{Note, NoteWriter},
    paper::CanvasStyle,
};
use std::{fs, time::Duration};
use tempfile::tempdir;

fn dot(x: f32, y: f32, color: u32) -> Stroke {
    Stroke::from_points(vec![InkPoint::new(x, y, 12.)], color)
}

fn blank() -> PageEntry {
    PageEntry::new(Page::Blank)
}

// Inherited, offset crop, shared resources, an indirect contents array
// and a transformation left active at the end of each source page.
fn book(turns: &[i32]) -> Vec<u8> {
    let mut pdf = Document::with_version("1.7");
    let root = pdf.new_object_id();
    let resources = pdf.add_object(dictionary! {
        "Font" => dictionary! { "F1" => dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" } },
        "ExtGState" => dictionary! { "Ink128" => dictionary! { "ca" => 0.1 } },
    });
    let mut pages = vec![];
    for (i, turn) in turns.iter().enumerate() {
        let commands = format!("BT /F1 14 Tf 40 160 Td (Chapter {i}) Tj ET\n1 0 0 1 400 500 cm");
        let data = stream(&mut pdf, commands.into_bytes()).unwrap();
        let contents = pdf.add_object(vec![Object::Reference(data)]);
        let mut page = dictionary! {
            "Type" => "Page", "Parent" => root, "Contents" => contents,
        };
        if *turn != 1 {
            page.set("Rotate", turn * 90);
        }
        pages.push(Object::Reference(pdf.add_object(page)));
    }
    pdf.set_object(
        root,
        dictionary! {
            "Type" => "Pages", "Count" => pages.len() as i64, "Kids" => pages,
            "Resources" => resources, "Rotate" => 90,
            "MediaBox" => vec![0.into(), 0.into(), 260.into(), 380.into()],
            "CropBox" => vec![20.into(), 30.into(), 220.into(), 330.into()],
        },
    );
    let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    pdf.trailer.set("Root", catalog);
    let mut bytes = vec![];
    pdf.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn exported_pages_keep_text_order_paper_and_queued_ink() -> Result<()> {
    let dir = tempdir()?;
    let mut note = Note::open(&dir.path().join("note"))?;
    let source = book(&[0, 0, 1]);
    note.put_document("book.pdf", &source)?;
    let layout = [
        PageEntry::new(Page::Document(0)),
        blank().turned(1),
        PageEntry::new(Page::Document(2)).turned(2),
        blank(),
    ];
    note.store_mut().set_layout(&layout)?;
    let settings = Settings {
        canvas_style: CanvasStyle::Graph,
        page_color: 0xfbf3e4,
        ..Settings::default()
    };
    let writer = NoteWriter::spawn(note.dir())?;
    writer.append(1, vec![dot(90., 120., 0x0000ff)], HistoryUpdate::default());
    writer.append(
        2,
        vec![dot(60., 80., with_alpha(0xffff00, 0.5))],
        HistoryUpdate::default(),
    );
    let out = write(
        note.dir(),
        &dir.path().join("필기"),
        &layout,
        &settings,
        writer.before_read(),
    )?;
    assert_eq!(out, dir.path().join("필기.pdf"));
    assert_eq!(fs::read(note.dir().join(NOTE_PDF))?, source);
    let pdf = Document::load(&out)?;
    let pages = pdf.get_pages();
    assert_eq!(pages.len(), 4);
    assert!(pdf.extract_text(&[1])?.contains("Chapter 0"));
    assert!(pdf.extract_text(&[3])?.contains("Chapter 2"));
    assert!(!pdf.extract_text(&[1, 2, 3, 4])?.contains("Chapter 1"));
    let page = |n| pdf.get_dictionary(pages[&n]).unwrap();
    assert_eq!(page(2).get(b"Rotate")?.as_i64()?, 90);
    assert_eq!(page(3).get(b"Rotate")?.as_i64()?, 270);
    let size = page(2).get(b"MediaBox")?.as_array()?;
    assert!((size[2].as_float()? - 595.28).abs() < 0.01);
    assert!((size[3].as_float()? - 841.89).abs() < 0.01);
    let ink = String::from_utf8(pdf.get_page_content(pages[&2]))?;
    assert!(ink.contains("0.00000 0.00000 1.00000 rg"));
    assert!(ink.contains(" re f"));
    assert_eq!(
        pdf.get_page_contents(pages[&2])[1],
        pdf.get_page_contents(pages[&4])[0]
    );
    let states = |n| {
        page(n)
            .get_deref(b"Resources", &pdf)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"ExtGState")
            .unwrap()
            .as_dict()
            .unwrap()
    };
    assert!(!states(1).has(b"Ink128_"));
    assert!(states(3).has(b"Ink128") && states(3).has(b"Ink128_"));
    assert!(pdf.get_page_images(pages[&2])?.is_empty());
    writer.finish()?;
    Ok(())
}

fn render(document: &pdfium::Document, page: usize, width: u32) -> (u32, u32, Vec<u8>) {
    let mut job =
        RenderJob::new(document, page, width, Quarters::UPRIGHT, Format::Bgra, true).unwrap();
    for _ in 0..100 {
        match job.advance(Duration::from_millis(100)) {
            Progress::Finished => {
                let (w, h, p) = job.pixels().unwrap();
                return (w, h, p.to_vec());
            }
            Progress::Failed(msg) => panic!("{msg}"),
            Progress::Unfinished => {}
        }
    }
    panic!("PDF render timed out")
}

#[test]
fn crop_and_both_rotations_match_the_canvas_in_pdfium() -> Result<()> {
    let _guard = pdfium::exclusive();
    if !pdfium::available() {
        return Ok(());
    }
    let dir = tempdir()?;
    let mut note = Note::open(&dir.path().join("note"))?;
    let intrinsic: Vec<_> = (0..16).map(|i| i / 4).collect();
    note.put_document("book.pdf", &book(&intrinsic))?;
    let writer = NoteWriter::spawn(note.dir())?;
    let layout: Vec<_> = (0..16)
        .map(|i| {
            writer.append(
                i,
                vec![dot(35., 50., with_alpha(0xff0000, 0.5))],
                HistoryUpdate::default(),
            );
            PageEntry::new(Page::Document(i as usize)).turned((i % 4) as i32)
        })
        .collect();
    let settings = Settings {
        page_display_width: 300.,
        ..Settings::default()
    };
    let file = write(
        note.dir(),
        &dir.path().join("test.PDF"),
        &layout,
        &settings,
        writer.before_read(),
    )?;
    let pdf = pdfium::Document::open("test.pdf".into(), MappedBytes::open(&file)?)?;
    assert_eq!(pdf.page_count(), 16);
    for (i, page) in layout.iter().enumerate() {
        let (w, h, p) = render(&pdf, i, 300);
        let turn = page.rotation();
        let size = turn.draws((w as f32, h as f32));
        let (x, y) = crate::ink::drawn_of_paper((35., 50.), size, turn);
        let offset = 4 * (y as usize * w as usize + x as usize);
        let pixel = &p[offset..offset + 4];
        assert!(
            (124..=130).contains(&pixel[0]) && pixel[2] == 255,
            "page {i}: {pixel:?}"
        );
    }
    writer.finish()?;
    Ok(())
}

#[test]
fn failed_exports_never_replace_the_original_or_an_unconfirmed_file() -> Result<()> {
    let dir = tempdir()?;
    let mut note = Note::open(&dir.path().join("note"))?;
    let target = dir.path().join("keep.pdf");
    let settings = Settings::default();
    fs::write(&target, b"keep")?;
    let writer = NoteWriter::spawn(note.dir())?;
    let run =
        |target: &Path, page| write(note.dir(), target, &[page], &settings, writer.before_read());
    assert!(run(&dir.path().join("keep"), blank()).is_err());
    assert!(run(&target, PageEntry::new(Page::Document(0))).is_err());
    assert!(run(&note.dir().join(NOTE_PDF), blank()).is_err());
    note.store_mut().set_source(Some(&target))?;
    assert!(write(
        note.dir(),
        &target,
        &[blank()],
        &settings,
        writer.before_read()
    )
    .is_err());
    assert_eq!(fs::read(target)?, b"keep");
    writer.finish()?;
    Ok(())
}

#[test]
fn a_snapshot_keeps_the_same_page_while_the_writer_continues() -> Result<()> {
    let dir = tempdir()?;
    let mut note = Note::open(dir.path())?;
    let snapshot = NoteStore::open_snapshot(&dir.path().join(NOTE_DB))?;
    note.store_mut()
        .append(0, &[dot(10., 20., 0)], &HistoryUpdate::default())?;
    assert_eq!(note.store().load(0)?.len(), 1);
    assert!(snapshot.load(0)?.is_empty());
    Ok(())
}

#[test]
fn standalone_sheets_render_the_paper_and_variable_width_strokes() -> Result<()> {
    let _guard = pdfium::exclusive();
    if !pdfium::available() {
        eprintln!("skipping: PDFium is not available");
        return Ok(());
    }
    let dir = tempdir()?;
    let note = Note::open(&dir.path().join("note"))?;
    let writer = NoteWriter::spawn(note.dir())?;
    let line = Stroke::from_points(
        vec![
            InkPoint::new(100., 100., 2.),
            InkPoint::new(300., 100., 18.),
        ],
        0x0022ff,
    );
    writer.append(0, vec![line], HistoryUpdate::default());
    for style in CanvasStyle::ALL {
        let settings = Settings {
            canvas_style: style,
            page_color: 0xfbf3e4,
            ..Settings::default()
        };
        let path = write(
            note.dir(),
            &dir.path().join("sheet.pdf"),
            &[blank()],
            &settings,
            writer.before_read(),
        )?;
        let doc = pdfium::Document::open("sheet.pdf".into(), MappedBytes::open(&path)?)?;
        let (w, _, p) = render(&doc, 0, 720);
        let pixel = |x: usize, y: usize| {
            let offset = 4 * (y * w as usize + x);
            &p[offset..offset + 3]
        };
        let paper = pixel(5, 5);
        assert_eq!(paper, [228, 243, 251]);
        assert_eq!(pixel(110, 105), paper);
        assert_eq!(pixel(295, 105), [255, 34, 0]);
        let (x, y) = match style {
            CanvasStyle::Plain => (28, 28),
            CanvasStyle::Ruled => (50, 34),
            CanvasStyle::Grid | CanvasStyle::Dots => (28, 28),
            CanvasStyle::Graph => (17, 17),
            CanvasStyle::Cornell => (216, 450),
        };
        assert_eq!(
            pixel(x, y) == paper,
            style == CanvasStyle::Plain,
            "{style:?}"
        );
    }
    writer.finish()?;
    Ok(())
}
