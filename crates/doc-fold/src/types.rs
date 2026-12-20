use alloc::vec::Vec;
use core_units::{BPS_ONE, BPS_ZERO, BlockId, Bps, ExpandedY, FoldId, Millis, SUBPX_PER_PX, ScreenY, SubPx};

/// Pre-measured discrete block span in `ExpandedY` space.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BlockSpan {
    pub id: BlockId,
    pub y0: ExpandedY,
    pub height: SubPx,
}

impl BlockSpan {
    #[inline]
    pub const fn new(id: BlockId, y0: ExpandedY, height: SubPx) -> Self {
        Self { id, y0, height }
    }

    #[inline]
    pub const fn y1(self) -> ExpandedY {
        let h = if self.height.0 < 0 { 0 } else { self.height.0 };
        ExpandedY(self.y0.0.saturating_add(SubPx(h)))
    }
}

/// Configuration constants for fold geometry, overflow capping, and transitions.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FoldConfig {
    pub viewport_height: SubPx,
    pub min_fold_h: SubPx,
    pub page_thickness: SubPx,
    pub max_visual_pages: u32,
    pub overflow_cap_h: SubPx,
    pub anim_duration: Millis,
}

impl Default for FoldConfig {
    fn default() -> Self {
        Self {
            viewport_height: SubPx::from_px(800),
            min_fold_h: SubPx::from_px(18),
            page_thickness: SubPx::from_px(3),
            max_visual_pages: 12,
            overflow_cap_h: SubPx::from_px(6),
            anim_duration: Millis(220),
        }
    }
}

impl FoldConfig {
    #[inline]
    pub(crate) fn sanitized_page_unit(self) -> i128 {
        let raw = self.viewport_height.0;
        if raw < SUBPX_PER_PX {
            SUBPX_PER_PX as i128
        } else {
            raw as i128
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FoldDirection {
    All,
    Above(usize),
    Below(usize),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FoldEdge {
    Start,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoldOp {
    /// Collapse inclusive block range `[start, end]` to `target_bps` (`0..=10_000`).
    CollapseRange {
        start: usize,
        end: usize,
        target_bps: Bps,
    },
    /// Expand a specific fold back to `0` bps.
    Unfold(FoldId),
    /// Unfold everything and jump focus to a block (Mélange double-click).
    UnfoldAllAndFocus(usize),
    /// Keep target blocks (+ `context_margin`) unfolded; collapse gaps (LiquidText).
    AggregateTargets {
        targets: Vec<usize>,
        context_margin: usize,
        direction: FoldDirection,
        intensity_bps: Bps,
    },
    /// Table Lens Adjust-Zoom: expand/shrink a fold boundary by `+/- delta_blocks`.
    AdjustBoundary {
        fold_id: FoldId,
        edge: FoldEdge,
        delta_blocks: isize,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SegmentKind {
    Focus {
        start_block: usize,
        end_block: usize,
    },
    Fold {
        id: FoldId,
        start_block: usize,
        end_block: usize,
        current_bps: Bps,
        total_pages: u32,
        visible_pages: u32,
        overflow_pages: u32,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FoldSegment {
    pub doc_y0: ExpandedY,
    pub doc_y1: ExpandedY,
    pub screen_y0: ScreenY,
    pub screen_h: SubPx,
    pub kind: SegmentKind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HitResult {
    Focus {
        block_index: usize,
        doc_y: ExpandedY,
    },
    Fold {
        id: FoldId,
        page_index: u32,
        total_pages: u32,
        doc_y: ExpandedY,
    },
    OutOfBounds,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FlipPreview {
    pub fold_id: FoldId,
    pub page_index: u32,
    pub total_pages: u32,
    pub preview_y0: ExpandedY,
    pub preview_y1: ExpandedY,
    pub preview_blocks: (usize, usize),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CommitResult {
    pub scroll_delta: SubPx,
    pub animating: bool,
    pub focus_block: Option<usize>,
}

/// Active canonical fold entry maintained inside `FoldState`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FoldEntry {
    pub id: FoldId,
    pub start_block: usize,
    pub end_block: usize,
    pub from_bps: Bps,
    pub current_bps: Bps,
    pub target_bps: Bps,
    pub elapsed: Millis,
}

impl FoldEntry {
    #[inline]
    pub const fn new_settled(id: FoldId, start_block: usize, end_block: usize, bps: Bps) -> Self {
        let clamped = clamp_bps(bps);
        Self {
            id,
            start_block,
            end_block,
            from_bps: clamped,
            current_bps: clamped,
            target_bps: clamped,
            elapsed: Millis(0),
        }
    }

    #[inline]
    pub const fn is_animating(&self) -> bool {
        self.current_bps.0 != self.target_bps.0
    }
}

#[inline]
pub(crate) const fn clamp_bps(bps: Bps) -> Bps {
    if bps.0 > BPS_ONE.0 {
        BPS_ONE
    } else {
        bps
    }
}

#[inline]
pub(crate) const fn is_zero_bps(bps: Bps) -> bool {
    bps.0 == BPS_ZERO.0
}
