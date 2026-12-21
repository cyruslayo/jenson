#![no_std]
#![forbid(unsafe_code)]

//! Verified fixed-point Read Wear / Edit Wear patina and GP-TSM saliency modulation.

extern crate alloc;

mod math;
mod state;
mod types;

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod proofs;

pub use core_units::{BlockId, Bps, Millis, SubPx};

pub use math::{
    accumulate_edit_count, accumulate_read_ms, compute_edit_wear_bps, compute_read_wear_bps,
    compute_target_opacity, effective_floor_bps, project_scrollbar_mark,
};
pub use state::WearState;
pub use types::{
    BlockVisualStyle, HARD_MIN_OPACITY_BPS, MarkSpan, SALIENCY_MARK_THRESHOLD_BPS, ScrollbarMark,
    WearConfig, WearOp,
};
