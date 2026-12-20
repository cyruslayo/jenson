use alloc::vec::Vec;
use core_units::{BaseY, Bps, ExpandedY, GlossId, SubPx};
use doc_fold::BlockSpan;

use crate::types::{BaseBlockSpan, GlossConfig, GlossEntry, GradientStage, PlacementPreference, clamp_bps, nonneg};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ResolvedPlacement {
    Margin {
        y0: ExpandedY,
        height: SubPx,
    },
    Interline {
        y0: ExpandedY,
        height: SubPx,
    },
    DimOverlay {
        anchor_y0: ExpandedY,
        height: SubPx,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PlacedGloss {
    pub id: GlossId,
    pub anchor_block: usize,
    pub parent: Option<GlossId>,
    pub depth: u8,
    pub stage: GradientStage,
    pub current_bps: Bps,
    pub placement: ResolvedPlacement,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GlossHit {
    Block {
        block_index: usize,
        base_y: BaseY,
    },
    InterlineGloss {
        id: GlossId,
        anchor_block: usize,
        local_y: SubPx,
    },
    OutOfBounds,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum LayoutSeg {
    Block {
        block_index: usize,
        y0: ExpandedY,
        height: SubPx,
        offset: SubPx,
    },
    Interline {
        id: GlossId,
        anchor_block: usize,
        y0: ExpandedY,
        height: SubPx,
    },
}

impl LayoutSeg {
    #[inline]
    fn y0(self) -> ExpandedY {
        match self {
            Self::Block { y0, .. } | Self::Interline { y0, .. } => y0,
        }
    }

    #[inline]
    fn height(self) -> SubPx {
        match self {
            Self::Block { height, .. } | Self::Interline { height, .. } => height,
        }
    }

    #[inline]
    fn y1(self) -> ExpandedY {
        ExpandedY(SubPx(self.y0().0.0.saturating_add(self.height().0)))
    }
}

#[inline]
fn resolve_seg(seg: LayoutSeg, y: ExpandedY) -> GlossHit {
    if y < seg.y0() {
        return GlossHit::OutOfBounds;
    }
    match seg {
        LayoutSeg::Block {
            block_index,
            offset,
            ..
        } => GlossHit::Block {
            block_index,
            base_y: BaseY(SubPx(y.0.0.saturating_sub(offset.0))),
        },
        LayoutSeg::Interline {
            id,
            anchor_block,
            y0,
            ..
        } => GlossHit::InterlineGloss {
            id,
            anchor_block,
            local_y: SubPx(y.0.0.saturating_sub(y0.0.0)),
        },
    }
}

/// Materialized expanded layout: body blocks in `ExpandedY`, placed gloss cards,
/// and exact piecewise translation between `BaseY` and `ExpandedY`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlossLayout {
    pub(crate) expanded_blocks: Vec<BlockSpan>,
    pub(crate) placed: Vec<PlacedGloss>,
    pub(crate) segments: Vec<LayoutSeg>,
    pub(crate) offsets: Vec<SubPx>,
    pub(crate) base_ends: Vec<BaseY>,
    pub(crate) total_expanded_h: SubPx,
}

impl GlossLayout {
    #[inline]
    pub fn expanded_blocks(&self) -> &[BlockSpan] {
        &self.expanded_blocks
    }

    #[inline]
    pub fn placed(&self) -> &[PlacedGloss] {
        &self.placed
    }

    #[inline]
    pub fn total_expanded_h(&self) -> SubPx {
        self.total_expanded_h
    }

    #[inline]
    pub fn placement_for(&self, id: GlossId) -> Option<ResolvedPlacement> {
        for placed in &self.placed {
            if placed.id == id {
                return Some(placed.placement);
            }
        }
        None
    }

    /// Exact 1:1 translation inside every body block; offsets accumulate only from
    /// interline slots anchored before the block.
    pub fn base_to_expanded(&self, y: BaseY) -> ExpandedY {
        let n = self.offsets.len();
        if n == 0 {
            return ExpandedY(y.0);
        }
        let idx = self.base_ends.partition_point(|&end| end <= y);
        let idx = if idx >= n { n - 1 } else { idx };
        let off = self.offsets[idx];
        ExpandedY(SubPx(y.0.0.saturating_add(off.0)))
    }

    /// Inverse projection: body block (lossless bijection) or interline gloss slot.
    pub fn expanded_to_base(&self, y: ExpandedY) -> GlossHit {
        if self.segments.is_empty() {
            return GlossHit::OutOfBounds;
        }
        let idx = self.segments.partition_point(|seg| seg.y1() <= y);
        let Some(&seg) = self.segments.get(idx) else {
            return GlossHit::OutOfBounds;
        };
        resolve_seg(seg, y)
    }

    /// Query margin callout hits when the pointer lies in the right gutter.
    pub fn hit_margin(&self, y: ExpandedY) -> Option<GlossId> {
        for placed in &self.placed {
            if let ResolvedPlacement::Margin { y0, height } = placed.placement
                && height.0 > 0
            {
                let y1 = y0.0.0.saturating_add(height.0);
                if y0.0.0 <= y.0.0 && y.0.0 < y1 {
                    return Some(placed.id);
                }
            }
        }
        None
    }

    #[cfg(any(test, kani))]
    pub(crate) fn base_to_expanded_linear(&self, y: BaseY) -> ExpandedY {
        let n = self.offsets.len();
        if n == 0 {
            return ExpandedY(y.0);
        }
        let mut idx = n - 1;
        for (i, &end) in self.base_ends.iter().enumerate() {
            if y < end {
                idx = i;
                break;
            }
        }
        ExpandedY(SubPx(y.0.0.saturating_add(self.offsets[idx].0)))
    }

    #[cfg(any(test, kani))]
    pub(crate) fn expanded_to_base_linear(&self, y: ExpandedY) -> GlossHit {
        for &seg in &self.segments {
            if seg.y1() > y {
                return resolve_seg(seg, y);
            }
        }
        GlossHit::OutOfBounds
    }
}

pub(crate) fn build_layout(
    blocks: &[BaseBlockSpan],
    entries: &[GlossEntry],
    cfg: &GlossConfig,
) -> GlossLayout {
    let n = blocks.len();
    if n == 0 {
        return GlossLayout {
            expanded_blocks: Vec::new(),
            placed: Vec::new(),
            segments: Vec::new(),
            offsets: Vec::new(),
            base_ends: Vec::new(),
            total_expanded_h: SubPx(0),
        };
    }

    let margin_enabled = cfg.margin_enabled();
    let gap = cfg.sanitized_gap();
    let pad = cfg.sanitized_pad();
    let max_drift = cfg.sanitized_drift();

    let mut expanded_blocks = Vec::with_capacity(n);
    let mut placed = Vec::with_capacity(entries.len());
    let mut segments = Vec::with_capacity(n + entries.len());
    let mut offsets = Vec::with_capacity(n);
    let mut base_ends = Vec::with_capacity(n);

    // Canonical deterministic order: (anchor_block, gloss_id, depth).
    let mut ordered: Vec<GlossEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.anchor_block >= n {
            continue;
        }
        ordered.push(*entry);
        let mut pos = ordered.len() - 1;
        while pos > 0 {
            let cur = ordered[pos];
            let prev = ordered[pos - 1];
            let cur_key = (cur.anchor_block, cur.id.0, cur.depth);
            let prev_key = (prev.anchor_block, prev.id.0, prev.depth);
            if cur_key < prev_key {
                ordered[pos - 1] = cur;
                ordered[pos] = prev;
                pos -= 1;
            } else {
                break;
            }
        }
    }

    let mut running_offset = SubPx(0);
    let mut margin_cursor: Option<ExpandedY> = None;
    let mut total_end = SubPx(0);
    let mut entry_pos = 0usize;

    for (k, block) in blocks.iter().enumerate() {
        let block_h = nonneg(block.height);
        let base_y0 = block.y0;
        let base_end = BaseY(SubPx(base_y0.0.0.saturating_add(block_h.0)));
        base_ends.push(base_end);
        offsets.push(running_offset);
        let expanded_y0 = ExpandedY(SubPx(base_y0.0.0.saturating_add(running_offset.0)));
        expanded_blocks.push(BlockSpan::new(block.id, expanded_y0, block.height));
        if block_h.0 > 0 {
            segments.push(LayoutSeg::Block {
                block_index: k,
                y0: expanded_y0,
                height: block_h,
                offset: running_offset,
            });
        }
        let block_bottom = ExpandedY(SubPx(expanded_y0.0.0.saturating_add(block_h.0)));
        let mut slot_y = block_bottom;

        while entry_pos < ordered.len() && ordered[entry_pos].anchor_block == k {
            let e = ordered[entry_pos];
            entry_pos += 1;
            let bps = clamp_bps(e.current_bps);
            let content = nonneg(e.content_height);

            if e.preference == PlacementPreference::ForceOverlay {
                let height = content.scale_bps(bps);
                placed.push(PlacedGloss {
                    id: e.id,
                    anchor_block: k,
                    parent: e.parent,
                    depth: e.depth,
                    stage: e.stage,
                    current_bps: bps,
                    placement: ResolvedPlacement::DimOverlay {
                        anchor_y0: expanded_y0,
                        height,
                    },
                });
                continue;
            }

            let wants_margin = matches!(
                e.preference,
                PlacementPreference::Auto | PlacementPreference::ForceMargin
            );
            let mut placed_margin = false;
            if wants_margin && margin_enabled && e.depth == 0 {
                let height = content.scale_bps(bps);
                let ideal = expanded_y0;
                let slot = match margin_cursor {
                    Some(cursor) if cursor > ideal => cursor,
                    _ => ideal,
                };
                let drift = SubPx(slot.0.0.saturating_sub(ideal.0.0));
                if drift <= max_drift {
                    placed.push(PlacedGloss {
                        id: e.id,
                        anchor_block: k,
                        parent: e.parent,
                        depth: e.depth,
                        stage: e.stage,
                        current_bps: bps,
                        placement: ResolvedPlacement::Margin {
                            y0: slot,
                            height,
                        },
                    });
                    margin_cursor = Some(ExpandedY(SubPx(
                        slot.0.0.saturating_add(height.0).saturating_add(gap.0),
                    )));
                    placed_margin = true;
                }
            }

            if !placed_margin {
                let padded = SubPx(content.0.saturating_add(pad.0));
                let height = padded.scale_bps(bps);
                let y0 = slot_y;
                if height.0 > 0 {
                    segments.push(LayoutSeg::Interline {
                        id: e.id,
                        anchor_block: k,
                        y0,
                        height,
                    });
                }
                placed.push(PlacedGloss {
                    id: e.id,
                    anchor_block: k,
                    parent: e.parent,
                    depth: e.depth,
                    stage: e.stage,
                    current_bps: bps,
                    placement: ResolvedPlacement::Interline { y0, height },
                });
                slot_y = ExpandedY(SubPx(slot_y.0.0.saturating_add(height.0)));
            }
        }

        let delta = SubPx(slot_y.0.0.saturating_sub(block_bottom.0.0));
        running_offset = SubPx(running_offset.0.saturating_add(delta.0));
        total_end = slot_y.0;
    }

    GlossLayout {
        expanded_blocks,
        placed,
        segments,
        offsets,
        base_ends,
        total_expanded_h: total_end,
    }
}
