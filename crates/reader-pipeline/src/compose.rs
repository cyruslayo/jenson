use alloc::vec::Vec;
use core_units::{BaseY, ExpandedY, FoldId, GlossId, ScreenY, SubPx};
use doc_fold::{BlockSpan, FoldLayout, SegmentKind};
use fluid_gloss::{BaseBlockSpan, GlossConfig, GlossLayout, ResolvedPlacement};

use crate::types::{FoldSpineSummary, ScreenGlossPlacement};

/// Build one contiguous absorbed doc_fold::BlockSpan per document block.
///
/// Each span starts at the block's ExpandedY origin and ends at the next block's
/// ExpandedY origin (or total_expanded_h for the final block), absorbing any
/// trailing interline gloss into the owning block's span.
pub(crate) fn absorb_block_spans(
    blocks: &[BaseBlockSpan],
    gloss_layout: &GlossLayout,
) -> Vec<BlockSpan> {
    let n = blocks.len();
    let mut out = Vec::with_capacity(n);
    if n == 0 {
        return out;
    }
    let expanded = gloss_layout.expanded_blocks();
    for k in 0..n {
        let y0 = expanded[k].y0;
        let end_y = if k + 1 < n {
            expanded[k + 1].y0
        } else {
            ExpandedY(gloss_layout.total_expanded_h())
        };
        let h = SubPx(end_y.0.0.saturating_sub(y0.0.0));
        out.push(BlockSpan::new(blocks[k].id, y0, h));
    }
    out
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct MarginCandidate {
    pub(crate) id: GlossId,
    pub(crate) anchor_block: usize,
    pub(crate) ideal_y: ScreenY,
    pub(crate) height: SubPx,
}

/// Greedy non-overlapping ScreenY margin stacker with DimOverlay degradation.
pub(crate) struct MarginStacker {
    cursor: Option<ScreenY>,
    gap: SubPx,
    max_drift: SubPx,
}

impl MarginStacker {
    pub(crate) fn new(gap: SubPx, max_drift: SubPx) -> Self {
        Self {
            cursor: None,
            gap: nonneg(gap),
            max_drift,
        }
    }

    pub(crate) fn place(&mut self, cand: MarginCandidate) -> ScreenGlossPlacement {
        let slot_y = match self.cursor {
            Some(cur) if cur > cand.ideal_y => cur,
            _ => cand.ideal_y,
        };
        let drift = SubPx(slot_y.0.0.saturating_sub(cand.ideal_y.0.0));
        if drift <= self.max_drift {
            let next_y = slot_y
                .0
                .0
                .saturating_add(cand.height.0)
                .saturating_add(self.gap.0);
            self.cursor = Some(ScreenY(SubPx(next_y)));
            ScreenGlossPlacement::Margin {
                id: cand.id,
                anchor_block: cand.anchor_block,
                y0: slot_y,
                height: cand.height,
            }
        } else {
            ScreenGlossPlacement::DimOverlay {
                id: cand.id,
                anchor_block: cand.anchor_block,
                anchor_y0: cand.ideal_y,
                height: cand.height,
            }
        }
    }
}

pub(crate) struct PlacementBuild {
    pub(crate) placements: Vec<ScreenGlossPlacement>,
    pub(crate) summaries: Vec<FoldSpineSummary>,
}

fn nonneg(value: SubPx) -> SubPx {
    if value.0 < 0 { SubPx(0) } else { value }
}

pub(crate) fn active_fold_for_block(fold_layout: &FoldLayout, block_index: usize) -> Option<FoldId> {
    for seg in fold_layout.segments() {
        match seg.kind {
            SegmentKind::Focus {
                start_block,
                end_block,
            } => {
                if block_index >= start_block && block_index <= end_block {
                    return None;
                }
            }
            SegmentKind::Fold {
                id,
                start_block,
                end_block,
                current_bps,
                ..
            } => {
                if block_index >= start_block && block_index <= end_block {
                    return if current_bps.0 > 0 { Some(id) } else { None };
                }
            }
        }
    }
    None
}

/// Classification of a single candidate anchor for the fold-aware partition.
///
/// Shared by production layout projection and the Kani partition-conservation proof.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum AnchorClass {
    Active,
    Folded(usize),
    Orphaned,
}

