# UI Milestone 6 Specification: Daily Reading Ergonomics (M6a & M6b)

> **Scope:** `apps/reader` real Reader UI shell (`cargo run -p reader -- [path/to/article.md]`)
> **Branches:** Split cleanly into two sequential branches off clean `main`:
>   - **M6a:** `feat/ui-m6a-markdown-engine` — `rune-markdown` parser swap, `H4–H6` fold boundary fix, and real-world GFM rendering.
>   - **M6b:** `feat/ui-m6b-search-and-files` — Rune `text-edit` + `native-file-dialog` enablement, in-document search (`/` / `Ctrl+F`), file opening (`Ctrl+O` / drag-and-drop / relative `.md` links).
> **Tier 1 Boundary:** Do **not** modify `crates/*`. All Tier 1 engines (`reader-pipeline`, `doc-fold`, `fluid-gloss`, `read-wear`, `span-anchor`, `core-units`) remain untouched.
> **Design Rule:** **Paper-Quiet by Default.** On launch, `assets/sample_paper.md` looks 100% identical to Milestone 5—zero persistent search bars, zero file-picker chrome, zero visual regressions.
> **Performance Rule (`AGENTS.md`):** Keep static prose blocks behind `memo` (keyed with document generation, highlight/cue state, and per-block search match state) and drive Tier 1 animations/wear via Rune `Live` bindings.
> **CI Compatibility:** Preserve all Milestone 1–5 (`ui_m1_*` through `ui_m5_*`) and `--scene smoke|fold|gloss|saliency|pipeline` checks with zero regressions.

---

# Part A — Milestone 6a: Markdown Engine & Real-World Constructs (`feat/ui-m6a-markdown-engine`)

## 1. Parser Swap to `rune-markdown` & Parity Gate

Replace the custom block parser in `apps/reader/src/reader/` with **`rune-markdown`** (already in the pinned Rune repository, zero new third-party crates):

* **Strict `sample_paper.md` Parity Gate:** Add a Layer 1 equivalence test proving `assets/sample_paper.md` produces the exact same block sequence, micro-typography (smart quotes, em-dashes, non-breaking spaces), `[1]`–`[4]` citations, and notation/glossary cues (`α`, `θ`, `span anchor`) before and after the swap.
* **`gloss.rs` Audit:** Audit `gloss.rs` where it scans raw Markdown source so footnote/citation definitions and inline cue offsets stay 100% consistent with `rune-markdown`'s parsed output.
* **Bug Fixes Included in Swap:** Fix `***bold-italic***` stray asterisks and indented fenced code blocks inside list items.

## 2. Structural & Typographic Constructs

### 2.1 Heading Levels (`H1–H6`) & Folding Fix
* Preserve true heading levels `1..=6` in `DocBlock`.
* **Folding boundary fix:** Only `H2` and `H3` remain collapsible sections (keeping the left gutter calm). `H4–H6` headings render with distinct restrained Bringhurst hierarchy (e.g., `H4` small-caps/semibold body size, `H5–H6` italic/muted) and **never** prematurely terminate an enclosing `H2` or `H3` fold range.

### 2.2 Bringhurst Book-Style GFM Tables
* **Visual style:** Classic Bringhurst book tables—top hairline, header bottom hairline, and table bottom hairline only (`#D8D2C5`), **zero vertical gridlines**, subtle column alignment (`left` / `center` / `right`), tabular numerals, and clean cell text wrapping inside the `660 px` measure.
* **Single-block data model:** Represent each table as **one `DocBlock`** (so `doc-fold`, `read-wear`, and M6b search work seamlessly), joining cell text with `\t` (columns) and `\n` (rows) alongside a deterministic cell-to-byte-range map.
* **Layout:** Build tables from Rune rows and columns (not terminal `grid()`).
* **Honest M6a highlight boundary:** Exclude table cells from M5 drag-to-highlight creation in M6a (do not silently drop drags or create broken byte ranges). Inline citations/glossary cues and links inside cells remain clickable; interline glosses triggered from a table cell open cleanly beneath the table block.

### 2.3 Nested Lists, Task Lists, Nested Blockquotes & Thematic Breaks
* **Nested lists:** Track list nesting depth (`0, 1, 2…`) with calm hanging indentation while keeping the `34 px` left-margin wear hairline collision-free.
* **Task lists:** Render `[ ]` and `[x]` with quiet editorial checkboxes (muted stone outline / checked warm accent, read-only) rather than literal bracket text.
* **Nested blockquotes:** Preserve nesting depth (and lists inside blockquotes) with quiet stepped left hairlines (`1.5 px` `#D6CFC2`).
* **Thematic breaks (`---`):** Render as a centered, restrained editorial rule (`#DCD6CA`) with balanced vertical breathing room. Because rules have no text, selection, highlighting, and gloss scanning must skip them cleanly.

