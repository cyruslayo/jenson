# `crates/reader-pipeline` Specification (Stage 2: Unified Tier 1 Document Pipeline)

> **Crate Tier:** Tier 1 (`#![no_std]`, `#![forbid(unsafe_code)]`, zero floats, zero Rune deps)
> **Pipeline Stage:** Unifies all four Tier 1 primitives—`fluid-gloss` (`BaseY` $\rightarrow$ `ExpandedY`), `doc-fold` (`ExpandedY` $\rightarrow$ `ScreenY`), `read-wear` (GP-TSM opacity, patina, scrollbar marks, wear-driven folding), and `span-anchor` (resilient provenance resolution & `ScreenY` highlight projection)—into a single cycle-free DAG.
> **Dependencies:** `core-units`, `fluid-gloss`, `doc-fold`, `read-wear`, `span-anchor`
>
> **Note for Coding Agent:** Stage 1 (`BaseY` $\rightarrow$ `ExpandedY` $\rightarrow$ `ScreenY`, absorbed anchor spans, `MarginStacker`, and its 3 Kani harnesses) is already implemented and verified on `main`. Extend `crates/reader-pipeline` additively without breaking any Stage 1 invariants or regressing `kani_composed_focus_body_roundtrip_exact`'s runtime. Reuse existing types from `core-units`, `fluid-gloss`, `doc-fold`, `read-wear`, and `span-anchor` directly.

## 1. Core Purpose & Stage 2 Composition Architecture

Stage 2 completes the Tier 1 reading kernel and locks down the exact read-only data contract that Tier 2 (`doc-ingest`, `vault-store`) will feed into the reader.

It layers `read-wear` and `span-anchor` onto Stage 1's proven geometric spine without introducing layout cycles:

```text
BaseBlocks + RawBlockText + SpanAnchors
   │
   ├──► [span-anchor]   resolve_batch ──► ResolvedSpan (BlockId, byte_range) | Orphaned
   │
   ├──► [fluid-gloss]   BaseY ──────────► ExpandedY (interline + margin candidates)
   │                                           │
   │                                   (Absorbed Anchor Spans)
   │                                           ▼
   ├──► [doc-fold]      ExpandedY ──────► ScreenY (Focus bands + Fold spines)
   │                                           │
   │                                   (MarginStacker in ScreenY -> DimOverlay)
   │                                           │
   └──► [read-wear]     BlockId ────────► Per-block Opacity/Patina (Bps)
                                               │
                                               ├──► ScrollbarMarks projected in ScreenY
                                               └──► high_interest_targets() ──► FoldOp::AggregateTargets
```

### Four Stage 2 Invariants

1. **Strict Geometric Orthogonality:** Neither `read-wear` nor `span-anchor` ever mutates `BaseY` or `ExpandedY` block heights. Every Stage 1 coordinate projection (`base_to_screen`, `screen_to_base`, `hit_margin`) remains bit-for-bit identical regardless of wear state, opacity modulation, or active highlights.
2. **Screen-Space Scrollbar Projection:** `read-wear`'s scrollbar histogram marks project from the materialized `ScreenY` block spans (using `fold_layout`'s `total_screen_h`) so scrollbar wear ticks stay aligned with the *currently folded* document geometry.
3. **Fold-Aware Provenance Highlights:** Resolved `SpanAnchor`s whose target `block` sits in a `Focus` segment project to a `ScreenAnchorHighlight` carrying the block's exact `ScreenY` band (`y0`, `height`) and UTF-8 `(byte_start, byte_end)`. Anchors whose target `block` sits inside an active `Fold` (`current_bps > 0`) are suppressed from the body lane and counted in that spine's `folded_anchor_count`. Anchors that fail `span-anchor`'s confidence floor surface in `orphaned_anchors` with their original `quote` preserved.
4. **Unified Virtual Clock & Wear-Driven Folding:**
   * `PipelineState::step(dt: Millis) -> bool` advances all three animated state machines non-short-circuiting: `gloss_anim | fold_anim | wear_anim`.
   * `PipelineOp::FoldToHighInterest { threshold_bps }` queries `wear.high_interest_targets(threshold_bps)` and commits `doc_fold::FoldOp::AggregateTargets` in a single atomic operation, returning the unified stationary `scroll_delta`.

