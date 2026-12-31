//! The note stores the user's preference. Only the current window remembers
//! a temporary restriction, so opening or saving a note cannot export it.

use std::time::{Duration, Instant};

use note_format::paper::MemoryMode;

use super::{quantise_width, NoteApp};
use crate::platform::MemoryPressure;

const RECOVERY_DELAY: Duration = Duration::from_secs(30);

pub(super) fn label(mode: MemoryMode) -> &'static str {
    match mode {
        MemoryMode::Room => "High",
        MemoryMode::Lean => "Economical",
    }
}

pub(super) fn from_label(value: &str) -> Option<MemoryMode> {
    MemoryMode::ALL
        .into_iter()
        .find(|mode| label(*mode) == value)
}

#[derive(Default)]
pub(super) struct PdfQuality {
    pressure: MemoryPressure,
    normal_since: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Limits {
    pub mode: MemoryMode,
    pub cache_bytes: u64,
}

impl Limits {
    pub fn pixel_width(self, logical: f32, scale: f32) -> u32 {
        let wanted = logical * scale.max(1.0) * self.mode.render_scale();
        quantise_width(wanted).min(self.mode.pixel_ceiling())
    }
}

impl PdfQuality {
    // Increases take effect immediately. Require sustained relief before
    // growing the cache or re-rendering a large image at high resolution.
    fn observe(&mut self, signal: MemoryPressure, now: Instant) {
        match signal {
            MemoryPressure::Normal if self.pressure == MemoryPressure::Normal => {}
            MemoryPressure::Normal => {
                let start = *self.normal_since.get_or_insert(now);
                if now.saturating_duration_since(start) >= RECOVERY_DELAY {
                    self.pressure = MemoryPressure::Normal;
                    self.normal_since = None;
                }
            }
            MemoryPressure::Warning | MemoryPressure::Critical => {
                self.normal_since = None;
                if self.pressure != MemoryPressure::Critical {
                    self.pressure = signal;
                }
            }
        }
    }

    pub fn limits(&self, preferred: MemoryMode) -> Limits {
        let small_cache = MemoryMode::Lean.cache_budget_bytes();
        match self.pressure {
            MemoryPressure::Normal => Limits {
                mode: preferred,
                cache_bytes: preferred.cache_budget_bytes(),
            },
            MemoryPressure::Warning => Limits {
                mode: preferred,
                cache_bytes: (preferred.cache_budget_bytes() / 2).min(small_cache),
            },
            MemoryPressure::Critical => Limits {
                mode: MemoryMode::Lean,
                cache_bytes: small_cache / 2,
            },
        }
    }
}

impl NoteApp {
    pub(super) fn pdf_limits(&self) -> Limits {
        self.pdf_quality.limits(self.settings.memory_mode)
    }

    fn observe_pressure(&mut self, now: Instant) {
        let signal = self
            .system_stats
            .as_ref()
            .map_or(MemoryPressure::Normal, |host| host.memory_pressure());
        self.pdf_quality.observe(signal, now);
    }

    /// The status bar may be hidden. Only the shared timer controls this check.
    pub(super) fn refresh_pdf_limits(&mut self, now: Instant) -> bool {
        let old = self.pdf_limits();
        self.observe_pressure(now);
        if !self.pdf.is_loaded() {
            return false;
        }

        // The library can keep a document open for Resume. It doesn't need
        // an in-flight render, a cached bitmap or the Metal texture behind it.
        if self.pdf_quality.pressure != MemoryPressure::Normal
            && (self.home_is_open() || self.marks.is_open() || self.outline.is_open())
        {
            self.pending_pdf = None;
            self.pdf.discard_bitmaps();
            if self.canvas.page.take().is_some() {
                if let Some(surface) = &mut self.ink_layer {
                    surface.discard_pdf_texture();
                }
            }
        }

        if self.pdf_limits() == old {
            return false;
        }
        self.apply_pdf_limits(old);
        true
    }

    pub(super) fn apply_pdf_limits(&mut self, old: Limits) {
        let limits = self.pdf_limits();
        let visible = self.canvas.page.as_ref().map(|page| page.image.id);
        self.pdf.set_budget(limits.cache_bytes, visible);
        // A cache-only change must keep the render in progress. If the target
        // resolution changes, the next frame plans its replacement and keeps
        // the previous image visible while the new one is rendered in slices.
        let logical = self.settings.page_display_width * self.view.zoom();
        if old.pixel_width(logical, self.scale) != limits.pixel_width(logical, self.scale) {
            self.pdf.abandon();
            self.pending_pdf = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MemoryMode::{Lean, Room};
    use MemoryPressure::{Critical, Normal, Warning};

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn display_names_are_independent_of_the_stored_values() {
        for (mode, stored, shown) in [(Room, "Room", "High"), (Lean, "Lean", "Economical")] {
            assert_eq!(MemoryMode::from_label(stored), Some(mode));
            assert_eq!(mode.label(), stored);
            assert_eq!(label(mode), shown);
            assert_eq!(from_label(shown), Some(mode));
        }
        assert_eq!(from_label("Auto"), None);
    }

    #[test]
    fn trim_before_reducing_detail() {
        let now = Instant::now();
        let mut policy = PdfQuality::default();
        let high = policy.limits(Room);
        assert_eq!(high.cache_bytes, 96 * MIB);
        assert_eq!(high.pixel_width(900., 2.), 3456);

        policy.observe(Warning, now);
        let warning = policy.limits(Room);
        assert_eq!(warning.cache_bytes, 32 * MIB);
        for width in [200., 400., 700., 1000., 2000.] {
            assert_eq!(warning.pixel_width(width, 2.), high.pixel_width(width, 2.));
        }

        policy.observe(Critical, now);
        let reduced = policy.limits(Room);
        assert_eq!(reduced.cache_bytes, 16 * MIB);
        assert_eq!(reduced.pixel_width(900., 2.), 1536);
        assert_eq!(reduced.pixel_width(200., 2.), high.pixel_width(200., 2.));
    }

    #[test]
    fn only_sustained_relief_restores_the_selected_quality() {
        let now = Instant::now();
        let mut policy = PdfQuality::default();
        policy.observe(Critical, now);
        policy.observe(Normal, now);
        policy.observe(Normal, now + RECOVERY_DELAY - Duration::from_millis(1));
        assert_eq!(policy.limits(Room).mode, Lean);

        let later = now + RECOVERY_DELAY;
        policy.observe(Warning, later);
        policy.observe(Normal, later);
        assert_eq!(policy.limits(Room).mode, Lean);
        policy.observe(Normal, later + RECOVERY_DELAY);
        assert_eq!(policy.limits(Room).mode, Room);
        assert_eq!(policy.limits(Lean).mode, Lean);
        assert_eq!(policy.limits(Lean).cache_bytes, 32 * MIB);
    }

    #[test]
    fn economical_never_promotes_and_a_transient_warning_never_blurs() {
        let mut policy = PdfQuality::default();
        let now = Instant::now();
        policy.observe(Warning, now);
        assert_eq!(policy.limits(Lean).cache_bytes, 16 * MIB);
        assert_eq!(policy.limits(Lean).mode, Lean);
        policy.observe(Normal, now);
        assert_eq!(policy.limits(Room).mode, Room);
        policy.observe(Normal, now + RECOVERY_DELAY);
        assert_eq!(policy.limits(Room).cache_bytes, 96 * MIB);
        assert_eq!(policy.limits(Lean).mode, Lean);
    }
}
