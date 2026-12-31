//! Paper controls live inside the measured toolbar, so a pen can use them
//! without writing through to the page. Only one value is edited at a time.

use super::{control_label, icon_button, toolbar_divider, NoteApp};
use crate::{
    canvas::{rule_ink, RULE_COLORS},
    settings::Settings,
    ui::choice,
};
use gpui_kit::{
    assets::IconName,
    base::{h_flex, Selectable as _},
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
        ActiveTheme as _, Sizable as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use note_format::paper::{RuleSettings, RuleWeight, PIXELS_PER_MM};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Paper,
    Lines,
    Spacing,
    Opacity,
}

fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(rgb),
        3 => Some(((rgb & 0xF00) << 8 | (rgb & 0xF0) << 4 | (rgb & 0xF)) * 17),
        _ => None,
    }
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Self::Paper => "Paper color",
            Self::Lines => "Line color",
            Self::Spacing => "Spacing",
            Self::Opacity => "Opacity",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Paper => "Enter a paper color, e.g. #F2F6ED",
            Self::Lines => "Enter a line color, e.g. #468078",
            Self::Spacing => "Enter 3–20 mm or Auto",
            Self::Opacity => "Enter 5–100% or Auto",
        }
    }

    fn value(self, s: &Settings) -> String {
        let (ink, opacity) = rule_ink(s.page_color, s.rules);
        match self {
            Self::Paper => format!("#{:06X}", s.page_color),
            Self::Lines => format!("#{ink:06X}"),
            Self::Spacing => format!("{:.1} mm", spacing_mm(s)),
            Self::Opacity => format!("{opacity}%"),
        }
    }

    fn apply(self, text: &str, s: &mut Settings) -> Option<()> {
        let text = text.trim();
        // Accepting an unchanged display value must keep automatic colours
        // and the original exact (unrounded) ruling spacing.
        if text.eq_ignore_ascii_case(&self.value(s)) {
            return Some(());
        }
        match self {
            Self::Paper => s.page_color = parse_hex(text)?,
            Self::Lines => s.rules.color = Some(parse_hex(text)?),
            Self::Spacing if text.eq_ignore_ascii_case("auto") => s.rules.spacing_mm = None,
            Self::Opacity if text.eq_ignore_ascii_case("auto") => s.rules.opacity = None,
            Self::Spacing => {
                let mm = text
                    .strip_suffix("mm")
                    .unwrap_or(text)
                    .trim()
                    .replace(',', ".")
                    .parse()
                    .ok()?;
                if !RuleSettings::SPACING_MM.contains(&mm) {
                    return None;
                }
                s.rules.spacing_mm = Some((mm * 10.).round() / 10.);
            }
            Self::Opacity => {
                let percent = text.strip_suffix('%').unwrap_or(text).trim().parse().ok()?;
                s.rules.opacity = Some(
                    RuleSettings::OPACITY
                        .contains(&percent)
                        .then_some(percent)?,
                );
            }
        }
        Some(())
    }
}

fn spacing_mm(s: &Settings) -> f32 {
    s.rules.spacing(s.canvas_style).unwrap_or_default() / PIXELS_PER_MM
}

pub(in crate::app) struct PaperEditor {
    input: Entity<InputState>,
    editing: Option<Field>,
    invalid: bool,
}

impl PaperEditor {
    pub(in crate::app) fn new(window: &mut Window, cx: &mut Context<NoteApp>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &input,
            window,
            |app, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => app.apply_paper_edit(window, cx),
                InputEvent::Change if app.paper_editor.invalid => {
                    app.paper_editor.invalid = false;
                    cx.notify();
                }
                InputEvent::Blur if app.paper_editor.is_editing() => {
                    app.paper_editor.cancel();
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        Self {
            input,
            editing: None,
            invalid: false,
        }
    }

    pub(in crate::app) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub(in crate::app) fn cancel(&mut self) {
        self.editing = None;
        self.invalid = false;
    }

    pub(super) fn error(&self) -> Option<&'static str> {
        self.editing.filter(|_| self.invalid).map(Field::hint)
    }
}

