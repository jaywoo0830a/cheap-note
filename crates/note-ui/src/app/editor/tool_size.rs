//! One size menu for the active tool. Manual values stay on the trigger
//! without becoming extra rows in the four-item menu.

use super::{control_label, NoteApp, Panel, SizeControl};
use crate::settings::{HighlighterWeight, PenWeight, Settings};
use gpui_kit::{
    assets::IconName,
    base::h_flex,
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        select::{Select, SelectState},
        IndexPath, Sizable as _,
    },
    *,
};
use note_format::paper::PIXELS_PER_MM;

const PENS: [PenWeight; 4] = [
    PenWeight::Needle,
    PenWeight::Fine,
    PenWeight::Normal,
    PenWeight::Bold,
];
const ERASERS: [f32; 4] = [4., 8.2, 12., 20.];

impl SizeControl {
    fn presets(self, s: &Settings) -> [String; 4] {
        match self {
            Self::Pen => PENS.map(|w| w.describe(s.no_pressure_width)),
            Self::Marker => HighlighterWeight::ALL.map(|w| w.describe()),
            Self::Eraser => ERASERS.map(|mm| format!("{mm:.1} mm")),
        }
    }

    fn current_mm(self, s: &Settings) -> f32 {
        match self {
            Self::Pen => s.width_for_pressure(None) / PIXELS_PER_MM,
            Self::Marker => s.highlighter_width() / PIXELS_PER_MM,
            Self::Eraser => 2. * s.eraser_radius() / PIXELS_PER_MM,
        }
    }

    fn number(self, s: &Settings) -> String {
        let mm = self.current_mm(s);
        if self == Self::Pen || (self == Self::Marker && s.highlighter_width_mm.is_some()) {
            format!("{mm:.2}")
        } else {
            format!("{mm:.1}")
        }
    }

    fn select(self, s: &mut Settings, index: usize) {
        match self {
            Self::Pen => {
                s.pen_weight = PENS[index];
                s.pen_width_mm = None;
            }
            Self::Marker => {
                s.highlighter_weight = HighlighterWeight::ALL[index];
                s.highlighter_width_mm = None;
            }
            Self::Eraser => {
                // The original 14 px radius is displayed as a rounded 8.2 mm.
                s.erase_radius = if ERASERS[index] == 8.2 {
                    Settings::DEFAULT_ERASE_RADIUS
                } else {
                    ERASERS[index] * PIXELS_PER_MM * 0.5
                };
            }
        }
    }

    fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::Pen => Settings::PEN_MM,
            Self::Marker => Settings::HIGHLIGHTER_MM,
            Self::Eraser => 1.0..=30.0,
        }
    }

    fn parse(self, text: &str) -> Option<f32> {
        let text = text.trim();
        let mm = text
            .strip_suffix("mm")
            .unwrap_or(text)
            .trim()
            .replace(',', ".")
            .parse::<f32>()
            .ok()?;
        let precision = if self == Self::Eraser { 10. } else { 100. };
        self.range()
            .contains(&mm)
            .then(|| (mm * precision).round() / precision)
    }

    fn set_custom(self, s: &mut Settings, mm: f32) {
        // Retain a compatible preset for older readers and the fine pen's opacity.
        match self {
            Self::Pen => {
                let distance = |p: &PenWeight| (p.millimetres(s.no_pressure_width) - mm).abs();
                s.pen_weight = PenWeight::ALL
                    .into_iter()
                    .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                    .unwrap();
                s.pen_width_mm = Some(mm);
            }
            Self::Marker => {
                let distance = |w: &HighlighterWeight| (w.width() - mm * PIXELS_PER_MM).abs();
                s.highlighter_weight = HighlighterWeight::ALL
                    .into_iter()
                    .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                    .unwrap();
                s.highlighter_width_mm = Some(mm);
            }
            Self::Eraser => s.erase_radius = mm * PIXELS_PER_MM * 0.5,
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Pen => "Pen weight",
            Self::Marker => "Highlighter width",
            Self::Eraser => "Eraser diameter",
        }
    }
}

pub(in crate::app) struct SizePicker {
    select: Entity<SelectState<Vec<String>>>,
    input: Entity<InputState>,
    shown: Option<(SizeControl, f32, f32, bool)>,
    editing: Option<SizeControl>,
    current: String,
}

impl SizePicker {
    pub(in crate::app) fn new(window: &mut Window, cx: &mut Context<NoteApp>) -> Self {
        let select = crate::app::choice_of(Vec::new(), None, window, cx);
        NoteApp::bind_chooser(
            &select,
            |app, label| {
                let control = SizeControl::of(app.ink.mode())?;
                let index = control
                    .presets(&app.settings)
                    .iter()
                    .position(|item| item == label)?;
                Some((control, index))
            },
            |app, (control, index), cx| {
                control.select(&mut app.settings, index);
                app.publish_cursor();
                app.finish_setting(cx);
            },
            cx,
        );
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &input,
            window,
            |app, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => app.commit_tool_size(window, cx),
                InputEvent::Blur if app.tool_size.is_editing() => {
                    app.tool_size.cancel();
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        Self {
            select,
            input,
            shown: None,
            editing: None,
            current: String::new(),
        }
    }

    pub(in crate::app) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub(in crate::app) fn cancel(&mut self) {
        self.editing = None;
    }
}

impl NoteApp {
    pub(in crate::app) fn sync_tool_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let control = SizeControl::of(self.ink.mode());
        let picker = &mut self.tool_size;
        if picker.editing != control || self.panel != Panel::Ink || !self.settings.show_toolbar {
            picker.cancel();
        }
        let Some(control) = control else { return };
        let key = (
            control,
            control.current_mm(&self.settings),
            self.settings.no_pressure_width,
            self.settings.highlighter_width_mm.is_some(),
        );
        if picker.shown == Some(key) {
            return;
        }
        let items = control.presets(&self.settings);
        picker.current = format!("{} mm", control.number(&self.settings));
        let index = items
            .iter()
            .position(|item| item == &picker.current)
            .map(IndexPath::new);
        picker.select.update(cx, |select, cx| {
            select.set_items(items.into(), window, cx);
            select.set_selected_index(index, window, cx);
        });
        picker.shown = Some(key);
    }

