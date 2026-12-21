use alloc::vec::Vec;
use core_units::{BaseY, BlockId, Bps, FoldId, GlossId, Millis, ScreenY, SubPx};
use doc_fold::{
    BlockSpan, FlipPreview, FoldDirection, FoldLayout, FoldOp, FoldState, HitResult,
};
use fluid_gloss::{BaseBlockSpan, GlossHit, GlossLayout, GlossState};
use read_wear::{BlockVisualStyle, ScrollbarMark, WearConfig, WearOp, WearState};
use span_anchor::{AnchorResolution, resolve_anchor};

use crate::compose::{
    AnchorClass, absorb_block_spans, active_fold_for_block, block_screen_spans,
    build_screen_placements, classify_resolved_anchor, fold_summary_slot,
};
use crate::types::{
    FoldSpineSummary, OrphanedAnchor, PipelineCommitResult, PipelineConfig, PipelineHit,
    PipelineOp, ScreenAnchorHighlight, ScreenGlossPlacement,
};

/// Canonical pipeline state: composes the gloss state (BaseY -> ExpandedY), the
/// fold state (ExpandedY -> ScreenY), and orthogonal read-wear state on one
/// deterministic virtual clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineState {
    pub(crate) gloss: GlossState,
    pub(crate) fold: FoldState,
    pub(crate) wear: WearState,
}

impl Default for PipelineState {
    fn default() -> Self {
        Self::new(0, WearConfig::default())
    }
}

impl PipelineState {
    pub fn new(block_count: usize, wear_cfg: WearConfig) -> Self {
        Self {
            gloss: GlossState::new(),
            fold: FoldState::new(),
            wear: WearState::new(block_count, wear_cfg),
        }
    }

    pub fn with_capacity(
        gloss_cap: usize,
        fold_cap: usize,
        block_count: usize,
        wear_cfg: WearConfig,
    ) -> Self {
        Self {
            gloss: GlossState::with_capacity(gloss_cap),
            fold: FoldState::with_capacity(fold_cap),
            wear: WearState::new(block_count, wear_cfg),
        }
    }

    #[inline]
    pub fn gloss_state(&self) -> &GlossState {
        &self.gloss
    }

    #[inline]
    pub fn fold_state(&self) -> &FoldState {
        &self.fold
    }

    #[inline]
    pub fn wear_state(&self) -> &WearState {
        &self.wear
    }

    /// True while any block's GP-TSM opacity transition is still in flight.
    pub fn wear_is_animating(&self) -> bool {
        let mut idx = 0usize;
        while idx < self.wear.block_count() {
            if self.wear.current_opacity_bps(idx) != self.wear.target_opacity_bps(idx) {
                return true;
            }
            idx += 1;
        }
        false
    }

    /// Pure non-mutating feed-forward preview of op applied instantaneously.
    pub fn preview(
        &self,
        blocks: &[BaseBlockSpan],
        cfg: &PipelineConfig,
        op: &PipelineOp,
    ) -> PipelineLayout {
        let mut scratch = self.clone();
        let mut instant = *cfg;
        instant.gloss.anim_duration = Millis(0);
        instant.fold.anim_duration = Millis(0);
        let _ = scratch.apply_op(blocks, &instant, op.clone());
        // WearState owns its transition config, so snap any opacity transition on the clone.
        let _ = scratch.wear.step(Millis(u64::MAX));
        scratch.layout(blocks, cfg)
    }

    /// Mutate gloss, fold, and/or wear state, computing the single scroll_delta that
    /// keeps anchor_block stationary on screen across simultaneous expansions and folds.
    pub fn commit(
        &mut self,
        blocks: &[BaseBlockSpan],
        cfg: &PipelineConfig,
        op: PipelineOp,
        anchor_block: Option<BlockId>,
    ) -> PipelineCommitResult {
        let anchor_idx = anchor_block.and_then(|id| blocks.iter().position(|b| b.id == id));
        let before_y = anchor_idx.map(|idx| {
            self.project_base_to_screen(blocks, cfg, blocks[idx].y0)
        });
        let (gloss_result, fold_focus_block) = self.apply_op(blocks, cfg, op);
        let after_y = anchor_idx.map(|idx| {
            self.project_base_to_screen(blocks, cfg, blocks[idx].y0)
        });
        let scroll_delta = match (before_y, after_y) {
            (Some(before), Some(after)) => SubPx(after.0.0.saturating_sub(before.0.0)),
            _ => SubPx(0),
        };
        let animating = self.gloss.entries().iter().any(|e| e.is_animating())
            || self.fold.folds().iter().any(|f| f.is_animating())
            || self.wear_is_animating();
        PipelineCommitResult {
            scroll_delta,
            animating,
            gloss_result,
            fold_focus_block,
        }
    }