impl NoteApp {
    fn start_paper_edit(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        self.paper_editor.editing = Some(field);
        self.paper_editor.invalid = false;
        let value = field.value(&self.settings);
        self.paper_editor.input.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(in crate::app) fn end_paper_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.paper_editor.cancel();
        self.sheet_focus.focus(window, cx);
        cx.notify();
    }

    fn apply_paper_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.paper_editor.editing else {
            return;
        };
        let text = self.paper_editor.input.read(cx).value();
        if field.apply(&text, &mut self.settings).is_none() {
            self.paper_editor.invalid = true;
            self.paper_editor
                .input
                .update(cx, |input, cx| input.select_all(window, cx));
            cx.notify();
            return;
        }
        self.end_paper_edit(window, cx);
        self.finish_setting(cx);
    }

    fn paper_value(&self, field: Field, cx: &mut Context<Self>) -> Div {
        let color = matches!(field, Field::Paper | Field::Lines);
        let value = field.value(&self.settings);
        let mut slot = h_flex()
            .items_center()
            .flex_none()
            .w(rems(if color { 8.8 } else { 6.4 }));
        if self.paper_editor.editing == Some(field) {
            slot = slot
                .capture_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        app.end_paper_edit(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.paper_editor.input)
                            .small()
                            .when(self.paper_editor.invalid, |input| {
                                input.border_color(cx.theme().danger)
                            })
                            .aria_label(field.hint()),
                    ),
                )
                .child(
                    Button::new("apply-paper-value")
                        .icon(IconName::Check)
                        .ghost()
                        .size_7()
                        .px_0()
                        .flex_none()
                        .tooltip("Apply (Enter)")
                        .accessibility_label("Apply value")
                        .on_click(
                            cx.listener(|app, _, window, cx| app.apply_paper_edit(window, cx)),
                        ),
                );
        } else {
            let button = Button::new(field.name())
                .small()
                .w_full()
                .px_1()
                .accessibility_label(format!("{} {value}", field.name()))
                .tooltip(field.hint())
                .on_click(
                    cx.listener(move |app, _, window, cx| app.start_paper_edit(field, window, cx)),
                );
            slot = slot.child(
                button
                    .when_some(parse_hex(&value), |button, rgb_value| {
                        button.child(
                            div()
                                .size_3p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(rgb(rgb_value)),
                        )
                    })
                    .child(value),
            );
        }
        slot
    }

    pub(super) fn paper_color_control(&self, cx: &mut Context<Self>) -> Div {
        self.paper_value(Field::Paper, cx)
    }

    fn rule_stepper(&self, field: Field, cx: &mut Context<Self>) -> Div {
        let (id, min, max, current, step) = match field {
            Field::Spacing => (
                "spacing-steps",
                *RuleSettings::SPACING_MM.start(),
                *RuleSettings::SPACING_MM.end(),
                (spacing_mm(&self.settings) * 10.).round() / 10.,
                0.5,
            ),
            Field::Opacity => (
                "opacity-steps",
                f32::from(*RuleSettings::OPACITY.start()),
                f32::from(*RuleSettings::OPACITY.end()),
                rule_ink(self.settings.page_color, self.settings.rules).1 as f32,
                5.,
            ),
            _ => unreachable!(),
        };
        let step_button = |increase: bool, cx: &mut Context<Self>| {
            let (id, icon, enabled, sign) = if increase {
                ("Increase", IconName::Plus, current < max, 1.)
            } else {
                ("Decrease", IconName::Minus, current > min, -1.)
            };
            let value = (current + sign * step).clamp(min, max);
            icon_button(
                id,
                icon,
                format!("{id} {}", field.name()),
                enabled,
                cx,
                move |app, cx| {
                    if field == Field::Spacing {
                        app.settings.rules.spacing_mm = Some(value);
                    } else {
                        app.settings.rules.opacity = Some(value as u8);
                    }
                    app.finish_setting(cx);
                },
            )
        };
        h_flex()
            .items_center()
            .flex_none()
            .child(control_label(field.name(), cx))
            .child(
                h_flex()
                    .id(id)
                    .items_center()
                    .child(step_button(false, cx))
                    .child(self.paper_value(field, cx))
                    .child(step_button(true, cx)),
            )
    }

    pub(super) fn rule_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rules = self.settings.rules;
        let auto = rules.color.is_none();
        let border = cx.theme().border;
        let colors = h_flex()
            .items_center()
            .flex_none()
            .gap_1()
            .child(control_label("Lines", cx))
            .child(
                Button::new("rule-auto")
                    .label("Auto")
                    .custom(choice(auto, cx))
                    .selected(auto)
                    .small()
                    .tooltip("Match line color to the paper")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.settings.rules.color = None;
                        app.finish_setting(cx);
                    })),
            )
            .child(
                self.colors(&RULE_COLORS, rules.color, false, cx, |app, color, cx| {
                    app.settings.rules.color = Some(color);
                    app.finish_setting(cx);
                }),
            )
            .child(self.paper_value(Field::Lines, cx));
        let weights = h_flex()
            .items_center()
            .flex_none()
            .gap_1()
            .child(control_label("Weight", cx))
            .children(RuleWeight::ALL.map(|weight| {
                let active = rules.weight == weight;
                Button::new(weight.label())
                    .small()
                    .label(weight.label())
                    .custom(choice(active, cx))
                    .selected(active)
                    .aria_selected(active)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.settings.rules.weight = weight;
                        app.finish_setting(cx);
                    }))
            }));
        div()
            .id("ruling-options")
            .w_full()
            .border_t_1()
            .border_color(border)
            .pt_1()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .w_full()
                    .h(rems(2.9))
                    .pb(px(8.))
                    .gap_2()
                    .items_center()
                    .overflow_x_scrollbar()
                    .child(colors)
                    .child(toolbar_divider(border))
                    .child(self.rule_stepper(Field::Spacing, cx))
                    .child(toolbar_divider(border))
                    .child(self.rule_stepper(Field::Opacity, cx))
                    .child(toolbar_divider(border))
                    .child(weights)
                    .child(toolbar_divider(border))
                    .child(icon_button(
                        "rule-reset",
                        IconName::RotateCcw,
                        "Reset line color, spacing, opacity and weight",
                        rules != RuleSettings::default(),
                        cx,
                        |app, cx| {
                            app.settings.rules = RuleSettings::default();
                            app.finish_setting(cx);
                        },
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_hex, Field, Settings};
    use note_format::paper::CanvasStyle;

    #[test]
    fn colors_accept_short_and_long_hex_and_keep_bad_input_out_of_the_note() {
        assert_eq!(parse_hex(" #0aB "), Some(0x00AABB));
        assert_eq!(parse_hex("0F112d"), Some(0x0F112D));
        for text in ["", "##abc", "+ab", "ABC1", "#FFFFFF00", "Ｆ00", "FFFFG1"] {
            assert_eq!(parse_hex(text), None);
        }
        let mut s = Settings::default();
        Field::Paper.apply("FFEEDD", &mut s).unwrap();
        Field::Lines.apply("#257", &mut s).unwrap();
        assert_eq!(s.page_color, 0xFFEEDD);
        assert_eq!(s.rules.color, Some(0x225577));
        assert!(Field::Lines.apply("invalid", &mut s).is_none());
        assert_eq!(s.rules.color, Some(0x225577));
    }

    #[test]
    fn editing_can_keep_override_or_restore_automatic_values() {
        let mut s = Settings {
            canvas_style: CanvasStyle::Grid,
            ..Settings::default()
        };
        for field in [Field::Spacing, Field::Opacity, Field::Lines] {
            field.apply(&field.value(&s), &mut s).unwrap();
        }
        assert_eq!(s.rules, Default::default());
        Field::Spacing.apply("6,25 mm", &mut s).unwrap();
        Field::Opacity.apply("56%", &mut s).unwrap();
        for bad in ["NaN", "0", "2.999", "20.01", "inf"] {
            assert!(Field::Spacing.apply(bad, &mut s).is_none());
        }
        for bad in ["-1", "4%", "101", "255", "256"] {
            assert!(Field::Opacity.apply(bad, &mut s).is_none());
        }
        assert_eq!(s.rules.spacing_mm, Some(6.3));
        assert_eq!(s.rules.opacity, Some(56));
        Field::Spacing.apply("auto", &mut s).unwrap();
        Field::Opacity.apply("Auto", &mut s).unwrap();
        assert_eq!(s.rules, Default::default());
    }
}
