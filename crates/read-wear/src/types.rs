use core_units::{Bps, Millis, SubPx};

/// Absolute legibility floor: resolved text opacity can never drop below 25%.
pub const HARD_MIN_OPACITY_BPS: u16 = 2_500;

pub(crate) const MAX_BPS: u16 = 10_000;

/// Default saliency emission threshold for the scrollbar projection. It sits above
/// `10_000` so pre-computed saliency alone never paints a wear tick in a paper-quiet
/// document; callers who want saliency-driven marks can pass an explicit threshold to
/// `WearState::scrollbar_marks_with_threshold`.
pub const SALIENCY_MARK_THRESHOLD_BPS: Bps = Bps(MAX_BPS + 1);

/// Paper-calibrated configuration for ReadWear/EditWear and GP-TSM modulation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WearConfig {
    /// Minimum legible text opacity (clamped >= HARD_MIN_OPACITY_BPS, <= 10_000).
    pub min_opacity_bps: Bps,
    /// Global GP-TSM modulation strength (0 = paper-quiet 100%, 10_000 = full modulation).
    pub modulation_strength_bps: Bps,
    /// Dwell duration in ms required to reach 10_000 bps read wear (clamped >= 1 ms).
    pub dwell_saturation_ms: Millis,
    /// Wear added per edit/annotation event (e.g., 2_500 bps = 4 edits saturate).
    pub edit_weight_bps: Bps,
    /// Virtual-clock transition duration for opacity reveal/dimming.
    pub fade_duration: Millis,
}

impl Default for WearConfig {
    fn default() -> Self {
        Self {
            min_opacity_bps: Bps(3_500),
            modulation_strength_bps: Bps(0),
            dwell_saturation_ms: Millis(30_000),
            edit_weight_bps: Bps(2_500),
            fade_duration: Millis(180),
        }
    }
}

/// Operations accepted by `WearState::commit` and previewed by `WearState::preview`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WearOp {
    /// Set pre-computed GP-TSM saliency score for a block.
    SetSaliency {
        block_index: usize,
        saliency_bps: Bps,
    },
    /// Accumulate reading dwell time on a visible/active block.
    RecordDwell { block_index: usize, dt: Millis },
    /// Record an annotation, highlight, or edit event on a block.
    RecordEdit { block_index: usize, count: u32 },
    /// Set hovered/focused block (restores full 10_000 bps contrast immediately).
    SetFocus { block_index: Option<usize> },
    /// Update global modulation strength (0 = paper-quiet reset).
    SetModulationStrength(Bps),
    /// Clear wear counters while preserving saliency scores.
    ResetWear,
}

/// Resolved per-block visual style projected from wear and GP-TSM state.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BlockVisualStyle {
    pub block_index: usize,
    pub opacity_bps: Bps,
    pub read_wear_bps: Bps,
    pub edit_wear_bps: Bps,
    pub is_revealed: bool,
}

/// Scrollbar-track histogram mark for a worn/salient block.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScrollbarMark {
    pub block_index: usize,
    pub y0: SubPx,
    pub height: SubPx,
    pub read_wear_bps: Bps,
    pub edit_wear_bps: Bps,
}

/// Projected span on the scrollbar track.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MarkSpan {
    pub y0: SubPx,
    pub height: SubPx,
}
