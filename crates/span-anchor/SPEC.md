# `crates/span-anchor` Specification (Resilient Multi-Signal Provenance Anchoring)

> **Crate Tier:** Tier 1 (`#![no_std]`, `#![forbid(unsafe_code)]`, zero floats, zero Rune deps)
> **Pipeline Stage:** Upstream provenance layer (`SpanAnchor` $\rightarrow$ `(BlockId, byte_range)`), which callers project through `reader-pipeline` (`BaseY` $\rightarrow$ `ExpandedY` $\rightarrow$ `ScreenY`)
> **Sources Distilled:**
>
> * *LiquidText: A Flexible, Multitouch Environment to Support Active Reading* (Tashman & Edwards, CHI '11) — bidirectional excerpt links & multi-referent provenance
>
> * W3C Web Annotation Data Model (TextQuoteSelector + TextPositionSelector) adapted for `BlockId`-indexed scientific documents
>
> **Note for Coding Agent:** Verify exact constructor and helper names in `crates/core-units/src/lib.rs` before implementing. Reuse `core-units` types (`BlockId`, `Bps`) directly—never redefine them or introduce `f32`/`f64`.

## 1. Core Purpose & Design Goals

`span-anchor` resolves saved highlights, margin notes, and bidirectional excerpts back to exact UTF-8 byte ranges in a document after edits, block insertions/deletions, or PDF re-ingestion reflows—without ever silently hijacking an unrelated passage.

1. **Single-Block Ownership:** Each `SpanAnchor` targets a single `BlockId` and UTF-8 byte range `(u32, u32)`. Multi-paragraph highlights or *LiquidText* multi-referent comments compose cleanly in callers as `Vec<SpanAnchor>`, keeping `BlockId` ownership 1-to-1 with `doc-fold`, `fluid-gloss`, and `read-wear`.
2. **Deterministic 4-Tier Resolution Cascade:** Evaluates four strictly ordered tiers (`ExactFastPath` $\rightarrow$ `ExactRelocated` $\rightarrow$ `NormalizedMatch` $\rightarrow$ `FuzzyContextMatch`) and stops at the first tier meeting `cfg.min_confidence_bps`, returning `AnchorResolution::Orphaned` (preserving the original quote) rather than guessing below the floor.
3. **Strict UTF-8 Safety:** Every non-orphaned resolution guarantees `block.0 < doc.len()`, `byte_start <= byte_end <= doc[block].len()`, and both offsets satisfy `str::is_char_boundary`.
4. **Zero-Float, `#![no_std]` Determinism:** All similarity scores, edit ratios, and tie-breakers use fixed-point `Bps` (`0..=10_000`) and pure `u64`/`u32` arithmetic.

## 2. Domain Model & Fixed-Point Mathematics

### 2.1 `SpanAnchor` & `AnchorConfig`

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpanAnchor {
    /// Last known block index.
    pub hint_block: BlockId,
    /// Last known UTF-8 byte range `(start, end)` within `hint_block`.
    pub hint_byte_range: (u32, u32),
    /// FNV-1a 64-bit hash of the source block at anchor creation time.
    pub block_hash: u64,
    /// Exact UTF-8 quote (clamped to `cfg.max_quote_bytes` on char boundary).
    pub quote: alloc::string::String,
    /// Up to `cfg.context_chars` UTF-8 scalar values immediately preceding `quote`.
    pub prefix: alloc::string::String,
    /// Up to `cfg.context_chars` UTF-8 scalar values immediately following `quote`.
    pub suffix: alloc::string::String,
    /// Proportional position of `hint_block` in the document (`0..=10_000` bps).
    pub doc_position_bps: Bps,
}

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
```

### 2.2 Pure `#![no_std]` Text Normalizer & Offset Map

Tier 3 (`NormalizedMatch`) and Tier 4 (`FuzzyContextMatch`) normalize text into a canonical ASCII/UTF-8 stream while recording a monotonic offset map `norm_to_raw: Vec<u32>` where `norm_to_raw[i]` is the exact raw UTF-8 byte index in the source block corresponding to normalized byte `i` (plus a trailing sentinel `raw_len` at `norm_to_raw[norm.len()]`):

* Collapse any contiguous Unicode whitespace run (`char::is_whitespace`) into a single ASCII space `' '` (0x20).
* Strip soft hyphens (`'\u{00AD}'`) and hyphen-plus-newline line-break joins (`"-\n"`, `"-\r\n"`).
* Fold ASCII uppercase `A..=Z` to `a..=z`.
* Normalize common typographic punctuation: curly single quotes (`‘`, `’`) $\rightarrow$ `'`, curly double quotes (`“`, `”`) $\rightarrow$ `"`, en/em dashes (`–`, `—`) $\rightarrow$ `-`.
* **Offset-Map Invariant:** For all $i < j \le \text{norm.len()}$, `norm_to_raw[i] <= norm_to_raw[j] <= raw.len()`, and every entry in `norm_to_raw` is a valid `raw.is_char_boundary`.

### 2.3 4-Tier Resolution Cascade

Given `doc: &[&str]` (slice of document block texts), `anchor: &SpanAnchor`, and `cfg: &AnchorConfig`:

| Tier | Confidence (`Bps`) | Rule |
| :--- | :--- | :--- |
| **1. `ExactFastPath`** | `10_000` | If `hint_block < doc.len()`, `hint_byte_range` is in-bounds on valid UTF-8 char boundaries, `doc[hint_block][start..end] == anchor.quote`, AND (`fnv1a64(doc[hint_block]) == anchor.block_hash` OR both `prefix` and `suffix` match verbatim). |
| **2. `ExactRelocated`** | `9_000..=9_999` | Scan all blocks for verbatim occurrences of `anchor.quote`. Score each candidate by context overlap `context_bps` (matching prefix suffix-chars + matching suffix prefix-chars in `0..=10_000` bps) and positional proximity `prox_bps` (`10_000 - |cand_pos_bps - anchor.doc_position_bps|`). Confidence: `9_000 + (context_bps * 8 + prox_bps * 2) / 100` (clamped `9_000..=9_999`). |
| **3. `NormalizedMatch`** | `7_500..=8_999` | Normalize `anchor.quote` and each block; find exact matches in normalized text, map `(norm_start, norm_end)` back through `norm_to_raw` to valid UTF-8 raw byte offsets, and rank by normalized `context_bps` + `prox_bps`. Confidence: `7_500 + (context_bps * 12 + prox_bps * 3) / 100` (clamped `7_500..=8_999`). |
| **4. `FuzzyContextMatch`** | `min_floor..=7_499` | Bounded banded Levenshtein search on normalized text with max edit distance $k = \lfloor \text{norm\_quote\_len} \cdot \text{max\_fuzzy\_edit\_ratio\_bps} / 10{,}000 \rfloor$ (capped to prevent quadratic blowup). Compute `sim_bps = 10_000 - edit_ratio_bps` using branchless bounded quotient extraction (`0..=10_000`). Combine `raw_conf = (sim_bps * 7 + context_bps * 3) / 10`, scaled into `0..=7_499`. Accept iff `raw_conf >= cfg.min_confidence_bps`; otherwise return `Orphaned`. |

* **Ambiguity Detection:** Within the winning tier (Tiers 2–4), if two or more distinct candidates achieve the exact same top confidence score, break ties deterministically by smallest `(abs_diff(cand_pos_bps, doc_position_bps), block_index, byte_start)` and set `ambiguous: true`.
* **Empty Quote Guard:** Creating or resolving an anchor with an empty `quote` returns `AnchorResolution::Orphaned` (never matches everything at offset `0`).

## 3. Narrow-Waist Rust API Contract

```rust
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ResolutionTier {
    ExactFastPath,
    ExactRelocated,
    NormalizedMatch,
    FuzzyContextMatch,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSpan {
    pub block: BlockId,
    pub byte_start: u32,
    pub byte_end: u32,
}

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
```

### Mandatory Public Functions

* `fnv1a64(bytes: &[u8]) -> u64` — Pure `#![no_std]` deterministic 64-bit FNV-1a hash.
* `clamp_char_boundary_floor(s: &str, byte_idx: usize) -> usize` / `clamp_char_boundary_ceil(s: &str, byte_idx: usize) -> usize` — Never panics for any `byte_idx: usize`.
* `create_anchor(doc: &[&str], block: BlockId, byte_start: usize, byte_end: usize, cfg: &AnchorConfig) -> Option<SpanAnchor>` — Clamps offsets safely to UTF-8 char boundaries, captures `quote`, `prefix`, `suffix`, `block_hash`, and `doc_position_bps`; returns `None` if `block` is out of bounds or the clamped quote is empty.
* `resolve_anchor(doc: &[&str], anchor: &SpanAnchor, cfg: &AnchorConfig) -> AnchorResolution`
* `resolve_batch(doc: &[&str], anchors: &[SpanAnchor], cfg: &AnchorConfig) -> alloc::vec::Vec<AnchorResolution>`
* `normalize_with_map(raw: &str) -> (alloc::string::String, alloc::vec::Vec<u32>)` — Exposed for direct testing and Kani verification.
* `combine_fuzzy_confidence(edit_dist: u32, quote_len: u32, context_bps: Bps, max_ratio_bps: Bps, min_floor_bps: Bps) -> Option<Bps>` — Pure branchless bounded-quotient combiner shared by production and Kani.

## 4. Formal Verification & Property-Test Contract

Follow `AGENTS.md`'s proven **Kani vs. `bolero` split**:

* **Kani** proves UTF-8 char-boundary safety, exact fast-path round-trip, normalizer offset-map monotonicity/validity, and overflow-free bounded-quotient confidence combining. Use **branchless bounded quotient extraction** (no `u128` division loops), `with_capacity(N)`, tight `#[kani::unwind(...)]`, and loop-free `match` post-checks. Keep core inputs genuinely `kani::any()` symbolic.
* **`bolero`** proves edit-perturbation resilience, multi-byte UTF-8 safety, duplicate disambiguation, normalization equivalence, independent DP Levenshtein oracle equivalence, anti-hijacking orphan guarantees, and determinism.

### Required `bolero` Property Tests

1. **Exact Round-Trip & Block Shift Invariance:** Creating an anchor on any valid non-empty UTF-8 slice and inserting/deleting/reordering surrounding blocks resolves to the exact new `(block, byte_start, byte_end)` via `ExactRelocated` (`>= 9_000 bps`).
2. **Multi-Byte UTF-8 Safety:** Arbitrary strings containing Greek math symbols ($\alpha, \theta, \sum$), CJK characters, emoji, and combining marks never panic in `create_anchor`, `normalize_with_map`, or `resolve_anchor`, and every `ResolvedSpan` lands on valid `is_char_boundary` offsets.
3. **Duplicate-Quote Disambiguation:** When the same quote appears in two blocks with distinct surrounding context, `resolve_anchor` selects the matching-context occurrence with `ambiguous == false`.
4. **Normalization Resilience:** Perturbing whitespace runs, ASCII casing, soft hyphens, line-break hyphens, and curly quotes/dashes resolves via `NormalizedMatch` (`7_500..=8_999 bps`) with exact raw UTF-8 span bounds.
5. **Random Edit Perturbation:** Applying $\le 20\%$ random character substitutions/insertions/deletions inside a quote with intact context resolves via `FuzzyContextMatch` (`>= min_confidence_bps`).
6. **Differential Levenshtein Oracle:** The bounded banded edit-distance helper matches an independent textbook DP Levenshtein implementation whenever true distance $\le k$, and rejects whenever true distance $> k$.
7. **Anti-Hijacking Orphan Guarantee:** Resolving an anchor against a completely unrelated document returns `AnchorResolution::Orphaned` (never silently matches below `min_confidence_bps`).
8. **Bit-for-Bit Determinism:** Repeated calls to `resolve_anchor` on identical inputs produce identical `AnchorResolution` values.

### Required `#[kani::proof]` Harnesses (Target `< 20s` each)

1. **`kani_utf8_char_boundary_clamp_safe`:** Symbolic `byte_idx: usize` over a multi-byte UTF-8 test string (1-, 2-, 3-, and 4-byte UTF-8 scalars) $\rightarrow$ proves `clamp_char_boundary_floor` and `clamp_char_boundary_ceil` never panic, stay `<= s.len()`, satisfy `s.is_char_boundary`, and preserve `floor <= ceil`.
2. **`kani_exact_fast_path_roundtrip_sound`:** Symbolic ASCII bytes `[u8; 6]` and symbolic valid `(start, end)` with `start < end <= 6` $\rightarrow$ proves `create_anchor` + `resolve_anchor` returns `ExactFastPath` at `Bps(10_000)` with identical `(byte_start, byte_end)`.
3. **`kani_normalizer_offset_map_monotonic_and_valid`:** Symbolic 6-byte ASCII/whitespace/hyphen buffer $\rightarrow$ proves `normalize_with_map` never panics, emits `map.len() == norm.len() + 1`, is monotonically non-decreasing (`map[i] <= map[i + 1] <= raw.len()`), and every mapped offset is a valid UTF-8 char boundary.
4. **`kani_confidence_combiner_in_bounds`:** Symbolic `edit_dist: u32`, `quote_len: u32`, `context_raw: u16`, `max_ratio_raw: u16`, `min_floor_raw: u16` $\rightarrow$ proves `combine_fuzzy_confidence` never overflows/panics, returns `None` if `quote_len == 0` or edit ratio exceeds `max_ratio_bps` or result `< min_floor_bps`, and otherwise returns `Some(c)` with `min_floor_bps <= c <= 7_499`.

## 5. Out-of-Scope Guardrails

`crates/span-anchor` MUST NEVER:

* Import `std`, `rune`, any float (`f32`/`f64`), regex crates, or Unicode-segmentation crates.
* Depend on `doc-fold`, `fluid-gloss`, `read-wear`, or `reader-pipeline`.
* Persist anchors to disk or SQLite (belongs to Tier 2 `vault-store`).
* Silently return a match below `cfg.min_confidence_bps` (always return `Orphaned`).