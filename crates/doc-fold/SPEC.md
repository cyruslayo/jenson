# `crates/doc-fold` Specification (Mélange + LiquidText + Table Lens)

> **Crate Tier:** Tier 1 (`#![no_std]`, `#![forbid(unsafe_code)]`, zero floats, zero Rune deps)
> **Pipeline Stage:** `ExpandedY` (post-`fluid-gloss`) $\rightarrow$ `ScreenY` (pre-viewport render)
> **Sources Distilled:**
> - *Mélange: Space Folding for Multi-Focus Interaction* (Elmqvist et al., CHI '08)
> - *LiquidText: A Flexible, Multitouch Environment to Support Active Reading* (Tashman & Edwards, CHI '11)
> - *The Table Lens* (Rao & Card, CHI '94)
>
> **Note for Coding Agent:** Verify exact constructor and helper names in `crates/core-units/src/lib.rs` before implementing. Reuse `core-units` types (`SubPx`, `Bps`, `Millis`, `ExpandedY`, `ScreenY`, `BlockId`, `FoldId`) directly—never redefine them or introduce `f32`/`f64`.

---

## 1. Core Purpose & Design Goals

`doc-fold` compresses uninteresting intervening regions of a vertical document so a reader can view **multiple distant passages simultaneously** while preserving document order, surrounding context, and distance awareness.

It unifies four design goals from *Mélange* (**G1–G4**) with *LiquidText*'s active-reading collapse semantics and *Table Lens*'s 1D Degree-of-Interest (DOI) transfer model:

- **G1 — Guaranteed Focus Visibility:** Any pinned focus blocks remain legible at 1:1 scale simultaneously, regardless of how far apart they sit in the document.
- **G2 — Surrounding Context Visibility:** Unfolded focus bands claim as much remaining vertical space as possible around pinned locations.
- **G3 — Intervening Context & Order Preservation:** Visible regions strictly maintain original document order (unlike split panes, which break linear orientation).
- **G4 — Distance Awareness via Fold Pages:** Compressed regions render with discrete **fold pages** (1 fold page $\approx$ 1 viewport height of hidden content), allowing readers to gauge hidden length like estimating book thickness—and flip through hidden pages on hover without losing their place.

### What We Steal vs. Explicitly Drop

| Source Paper | Explicitly Stolen | Explicitly Dropped |
| :--- | :--- | :--- |
| **Mélange** (CHI '08) | 2D screen-space-first layout; sharp/angular fold boundaries; **fold pages** encoding hidden distance (1 page = 1 viewport height); hover page-flipping; click-fold to add focus; double-click fold to unfold & jump | 2D horizontal+vertical folding; 3D perspective projection/foreshortening shaders; independent per-focus zoom depths |
| **LiquidText** (CHI '11) | 1D vertical elastic collapse; **Document-Bound Scroll Model** (folds are part of the document and scroll with it so folds can also hide irrelevant sections); **Indirect Collapse** (hold/pin one region + jump to another collapses the middle); **Highlight/Target Aggregation** with adjustable context margin & directional (above/below) collapse | Multitouch-only hardware assumptions; 2D workspace fisheye lenses (belongs to Slice 2 canvas); excerpts/tethers (belongs to `span-anchor`) |
| **Table Lens** (CHI '94) | 1D **DOI block-pulse $\rightarrow$ piecewise-linear Transfer Function** formalization; **discrete block-boundary snapping** (never slicing a block mid-line into a fold); **Slide** & **Adjust-Zoom** focus manipulation (changing focus span while keeping 1:1 readable scale) | 2D independent X/Y matrix layout (belongs to Slice 2 matrix); graphical bar/swatch cell encodings |

---

## 2. Domain Model & Fixed-Point Mathematics

All layout math operates strictly in `i64` / `i128` fixed-point units from `core-units`:
- `SubPx` (`1/256` px) for vertical coordinates and heights (`ExpandedY`, `ScreenY`).
- `Bps` (`0..=10_000`) for animation/collapse progress (`0` = fully open/unfolded, `10_000` = fully collapsed) and hover ratios.
- `Millis` (`u64`) for deterministic virtual-clock animation steps.

### 2.1 Discrete Block Layout Input (Table Lens Detente)
`doc-fold` never measures fonts or splits lines. The caller provides pre-measured blocks in ascending `ExpandedY` order:

```rust
pub struct BlockSpan {
    pub id: BlockId,
    pub y0: ExpandedY,      // inclusive start
    pub height: SubPx,      // >= 0
}
```

**Canonical Block-Snapping Rule:** Every fold operates over a contiguous inclusive index range of blocks `[start_block, end_block]` (`start_block <= end_block`). Folds **never** start or end inside a block.

### 2.2 Canonical Fold State Invariant
Active folds stored in `FoldSet` are always maintained in **canonical form**:
1. Sorted strictly ascending by `start_block`.
2. Strictly non-overlapping (`folds[i].end_block < folds[i + 1].start_block`).
   - Creating or expanding a fold that overlaps an existing fold merges them into a single canonical fold (preserving the higher collapse `target_bps` and retaining the earlier `FoldId`).
   - Touching folds (`end_block + 1 == next.start_block`) remain distinct unless explicitly merged, so separate collapsed sections can still be unfolded independently.
3. Bounded within `[0, block_count - 1]` (or empty if `block_count == 0`).
4. A fold whose `current_bps == 0` AND `target_bps == 0` is pruned on `step_animation` completion.

### 2.3 Piecewise-Linear Transfer Function (`ExpandedY` $\leftrightarrow$ `ScreenY`)
Following *Table Lens*, the document is partitioned into alternating `Focus` and `Fold` segments covering `[0, total_expanded_h]`:

- **`Focus` segment (`slope = 1:1`):**
  - `screen_h = doc_y1 - doc_y0` (exact 1:1 readable height, zero distortion).
  - Forward: `screen_y = seg.screen_y0 + (doc_y - seg.doc_y0)`.
  - Inverse: `doc_y = seg.doc_y0 + (screen_y - seg.screen_y0)` (exact lossless bijection).
- **`Fold` segment (`compressed`):**
  - Let `raw_h = doc_y1 - doc_y0` ($\ge 0$) and $p = \text{current\_bps}$ ($0 \dots 10{,}000$).
  - Let `collapsed_h` be the target fully-collapsed height computed from **fold pages** (Section 2.4), clamped so `collapsed_h <= raw_h` (a fold can never *expand* a tiny region larger than its unfolded height).
  - Interpolated height using `i128` intermediate math:
    $$\text{screen\_h} = \text{raw\_h} - \left\lfloor \frac{(\text{raw\_h} - \text{collapsed\_h}) \cdot p}{10{,}000} \right\rfloor$$
  - Forward projection inside a `Fold` segment (`raw_h > 0`):
    $$\text{screen\_y} = \text{seg.screen\_y0} + \left\lfloor \frac{(\text{doc\_y} - \text{seg.doc\_y0}) \cdot \text{screen\_h}}{\text{raw\_h}} \right\rfloor$$
  - Inverse projection inside a `Fold` segment (`screen_h > 0`):
    - If `active_flip_page` is active (hovering/flipping), hit-testing returns the flipped page's `ExpandedY` offset + `FoldHit::FlippedPage { fold_id, page_index }`.
    - Otherwise, proportional clamped projection into `[seg.doc_y0, seg.doc_y1]`:
      $$\text{doc\_y} = \text{seg.doc\_y0} + \left\lfloor \frac{(\text{screen\_y} - \text{seg.screen\_y0}) \cdot \text{raw\_h}}{\text{screen\_h}} \right\rfloor$$

### 2.4 Fold-Page Distance Encoding & Huge-Document Cap (Mélange G4)
To convey hidden distance without letting massive folds swallow the viewport (the $> 16$-screen degradation noted in *Mélange*):

- `page_unit: SubPx` = current `viewport_height` (clamped $\ge 1$ px).
- `total_pages: u32 = ceil(raw_h / page_unit)` (minimum `1` when `raw_h > 0`).
- `visible_pages: u32 = min(total_pages, config.max_visual_pages)` (default `max_visual_pages = 12`).
- `overflow_pages: u32 = total_pages.saturating_sub(visible_pages)`.
- Fully-collapsed fold height:
  $$\text{collapsed\_h} = \min\Big(\text{raw\_h},\; \text{config.min\_fold\_h} + (\text{visible\_pages} - 1) \cdot \text{config.page\_thickness} + \mathbb{I}[\text{overflow\_pages} > 0] \cdot \text{config.overflow\_cap\_h}\Big)$$
- **Paper-calibrated default constants (`FoldConfig::default()`):**
  - `min_fold_h`: `18 px` (`18 * 256` `SubPx`) — clickable minimum fold band + 1st page spine.
  - `page_thickness`: `3 px` (`3 * 256` `SubPx`) per additional fold page.
  - `max_visual_pages`: `12` (max fold spine $\approx 51$ px before overflow cap).
  - `overflow_cap_h`: `6 px` (distinct visual spine marker signaling `overflow_pages` hidden beyond 12 screens).
  - `anim_duration`: `Millis(220)` (deterministic smooth-step or cubic ease-out in `Bps`, zero floats).

### 2.5 Hover Page-Flipping (Mélange) & Auto-Collapse (LiquidText)
1. **Hover Page-Flipping (`HoverFold`):**
   - Hovering over a collapsed `Fold` segment at `local_y = screen_y - seg.screen_y0` selects `page_index = floor(local_y * total_pages / max(1, screen_h))` clamped to `[0, total_pages - 1]`.
   - Returns a `FlipPreview { fold_id, page_index, total_pages, preview_y0: ExpandedY, preview_y1: ExpandedY, preview_blocks: (usize, usize) }` so the host renderer can show the open fold page inline or as a crisp peek without mutating committed folds.
2. **Indirect Auto-Collapse (`FoldOp::AggregateTargets` / LiquidText Highlight Aggregation):**
   - Given a set of target block indices (e.g., 2 pinned passages, or all highlighted blocks), a `context_margin_blocks: usize`, and an optional `Direction` (`All`, `Above(anchor_block)`, `Below(anchor_block)`):
   - Expand each target block by $\pm \text{context\_margin\_blocks}$, merge overlapping keep-ranges, and generate canonical folds for every gap outside the keep-ranges (within the requested direction) with collapse intensity `intensity_bps`.
3. **Scroll Semantics (LiquidText Option 1):**
   - `doc-fold` operates in document-bound `ScreenY` coordinates: the host viewport scrolls linearly over `[0, total_screen_h]`. Folds scroll naturally with the document so readers can also use them to conceal irrelevant sections.
   - When toggling or animating a fold, `doc-fold` accepts an optional `anchor_block: Option<BlockId>` and returns a `scroll_delta: SubPx` that keeps `anchor_block`'s `ScreenY` visually stationary on screen (preventing disorienting scroll jumps).

---

## 3. Narrow-Waist Rust API Contract

```rust
pub struct FoldConfig {
    pub viewport_height: SubPx,
    pub min_fold_h: SubPx,
    pub page_thickness: SubPx,
    pub max_visual_pages: u32,
    pub overflow_cap_h: SubPx,
    pub anim_duration: Millis,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoldDirection {
    All,
    Above(usize),
    Below(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoldOp {
    /// Collapse inclusive block range [start, end] to target_bps (0..=10_000).
    CollapseRange { start: usize, end: usize, target_bps: Bps },
    /// Expand a specific fold back to 0 bps.
    Unfold(FoldId),
    /// Unfold everything and jump focus to a block (Mélange double-click).
    UnfoldAllAndFocus(usize),
    /// Keep target blocks (+ context_margin) unfolded; collapse gaps (LiquidText).
    AggregateTargets {
        targets: alloc::vec::Vec<usize>,
        context_margin: usize,
        direction: FoldDirection,
        intensity_bps: Bps,
    },
    /// Table Lens Adjust-Zoom: expand/shrink a focus boundary by +/- delta_blocks.
    AdjustBoundary { fold_id: FoldId, edge: FoldEdge, delta_blocks: isize },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FoldEdge { Start, End }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SegmentKind {
    Focus { start_block: usize, end_block: usize },
    Fold {
        id: FoldId,
        start_block: usize,
        end_block: usize,
        current_bps: Bps,
        total_pages: u32,
        visible_pages: u32,
        overflow_pages: u32,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FoldSegment {
    pub doc_y0: ExpandedY,
    pub doc_y1: ExpandedY,
    pub screen_y0: ScreenY,
    pub screen_h: SubPx,
    pub kind: SegmentKind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HitResult {
    Focus { block_index: usize, doc_y: ExpandedY },
    Fold { id: FoldId, page_index: u32, total_pages: u32, doc_y: ExpandedY },
    OutOfBounds,
}
```

### Mandatory Feedforward & Virtual-Clock Methods
- `FoldState::preview(&self, blocks: &[BlockSpan], cfg: &FoldConfig, op: &FoldOp) -> FoldLayout` — Pure non-mutating feedforward preview (shows target fold geometry before releasing pointer/key).
- `FoldState::commit(&mut self, blocks: &[BlockSpan], cfg: &FoldConfig, op: FoldOp, anchor_block: Option<BlockId>) -> CommitResult` — Mutates targets, starts deterministic transitions, and returns `scroll_delta: SubPx` to hold `anchor_block` steady.
- `FoldState::step(&mut self, dt: Millis) -> bool` — Advances all fold animations on the virtual clock; returns `true` if any fold is still animating (so the Rune host knows whether to schedule another frame or settle).
- `FoldState::layout(&self, blocks: &[BlockSpan], cfg: &FoldConfig) -> FoldLayout` — Materializes contiguous `FoldSegment` slice + `total_screen_h`.
- `FoldLayout::expanded_to_screen(&self, y: ExpandedY) -> ScreenY`
- `FoldLayout::screen_to_expanded(&self, y: ScreenY) -> HitResult`
- `FoldLayout::hover_flip(&self, blocks: &[BlockSpan], y: ScreenY) -> Option<FlipPreview>`

---

## 4. Formal Verification & Property-Test Contract

Write failing `bolero::check!` tests (local Windows `cargo test -p doc-fold`) and `#[kani::proof]` harnesses (Linux CI) **before** implementing the layout engine.

### Required `bolero` Property Tests
1. **Partition Coverage:** For any valid non-empty `blocks` slice and arbitrary sequence of `FoldOp`s, `segments` cover `[blocks[0].y0, total_expanded_h]` contiguously with zero gaps or overlaps, and `sum(seg.screen_h) == layout.total_screen_h`.
2. **Global Monotonicity (LiquidText Order Preservation):** For all $y_1 \le y_2$ in `[0, total_expanded_h]`, `expanded_to_screen(y1) <= expanded_to_screen(y2)`.
3. **Exact `Focus` Bijection:** For every $y$ inside any `SegmentKind::Focus`, `screen_to_expanded(expanded_to_screen(y))` returns `HitResult::Focus { doc_y, .. }` with `doc_y == y` (exact integer equality—zero drift).
4. **Bounded `Fold` Projection:** For every $y$ inside a `SegmentKind::Fold`, `screen_to_expanded(y)` returns `HitResult::Fold { doc_y, page_index, total_pages, .. }` with `seg.doc_y0 <= doc_y <= seg.doc_y1` and `page_index < total_pages`.
5. **Distance-Awareness Monotonicity (Mélange G4):** Holding `FoldConfig` fixed, if fold A hides strictly more height than fold B (`raw_h_a >= raw_h_b`), then at full collapse (`10_000 bps`), `total_pages_a >= total_pages_b` and `screen_h_a >= screen_h_b`.
6. **Non-Expansion Guarantee:** For every fold segment, `screen_h <= doc_y1 - doc_y0` (a fold never inflates content).
7. **Preview Purity:** Calling `preview()` leaves `FoldState` bit-for-bit identical.
8. **Animation Convergence:** Repeatedly calling `step(dt)` with positive `dt` reaches `current_bps == target_bps` in bounded steps and returns `false` once settled.
9. **Differential Oracle:** Binary-search lookup in `expanded_to_screen` and `screen_to_expanded` matches a naive linear scan over `segments` on every query.

### Required `#[kani::proof]` Harnesses (Small Bounded Inputs: $N \le 4$ blocks, $F \le 2$ folds)
> **Kani vs. `bolero` Split:** Kani proves bounds, overflow freedom, canonical-structure, and exact bijection invariants (avoiding double-call symbolic division harnesses). `bolero` covers relational monotonicity (`bolero_global_monotonicity`, `bolero_bounded_fold_projection`), differential oracles (`bolero_differential_linear_scan_oracle`), and full `i64`/`i128` domain equivalence.

1. **`kani_fold_height_no_overflow_or_panic`:** Proves `collapsed_h` and interpolated `screen_h` never overflow, divide by zero, or exceed `raw_h` across symbolic `SubPx`, `Bps`, and `FoldConfig` bounds.
2. **`kani_canonical_merge_sound`:** Proves adding/merging arbitrary block ranges always preserves sorted, strictly non-overlapping, in-bounds canonical folds (`Vec::with_capacity(4)`, `#[kani::unwind(5)]`).
3. **`kani_focus_roundtrip_exact`:** Proves `screen_to_expanded(expanded_to_screen(y)) == y` symbolically for all $y$ in any `Focus` segment.

---

## 5. Out-of-Scope Guardrails

`crates/doc-fold` MUST NEVER:
- Import `std`, `rune`, any float (`f32`/`f64`), or any font/text-shaping crate.
- Read wall-clock time (`Instant::now()`) or hold scroll/window state internally.
- Parse Markdown/HTML or know about highlights/wear semantics (it only receives block indices and `BlockSpan` heights).
- Slice a single block across a fold boundary.

---

## 6. Rune `--scene fold` Verification Rubric

Update `apps/reader/src/scenes/fold.rs` (wired through `reader-pipeline` once ready, or directly calling `doc-fold` for the lab) using a multi-section fixture (`verification/fixtures/fold_fixture.md`, ~40 blocks so folds span multiple viewports). Verify with `cargo run -p reader -- --scene fold ...`:

| Scenario / State | Capture Command / Flags | Visual & `--tree` Acceptance Checks |
| :--- | :--- | :--- |
| **1. Unfolded Baseline** | `--snap target/snaps/fold_01_open.png --tree target/snaps/fold_01_open.tree.json --at 0.0` | Paper-quiet layout; all blocks 1:1; zero fold spines in `--tree`. |
| **2. Single Deep Fold (Distance Cue)** | Collapse blocks 4..32 (`--snap ...fold_02_single.png --tree ...`) | Blocks 0..3 and 33..39 sit crisply adjacent; fold spine visibly renders multiple page ticks + page-count badge; no clipped text on neighboring focus lines. |
| **3. Multi-Focus Aggregation (LiquidText)** | Aggregate targets `[2, 18, 36]` with `context_margin = 1` (`--snap ...fold_03_multi.png`) | Three distinct 1:1 focus bands separated by two distinct fold spines whose visual thicknesses visibly reflect their relative hidden lengths. |
| **4. Hover Page-Flip Preview** | Scripted hover over fold spine (`--script ... --snap ...fold_04_flip.png`) | Highlighted active page tick inside the fold spine + crisp peek preview of the flipped page's heading/snippet without shifting surrounding focus bands. |
| **5. Collapse Animation Strip** | `--strip target/snaps/fold_05_anim.png --frames 6 --fps 30` | Smooth, monotonic compression across frames from 0 bps $\rightarrow$ 10,000 bps with anchor block held stationary and zero visual jitter. |

---

## 7. Open Ergonomic Trade-Offs to Tune Live
These parameters cannot be proven mathematically—tune them during a live 60-second mouse check in `--scene fold`:
1. **Page-thickness density (`page_thickness = 3 px`, `max_visual_pages = 12`):** Too thin makes hover-flipping twitchy; too thick wastes vertical reading space when 3+ folds are active.
2. **Hover-flip dwell delay:** Immediate hover flipping can feel noisy while moving the cursor across the page; test a small hover-entry delay (~80–120 ms via Rune's `hover_delay` pattern) in the host scene rather than inside `doc-fold`.
3. **Scroll anchoring during `AggregateTargets`:** Choosing whether to pin the topmost visible block or the cursor-nearest target block needs real-hand testing on long papers.