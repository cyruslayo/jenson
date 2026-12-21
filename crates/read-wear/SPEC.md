# `crates/read-wear` Specification (ReadWear/EditWear + GP-TSM + Anti-Discard Guardrails)

> **Crate Tier:** Tier 1 (`#![no_std]`, `#![forbid(unsafe_code)]`, zero floats, zero Rune deps)
> **Pipeline Stage:** Geometrically orthogonal visual-modulation layer (`BlockId` $\rightarrow$ opacity/patina `Bps` + scrollbar track marks; optionally feeds target indices into `doc-fold::FoldOp::AggregateTargets`)
> **Sources Distilled:**
>
> * *Edit Wear and Read Wear* (Hill, Hollan, Wroblewski, & McCandless, CHI '92)
>
> * *GP-TSM: Generative Pre-trained Text Saliency Modulation* (Gu et al.)
>
> * *Creative / Active-Reading Skimming Guardrails* (anti-"reading to discard" legibility & re-engagement invariants)
>
> **Note for Coding Agent:** Verify exact constructor and helper names in `crates/core-units/src/lib.rs` before implementing. Reuse `core-units` types (`SubPx`, `Bps`, `Millis`, `BlockId`) directly—never redefine them or introduce `f32`/`f64`.

## 1. Core Purpose & Design Goals

`read-wear` layers **computational patina** (where the reader has spent time or edited) and **legible saliency modulation** (which passages carry high structural importance) onto a document without ever mutating vertical layout geometry (`BaseY` / `ExpandedY` / `ScreenY`) or blinding the reader to low-saliency nuance.

It unifies four design goals:

1. **Non-Intrusive Computational Patina (*ReadWear / EditWear*):** Reading dwell time and edit/annotation events accumulate deterministic wear scores per block (`0..=10_000` `Bps`) and project as crisp histogram ticks along the scrollbar overview track—giving readers an ambient map of where they have already read or worked.

2. **Legible Saliency Modulation (*GP-TSM*):** Pre-computed saliency scores modulate text opacity/contrast to support rapid visual skimming, while strictly enforcing a **legible opacity floor** (`min_opacity_bps`, default `3_500 bps` = 35%) so secondary prose remains readable at a glance rather than vanishing.

3. **Anti-"Reading to Discard" Guardrail:** Skimming aids fail when dimmed text causes readers to prematurely discard nuanced caveats. `read-wear` enforces three structural safeguards:
   * A hard, formally verified `min_opacity_bps` floor (`>= 2_500 bps`).
   * **Immediate local full-legibility reveal (`10_000 bps`):** Hovering, focusing, or dwelling on a block smoothly restores that block (and optionally its $\pm 1$ neighbor) to `10_000 bps` full contrast.
   * **Instant paper-quiet reset:** Setting `modulation_strength_bps = 0` restores the entire document to uniform `10_000 bps` full contrast without losing accumulated wear history.

4. **Geometric Orthogonality & `doc-fold` Synergy:** `read-wear` never changes block heights or `Y` coordinates. Its only structural bridge to `doc-fold` is exporting high-interest block indices (`high_interest_targets`) directly consumable by `FoldOp::AggregateTargets`.

### What We Steal vs. Explicitly Drop

| Source Paper | Explicitly Stolen | Explicitly Dropped |
| :--- | :--- | :--- |
| **Edit Wear & Read Wear** (Hill et al., CHI '92) | Per-block read-dwell & edit-count accumulation; saturated fixed-point wear patina; scrollbar-track histogram projection | Wall-clock OS telemetry; file-system persistence of wear logs (belongs to Tier 2 `vault-store`) |
| **GP-TSM** (Gu et al.) | Continuous saliency-to-opacity modulation with strict legible floor; adjustable global modulation strength; smooth hover/focus reveal | In-crate LLM/NLP saliency inference (Tier 2 `doc-ingest` injects pre-computed `Bps` scores) |
| **Anti-Discard Skimming** | Local focus/hover full-contrast restoration; paper-quiet instant reset; wear-informed interest thresholds | Aggressive text deletion, font-size shrinking, or auto-hiding paragraphs without explicit user fold |

## 2. Domain Model & Fixed-Point Mathematics

All wear, saliency, and opacity math operates strictly in `u64` / `i64` fixed-point units from `core-units`:

* `Bps` (`0..=10_000`) for saliency scores, read/edit wear patina, modulation strength, and resolved text opacity.
* `Millis` (`u64`) for deterministic dwell accumulation and opacity transition clocks.
* `SubPx` (`1/256` px) for scrollbar track height and projected mark coordinates.

### 2.1 Configuration & Paper-Calibrated Defaults

```rust
pub const HARD_MIN_OPACITY_BPS: u16 = 2_500; // 25% absolute legibility floor

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WearConfig {
    /// Minimum legible text opacity (clamped >= HARD_MIN_OPACITY_BPS, <= 10_000).
    pub min_opacity_bps: Bps,
    /// Global GP-TSM modulation strength (0 = paper-quiet 100%, 10_000 = full modulation).
    pub modulation_strength_bps: Bps,
    /// Dwell duration in ms required to reach 10_000 bps read wear (clamped >= 1 ms).
    pub dwell_saturation_ms: Millis,
    /// Wear added per edit/annotation event (e.g., 2_500 bps = 4 edits saturate).
    pub edit_weight_bps: Bps,
    /// Virtual-clock transition duration for opacity reveal/dimming.
    pub fade_duration: Millis,
}
```

* **Defaults (`WearConfig::default()`):**
  * `min_opacity_bps`: `Bps(3_500)` (35% legible floor).
  * `modulation_strength_bps`: `Bps(0)` (paper-quiet baseline until reader enables skimming).
  * `dwell_saturation_ms`: `Millis(30_000)` (30s cumulative dwell reaches full read patina).
  * `edit_weight_bps`: `Bps(2_500)` (4 annotations/edits reach full edit patina).
  * `fade_duration`: `Millis(180)`.

### 2.2 Dwell & Edit Wear Accumulation

Each block $k \in [0, N)$ maintains `read_ms: u64`, `edit_count: u32`, and injected `saliency_bps: Bps`:

* **Read Wear (`read_wear_bps`):**
  On `RecordDwell { block_index, dt }`, `read_ms = read_ms.saturating_add(dt.0)`.
  Let $S = \max(1, \text{cfg.dwell\_saturation\_ms.0})$.
  If `read_ms >= S`, `read_wear_bps = 10_000`; otherwise:
  $$\text{read\_wear\_bps} = \left\lfloor \frac{\text{read\_ms} \cdot 10{,}000}{S} \right\rfloor$$
  (Computed safely in `u64` when `read_ms < S` and `S` is capped, or `u128` intermediate—zero overflow for any `u64`.)

* **Edit Wear (`edit_wear_bps`):**
  On `RecordEdit { block_index, count }`, `edit_count = edit_count.saturating_add(count)`.
  $$\text{edit\_wear\_bps} = \min\big(10{,}000,\; \text{edit\_count} \cdot \text{cfg.edit\_weight\_bps}\big)$$

### 2.3 GP-TSM Legible Opacity Formula

Let $F = \text{clamp}(\text{cfg.min\_opacity\_bps},\; \text{HARD\_MIN\_OPACITY\_BPS},\; 10{,}000)$ be the effective legible floor, $M = \text{cfg.modulation\_strength\_bps}$, and $s_k = \text{saliency\_bps}_k$:

1. **Local Reveal Override (Anti-Discard Guardrail):**
   If block $k$ is currently `focused` or `hovered` (or $M = 0$), then:
   $$\text{target\_opacity\_bps}_k = 10{,}000$$

2. **Modulated Saliency Opacity:**
   Otherwise, interpolate between $F$ and $10{,}000$ by $s_k$, then blend from $10{,}000$ toward that modulated value by global strength $M$ using pure `i32`/`u32` fixed-point math (zero `i128` needed since all operands $\le 10{,}000$):
   $$\text{full\_mod}_k = F + \left\lfloor \frac{(10{,}000 - F) \cdot s_k}{10{,}000} \right\rfloor$$
   $$\text{target\_opacity\_bps}_k = 10{,}000 - \left\lfloor \frac{(10{,}000 - \text{full\_mod}_k) \cdot M}{10{,}000} \right\rfloor$$

3. **Legibility Invariant:**
   For every block $k$, every config, and every animation step:
   $$\text{HARD\_MIN\_OPACITY\_BPS} \le F \le \text{current\_opacity\_bps}_k \le 10{,}000$$

### 2.4 Scrollbar Track Projection (*ReadWear / EditWear*)

Given block vertical spans `spans: &[(SubPx, SubPx)]` (`(y0, height)` in either `BaseY` or `ScreenY`), `total_doc_h: SubPx`, `track_height: SubPx`, and `min_mark_h: SubPx`:

* Only blocks with `read_wear_bps > 0` or `edit_wear_bps > 0` (or `saliency_bps >= mark_threshold`) emit a `ScrollbarMark`.
* For `total_doc_h > 0` and `track_height > 0`:
  $$\text{mark\_y0} = \left\lfloor \frac{\text{y0} \cdot \text{track\_height}}{\text{total\_doc\_h}} \right\rfloor, \quad \text{mark\_h} = \max\left(\text{min\_mark\_h},\; \left\lfloor \frac{\text{height} \cdot \text{track\_height}}{\text{total\_doc\_h}} \right\rfloor\right)$$
* Clamped strictly so `0 <= mark_y0 <= track_height` and `mark_y0 + mark_h <= track_height` (never overflows the scrollbar track).

## 3. Narrow-Waist Rust API Contract

```rust
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WearOp {
    /// Set pre-computed GP-TSM saliency score for a block.
    SetSaliency { block_index: usize, saliency_bps: Bps },
    /// Accumulate reading dwell time on a visible/active block.
    RecordDwell { block_index: usize, dt: Millis },
    /// Record an annotation, highlight, or edit event on a block.
    RecordEdit { block_index: usize, count: u32 },
    /// Set hovered/focused block (restores full 10_000 bps contrast immediately).
    SetFocus { block_index: Option<usize> },
    /// Update global modulation strength (0 = paper-quiet reset).
    SetModulationStrength(Bps),
    /// Clear wear counters while preserving saliency scores.
    ResetWear,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BlockVisualStyle {
    pub block_index: usize,
    pub opacity_bps: Bps,
    pub read_wear_bps: Bps,
    pub edit_wear_bps: Bps,
    pub is_revealed: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScrollbarMark {
    pub block_index: usize,
    pub y0: SubPx,
    pub height: SubPx,
    pub read_wear_bps: Bps,
    pub edit_wear_bps: Bps,
}
```

### Mandatory Methods on `WearState`

* `WearState::new(block_count: usize, cfg: WearConfig) -> Self`
* `WearState::preview(&self, op: &WearOp) -> alloc::vec::Vec<BlockVisualStyle>` — Pure non-mutating feedforward preview.
* `WearState::commit(&mut self, op: WearOp)` — Applies operation and updates target opacities / wear counters.
* `WearState::step(&mut self, dt: Millis) -> bool` — Advances opacity transitions on the virtual clock; returns `true` if any block is still animating.
* `WearState::styles(&self) -> alloc::vec::Vec<BlockVisualStyle>` — Returns current per-block visual styles.
* `WearState::scrollbar_marks(&self, spans: &[(SubPx, SubPx)], total_doc_h: SubPx, track_height: SubPx, min_mark_h: SubPx) -> alloc::vec::Vec<ScrollbarMark>`
* `WearState::high_interest_targets(&self, threshold_bps: Bps) -> alloc::vec::Vec<usize>` — Exports block indices where `max(saliency_bps, read_wear_bps, edit_wear_bps) >= threshold_bps` for `doc-fold::FoldOp::AggregateTargets`.

## 4. Formal Verification & Property-Test Contract

Follow `AGENTS.md`'s proven **Kani vs. `bolero` split**:

* **Kani** proves the hard legible opacity floor, overflow-free wear saturation, and scrollbar-track bounds safety using streaming helpers on stack arrays `[T; N]` (`with_capacity(N)`, tight `#[kani::unwind(...)]`, loop-free `match` post-checks). Keep core inputs (`saliency_bps`, `modulation_strength_bps`, `min_opacity_bps`, `read_ms`, `edit_count`) `kani::any()` symbolic. Do **not** write double-call symbolic division harnesses in Kani.
* **`bolero`** proves opacity monotonicity with respect to saliency and modulation strength, wear monotonicity with respect to dwell/edit counts, focus-reveal override, preview purity, animation convergence, and scrollbar ordering.

### Required `bolero` Property Tests

1. **Legible Floor Invariant:** For arbitrary `WearConfig` and arbitrary `WearOp` sequences, every block's `opacity_bps` satisfies `HARD_MIN_OPACITY_BPS <= eff_floor <= opacity_bps <= 10_000`.
2. **Saliency Monotonicity:** Holding `cfg` fixed and unfocused, `saliency_a <= saliency_b => target_opacity_a <= target_opacity_b`.
3. **Modulation Strength Monotonicity:** Holding `saliency` fixed and unfocused, `strength_a <= strength_b => target_opacity_a >= target_opacity_b` (higher strength dims low-saliency text more, never brighter).
4. **Anti-Discard Focus Reveal & Paper-Quiet Reset:** Setting `SetFocus(Some(k))` forces block $k$'s `target_opacity_bps == 10_000`; setting `SetModulationStrength(Bps(0))` forces *all* blocks to `10_000`.
5. **Wear Saturation Monotonicity:** Repeated `RecordDwell` / `RecordEdit` monotonically increases `read_wear_bps` / `edit_wear_bps`, saturating cleanly at `10_000` with zero wrap-around.
6. **Scrollbar Track Bounds & Order:** Every emitted `ScrollbarMark` satisfies `0 <= y0`, `y0 + height <= track_height`, and ascending `block_index` preserves non-decreasing `y0`.
7. **Preview Purity & Animation Convergence:** `preview()` leaves `WearState` bit-for-bit identical; repeated `step(dt)` converges `current_opacity_bps == target_opacity_bps` in bounded steps and returns `false` once settled.

### Required `#[kani::proof]` Harnesses (Target `< 15s` each)

1. **`kani_opacity_legible_floor_always_holds`:** Symbolic `min_opacity_bps`, `modulation_strength_bps`, `saliency_bps`, and `is_focused: bool` $\rightarrow$ proves `compute_target_opacity` never panics/overflows and always satisfies `HARD_MIN_OPACITY_BPS <= result <= 10_000` (and `== 10_000` when focused or `strength == 0`).
2. **`kani_wear_saturation_no_overflow`:** Symbolic `read_ms: u64`, `dt: u64`, `dwell_saturation_ms: u64`, `edit_count: u32`, `edit_weight_bps: u16` $\rightarrow$ proves dwell and edit wear accumulation never overflows or exceeds `10_000`.
3. **`kani_scrollbar_marks_in_bounds`:** Grounded `total_doc_h` and `track_height` with symbolic block `(y0, height)` and `min_mark_h` $\rightarrow$ proves `project_scrollbar_mark` never panics and always satisfies `0 <= mark.y0` and `mark.y0 + mark.height <= track_height`.

## 5. Out-of-Scope Guardrails

`crates/read-wear` MUST NEVER:

* Import `std`, `rune`, any float (`f32`/`f64`), or any font/text-shaping crate.
* Mutate or depend on `BaseY` / `ExpandedY` / `ScreenY` layout geometry.
* Compute NLP/LLM saliency scores (only consumes injected `Bps` values).
* Persist wear logs to disk or SQLite (belongs to Tier 2 `vault-store`).

## 6. Rune `--scene saliency` Verification Rubric

Update `apps/reader/src/scenes/saliency.rs` using a scientific-paper fixture (`verification/fixtures/saliency_fixture.md`, ~18 blocks with pre-annotated GP-TSM saliency tiers from `1_000` to `10_000 bps`). Disable Rune's implicit exit/layout transitions on the animated lab subtree. Verify with `cargo run -p reader -- --scene saliency ...`:

| Scenario / State | Capture Command / Flags | Visual & `--tree` Acceptance Checks |
| :--- | :--- | :--- |
| **1. Paper-Quiet Baseline** | `--snap target/snaps/sal_01_quiet.png --tree target/snaps/sal_01_quiet.tree.json --at 0.0` | Uniform 100% contrast across all blocks; zero wear marks on scrollbar track. |
| **2. GP-TSM Saliency Modulation** | Enable `modulation_strength = 10_000 bps` (`--snap ...sal_02_gptsm.png --tree ...`) | High-saliency topic sentences stand out crisply at 100%; low-saliency prose dims smoothly but remains clearly legible at $\ge 35\%$ floor. |
| **3. ReadWear & EditWear Patina + Scrollbar Track** | Simulate dwell on blocks `2..=5` and edits on blocks `4, 12` (`--snap ...sal_03_wear_track.png`) | Subtle margin patina bars appear beside worn blocks; right-edge scrollbar track renders distinct read-wear and edit-wear histogram ticks within track bounds. |
| **4. Anti-Discard Focus Reveal** | Focus/hover a low-saliency block (`--snap ...sal_04_focus_reveal.png`) | Focused block immediately renders at `10_000 bps` (100% contrast) while non-focused low-saliency blocks remain modulated; `0 px` layout shift. |
| **5. Modulation Toggle Animation Strip** | `--strip target/snaps/sal_05_anim.png --frames 6 --fps 30` | Smooth monotonic opacity transition from paper-quiet `10_000 bps` $\rightarrow$ modulated targets with zero layout jitter. |

## 7. Open Ergonomic Trade-Offs to Tune Live

Tune these live in `--scene saliency` with a mouse after Pass 2 passes:

1. **Legible floor (`3_500 bps` vs. `4_500 bps`):** Test on both light paper and dark themes—35% can feel slightly faint on thin serif fonts at 14px.
2. **Neighbor reveal radius:** Decide whether hovering a dimmed sentence should reveal just that block or gently lift its $\pm 1$ neighbors so reading across paragraph boundaries feels effortless.
3. **Read-wear vs. edit-wear visual distinction:** Keep read-wear as a warm, paper-subtle margin wash and edit-wear as a crisp accent tick on the scrollbar track so the two signals never visually collide.