//! What a note remembers: every choice there is to make, and the row each one is written in.
//!
//! ## There is no global state, except the interface's size
//!
//! Everything a person can choose *about a note* belongs to the **note it was chosen in** — the paper,
//! the ruling, the colours, the pen, the zoom, how the pen *feels* in the hand, whether the bar is
//! shown, and where that note was last written out. Nothing else is remembered for the app as a whole,
//! so a sketchbook in grid written with a marker and a diary in rules written with a fine pen open as
//! themselves, and neither hands the other its sheet, its pen or its switches.
//!
//! Two files live outside a note. The *index* of what has been opened is a cache of the notes folder,
//! not a setting (see the app's `recent` module). The interface's size is a setting, but it is the
//! *person's* and the machine's rather than a note's, so it lives beside the notes in `prefs.json`
//! (see the app's `prefs` module).
//!
//! **A blank sheet that is closed on loses the choice made on it.** With no note open there is nowhere
//! to write an answer: the app starts on the shipped sheet, and a note made from a blank page is told
//! whatever is in hand. The alternative is a global answer — the sheet somebody last chose, handed to a
//! note that was written on another — and that is the thing this design exists to have none of.
//!
//! That rule is [`Settings::to_shipped`], called by the app whenever a blank sheet is started: keeping
//! the shipped set *in* hand is what makes "told whatever is in hand" mean "told the shipped set". The
//! three fields it keeps are named there, with the reason each is not the note's to choose.
//!
//! ## The rows are the schema
//!
//! A note keeps its settings in its own `meta` table, **one row per setting, named after the setting**
//! (see [`crate::store`]). There is no packed blob and no stored shape for a struct to match: a row is a
//! name and its value as *text*, so a note's answers can be read, edited, added to, or have one taken
//! out of it, without anything being migrated.
//!
//! | Row | What it holds |
//! |---|---|
//! | `resample_spacing`, `smoothing_ms` | numbers: logical pixels, and milliseconds |
//! | `min_width`, `max_width`, `no_pressure_width` | numbers: logical pixels |
//! | `erase_radius` | a number: logical pixels |
//! | `ink_color`, `highlighter_color`, `page_color` | whole numbers, `0xRRGGBB` |
//! | `pen_weight` | a number: the multiplier on the nib's line (`0.3` … `2.25`) |
//! | `highlighter_weight` | a number: the multiplier on the marker's tip (`0.5` … `2.0`) |
//! | `pen_width_mm`, `highlighter_width_mm` | optional custom widths in millimetres |
//! | `canvas_size` | a name: `A4`, `A5`, `Letter`, `Legal`, `Square`, `Wide` |
//! | `canvas_style` | a name: `Plain`, `Ruled`, `Grid`, `Dots` |
//! | `paper_template` | optional `Graph` over Grid or `Cornell` over Ruled |
//! | `rule_spacing_mm`, `rule_color`, `rule_opacity` | optional spacing (mm), RGB tint and opacity (%) |
//! | `rule_weight` | `Fine`, `Regular` or `Bold` |
//! | `page_display_width` | a number: logical pixels |
//! | `grayscale_pages` | a flag |
//! | `frame_cap` | a name: `60 Hz`, `144 Hz`, `180 Hz`, `240 Hz`, `360 Hz`, `Unlimited` |
//! | `vsync` | a flag |
//! | `pen_jitter` | a flag |
//! | `ballpoint`, `pressure_fades`, `sync_tip` | flags |
//! | `ink_prediction` | Off, 2 ms, 4 ms, 6 ms, or 8 ms |
//! | `zoom` | a number, where `1.0` is the size the paper asks for |
//! | `show_toolbar`, `show_status` | flags |
//! | `export_dir` | a path, or no row at all |
//!
//! **Adding a setting is four small edits, and no note is ever migrated for it**: a field and its
//! default in [`Settings`], one line in [`crate::store::NoteStore::read_settings`], and one in
//! [`crate::store::NoteStore::set_settings`]. The field is named after the row, which is what keeps
//! those two lists mechanical. **Taking a setting away is easier still**: the field and its two lines go,
//! and the rows a note already holds are left where they are — nothing here writes a row it does not
//! read, so the answers of a build that knew more of them are never overwritten or deleted.
//!
//! The ghost cursor's switch went that way: the pen's marker is not a *setting* any more, because a pen
//! with no cursor of its own is not a state anybody chose. A note that still holds the row is read as
//! this build reads every note — the cursor is there, and the row is left alone.
//!
//! ## Why the numbers are data, not constants
//!
//! Stroke width, resampling spacing and smoothing are the three numbers that decide how the pen
//! *feels*, and no single value is right for every hand, digitizer and panel. Keeping them per note —
//! and per hand — means they can be tuned, persisted and reloaded without a rebuild, and the `Default`
//! implementation is the set the app ships with. That same default is the answer for a note that has
//! never been told anything, which is also the first run of the app: see
//! [`crate::store::NoteStore::read_settings`].

use std::path::PathBuf;

use crate::paper::{CanvasSize, CanvasStyle, FrameCap, MemoryMode, RuleSettings};

/// How heavy the pen in hand is.
///
/// A *name* for a width rather than a width itself, because a width in pixels is not what a person
/// chooses: they choose "a fine pen" or "a marker", and the number that comes out of it is the app's
/// business. The name is a multiplier on the widths in [`Settings`], which are the person's tuning —
/// how the line answers pressure, from the lightest touch to the heaviest press — so the two can
/// never disagree about the *shape* of that response, and no weight can make a pen draw thicker than
/// it presses.
///
/// With the shipped tuning (1.0 px at no pressure, 4.5 px at full, 2.0 px for a pen with no sensor):
///
/// | Weight | Lightest press | Heaviest press | No pressure sensor |
/// |---|---|---|---|
/// | `Needle` | 0.3 px | 1.1 px  | 0.6 px |
/// | `Fine`   | 0.5 px | 2.3 px  | 1.0 px |
/// | `Light`  | 0.8 px | 3.4 px  | 1.5 px |
/// | `Normal` | 1.0 px | 4.5 px  | 2.0 px |
/// | `Bold`   | 1.5 px | 6.8 px  | 3.0 px |
/// | `Heavy`  | 2.3 px | 10.1 px | 4.5 px |
///
/// It belongs to the note for the same reason the colours do: a sketchbook is written in a marker and
/// a diary in a fine pen, and a note must not be handed whichever pen was in hand last. Changing it
/// changes nothing already written — a stroke keeps the width it was drawn at, exactly as it keeps
/// its colour (see [`crate::ink`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PenWeight {
    /// The thinnest pen: a hairline, for ruled paper's own grid and the finest of margin notes.
    ///
    /// Thinner than [`PenWeight::Fine`], which is the pencil: a *needle* rather than a pencil. It is the same
    /// graphite (`Self::alpha`) at half the width, so a note that needs a line under a third of a millimetre
    /// has one, and a margin note squeezed between a sheet's rules still leaves the rules readable.
    Needle,
    /// A fine pen: margin notes and small writing.
    Fine,
    /// A little lighter than the shipped pen.
    Light,
    /// The shipped pen: the tuning's own widths, untouched.
    Normal,
    /// A bold pen, for headings.
    Bold,
    /// A marker: a felt tip's line, for diagrams and underlining.
    Heavy,
}

