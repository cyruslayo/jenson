use alloc::vec::Vec;
use core_units::{BPS_ONE, BlockId, Bps, ExpandedY, SUBPX_PER_PX, ScreenY, SubPx};

use crate::types::{
    BlockSpan, FlipPreview, FoldConfig, FoldEntry, FoldSegment, HitResult, SegmentKind, clamp_bps,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldLayout {
    pub(crate) segments: Vec<FoldSegment>,
    pub(crate) total_screen_h: SubPx,
    pub(crate) total_expanded_h: SubPx,
    pub(crate) origin_y: ExpandedY,
}

impl FoldLayout {
    #[inline]
    pub fn segments(&self) -> &[FoldSegment] {
        &self.segments
    }

    #[inline]
    pub fn total_screen_h(&self) -> SubPx {
        self.total_screen_h
    }

    #[inline]
    pub fn total_expanded_h(&self) -> SubPx {
        self.total_expanded_h
    }

    #[inline]
    pub fn origin_y(&self) -> ExpandedY {
        self.origin_y
    }

    pub fn expanded_to_screen(&self, y: ExpandedY) -> ScreenY {
        if self.segments.is_empty() {
            return ScreenY(SubPx(0));
        }
        if y <= self.origin_y {
            return ScreenY(SubPx(0));
        }
        let end_y = self.origin_y.0.saturating_add(self.total_expanded_h);
        if y.0 >= end_y {
            return ScreenY(self.total_screen_h);
        }
        let idx = self.segments.partition_point(|s| s.doc_y1 <= y);
        if idx >= self.segments.len() {
            return ScreenY(self.total_screen_h);
        }
        project_doc_to_screen(&self.segments[idx], y)
    }

    pub fn screen_to_expanded(&self, y: ScreenY) -> HitResult {
        if self.segments.is_empty() || y.0 < SubPx(0) || y.0 >= self.total_screen_h {
            return HitResult::OutOfBounds;
        }
        let idx = self
            .segments
            .partition_point(|s| s.screen_y0.0.saturating_add(s.screen_h) <= y.0);
        if idx >= self.segments.len() {
            return HitResult::OutOfBounds;
        }
        project_screen_to_doc(&self.segments[idx], y)
    }

    pub fn hover_flip(&self, blocks: &[BlockSpan], y: ScreenY) -> Option<FlipPreview> {
        let HitResult::Fold {
            id,
            page_index,
            total_pages,
            ..
        } = self.screen_to_expanded(y)
        else {
            return None;
        };

        let seg = self
            .segments
            .iter()
            .find(|s| matches!(s.kind, SegmentKind::Fold { id: seg_id, .. } if seg_id == id))?;
        let SegmentKind::Fold {
            start_block,
            end_block,
            ..
        } = seg.kind
        else {
            return None;
        };

        let raw_h = seg.doc_y1.0.0.saturating_sub(seg.doc_y0.0.0).max(0) as i128;
        let pages = (total_pages.max(1)) as i128;
        let p = page_index.min(total_pages.saturating_sub(1)) as i128;
        let rel_y0 = (p * raw_h) / pages;
        let rel_y1 = ((p + 1) * raw_h) / pages;
        let preview_y0 = ExpandedY(SubPx(seg.doc_y0.0.0.saturating_add(rel_y0 as i64)));
        let preview_y1 = ExpandedY(SubPx(seg.doc_y0.0.0.saturating_add(rel_y1 as i64)));

        let preview_blocks = find_overlapping_blocks(blocks, start_block, end_block, preview_y0, preview_y1);

        Some(FlipPreview {
            fold_id: id,
            page_index,
            total_pages,
            preview_y0,
            preview_y1,
            preview_blocks,
        })
    }

    pub fn block_screen_y(&self, blocks: &[BlockSpan], block_id: BlockId) -> Option<ScreenY> {
        let block = blocks.iter().find(|b| b.id == block_id)?;
        Some(self.expanded_to_screen(block.y0))
    }

    #[cfg(any(test, kani))]
    pub(crate) fn expanded_to_screen_linear(&self, y: ExpandedY) -> ScreenY {
        if self.segments.is_empty() || y <= self.origin_y {
            return ScreenY(SubPx(0));
        }
        let end_y = self.origin_y.0.saturating_add(self.total_expanded_h);
        if y.0 >= end_y {
            return ScreenY(self.total_screen_h);
        }
        for seg in &self.segments {
            if y < seg.doc_y1 {
                return project_doc_to_screen(seg, y);
            }
        }
        ScreenY(self.total_screen_h)
    }

    #[cfg(any(test, kani))]
    pub(crate) fn screen_to_expanded_linear(&self, y: ScreenY) -> HitResult {
        if self.segments.is_empty() || y.0 < SubPx(0) || y.0 >= self.total_screen_h {
            return HitResult::OutOfBounds;
        }
        for seg in &self.segments {
            if y.0 < seg.screen_y0.0.saturating_add(seg.screen_h) {
                return project_screen_to_doc(seg, y);
            }
        }
        HitResult::OutOfBounds
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct FoldMetrics {
    pub total_pages: u32,
    pub visible_pages: u32,
    pub overflow_pages: u32,
    pub collapsed_h: SubPx,
    pub screen_h: SubPx,
}

#[inline]
pub(crate) fn compute_fold_metrics(
    raw_h: SubPx,
    current_bps: Bps,
    cfg: &FoldConfig,
) -> FoldMetrics {
    let raw = if raw_h.0 < 0 { 0i128 } else { raw_h.0 as i128 };
    let page_unit = cfg.sanitized_page_unit();
    let total_pages_i128 = if raw == 0 {
        1i128
    } else {
        (raw + page_unit - 1) / page_unit
    };
    let total_pages = if total_pages_i128 > u32::MAX as i128 {
        u32::MAX
    } else {
        total_pages_i128 as u32
    };
    let visible_pages = total_pages.min(cfg.max_visual_pages);
    let overflow_pages = total_pages.saturating_sub(visible_pages);

    let min_h = if cfg.min_fold_h.0 < 0 {
        0i128
    } else {
        cfg.min_fold_h.0 as i128
    };
    let thick = if cfg.page_thickness.0 < 0 {
        0i128
    } else {
        cfg.page_thickness.0 as i128
    };
    let cap = if cfg.overflow_cap_h.0 < 0 {
        0i128
    } else {
        cfg.overflow_cap_h.0 as i128
    };

    let extra_pages = visible_pages.saturating_sub(1) as i128;
    let overflow_extra = if overflow_pages > 0 { cap } else { 0i128 };
    let target_collapsed = min_h
        .saturating_add(extra_pages.saturating_mul(thick))
        .saturating_add(overflow_extra);
    let collapsed = if target_collapsed < raw {
        target_collapsed
    } else {
        raw
    };

    let p = clamp_bps(current_bps).0 as i128;
    let delta = raw - collapsed;
    let reduction = (delta * p) / (BPS_ONE.0 as i128);
    let screen_h = raw - reduction;

    FoldMetrics {
        total_pages,
        visible_pages,
        overflow_pages,
        collapsed_h: SubPx(collapsed as i64),
        screen_h: SubPx(screen_h as i64),
    }
}

pub(crate) fn build_layout(
    blocks: &[BlockSpan],
    folds: &[FoldEntry],
    cfg: &FoldConfig,
) -> FoldLayout {
    if blocks.is_empty() {
        return FoldLayout {
            segments: Vec::new(),
            total_screen_h: SubPx(0),
            total_expanded_h: SubPx(0),
            origin_y: ExpandedY(SubPx(0)),
        };
    }

    let n = blocks.len();
    let origin_y = blocks[0].y0;
    let mut segments = Vec::with_capacity(folds.len() * 2 + 1);
    let mut cursor_block = 0usize;
    let mut cursor_doc = origin_y;
    let mut cursor_screen = ScreenY(SubPx(0));

    for fold in folds {
        if fold.start_block >= n {
            break;
        }
        let f_start = fold.start_block.max(cursor_block);
        let f_end = fold.end_block.min(n - 1);
        if f_start > f_end {
            continue;
        }

        if cursor_block < f_start {
            let doc_y0 = cursor_doc;
            let raw_end = blocks[f_start].y0;
            let doc_y1 = if raw_end < doc_y0 { doc_y0 } else { raw_end };
            let screen_h = doc_y1.0.saturating_sub(doc_y0.0);
            segments.push(FoldSegment {
                doc_y0,
                doc_y1,
                screen_y0: cursor_screen,
                screen_h,
                kind: SegmentKind::Focus {
                    start_block: cursor_block,
                    end_block: f_start - 1,
                },
            });
            cursor_doc = doc_y1;
            cursor_screen = ScreenY(cursor_screen.0.saturating_add(screen_h));
        }

        let doc_y0 = cursor_doc;
        let raw_end = if f_end + 1 < n {
            blocks[f_end + 1].y0
        } else {
            blocks[f_end].y1()
        };
        let doc_y1 = if raw_end < doc_y0 { doc_y0 } else { raw_end };
        let raw_h = doc_y1.0.saturating_sub(doc_y0.0);
        let metrics = compute_fold_metrics(raw_h, fold.current_bps, cfg);
        segments.push(FoldSegment {
            doc_y0,
            doc_y1,
            screen_y0: cursor_screen,
            screen_h: metrics.screen_h,
            kind: SegmentKind::Fold {
                id: fold.id,
                start_block: f_start,
                end_block: f_end,
                current_bps: clamp_bps(fold.current_bps),
                total_pages: metrics.total_pages,
                visible_pages: metrics.visible_pages,
                overflow_pages: metrics.overflow_pages,
            },
        });
        cursor_block = f_end + 1;
        cursor_doc = doc_y1;
        cursor_screen = ScreenY(cursor_screen.0.saturating_add(metrics.screen_h));
    }

    if cursor_block < n {
        let doc_y0 = cursor_doc;
        let raw_end = blocks[n - 1].y1();
        let doc_y1 = if raw_end < doc_y0 { doc_y0 } else { raw_end };
        let screen_h = doc_y1.0.saturating_sub(doc_y0.0);
        segments.push(FoldSegment {
            doc_y0,
            doc_y1,
            screen_y0: cursor_screen,
            screen_h,
            kind: SegmentKind::Focus {
                start_block: cursor_block,
                end_block: n - 1,
            },
        });
        cursor_doc = doc_y1;
        cursor_screen = ScreenY(cursor_screen.0.saturating_add(screen_h));
    }

    let _ = SUBPX_PER_PX;
    FoldLayout {
        segments,
        total_screen_h: cursor_screen.0,
        total_expanded_h: cursor_doc.0.saturating_sub(origin_y.0),
        origin_y,
    }
}

#[inline]
fn project_doc_to_screen(seg: &FoldSegment, y: ExpandedY) -> ScreenY {
    let raw_h = seg.doc_y1.0.0.saturating_sub(seg.doc_y0.0.0);
    if raw_h <= 0 || seg.screen_h.0 <= 0 {
        return seg.screen_y0;
    }
    let local = y.0.0.saturating_sub(seg.doc_y0.0.0).clamp(0, raw_h);
    match seg.kind {
        SegmentKind::Focus { .. } => ScreenY(SubPx(seg.screen_y0.0.0.saturating_add(local))),
        SegmentKind::Fold { .. } => {
            let scaled = ((local as i128) * (seg.screen_h.0 as i128)) / (raw_h as i128);
            ScreenY(SubPx(seg.screen_y0.0.0.saturating_add(scaled as i64)))
        }
    }
}

#[inline]
fn project_screen_to_doc(seg: &FoldSegment, y: ScreenY) -> HitResult {
    let raw_h = seg.doc_y1.0.0.saturating_sub(seg.doc_y0.0.0);
    let scr_h = seg.screen_h.0;
    if scr_h <= 0 {
        return HitResult::OutOfBounds;
    }
    let local = y.0.0.saturating_sub(seg.screen_y0.0.0).clamp(0, scr_h - 1);
    match seg.kind {
        SegmentKind::Focus { start_block, .. } => HitResult::Focus {
            block_index: start_block,
            doc_y: ExpandedY(SubPx(seg.doc_y0.0.0.saturating_add(local))),
        },
        SegmentKind::Fold {
            id, total_pages, ..
        } => {
            let doc_offset = if raw_h <= 0 {
                0i64
            } else {
                (((local as i128) * (raw_h as i128)) / (scr_h as i128)) as i64
            };
            let doc_y = ExpandedY(SubPx(
                seg.doc_y0
                    .0
                    .0
                    .saturating_add(doc_offset)
                    .clamp(seg.doc_y0.0.0, seg.doc_y1.0.0),
            ));
            let pages = total_pages.max(1);
            let page_idx = (((local as i128) * (pages as i128)) / (scr_h as i128)) as u32;
            HitResult::Fold {
                id,
                page_index: page_idx.min(pages - 1),
                total_pages: pages,
                doc_y,
            }
        }
    }
}

fn find_overlapping_blocks(
    blocks: &[BlockSpan],
    start_block: usize,
    end_block: usize,
    y0: ExpandedY,
    y1: ExpandedY,
) -> (usize, usize) {
    if blocks.is_empty() || start_block >= blocks.len() {
        return (start_block, start_block);
    }
    let end = end_block.min(blocks.len() - 1);
    let mut first = None;
    let mut last = start_block;
    for (i, b) in blocks.iter().enumerate().take(end + 1).skip(start_block) {
        let by0 = b.y0;
        let by1 = b.y1();
        if by1 > y0 && by0 < y1 {
            if first.is_none() {
                first = Some(i);
            }
            last = i;
        }
    }
    match first {
        Some(f) => (f, last),
        None => (start_block, start_block),
    }
}