### 2.4 Inline Formatting, Links & Calm Fallbacks
* **Strikethrough (`~~text~~`):** Render with a clean horizontal strike decoration.
* **Internal `#heading` anchors:** Generate deterministic GitHub-style heading slugs. Clicking an internal `#anchor` link unfolds any collapsed section containing the target heading and scrolls smoothly to it.
* **External links (`http://`, `https://`, `mailto:`) & Autolinks:** Style with a quiet archival underline (distinct from `#C8C0B2` glossary hairlines), show a calm destination preview (`reader:link:preview`) in the bottom-right corner on hover, and open external URLs via `tx.open_url(...)`.
* **Relative `.md` links:** Render as links with hover preview in M6a; clicking routes to M6b's file-open flow (in M6a, show a quiet non-destructive status note or no-op until M6b wires file switching).
* **Calm fallbacks (deferred constructs):**
  * **Images (`![alt](src)`):** Render as a quiet typographic placeholder (`[Figure: alt text]`, or `[Figure]` if alt is empty) without pulling image decoders into M6.
  * **Raw inline HTML & `$$` math blocks:** Render cleanly as plain source text without panicking or corrupting layout.

---

# Part B — Milestone 6b: In-Document Search & File Opening (`feat/ui-m6b-search-and-files`)

## 3. Early Feature & CI Compile Gate (Step 0 of M6b)

Before writing any M6b UI code:
1. Enable Rune's `text-edit` and `native-file-dialog` features in `apps/reader/Cargo.toml`.
2. Verify local compilation and push a tiny compile-only check (or verify via CI) confirming Ubuntu (`rune-dbus`) and Windows CI jobs build and pass cleanly with both features enabled.

## 4. In-Document Search (`/` and `Ctrl+F`)