## 2. Domain Model & Fixed-Point Mathematics

All coordinates, opacities, wear levels, and confidence scores operate strictly in `core-units` fixed-point types (`SubPx`, `Bps`, `Millis`, `BaseY`, `ExpandedY`, `ScreenY`, `BlockId`, `FoldId`, `GlossId`).

### 2.1 Unified Configuration

```rust
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PipelineConfig {
    pub gloss: fluid_gloss::GlossConfig,
    pub fold: doc_fold::FoldConfig,
    pub wear: read_wear::WearConfig,
    pub anchor: span_anchor::AnchorConfig,
    /// Scrollbar overview track height in SubPx (0 disables scrollbar mark emission).
    pub scrollbar_track_height: SubPx,
    /// Minimum visible height of a scrollbar wear mark in SubPx.
    pub scrollbar_min_mark_height: SubPx,
}
```

### 2.2 Screen-Space Scrollbar Mark Projection

For each block $k \in [0, N)$:

* Compute its projected screen span `(screen_y0_k, screen_h_k)` directly from `fold_layout` (for `Focus` blocks, exact 1:1 `block_h_k`; for blocks inside a `Fold` segment, their proportional compressed slice inside the fold spine).
* Pass these `ScreenY` spans, `total_doc_h = fold_layout.total_screen_h`, `cfg.scrollbar_track_height`, and `cfg.scrollbar_min_mark_height` into `wear.scrollbar_marks(...)`.
* **Bounds Invariant:** Every emitted `ScrollbarMark` satisfies $0 \le y_0$ and $y_0 + h \le \text{cfg.scrollbar\_track\_height}$.

### 2.3 Anchor Resolution & Fold-Aware Highlight Projection

Given caller-supplied `doc_texts: &[&str]` (`doc_texts.len() == blocks.len()`) and `anchors: &[AnchorEntry]` (where `AnchorEntry { id: AnchorId, anchor: SpanAnchor }`):

1. Resolve each entry via `span_anchor::resolve_anchor(doc_texts, &entry.anchor, &cfg.anchor)`.
2. Partition results deterministically:
   * **`AnchorResolution::Orphaned`:** Emit `OrphanedAnchor { id: entry.id, quote: entry.anchor.quote.clone() }`.
   * **`AnchorResolution::Resolved { span, tier, confidence, ambiguous }`:**
     * Check whether `span.block.0` belongs to a `Focus` segment or an active `Fold` segment (`current_bps > 0`).
     * If inside an active `Fold`: increment `folded_anchor_count` on that fold spine's `FoldSpineSummary` and omit from active body highlights.
     * If in a `Focus` segment: project `block_screen_y0 = fold_layout.expanded_to_screen(gloss_layout.expanded_blocks[span.block.0].y0)` and emit:
       ```rust
       ScreenAnchorHighlight {
           id: entry.id,
           block: span.block,
           byte_start: span.byte_start,
           byte_end: span.byte_end,
           block_y0: block_screen_y0,
           block_height: blocks[span.block.0].height,
           tier,
           confidence,
           ambiguous,
       }
       ```

### 2.4 Extended `FoldSpineSummary`

Stage 1's `FoldSpineSummary` gains `folded_anchor_count: u32` alongside `folded_gloss_count: u32`:

```rust
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FoldSpineSummary {
    pub fold_id: FoldId,
    pub folded_gloss_count: u32,
    pub folded_anchor_count: u32,
}
```

**Conservation Invariant:**
$$\sum_{\text{spines}} \text{folded\_anchor\_count} + |\text{active\_highlights}| + |\text{orphaned\_anchors}| = |\text{input\_anchors}|$$

## 3. Narrow-Waist Rust API Contract

### 3.1 New & Extended Types

