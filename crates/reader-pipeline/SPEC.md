# `crates/reader-pipeline` Specification (Stage 1: Composed `BaseY` $\rightarrow$ `ExpandedY` $\rightarrow$ `ScreenY`)

> **Crate Tier:** Tier 1 (`#![no_std]`, `#![forbid(unsafe_code)]`, zero floats, zero Rune deps)
> **Pipeline Stage:** Composes `fluid-gloss` (`BaseY` $\rightarrow$ `ExpandedY`) + `doc-fold` (`ExpandedY` $\rightarrow$ `ScreenY`) into a single cycle-free layout DAG
> **Dependencies:** `core-units`, `fluid-gloss`, `doc-fold`
>
> **Note for Coding Agent:** Verify exact public types, constructors, and helper signatures in `crates/core-units`, `crates/fluid-gloss`, and `crates/doc-fold` before implementing. Reuse existing types directly—never redefine coordinate newtypes or introduce `f32`/`f64`.

## 1. Core Purpose & Composition Architecture

`reader-pipeline` is the single-pass geometric coordinator that composes **`fluid-gloss`** and **`doc-fold`** without layout cycles, orphaned cards, or index drift.

It enforces three core composition rules:

1. **Absorbed Anchor Spans (`ExpandedY` $\rightarrow$ `doc-fold` Bridge):**
   Each document block $k$ maps 1-to-1 to a single contiguous `doc_fold::BlockSpan` whose height absorbs any trailing `Interline` gloss attached to block $k$:
   $$\text{span\_h}_k = \text{block\_h}_k + \text{trailing\_interline\_h}_k$$
   - Preserves a strict 1-to-1 correspondence between document block indices and `doc-fold` indices.
   - Opening or closing an interline gloss never shifts `FoldOp::CollapseRange` or `AggregateTargets` block indices.
   - Folding across block $k$ automatically collapses its attached interline gloss with zero orphaned cards.

2. **Cycle-Free `ScreenY` Margin Re-Stacking:**
   - Any margin card whose `anchor_block` sits inside a `Fold` segment (`current_bps > 0`) is suppressed from the margin lane and counted in that fold spine's `folded_gloss_count` summary—preventing detached cards from floating over compressed prose.
   - Surviving `Focus`-band margin cards project their anchor `ExpandedY` $\rightarrow$ `ScreenY` via `doc-fold`, then run a deterministic greedy non-overlapping margin stacker in `ScreenY`.
   - If folding pulls two distant `Focus`-band margin cards so close that `ScreenY` drift exceeds `cfg.gloss.max_margin_drift`, the overflowing card degrades **strictly in-place to `DimOverlay`** (zero `ExpandedY` height change) instead of bouncing back to `Interline`.
   - This guarantees a single-pass DAG (`BaseY` $\rightarrow$ `ExpandedY` $\rightarrow$ `ScreenY` $\rightarrow$ `MarginStack(ScreenY)` $\rightarrow$ `DimOverlay`) with $O(N)$ termination and zero layout oscillation.

3. **Unified Projection, Hit-Testing, Scroll Anchoring & Virtual Clock:**
   - Single `step(dt: Millis) -> bool` advances both `GlossState` and `FoldState` on one deterministic virtual clock.
   - Single `commit(..., anchor_block: Option<BlockId>)` returns one `scroll_delta: SubPx` keeping the reader's gaze block stationary across simultaneous interline expansions and space folds.

---

## 2. Domain Model & Fixed-Point Mathematics

All layout math operates strictly in `i64` / `i128` fixed-point units from `core-units` (`SubPx`, `Bps`, `Millis`, `BaseY`, `ExpandedY`, `ScreenY`, `BlockId`, `FoldId`, `GlossId`).

### 2.1 Absorbed Block-Span Construction

Given base blocks `blocks: &[BaseBlockSpan]` and a `GlossLayout` produced by `fluid_gloss::GlossState::layout(blocks, &cfg.gloss)`:

- For each block index $k \in [0, N)$:
  - `y0_k = gloss_layout.expanded_blocks[k].y0` (`ExpandedY`).
  - Let $\Delta_k$ be the total animated height of all `Interline` glosses anchored at block $k$ (equivalently, for $k + 1 < N$, `gloss_layout.expanded_blocks[k + 1].y0 - (y0_k + blocks[k].height)`, and for $k = N - 1$, `gloss_layout.total_expanded_h - (y0_k + blocks[k].height)`).
  - Absorbed span height: `span_h_k = blocks[k].height + Delta_k`.
  - Contiguity invariant: `y0_k + span_h_k == y0_{k+1}` for all $k + 1 < N$, and `y0_{N-1} + span_h_{N-1} == gloss_layout.total_expanded_h`.