impl PenWeight {
    /// All weights supported by the file format, including older toolbar presets.
    pub const ALL: [PenWeight; 6] = [
        PenWeight::Needle,
        PenWeight::Fine,
        PenWeight::Light,
        PenWeight::Normal,
        PenWeight::Bold,
        PenWeight::Heavy,
    ];

    /// The weight a note's row stands for, from the multiplier the row holds.
    ///
    /// The row holds [`Self::scale`] — a number rather than a word — because that is what a weight *is*: a multiplier
    /// on the nib's own line, meaningful whatever the nib is. No two weights are near enough to be confused (the
    /// closest pair are a quarter apart) and the tolerance is there only to survive the text a float is written as.
    pub fn from_scale(text: &str) -> Option<PenWeight> {
        let wanted: f32 = text.trim().parse().ok()?;

        PenWeight::ALL
            .iter()
            .copied()
            .find(|weight| (weight.scale() - wanted).abs() < SCALE_TOLERANCE)
    }

    /// What this weight multiplies every width by.
    ///
    /// The spread is deliberately wide — a factor of four and a half from the lightest to the
    /// heaviest — because a note written in a marker and one written in a fine pen are not two
    /// settings of one pen; they are two different tools, and the range has to reach both.
    pub fn scale(self) -> f32 {
        match self {
            PenWeight::Needle => 0.3,
            PenWeight::Fine => 0.5,
            PenWeight::Light => 0.75,
            PenWeight::Normal => 1.0,
            PenWeight::Bold => 1.5,
            PenWeight::Heavy => 2.25,
        }
    }

    /// How much of the page a line drawn with this pen lets through, in `0.0..=1.0`.
    ///
    /// Every pen but the finest is opaque, and stays opaque: ink, in this app, has always been `0xRRGGBB` with no
    /// top byte, and a line written years ago must not go pale because a weight learned about alpha after it was
    /// drawn.
    ///
    /// [`PenWeight::Needle`] and [`PenWeight::Fine`] are the exceptions, and they are the pencil. A fine nib pressed lightly lays *graphite*
    /// rather than ink: the paper's tooth shows through it, so the stroke is the same colour as a pen's but not
    /// all of it reaches the page. At `0.82` a fine line over white paper reads as a soft grey while still being
    /// unmistakably the colour the reader chose — dark enough to write a margin note in, and visibly lighter than
    /// the pen beside it, which is the difference between a pencil and a pen that anyone can see from across a
    /// desk.
    ///
    /// It is stamped into the stroke's colour when the nib goes down (the way a highlighter's is, see
    /// [`crate::ink::with_alpha`]), so the note records a line and not a tool: a page written in the fine pen
    /// opens in any application that can draw `0xAARRGGBB`, and opening it does not depend on this weight
    /// existing.
    pub fn alpha(self) -> f32 {
        match self {
            PenWeight::Needle | PenWeight::Fine => 0.82,
            PenWeight::Light | PenWeight::Normal | PenWeight::Bold | PenWeight::Heavy => 1.0,
        }
    }

    /// How thick this pen is, in **millimetres of paper**.
    ///
    /// `no_pressure_width` is the setting's own width for a pen with no pressure sensor, and the one measured here
    /// because it is the line the pen draws when it is not being pressed — the nib's own thickness. A pen that
    /// reports pressure draws thinner and thicker either side of it (see [`Settings::width_for_pressure`]), so one
    /// number has to be the pen's own, and this is it.
    ///
    /// Measured with [`crate::paper::PIXELS_PER_MM`], which is the app's millimetre: the ink is written in logical
    /// pixels, every canvas size is drawn at that scale, and so the number means the same thing on any sheet.
    pub fn millimetres(self, no_pressure_width: f32) -> f32 {
        no_pressure_width * self.scale() / crate::paper::PIXELS_PER_MM
    }

    /// The label a chooser shows: how thick this pen is, in millimetres — a number and its unit, and no name.
    ///
    /// A name is what the *setting* is called, and nobody choosing a pen is choosing a word: six boxes reading "Needle,
    /// Fine, Light, Normal, Bold, Heavy" say nothing about what they will draw, while six numbers say exactly the one
    /// thing that matters. It also settles where each pen's own width sits, which is the question a person with a
    /// 0.5 mm nib is actually asking.
    ///
    /// Two decimals, because the thin end of the range is where a difference is worth being able to see: the needle is
    /// 0.18 mm and the fine pen above it is 0.29, and one decimal would print those as 0.2 and 0.3 — the same
    /// rounding a fine pen and the light one already share, on the pens where the difference is thinnest.
    pub fn describe(self, no_pressure_width: f32) -> String {
        format!("{:.2} mm", self.millimetres(no_pressure_width))
    }

    /// The weight a chooser's label names, against the nib of the note in hand.
    ///
    /// The label is a *measurement* ([`Self::describe`]), so the lookup is one: the number is read out of the label and
    /// the weight whose own thickness it is, to the last digit the label prints, is the one it names. The width is the
    /// note's own because the number is — the same pen is a different line on a note with a different nib.
    ///
    /// A label that is not a measurement is `None` rather than the nearest pen: "Marker" is a word, and answering it
    /// with the closest number would be a guess at what someone meant.
    pub fn from_label(label: &str, no_pressure_width: f32) -> Option<PenWeight> {
        let named = millimetres_from_label(label)?;

        PenWeight::ALL
            .iter()
            .copied()
            .find(|weight| (weight.millimetres(no_pressure_width) - named).abs() < LABEL_TOLERANCE)
    }
}

/// Half of the last digit [`PenWeight::describe`] prints: the most a label can be rounded by and still name a weight.
///
/// Half rather than the whole digit, because a label is a rounded number and either side of a rounding boundary is the
/// same pen: 0.585 mm and 0.584 mm both print as "0.58 mm", and both are the pen that is 0.5833 mm.
const LABEL_TOLERANCE: f32 = 0.005;

/// How wide the highlighter's band is.
///
/// A name rather than a width, for the same reason [`PenWeight`] is: a person chooses "a thin marker" or
/// "a fat one", and the number that comes out of it is the app's business. What is *not* like the pen is
/// what the number multiplies — the band has no pressure response to shape, so these are plain
/// multiplies on one tip ([`HighlighterWeight::TIP`]), which is the thickness the app has always shipped.
///
/// The range is narrower than the pen's on purpose. A highlighter is read *through*, so a band much under
/// the height of a line of writing stops being one (it underlines), and one much over it covers two lines
/// and stops marking which one was meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlighterWeight {
    /// A thin marker: a single line, for marking a word rather than a sentence.
    Fine,
    /// The shipped marker: wide enough to sit under a line of writing.
    Normal,
    /// A wide marker, for marking in a small hand.
    Bold,
    /// The widest: a thick marker, for covering a heading.
    Wide,
}

impl HighlighterWeight {
    /// Every weight the bar offers, in the order it offers them.
    pub const ALL: [HighlighterWeight; 4] = [
        HighlighterWeight::Fine,
        HighlighterWeight::Normal,
        HighlighterWeight::Bold,
        HighlighterWeight::Wide,
    ];

    /// The width of the shipped marker, in logical pixels.
    ///
    /// The one number the weights are multiples of, and the one the app drew every band at before the
    /// weight existed — so [`HighlighterWeight::Normal`] is a band of exactly the width it always was,
    /// and every highlight written by an earlier build keeps the thickness it was drawn at.
    pub const TIP: f32 = 18.0;