/// Pure streaming partition classifier for one anchor outcome.
///
/// `is_resolved` selects between resolved and orphaned outcomes; a resolved anchor is
/// `Folded(fold_slot)` when its target block sits inside an active fold, otherwise it
/// becomes an `Active` body highlight.
#[inline]
pub(crate) fn classify_resolved_anchor(
    is_resolved: bool,
    is_folded: bool,
    fold_slot: usize,
) -> AnchorClass {
    if !is_resolved {
        AnchorClass::Orphaned
    } else if is_folded {
        AnchorClass::Folded(fold_slot)
    } else {
        AnchorClass::Active
    }
}

pub(crate) fn fold_summary_slot(
    summaries: &[FoldSpineSummary],
    fold_id: FoldId,
) -> Option<usize> {
    let mut i = 0usize;
    while i < summaries.len() {
        if summaries[i].fold_id == fold_id {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Lean BaseY -> ScreenY projection for an unfolded, gloss-free document.
///
/// Matches the materialized GlossLayout + FoldLayout composition exactly: identity
/// inside the document span clamped to `[0, total_expanded_h]`, and `ScreenY(0)`
/// for an empty document. Shared by commit's projection fast path and Kani.
pub(crate) fn unfolded_base_to_screen(blocks: &[BaseBlockSpan], y: BaseY) -> ScreenY {
    if blocks.is_empty() {
        return ScreenY(SubPx(0));
    }
    let origin = blocks[0].y0.0;
    let last = blocks[blocks.len() - 1];
    let last_h = if last.height.0 < 0 { 0 } else { last.height.0 };
    let end_y = last.y0.0.0.saturating_add(last_h);
    let total = end_y.saturating_sub(origin.0).max(0);
    if y.0.0 <= origin.0 {
        return ScreenY(SubPx(0));
    }
    if y.0.0 >= end_y {
        return ScreenY(SubPx(total));
    }
    ScreenY(SubPx(y.0.0.saturating_sub(origin.0)))
}

/// Project every absorbed block into its folded ScreenY span `(y0, height)`.
///
/// Focus segments map 1:1 from ExpandedY; Fold segments give each contained block
/// its proportional compressed slice inside the fold spine.
pub(crate) fn block_screen_spans(
    fold_layout: &FoldLayout,
    absorbed: &[BlockSpan],
) -> Vec<(SubPx, SubPx)> {
    let n = absorbed.len();
    let mut spans = alloc::vec![(SubPx(0), SubPx(0)); n];
    if n == 0 {
        return spans;
    }
    for seg in fold_layout.segments() {
        let (start_block, end_block, is_fold) = match seg.kind {
            SegmentKind::Focus {
                start_block,
                end_block,
            } => (start_block, end_block, false),
            SegmentKind::Fold {
                start_block,
                end_block,
                ..
            } => (start_block, end_block, true),
        };
        let raw_doc_h = seg.doc_y1.0.0.saturating_sub(seg.doc_y0.0.0).max(0);
        let end = end_block.min(n.saturating_sub(1));
        let mut k = start_block;
        while k <= end && k < n {
            let block = absorbed[k];
            let local_offset = block.y0.0.0.saturating_sub(seg.doc_y0.0.0).max(0);
            let block_h = block.height.0.max(0);
            if raw_doc_h <= 0 || seg.screen_h.0 <= 0 {
                spans[k] = (seg.screen_y0.0, SubPx(0));
            } else if !is_fold {
                let y0 = seg.screen_y0.0.0.saturating_add(local_offset);
                spans[k] = (SubPx(y0), SubPx(block_h));
            } else {
                let scaled_y =
                    ((local_offset as i128) * (seg.screen_h.0 as i128)) / (raw_doc_h as i128);
                let scaled_h =
                    ((block_h as i128) * (seg.screen_h.0 as i128)) / (raw_doc_h as i128);
                let y0 = seg.screen_y0.0.0.saturating_add(scaled_y as i64);
                spans[k] = (SubPx(y0), SubPx(scaled_h as i64));
            }
            k += 1;
        }
    }
    spans
}

fn bump_folded(summaries: &mut [FoldSpineSummary], fold_id: FoldId) {
    for summary in summaries.iter_mut() {
        if summary.fold_id == fold_id {
            summary.folded_gloss_count = summary.folded_gloss_count.saturating_add(1);
            return;
        }
    }
}

pub(crate) fn sort_margin_candidates(cands: &mut [MarginCandidate]) {
    let len = cands.len();
    let mut i = 1usize;
    while i < len {
        let mut j = i;
        while j > 0 {
            let prev = cands[j - 1];
            let cur = cands[j];
            let prev_key = (prev.ideal_y, prev.anchor_block, prev.id);
            let cur_key = (cur.ideal_y, cur.anchor_block, cur.id);
            if prev_key <= cur_key {
                break;
            }
            cands.swap(j - 1, j);
            j -= 1;
        }
        i += 1;
    }
}

/// Project gloss placements into ScreenY, suppressing folded anchors and running
/// the greedy non-overlapping ScreenY margin stacker with DimOverlay degradation.
pub(crate) fn build_screen_placements(
    gloss_layout: &GlossLayout,
    fold_layout: &FoldLayout,
    cfg: &GlossConfig,
) -> PlacementBuild {
    let mut summaries: Vec<FoldSpineSummary> = Vec::with_capacity(fold_layout.segments().len());
    for seg in fold_layout.segments() {
        if let SegmentKind::Fold { id, .. } = seg.kind {
            summaries.push(FoldSpineSummary {
                fold_id: id,
                folded_gloss_count: 0,
                folded_anchor_count: 0,
            });
        }
    }

    let placed = gloss_layout.placed();
    let mut placements: Vec<ScreenGlossPlacement> = Vec::with_capacity(placed.len());
    let mut margin_candidates: Vec<MarginCandidate> = Vec::with_capacity(placed.len());

    for placed_gloss in placed {
        let anchor = placed_gloss.anchor_block;
        let folded = active_fold_for_block(fold_layout, anchor);
        match placed_gloss.placement {
            ResolvedPlacement::Margin { height, .. } => {
                if let Some(fold_id) = folded {
                    bump_folded(&mut summaries, fold_id);
                } else {
                    let ideal_exp = gloss_layout
                        .expanded_blocks()
                        .get(anchor)
                        .map(|b| b.y0)
                        .unwrap_or(ExpandedY(SubPx(0)));
                    margin_candidates.push(MarginCandidate {
                        id: placed_gloss.id,
                        anchor_block: anchor,
                        ideal_y: fold_layout.expanded_to_screen(ideal_exp),
                        height,
                    });
                }
            }
            ResolvedPlacement::Interline { y0, height } => {
                if let Some(fold_id) = folded {
                    bump_folded(&mut summaries, fold_id);
                } else {
                    placements.push(ScreenGlossPlacement::Interline {
                        id: placed_gloss.id,
                        anchor_block: anchor,
                        y0: fold_layout.expanded_to_screen(y0),
                        height,
                    });
                }
            }
            ResolvedPlacement::DimOverlay { anchor_y0, height } => {
                if let Some(fold_id) = folded {
                    bump_folded(&mut summaries, fold_id);
                } else {
                    placements.push(ScreenGlossPlacement::DimOverlay {
                        id: placed_gloss.id,
                        anchor_block: anchor,
                        anchor_y0: fold_layout.expanded_to_screen(anchor_y0),
                        height,
                    });
                }
            }
        }
    }

    sort_margin_candidates(&mut margin_candidates);
    let mut stacker = MarginStacker::new(cfg.margin_gap, cfg.max_margin_drift);
    for cand in margin_candidates {
        placements.push(stacker.place(cand));
    }

    PlacementBuild {
        placements,
        summaries,
    }
}
