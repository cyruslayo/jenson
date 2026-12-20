#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod cite;
mod layout;
mod ops;
mod scope;
mod types;

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod proofs;

pub use cite::{CiteSignal, CiteTier, cite_tier};
pub use core_units::{BaseY, BlockId, Bps, ExpandedY, GlossId, Millis, SubPx, SymbolId};
pub use doc_fold::BlockSpan;
pub use layout::{GlossHit, GlossLayout, PlacedGloss, ResolvedPlacement};
pub use ops::{GlossCommitResult, GlossState, UnravelResult};
pub use scope::{ScopedDef, resolve_scoped_def};
pub use types::{
    BaseBlockSpan, GlossConfig, GlossEntry, GlossOp, GradientStage, PlacementPreference,
};

pub const MAX_UNRAVEL_DEPTH: u8 = 2;
