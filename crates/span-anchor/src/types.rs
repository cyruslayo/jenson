use alloc::string::String;
use core_units::{BlockId, Bps};

/// Resilient provenance anchor targeting a single document block and UTF-8 byte range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpanAnchor {
    /// Last known block index.
    pub hint_block: BlockId,
    /// Last known UTF-8 byte range `(start, end)` within `hint_block`.
    pub hint_byte_range: (u32, u32),
    /// FNV-1a 64-bit hash of the source block at anchor creation time.
    pub block_hash: u64,
    /// Exact UTF-8 quote (clamped to `cfg.max_quote_bytes` on char boundary).
    pub quote: String,
    /// Up to `cfg.context_chars` UTF-8 scalar values immediately preceding `quote`.
    pub prefix: String,
    /// Up to `cfg.context_chars` UTF-8 scalar values immediately following `quote`.
    pub suffix: String,
    /// Proportional position of `hint_block` in the document (`0..=10_000` bps).
    pub doc_position_bps: Bps,
}

/// Configuration for anchor creation and resolution.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct AnchorConfig {
    /// Maximum byte length stored for `quote` (default `256`).
    pub max_quote_bytes: usize,
    /// Number of surrounding UTF-8 scalar values captured for `prefix`/`suffix` (default `32`).
    pub context_chars: usize,
    /// Minimum confidence required to resolve instead of returning `Orphaned` (default `Bps(6_500)`).
    pub min_confidence_bps: Bps,
    /// Maximum allowed edit ratio for Tier 4 fuzzy matching (default `Bps(2_500)` = 25%).
    pub max_fuzzy_edit_ratio_bps: Bps,
}

impl Default for AnchorConfig {
    fn default() -> Self {
        Self {
            max_quote_bytes: 256,
            context_chars: 32,
            min_confidence_bps: Bps(6_500),
            max_fuzzy_edit_ratio_bps: Bps(2_500),
        }
    }
}

/// Ordered resolution cascade tier.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ResolutionTier {
    ExactFastPath,
    ExactRelocated,
    NormalizedMatch,
    FuzzyContextMatch,
}

/// Resolved UTF-8 byte span inside a single block.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSpan {
    pub block: BlockId,
    pub byte_start: u32,
    pub byte_end: u32,
}

/// Result of resolving one anchor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnchorResolution {
    Resolved {
        span: ResolvedSpan,
        tier: ResolutionTier,
        confidence: Bps,
        ambiguous: bool,
    },
    Orphaned,
}
