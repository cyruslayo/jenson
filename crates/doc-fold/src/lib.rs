#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod layout;
mod ops;
mod types;

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod proofs;

pub use core_units::{BlockId, Bps, ExpandedY, FoldId, Millis, ScreenY, SubPx};
pub use layout::FoldLayout;
pub use ops::FoldState;
pub use types::{
    BlockSpan, CommitResult, FlipPreview, FoldConfig, FoldDirection, FoldEdge, FoldEntry, FoldOp,
    FoldSegment, HitResult, SegmentKind,
};