    /// Advance gloss, fold, and wear animations on the shared virtual clock.
    /// All three sub-states always advance (no short-circuit on earlier results).
    /// Dwell accrues on the focused block only; an unfocused pipeline is idle.
    pub fn step(&mut self, dt: Millis) -> bool {
        if dt.0 > 0
            && let Some(block_index) = self.wear.focused_block()
        {
            self.wear.commit(WearOp::RecordDwell { block_index, dt });
        }
        let gloss_active = self.gloss.step(dt);
        let fold_active = self.fold.step(dt);
        let wear_active = self.wear.step(dt);
        gloss_active | fold_active | wear_active
    }

    /// Apply a read-wear operation to the orthogonal wear state (shared with the
    /// Stage 2 geometry-orthogonality proof).
    pub(crate) fn apply_wear(&mut self, op: WearOp) {
        self.wear.commit(op);
    }

    /// Lean BaseY -> ExpandedY -> ScreenY projection without materializing wear
    /// styles, placements, scrollbar marks, or anchors. Shared by commit's scroll
    /// delta path and the Stage 2 geometry-orthogonality proof.
    pub(crate) fn project_base_to_screen(
        &self,
        blocks: &[BaseBlockSpan],
        cfg: &PipelineConfig,
        y: BaseY,
    ) -> ScreenY {
        if self.gloss.entries().is_empty() && self.fold.folds().is_empty() {
            return crate::compose::unfolded_base_to_screen(blocks, y);
        }
        let gloss_layout = self.gloss.layout(blocks, &cfg.gloss);
        let expanded = gloss_layout.base_to_expanded(y);
        let absorbed = absorb_block_spans(blocks, &gloss_layout);
        let fold_layout = self.fold.layout(&absorbed, &cfg.fold);
        fold_layout.expanded_to_screen(expanded)
    }

    /// Materialize the single-pass composed layout (BaseY -> ExpandedY -> ScreenY)
    /// with empty anchors/doc texts (Stage 1 ergonomics + Stage 2 wear projection).
    pub fn layout(&self, blocks: &[BaseBlockSpan], cfg: &PipelineConfig) -> PipelineLayout {
        self.layout_with_anchors(blocks, &[], &[], cfg)
    }

    /// Materialize Stage 1 geometry plus Stage 2 wear styles, folded scrollbar marks,
    /// fold-aware anchor highlights, spine anchor counts, and orphaned excerpts.
    pub fn layout_with_anchors(
        &self,
        blocks: &[BaseBlockSpan],
        doc_texts: &[&str],
        anchors: &[crate::AnchorEntry],
        cfg: &PipelineConfig,
    ) -> PipelineLayout {
        let gloss_layout = self.gloss.layout(blocks, &cfg.gloss);
        let absorbed = absorb_block_spans(blocks, &gloss_layout);
        let fold_layout = self.fold.layout(&absorbed, &cfg.fold);
        let built = build_screen_placements(&gloss_layout, &fold_layout, &cfg.gloss);
        let placements = built.placements;
        let mut summaries = built.summaries;

        let block_styles = self.wear.styles();
        let screen_spans = block_screen_spans(&fold_layout, &absorbed);
        let scrollbar_marks = self.wear.scrollbar_marks(
            &screen_spans,
            fold_layout.total_screen_h(),
            cfg.scrollbar_track_height,
            cfg.scrollbar_min_mark_height,
        );

        let mut highlights: Vec<ScreenAnchorHighlight> = Vec::new();
        let mut orphaned_anchors: Vec<OrphanedAnchor> = Vec::new();
        for entry in anchors {
            match resolve_anchor(doc_texts, &entry.anchor, &cfg.anchor) {
                AnchorResolution::Orphaned => {
                    if classify_resolved_anchor(false, false, 0) == AnchorClass::Orphaned {
                        orphaned_anchors.push(OrphanedAnchor {
                            id: entry.id,
                            quote: entry.anchor.quote.clone(),
                        });
                    }
                }
                AnchorResolution::Resolved {
                    span,
                    tier,
                    confidence,
                    ambiguous,
                } => {
                    let block_idx = span.block.0 as usize;
                    let fold_id = active_fold_for_block(&fold_layout, block_idx);
                    let fold_slot = fold_id.and_then(|id| fold_summary_slot(&summaries, id));
                    let class =
                        classify_resolved_anchor(true, fold_slot.is_some(), fold_slot.unwrap_or(0));
                    match class {
                        AnchorClass::Folded(slot) => {
                            if let Some(summary) = summaries.get_mut(slot) {
                                summary.folded_anchor_count =
                                    summary.folded_anchor_count.saturating_add(1);
                            } else {
                                orphaned_anchors.push(OrphanedAnchor {
                                    id: entry.id,
                                    quote: entry.anchor.quote.clone(),
                                });
                            }
                        }
                        AnchorClass::Active => {
                            if let (Some(block), Some(expanded_block)) = (
                                blocks.get(block_idx),
                                gloss_layout.expanded_blocks().get(block_idx),
                            ) {
                                let block_y0 = fold_layout.expanded_to_screen(expanded_block.y0);
                                highlights.push(ScreenAnchorHighlight {
                                    id: entry.id,
                                    block: span.block,
                                    byte_start: span.byte_start,
                                    byte_end: span.byte_end,
                                    block_y0,
                                    block_height: block.height,
                                    tier,
                                    confidence,
                                    ambiguous,
                                });
                            } else {
                                orphaned_anchors.push(OrphanedAnchor {
                                    id: entry.id,
                                    quote: entry.anchor.quote.clone(),
                                });
                            }
                        }
                        AnchorClass::Orphaned => orphaned_anchors.push(OrphanedAnchor {
                            id: entry.id,
                            quote: entry.anchor.quote.clone(),
                        }),
                    }
                }
            }
        }

        PipelineLayout {
            absorbed,
            gloss_layout,
            fold_layout,
            placements,
            summaries,
            block_styles,
            scrollbar_marks,
            highlights,
            orphaned_anchors,
        }
    }

