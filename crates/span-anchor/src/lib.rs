#![no_std]
#![forbid(unsafe_code)]

//! Resilient multi-signal provenance anchoring (`SpanAnchor` -> `(BlockId, byte_range)`).

extern crate alloc;

mod anchor;
mod fuzzy;
mod normalize;
mod types;

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod proofs;

pub use core_units::{BlockId, Bps};

pub use anchor::{create_anchor, resolve_anchor, resolve_batch};
pub use fuzzy::{bounded_banded_levenshtein, combine_fuzzy_confidence};
pub use normalize::{
    clamp_char_boundary_ceil, clamp_char_boundary_floor, fnv1a64, normalize_with_map,
};
pub use types::{AnchorConfig, AnchorResolution, ResolutionTier, ResolvedSpan, SpanAnchor};
