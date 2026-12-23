# UI Milestone 3 Specification: Section Folding & `reader-pipeline` Promotion

> **Scope:** `apps/reader` real Reader UI shell (`cargo run -p reader -- [path/to/article.md]`)
> **Branch:** `feat/ui-m3-section-folding` (branched from clean `main` after Milestone 2 merge)
> **Tier 1 Engine Wired:** Promote `apps/reader` from standalone `fluid-gloss` to **`crates/reader-pipeline`** (`BaseY -> ExpandedY -> ScreenY`), unifying `fluid-gloss` and `doc-fold` under one Kani-proven coordinate bridge.
> **Design Rule:** **Paper-Quiet by Default.** Opening a document looks 100% identical to Milestone 2—zero fold spines, zero persistent chevrons cluttering the gutter, zero debug controls. Hovering a section heading reveals a subtle left-gutter chevron; clicking collapses the section cleanly into an editorial fold spine; hovering a spine offers a zero-shift margin peek (Option A); clicking the spine or pressing `Esc` restores the page.
> **CI Compatibility:** Preserve all Milestone 1 (`ui_m1_*`), Milestone 2 (`ui_m2_*`), and `--scene smoke|fold|gloss|saliency|pipeline` checks with zero regressions. Do **not** modify `crates/*`.

---

## 1. Architecture: Promoting `apps/reader` to `reader-pipeline`

Milestone 3 replaces the standalone `fluid-gloss` bridge in `apps/reader` with `crates/reader-pipeline::PipelineState` and `PipelineLayout`:

1. **Single-Pass Coordinate Authority (`BaseY -> ExpandedY -> ScreenY`):**
   * Feed measured Rune block heights (`SubPx`, re-measured strictly on document load or viewport-width change) into `reader-pipeline`.
   * All body blocks, interline gloss cards, margin gloss cards, and fold spines render from `PipelineLayout`'s `ScreenY` projection.
   * Folding a section that contains open glosses automatically suppresses those gloss cards from the viewport and reports `FoldSpineSummary::folded_gloss_count` on that spine—with zero manual coordinate synchronization in `apps/reader`.
2. **Zero-Jank `memo` + `Live` Animation Rule (`AGENTS.md`):**
   * Keep static prose blocks and card content behind `memo`.
   * Drive `doc-fold` collapse/expand heights and `ScreenY` positions through Rune `Live` bindings (`Live<f32>` / `Live<[f32; 4]>`) published from `PipelineState::step(dt)`—**never** trigger full-document view commits per animation tick.
   * Disable implicit Rune exit/layout transitions (`tx.instant()`, `instant_changes()`, `motion(Spring::NONE)`) on the Tier 1 animated fold/gloss subtree so only the virtual clock drives motion.
   * Keep the reader's stationary anchor stable via `reader-pipeline`'s `scroll_delta` on fold/unfold commits.

---

## 2. Markdown Section-Range Extraction

Extract hierarchical collapsible section ranges deterministically from any real Markdown document:

