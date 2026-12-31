//! The toolbar shows diameter in millimetres. Notes store radius in page pixels.

use super::{control_label, NoteApp};
use crate::ink::Tool;
use gpui_kit::{
    base::h_flex,
    component::{
        input::{InputEvent, InputState, NumberInput, NumberInputEvent, StepAction},
        Sizable as _,
    },
    *,
};
use note_format::paper::PIXELS_PER_MM;

const MIN_MM: f32 = 1.0;
const MAX_MM: f32 = 30.0;

fn diameter_mm(radius: f32) -> f32 {
    let diameter = radius * 2.0 / PIXELS_PER_MM;
    (diameter * 10.0).round() / 10.0
}

fn edited_radius(radius: f32, text: &str, step: Option<StepAction>) -> Option<f32> {
    let old = diameter_mm(radius);
    let typed = text
        .trim()
        .replace(',', ".")
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite());
    let mm = match step {
        Some(StepAction::Increment) => typed.unwrap_or(old) + 1.0,
        Some(StepAction::Decrement) => typed.unwrap_or(old) - 1.0,
        None => typed?,
    };
    // Focusing a rounded readout must never change a saved radius.
    if mm == old && step.is_none() {
        return Some(radius);
    }
    let mm = (mm.clamp(MIN_MM, MAX_MM) * 10.0).round() / 10.0;
    Some(mm * PIXELS_PER_MM * 0.5)
}

impl NoteApp {
    pub(in crate::app) fn new_eraser_input(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| {
            let mut field = InputState::new(window, cx);
            // Handle the step event ourselves so a button click saves immediately.
            field.set_step(None, window, cx);
            field
        });
        cx.subscribe_in(
            &input,
            window,
            |app, _, event: &NumberInputEvent, window, cx| {
                let NumberInputEvent::Step(step) = event;
                app.edit_eraser_size(Some(*step), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(&input, window, |app, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                app.edit_eraser_size(None, window, cx);
            }
        })
        .detach();
        input
    }

    fn edit_eraser_size(
        &mut self,
        step: Option<StepAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A late blur from the previous note must not write into a newly opened note.
        if self.ink.mode() != Tool::Eraser {
            return;
        }
        let text = self.eraser_input.read(cx).value();
        let current = self.settings.eraser_radius();
        if let Some(radius) = edited_radius(current, &text, step) {
            if radius != current {
                self.settings.erase_radius = radius;
                self.publish_cursor();
                self.finish_setting(cx);
            }
        }
        self.show_eraser_size(window, cx);
    }

    pub(in crate::app) fn show_eraser_size(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = format!("{:.1}", diameter_mm(self.settings.eraser_radius()));
        if self.eraser_input.read(cx).value().as_ref() != text {
            self.eraser_input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    pub(super) fn eraser_size_control(&self, cx: &App) -> impl IntoElement {
        h_flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(control_label("Diameter", cx))
            .child(
                div().w(rems(8.)).child(
                    NumberInput::new(&self.eraser_input)
                        .accessibility_label("Eraser diameter in millimetres")
                        .accessibility_id("eraser-diameter")
                        .small(),
                ),
            )
            .child(control_label("mm", cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{diameter_mm, edited_radius, StepAction, MAX_MM, MIN_MM, PIXELS_PER_MM};
    use crate::settings::Settings;

    #[test]
    fn diameter_converts_to_page_radius_without_rounding_untouched_notes() {
        let old = Settings::default().erase_radius;
        assert_eq!(diameter_mm(old), 8.2);
        assert_eq!(edited_radius(old, "8.2", None), Some(old));
        assert_eq!(edited_radius(13.5, "7.9", None), Some(13.5));
        assert_eq!(edited_radius(old, "10", None), Some(5.0 * PIXELS_PER_MM));
        assert_eq!(diameter_mm(edited_radius(old, " 5,5 ", None).unwrap()), 5.5);
        for bad in ["", "NaN", "inf", "abc"] {
            assert_eq!(edited_radius(old, bad, None), None);
        }
    }

    #[test]
    fn eraser_buttons_and_typed_sizes_respect_the_same_limits() {
        let size = |s, step| diameter_mm(edited_radius(14., s, step).unwrap());
        assert_eq!(size("6", Some(StepAction::Increment)), 7.);
        assert_eq!(size("6", Some(StepAction::Decrement)), 5.);
        assert_eq!(size("1", Some(StepAction::Decrement)), MIN_MM);
        assert_eq!(size("30", Some(StepAction::Increment)), MAX_MM);
        assert_eq!(size("-5", None), MIN_MM);
        assert_eq!(size("400", None), MAX_MM);
    }
}