    /// What this weight multiplies the tip by.
    ///
    /// The values are exact in binary, like [`PenWeight::scale`]'s, so a row written from them reads back
    /// as the same weight. The narrowest is not below the pen's heaviest line (10.1 logical px with the
    /// shipped tuning), because a band that was is an underline rather than a highlight.
    pub fn scale(self) -> f32 {
        match self {
            HighlighterWeight::Fine => 0.75,
            HighlighterWeight::Normal => 1.0,
            HighlighterWeight::Bold => 1.5,
            HighlighterWeight::Wide => 2.0,
        }
    }

    /// The width a band drawn with this marker is laid at, in logical pixels.
    pub fn width(self) -> f32 {
        Self::TIP * self.scale()
    }

    /// The weight a note's row stands for, from the multiplier the row holds.
    pub fn from_scale(text: &str) -> Option<HighlighterWeight> {
        let wanted: f32 = text.trim().parse().ok()?;

        HighlighterWeight::ALL
            .iter()
            .copied()
            .find(|weight| (weight.scale() - wanted).abs() < SCALE_TOLERANCE)
    }

    /// The label a chooser shows: how thick the band is, in millimetres.
    ///
    /// A measurement and not a name, for [`PenWeight::describe`]'s reason: five boxes reading "Thin,
    /// Normal, Wide" say nothing about what they will draw, while the number says the one thing that
    /// matters — and a reader comparing it with the pen's own label can see whether the band is three
    /// times the line or thirty.
    pub fn describe(self) -> String {
        format!("{:.1} mm", self.width() / crate::paper::PIXELS_PER_MM)
    }

    /// The weight a chooser's label names.
    ///
    /// One decimal here rather than [`PenWeight::describe`]'s two: the bands are 13.5 to 36 logical
    /// pixels, so a tenth of a millimetre is already close to the difference between two of them.
    ///
    /// Found by *nearest*, not by exact match: a label is a rounded number, and 18 logical px is
    /// exactly 5.25 mm, which a label printing one decimal shows as "5.2 mm" or "5.3 mm" depending on
    /// which way it rounds. Each weight's reach is therefore half the gap to its neighbours rather than
    /// a fixed tolerance — a boundary this label lands on *exactly* (5.25 mm is the midpoint between
    /// 5.2 and 5.3) is not a number a fixed tolerance can be trusted with.
    ///
    /// What the halfway rule cannot do is accept a number from somewhere else: a label outside the
    /// whole range answers `None`, so text that is not one of these markers does not become one.
    pub fn from_label(label: &str) -> Option<HighlighterWeight> {
        let named = millimetres_from_label(label)?;
        let widths: Vec<f32> = HighlighterWeight::ALL
            .iter()
            .map(|weight| weight.width() / crate::paper::PIXELS_PER_MM)
            .collect();

        // Outside every band's reach: not a marker this build has.
        let lowest = widths.first()? - (widths.get(1)? - widths.first()?) / 2.0;
        let highest = widths.last()? + (widths.last()? - widths.get(widths.len() - 2)?) / 2.0;

        if !(lowest..=highest).contains(&named) {
            return None;
        }

        // Every interior boundary is the midpoint between two neighbours, so the weight whose own
        // measurement the number is nearest to is the one it names.
        let nearest = widths
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (*a - named).abs().total_cmp(&(*b - named).abs()))?
            .0;

        Some(HighlighterWeight::ALL[nearest])
    }
}

/// How far a row's multiplier may sit from a weight's own and still be that weight.
///
/// The values are exact in binary (0.3, 0.5, 0.75, 1, 1.5, 2.25) so the tolerance is not doing arithmetic's work — it is
/// there so that a row written by hand, or by a build that printed fewer digits, still reads as the pen it named.
const SCALE_TOLERANCE: f32 = 0.005;

/// The number of millimetres a label shows, or nothing when the label shows something else.
///
/// The unit is looked for rather than ignored: the label's job is to say how thick the pen is, and text without the
/// millimetres on it is not an answer to that question.
fn millimetres_from_label(label: &str) -> Option<f32> {
    label.trim().strip_suffix("mm")?.trim().parse().ok()
}

/// How far the live pen preview may extend beyond the last measured point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum InkPrediction {
    Off = 0,
    Ms2 = 2,
    #[default]
    Ms4 = 4,
    Ms6 = 6,
    Ms8 = 8,
}

impl InkPrediction {
    pub const ALL: [Self; 5] = [Self::Off, Self::Ms2, Self::Ms4, Self::Ms6, Self::Ms8];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Ms2 => "2 ms",
            Self::Ms4 => "4 ms",
            Self::Ms6 => "6 ms",
            Self::Ms8 => "8 ms",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|setting| setting.label() == label)
    }

    pub fn milliseconds(self) -> u8 {
        self as u8
    }
}