```rust
/// Stable caller-assigned identifier for a saved provenance anchor.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnchorId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnchorEntry {
    pub id: AnchorId,
    pub anchor: span_anchor::SpanAnchor,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScreenAnchorHighlight {
    pub id: AnchorId,
    pub block: BlockId,
    pub byte_start: u32,
    pub byte_end: u32,
    pub block_y0: ScreenY,
    pub block_height: SubPx,
    pub tier: span_anchor::ResolutionTier,
    pub confidence: Bps,
    pub ambiguous: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrphanedAnchor {
    pub id: AnchorId,
    pub quote: alloc::string::String,
}
```

### 3.2 Extended `PipelineOp`

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PipelineOp {
    Gloss(fluid_gloss::GlossOp),
    Fold(doc_fold::FoldOp),
    Wear(read_wear::WearOp),
    /// Fold away all blocks below `threshold_bps` interest (max of saliency, read wear, edit wear).
    FoldToHighInterest {
        threshold_bps: Bps,
        margin_blocks: usize,
    },
    /// Atomic batch across gloss, fold, and wear in a single commit.
    Batch {
        gloss: Option<fluid_gloss::GlossOp>,
        fold: Option<doc_fold::FoldOp>,
        wear: Option<read_wear::WearOp>,
    },
}
```

### 3.3 Extended `PipelineState` & `PipelineLayout` Methods

* `PipelineState::new(block_count: usize, wear_cfg: read_wear::WearConfig) -> Self` (keep a Stage 1 compatibility helper or update call sites cleanly).
* `PipelineState::step(&mut self, dt: Millis) -> bool` — Non-short-circuiting `g_anim | f_anim | w_anim`.
* `PipelineState::layout_with_anchors(&self, blocks: &[BaseBlockSpan], doc_texts: &[&str], anchors: &[AnchorEntry], cfg: &PipelineConfig) -> PipelineLayout` — Materializes Stage 1 geometry + `block_styles: Vec<BlockVisualStyle>` + `scrollbar_marks: Vec<ScrollbarMark>` + `highlights: Vec<ScreenAnchorHighlight>` + `orphaned_anchors: Vec<OrphanedAnchor>` + updated `spine_summaries`.
* `PipelineState::layout(&self, blocks: &[BaseBlockSpan], cfg: &PipelineConfig) -> PipelineLayout` — Convenience wrapper passing empty `doc_texts`/`anchors` (preserves Stage 1 ergonomics).
* `PipelineLayout::block_style(&self, block_index: usize) -> Option<read_wear::BlockVisualStyle>`
* `PipelineLayout::highlights_for_block(&self, block: BlockId) -> impl Iterator<Item = &ScreenAnchorHighlight>`

## 4. Formal Verification & Property-Test Contract

Follow `AGENTS.md`'s proven **Kani vs. `bolero` split**:

* Keep all **3 Stage 1 Kani harnesses** intact and passing.
* Add **2 new fast Stage 2 Kani harnesses** (target `< 15s` each) using streaming/stateless helpers over small stack arrays `[T; N]` with genuinely `kani::any()` symbolic inputs (no hardcoded template switches, no double-call symbolic division).
* Cover full multi-primitive interactions in **`bolero`**.

### Required New `bolero` Property Tests (Stage 2)

1. **Geometric Orthogonality of `read-wear`:** Applying arbitrary `WearOp` sequences (`SetSaliency`, `RecordDwell`, `RecordEdit`, `SetFocus`, `SetModulationStrength`) leaves `base_to_screen(y)` and `screen_to_base(y)` bit-for-bit identical for every coordinate.
2. **Anchor Partition Conservation:** For any document, arbitrary folds, and arbitrary anchor list, `sum(spine.folded_anchor_count) + highlights.len() + orphaned_anchors.len() == anchors.len()`, and no `ScreenAnchorHighlight` ever targets a block inside an active `Fold` (`current_bps > 0`).
3. **Legible Floor Under Composition:** Across arbitrary `GlossOp`, `FoldOp`, and `WearOp` sequences, every `BlockVisualStyle::opacity_bps` satisfies `HARD_MIN_OPACITY_BPS <= opacity_bps <= 10_000`.
4. **Screen-Space Scrollbar Bounds:** Across arbitrary folds and wear states, every `ScrollbarMark` satisfies `0 <= y0` and `y0 + height <= cfg.scrollbar_track_height`.
5. **Wear-Driven `FoldToHighInterest` Target Preservation:** After `PipelineOp::FoldToHighInterest { threshold_bps, margin_blocks }`, every block $k$ with `max(saliency, read_wear, edit_wear) >= threshold_bps` sits in a `Focus` segment (never folded away).
6. **Three-Way Non-Short-Circuiting `step(dt)`:** When gloss, fold, and wear are all animating simultaneously, repeated `step(dt)` converges all three to settled state and returns `false` once all three finish.

### Required New `#[kani::proof]` Harnesses (Target `< 15s` each)

