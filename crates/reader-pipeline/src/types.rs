use core_units::{BaseY, ExpandedY, FoldId, GlossId, ScreenY, SubPx};

/// Configuration for the composed gloss + fold pipeline.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PipelineConfig {
    pub gloss: fluid_gloss::GlossConfig,
    pub fold: doc_fold::FoldConfig,
}

/// Operation submitted to the composed pipeline in a single commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PipelineOp {
    Gloss(fluid_gloss::GlossOp),
    Fold(doc_fold::FoldOp),
    /// Atomic batch (e.g., open a gloss and fold intervening context in one commit).
    Batch {
        gloss: Option<fluid_gloss::GlossOp>,
        fold: Option<doc_fold::FoldOp>,
    },
}

/// Final ScreenY placement of an active gloss card after post-fold margin stacking.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScreenGlossPlacement {
    Margin {
        id: GlossId,
        anchor_block: usize,
        y0: ScreenY,
        height: SubPx,
    },
    Interline {
        id: GlossId,
        anchor_block: usize,
        y0: ScreenY,
        height: SubPx,
    },
    DimOverlay {
        id: GlossId,
        anchor_block: usize,
        anchor_y0: ScreenY,
        height: SubPx,
    },
}

/// Summary attached to each fold spine.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FoldSpineSummary {
    pub fold_id: FoldId,
    pub folded_gloss_count: u32,
}

/// Unified reverse hit-test result in BaseY / fold-spine space.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PipelineHit {
    BlockBody {
        block_index: usize,
        base_y: BaseY,
    },
    InterlineGloss {
        gloss_id: GlossId,
        anchor_block: usize,
        local_y: SubPx,
    },
    FoldSpine {
        fold_id: FoldId,
        page_index: u32,
        total_pages: u32,
        expanded_y: ExpandedY,
        folded_gloss_count: u32,
    },
    OutOfBounds,
}

/// Result of a single composed pipeline commit.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PipelineCommitResult {
    pub scroll_delta: SubPx,
    pub animating: bool,
    pub gloss_result: Option<fluid_gloss::UnravelResult>,
    pub fold_focus_block: Option<usize>,
}
