# UI Milestone 1 Specification: Pure Readable Markdown Shell

> **Scope:** `apps/reader` default launch experience (`cargo run -p reader -- [path/to/article.md]`)
> **Branch:** `feat/ui-m1-reader-shell` (branched from clean `main`)
> **Design Rule:** **Paper-Quiet by Default.** Opening `jenson` must immediately look and feel like a calm, readable scientific document—zero debug buttons, zero `1..8` mode triggers, zero raw coordinate/basis-point readouts, and zero unimplemented placeholder buttons.
> **CI Compatibility:** Existing `--scene smoke|fold|gloss|saliency|pipeline` flags remain intact as internal CI regression harnesses. Running `reader` with no `--scene` flag launches the real Reader UI shell.

## 1. CLI & Document Loading

* **Default launch (`cargo run -p reader`):** Loads a bundled, genuinely readable scientific/technical essay at `assets/sample_paper.md` (~1,200–1,800 words, with real H1/H2/H3 sections, paragraphs, blockquotes, bullet lists, inline code/math, fenced equation/code blocks, and numbered footnote/citation references so Milestones 2–5 can build directly on it).
* **File argument (`cargo run -p reader -- path/to/article.md`):** Loads any UTF-8 Markdown file from disk.
* **Graceful Error State:** If the file does not exist, cannot be read, or is empty, render a clean, centered paper-quiet message explaining the issue (never panic or show a blank screen).

## 2. Visual & Typographic Design

### 2.1 Color Palette (Warm Paper)

* **Canvas / Paper background:** `#FAF9F6`
* **Primary body ink:** `#1C1B18`
* **Secondary / metadata ink:** `#6B675E`
* **Hairline dividers & borders:** `#E6E2D8`
* **Code / equation block surface:** `#F2F0EA`
* **Scrollbar thumb:** `#C8C3B8` (hover/active `#9E988B`)

### 2.2 Responsive Layout Geometry

| Zone | Wide Viewport (`width >= 1060 px`) | Narrow Viewport (`width < 1060 px`) |
| :--- | :--- | :--- |
| **Quiet Top Bar** | Full width, `40 px` tall, `#FAF9F6` fill, `1 px` bottom border (`#E6E2D8`). Left: document title (from H1 or filename). Right: subtle reading progress (e.g., `18%`). | Same (`40 px` tall); title truncates cleanly without overlapping progress. |
| **Reading Column** | `660 px` wide, positioned left-of-center with `>= 48 px` left padding, leaving a clean `300 px` right margin lane + `32 px` gutter reserved for Milestone 2 gloss cards. | Full available width minus `32 px` horizontal padding on each side (`max-width: 660 px`), centered; right margin lane collapses completely. |
| **Vertical Rhythm** | `48 px` top padding, `96 px` bottom padding below the final block so the end of the paper breathes. | Same. |
| **Scrollbar Rail** | Far right edge, `12 px` wide, proportional scroll thumb. | Same. |

### 2.3 Typographic Hierarchy

All text blocks MUST use `.wrap().w_full()` so lines reflow cleanly at every viewport width with zero horizontal overflow or clipped glyphs.

* **H1 (Title):** `28 px`, bold, `1.25` line height, `24 px` bottom margin.
* **H2 (Section):** `21 px`, semibold, `1.35` line height, `32 px` top / `12 px` bottom margin.
* **H3 (Subsection):** `17.5 px`, semibold, `1.4` line height, `24 px` top / `8 px` bottom margin.
* **Body Paragraph:** `17 px`, regular, `1.65` line height, `16 px` bottom margin.
* **Blockquote:** `16.5 px`, `#4A4740`, `3 px` left accent border (`#D5CFC2`), `16 px` left padding.
* **Lists (Bulleted / Numbered):** `17 px`, `1.6` line height, `20 px` indent, `6 px` item spacing.
* **Fenced Code / Equation Block:** `14.5 px` monospace, `#F2F0EA` background, `6 px` radius, `14 px` padding.
* **Inline Styling:** Support bold, italic, and inline code spans cleanly within paragraphs and list items.

