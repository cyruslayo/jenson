# UI Milestone 5 Specification: Highlights, Reload & Focus Folding

> **Scope:** `apps/reader` real Reader UI shell (`cargo run -p reader -- [path/to/article.md]`)
> **Branch:** `feat/ui-m5-highlights-and-focus` (branched from clean `main` after Milestone 4 merge)
> **Tier 1 Engines Wired:** `crates/span-anchor` and `doc-fold`'s `AggregateTargets`, both via `crates/reader-pipeline`.
> **Gesture Decision:** **Native drag selection**, then `H` or a small toolbar. Sentence/clause click selection is deferred.
> **Design Rule:** **Paper-Quiet by Default.** On launch the page looks identical to Milestone 4: no highlights, no toolbar, no `Focus` control. The toolbar exists only while text is selected; `Focus` appears only once a highlight exists. All colors and the read-wear cutoff are provisional until Layer 3 and Layer 4 review.
> **CI Compatibility:** Preserve all `ui_m1_*` through `ui_m4_*` and `--scene smoke|fold|gloss|saliency|pipeline` checks with zero regressions. Do **not** modify `crates/*`.

**Out of scope:** sentence/clause click selection, saving highlights to disk, notes or multiple highlight colors, highlights inside gloss cards. Highlights live in memory for the session only, but they survive reloading the file with `R` (§4).

## 1. Selecting Text

* Give each block's main text element a stable key, `reader:text:{idx}`, and `.selectable(true)`. Set `.selection_group(true)` on the prose column so a drag can cross blocks. Top bar, gloss cards, fold spines, and peeks stay unselectable.
* Rune then provides drag, double-click word, triple-click paragraph, `Shift+click` extend, and `Ctrl+C`. Do not reimplement these.
* Selection wash: cool sage-grey `#DDE0D6` via `.selection_color`, so it reads as different from a warm saved highlight (§3). Muted `#666057` text on it must also keep WCAG AA contrast.
* Listen with `on_selection_change` on the column. While `dragging()` is true, call `tx.live_only()` so a drag causes no view commits.
* **Known limit:** a drag that *starts on* a citation or glossary cue selects nothing, because the cue owns that press. It must not open the gloss either. To include a cue, start just before it. Do not make cues selectable to work around this: they are separate text elements, so copied text and selection order would be wrong.
* Cue clicks, chevron clicks, hover-to-restore, and `S`/scroll keys keep working while text is selectable.

### 1.1 Displayed vs Authored Bytes (Required Mapping)

Cue-bearing blocks use `El::conceal`. Rune reports selection ranges in **displayed** bytes (concealed text removed), but `TextHighlight` and `span-anchor` need **authored** bytes. List items also prepend a marker to the drawn text.

Add pure helpers in `apps/reader/src/reader/highlight.rs`:

* `displayed_to_authored(range, concealed, marker_len) -> Option<Range<usize>>`, returning offsets into `Block.text`.
* When an endpoint touches a concealed cue, the start maps **after** it and the end maps **before** it. A cue is included only when the selection extends past both sides of it.
* When a selection continues into another block, the shared edge counts as passed: a citation ending the first paragraph is included.
* A selection covering only a list marker or only a cue returns `None`.
* `TextHighlight` ranges on a list item add `marker_len` back.

Use `Block.text` for every `span-anchor` call, never `Block.label`.

## 2. Creating & Removing Highlights

### 2.1 Selection Toolbar
* On release of a non-empty selection, mount `reader:selection:toolbar` above the first selected line, or below the last line when there is no room under the top bar. Clamp it inside the window.
* One quiet text action, `Highlight · H`, in `11.5 px` `IBM Plex Sans` Medium on paper with a `#CFC8BA` hairline border and a soft warm shadow (`0 2px 8px rgba(34, 28, 22, 0.10)`), so it floats clearly above the prose it covers. It reads `Remove · H` when the whole selection is already highlighted.
* Position it from `cx.selection_rects()`, read **only while the toolbar is mounted**, because that read re-runs the view whenever the boxes move.
* Set `.keeps_text_selection()` so pressing the toolbar does not clear the selection first.
* Scrolling hides the toolbar but keeps the selection, so `H` still works.

### 2.2 `H` Key
* `H` (either case, without Ctrl/Alt/Cmd) does the same as the toolbar action. With no selection it does nothing and returns `false`.
* After either action, clear the selection and unmount the toolbar.

