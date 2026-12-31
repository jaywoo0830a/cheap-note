//! The note stores the user's preference. Only the current window remembers
//! a temporary restriction, so opening or saving a note cannot export it.

use std::time::{Duration, Instant};

use note_format::paper::MemoryMode;

use super::{quantise_width, NoteApp};
use crate::platform::{CanvasVisibility, MemoryPressure};

const BACKGROUND_DELAY: Duration = Duration::from_secs(10);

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
    background: Option<(CanvasVisibility, Instant)>,
    parked: bool,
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
    pub(super) fn reset_visibility(&mut self) {
        self.background = None;
        self.parked = false;
    }

    /// A short switch between books should never evict the current image.
    /// Only a wholly hidden canvas may give up the page being read.
    fn retention(&mut self, visibility: CanvasVisibility, now: Instant) -> CanvasVisibility {
        use CanvasVisibility::*;
        if visibility == Active {
            self.reset_visibility();
            return Active;
        }
        let (previous, start) = self.background.get_or_insert((visibility, now));
        if *previous != visibility {
            *previous = visibility;
            *start = now;
        }
        if self.pressure == MemoryPressure::Normal
            && now.saturating_duration_since(*start) < BACKGROUND_DELAY
        {
            return Active;
        }
        visibility
    }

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

    fn canvas_visibility(&self) -> CanvasVisibility {
        if self.home_is_open() || self.marks.is_open() || self.outline.is_open() {
            CanvasVisibility::Hidden
        } else {
            self.ink_layer
                .as_ref()
                .map_or(CanvasVisibility::Active, |layer| layer.visibility())
        }
    }

    /// Recheck on the very first frame after exposure, without waiting for a timer.
    pub(super) fn pdf_parked(&mut self) -> bool {
        if self.pdf_quality.parked && self.canvas_visibility() != CanvasVisibility::Hidden {
            self.pdf_quality.reset_visibility();
        }
        self.pdf_quality.parked
    }

    /// Sample on the shared timer even when the status line is disabled.
    pub(super) fn refresh_pdf_limits(&mut self, now: Instant) -> bool {
        let old = self.pdf_limits();
        self.observe_pressure(now);
        if !self.pdf.is_loaded() {
            self.pdf_quality.reset_visibility();
            return false;
        }

        let parked = self.pdf_quality.parked;
        let visibility = self.canvas_visibility();
        let retention = self.pdf_quality.retention(visibility, now);
        self.pdf_quality.parked = retention == CanvasVisibility::Hidden;
        if self.pdf_quality.parked && !parked {
            self.pending_pdf = None;
            self.pdf.discard_bitmaps();
            self.canvas.clear();
            self.pending_frame = super::PendingFrame::Idle;
            if let Some(note) = &self.note {
                // Best effort. Never block a save or change the writer's connection.
                let _ = note.store().release_cache();
            }
            if let Some(layer) = &mut self.ink_layer {
                layer.release_hidden_resources();
            }
        } else if retention == CanvasVisibility::Inactive && self.pending_pdf.is_none() {
            self.pdf
                .retain_visible(self.canvas.page.as_ref().map(|page| &page.image));
        }

        let changed = self.pdf_limits() != old;
        if changed {
            self.apply_pdf_limits(old);
        }
        changed || self.pdf_quality.parked != parked
    }

    pub(super) fn apply_pdf_limits(&mut self, old: Limits) {
        let limits = self.pdf_limits();
        let visible = self.canvas.page.as_ref().map(|page| &page.image);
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
    fn only_a_sustained_occlusion_can_release_the_current_page() {
        use CanvasVisibility::*;
        let start = Instant::now();
        let mut policy = PdfQuality::default();
        let later = start + BACKGROUND_DELAY;
        assert_eq!(policy.retention(Hidden, start), Active);
        assert_eq!(policy.retention(Active, later), Active);
        assert_eq!(policy.retention(Inactive, later), Active);
        let later = later + BACKGROUND_DELAY;
        assert_eq!(policy.retention(Inactive, later), Inactive);
        assert_eq!(policy.retention(Hidden, later), Active);
        assert_eq!(policy.retention(Hidden, later + BACKGROUND_DELAY), Hidden);
        policy.observe(Warning, later + BACKGROUND_DELAY);
        assert_eq!(
            policy.retention(Inactive, later + BACKGROUND_DELAY),
            Inactive
        );
        assert_eq!(policy.retention(Hidden, later + BACKGROUND_DELAY), Hidden);
        assert_eq!(policy.retention(Active, later + BACKGROUND_DELAY), Active);
    }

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