These absorbed `doc_fold::BlockSpan`s are passed directly into `FoldState::layout(&absorbed_spans, &cfg.fold)`.

### 2.2 Post-Fold Margin Lane & `DimOverlay` Degradation

Let `fold_layout` be the materialized `FoldLayout`.

1. **Folded-Anchor Suppression:**
   - Determine for each block $k$ whether it belongs to a `SegmentKind::Focus` or a `SegmentKind::Fold { id, current_bps, .. }` with `current_bps > 0`.
   - For each active margin-placed card from `gloss_layout`:
     - If its `anchor_block` is inside an active `Fold` (`current_bps > 0`), increment `folded_gloss_count` on that fold spine and omit the card from the margin lane.
     - Otherwise, project its anchor `ideal_screen_y = fold_layout.expanded_to_screen(gloss_layout.expanded_blocks[anchor_block].y0)`.

2. **Greedy `ScreenY` Margin Stacker:**
   - Sort surviving margin cards deterministically by `(ideal_screen_y, anchor_block, gloss_id)`.
   - Track `cursor_y: ScreenY` (initially `ScreenY(0)` or `i64::MIN` before the first placed card).
   - For each card with animated height $h$:
     - `slot_y = if first { ideal_screen_y } else { max(ideal_screen_y, cursor_y) }`.
     - If `slot_y - ideal_screen_y <= cfg.gloss.max_margin_drift`:
       - Emit `ScreenGlossPlacement::Margin { id, anchor_block, y0: slot_y, height: h }`.
       - Set `cursor_y = slot_y + h + cfg.gloss.margin_gap`.
     - Else:
       - Emit `ScreenGlossPlacement::DimOverlay { id, anchor_block, anchor_y0: ideal_screen_y, height: h }` (does **not** advance `cursor_y` and does **not** alter `ExpandedY`).

3. **Interline & Pre-Existing Overlay Cards:**
   - `Interline` cards whose `anchor_block` is in a `Focus` segment project directly via `fold_layout.expanded_to_screen(card.y0)` with exact 1:1 height (`card.height`).
   - `Interline` cards whose `anchor_block` is inside an active `Fold` (`current_bps > 0`) are suppressed from normal rendering and counted in that fold spine's `folded_gloss_count`.
   - Pre-existing `DimOverlay` cards from `gloss_layout` (e.g., `ForceOverlay`) project their `anchor_y0` to `ScreenY` if in a `Focus` segment, or suppress if their anchor is folded.

### 2.3 Composed Forward & Reverse Coordinate Projection

- **Forward (`base_to_screen(&self, y: BaseY) -> ScreenY`):**
  $$\text{screen\_y} = \text{fold\_layout.expanded\_to\_screen}\big(\text{gloss\_layout.base\_to\_expanded}(y)\big)$$
- **Reverse (`screen_to_base(&self, y: ScreenY) -> PipelineHit`):**
  1. Query `fold_layout.screen_to_expanded(y)`:
     - `HitResult::OutOfBounds` $\rightarrow$ `PipelineHit::OutOfBounds`.
     - `HitResult::Fold { id, page_index, total_pages, doc_y }` $\rightarrow$ `PipelineHit::FoldSpine { fold_id: id, page_index, total_pages, expanded_y: doc_y, folded_gloss_count }`.
     - `HitResult::Focus { doc_y, .. }` $\rightarrow$ query `gloss_layout.expanded_to_base(doc_y)`:
       - `GlossHit::Block { block_index, base_y }` $\rightarrow$ `PipelineHit::BlockBody { block_index, base_y }`.
       - `GlossHit::InterlineGloss { id, anchor_block, local_y }` $\rightarrow$ `PipelineHit::InterlineGloss { gloss_id: id, anchor_block, local_y }`.
       - `GlossHit::OutOfBounds` $\rightarrow$ `PipelineHit::OutOfBounds`.
- **Margin Hit (`hit_margin(&self, y: ScreenY) -> Option<GlossId>`):**
  - Checks placed `ScreenGlossPlacement::Margin` cards for `y0 <= y < y0 + height`.

---

## 3. Narrow-Waist Rust API Contract

