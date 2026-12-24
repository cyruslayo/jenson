# UI Milestone 4 Specification: Skim Mode & Live Read Wear

> **Scope:** `apps/reader` real Reader UI shell (`cargo run -p reader -- [path/to/article.md]`)
> **Branch:** `feat/ui-m4-skim-and-wear` (branched from clean `main` after Milestone 3 merge)
> **Tier 1 Engine Wired:** `crates/read-wear` via `crates/reader-pipeline` (`PipelineState`, `PipelineLayout`, `SetFocus`, idle-gated dwell, and `ScreenY` scrollbar wear marks).
> **Scope Decision (Option A):** Milestone 4 focuses strictly on **Skim Mode + Live Read Wear + Scrollbar Marks**. `FoldToHighInterest` ("Focus" folding) is deferred to Milestone 5 so it can combine real `span-anchor` highlights with accumulated read wear.
> **Design Rule:** **Paper-Quiet by Default.** On launch, Skim Mode is **off** (`100%` ink everywhere) and the scrollbar starts completely blank. A single quiet `Skim` toggle (`S` key) sits in the top bar; live read wear emerges gradually only as you actually dwell on prose.
> **CI Compatibility:** Preserve all Milestone 1 (`ui_m1_*`), Milestone 2 (`ui_m2_*`), Milestone 3 (`ui_m3_*`), and `--scene smoke|fold|gloss|saliency|pipeline` checks with zero regressions. Do **not** modify `crates/*`.

## 1. Deterministic Structural Saliency Scorer

Real Markdown files loaded from disk do not carry manual saliency tags. Add a pure, deterministic structural scorer in `apps/reader/src/reader/wear.rs` that assigns each block a `Bps` saliency weight (`0..=10_000`) for `read-wear`:

* **High saliency (`10_000 bps` — stays `100%` ink in Skim Mode):**
  * Headings (`H1`, `H2`, `H3`)
  * Blockquotes and fenced code / equation blocks
  * The **opening lead paragraph** immediately following any `H1`, `H2`, or `H3` heading
  * Any block containing an active notation/glossary or citation cue (`[1]`–`[4]`, `α`, `θ`, `span anchor`)
* **Supporting elaboration (`~2_000–3_500 bps` — steps down smoothly in Skim Mode):**
  * Subsequent body paragraphs and list items within a section
* **Comfortable Dimming Floor (`~45%` ink):**
  * Configure `read-wear` / ink interpolation so dimmed elaboration blocks settle at an effective **`~45%` ink opacity** on warm `#F9F7F2` paper—strictly respecting `read-wear`'s Kani-proven `>= 35%` floor while remaining comfortably legible during a fast scan.

## 2. Skim Mode UX & Hover-to-Restore

### 2.1 Quiet Top-Bar Toggle & Keyboard Shortcut
* **Top bar (`reader:topbar:skim`):** A restrained `11.5 px` `IBM Plex Sans` Medium text toggle (`Skim`) in the top-bar right cluster alongside the progress folio (`0%`), `Unfold All`, and `Esc · Close`.
  * **Off (default):** `#666057` muted ink.
  * **On:** Warm archival accent `#7A4E2D` with a subtle hairline underline (no loud pill or toggle switch).
* **Keyboard shortcut:** Pressing `S` (lowercase or uppercase, when not modified by Ctrl/Alt/Cmd) toggles Skim Mode on/off.
* **Layered `Esc` unwind:**
  1. If any gloss cards are open → close all open glosses.
  2. Else if any sections are folded → unfold all sections.
  3. Else if Skim Mode is active → turn Skim Mode off, restoring `100%` ink everywhere.

### 2.2 Hover-to-Restore (`SetFocus`)
* While Skim Mode is active, hovering any dimmed block calls `PipelineOp::SetFocus(Some(block_id))`, smoothly restoring that block to **`100%` ink** with **zero layout shift**.
* Moving the pointer off the block calls `PipelineOp::SetFocus(None)`, letting it fade smoothly back to its dimmed level.
* Opening a gloss anchored to a dimmed block also keeps that anchor block at `100%` ink while the gloss is open.

## 3. Live Read Wear & Bringhurst Patina Cues

### 3.1 Idle-Gated Dwell Accumulation
* Feed viewport bounds and pointer/scroll activity into `PipelineState::step(dt)` so dwell accumulates **only** while the reader is actively engaged (pausing automatically once idle).
* Blocks that accumulate real read wear naturally warm up in `read-wear` so previously studied paragraphs stay higher-contrast when Skim Mode is toggled on.

### 3.2 Scrollbar Wear Marks (Right Rail)
* Project `PipelineLayout`'s `ScreenY` wear bands onto the existing **`12 px` right-edge scrollbar rail** (`reader:wear:rail-mark:{idx}`):
  * Subtle warm ochre/sepia tint (`#C9A97E` at low-to-medium alpha proportional to dwell intensity), rendered **behind** the scrollbar thumb so navigation remains crisp.
  * Automatically re-projects in folded `ScreenY` coordinates whenever sections fold/unfold or interline glosses expand.
  * Clicking a wear mark on the rail jumps proportionally to that region via the existing scrollbar-track click handler.