### 2.3 Data Model
* A `Highlight` has one id and one part per block, because `create_anchor` accepts a single block. Each part has a pipeline `AnchorId` and a `SpanAnchor`.
* Trim whitespace from both ends of each part and drop empty parts. Blocks hidden inside a fold are skipped.
* A new selection that overlaps or touches existing highlights merges with them into one highlight.
* Removing part of a highlight keeps the rest, splitting it when the removed text is in the middle.
* **Set `AnchorConfig::max_quote_bytes` to at least the longest block's byte length** in the reader's `PipelineConfig`. The default `256` silently shortens longer highlights when they resolve: bytes `20..400` come back as `20..276`.

## 3. Rendering Highlights

* Draw with `El::text_highlight(TextHighlight::new(range, color))`. It only affects paint, so line breaks and block heights must not change.
* Do **not** use `Span::bg`, `Span::underline`, or `SpanBox`, which can affect layout.
* Color: soft ochre `#EBCB7A` at `0.45` alpha over paper, pre-mixed to opaque `#F3E3BC`. Square ends, one full line box tall, so wrapped lines join into one shape. Text stays full ink and must keep WCAG AA contrast.
* **Paint cues inside a highlight yourself.** `TextHighlight` skips the inline cue slot and rounds the corners on both sides, leaving a visible hole around `θ`. Give the cue the same wash at the same height, with no gap or rounded corners where they meet. The cue's wash overhangs its slot by `1 px` a side, which hides the pale line where two antialiased edges meet; because the color is opaque, the overlap does not show.
* Add a per-block highlight signature to the `reader:block:{idx}` memo key beside `cue_sig`. Adding or removing a highlight rebuilds **only the affected blocks**.
* In Skim Mode, blocks with a highlight stay at `100%` ink, the same way open-gloss anchors do in `sync_skim_inputs`.
* A fold spine hiding highlights adds a quiet count, e.g. `· 2 highlights`. Count distinct highlights, not `folded_anchor_count`, which counts one anchor per block.

### 3.1 Resolving Anchors
* Call `span_anchor::resolve_anchor` directly when a highlight is made or the file reloads, and keep the resolved ranges. `PipelineState::layout_with_anchors` only returns counts for folded anchors, not ranges.
* **Never resolve on animation ticks.** Existing per-tick `layout()` calls stay anchor-free.
* Text only changes on reload, so anchors only need judging there (§4.2).

## 4. Reload From Disk (`R`)

`R` (either case, without Ctrl/Alt/Cmd) re-reads the open Markdown file and re-anchors every highlight through `crates/span-anchor`. The bundled sample has no file, so `R` does nothing there and returns `false`.

### 4.1 Loading
* Remember the source path when loading a file. Read and parse the new version **before** touching the current page.
* If the file is missing, unreadable, or empty, keep the current page and highlights and show `Couldn't reload`. Never replace a readable page with the error screen.
* If the text is unchanged, keep everything as it is.
* **Add a document generation counter to every document-dependent `memo` key** (blocks, gloss cards, spines). Current keys do not include content, so without it a reload would keep showing old text.
* Keep across a reload:
  * **Skim Mode.**
  * **Reading position:** re-anchor the first visible block and restore its offset once the new layout is measured. If it is gone, clamp the old scroll offset.
  * **Read wear:** carry over only for blocks whose text is unchanged. Match repeated text in order.
  * **Manual folds:** restore a section fold when its heading level and text still exist. Match repeated headings in order.
  * **Focus:** recompute it from the re-anchored highlights.
* Clear the text selection, hover states, and open glosses.

### 4.2 Re-anchoring Outcomes

| Result from `resolve_anchor` | Treatment |
|---|---|
| `ExactFastPath`, or `ExactRelocated` with confidence `>= 9_600` | **Exact.** Draw normally and refresh the stored anchor. |
| `NormalizedMatch` with confidence `>= 8_400` | **Exact.** Only spacing changed. |
| Anything else that resolves, or any result marked `ambiguous` | **Uncertain.** Draw the highlight with a thin dotted underline and keep the original anchor. |
| `Orphaned` | **Not found.** Draw nothing, keep the original anchor, and retry on the next `R`. |

* **The confidence check is required.** `ExactRelocated` never scores below `9_000`, so a short highlight whose passage was deleted will attach to the same word elsewhere. In a probe, a deleted `reader` moved to an unrelated sentence at `9_244` and was not marked ambiguous. Matches with the right context scored `>= 9_900`.
* Judge each part of a multi-block highlight separately and keep the parts that resolve. If two highlights now overlap, keep both; do not merge them during a reload.
* The dotted underline uses `El::text_decoration` in the highlight's ochre, darkened to stay visible. It is paint-only. No warning icons or red.
* Selecting an uncertain highlight and pressing `H` removes it, as usual.
* Highlights that are not found do not count toward showing or running Focus.