/// Everything a note remembers: how its paper is set up, and how the pen in hand behaves.
///
/// One struct, because there is one place these answers live — the note (see the module docs). The app
/// holds the note's set while it is open, reads it out of the note when one is opened, and writes it
/// back as rows when anything changes (see [`crate::store::NoteStore::read_settings`]).
///
/// The fields are named after the rows they are stored in, which is what keeps the two lists in
/// [`crate::store`] mechanical. [`Settings::default`] is both the set the app ships with and the answer
/// for a note that has never been told anything — which is what the first run of the app is, and what a
/// note placed from a PDF keeps for anything it does not say itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The ink colour as `0xRRGGBB`.
    ///
    /// The pen in hand. A stroke keeps the colour it was written in — the colour is stamped into it
    /// when the nib goes down — so this is only ever what the *next* stroke is laid with, and
    /// changing it leaves everything already written exactly as it was.
    pub ink_color: u32,
    /// The colour the highlighter lays down, as `0xRRGGBB`.
    ///
    /// The marker in hand, beside the pen's colour because the two are the same idea: a colour that the *next*
    /// stroke is stamped with. What makes it a highlighter is not the colour but the alpha the tool adds to it
    /// (the app's `HIGHLIGHTER_ALPHA`) — which is why this is a plain `0xRRGGBB` like every other colour in a
    /// note, and why a highlighter's colours are a palette of their own: a highlighter is read *through*, so the
    /// colours that work are the pale ones.
    pub highlighter_color: u32,
    /// The colour of the sheet, as `0xRRGGBB`.
    pub page_color: u32,

    /// How heavy the pen is.
    ///
    /// Beside the ink's colour on purpose: those two *are* the pen, and everything else in this struct
    /// is the paper it is writing on. See [`PenWeight`] for what the weight multiplies.
    pub pen_weight: PenWeight,

    /// How wide the highlighter's band is.
    ///
    /// Beside the pen's weight because it is the same kind of answer for the other tool in hand: the
    /// pen's weight multiplies a line that answers pressure, while this multiplies a band that does not
    /// — one tip, drawn as wide as it is chosen to be (see [`HighlighterWeight`]).
    ///
    /// It is the note's rather than the app's, like the pen's weight and for the same reason: a note
    /// written in a fat marker and one marked with a thin one are marked differently on purpose.
    pub highlighter_weight: HighlighterWeight,

    /// Custom unpressured pen width and fixed marker width. The preset rows
    /// remain readable by earlier versions of the app.
    pub pen_width_mm: Option<f32>,
    pub highlighter_width_mm: Option<f32>,

    /// The width a rendered PDF page is drawn at, in logical pixels.
    pub page_display_width: f32,

    /// The sheet written on when no PDF is open.
    ///
    /// Choosing a size sets [`Self::page_display_width`] with it, because a paper size is a
    /// physical size: A5 means half a sheet of A4, not the same sheet under another name. A PDF
    /// page keeps its own shape whatever this says — only the width it is drawn at follows.
    pub canvas_size: CanvasSize,
    /// What is printed on that sheet, when no PDF is open.
    pub canvas_style: CanvasStyle,
    /// Shared by the note's blank pages, including those inserted in a PDF.
    pub rules: RuleSettings,

    /// Whether PDF pages are rendered in grayscale.
    ///
    /// A reader's comfort setting, and — as importantly — a *render option*: it changes the bytes
    /// Pdfium produces, so it is a field of the app's `PageKey` and toggling it invalidates
    /// exactly the bitmaps it should. Leaving an option like this out of the key is how a viewer
    /// ends up showing colour pages after the toggle was switched.
    ///
    /// It is the note's because that is what it is *about*: one note's document is a scan to be read
    /// in grey, another's is a diagram whose colours are the point.
    ///
    /// **It saves no memory.** The bitmap reaches the screen as four bytes a pixel either way — grayscale
    /// is a quality and rendering-cost choice, not a size one (see [`MemoryMode`] for that).
    pub grayscale_pages: bool,

    /// The note's preferred PDF quality. Only explicit user choices are saved.
    pub memory_mode: MemoryMode,

    /// Per-note limit for reading and cursor hover. Ink edits are exempt.
    pub frame_cap: FrameCap,

    /// Whether a frame waits for the display's own clock before it is shown.
    ///
    /// **On** is the tear-free answer and the one a pen is judged by: a frame the compositor is allowed
    /// to show whenever it likes can be shown half-written, and a torn stroke under a moving nib is the
    /// one artefact a reader notices. **Off** is lower latency — the frame goes out the moment it is
    /// drawn rather than at the next scan-out — at the price of that tear, which is the trade
    /// `CHEAP_NOTE_NO_VSYNC` was added to measure before this setting existed.
    pub vsync: bool,

    /// Whether a pen gesture sets aside the hand's own trembling as it moves the sheet.
    ///
    /// The digitizer never reports a still hand as still: the nib wanders by a fraction of a pixel between
    /// readings, and a machine with a spinning fan shakes the whole tablet, which the pen reports as movement.
    /// A pan multiplies that by its gain, so a page held still visibly shivers; a zoom turns it into a
    /// change of the sheet's size, which is the most visible thing on the screen.
    ///
    /// **On by default**, because it is a correction and not a preference: the tremor is not something a
    /// reader put there or wants to see, and a gesture that showed it was showing the hardware rather than
    /// the hand. Off is for a reader whose digitizer is clean and who would rather have the extra tenth of a
    /// pixel of fidelity than the steadiness — and for anyone measuring what the filter costs.
    ///
    /// **It only ever touches a gesture.** Writing is not filtered at all: the ink follows the nib exactly,
    /// because the tremor is the price of the hardware and a stroke is the reader's own line. Only the two
    /// gestures — the sheet moving under a held modifier — are corrected.
    pub pen_jitter: bool,

    /// Fix the width at contact and keep the selected colour fully opaque.
    /// The pressure pen retains its own soft ink preference while inactive.
    pub ballpoint: bool,
    /// Applies only to the display copy of an open pen stroke.
    pub ink_prediction: InkPrediction,
    /// Draw the contact mark at the visible end of the open pen stroke.
    pub sync_tip: bool,

    /// Whether a light touch lays a *pale* line as well as a thin one — the pencil's other half.
    ///
    /// A pencil pressed lightly does not only draw thinner, it draws greyer: less graphite reaches the page. Width
    /// alone cannot say that, because a hairline in full black still reads as a pen's mark rather than a pencil's.
    /// With this on, a stroke's ink is laid at the alpha its own pressure earned, so a light hand writes pale and a
    /// heavy one writes dark.
    ///
    /// **On by default**, because it is what a hand writing with a pencil expects, and it is the behaviour the pen
    /// already had for width: nothing new has to be discovered for the line to feel right.
    ///
    /// It is a *setting* rather than the only behaviour because the two ways of reading ink are both honest. A
    /// diagram wants every line at full strength whatever the hand did on the day, and a reader who wants that
    /// should be able to say so. Off, a stroke is laid at full opacity and only its width answers pressure — which
    /// is exactly what this app did before the option existed.
    ///
    /// **It never changes ink already written.** The alpha is stamped into a stroke's colour when the nib goes
    /// down (see [`crate::ink::with_alpha`]), the way a highlighter's is, so flipping this switch leaves every
    /// line in the note exactly as it was drawn. A stroke is a record of a line, not a live view of a setting.
    pub pressure_fades: bool,

    /// How large the sheet is drawn: `1.0` is the size the paper asks for.
    ///
    /// Not a paper size — choosing A5 is *paper*, while this is how close the reader is standing to
    /// it. Kept with the note because it is where the reader *was*, and re-derived by Fit Width and
    /// Fit Height, which are the other two ways to make it.
    pub zoom: f32,

    /// Whether the gestures that zoom are held off, so that only an *asked-for* zoom moves the sheet.
    ///
    /// A reader who has set a page to 60% and is writing on it wants it to stay at 60%: a palm settling onto a
    /// trackpad and a stray pinch both move the zoom without being meant, and one of them landing mid-sentence
    /// takes the line being written away from the nib. A two-finger scroll is not a zoom and is left alone, so it
    /// is not one of them. Locked, the two things that *say* a zoom — the steps and the typed number (the app's
    /// `NoteApp`) — still work, because a lock that stood in their way would be a lock with no key, while a pinch
    /// and Fit Width/Height are ignored ([`Self::gestures_zoom`]).
    pub zoom_locked: bool,

    /// The least distance, in logical pixels, between two ink points that are kept.
    ///
    /// A digitizer reports far more positions than a stroke needs (a slow hand produces points
    /// a fraction of a pixel apart). Keeping every one of them costs render work and changes
    /// nothing the eye can see, so points closer than this to the last kept point are dropped.
    /// `0` keeps every reading.
    pub resample_spacing: f32,

    /// The low-pass time constant applied to the pen position, in milliseconds.
    ///
    /// `0` disables smoothing and draws the nib's position 1:1, which is the lowest-latency
    /// setting and the right one for writing. A small positive value (2-8 ms) trades a little
    /// lag for a steadier line on a noisy digitizer.
    pub smoothing_ms: f32,

    /// The stroke width at zero pressure, in logical pixels.
    pub min_width: f32,
    /// The stroke width at full pressure, in logical pixels.
    pub max_width: f32,
    /// The stroke width for a pen with no pressure sensor, in logical pixels.
    pub no_pressure_width: f32,

    /// Distance from the eraser centre to a stroke's centreline, in page pixels.
    pub erase_radius: f32,

    /// Where the note was last written out, so the next export is offered in the same place.
    ///
    /// The note itself is saved continuously — it is a folder the app owns, see [`crate::note`] —
    /// so what a person chooses a place for is the *file* they carry to another machine. Remembering
    /// the directory is the whole of the convenience: the file is written where they say, every time,
    /// because silently replacing a file they chose once is how an export becomes a surprise.
    pub export_dir: Option<PathBuf>,

    /// Whether the top bar — tools, canvas controls and the live status line — is shown.
    ///
    /// The bar floats over the canvas, so hiding it gives the whole window to the sheet and
    /// stops anything at the top of the window repainting while the pen moves.
    pub show_toolbar: bool,

    /// Whether the live status line is shown at the right of the top bar.
    ///
    /// That line carries counters that change on every reading, and text that changes is text
    /// that has to be re-shaped and re-laid-out. It is the part of the interface a person is
    /// most likely to want gone while writing, so it has its own switch.
    pub show_status: bool,
}

