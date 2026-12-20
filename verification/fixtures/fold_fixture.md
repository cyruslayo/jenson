# 00 Space Folding Fixture — Multi-Section Active Reading Corpus

## 01 Section One — Foundations of Focus and Context

02 Space folding compresses uninteresting intervening regions of a vertical document so a reader can inspect multiple distant passages simultaneously while keeping document order intact. Unlike split panes, folded passages never duplicate the document or sever linear orientation between paragraphs.

03 Every block in this fixture is numbered explicitly from 00 through 39 so headless element trees, visual snapshots, and animation contact sheets can verify boundary snapping deterministically. Notice that folded regions always begin and end on whole-block boundaries rather than slicing a sentence mid-line.

## 04 Section Two — Mélange Design Goals

05 Goal one guarantees focus visibility: any passage pinned by the reader renders at exact one-to-one scale regardless of how many viewports separate it from another pinned passage. Typography remains quiet and crisp without perspective distortion or shrinking text into unreadable thumbnails.

06 Goal two maximizes surrounding context visibility by granting leftover screen height to unfolded bands around pinned targets. When a reader expands one section, adjacent focus lines move cleanly along the piecewise-linear transfer curve while the designated anchor stays visually steady.

07 Goal three preserves intervening context and strict monotonic document order. If block A appears before block B in expanded document space, block A must project to a screen coordinate less than or equal to block B across every animation frame and fold configuration.

08 Goal four introduces distance awareness via discrete fold pages. Each fold page represents roughly one viewport height of hidden content, rendered as stacked spine ticks so the reader can judge hidden length intuitively like estimating the thickness of unread chapters inside a bound book.

09 In the original Mélange paper, huge folds spanning more than sixteen screens risked consuming the viewport with excessive visual thickness. Here a hard cap of twelve visible page ticks plus a distinct overflow marker communicates extra hidden length while keeping the spine compact.

10 Hovering over a collapsed fold spine selects a proportional hidden page and presents a transient peek preview without mutating committed fold state. Readers can scan across hidden headings or equations rapidly and withdraw the pointer to return immediately to their pinned comparison.

11 Double-clicking a fold spine unfolds all collapsed regions and jumps focus cleanly to the selected location. That gesture completes the navigation loop from overview compression back into uninterrupted linear reading whenever a hidden detail deserves full attention.

## 12 Section Three — LiquidText Active Reading Model

13 LiquidText reframes folding around active reading rather than purely spatial navigation. When a reader wants to compare two claims separated by twenty paragraphs, holding one anchor and jumping to another collapses the intervening prose into an elastic fold band that scrolls naturally with the document.

14 Using a document-bound scroll model means folds belong to the document itself rather than remaining fixed to glass overlays. Readers can therefore fold away irrelevant boilerplate sections and simply scroll past them as quiet visual dividers while reviewing the rest of an article.

15 Highlight and target aggregation extends this principle across an entire paper. Given a list of target block indices and an adjustable context margin, the engine expands each target window, merges overlapping keep-ranges, and automatically folds every gap outside the kept passages.

16 Directional aggregation supports collapsing only content above the current anchor, only content below the current anchor, or all intervening gaps simultaneously. This mirrors how readers tuck finished preamble out of the way above while keeping upcoming evidence expanded below.

17 Scroll anchoring prevents disorienting viewport jumps whenever a fold expands or collapses above the reader's gaze. By returning an exact fixed-point scroll delta computed from the anchor block's pre- and post-commit screen coordinates, the host keeps the reading line rock steady.

18 Block 18 serves as the central pinned target for the multi-focus aggregation rubric test (targets 2, 18, and 36 with context margin 1). When collapsed, blocks 17, 18, and 19 form the middle one-to-one focus band between two proportional fold spines.

19 Surrounding context below the middle target gives the reader one full paragraph of continuation before the lower fold spine begins. Keeping context margins configurable in whole blocks ensures discrete Table Lens detentes never clip a paragraph awkwardly.