```rust
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PipelineConfig {
    pub gloss: fluid_gloss::GlossConfig,
    pub fold: doc_fold::FoldConfig,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PipelineOp {
    Gloss(fluid_gloss::GlossOp),
    Fold(doc_fold::FoldOp),
    /// Atomic batch (e.g., open a gloss and fold intervening context in one commit).
    Batch {
        gloss: Option<fluid_gloss::GlossOp>,
        fold: Option<doc_fold::FoldOp>,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScreenGlossPlacement {
    Margin { id: GlossId, anchor_block: usize, y0: ScreenY, height: SubPx },
    Interline { id: GlossId, anchor_block: usize, y0: ScreenY, height: SubPx },
    DimOverlay { id: GlossId, anchor_block: usize, anchor_y0: ScreenY, height: SubPx },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FoldSpineSummary {
    pub fold_id: FoldId,
    pub folded_gloss_count: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PipelineHit {
    BlockBody { block_index: usize, base_y: BaseY },
    InterlineGloss { gloss_id: GlossId, anchor_block: usize, local_y: SubPx },
    FoldSpine {
        fold_id: FoldId,
        page_index: u32,
        total_pages: u32,
        expanded_y: ExpandedY,
        folded_gloss_count: u32,
    },
    OutOfBounds,
}
```

### Mandatory Methods on `PipelineState` & `PipelineLayout`

- `PipelineState::new() -> Self` / `with_capacity(gloss_cap: usize, fold_cap: usize) -> Self`
- `PipelineState::preview(&self, blocks: &[BaseBlockSpan], cfg: &PipelineConfig, op: &PipelineOp) -> PipelineLayout` — Pure non-mutating feedforward preview.
- `PipelineState::commit(&mut self, blocks: &[BaseBlockSpan], cfg: &PipelineConfig, op: PipelineOp, anchor_block: Option<BlockId>) -> PipelineCommitResult` — Mutates `gloss` and/or `fold`, computes `scroll_delta: SubPx` from `after_screen_y(anchor) - before_screen_y(anchor)`, and returns any gloss depth-limit or fold metadata.
- `PipelineState::step(&mut self, dt: Millis) -> bool` — Ticks both `gloss.step(dt)` and `fold.step(dt)` (non-short-circuiting `g_active | f_active` so both always advance!).
- `PipelineState::layout(&self, blocks: &[BaseBlockSpan], cfg: &PipelineConfig) -> PipelineLayout`
- `PipelineLayout::base_to_screen(&self, y: BaseY) -> ScreenY`
- `PipelineLayout::screen_to_base(&self, y: ScreenY) -> PipelineHit`
- `PipelineLayout::hit_margin(&self, y: ScreenY) -> Option<GlossId>`
- `PipelineLayout::hover_flip(&self, y: ScreenY) -> Option<doc_fold::FlipPreview>`

---

## 4. Formal Verification & Property-Test Contract

Follow `AGENTS.md`'s proven **Kani vs. `bolero` split**:

- **Kani** proves contiguous absorbed-span construction, exact composed Focus body bijection, and post-fold `ScreenY` margin non-overlap/degradation. Use **in-place compaction**, `with_capacity(N)`, tight `#[kani::unwind(...)]`, and loop-free `match` post-checks. Keep the core checked inputs (`BaseY` query, card heights) `kani::any()` symbolic; do **not** write double-call symbolic division harnesses in Kani.
- **`bolero`** proves global `BaseY` $\rightarrow$ `ScreenY` monotonicity, full-domain Focus body bijection, folded-anchor gloss suppression, post-fold margin separation, stationary `scroll_delta` stability, preview purity, and unified animation convergence.

### Required `bolero` Property Tests