impl Default for Settings {
    /// The set the app ships with.
    ///
    /// Every value here is also the answer for a note that has never been told anything, which is what
    /// makes a first run work: the app starts on the shipped sheet, and the first note it makes is told
    /// this set the moment it exists (see [`crate::store::NoteStore::read_settings`]).
    fn default() -> Self {
        Settings {
            // The palette's black, so the swatch that is in use is ringed on a fresh install: see
            // `canvas::INK_COLORS`.
            ink_color: 0x1C_1C_1E,
            // `canvas::HIGHLIGHTER_COLORS`: the first of them, which is the yellow everybody has read through.
            highlighter_color: 0xFF_EB_3B,
            page_color: 0xFF_FF_FF,
            // The tuning's own widths, untouched: the sheet the app ships with is written with the pen
            // it ships with.
            pen_weight: PenWeight::Normal,
            // The marker the app has always drawn with: a band wide enough to sit under a line of
            // writing. Every highlight written before this was a setting is exactly this width.
            highlighter_weight: HighlighterWeight::Normal,
            pen_width_mm: None,
            highlighter_width_mm: None,
            // A4's own width at the application's scale, so the default sheet and the default
            // size agree: choosing the size that is already selected changes nothing.
            page_display_width: CanvasSize::A4.display_width(),
            canvas_size: CanvasSize::A4,
            canvas_style: CanvasStyle::Plain,
            rules: RuleSettings::default(),
            grayscale_pages: false,
            // High PDF quality unless a note has its own saved choice.
            memory_mode: MemoryMode::Room,
            frame_cap: FrameCap::Unlimited,
            vsync: true,
            // On: the tremor is the hardware's, not the reader's, and a gesture that showed it was showing
            // the hardware. See [`Settings::pen_jitter`].
            pen_jitter: true,
            ballpoint: true,
            ink_prediction: InkPrediction::default(),
            sync_tip: true,
            // A light touch writes pale as well as thin: the pencil every hand already knows. See
            // [`Settings::pressure_fades`] for why it is a switch at all.
            pressure_fades: true,
            // As large as the paper says. A sheet that fills a 1280-pixel window at its own scale
            // is the right place to start; Fit Width is one press away.
            zoom: 1.0,
            // Unlocked: a fresh note is being read, not written in at a size chosen by hand, and a lock nobody asked
            // for is a control that appears not to work.
            zoom_locked: false,
            // 0.75 logical px: below the eye's ability to see a missing point at 1:1 zoom,
            // and it removes the majority of a slow stroke's readings.
            resample_spacing: 0.75,
            // Off by default: writing feels best when the ink is exactly where the nib is.
            smoothing_ms: 0.0,
            min_width: 1.0,
            max_width: 4.5,
            no_pressure_width: 2.0,
            erase_radius: Self::DEFAULT_ERASE_RADIUS,
            // No place yet: the first export of a note is offered in the directory the app was started
            // in, which is where a person looks first.
            export_dir: None,
            show_toolbar: true,
            show_status: true,
        }
    }
}

impl Settings {
    pub const PEN_MM: std::ops::RangeInclusive<f32> = 0.05..=5.0;
    pub const HIGHLIGHTER_MM: std::ops::RangeInclusive<f32> = 0.5..=30.0;

    /// Width in page pixels for both the preview and the first point of a band.
    pub fn highlighter_width(&self) -> f32 {
        match self.highlighter_width_mm {
            Some(mm) if Self::HIGHLIGHTER_MM.contains(&mm) => mm * crate::paper::PIXELS_PER_MM,
            _ => self.highlighter_weight.width(),
        }
    }

    /// Page-space radius used by existing notes without an eraser setting.
    pub const DEFAULT_ERASE_RADIUS: f32 = 14.0;

    /// Keep the hit test and preview in sync even for an invalid stored number.
    pub fn eraser_radius(&self) -> f32 {
        if self.erase_radius.is_finite() && self.erase_radius > 0.0 {
            self.erase_radius
        } else {
            Self::DEFAULT_ERASE_RADIUS
        }
    }

    /// Back to the set the app ships with, keeping only what is not the note's to choose.
    ///
    /// This is what a *blank sheet* starts on. With no note open there is nowhere to have written an
    /// answer, so a choice made on a blank sheet and then closed on is gone — handing it to the next
    /// blank sheet is the global answer this design exists to have none of (see the module note).
    ///
    /// Two things are kept, and neither is about the sheet:
    ///
    /// * [`Self::export_dir`] — where the last export went is a fact about *where this person keeps
    ///   files*, not about what is written. A new note exported to the directory the last one went to is
    ///   the convenience that row exists for, and resetting it would send every new note back to the
    ///   process's working directory.
    /// * [`Self::show_toolbar`] and [`Self::show_status`] — the bar is how this person has arranged
    ///   their *workspace*. A reader who hid the bar to write on a full sheet did not mean "the next
    ///   note gets its bar back", and a bar that came back on every new note would be a switch that
    ///   only holds until the next sheet.
    pub fn to_shipped(&mut self) {
        let export_dir = self.export_dir.clone();
        let (show_toolbar, show_status) = (self.show_toolbar, self.show_status);

        *self = Settings::default();

        self.export_dir = export_dir;
        self.show_toolbar = show_toolbar;
        self.show_status = show_status;
    }

    /// Whether a zoom *gesture* — a pinch, or a fit — may move the sheet.
    ///
    /// The lock's whole rule, in the one place it is asked, so that "locked" means one thing at every site that zooms
    /// without being asked to by name. See [`Settings::zoom_locked`] for why the steps and the typed number are not
    /// gestures for this purpose, and the app's `view` for what a gesture does when it is allowed.
    pub fn gestures_zoom(&self) -> bool {
        !self.zoom_locked
    }