    fn start_tool_size(
        &mut self,
        control: SizeControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tool_size.editing = Some(control);
        let text = control.number(&self.settings);
        self.tool_size.input.update(cx, |field, cx| {
            field.set_value(text, window, cx);
            field.select_all(window, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    pub(in crate::app) fn cancel_tool_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tool_size.cancel();
        self.sheet_focus.focus(window, cx);
        cx.notify();
    }

    fn commit_tool_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(control) = self.tool_size.editing else {
            return;
        };
        let value = self.tool_size.input.read(cx).value();
        let Some(mm) = control.parse(&value) else {
            let range = control.range();
            self.report(format!(
                "{} must be {}–{} mm",
                control.description(),
                range.start(),
                range.end()
            ));
            self.tool_size
                .input
                .update(cx, |field, cx| field.select_all(window, cx));
            cx.notify();
            return;
        };
        // Confirming an unchanged, rounded label must not alter the original size.
        if control.number(&self.settings).parse::<f32>().ok() != Some(mm) {
            control.set_custom(&mut self.settings, mm);
            self.publish_cursor();
            self.finish_setting(cx);
        }
        self.cancel_tool_size(window, cx);
    }

    pub(super) fn tool_size_control(&self, control: SizeControl, cx: &mut Context<Self>) -> Div {
        let editing = self.tool_size.editing == Some(control);
        let field = if editing {
            div()
                .capture_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        app.cancel_tool_size(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(&self.tool_size.input).small().suffix("mm"))
                .into_any_element()
        } else {
            Select::new(&self.tool_size.select)
                .id("chooser-tool-size")
                .accessibility_label(control.description())
                .placeholder(self.tool_size.current.clone())
                .small()
                .into_any_element()
        };
        let (icon, label) = if editing {
            (IconName::Check, "Apply size (Enter)")
        } else {
            (IconName::PencilLine, "Enter a custom size in mm")
        };
        let button = Button::new("custom-tool-size")
            .icon(icon)
            .ghost()
            .size_8()
            .px_0()
            .flex_none()
            .accessibility_label(label)
            .tooltip(label)
            .on_click(cx.listener(move |app, _, window, cx| {
                if editing {
                    app.commit_tool_size(window, cx);
                } else {
                    app.start_tool_size(control, window, cx);
                }
            }));
        h_flex()
            .items_center()
            .flex_none()
            .gap_1()
            .child(control_label(control.label(), cx))
            .child(div().ml_1().w(rems(8.)).child(field))
            .child(button)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Settings,
        SizeControl::{Eraser, Marker, Pen},
        PIXELS_PER_MM,
    };

    #[test]
    fn a_custom_size_never_adds_an_option_or_changes_another_tool() {
        let mut s = Settings::default();
        let original = [Pen, Marker, Eraser].map(|tool| tool.presets(&s));
        for (tool, text) in [(Pen, "0.37"), (Marker, "6.25"), (Eraser, "13.5")] {
            tool.set_custom(&mut s, tool.parse(text).unwrap());
        }
        for (i, (tool, number)) in [(Pen, "0.37"), (Marker, "6.25"), (Eraser, "13.5")]
            .into_iter()
            .enumerate()
        {
            assert_eq!(tool.number(&s), number);
            assert_eq!(tool.presets(&s), original[i]);
            assert_eq!(original[i].len(), 4);
            for (index, label) in original[i].iter().enumerate() {
                let mut copy = s.clone();
                tool.select(&mut copy, index);
                assert_eq!(&format!("{} mm", tool.number(&copy)), label);
                if tool == Pen {
                    assert!(copy.pen_width_mm.is_none());
                }
                if tool == Marker {
                    assert!(copy.highlighter_width_mm.is_none());
                }
            }
        }
    }

    #[test]
    fn pen_input_scales_the_pressure_curve_and_eraser_input_is_a_diameter() {
        let mut s = Settings {
            no_pressure_width: 2.5,
            ..Settings::default()
        };
        Pen.set_custom(&mut s, 0.37);
        let base = 0.37 * PIXELS_PER_MM;
        assert!((s.width_for_pressure(None) - base).abs() < 1e-5);
        for (pressure, px) in [(0., s.min_width), (1., s.max_width)] {
            assert!((s.width_for_pressure(Some(pressure)) - px * base / 2.5).abs() < 1e-5);
        }
        Eraser.set_custom(&mut s, 13.5);
        assert_eq!(s.eraser_radius(), 6.75 * PIXELS_PER_MM);
        Eraser.select(&mut s, 1);
        assert_eq!(s.eraser_radius(), Settings::DEFAULT_ERASE_RADIUS);
    }

    #[test]
    fn numeric_input_accepts_decimal_commas_and_rejects_invalid_sizes() {
        assert_eq!(Pen.parse(" 0,37 mm "), Some(0.37));
        assert_eq!(Marker.parse("6.25"), Some(6.25));
        assert_eq!(Eraser.parse("12.51"), Some(12.5));
        for tool in [Pen, Marker, Eraser] {
            for text in [
                "", "NaN", "inf", "0", "-1", "0.001", "999", "2 mm mm", "abc",
            ] {
                assert_eq!(tool.parse(text), None);
            }
        }
    }
}
