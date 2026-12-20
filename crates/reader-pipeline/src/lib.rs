#![no_std]
#![forbid(unsafe_code)]

//! Single-pass geometric coordinator composing fluid-gloss (BaseY -> ExpandedY)
//! with doc-fold (ExpandedY -> ScreenY) into a cycle-free layout DAG.

extern crate alloc;

mod compose;
mod state;
mod types;

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod proofs;

pub use core_units::{
    BaseY, BlockId, Bps, ExpandedY, FoldId, GlossId, Millis, ScreenY, SubPx,
};
pub use doc_fold::{FlipPreview, FoldConfig, FoldOp};
pub use fluid_gloss::{BaseBlockSpan, GlossConfig, GlossOp};

pub use state::{PipelineLayout, PipelineState};
pub use types::{
    FoldSpineSummary, PipelineCommitResult, PipelineConfig, PipelineHit, PipelineOp,
    ScreenGlossPlacement,
};