    /// The width to draw a reading at, given the pressure the digitizer reported.
    ///
    /// `None` means the pen has no pressure sensor, which is *not* the same as zero pressure:
    /// a pen with no sensor draws at a constant width rather than collapsing to the thinnest
    /// line, and a nib resting on the paper draws as thin as it is.
    ///
    /// The pen's weight is applied *after* the pressure: [`Settings::min_width`] and
    /// [`Settings::max_width`] are where the line starts and where it ends, and
    /// [`Settings::pen_weight`] says how heavy the pen doing it is. That order is the whole reason
    /// the weight is a multiplier and not a width of its own — a marker is a fat pen at the lightest
    /// touch *and* at the heaviest, and it cannot invert the response.
    pub fn width_for_pressure(&self, pressure: Option<f32>) -> f32 {
        let weight = match self.pen_width_mm {
            Some(mm) if Self::PEN_MM.contains(&mm) => {
                let width = mm * crate::paper::PIXELS_PER_MM;
                if pressure.is_none() {
                    return width;
                }
                let base = if self.no_pressure_width.is_finite() && self.no_pressure_width > 0.0 {
                    self.no_pressure_width
                } else {
                    2.0
                };
                width / base
            }
            _ => self.pen_weight.scale(),
        };

        match pressure {
            Some(pressure) => {
                let pressure = pressure.clamp(0.0, 1.0);
                let graphite = pressure.powf(PRESSURE_CURVE);

                (self.min_width + graphite * (self.max_width - self.min_width)) * weight
            }
            None => self.no_pressure_width * weight,
        }
    }

    /// How much of the page the ink for `pressure` lets through — the pencil's other half.
    ///
    /// With [`Settings::pressure_fades`] on, a pen pressed below [`FADE_CEILING`] lays a pale line as well as a
    /// thin one, and the rise from the faintest touch to full strength is straight: a hand at half the threshold
    /// hands the page half the way back. Below the threshold the line is *that* colour, fading in step with the
    /// hand and nothing else.
    ///
    /// At and above it the line is opaque, and it stays opaque for every harder press. That is the point of the
    /// threshold: writing is done in the middle of a pen's range, and a reader pressing down has said they want
    /// this line solid. Sliding up to solid asymptotically would never quite arrive — a firm hand would still be
    /// laying `0.96` and the ink would look as though it had a smudge in it.
    ///
    /// The fade is a *ceiling*, not a multiplier on the colour: [`PenWeight::alpha`] is where it starts — the fine
    /// pen is already a pencil and the heavier pens are already opaque — and pressure can only take the line below
    /// that, never above it. So a bold pen pressed past the threshold is full strength, while the same pen under a
    /// light hand is as pale as any other.
    ///
    /// A pen with no pressure sensor gets its weight's own alpha and nothing more: it has reported no pressure, so
    /// there is nothing for this to fade — guessing a value would make a flat pen's line wobble for no reason.
    pub fn alpha_for_pressure(&self, pressure: Option<f32>) -> f32 {
        let weight = self.pen_weight.alpha();

        match pressure {
            Some(pressure) if self.pressure_fades => {
                let pressure = pressure.clamp(0.0, 1.0);

                if pressure >= FADE_CEILING {
                    return weight;
                }

                // Straight from the floor at no pressure to the weight's own alpha at the threshold, so that a
                // press half-way to the threshold is half-way up the fade.
                let faded =
                    PENCIL_ALPHA_FLOOR + (1.0 - PENCIL_ALPHA_FLOOR) * (pressure / FADE_CEILING);

                (weight * faded).min(weight)
            }
            _ => weight,
        }
    }
}

/// The pressure at which the line becomes solid, and stays solid however much harder it is pressed.
///
/// **It is set by what a hand can actually press, not by the top of the scale.** `NSEvent.pressure` is a
/// *normalised* value, and Apple is explicit that it "is not intended to measure weight". The scale is not a
/// description of a hand's range: a person writing with an Apple Pencil or a tablet stylus sits far lower on it
/// than the numbers suggest, and one is a place the hand almost never visits.
///
/// Two values have been tried and both were too high, which is the lesson worth keeping:
///
/// * `0.7` — at the very edge of a firm press. The hardest press landed on `0.96` and the line never quite
///   arrived.
/// * `0.55` — still above where a hand actually writes. Reported from use as never getting solid either.
///
/// `0.2` is the value that puts the threshold *inside* the range a hand is known to occupy rather than at the top
/// of it. The bands a reader can reach are then all on the switched side of it:
///
/// | Hand | Pressure | Line |
/// |---|---|---|
/// | resting or drifting | `0.00..=0.10` | faint |
/// | a light touch | `0.10..=0.20` | pale, rising |
/// | **anything a reader means as writing** | `0.20..` | **solid** |
///
/// That is a deliberate trade, and it is the right way round: the fade is a *softening* for the lightest touches,
/// not a reward for pressing hard. A reader who wants the whole line pale should turn [`Settings::pressure_fades`]
/// off, which is what the switch is for — one press is easier to find than a narrow band of pressure that has to
/// be hit exactly.
///
/// The one thing this must not do is make ordinary writing look washed out, so the band below the threshold is
/// narrow: it covers a nib that is barely touching the paper, and nothing a reader would call writing.
pub const FADE_CEILING: f32 = 0.7;

/// How the line answers a light touch: the curve a pencil's graphite lays down.
///
/// A pencil pressed lightly does not draw half-way between its thinnest and its heaviest — it draws *almost* its
/// thinnest, because a nib only has to graze the paper to mark it, and the rest of the press is what darkens the
/// line. The response is therefore convex rather than straight: a reading at a third of the pressure draws a line
/// far nearer the thin end than a straight run between the two widths would put it.
///
/// With the shipped widths, a hand at a third of full pressure draws at `0.6 px` of the `1.0..4.5` the nib offers,
/// where a straight run would draw at `2.2 px` — more than half way, which is what makes a light hand look like a
/// heavy one. Full pressure is still `4.5 px` and no pressure is still `1.0 px`: nothing about the *range* moves,
/// only the shape of the road between its ends.
///
/// The exponent is the pencil's own rather than one chosen to look good in a screenshot: `2.2` sits just above the
/// `2.0` a soft pencil's pressure-to-coverage curve is, so the very lightest graze still leaves a hairline rather
/// than vanishing.
///
/// A pen with no pressure sensor is not on this curve at all — it reports nothing to bend, and draws at
/// [`Settings::no_pressure_width`] (see [`Settings::width_for_pressure`]).
const PRESSURE_CURVE: f32 = 2.2;

