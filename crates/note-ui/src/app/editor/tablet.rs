use super::*;
use crate::keys::chord;

impl NoteApp {
    pub(super) fn tablet_options(&self, cx: &mut Context<Self>) -> Div {
        let row = h_flex().w_full().flex_wrap().items_center().gap_2().pb_1();
        if let Some(calibration) = &self.calibration {
            return row
                .child(
                    Button::new("cancel-calibration")
                        .label("Cancel")
                        .small()
                        .tooltip("Cancel calibration (Esc)")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.calibration = None;
                            app.publish_cursor();
                            cx.notify();
                        })),
                )
                .child(caption(calibration.prompt(), cx))
                .child(
                    Button::new("ruler-length")
                        .small()
                        .label(calibration.alternative())
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(c) = &mut app.calibration {
                                c.switch_length();
                                cx.notify();
                            }
                        })),
                );
        }
        let writing = self.prefs.writing_zoom();
        let row = row.child(control_label("Tablet", cx)).child(
            Button::new("tablet-calibration")
                .small()
                .label("Calibrate")
                .tooltip("Measure pen travel with a ruler on your tablet")
                .on_click(cx.listener(|app, _, _, cx| app.begin_calibration(cx))),
        );
        let Some(zoom) = writing else {
            return row.child(caption("Match pen travel to paper size", cx));
        };
        let active = self.is_writing_zoom();
        let target = if active { self.settings.zoom } else { zoom };
        let mode = if active { "Read" } else { "Write" };
        row.child(
            Button::new("writing-zoom")
                .label(format!("{mode} {:.0}%", target * 100.))
                .small()
                .disabled(self.view.zoom() == target)
                .tooltip(format!(
                    "Switch reading and writing zoom ({})",
                    self.shortcuts.label(chord::WRITING_ZOOM)
                ))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_writing_zoom(cx))),
        )
        .child(caption(format!("Writing zoom {:.0}%", zoom * 100.), cx))
        .child(
            Button::new("reset-calibration")
                .small()
                .ghost()
                .label("Reset")
                .tooltip("Clear tablet calibration on this device")
                .on_click(cx.listener(|app, _, _, cx| app.save_tablet_zoom(None, cx))),
        )
    }
}