### 3.3 Subtle Left-Margin Patina Hairline
* Once a prose block crosses a meaningful dwell threshold (zero patina at `t = 0`), fade in an ultra-subtle **`2 px` vertical hairline** (`#D4C4A8`, max opacity `~0.65`) along the outer left edge of that block (`reader:wear:margin-patina:{idx}`).
* **Zero collision rule:** Offset the patina hairline cleanly into the outer left margin (`>= 28 px` left of the `660 px` prose axis on wide viewports; omitted on narrow `< 760 px` viewports where horizontal margin is tight) so it **never** collides with hanging list markers (`1.`, `•`) or heading fold chevrons (`⌄`).

## 4. Performance Guardrail (`AGENTS.md` Rule)

* **Zero per-tick full-document view commits:** Keep static prose blocks behind `memo` and drive skim-opacity transitions and live wear patina strictly through Rune `Live<f32>` bindings updated in `poll` from `PipelineState::step(dt)`.
* Quantize scrollbar wear-mark updates (e.g., only republish when a mark's quantized intensity or folded `ScreenY` bucket changes) so idle or steady reading stays at near-zero CPU.

## 5. Semantic Keys (For E2E Verification)

Preserve all Milestone 1–3 keys (`reader:*`) and add:
* `reader:topbar:skim` — quiet `Skim` toggle button in the top bar
* `reader:wear:rail-mark:{idx}` — subtle warm wear band on the `12 px` scrollbar rail (mounted only when dwell > 0)
* `reader:wear:margin-patina:{idx}` — subtle `2 px` left-margin dwell hairline (mounted only when block dwell crosses threshold on wide viewports)

## 6. 4-Layer UI Test Plan

### Layer 1: Unit & Perf Regression Tests (`cargo test -p reader`)
* **Structural saliency scorer:** Headings, blockquotes, code blocks, section lead paragraphs, and cue-bearing blocks score `10_000 bps`; elaboration paragraphs score lower and never drop below the `~45%` effective ink floor (`>= 35%` Tier 1 invariant).
* **Layered `Esc` unwind:** `Esc` clears glosses first, then folds, then Skim Mode off.
* **Idle-gated dwell & scrollbar projection:** Active dwell produces wear marks in `ScreenY`; idle time produces zero additional wear; folding a section re-projects rail marks cleanly.
* **Animation performance regression (`skim_and_wear_are_fast_bounded_and_linear`):** Toggling Skim Mode, hovering across blocks, and stepping dwell ticks executes with bounded view rebuilds (zero per-tick full-document view commits), zero layout re-measurement callbacks, and linear node count.

### Layer 2: Real User-Journey E2E Tests (Headless Rune + CI)
Drive default `apps/reader` (no `--scene` flag) using real clicks, hover, keyboard `S`/`Esc`, and virtual-clock dwell:
1. **`ui_m4_skim_active` (`1280×800`):** Click `reader:topbar:skim` (or press `S`); assert headings/lead paragraphs remain `100%` ink while elaboration paragraphs dim cleanly to the `~45%` floor, with **exact `0 px` layout shift** and zero `textCut`/overflow.
2. **`ui_m4_skim_hover_restore` (`1280×800`):** With Skim Mode active, hover a dimmed elaboration paragraph; assert that paragraph restores to `100%` ink with `0 px` layout shift while neighboring dimmed paragraphs stay dimmed.
3. **`ui_m4_wear_marks` (`1280×800`):** Accumulate active reading dwell on visible blocks; assert `reader:wear:rail-mark:*` appears inside `reader:scrollbar` and `reader:wear:margin-patina:*` appears in the left margin with zero collision against prose, list markers, or fold chevrons.
4. **`ui_m4_narrow_skim_and_esc` (`760×800`):** Toggle Skim Mode at narrow width, verify clean rendering with zero overflow and no cramped left-margin patina collision, then press `Esc` and assert Skim Mode turns off and all blocks return to `100%` ink.

### Layer 3: Visual Design Review (Screenshots)
Capture full-window PNGs to `target/snaps/`:
* `target/snaps/ui_m4_skim_active.png`
* `target/snaps/ui_m4_skim_hover_restore.png`
* `target/snaps/ui_m4_wear_marks.png`
* `target/snaps/ui_m4_narrow_skim.png`

Review visually for Bringhurst ink contrast (`~45%` floor legibility), quiet `Skim` toggle restraint, subtle scrollbar ochre marks, and zero margin clutter before merging.

### Layer 4: 3-Minute Human Dogfooding Gate
Run `cargo run -p reader` and verify:
1. On launch, does the page look 100% as calm as Milestone 3 (Skim off, blank scrollbar)?
2. Press `S` (or click `Skim`): do headings, equations, and lead paragraphs pop cleanly while elaboration paragraphs soften to a comfortable, still-readable `~45%` ink?
3. Sweep your mouse over a dimmed paragraph: does it glide back to `100%` ink smoothly with zero stutter or layout shift?
4. Read a section for 15–20 seconds: do subtle warm wear marks appear on the right scrollbar rail and left margin without distracting from the prose, and does `Esc` restore the quiet page cleanly?