### 4.3 Status Line
* After a reload, show one quiet message in the top bar for `6 s` (`reader:topbar:status`): `Reloaded`, `Reloaded · 1 approximate`, `Reloaded · 1 not found`, or both counts. Count highlights, not parts: one is not found only when no part resolves, and approximate when any part is uncertain or gone.
* Use muted ink in the existing top-bar style, with `role("status")`. It must not move `Skim` or the folio.

## 5. Focus Folding

* **Control:** `reader:topbar:focus`, styled like `Skim`, mounted only when at least one highlight is on the page. Read wear alone never shows it. `F` (without Ctrl/Alt/Cmd) toggles it; with no highlights, `F` does nothing.
* **On:** fold everything except:
  * blocks with a highlight,
  * the `H1`, and the `H2`/`H3` headings above each highlighted block,
  * blocks with read wear `>= 5_000 bps`.
* **Do not use `FoldToHighInterest` or `high_interest_targets()`.** They ignore highlights, and they include saliency, which the reader only sets once Skim Mode has been used. The same document would fold differently depending on whether `S` had been pressed. Read `read_wear_bps` from `wear_state().styles()` instead.
* **Never commit an empty target list.** It folds the entire document.
* Highlighting while Focus is on does not refold the page. Removing the last highlight turns Focus off.
* **Spine labels:** Focus creates folds that do not start at a heading. Label those with their block count and use their opening prose for the hover peek. Today such a fold is titled with its first block's whole text and has an empty peek.

### 5.1 Keeping Manual Folds
* Turning Focus **on** saves the ranges of the current manual folds. Turning it **off** restores exactly those folds.
* `Unfold All` means what it says: it discards the saved folds, turns Focus off, and opens everything.
* Unfolding a single spine during Focus drops any saved folds inside it, so turning Focus off never hides something the reader just opened. Unfolding the last spine turns Focus off.
* Folding a section by hand during Focus adds it to the saved folds.

### 5.2 Swapping Folds
* **Swap instantly, using `anim_duration = Millis(0)` for these commits.** `doc-fold` joins overlapping folds and never shrinks them, even while they are opening. In a probe, an animated swap turned manual folds `4..=7` and `12..=15` into one `1..=19` fold, which would also hide highlighted blocks.
* **On:** one instant `FoldOp::AggregateTargets { targets, context_margin: 0, direction: FoldDirection::All, intensity_bps: Bps(10_000) }`. The instant form clears old folds first.
* **Off:** one instant `AggregateTargets` with every block as a target, which clears all folds, then one instant `CollapseRange` per saved fold. Restoring with a single `AggregateTargets` would merge neighbouring sections.
* Keep one visible block that stays open at the same place on screen across the whole swap: the first highlighted one, or else the first of any kind. In Focus the first block is often the title, and holding that would push the highlight away as the page unfolds.
* Manual section folds, `Unfold All`, and single-spine unfolds keep their existing animation.

## 6. Layered `Esc`

1. Text selected → clear the selection and toolbar.
2. Else glosses open → close them.
3. Else Focus on → turn Focus off, restoring manual folds.
4. Else sections folded → unfold all.
5. Else Skim Mode on → turn it off.

Rune does not clear the selection on `Esc`, so step 1 must call `tx.clear_text_selection()`.

`Esc` never deletes a highlight.

## 7. Performance Guardrails

* Dragging a selection: zero view commits and zero block rebuilds.
* Adding or removing a highlight: only affected blocks rebuild, with zero layout re-measures.
* Toggling Focus: a bounded number of view commits and no animation ticks.
* Reload: re-anchor once, not once per frame.
* Idle with highlights on the page: no polling and no anchor resolution.

## 8. Semantic Keys

Preserve all Milestone 1–4 keys and add:
* `reader:text:{idx}` — selectable text of a block
* `reader:selection:toolbar` — mounted only after a selection is released
* `reader:selection:highlight` — the toolbar's Highlight/Remove action
* `reader:highlight:{id}:{block}` — `TextHighlight` key for one highlight part
* `reader:topbar:focus` — mounted only when a highlight is on the page
* `reader:topbar:status` — short-lived reload message

## 9. Rune Behaviour Checks (Done)

Run against a throwaway prototype of the real reader before implementation, using real pointer and key input.

