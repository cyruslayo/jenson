use alloc::string::String;
use core_units::{BaseY, BlockId, Bps, ExpandedY, FoldId, GlossId, ScreenY, SubPx};

/// Configuration for the composed gloss + fold + wear + anchor pipeline.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PipelineConfig {
    pub gloss: fluid_gloss::GlossConfig,
    pub fold: doc_fold::FoldConfig,
    pub wear: read_wear::WearConfig,
    pub anchor: span_anchor::AnchorConfig,
    /// Scrollbar overview track height in SubPx (0 disables scrollbar mark emission).
    pub scrollbar_track_height: SubPx,
    /// Minimum visible height of a scrollbar wear mark in SubPx.
    pub scrollbar_min_mark_height: SubPx,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            gloss: fluid_gloss::GlossConfig::default(),
            fold: doc_fold::FoldConfig::default(),
            wear: read_wear::WearConfig::default(),
            anchor: span_anchor::AnchorConfig::default(),
            scrollbar_track_height: SubPx(0),
            scrollbar_min_mark_height: SubPx::from_px(2),
        }
    }
}

/// Stable caller-assigned identifier for a saved provenance anchor.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnchorId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnchorEntry {
    pub id: AnchorId,
    pub anchor: span_anchor::SpanAnchor,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScreenAnchorHighlight {
    pub id: AnchorId,
    pub block: BlockId,
    pub byte_start: u32,
    pub byte_end: u32,
    pub block_y0: ScreenY,
    pub block_height: SubPx,
    pub tier: span_anchor::ResolutionTier,
    pub confidence: Bps,
    pub ambiguous: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrphanedAnchor {
    pub id: AnchorId,
    pub quote: String,
}

/// Operation submitted to the composed pipeline in a single commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PipelineOp {
    Gloss(fluid_gloss::GlossOp),
    Fold(doc_fold::FoldOp),
    Wear(read_wear::WearOp),
    /// Fold away all blocks below `threshold_bps` interest (max of saliency, read wear, edit wear).
    FoldToHighInterest {
        threshold_bps: Bps,
        margin_blocks: usize,
    },
    /// Atomic batch across gloss, fold, and wear in a single commit.
    Batch {
        gloss: Option<fluid_gloss::GlossOp>,
        fold: Option<doc_fold::FoldOp>,
        wear: Option<read_wear::WearOp>,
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
    pub folded_anchor_count: u32,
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