### 4.1 Quiet Floating Search Slip
* **Trigger:** Pressing `/` (unmodified, when `!tx.text_focused()`) or `Ctrl+F` (`(mods.ctrl || mods.cmd) && !mods.alt`) opens a compact floating paper slip (`reader:search:bar`) docked cleanly beneath the top-right header (`#FAF8F3` surface, `#CFC8BA` hairline border, soft warm drop shadow matching M5's toolbar).
* **Input widget:** Rune's `text_input(...).single_line()` (`reader:search:input`) with native caret, selection, clipboard, undo, and IME.
* **Controls & navigation:**
  * Case-insensitive substring search across all text-bearing blocks (including table cells).
  * Tabular match counter (`reader:search:count`), e.g., `2 / 7` (or `0 matches` when non-empty query has no hits).
  * `Enter` steps to the next match; `Shift+Enter` steps to the previous match (wrapping cleanly around the document).
  * **Auto-unfold on step:** Stepping to a match inside a collapsed section (manual fold or `Focus` fold) automatically unfolds that section and scrolls the match cleanly into view.

### 4.2 Visual Match Separation & Performance Guardrail
* **Distinct match styling:** Render search matches with a cool slate-tint wash/underline (with a slightly stronger accent on the active match) that stays visually distinct from warm `#F3E3BC` highlights and `#DDE0D6` drag selection.
* **Per-block `memo` isolation:** Include a per-block search match signature in each block's `memo` key so typing in the search box **only** rebuilds blocks whose match ranges or active-match state actually changed—never the whole document.

### 4.3 Focus Guard & Updated Layered `Esc` Unwind
* **Global key guard:** Guard global `on_key` shortcuts (`s`, `f`, `h`, `r`, `/`, arrow/space scroll) with `!tx.text_focused()` so typing inside the search input never triggers reader actions or scrolls the page.
* **Updated `Esc` unwind order:** Handle `Esc` inside `on_input_key` so it closes the search bar and clears search highlights **first**, before global `Esc` layers run:
  1. Search bar open → close search bar and clear search matches.
  2. Text selection active → clear selection and dismiss toolbar.
  3. Gloss cards open → close all open glosses.
  4. `Focus` active or sections folded → exit `Focus` / unfold all sections.
  5. Skim Mode active → turn Skim Mode off.

## 5. File Opening (`Ctrl+O`, Drag-and-Drop & Relative `.md` Links)

### 5.1 Supported Open Flows
* **Native file picker (`Ctrl+O`):** Pressing `(mods.ctrl || mods.cmd) && !mods.alt && O` invokes `tx.open_file(...)` filtered to Markdown extensions (`.md`, `.markdown`, `.txt`).
* **Window drag-and-drop:** Wire `on_drop_files` with `accepts_extensions` so dropping a `.md` file onto the reader window opens it directly (and is directly testable in `rune-headless` via `drop_files`).
* **Relative `.md` links:** Clicking a relative `.md` link resolves the path against the current document's directory and routes through the same file-open handler.

### 5.2 Clean Document Reset & Unsaved-Highlight Confirmation
* **Fresh state + `memo` generation bump:** Opening a new file resets scroll position (`0`), folds, open glosses, read wear, search state, and highlights, and **increments the document generation counter** so `memo` cleanly remounts all blocks (never reuse `R` reload's carry-over path).
* **Error resilience:** Missing files, unreadable paths, or non-Markdown targets display a brief, calm status notice without losing or corrupting the currently open document.
* **Unsaved-highlight confirmation (`reader:file:confirm`):**
  * If zero highlights exist → open the new file immediately.
  * If `>= 1` highlight exists → show a quiet top-right inline paper slip (`Discard N highlights and open <filename>?  Open · Cancel`) rather than an OS modal popup. Pressing `Enter` or clicking `Open` proceeds; pressing `Esc` or clicking `Cancel` aborts cleanly and preserves the current document.

---

# Part C — Semantic Keys & 4-Layer UI Test Plan

## 6. Semantic Keys

Preserve all Milestone 1–5 keys (`reader:*`) and add:
* **M6a:**
  * `reader:table:{block_idx}` — Bringhurst GFM table block
  * `reader:hr:{block_idx}` — thematic break (`---`)
  * `reader:link:preview` — quiet bottom-right hover destination preview
* **M6b:**
  * `reader:search:bar` — floating search slip container
  * `reader:search:input` — single-line search text input
  * `reader:search:count` — tabular `current / total` match counter
  * `reader:file:confirm` — quiet inline discard-highlights confirmation slip

## 7. 4-Layer UI Test Plan

### Layer 1: Unit & Perf Regression Tests (`cargo test -p reader`)
* **M6a:**
  * `sample_paper_parity`: `assets/sample_paper.md` parses identically under `rune-markdown` (blocks, typography, citations, glossary cues).
  * `h4_does_not_end_h3_fold`: `H4–H6` stay inside parent `H2`/`H3` folds.
  * `gfm_constructs_parse`: tables (cell-to-byte map), nested lists, task lists, nested quotes, `---`, strikethrough, `#anchor` slugs, `[Figure: alt]`.
* **M6b:**
  * `search_matches_and_memo_isolation`: case-insensitive matching across prose and tables; typing only rebuilds blocks whose match set changed (`0` unrelated block rebuilds, `0` layout re-measures).
  * `search_auto_unfolds_hidden_match`: stepping to a match inside a folded section unfolds it.
  * `esc_closes_search_before_selection_and_glosses`: verifies the 5-layer `Esc` order and `!tx.text_focused()` key isolation.
  * `open_file_resets_state_and_bumps_generation`: opening a new file clears highlights/wear/folds and increments generation; invalid paths leave current document intact; `>= 1` highlight triggers confirmation state.

### Layer 2: Real User-Journey E2E Tests (Headless Rune + CI)
* **M6a (`ui_m6a_*`):**
  1. **`ui_m6a_gfm_showcase` (`1280×800`):** Open a dedicated GFM fixture (`assets/gfm_showcase.md` or test fixture) containing a Bringhurst table, nested/task lists, nested blockquote, `H4`, `---`, strikethrough, `[Figure: alt]`, and links; assert zero `textCut`/overflow and clean table alignment.
  2. **`ui_m6a_anchor_jump_unfold` (`1280×800`):** Fold a target section, click an internal `#anchor` link pointing into it, and assert the section unfolds and scrolls into view.
* **M6b (`ui_m6b_*`):**
  1. **`ui_m6b_search_and_unfold` (`1280×800`):** Fold Section 1, press `Ctrl+F` (or `/`), type a query that matches inside Section 1, press `Enter`, assert `reader:search:bar` and `reader:search:count` render cleanly, Section 1 auto-unfolds, typing `s`/`f`/`h` does not trigger Skim/Focus/Highlight, and `Esc` closes search cleanly.
  2. **`ui_m6b_drop_file_and_confirm` (`1280×800`):** Create a highlight, trigger `drop_files` with a second `.md` file, assert `reader:file:confirm` appears; confirm open, assert the new document loads cleanly at `0%` with zero leftover highlights/blocks from the previous file.

### Layer 3: Visual Design Review (Screenshots)
Capture full-window PNGs to `target/snaps/`:
* **M6a:** `ui_m6a_gfm_showcase.png`, `ui_m6a_gfm_narrow.png`
* **M6b:** `ui_m6b_search_active.png`, `ui_m6b_file_confirm.png`

### Layer 4: Human Dogfooding Gate
* **M6a:** Open 2–3 real, messy Markdown files (`cargo run -p reader -- <path.md>`) and verify tables, nested lists, task lists, `H4` headings inside folded `H3`s, and `#anchor` / external links feel calm and readable.
* **M6b:** Test `Ctrl+F` and `/` typing speed, stepping into folded sections, `Ctrl+O` native file picker on Windows, dragging a `.md` file from Explorer onto the window, and the `Discard N highlights?` inline slip.