1. **Absorbed-Span Contiguity:** For any valid `blocks` and arbitrary `GlossOp`s, absorbed `BlockSpan`s are contiguous (`y0_k + h_k == y0_{k+1}`), non-negative, and `len() == blocks.len()`.
2. **Global Monotonicity (`BaseY` $\rightarrow$ `ScreenY`):** For all $y_1 \le y_2$ in `[0, total_base_h]`, `base_to_screen(y1) <= base_to_screen(y2)`.
3. **Exact Composed Focus Bijection:** For every $y$ inside a base block $k$ that sits in a `Focus` segment, `screen_to_base(base_to_screen(y))` returns `PipelineHit::BlockBody { block_index: k, base_y }` with `base_y == y`.
4. **Folded-Anchor Gloss Suppression:** No `ScreenGlossPlacement` ever has an `anchor_block` belonging to a `Fold` segment with `current_bps > 0`, and the sum of `folded_gloss_count` across fold spines equals the number of suppressed active glosses.
5. **Post-Fold Margin Separation:** For all placed `ScreenGlossPlacement::Margin` cards sorted by `y0`, `card[i].y0 + card[i].height + cfg.gloss.margin_gap <= card[i + 1].y0` and `card[i].y0 - ideal_screen_y <= cfg.gloss.max_margin_drift`.
6. **Stationary `scroll_delta` Anchor Stability:** After `commit(..., Some(anchor_block))` (when `anchor_block` remains in a `Focus` segment), `before_screen_y + scroll_delta == after_screen_y`.
7. **Preview Purity & Unified Convergence:** `preview()` leaves `PipelineState` bit-for-bit identical; repeated `step(dt)` converges both `gloss` and `fold` and returns `false` once both settle.

### Required `#[kani::proof]` Harnesses (Target `< 30s` each)

1. **`kani_absorbed_spans_contiguous`:** Symbolic block heights + interline gloss height $\rightarrow$ proves absorbed `BlockSpan`s are strictly contiguous, non-overflowing, and sum to `total_expanded_h`.
2. **`kani_composed_focus_body_roundtrip_exact`:** Grounded 3-block geometry with 1 active interline gloss + 1 active fold, symbolic query `y: BaseY` in a Focus block $\rightarrow$ proves `screen_to_base(base_to_screen(y)) == BlockBody { base_y: y }`.
3. **`kani_screen_margin_cards_non_overlapping`:** Two active margin cards anchored above and below a collapsed fold with symbolic card heights `c0, c1` $\rightarrow$ proves surviving `ScreenY` margin cards are strictly non-overlapping (`y0_a + h_a + gap <= y0_b`) or the second cleanly degrades to `DimOverlay`.

---

## 5. Out-of-Scope Guardrails

`crates/reader-pipeline` (Stage 1) MUST NEVER:

- Import `std`, `rune`, any float (`f32`/`f64`), or any font/text-shaping crate.
- Re-run `fluid-gloss` after `doc-fold` (no layout feedback loops—`ScreenY` margin overflow degrades to `DimOverlay`, never back to `Interline`).
- Depend on `read-wear` or `span-anchor` yet (those plug in cleanly in Stage 2).

---

## 6. Rune `--scene pipeline` Verification Rubric

Add `apps/reader/src/scenes/pipeline.rs` (registered as `"pipeline"` in `apps/reader/src/scenes/mod.rs`) using a ~25-block scientific-paper fixture (`verification/fixtures/pipeline_fixture.md`) with scoped symbol definitions and multi-section prose. Verify with `cargo run -p reader -- --scene pipeline ...`:

| Scenario / State | Capture Command / Flags | Visual & `--tree` Acceptance Checks |
| :--- | :--- | :--- |
| **1. Quiet Baseline** | `--snap target/snaps/pipe_01_quiet.png --tree target/snaps/pipe_01_quiet.tree.json --at 0.0` | Clean 1:1 prose; zero fold spines, zero open gloss cards. |
| **2. Interline Above Deep Fold** | Open interline gloss on block 2 + fold blocks `4..=20` (`--snap ...pipe_02_interline_fold.png`) | Block 2's interline card sits 1:1 immediately above block 3 and the fold spine with `0 px` seam overlap; blocks 21..24 sit cleanly below the spine. |
| **3. Post-Fold Margin Collision Resolution** | Open margin cards on block 2 and block 21, then fold `4..=20` (`--snap ...pipe_03_margin_fold.png`) | Both cards project to `ScreenY` and stack cleanly with `>= margin_gap` separation (or second degrades cleanly to `DimOverlay` when drift exceeds threshold); zero overlap in `--tree`. |
| **4. Fold Over Active Gloss** | Open gloss on block 10, then fold `4..=20` (`--snap ...pipe_04_suppressed.png`) | Block 10's gloss card is absent from `--tree`; fold spine displays `folded_gloss_count` badge (`1 gloss hidden`). |
| **5. Simultaneous Gloss + Fold Animation Strip** | `--strip target/snaps/pipe_05_anim.png --frames 6 --fps 30` | Smooth simultaneous interline opening + fold compression across frames with anchor block stationary and zero clipped text. |