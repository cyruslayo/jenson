# UI Milestone 2 Specification: Clickable Margin & Interline Glosses

> **Scope:** `apps/reader` real Reader UI shell (`cargo run -p reader -- [path/to/article.md]`)
> **Branch:** `feat/ui-m2-clickable-glosses` (branched from clean `main` after Milestone 1 merge)
> **Tier 1 Engine Wired:** `crates/fluid-gloss` (reusing `core-units` fixed-point `SubPx`, `Bps`, `Millis`, `BaseY`, `ExpandedY`, `BlockId`, `GlossId`)
> **Design Rule:** **Paper-Quiet by Default.** Opening a document looks identical to Milestone 1—zero open cards, zero debug controls, zero uninvited visual noise. Subtle typographic cues invite clicks; clicking reveals calm marginalia (wide) or smooth interline expansion (narrow); `Esc` restores the quiet page.
> **CI Compatibility:** Preserve all Milestone 1 (`ui_m1_*`) and `--scene smoke|fold|gloss|saliency|pipeline` checks with zero regressions. Do **not** modify `crates/*`.

## 1. Real Markdown Gloss & Citation Extraction

Milestone 2 replaces synthetic fixture structs with real Markdown parsing so any `.md` document can participate naturally:

1. **Citation / Footnote Definitions:**
   * Parse standard Markdown reference/footnote blocks at the bottom of a document (e.g., `[^1]: ...` or `[1]: ...` or numbered items under a `## References` heading).
   * Support **2nd-degree nested citations**: if reference `[1]`'s body itself mentions `[2]`, clicking `[2]` inside the open margin/interline card unravels the 2nd-degree gloss (bounded cleanly by `fluid-gloss`'s depth cap).
2. **Scoped Term / Symbol Definitions:**
   * Parse an optional lightweight `## Glossary` or `## Notation` section (e.g., `- **α** — ...` or `- \`alpha\` — ...`) into `fluid-gloss` scoped definitions.
   * Match defined terms/symbols and inline citations (`[1]`, `[^1]`) strictly inside **prose runs**—never inside inline `` `code` `` or fenced code/equation blocks.
3. **Bundled `assets/sample_paper.md`:**
   * Ensure `assets/sample_paper.md` includes clean definitions for its `[1]`–`[4]` references (with at least one reference citing another to exercise 2nd-degree unraveling) plus 2–3 notation/term entries (`α`, `θ`, `span anchor`).

## 2. Bringhurst Marginalia & Interline Styling

### 2.1 Quiet Inline Cues (At Rest)
* **Citation markers (`[1]`–`[4]`):** Bound to the preceding word with `\u{00A0}`. Rendered in `Source Serif 4` at `15.5 px` (slightly smaller optical scale) in warm muted ink (`#5C5449`). On hover or when open, shift cleanly to a restrained archival accent (`#7A4E2D`) with a subtle underline—never loud neon pills.
* **Defined terms / symbols:** Normal body ink (`#1F1D1A`) with a whisper hairline underline (`#C8BFB0`) that deepens to `#7A4E2D` on hover or when open.

### 2.2 Margin Cards (Wide Viewports)
* **Surface:** Warm marginalia tint `#F4F1EA`, `1 px` hairline border `#E5DFD3`, `4 px` corner radius, `14 px` horizontal / `12 px` vertical padding.
* **Typography:**
  * **Header row:** `11.5 px` uppercase `IBM Plex Sans` Medium, `+0.06em` tracking, `#666057` (e.g., `REFERENCE [1]` or `NOTATION · α`), paired with a quiet `×` close button on the right.
  * **Card body:** `14.5 px / 21 px` `Source Serif 4` Regular, `#2A2723`, `.wrap().w_full()`.
  * **Nested citation cues** inside a card use the same restrained `#7A4E2D` clickable cue style.
* **Zero Prose Shift:** Opening, stacking, or closing margin cards MUST keep all body prose blocks at their exact baseline `y` coordinates (`0 px` shift).

### 2.3 Interline Cards (Narrow Viewports)
* When the viewport is too narrow for the margin lane, `fluid-gloss` automatically routes open glosses to **interline expansion** directly beneath the anchor block.
* **Surface:** Full reading-column width (`w_full()`), `#F4F1EA` fill, `2 px` left accent rule (`#C8BFB0`), `14 px` padding, `8 px` vertical breathing gap.
* **Anchor Stability:** Expanding or collapsing an interline card pushes subsequent blocks downward/upward smoothly while keeping the anchor paragraph stationary via `fluid-gloss`'s `scroll_delta`.
* **2nd-Degree Unraveling:** Nested interline cards indent cleanly (`+20 px` left offset) beneath their parent card with a subtle vertical guide rule.

### 2.4 Quiet Top Bar Hint
* At rest (zero open glosses): top bar is **100% identical** to Milestone 1.
* When one or more glosses are open: show a quiet, right-aligned `Esc · Close` action (`11.5 px` `IBM Plex Sans`, `#666057`) beside the progress folio.

## 3. Responsive Margin Geometry & Measured-Height Bridge