    fn apply_op(
        &mut self,
        blocks: &[BaseBlockSpan],
        cfg: &PipelineConfig,
        op: PipelineOp,
    ) -> (Option<fluid_gloss::UnravelResult>, Option<usize>) {
        match op {
            PipelineOp::Gloss(gloss_op) => {
                let res = self.gloss.commit(blocks, &cfg.gloss, gloss_op, None);
                (Some(res.result), None)
            }
            PipelineOp::Fold(fold_op) => {
                let gloss_layout = self.gloss.layout(blocks, &cfg.gloss);
                let absorbed = absorb_block_spans(blocks, &gloss_layout);
                let res = self.fold.commit(&absorbed, &cfg.fold, fold_op, None);
                (None, res.focus_block)
            }
            PipelineOp::Wear(wear_op) => {
                self.apply_wear(wear_op);
                (None, None)
            }
            PipelineOp::FoldToHighInterest {
                threshold_bps,
                margin_blocks,
            } => {
                let targets = self.wear.high_interest_targets(threshold_bps);
                let gloss_layout = self.gloss.layout(blocks, &cfg.gloss);
                let absorbed = absorb_block_spans(blocks, &gloss_layout);
                let fold_op = FoldOp::AggregateTargets {
                    targets,
                    context_margin: margin_blocks,
                    direction: FoldDirection::All,
                    intensity_bps: Bps(10_000),
                };
                let res = self.fold.commit(&absorbed, &cfg.fold, fold_op, None);
                (None, res.focus_block)
            }
            PipelineOp::Batch {
                gloss,
                fold,
                wear,
            } => {
                let mut gloss_result = None;
                if let Some(gloss_op) = gloss {
                    let res = self.gloss.commit(blocks, &cfg.gloss, gloss_op, None);
                    gloss_result = Some(res.result);
                }
                let mut fold_focus_block = None;
                if let Some(fold_op) = fold {
                    let gloss_layout = self.gloss.layout(blocks, &cfg.gloss);
                    let absorbed = absorb_block_spans(blocks, &gloss_layout);
                    let res = self.fold.commit(&absorbed, &cfg.fold, fold_op, None);
                    fold_focus_block = res.focus_block;
                }
                if let Some(wear_op) = wear {
                    self.apply_wear(wear_op);
                }
                (gloss_result, fold_focus_block)
            }
        }
    }
}

/// Materialized composed layout with unified projection, hit-testing, Stage 2 wear
/// visual styles, folded scrollbar marks, and provenance highlights.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineLayout {
    pub(crate) absorbed: Vec<BlockSpan>,
    pub(crate) gloss_layout: GlossLayout,
    pub(crate) fold_layout: FoldLayout,
    pub(crate) placements: Vec<ScreenGlossPlacement>,
    pub(crate) summaries: Vec<FoldSpineSummary>,
    pub block_styles: Vec<BlockVisualStyle>,
    pub scrollbar_marks: Vec<ScrollbarMark>,
    pub highlights: Vec<ScreenAnchorHighlight>,
    pub orphaned_anchors: Vec<OrphanedAnchor>,
}

