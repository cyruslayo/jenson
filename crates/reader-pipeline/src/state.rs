use alloc::vec::Vec;
use core_units::{BaseY, BlockId, FoldId, GlossId, Millis, ScreenY, SubPx};
use doc_fold::{BlockSpan, FlipPreview, FoldLayout, FoldState, HitResult};
use fluid_gloss::{BaseBlockSpan, GlossHit, GlossLayout, GlossState};

use crate::compose::{absorb_block_spans, build_screen_placements};
use crate::types::{
    FoldSpineSummary, PipelineCommitResult, PipelineConfig, PipelineHit, PipelineOp,
    ScreenGlossPlacement,
};

/// Canonical pipeline state: composes the gloss state (BaseY -> ExpandedY) and
/// the fold state (ExpandedY -> ScreenY) on one deterministic virtual clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineState {
    pub(crate) gloss: GlossState,
    pub(crate) fold: FoldState,
}

impl Default for PipelineState {
    fn default() -> Self {
        Self::new()
    }
}

impl PipelineState {
    pub const fn new() -> Self {
        Self {
            gloss: GlossState::new(),
            fold: FoldState::new(),
        }
    }

    pub fn with_capacity(gloss_cap: usize, fold_cap: usize) -> Self {
        Self {
            gloss: GlossState::with_capacity(gloss_cap),
            fold: FoldState::with_capacity(fold_cap),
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
        scratch.layout(blocks, cfg)
    }

    /// Mutate gloss and/or fold state, computing the single scroll_delta that keeps
    /// anchor_block stationary on screen across simultaneous expansions and folds.
    pub fn commit(
        &mut self,
        blocks: &[BaseBlockSpan],
        cfg: &PipelineConfig,
        op: PipelineOp,
        anchor_block: Option<BlockId>,
    ) -> PipelineCommitResult {
        let anchor_idx = anchor_block.and_then(|id| blocks.iter().position(|b| b.id == id));
        let before_y =
            anchor_idx.map(|idx| self.layout(blocks, cfg).base_to_screen(blocks[idx].y0));
        let (gloss_result, fold_focus_block) = self.apply_op(blocks, cfg, op);
        let after_y =
            anchor_idx.map(|idx| self.layout(blocks, cfg).base_to_screen(blocks[idx].y0));
        let scroll_delta = match (before_y, after_y) {
            (Some(before), Some(after)) => SubPx(after.0.0.saturating_sub(before.0.0)),
            _ => SubPx(0),
        };
        let animating = self.gloss.entries().iter().any(|e| e.is_animating())
            || self.fold.folds().iter().any(|f| f.is_animating());
        PipelineCommitResult {
            scroll_delta,
            animating,
            gloss_result,
            fold_focus_block,
        }
    }

    /// Advance both gloss and fold animations on the shared virtual clock.
    /// Both sub-states always advance (no short-circuit on the first result).
    pub fn step(&mut self, dt: Millis) -> bool {
        let gloss_active = self.gloss.step(dt);
        let fold_active = self.fold.step(dt);
        gloss_active | fold_active
    }

    /// Materialize the single-pass composed layout (BaseY -> ExpandedY -> ScreenY).
    pub fn layout(&self, blocks: &[BaseBlockSpan], cfg: &PipelineConfig) -> PipelineLayout {
        let gloss_layout = self.gloss.layout(blocks, &cfg.gloss);
        let absorbed = absorb_block_spans(blocks, &gloss_layout);
        let fold_layout = self.fold.layout(&absorbed, &cfg.fold);
        let built = build_screen_placements(&gloss_layout, &fold_layout, &cfg.gloss);
        PipelineLayout {
            absorbed,
            gloss_layout,
            fold_layout,
            placements: built.placements,
            summaries: built.summaries,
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
            PipelineOp::Batch { gloss, fold } => {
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
                (gloss_result, fold_focus_block)
            }
        }
    }
}

/// Materialized composed layout with unified projection, hit-testing, and hover flips.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineLayout {
    pub(crate) absorbed: Vec<BlockSpan>,
    pub(crate) gloss_layout: GlossLayout,
    pub(crate) fold_layout: FoldLayout,
    pub(crate) placements: Vec<ScreenGlossPlacement>,
    pub(crate) summaries: Vec<FoldSpineSummary>,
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