### 3.1 Responsive Breakpoint (`1120 px`)
To prevent squeezing the margin lane on medium-wide windows:
* **Wide Margin Mode (`width >= 1120 px`):**
  * Reading column remains `660 px` wide.
  * Margin card width: `292 px` with a `36 px` gutter between prose and margin card, and `>= 24 px` clearance before the `12 px` scrollbar rail.
  * Left breathing margin eases smoothly between `64 px` (at `1120 px` width) and `192 px` (at `>= 1280 px` width) so both the Renaissance asymmetric canon at `1280 px` and a clean non-overlapping margin lane at `1120 px` hold.
* **Narrow Interline Mode (`width < 1120 px`):**
  * Margin lane collapses completely; reading column centers cleanly (identical to Milestone 1 down to `520 px` width).
  * `fluid-gloss` effective config disables margin placement so open cards seamlessly render as interline expansions.

### 3.2 Exact Measured-Height Bridge
* Measure Rune's actual wrapped block rects strictly on **document load** or **viewport-width change** (never mid-scroll) and convert them to fixed-point `SubPx` heights for `fluid-gloss`.
* Disable Rune's implicit exit/layout transitions on the Tier 1 animated gloss subtree so only `fluid-gloss`'s virtual clock (`step(dt)`) drives expansion/collapse motion with zero ghosting or clipped text.

## 4. Interactions & Keyboard Controls

* **Click inline cue (`[1]` or defined term):** Toggles that gloss open/closed (re-anchoring cleanly if clicked from a different paragraph).
* **Click nested cue inside an open card:** Unravels 2nd-degree gloss (or shows subtle `Depth limit` note if already at max depth).
* **Click `×` on a card:** Closes that specific gloss (and any 2nd-degree child attached to it).
* **Press `Esc` (or click top-bar `Esc · Close`):** Closes all open glosses cleanly and restores exact baseline layout.

## 5. Semantic Keys (For E2E Verification)

Preserve all Milestone 1 keys (`reader:*`) and add:
* `reader:cue:{block_index}:{gloss_id}` — clickable inline cue span/hit target
* `reader:gloss:margin:{gloss_id}` — open margin card
* `reader:gloss:interline:{gloss_id}` — open interline card
* `reader:gloss:close:{gloss_id}` — card `×` close button
* `reader:topbar:reset` — quiet `Esc · Close` top-bar button (mounted only when a gloss is open)

## 6. 4-Layer UI Test Plan

### Layer 1: Unit Tests (`cargo test -p reader`)
* Markdown parser extracts footnote/reference definitions, nested 2nd-degree references, and glossary/notation entries without panicking on messy or reference-free files.
* Inline cue matcher matches `[1]` and defined terms in prose only—never inside inline code or fenced blocks.
* Responsive layout math switches cleanly at `1120 px` and guarantees non-overlapping `left_margin + 660 + 36 + 292 + 24 + 12 <= width` for all `width >= 1120`.
* Measured-height `SubPx` bridge and `Esc` unwind restore exact baseline state.

### Layer 2: Real User-Journey E2E Tests (Headless Rune + CI)
Drive default `apps/reader` (no `--scene` flag) using real pointer clicks, resize, and `Esc`:
1. **`ui_m2_wide_quiet` (`1280×800`):** Zero open gloss cards; identical calm baseline to M1; inline cues present with zero `textCut` or overflow.
2. **`ui_m2_margin_open` (`1280×800`):** Click two distinct inline cues (e.g., `[1]` and a term/citation in a nearby paragraph); assert two `reader:gloss:margin:*` cards appear in the right margin lane with `>= 12 px` vertical separation, **exact `0 px` body block shift**, zero `textCut`, and `reader:topbar:reset` visible.
3. **`ui_m2_narrow_interline` (`760×800`):** Click `[1]` at narrow width; assert zero margin cards, one `reader:gloss:interline:*` card directly beneath its anchor block, subsequent blocks shifted downward by the card height, anchor block stationary, and all rects within `760 px`.
4. **`ui_m2_unravel_and_esc` (`1280×800`):** Click `[1]`, then click a nested citation inside the open card to unravel 2nd-degree gloss; verify both cards render cleanly with zero overlap; press `Esc` and assert all gloss cards and `reader:topbar:reset` disappear and baseline rects match `ui_m2_wide_quiet`.

### Layer 3: Visual Design Review (Screenshots)
Capture full-window PNGs to `target/snaps/`:
* `target/snaps/ui_m2_margin_open.png`
* `target/snaps/ui_m2_narrow_interline.png`
* `target/snaps/ui_m2_unravel.png`

Review visually for Bringhurst marginalia proportions, quiet cue restraint, card typography, and zero clutter before merging.

### Layer 4: 3-Minute Human Dogfooding Gate
Run `cargo run -p reader` and verify:
1. At rest, does the page still feel just as calm as Milestone 1, while making it obvious that `[1]` and defined terms are clickable?
2. On a wide window, does clicking `[1]` open a crisp margin card without your eye losing its place in the paragraph?
3. When you drag the window narrow (`< 1120 px`), does the open card transition cleanly to interline expansion without clipping or jumping?
4. Does clicking a nested reference unravel smoothly, and does `Esc` return the page to quiet immediately?