## 20 Section Four — Table Lens Transfer Function

21 The Table Lens formalized focus-plus-context layouts as a one-dimensional degree-of-interest pulse mapped onto a piecewise-linear transfer function. Inside every focus segment the slope is strictly one-to-one, giving zero interpolation error and an exact integer roundtrip bijection.

22 Inside a fold segment the slope compresses continuously as animation progress advances from zero basis points (completely open) to ten thousand basis points (fully collapsed). All intermediate arithmetic uses 128-bit integers so overflow and rounding drift are impossible across the domain.

23 A non-expansion guarantee ensures that compressing a tiny block or short gap never inflates its screen height beyond its natural expanded height. When a region is smaller than the minimum fold spine height, its collapsed target clamps cleanly down to its raw height.

24 Canonical fold invariants guarantee that active folds remain strictly sorted by start block, strictly non-overlapping, and bounded inside the document range. Touching folds stay distinct so adjacent collapsed sections can be unfolded independently without coupling unrelated edits.

25 Overlapping collapse commands merge cleanly into a single canonical fold retaining the earlier fold identifier and the higher target collapse intensity. That deterministic merge rule eliminates flicker and preserves stable element keys during interactive range adjustments.

26 Table Lens adjust-zoom semantics translate into boundary adjustments that shift a fold's start or end edge by positive or negative block deltas. Expanding a focus band simply nibbles one block at a time off the neighboring fold without disturbing any distant focus region.

27 Pure feedforward previews clone the lightweight fold state, apply the proposed operation instantaneously, and return the resulting layout without mutating committed state. The renderer can therefore visualize a candidate fold geometry during pointer drag or hover before committing.

## 28 Section Five — Fixed-Point Verification Architecture

29 Every coordinate inside doc-fold uses SubPx units of 1/256th of a logical pixel, paired with basis points from 0 to 10,000 for collapse progress and Millis for deterministic virtual-clock animation steps. Zero floating-point arithmetic enters the Tier 1 verification core.

30 Nine Bolero property tests exercise partition coverage, global monotonicity, exact focus bijection, bounded fold projection, distance-awareness monotonicity, non-expansion, preview purity, animation convergence, and differential equivalence against a linear-scan oracle.

31 Four bounded Kani proofs complement property testing in Linux CI by verifying symbolically that fold height calculations never overflow, canonical merging stays sound, focus roundtrips are exact, and projection preserves monotonicity across segment boundaries.

32 Block 32 closes the primary single-deep-fold range (blocks 4 through 32). Collapsing 4..=32 places blocks 0..=3 directly above a multi-page fold spine followed immediately by blocks 33..=39 with crisp typography and clear page-thickness distance cues.

## 33 Section Six — Concluding Notes & Live Tuning

34 Blocks 33 through 39 remain visible at exact one-to-one scale during the single deep fold rubric check. Keeping the closing section legible beneath the spine confirms that readers retain global orientation from introduction through conclusion simultaneously.

35 Open ergonomic trade-offs belong to live mouse tuning rather than mathematical proofs. Page-thickness density defaults to 3 px per additional page tick and caps at 12 visible ticks, balancing tactile hover-flip target size against vertical space economy.

36 Block 36 serves as the final pinned target for the multi-focus aggregation rubric test alongside targets 2 and 18. With context margin 1, blocks 35, 36, and 37 remain fully readable below the second fold spine.

37 Immediate hover flipping across fold spines can feel noisy during fast diagonal pointer travel, so the host scene can layer a small hover-entry delay (~80–120 ms) without polluting doc-fold with wall-clock timers or UI event debouncing.

38 Scroll anchoring during aggregate-targets operations invites a similar real-hand decision: pinning the topmost visible block keeps the reading horizon stable, while pinning the cursor-nearest target keeps the clicked passage locked under the pointer.

39 End of fixture — all forty blocks (00 through 39) are accounted for in ascending expanded order, ready for deterministic headless capture, element-tree inspection, and interactive verification inside the reader scene lab.