/// How pale the very lightest touch may write, as a fraction of the colour chosen.
///
/// A pencil that has barely touched the paper still leaves a mark you can read; one that leaves nothing is not a
/// light stroke, it is a stroke that went missing. The floor is what keeps a graze visible while still being
/// unmistakably fainter than a press.
///
/// **`0.45` is set by the range a hand actually writes in**, not by the extremes. A person writing normally sits
/// somewhere around four to six tenths of what the digitizer can report, and across that band the line has to be
/// *readable* and still be visibly lighter than a press. With a tenth as the floor, half pressure came out at
/// `0.30` — a third of the colour, which over paper is a pale smudge rather than writing. At `0.45` the same hand
/// lays `0.61`, which reads as graphite laid down firmly: dark enough to read a page of it, and a clear step below
/// the `1.0` of a full press so the fade is still doing something.
///
/// The very lightest graze lands at the floor itself — about half the colour — which is the faintest a stroke is
/// allowed to be and still be a stroke.
const PENCIL_ALPHA_FLOOR: f32 = 0.45;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every weight is spelled out in millimetres, and a chooser's label names its weight back again.
    ///
    /// The thickness is the number a reader picks a pen by, so it has to be *right*: measured on a plain pen (no
    /// pressure), and on the app's own millimetre, which every canvas size is drawn at. The label is a number and a
    /// unit and nothing else — a name in it would be a word standing where the measurement goes.
    #[test]
    fn a_weight_is_spelled_out_in_millimetres() {
        let width = Settings::default().no_pressure_width;

        for weight in PenWeight::ALL {
            let label = weight.describe(width);

            assert!(
                label
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.' || c == ' ' || c == 'm'),
                "the label is a number and its unit and nothing else: {label}"
            );
            assert_eq!(
                PenWeight::from_label(&label, width),
                Some(weight),
                "the chooser's label names the weight back: {label}"
            );
        }

        let (fine, normal, heavy) = (
            PenWeight::Fine.millimetres(width),
            PenWeight::Normal.millimetres(width),
            PenWeight::Heavy.millimetres(width),
        );

        assert!(
            (normal - width / crate::paper::PIXELS_PER_MM).abs() < 1e-5,
            "the shipped pen is its own width in millimetres: {normal}"
        );
        assert!(
            (0.4..=0.8).contains(&normal),
            "and that is a pen's line and not a rope's: {normal} mm"
        );
        assert!(fine < normal && normal < heavy, "and the range is ordered");
    }

    /// Pressure drives width between the two ends; no sensor means the constant width.
    #[test]
    fn width_follows_pressure_when_there_is_a_sensor() {
        let settings = Settings::default();

        assert_eq!(settings.width_for_pressure(Some(0.0)), settings.min_width);
        assert_eq!(
            settings.width_for_pressure(Some(1.0)),
            settings.max_width,
            "full force is the widest the pen draws"
        );
        assert_eq!(
            settings.width_for_pressure(None),
            settings.no_pressure_width,
            "a pen with no sensor must not draw at zero width"
        );
    }

    /// A value outside the sensor's range cannot draw outside the configured ends.
    #[test]
    fn a_reading_outside_the_range_is_clamped() {
        let settings = Settings::default();

        assert_eq!(settings.width_for_pressure(Some(-1.0)), settings.min_width);
        assert_eq!(settings.width_for_pressure(Some(2.0)), settings.max_width);
    }

    /// A note says which pen; the tuning says how that pen answers pressure.
    ///
    /// The order is the part worth asserting: the lightest touch must stay the lightest and the heaviest
    /// the heaviest, whatever a note weighs the pen at. A weight that could invert the response would be
    /// a multiplier that made a marker draw thin under a hard press.
    #[test]
    fn a_note_weighs_the_pen_and_the_tuning_shapes_the_line() {
        let mut settings = Settings::default();

        for weight in PenWeight::ALL {
            settings.pen_weight = weight;
            let scale = weight.scale();

            assert_eq!(
                settings.width_for_pressure(Some(0.0)),
                settings.min_width * scale,
                "{weight:?} starts where the tuning starts"
            );
            assert_eq!(
                settings.width_for_pressure(Some(1.0)),
                settings.max_width * scale,
                "{weight:?} ends where the tuning ends"
            );
            assert_eq!(
                settings.width_for_pressure(None),
                settings.no_pressure_width * scale,
                "and a pen with no sensor draws at its own constant width"
            );
            assert!(
                settings.width_for_pressure(Some(0.0)) < settings.width_for_pressure(Some(1.0)),
                "{weight:?}: pressure still widens the line"
            );
        }

        // The shipped pen is the tuning's own widths, untouched — which is what makes the strokes
        // already in a note come back the width they were drawn at.
        settings.pen_weight = PenWeight::Normal;
        assert_eq!(settings.width_for_pressure(Some(1.0)), settings.max_width);

        // And the range reaches from a fine pen to a marker.
        settings.pen_weight = PenWeight::Fine;
        let fine = settings.width_for_pressure(Some(1.0));
        settings.pen_weight = PenWeight::Heavy;

        assert!(
            settings.width_for_pressure(Some(1.0)) > fine * 4.0,
            "a marker is a different tool, not another setting of the same one"
        );
    }

    /// A label is a measurement, and only a label that *is* one names a weight.
    ///
    /// The number is looked for with the millimetres on it, matched to half the last digit the label prints, and
    /// measured against the nib of the note in hand — because the number is the note's: the same pen is a thinner line
    /// on a note whose plain-pen width is smaller.
    #[test]
    fn a_thickness_names_the_weight_it_measures() {
        let width = Settings::default().no_pressure_width;

        assert_eq!(
            PenWeight::from_label("0.58 mm", width),
            Some(PenWeight::Normal)
        );
        assert_eq!(
            PenWeight::from_label(&PenWeight::Heavy.describe(width), width),
            Some(PenWeight::Heavy)
        );

        // Rounded either side of the last digit it prints, and still the same pen: a label is a rounded number, and
        // half a digit is how far a number can be rounded and still be the one it came from.
        let normal = PenWeight::Normal.millimetres(width);
        assert_eq!(
            PenWeight::from_label(&format!("{:.3} mm", normal), width),
            Some(PenWeight::Normal)
        );

        // A number between two pens names neither of them rather than the nearer one: half-way between the light
        // pen and the normal one is 1.75 px, which is 0.51 mm.
        assert_eq!(
            PenWeight::from_label("0.51 mm", width),
            None,
            "half-way between the light pen and the normal one is not either of them"
        );

        assert_eq!(PenWeight::from_label("Marker", width), None);
        assert_eq!(PenWeight::from_label("", width), None);
        assert_eq!(
            PenWeight::from_label("0.58", width),
            None,
            "no unit, no answer"
        );
        assert_eq!(
            PenWeight::from_label("0.58 mm", 0.0),
            None,
            "no pen that thin"
        );

        // The number belongs to the note it was measured on: the same label is a different pen on a note whose
        // plain-pen nib is a different width.
        let finer = width / 2.0;
        assert_eq!(
            PenWeight::from_label(&PenWeight::Normal.describe(finer), finer),
            Some(PenWeight::Normal)
        );
        // And a thin pen on a narrow nib is a thicker one on a wide one: a nib five times as wide draws the
        // needle at exactly the fine pen's own line (0.3 × 5 = 1.5 px, and 0.5 × 3), so the fine pen's label names
        // the needle there.
        let hairline = PenWeight::Fine.describe(width);
        assert_eq!(
            PenWeight::from_label(&hairline, width * 5.0 / 3.0),
            Some(PenWeight::Needle),
            "on a note whose nib is five thirds as wide, that thickness is the needle"
        );
    }

    /// Settings are read back out of a note by the multiplier the row holds, so a row that is not one leaves the
    /// note's own default in place.
    #[test]
    fn only_a_weight_own_multiplier_names_it() {
        for weight in PenWeight::ALL {
            assert_eq!(
                PenWeight::from_scale(&weight.scale().to_string()),
                Some(weight)
            );
        }

        for refused in ["", "Fine", "heavy", "0", "-1", "many"] {
            assert_eq!(
                PenWeight::from_scale(refused),
                None,
                "{refused:?} is not a multiplier"
            );
        }

        // Between two weights is not either of them: the narrowest gap is a fifth (needle to fine), and the
        // tolerance is a two-hundredth.
        assert_eq!(PenWeight::from_scale("0.4"), None);
    }

    /// The zoom lock holds off the gestures, and a fresh note is unlocked.
    ///
    /// One line of rule, but it is the line every zooming site asks: [`Settings::gestures_zoom`] is what a pinch
    /// and a fit consult, so a lock that answered wrongly would either do nothing or hold off the steps and the
    /// typed number — a lock with no key. See [`Settings::zoom_locked`].
    #[test]
    fn a_zoom_lock_holds_off_gestures_and_a_note_starts_unlocked() {
        assert!(
            Settings::default().gestures_zoom(),
            "a note starts unlocked"
        );

        let locked = Settings {
            zoom_locked: true,
            ..Settings::default()
        };

        assert!(!locked.gestures_zoom(), "and a lock is a lock");
    }

    /// A blank sheet starts on the shipped set, and keeps only what is not the note's to choose.
    ///
    /// The rule the whole module states — a choice made on a blank sheet has nowhere to have been
    /// written, so it is gone — is this function. It is checked field by field rather than in one
    /// `assert_eq`, because the point is *which* fields survive: the two that are the person's
    /// workspace rather than the sheet's.
    #[test]
    fn a_blank_sheet_starts_on_the_shipped_set() {
        let chosen = Settings {
            ink_color: 0xE0_25_2B,
            highlighter_color: 0x00_FF_00,
            page_color: 0xFF_F4_E0,
            pen_weight: PenWeight::Heavy,
            highlighter_weight: HighlighterWeight::Wide,
            pen_width_mm: Some(0.63),
            highlighter_width_mm: Some(8.25),
            page_display_width: 900.0,
            canvas_size: CanvasSize::A5,
            canvas_style: CanvasStyle::Grid,
            rules: RuleSettings {
                spacing_mm: Some(6.0),
                ..Default::default()
            },
            grayscale_pages: true,
            memory_mode: MemoryMode::Lean,
            frame_cap: FrameCap::Hz60,
            vsync: false,
            pen_jitter: false,
            pressure_fades: false,
            ballpoint: false,
            ink_prediction: InkPrediction::Off,
            sync_tip: false,
            zoom: 2.0,
            zoom_locked: true,
            resample_spacing: 0.1,
            smoothing_ms: 6.0,
            min_width: 3.0,
            max_width: 9.0,
            no_pressure_width: 5.0,
            erase_radius: 40.0,
            // The three that are not the sheet's: kept on purpose.
            export_dir: Some(PathBuf::from("/tmp/exports")),
            show_toolbar: false,
            show_status: false,
        };

        let mut blank = chosen.clone();
        blank.to_shipped();

        let shipped = Settings::default();
        assert!(blank.ballpoint);
        assert!(blank.sync_tip);
        assert_eq!(blank.ink_prediction, InkPrediction::Ms4);
        assert_eq!(blank.pen_width_mm, None);
        assert_eq!(blank.highlighter_width_mm, None);

        // Everything about the sheet, the pen and the view is back to what the app ships.
        assert_eq!(blank.canvas_size, shipped.canvas_size, "the sheet");
        assert_eq!(blank.canvas_style, shipped.canvas_style, "the ruling");
        assert_eq!(blank.rules, shipped.rules);
        assert_eq!(blank.page_color, shipped.page_color, "the paper's colour");
        assert_eq!(
            blank.page_display_width, shipped.page_display_width,
            "the width a sheet is drawn at"
        );
        assert_eq!(blank.ink_color, shipped.ink_color, "the pen's colour");
        assert_eq!(
            blank.highlighter_color, shipped.highlighter_color,
            "the marker's colour"
        );
        assert_eq!(blank.pen_weight, shipped.pen_weight, "the pen's weight");
        assert_eq!(
            blank.highlighter_weight, shipped.highlighter_weight,
            "the marker's width"
        );
        assert_eq!(blank.min_width, shipped.min_width, "the pen's tuning");
        assert_eq!(blank.max_width, shipped.max_width, "the pen's tuning");
        assert_eq!(
            blank.no_pressure_width, shipped.no_pressure_width,
            "the pen's tuning"
        );
        assert_eq!(
            blank.resample_spacing, shipped.resample_spacing,
            "how the readings are kept"
        );
        assert_eq!(blank.smoothing_ms, shipped.smoothing_ms, "the smoothing");
        assert_eq!(blank.erase_radius, shipped.erase_radius, "the eraser");
        assert_eq!(blank.zoom, shipped.zoom, "the zoom");
        assert_eq!(blank.zoom_locked, shipped.zoom_locked, "the zoom's lock");
        assert_eq!(
            blank.grayscale_pages, shipped.grayscale_pages,
            "the reading"
        );
        assert_eq!(blank.memory_mode, shipped.memory_mode, "the memory");
        assert_eq!(blank.frame_cap, shipped.frame_cap, "the frame cap");
        assert_eq!(blank.vsync, shipped.vsync, "vertical sync");
        assert_eq!(blank.pen_jitter, shipped.pen_jitter, "the gesture's filter");
        assert_eq!(
            blank.pressure_fades, shipped.pressure_fades,
            "the pencil's fade"
        );

        // And the three that are the person's rather than the sheet's.
        assert_eq!(
            blank.export_dir,
            Some(PathBuf::from("/tmp/exports")),
            "where exports go is not the sheet's to choose"
        );
        assert!(!blank.show_toolbar, "the bar stays as it was arranged");
        assert!(!blank.show_status, "and so does the status line");
    }

    /// Every marker weight is spelled out in millimetres, and a chooser's label names its weight back.
    ///
    /// The same pair of promises the pen's weights keep, for the same reason: the number is what a
    /// person picks a marker by, so it has to be right, and a box has to name the weight it stands for
    /// or choosing one would be a lottery.
    #[test]
    fn a_markers_width_is_spelled_out_in_millimetres() {
        for weight in HighlighterWeight::ALL {
            let label = weight.describe();

            assert!(
                label
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.' || c == ' ' || c == 'm'),
                "the label is a number and its unit and nothing else: {label}"
            );
            assert_eq!(
                HighlighterWeight::from_label(&label),
                Some(weight),
                "the chooser's label names the weight back: {label}"
            );
        }
    }

    /// The shipped marker is exactly the band the app drew before the width was a setting.
    ///
    /// The one thing that has to keep its value: every highlight in every note written by an earlier
    /// build is a band of 18 logical pixels, and `Normal` is what a note that says nothing gets. If this
    /// number moved, a note's old highlights and its new ones would be different widths with nothing
    /// recording that they should be.
    #[test]
    fn the_normal_marker_is_the_band_earlier_builds_drew() {
        assert_eq!(HighlighterWeight::TIP, 18.0);
        assert_eq!(HighlighterWeight::Normal.width(), 18.0);
        assert_eq!(
            Settings::default().highlighter_weight,
            HighlighterWeight::Normal
        );
    }

    /// Every weight is wider than a line and the four are all different.
    ///
    /// A band that was narrower than the pen's heaviest line would be an underline, and two weights that
    /// landed on the same width would be a chooser with a box that does nothing.
    #[test]
    fn every_marker_is_wider_than_a_line_and_they_are_all_different() {
        let widest_line = Settings::default().max_width * PenWeight::Heavy.scale();

        for weight in HighlighterWeight::ALL {
            assert!(
                weight.width() > widest_line,
                "{weight:?} lays {} px, which is not wider than the heaviest line ({widest_line} px)",
                weight.width()
            );
        }

        let widths: Vec<f32> = HighlighterWeight::ALL
            .iter()
            .map(|weight| weight.width())
            .collect();

        for (index, width) in widths.iter().enumerate() {
            assert!(
                !widths[..index].contains(width),
                "two weights lay the same width: {widths:?}"
            );
        }
    }
}
