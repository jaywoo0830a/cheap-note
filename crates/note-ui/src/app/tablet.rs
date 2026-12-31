//! The ruler is on the input surface. Window coordinates have already
//! been mapped by the driver, so the current page zoom cancels out.
use super::{Context, InkTransform, NoteApp, PendingFrame, Stroke};
use crate::ink::drawn_of_paper;
use crate::input::{Phase, Point, Reading};
use crate::view::{MAX_ZOOM, MIN_ZOOM};
use note_format::paper::PIXELS_PER_MM;

#[derive(Default)]
pub(super) struct Calibration {
    short: bool,
    /// Horizontal writing zoom and window density at measurement.
    horizontal: Option<(f32, f32)>,
    start: Option<(u32, Point, f32)>,
    error: Option<&'static str>,
}

impl Calibration {
    fn mm(&self) -> f32 {
        if self.short {
            25.
        } else {
            50.
        }
    }

    pub(super) fn alternative(&self) -> &'static str {
        if self.short {
            "Use 50 mm"
        } else {
            "Use 25 mm"
        }
    }

    pub(super) fn switch_length(&mut self) {
        *self = Self {
            short: !self.short,
            ..Self::default()
        };
    }

    pub(super) fn prompt(&self) -> String {
        let direction = if self.horizontal.is_some() {
            "2/2 vertical"
        } else {
            "1/2 horizontal"
        };
        format!(
            "{}{} · Draw {} mm on tablet with a ruler",
            self.error.unwrap_or(""),
            direction,
            self.mm()
        )
    }

    pub(super) fn measure(&mut self, r: &Reading, scale: f32) -> Option<f32> {
        if r.phase == Phase::Down {
            if self.start.is_some_and(|(id, _, _)| id != r.id) {
                return None;
            }
            self.start = (!r.uses_eraser()).then_some((r.id, r.pixel, scale));
            return None;
        }
        let (id, p, start_scale) = self.start?;
        if id != r.id {
            return None;
        }
        match r.phase {
            Phase::Leave | Phase::Cancel => {
                self.start = None;
                self.error = Some("Interrupted · Retry ");
                return None;
            }
            Phase::Up => self.start = None,
            _ => return None,
        }
        let dx = (r.pixel.x - p.x).abs() / scale;
        let dy = (r.pixel.y - p.y).abs() / scale;
        let (along, across) = if self.horizontal.is_none() {
            (dx, dy)
        } else {
            (dy, dx)
        };
        let zoom = along / (self.mm() * PIXELS_PER_MM);
        if !(MIN_ZOOM..=MAX_ZOOM).contains(&zoom)
            || !across.is_finite()
            || across > along * 0.12
            || scale != start_scale
            || r.uses_eraser()
        {
            self.error = Some("Retry ");
            return None;
        }
        self.error = None;
        let Some((x, density)) = self.horizontal else {
            self.horizontal = Some((zoom, scale));
            return None;
        };
        if scale != density {
            self.error = Some("Display changed · Retry ");
            self.horizontal = None;
            return None;
        }
        let avg = (x + zoom) * 0.5;
        if (zoom - x).abs() > avg * 0.05 {
            self.error = Some("Axes differ >5% · Check tablet mapping · Retry ");
            self.horizontal = None;
            return None;
        }
        Some(avg)
    }
}

/// The same paper-to-window mapping used by the ink layer, after prediction.
pub(super) fn tip(stroke: &Stroke, map: &InkTransform) -> Option<[f32; 2]> {
    let p = stroke.points.last()?;
    let (x, y) = map.drawn_point(drawn_of_paper((p.x, p.y), map.paper, map.rotation));
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

impl NoteApp {
    pub(super) fn begin_calibration(&mut self, cx: &mut Context<Self>) {
        if self.ink.open().is_some() || self.pen_mode.is_some() {
            return;
        }
        self.calibration = Some(Calibration::default());
        self.publish_cursor();
        cx.notify();
    }

    pub(super) fn measure_tablet(&mut self, samples: &[Reading], cx: &mut Context<Self>) {
        let Some(calibration) = &mut self.calibration else {
            return;
        };
        for r in samples {
            if let Some(zoom) = calibration.measure(r, self.scale) {
                self.calibration = None;
                self.save_tablet_zoom(Some(zoom), cx);
                return;
            }
            if matches!(r.phase, Phase::Up | Phase::Leave | Phase::Cancel) {
                cx.notify();
            }
        }
    }

    pub(super) fn save_tablet_zoom(&mut self, zoom: Option<f32>, cx: &mut Context<Self>) {
        if let Err(error) = self.prefs.save_writing_zoom(zoom) {
            self.report(format!("Could not save tablet calibration: {error}"));
            self.publish_cursor();
            cx.notify();
            return;
        }
        self.apply_tablet_zoom(zoom.unwrap_or(self.settings.zoom), cx);
    }

    /// Manual zoom and pinch keep the view and note in step. Only the
    /// temporary writing view leaves the note at its reading magnification.
    pub(super) fn is_writing_zoom(&self) -> bool {
        self.view.zoom() != self.settings.zoom
    }

    pub(super) fn toggle_writing_zoom(&mut self, cx: &mut Context<Self>) {
        if self.ink.open().is_some() || self.pen_mode.is_some() || self.calibration.is_some() {
            return;
        }
        if let Some(writing) = self.prefs.writing_zoom() {
            self.apply_tablet_zoom(
                if self.is_writing_zoom() {
                    self.settings.zoom
                } else {
                    writing
                },
                cx,
            );
        }
    }

    pub(super) fn apply_tablet_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let window = self.sheet.window;
        let center = (window.0 * 0.5, window.1 * 0.5);
        let margin = self.page_margin();
        self.view.zoom_around(
            zoom / self.view.zoom(),
            center,
            self.sheet.paper,
            window,
            margin,
        );
        // Avoid rounding drift after repeated toggles, and never commit a
        // machine-specific writing scale to the note on a pending pinch.
        self.view.set_zoom(zoom);
        self.zoom_settles_at = None;
        self.settle_pan();
        self.settle_view();
        self.prediction = Default::default();
        self.pending_frame = PendingFrame::Ink;
        self.publish_cursor();
        self.touch_status();
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