* **Eligible headings:** Every `H2` and `H3` block (`H1` document title is never collapsible).
* **Section body range:** For a heading at block index `h` with level `L` (`2` or `3`), its collapsible body spans `h + 1 .. end`, where `end` is the first subsequent heading with level `<= L` (or `blocks.len()` if none).
* **Empty-section guard:** If `h + 1 == end` (a heading immediately followed by a peer/parent heading or EOF), omit the fold affordance.
* **Nested sections:** Collapsing an `H2` cleanly absorbs any nested `H3` subsections within its range (leveraging `doc-fold`'s canonical merge).

---

## 3. Bringhurst Visual Design & Option A Hover Peek

### 3.1 Quiet Section-Heading Affordance (At Rest & Hover)

* **At rest:** Zero visible chevrons or chrome—headings look identical to Milestone 2.
* **On heading hover (or when section is folded):** Reveal a quiet chevron (`⌄` when open, `›` when folded) in the left gutter (`20 px` left of the `660 px` prose axis, aligned with hanging list markers so the vertical prose spine stays unbroken) in muted stone ink (`#8C857A`, darkening to `#7A4E2D` on direct hover).
* **Hit target:** `24 × 24 px` invisible hit area in the left gutter beside the heading, with pointer cursor on hover.

### 3.2 Editorial Fold Spine (Collapsed State)

When a section is folded, its heading and body range collapse into a single calm horizontal spine aligned strictly to the `660 px` prose measure:

* **Surface:** Warm recessed paper `#F4F1EA`, `1 px` top/bottom hairline rules (`#DFD9CC`), `4 px` radius (or subtle editorial band), `10 px` vertical / `14 px` horizontal padding, `12 px` vertical breathing margin above and below.
* **Typography:**
  * **Left:** Quiet `›` indicator + section heading title in `15 px` `Source Serif 4` Medium (`#2A2723`), truncated cleanly with ellipsis if needed.
  * **Right metadata:** `11.5 px` `IBM Plex Sans` Medium (`#666057`, tabular numerals), e.g., `6 blocks` (or `6 blocks · 1 gloss` when `folded_gloss_count > 0`).
* **Hover state:** Surface warms slightly (`#EFECE3`) and border deepens (`#C8BFB0`) with pointer cursor to signal click-to-unfold.

### 3.3 Option A: Zero-Shift Hover Peek (Wide Viewports `>= 1120 px`)

* Hovering a collapsed fold spine **never shifts prose or scroll position** (`0 px` layout shift).
* On wide viewports (`width >= 1120 px`), hovering a fold spine displays a calm, read-only preview card in the right margin lane (`292 px` wide, `#FAF8F3` surface, `1 px` dashed/hairline `#D6CFC2` border, `14 px` padding) aligned level with the spine:
  * **Header:** `PEEK · {section title}` (`11.5 px` uppercase `IBM Plex Sans` prefix + literal-case serif title).
  * **Body:** First 2–3 lines (~220 chars, ellipsized cleanly) of the folded section's opening prose in `14 px / 20 px` `Source Serif 4` (`#4A4740`), plus a quiet footer hint `Click spine to unfold`.
  * **Dismissal:** Moving the pointer off the spine immediately dismisses the peek card with zero layout shift.
* On narrow viewports (`width < 1120 px`), skip the margin peek card—hovering highlights the spine and clicking unfolds it directly.

### 3.4 Conditional Top-Bar Controls & `Esc` Unwind Order

* **At rest (zero open glosses, zero active folds):** Top bar is 100% identical to Milestone 1/2.
* **When sections are folded:** Show a quiet right-aligned `Unfold All` action (`11.5 px` `IBM Plex Sans`, `#666057`, hover `#7A4E2D`) beside the progress folio (and alongside `Esc · Close` if glosses are also open).
* **Layered `Esc` unwind (predictable & non-destructive):**
  1. If any gloss cards are open: `Esc` closes all open glosses first (preserving your folded reading workspace).
  2. If zero glosses are open and one or more sections are folded: `Esc` unfolds all folded sections cleanly, restoring the exact quiet baseline.

---

## 4. Semantic Keys (For E2E Verification)

Preserve all Milestone 1 & 2 keys (`reader:*`) and add:

* `reader:fold:toggle:{heading_block_index}` — left-gutter chevron hit target for collapsible `H2`/`H3` headings
* `reader:fold:spine:{fold_id}` — collapsed editorial fold spine
* `reader:fold:spine:gloss-badge:{fold_id}` — `N gloss` metadata badge (mounted only when `folded_gloss_count > 0`)
* `reader:fold:peek:{fold_id}` — Option A zero-shift margin peek card (mounted only while hovering a spine at `width >= 1120 px`)
* `reader:topbar:unfold-all` — conditional `Unfold All` top-bar button (mounted only when `>= 1` fold is active)

---

## 5. 4-Layer UI Test Plan

### Layer 1: Unit & Perf Regression Tests (`cargo test -p reader`)

* **Section-range parser:** Extracts exact `H2`/`H3` ranges, skips `H1` and empty headings, and nests `H3` inside parent `H2` cleanly.
* **Pipeline composition:** Folding a section containing an open gloss increments `folded_gloss_count` and suppresses the margin card; unfolding restores the gloss cleanly.
* **Layered `Esc` unwind:** First `Esc` closes open glosses while keeping folds active; second `Esc` unfolds all sections back to exact baseline.
* **Animation performance regression (`fold_cycle_is_fast_bounded_and_linear`):** Folding and unfolding sections executes with bounded view rebuilds (no per-tick full-document view commits), zero re-measurement callbacks during animation, and linear node count.

### Layer 2: Real User-Journey E2E Tests (Headless Rune + CI)

Drive default `apps/reader` (no `--scene` flag) using real pointer hover/click, resize, and `Esc`:

1. **`ui_m3_section_folded` (`1280×800`):** Hover H2 `1. Reading Is Not Passive Reception`, click `reader:fold:toggle:*`; assert `reader:fold:spine:*` renders aligned to the `660 px` prose measure, subsequent H2 (`2. ...`) pulls upward into view with zero overlap and zero `textCut`, and `reader:topbar:unfold-all` appears.
2. **`ui_m3_spine_hover_peek` (`1280×800`):** Hover the collapsed `reader:fold:spine:*`; assert `reader:fold:peek:*` appears in the right margin lane (`292 px` wide) with **exact `0 px` shift** on all body blocks and spines.
3. **`ui_m3_fold_with_gloss` (`1280×800`):** Open a gloss inside Section 1, then fold Section 1; assert the margin card is suppressed, `reader:fold:spine:gloss-badge:*` reports `1 gloss`, and clicking the spine unfolds Section 1 cleanly.
4. **`ui_m3_narrow_fold_and_esc` (`760×800`):** Fold Section 1 at narrow width; assert zero margin peek on hover, clean `660 px` spine with zero overflow, and pressing `Esc` restores the exact quiet baseline.

### Layer 3: Visual Design Review (Screenshots)

Capture full-window PNGs to `target/snaps/`:

* `target/snaps/ui_m3_section_folded.png`
* `target/snaps/ui_m3_spine_hover_peek.png`
* `target/snaps/ui_m3_fold_with_gloss.png`
* `target/snaps/ui_m3_narrow_fold.png`

Review visually for Bringhurst spine restraint, gutter alignment, peek-card typography, and zero clutter before merging.

### Layer 4: 3-Minute Human Dogfooding Gate

Run `cargo run -p reader` and verify:

1. At rest, does the page still feel 100% as calm as Milestone 2?
2. When you hover an `H2`/`H3` heading and click the left-gutter chevron, does the collapse feel instant and smooth (60 fps, zero lag)?
3. When you hover the collapsed fold spine on a wide window, does the margin peek appear with **zero page jump** and vanish cleanly when your cursor leaves?
4. If you open a gloss inside a section and fold that section, does the spine show the `1 gloss` count, and does clicking the spine (or pressing `Esc` twice) restore everything smoothly?