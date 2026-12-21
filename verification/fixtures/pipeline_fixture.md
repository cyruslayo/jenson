# 00 Pipeline Fixture — Composed Gloss and Fold Coordinate Lab

01 Abstract — This paper studies how a temperature parameter θ and a decay rate α govern sparse attention fields across sections, citing [1] and [2].

02 Section 1 — Preliminaries: in the introductory model θ denotes a sampling temperature in softmax logits, while α denotes a global learning-rate decay.

03 Before the folded span begins, block 3 stays in the focus band directly beneath block 2 so the interline card seats with a zero-pixel seam.

## 04 Section 2 — Aperture Field Redefinition

05 Within this section θ is redefined as an angular aperture threshold for sparse routing, while α is redefined as the per-head sparsity ratio.

06 Earlier derivations [1] support the aperture bound, but the ablation in [2] contradicts the claimed monotonic gain under low temperature.

07 A nested follow-up report [4] surveys [2] and confirms the contradiction while extending the aperture analysis to multi-head routing.

08 Display equation: L(θ, α, λ) = Σ_i λ_i * softmax(θ * q_i k_i^T) - α * ||w||^2.

09 Section 2 prose continues: folding compresses blocks 4 through 20 into one proportional spine while absorbing any trailing interline gloss.

10 Definition block — λ weights each term in the display equation and appears only in this section, anchored at block 10 for fold suppression checks.

11 A second scoped symbol θ on block 10 anchors an interline card that must disappear when its owning fold spine collapses around it.

12 Readers can inspect distance awareness through discrete fold pages rendered as stacked spine ticks proportional to hidden expanded height.

13 Hover flipping over a collapsed spine previews a hidden page without mutating committed fold state or expanding the document.

14 Scroll anchoring keeps the reading line stationary across simultaneous interline expansion and fold compression by applying one scroll delta.

15 Canonical fold invariants ensure that active folds remain sorted, non-overlapping, and bounded inside the document block range.

16 Block 16 remains ordinary multi-section prose inside the deep fold span, contributing height that becomes page ticks after compression.

17 Overlapping collapse commands merge cleanly into one canonical fold retaining deterministic fold identifiers and higher intensity.

18 Fixed-point geometry uses SubPx coordinates and basis points for collapse progress, with zero floating-point arithmetic in Tier 1.

19 Table Lens adjust-zoom semantics shift fold boundaries by whole block deltas without disturbing distant focus regions.

20 Last paragraph inside the deep fold span: blocks 4 through 20 collapse together so block 21 rises toward the spine on screen.

## 21 Section 3 — Post-Fold Margin Resolution with θ and α

22 After the deep fold, a margin card anchored at block 21 projects through doc-fold and collides with block 2's margin card in ScreenY space.

23 The greedy ScreenY stacker separates surviving margin cards by margin_gap or degrades an overflowing card strictly in place to a DimOverlay.

24 Conclusion — Position-sensitive definitions keep α and θ coherent across sections; folds absorb trailing interline gloss while margin cards stay collapse-aware.

<!--@sal 0=10000 1=4500 2=9000 3=0 4=8000 5=4000 6=2000 7=2500 8=3500 9=3000 10=2500 11=2000 12=3000 13=0 14=2000 15=2500 16=2000 17=1000 18=2500 19=3000 20=3500 21=9000 22=4500 23=4000 24=10000-->
<!--@anchor id=0 block=2 quote=a sampling temperature in softmax logits-->
<!--@anchor id=1 block=16 quote=ordinary multi-section prose-->
<!--@anchor id=2 block=24 quote=Position-sensitive definitions keep α and θ coherent across sections-->
