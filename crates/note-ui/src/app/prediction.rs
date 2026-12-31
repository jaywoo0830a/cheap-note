//! A short-lived display point. This module never receives a mutable document.
use crate::ink::{InkTransform, Stroke};
use crate::input::{Phase, Reading};
use crate::settings::InkPrediction;
use note_format::{ink::InkPoint, paper::PIXELS_PER_MM};
use std::time::{Duration, Instant};

type XY = (f32, f32);

#[derive(Default)]
pub(super) struct Motion {
    last: Option<(u64, XY)>,
    velocity: Option<(XY, f32)>,
    last_bend: f32,
    preview: Option<(Instant, XY)>,
}

impl Motion {
    pub(super) fn track(
        &mut self,
        readings: &[Reading],
        pointer: Option<u32>,
        map: &InkTransform,
        prediction: InkPrediction,
        now: Instant,
    ) {
        let Some(pointer) = pointer.filter(|_| prediction != InkPrediction::Off) else {
            *self = Self::default();
            return;
        };
        let ms = prediction.milliseconds();
        for r in readings.iter().filter(|r| r.id == pointer) {
            if r.phase == Phase::Down {
                *self = Self::default();
            }
            let p = map.sheet_point((r.pixel.x, r.pixel.y));
            if !r.phase.is_touching()
                || r.uses_eraser()
                || !map.on_paper(p)
                || !p.0.is_finite()
                || !p.1.is_finite()
            {
                *self = Self::default();
                continue;
            }
            self.preview = None;
            let Some((t, q)) = self.last.replace((r.at_us, p)) else {
                continue;
            };
            let dt = r.at_us.saturating_sub(t) as f32 * 0.001;
            if !(0.4..=20.0).contains(&dt) {
                self.velocity = None;
                self.last_bend = 0.;
                continue;
            }
            let v = ((p.0 - q.0) / dt, (p.1 - q.1) / dt);
            if let Some(d) = self.projection(v, dt, ms, map.zoom) {
                let tip = (p.0 + d.0, p.1 + d.1);
                if map.on_paper(tip) {
                    // A stopped pen may send no further readings at all.
                    self.preview = Some((now + Duration::from_millis(18), tip));
                }
            }
        }
    }

    pub(super) fn expire(&mut self, now: Instant) -> bool {
        if self.preview.is_some_and(|(until, _)| now >= until) {
            *self = Self::default();
            return true;
        }
        false
    }

    pub(super) fn display(&self, source: &Stroke, map: &InkTransform, now: Instant) -> Stroke {
        if let (Some((until, (x, y))), Some(last)) = (self.preview, source.points.last()) {
            // Bound the total reach even when the model resampled a point.
            let gap = (x - last.x).hypot(y - last.y);
            if now < until
                && gap <= max_reach(map.zoom) + 0.001
                && gap > 0.01
                && map.on_paper((x, y))
            {
                return source.with_live_tip(InkPoint::new(x, y, last.width));
            }
        }
        source.clone()
    }

    // Velocities in paper units per millisecond. Two consistent segments are
    // required. Taper the horizon as the nib slows down or changes direction.
    fn projection(&mut self, v: XY, interval: f32, ms: u8, zoom: f32) -> Option<XY> {
        let (prev, prev_interval) = self.velocity.replace((v, interval))?;
        let prior = std::mem::take(&mut self.last_bend);
        let speed = v.0.hypot(v.1);
        let old = prev.0.hypot(prev.1);
        let min = 0.025 * PIXELS_PER_MM;
        if speed <= min || old <= min || speed > 3.0 * old {
            return None;
        }
        let cosine = (prev.0 * v.0 + prev.1 * v.1) / (old * speed);
        if cosine <= 0.8 {
            return None;
        }
        // Only follow curvature confirmed by two consecutive bends in the same
        // direction. A single noisy sample cannot steer the projection sideways.
        let bend = (prev.0 * v.1 - prev.1 * v.0) / (old * speed);
        self.last_bend = bend;
        let steady = if bend * prior > 0. {
            bend.signum() * prior.abs().min(bend.abs())
        } else {
            0.
        };
        let turn = ((cosine + 0.4 * steady * steady - 0.80) / 0.18).clamp(0., 1.);
        let brake = ((speed / old - 0.50) * 2.).clamp(0., 1.);
        let slow = ((speed - min) / (0.050 * PIXELS_PER_MM)).clamp(0., 1.);
        let dt = (f32::from(ms) * turn * brake * slow).min(max_reach(zoom) / speed);
        if dt * speed * zoom <= 0.15 {
            return None;
        }
        // Velocities span the midpoints of two reports. Rotate toward the
        // midpoint of the predicted segment without increasing its length.
        let slope = (steady * (interval + dt) / (prev_interval + interval)).clamp(-0.35, 0.35);
        let scale = dt / (1. + slope * slope).sqrt();
        Some(((v.0 - slope * v.1) * scale, (v.1 + slope * v.0) * scale))
    }
}

fn max_reach(zoom: f32) -> f32 {
    (1.2 * PIXELS_PER_MM).min(10.0 / zoom)
}

#[cfg(test)]
mod tests;
