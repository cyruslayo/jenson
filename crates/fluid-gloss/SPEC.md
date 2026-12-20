# `crates/fluid-gloss` Specification (Fluid Documents + ScholarPhi + Attribution Gradients + CiteSee)

> **Crate Tier:** Tier 1 (`#![no_std]`, `#![forbid(unsafe_code)]`, zero floats, zero Rune deps)
> **Pipeline Stage:** `BaseY` (raw document layout) $\rightarrow$ `ExpandedY` (pre-`doc-fold`)
> **Sources Distilled:**
>
> * *Fluid Links for Informed and Incremental Link Transitions* / *Fluid Documents* (Zellweger et al., Hypertext '98 / UIST '98)
> * *Augmenting Scientific Papers with Just-in-Time, Position-Sensitive Definitions of Terms and Symbols* / *ScholarPhi* (Head et al., CHI '21)
> * *Attribution Gradients: Designing Cited AI Answers for Incremental Source Unraveling* (2025/2026)
> * *CiteSee: Augmenting Citations in Scientific Papers with Persistent and Personalized Historical Context* (Chang et al., CHI '23)
>
> **Note for Coding Agent:** Verify exact constructor and helper names in `crates/core-units/src/lib.rs` before implementing. Reuse `core-units` types (`SubPx`, `Bps`, `Millis`, `BaseY`, `ExpandedY`, `BlockId`, `GlossId`) directly—never redefine them or introduce `f32`/`f64`.

---

## 1. Core Purpose & Design Goals

`fluid-gloss` negotiates **in-place contextual glosses**—term/symbol definitions, equation breakdowns, and recursive citation unravelings—without forcing the reader to jump away from their reading position or obscure the sentence they are reading.

It unifies four mechanisms into one deterministic `BaseY` $\rightarrow$ `ExpandedY` layout stage:

1. **Non-Occluding Layout Negotiation (*Fluid Documents*):** Every active gloss negotiates placement across three tiers—`Margin` (preferred when gutter width and vertical slot space permit), `Interline` (smoothly pushing subsequent blocks down in `ExpandedY` space), or `DimOverlay` (fallback when space is exhausted or the reader pins an overlay).
2. **Position-Sensitive Scope Resolution (*ScholarPhi*):** Scientific symbols and terms change meaning across sections. Given an anchor `(block_index, byte_offset)`, `fluid-gloss` resolves the nearest preceding valid definition in scope (or section-scoped equation breakdown) from an immutable pre-indexed table.
3. **Incremental Attribution Gradients (*Attribution Gradients*):** Citations unfold incrementally along a low-cost scent-to-prey gradient: `Collapsed` $\rightarrow$ `Preview` (1-line scent/title/badge) $\rightarrow$ `Excerpt` (cited passage) $\rightarrow$ `Unraveled` (2nd-degree citation expanded in place, bounded to `MAX_UNRAVEL_DEPTH = 2`).
4. **Personalized Citation Priority (*CiteSee*):** Pure, read-only mapping of injected familiarity signals (`OwnPaper`, `CitedByUser`, `Saved`, `Visited`, `Reencountered`, `Unexplored`) into deterministic visual tiers and badge priorities—zero persistence or I/O inside Tier 1.

### What We Steal vs. Explicitly Drop

| Source Paper | Explicitly Stolen | Explicitly Dropped |
| :--- | :--- | :--- |
| **Fluid Documents** (Zellweger et al.) | Adaptive `Margin` $\rightarrow$ `Interline` $\rightarrow$ `DimOverlay` placement negotiation; smooth animated vertical opening (`Bps` $0 \rightarrow 10{,}000$); non-overlapping margin collision resolution | Arbitrary 2D freeform callout curves; font-scaling/shrinking of primary body prose (body text stays 1:1 readable) |
| **ScholarPhi** (Head et al., CHI '21) | Position-sensitive nearest-preceding scope lookup for terms & symbols; multi-symbol equation decluttering/highlighting metadata | NLP/ML term extraction, LaTeX/PDF parsing, and OCR (belongs to Tier 2 `doc-ingest`) |
| **Attribution Gradients** | 4-stage incremental citation gradient (`Collapsed` $\rightarrow$ `Preview` $\rightarrow$ `Excerpt` $\rightarrow$ `Unraveled`); bounded 2nd-degree source unraveling in place | LLM generation, RAG retrieval, and chat-with-papers UI |
| **CiteSee** (Chang et al., CHI '23) | Deterministic visual signal tiers (`OwnPaper`, `CitedByUser`, `Saved`, `Visited`, `Reencountered`) for inline citation scent | Persistent reading history database, Semantic Scholar API, and library sync (belongs to Tier 2 `vault-store`) |

---

## 2. Domain Model & Fixed-Point Mathematics

All coordinates and animations operate strictly in `i64` / `i128` fixed-point units from `core-units`:

* `SubPx` (`1/256` px) for vertical coordinates, heights, and gutter widths (`BaseY`, `ExpandedY`).
* `Bps` (`0..=10_000`) for deterministic gloss opening/closing progress (`0` = closed, `10_000` = fully open).
* `Millis` (`u64`) for virtual-clock animation steps.

### 2.1 Pre-Measured Block & Gloss Input
`fluid-gloss` never measures fonts or wraps text. The caller supplies:

1. **Base Blocks:** Ascending, contiguous `BaseBlockSpan { id: BlockId, y0: BaseY, height: SubPx }` (`height >= 0`).
2. **Gloss Requests / Active Entries:** Each active gloss carries a pre-measured `content_height: SubPx` for its current `GradientStage`, an anchor `block_index: usize`, and a `PlacementPreference` (`Auto`, `ForceInterline`, `ForceMargin`, `ForceOverlay`).

### 2.2 Canonical Active-Gloss Invariant
Active glosses in `GlossState` are maintained in **canonical form**:

1. Strictly unique `GlossId` per active entry.
2. Bounded `anchor_block < block_count` (or empty if `block_count == 0`).
3. Bounded nesting depth: `depth <= MAX_UNRAVEL_DEPTH` (`2`). Attempting to unravel a child beyond depth `2` is a no-op (returns `UnravelResult::DepthLimitReached`).
4. A gloss whose `current_bps == 0` AND `target_bps == 0` is pruned on `step()` completion using **in-place compaction** (index shift + `truncate`, never `Vec::drain`/`Vec::retain`).

### 2.3 Placement Negotiation (`Margin` vs. `Interline` vs. `DimOverlay`)
Given `GlossConfig { margin_width: SubPx, min_margin_width: SubPx, margin_gap: SubPx, interline_pad: SubPx, max_margin_drift: SubPx, anim_duration: Millis }`:

1. **Margin Eligibility:** A gloss with `Auto` or `ForceMargin` is eligible for `Margin` iff:
   * `cfg.margin_width >= cfg.min_margin_width`, AND
   * `depth == 0` (2nd-degree unraveled citations always expand `Interline` beneath their parent excerpt so parent-child provenance stays visually attached).
2. **Greedy Non-Overlapping Margin Slot Solver:**
   * Eligible margin glosses are sorted deterministically by `(anchor_block, gloss_id)`.
   * Each margin gloss desires `ideal_y = expanded_block_y0(anchor_block)`.
   * Track `cursor_y: ExpandedY` (the bottom of the previous placed margin card + `cfg.margin_gap`).
   * Placed `slot_y = max(ideal_y, cursor_y)`.
   * If `slot_y - ideal_y <= cfg.max_margin_drift` (default `120 px`), place as `ResolvedPlacement::Margin { y0: slot_y, height: animated_h }`.
   * Otherwise (margin too crowded near this anchor), fall back to `ResolvedPlacement::Interline` (or `DimOverlay` if `ForceOverlay` was requested).
3. **Interline Expansion (`BaseY` $\rightarrow$ `ExpandedY`):**
   * Each `Interline` gloss attached to `anchor_block` contributes animated vertical height:
     $$
     h_{\text{anim}} = \text{SubPx::scale\_bps}(\text{content\_height} + \text{cfg.interline\_pad},\; \text{current\_bps})
     $$
   * Let $\Delta_i$ be the sum of $h_{\text{anim}}$ for all `Interline` glosses anchored at block $i$.
   * Cumulative offset before block $k$:
     $$
     \text{offset}_k = \sum_{i < k} \Delta_i
     $$
   * Block $k$'s expanded start coordinate is strictly:
     $$
     \text{expanded\_y0}(k) = \text{BaseY\_to\_ExpandedY}(\text{blocks}[k].y_0) + \text{offset}_k
     $$
   * Every `Interline` gloss anchored at block $k$ sits immediately after block $k$ at `expanded_y0(k) + blocks[k].height`, stacked in deterministic `(gloss_id, depth)` order before block $k + 1$.

### 2.4 Exact Piecewise Translation (`BaseY` $\leftrightarrow$ `ExpandedY`)
Because `fluid-gloss` only inserts vertical slots *between* blocks and never stretches or compresses body blocks:

* **Forward (`base_to_expanded(y: BaseY) -> ExpandedY`):**
  * Locate block $k$ containing $y$ (`blocks[k].y0 <= y < blocks[k].y0 + blocks[k].height`, clamped at boundaries).
  * Return `y + offset_k` (exact 1:1 translation inside every block).
* **Inverse (`expanded_to_base(y: ExpandedY) -> GlossHit`):**
  * If $y$ falls inside block $k$'s expanded band `[expanded_y0(k), expanded_y0(k) + blocks[k].height)`, return `GlossHit::Block { block_index: k, base_y: y - offset_k }` (**exact lossless bijection**).
  * If $y$ falls inside an `Interline` gloss slot between block $k$ and block $k + 1$, return `GlossHit::InterlineGloss { id, anchor_block: k, local_y }`.
  * Margin hits are queried via `hit_margin(y: ExpandedY) -> Option<GlossId>` when pointer `x` lies in the right gutter.

### 2.5 Position-Sensitive Scope Lookup (*ScholarPhi*)
Given an immutable slice of `ScopedDef { symbol_id: u32, def_block: usize, def_offset: u32, scope_end_block: Option<usize> }`:

* `resolve_scoped_def(defs: &[ScopedDef], symbol_id: u32, query_block: usize, query_offset: u32) -> Option<usize>`
* Selects the definition matching `symbol_id` that:
  1. Appears at or before `(query_block, query_offset)`, AND
  2. Has not expired (`scope_end_block.map_or(true, |end| query_block <= end)`), AND
  3. Maximizes `(def_block, def_offset)` (nearest preceding definition in scope).
* Pure $O(N)$ scan (or binary search on pre-sorted `defs`), zero allocation.

### 2.6 CiteSee Visual Tier Mapping
Pure deterministic mapping from `CiteSignal` bitflags/enum to `CiteTier`:
* `OwnPaper` / `CitedByUser` $\rightarrow$ `CiteTier::Primary` (highest visual prominence)
* `Saved` / `Visited` $\rightarrow$ `CiteTier::Familiar`
* `Reencountered { count >= 2 }` $\rightarrow$ `CiteTier::Recurring`
* Otherwise $\rightarrow$ `CiteTier::Unexplored` (paper-quiet baseline)

---

## 3. Narrow-Waist Rust API Contract

```rust
pub const MAX_UNRAVEL_DEPTH: u8 = 2;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GlossConfig {
    pub margin_width: SubPx,
    pub min_margin_width: SubPx,
    pub margin_gap: SubPx,
    pub interline_pad: SubPx,
    pub max_margin_drift: SubPx,
    pub anim_duration: Millis,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GradientStage {
    Collapsed = 0,
    Preview = 1,
    Excerpt = 2,
    Unraveled = 3,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PlacementPreference {
    Auto,
    ForceInterline,
    ForceMargin,
    ForceOverlay,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ResolvedPlacement {
    Margin { y0: ExpandedY, height: SubPx },
    Interline { y0: ExpandedY, height: SubPx },
    DimOverlay { anchor_y0: ExpandedY, height: SubPx },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlossOp {
    /// Open or advance a gloss to a target gradient stage.
    Open {
        id: GlossId,
        anchor_block: usize,
        parent: Option<GlossId>,
        stage: GradientStage,
        content_height: SubPx,
        preference: PlacementPreference,
    },
    /// Advance an existing gloss one step along the Attribution Gradient.
    StepGradient { id: GlossId, new_content_height: SubPx },
    /// Collapse a gloss (and any unravel children) back to 0 bps.
    Close(GlossId),
    /// Collapse all active glosses.
    CloseAll,
}
```

### Mandatory Feedforward, Virtual-Clock & Composition Methods
* `GlossState::preview(&self, blocks: &[BaseBlockSpan], cfg: &GlossConfig, op: &GlossOp) -> GlossLayout` — Pure non-mutating feedforward preview.
* `GlossState::commit(&mut self, blocks: &[BaseBlockSpan], cfg: &GlossConfig, op: GlossOp, anchor_block: Option<BlockId>) -> GlossCommitResult` — Mutates state, enforces `MAX_UNRAVEL_DEPTH`, starts deterministic transitions, and returns `scroll_delta: SubPx` to keep `anchor_block` stationary.
* `GlossState::step(&mut self, dt: Millis) -> bool` — Advances animations on virtual clock; prunes settled `0 bps` entries in place; returns `true` if still animating.
* `GlossState::layout(&self, blocks: &[BaseBlockSpan], cfg: &GlossConfig) -> GlossLayout` — Materializes expanded `BlockSpan`s (directly consumable by `doc-fold`!), placed gloss cards, and `total_expanded_h`.
* `GlossLayout::base_to_expanded(&self, y: BaseY) -> ExpandedY`
* `GlossLayout::expanded_to_base(&self, y: ExpandedY) -> GlossHit`
* `GlossLayout::hit_margin(&self, y: ExpandedY) -> Option<GlossId>`

---

## 4. Formal Verification & Property-Test Contract

Follow `AGENTS.md`'s proven **Kani vs. `bolero` split**:
* **Kani** proves panic/overflow freedom, bounds/slice safety, non-overlapping margin slots, `MAX_UNRAVEL_DEPTH` enforcement, and exact block bijection. Use **in-place compaction** (never `Vec::drain`/`Vec::retain`), `with_capacity(N)`, tight `#[kani::unwind(...)]`, and loop-free `match slice` post-checks. Do **not** write double-call symbolic division harnesses in Kani.
* **`bolero`** proves global monotonicity, differential linear-scan oracles, full-domain `SubPx`/`Bps` arithmetic, and multi-step `GlossOp` sequences.

### Required `bolero` Property Tests
1. **Non-Overlapping Expanded Blocks:** For any valid `blocks` and arbitrary `GlossOp` sequence, expanded blocks remain strictly ordered with zero overlap, and `expanded_blocks[k].height == blocks[k].height` (1:1 body preservation).
2. **Global Monotonicity (`BaseY` $\rightarrow$ `ExpandedY`):** For all $y_1 \le y_2$, `base_to_expanded(y1) <= base_to_expanded(y2)`.
3. **Exact Block Bijection:** For every $y$ inside any base block $k$, `expanded_to_base(base_to_expanded(y))` returns `GlossHit::Block { block_index: k, base_y }` with `base_y == y`.
4. **Non-Overlapping Margin Cards:** For all placed `ResolvedPlacement::Margin` cards sorted by `y0`, `card[i].y0 + card[i].height + cfg.margin_gap <= card[i + 1].y0` and `card[i].y0 - ideal_y <= cfg.max_margin_drift`.
5. **Depth Cap Invariant:** No sequence of `Open` / `StepGradient` operations ever produces a gloss with `depth > MAX_UNRAVEL_DEPTH`.
6. **Preview Purity:** Calling `preview()` leaves `GlossState` bit-for-bit identical.
7. **Animation Convergence & Pruning:** Repeated `step(dt)` converges `current_bps == target_bps` in bounded steps, prunes closed glosses, and returns `false` once settled.
8. **Scoped Lookup Determinism (*ScholarPhi*):** `resolve_scoped_def` always returns a definition at or before `(query_block, query_offset)` whose scope has not expired, and no other valid definition is strictly closer.
9. **Differential Oracle:** Binary-search lookup in `base_to_expanded` and `expanded_to_base` matches a naive linear scan on every query.

### Required `#[kani::proof]` Harnesses (Small Bounded Inputs: $N \le 3$ blocks, $G \le 2$ glosses)
1. **`kani_interline_layout_no_overflow_or_panic`:** Proves `layout()` and `base_to_expanded` never overflow or panic across symbolic block heights, gloss heights, and `Bps`.
2. **`kani_block_roundtrip_exact`:** Proves `expanded_to_base(base_to_expanded(y)) == y` symbolically for any $y$ inside a base block with 1–2 active interline glosses.
3. **`kani_margin_slots_non_overlapping`:** Proves two symbolic margin-eligible glosses either sit strictly non-overlapping (`y0_a + h_a + gap <= y0_b`) or cleanly demote the second to `Interline`.
4. **`kani_unravel_depth_and_prune_sound`:** Proves `MAX_UNRAVEL_DEPTH` cannot be exceeded and in-place compaction on `Close` + `step` preserves unique IDs and valid indices (`with_capacity(2)`, `#[kani::unwind(3)]`, loop-free `match`).

---

## 5. Out-of-Scope Guardrails

`crates/fluid-gloss` MUST NEVER:
* Import `std`, `rune`, any float (`f32`/`f64`), or any font/text-shaping crate.
* Read wall-clock time (`Instant::now()`) or hold scroll/window state internally.
* Perform NLP, regex parsing, PDF extraction, or SQLite/file persistence.
* Shrink or distort body block heights (`expanded_blocks[k].height` is always identical to `blocks[k].height`).

---

## 6. Rune `--scene gloss` Verification Rubric

Update `apps/reader/src/scenes/gloss.rs` using a scientific-paper fixture (`verification/fixtures/gloss_fixture.md`, ~15 blocks containing repeated mathematical symbols like $\alpha$ / $\theta$ with section-scoped redefinitions, plus 1st- and 2nd-degree inline citations carrying CiteSee familiarity badges). Verify with `cargo run -p reader -- --scene gloss ...`:

| Scenario / State | Capture Command / Flags | Visual & `--tree` Acceptance Checks |
| :--- | :--- | :--- |
| **1. Paper-Quiet Baseline** | `--snap target/snaps/gloss_01_quiet.png --tree target/snaps/gloss_01_quiet.tree.json --at 0.0` | Clean 1:1 prose; subtle CiteSee citation badges; zero open gloss cards in `--tree`. |
| **2. Margin Negotiation (Wide Viewport)** | Open 2 adjacent definitions at `1280x800` (`--snap ...gloss_02_margin.png --tree ...`) | Both glosses place in the right margin with `>= margin_gap` separation; body blocks stay at exact `BaseY` (`0 px` vertical shift). |
| **3. Interline Fallback (Narrow Viewport / Crowded Margin)** | Open gloss at narrow width (`--size 760x800`) or `ForceInterline` (`--snap ...gloss_03_interline.png`) | Gloss negotiates cleanly into `Interline` slot; subsequent blocks shift down by exact `content_height + interline_pad` with `0 px` seam overlap. |
| **4. Attribution Gradient (2nd-Degree Unraveling)** | Expand citation `Preview` $\rightarrow$ `Excerpt` $\rightarrow$ `Unraveled` (`--snap ...gloss_04_unravel.png`) | Nested 2nd-degree source excerpt renders cleanly indented beneath 1st-degree excerpt; depth-3 trigger is visibly capped/disabled. |
| **5. Interline Open Animation Strip** | `--strip target/snaps/gloss_05_anim.png --frames 6 --fps 30` | Smooth, monotonic vertical opening from `0 bps` $\rightarrow$ `10,000 bps` with anchor block stationary and zero text clipping. |

---

## 7. Open Ergonomic Trade-Offs to Tune Live
Tune these live in `--scene gloss` with a mouse after Pass 2 passes:
1. **Margin drift threshold (`max_margin_drift = 120 px`):** Too large detaches a margin definition from its reading line; too small causes frequent jarring jumps into `Interline`.
2. **Hover-to-preview vs. click-to-pin:** Hovering a symbol should preview (`GradientStage::Preview`) with a short dwell delay, while clicking commits `Excerpt` / `Unraveled` so pointer movement doesn't collapse reading context.
3. **CiteSee badge subtlety:** `Unexplored` citations must stay paper-quiet; only `Primary` (`OwnPaper` / `CitedByUser`) and `Familiar` (`Saved` / `Visited`) should carry subtle tinting.