| Check | Result |
|---|---|
| Drag across a cue | **Pass.** Selects the prose and the cue, opens no gloss, rebuilds no blocks, and moves nothing. Tested on `θ` and `α` cues at `1280` and `760` px. |
| Drag starting on a cue | **Limit.** Selects nothing and opens no gloss (§1). A plain click, or one that slips `2 px`, still opens it. |
| `Shift+click` across blocks | **Pass.** Scripts can do this too: `{"hold":"shift"}`, a `click`, then `{"hold":""}`. |
| Keys while text is selected | **Pass.** `H`, `F`, `R`, `S`, `Esc`, and the scroll keys all reach `on_key`. Rune leaves clearing the selection on `Esc` to the app (§6). |
| Highlight keys in `--tree` | **Pass.** `reader:highlight:*` appears with a rect, and `selected` holds the selected text. |
| Selection survives the toolbar | **Pass.** It survives the toolbar mounting, being pressed, and page scrolling. The handler reads the full selection. |

## 10. 4-Layer UI Test Plan

### Layer 1: Unit & Perf Tests (`cargo test -p reader`)
* **Offset mapping:** no cues, one cue, adjacent cues, cues at either end, list markers, multi-byte text (`α`, curly quotes, `U+00A0`), and marker-only or cue-only selections. Property: mapping any displayed range and removing concealed bytes gives back the selected text, minus any marker.
* **Highlight edits:** create, merge, split, remove, and multi-block highlights.
* **Long quotes:** a highlight over `256` bytes resolves to its full range.
* **Focus targets:** identical whether or not Skim Mode was used; never empty; includes the parent headings.
* **Manual folds:** Focus on then off restores the same ranges, including neighbouring sections and folds still animating. `Unfold All` during Focus discards them.
* **Re-anchoring:** each row of the §4.2 table, including a short highlight whose passage was deleted while the same word remains elsewhere.
* **Reload failures:** a missing or empty file keeps the page and highlights.
* **Keys:** the `Esc` order in §6; `H`, `F`, and `R` ignored with modifiers or nothing to act on.
* **`highlights_and_focus_are_fast_bounded_and_linear`:** enforces every limit in §7, on the sample and on a paper four times as long.

### Layer 2: User-Journey E2E Tests (Headless Rune + CI)
1. **`ui_m5_selection_toolbar` (`1280×800`):** drag across prose; the toolbar appears inside the window with `0 px` layout shift.
2. **`ui_m5_highlight` (`1280×800`):** drag, then press `H`; the highlight remains, the toolbar is gone, and layout shift is `0 px`. Use a block containing a cue.
3. **`ui_m5_focus` (`1280×800`):** highlight, then press `F`; highlighted blocks and their headings stay open and everything else folds into labelled spines.
4. **`ui_m5_narrow_highlight_and_esc` (`760×800`):** highlight, Focus, then `Esc`; the page unfolds, the highlight remains, and nothing overflows.
5. **`ui_m5_reload_reanchors_real_edits` (`1280×800`):** copy the sample to a temporary file, open it, and highlight four passages with real drags and `H`. Then edit the file on disk: insert a paragraph above one passage, reword part of the second, delete the third, and leave the fourth alone. Press `R` and assert the visible text is new, the first and fourth highlights cover exactly their original words, the second is drawn as approximate, the third is gone without a crash, and the status line gives the right counts. Put the deleted passage back, press `R` again, and assert its highlight returns.

Journey 5 runs as a `Runtime` test in `cargo test -p reader`, which already runs in Windows CI, using real pointer and key input. `--script` cannot change a file partway through a run.

### Layer 3: Visual Design Review
Capture `ui_m5_selection_toolbar.png`, `ui_m5_highlight.png`, `ui_m5_focus.png`, and `ui_m5_narrow_highlight.png` to `target/snaps/`. Check highlight legibility, continuity across cues and wrapped lines, the difference between selection and highlight colors, and toolbar restraint.

### Layer 4: 3-Minute Human Dogfooding Gate
Run `cargo run -p reader` and verify:
1. On launch, is the page as calm as Milestone 4?
2. Does dragging across two paragraphs and a citation feel like selecting text anywhere else?
3. Does `H` leave a clean highlight, and does selecting it and pressing `H` again remove it?
4. Does `F` leave a useful outline of what you marked, and does `Esc` bring back your own folds with highlights intact?
5. Edit the file in another program and press `R`: do your highlights land where you expect, and is an approximate one easy to notice without being alarming?