1. **`kani_anchor_partition_conservation`:** Pure streaming partition helper `classify_resolved_anchor(is_resolved: bool, is_folded: bool, fold_slot: usize)` over 2 symbolic anchor outcomes (`kani::any::<bool>()` for resolved/folded states) $\rightarrow$ proves exact conservation `active + folded + orphaned == total` and zero active highlights on folded blocks, with loop-free post-checks.
2. **`kani_stage2_wear_preserves_screen_projection`:** Grounded 3-block geometry with symbolic `saliency_raw: u16`, `modulation_raw: u16`, `is_focused: bool`, and symbolic query `y: BaseY` $\rightarrow$ proves applying `WearOp` leaves `base_to_screen(y)` identical while keeping `opacity_bps >= HARD_MIN_OPACITY_BPS`.

## 5. Out-of-Scope Guardrails

`crates/reader-pipeline` (Stage 2) MUST NEVER:

* Import `std`, `rune`, any float (`f32`/`f64`), or any I/O / persistence crate.
* Mutate `BaseY` or `ExpandedY` heights from `read-wear` or `span-anchor`.
* Perform PDF parsing, SQLite persistence, or Tantivy indexing (belongs to Tier 2 `crates-io`).

## 6. Upgraded Rune `--scene pipeline` Verification Rubric

Upgrade `apps/reader/src/scenes/pipeline.rs` (keeping `pipe_01`–`pipe_05` passing) and add **3 Stage 2 integrated captures** (`pipe_06`–`pipe_08`) exercising all four Tier 1 crates together on `verification/fixtures/pipeline_fixture.md` (with pre-annotated GP-TSM saliency tiers and 3 saved `SpanAnchor` highlights):

| Scenario / State | Capture / Trigger | Visual & `--tree` Acceptance Checks |
| :--- | :--- | :--- |
| **1–5. Stage 1 Regression Captures** | `pipe_01_quiet` .. `pipe_05_anim` | All 5 Stage 1 captures remain clean with zero regressions. |
| **6. Unified Active Reading** | `pipe_06_unified.png` / `.tree.json` | GP-TSM modulation active ($\ge 35\%$ floor) + dwell/edit scrollbar marks aligned to folded `ScreenY` + open interline gloss + active `SpanAnchor` highlight on a `Focus` block + `0 px` layout shift from wear. |
| **7. Wear-Driven `FoldToHighInterest`** | `pipe_07_wear_fold.png` / `.tree.json` | Triggering `FoldToHighInterest` collapses low-interest blocks into fold spines while keeping high-saliency/worn blocks in 1:1 `Focus` bands; fold spine displays both `folded_gloss_count` and `folded_anchor_count` badges when applicable. |
| **8. Edit-Resilient Anchor & Orphan Preservation** | `pipe_08_anchor_drift.png` / `.tree.json` | Simulate a live block edit (typo + whitespace reflow on one anchored block; deletion of another anchored block's sentence): surviving anchor stays highlighted via `NormalizedMatch`/`FuzzyContextMatch` with confidence badge, while deleted anchor surfaces cleanly in an `Orphaned Excerpts` panel without panicking or hijacking another block. |