impl PipelineLayout {
    #[inline]
    pub fn absorbed_spans(&self) -> &[BlockSpan] {
        &self.absorbed
    }

    #[inline]
    pub fn gloss_layout(&self) -> &GlossLayout {
        &self.gloss_layout
    }

    #[inline]
    pub fn fold_layout(&self) -> &FoldLayout {
        &self.fold_layout
    }

    #[inline]
    pub fn placements(&self) -> &[ScreenGlossPlacement] {
        &self.placements
    }

    #[inline]
    pub fn fold_summaries(&self) -> &[FoldSpineSummary] {
        &self.summaries
    }

    #[inline]
    pub fn spine_summaries(&self) -> &[FoldSpineSummary] {
        &self.summaries
    }

    #[inline]
    pub fn block_styles(&self) -> &[BlockVisualStyle] {
        &self.block_styles
    }

    #[inline]
    pub fn scrollbar_marks(&self) -> &[ScrollbarMark] {
        &self.scrollbar_marks
    }

    #[inline]
    pub fn highlights(&self) -> &[ScreenAnchorHighlight] {
        &self.highlights
    }

    #[inline]
    pub fn orphaned_anchors(&self) -> &[OrphanedAnchor] {
        &self.orphaned_anchors
    }

    #[inline]
    pub fn block_style(&self, block_index: usize) -> Option<BlockVisualStyle> {
        self.block_styles.get(block_index).copied()
    }

    pub fn highlights_for_block(
        &self,
        block: BlockId,
    ) -> impl Iterator<Item = &ScreenAnchorHighlight> + '_ {
        self.highlights.iter().filter(move |h| h.block == block)
    }

    #[inline]
    pub fn total_screen_h(&self) -> SubPx {
        self.fold_layout.total_screen_h()
    }

    pub fn folded_gloss_count(&self, fold_id: FoldId) -> u32 {
        for summary in &self.summaries {
            if summary.fold_id == fold_id {
                return summary.folded_gloss_count;
            }
        }
        0
    }

    pub fn folded_anchor_count(&self, fold_id: FoldId) -> u32 {
        for summary in &self.summaries {
            if summary.fold_id == fold_id {
                return summary.folded_anchor_count;
            }
        }
        0
    }

    /// Composed forward projection BaseY -> ExpandedY -> ScreenY.
    pub fn base_to_screen(&self, y: BaseY) -> ScreenY {
        let expanded = self.gloss_layout.base_to_expanded(y);
        self.fold_layout.expanded_to_screen(expanded)
    }

    /// Composed reverse projection ScreenY -> FoldSpine | ExpandedY -> BaseY.
    pub fn screen_to_base(&self, y: ScreenY) -> PipelineHit {
        match self.fold_layout.screen_to_expanded(y) {
            HitResult::OutOfBounds => PipelineHit::OutOfBounds,
            HitResult::Fold {
                id,
                page_index,
                total_pages,
                doc_y,
            } => PipelineHit::FoldSpine {
                fold_id: id,
                page_index,
                total_pages,
                expanded_y: doc_y,
                folded_gloss_count: self.folded_gloss_count(id),
            },
            HitResult::Focus { doc_y, .. } => match self.gloss_layout.expanded_to_base(doc_y) {
                GlossHit::Block {
                    block_index,
                    base_y,
                } => PipelineHit::BlockBody {
                    block_index,
                    base_y,
                },
                GlossHit::InterlineGloss {
                    id,
                    anchor_block,
                    local_y,
                } => PipelineHit::InterlineGloss {
                    gloss_id: id,
                    anchor_block,
                    local_y,
                },
                GlossHit::OutOfBounds => PipelineHit::OutOfBounds,
            },
        }
    }

    /// Hits only placed ScreenGlossPlacement::Margin cards in ScreenY.
    pub fn hit_margin(&self, y: ScreenY) -> Option<GlossId> {
        for &placement in &self.placements {
            if let ScreenGlossPlacement::Margin {
                id, y0, height, ..
            } = placement
                && height.0 > 0
            {
                let y1 = y0.0.0.saturating_add(height.0);
                if y0.0.0 <= y.0.0 && y.0.0 < y1 {
                    return Some(id);
                }
            }
        }
        None
    }

    /// Fold hover-flip preview in composed ScreenY space.
    pub fn hover_flip(&self, y: ScreenY) -> Option<FlipPreview> {
        self.fold_layout.hover_flip(&self.absorbed, y)
    }
}