## 3. Natural Scrolling & Navigation

* **Mouse wheel / trackpad:** Smooth vertical scrolling clamped strictly to `[0, max_scroll]`.
* **Keyboard navigation:**
  * `Down` / `j`: scroll down by ~`48 px`
  * `Up` / `k`: scroll up by ~`48 px`
  * `PageDown` / `Space`: scroll down by ~`85%` of viewport height
  * `PageUp`: scroll up by ~`85%` of viewport height
  * `Home` / `End`: jump to top / bottom of document
* **Scrollbar rail:** Displays accurate proportional thumb position/height; clicking the track jumps proportionally to that position.
* **Scroll stability on resize:** Resizing between wide (`1280×800`) and narrow (`760×800`) clamps scroll cleanly without losing the document or overflowing `max_scroll`.

## 4. Semantic Keys (For E2E Verification)

Attach clean semantic keys to the shell subtree (invisible to the user):

* `reader:topbar`, `reader:title`, `reader:progress`
* `reader:viewport`, `reader:column`
* `reader:block:{index}` (for every rendered document block)
* `reader:scrollbar`, `reader:scroll-thumb`
* `reader:error` (only when file loading fails)

## 5. 4-Layer UI Test Plan

Every layer must pass before Milestone 1 is merged into `main`:

### Layer 1: Unit Tests (`cargo test -p reader`)
* Markdown parser handles headings (H1–H3), paragraphs, blockquotes, lists, fenced code blocks, inline formatting, Unicode math (`α`, `θ`, `∑`), long unwrapped tokens, and empty input without panicking.
* Scroll math clamps strictly to `[0, max_scroll]` (including documents shorter than the viewport where `max_scroll == 0`).
* Responsive layout breakpoint switches cleanly at `width >= 1060 px` vs `< 1060 px`.
* Missing/unreadable file produces the structured error state.

### Layer 2: Real User-Journey E2E Tests (Headless Rune + CI)
Drive `apps/reader` (default mode, **no `--scene` flag**) using real wheel/resize/key events and verify `.tree.json`:
1. **`ui_m1_wide` (`1280×800`):** Bundled `assets/sample_paper.md` loads cleanly; `reader:topbar`, `reader:column` (`<= 660 px` wide), `reader:block:0..`, and `reader:scrollbar` are present; zero `textCut` warnings; zero horizontal overflow; progress reads `0%`.
2. **`ui_m1_scrolled` (`1280×800`):** Send real wheel-scroll events (`~600 px` down); assert `reader:block:0` moved upward by the expected scroll delta, `reader:scroll-thumb` moved downward inside `reader:scrollbar`, and `reader:progress` increased above `0%`.
3. **`ui_m1_narrow` (`760×800`):** Render at narrow width; assert all blocks fit strictly inside `760 px` with zero horizontal overflow, zero `textCut` warnings, and clean vertical stacking.

### Layer 3: Visual Design Review (Screenshots)
Capture full-window PNGs to `target/snaps/`:
* `target/snaps/ui_m1_wide.png`
* `target/snaps/ui_m1_scrolled.png`
* `target/snaps/ui_m1_narrow.png`

Review visually for typography, whitespace, contrast, and zero developer clutter before merging.

### Layer 4: 3-Minute Human Dogfooding Gate
Run `cargo run -p reader` (and `cargo run -p reader -- <your-own-file.md>`) and verify:
1. Does the opening screen immediately look like a calm, readable article (not a debug tool)?
2. Does scrolling with your mouse wheel/trackpad feel smooth and predictable from top to bottom?
3. When you resize the window from wide (`1280 px`) to narrow (`760 px`), does text reflow cleanly with zero clipped lines or horizontal overflow?
4. Can you pass your own real `.md` file and read it comfortably?