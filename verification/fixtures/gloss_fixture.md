# Aperture Fields in Sparse Attention: Scoped Meanings of α and θ

01 Abstract — This paper studies how a temperature parameter θ and a decay rate α govern sparse attention fields across sections, citing [1] and [2].

## 02 Section 1 — Preliminaries and Notation

03 In the introductory model, θ denotes a sampling temperature in softmax logits, while α denotes a global learning-rate decay applied to each update.

04 A second symbol λ appears only in the display equation and is cited from reference [3].

05 Display equation: L(θ, α, λ) = Σ_i λ_i * softmax(θ * q_i k_i^T) - α * ||w||^2.

## 06 Section 2 — Aperture Field Redefinition

07 Within this section, θ is redefined as an angular aperture threshold for sparse routing, while α is redefined as the per-head sparsity ratio.

08 Earlier derivations [1] support the aperture bound, but the ablation in [2] contradicts the claimed monotonic gain under low temperature.

09 A nested follow-up report [4] surveys [2] and confirms the contradiction while extending the aperture analysis to multi-head routing.

## 10 Section 3 — Empirical Protocol and Reencountered Evidence

11 After the section break, θ returns to its sampling-temperature meaning and α again measures global learning-rate decay across all experiments.

12 Reencountering [2] in this protocol highlights a familiar contradiction, while [5] remains an unexplored citation with only a preview.

13 Single-head runs [6] support the original aperture bound, whereas multi-head runs [7] contradict it with reencountered counts above two.

14 Conclusion — Position-sensitive definitions keep α and θ coherent across sections, and nested citation unfolding reveals support and contradiction without losing the reading line.
