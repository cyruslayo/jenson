use alloc::vec::Vec;
use core_units::{BPS_ONE, BPS_ZERO, BlockId, Bps, FoldId, Millis, SubPx};

use crate::layout::{FoldLayout, build_layout};
use crate::types::{
    BlockSpan, CommitResult, FoldConfig, FoldDirection, FoldEdge, FoldEntry, FoldOp, clamp_bps,
    is_zero_bps,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldState {
    pub(crate) folds: Vec<FoldEntry>,
    pub(crate) next_fold_id: u32,
    pub(crate) anim_duration: Millis,
}

impl Default for FoldState {
    fn default() -> Self {
        Self::new()
    }
}

impl FoldState {
    pub const fn new() -> Self {
        Self {
            folds: Vec::new(),
            next_fold_id: 0,
            anim_duration: Millis(220),
        }
    }

    #[cfg(kani)]
    pub(crate) fn with_capacity(cap: usize) -> Self {
        Self {
            folds: Vec::with_capacity(cap),
            next_fold_id: 0,
            anim_duration: Millis(220),
        }
    }

    #[inline]
    pub fn folds(&self) -> &[FoldEntry] {
        &self.folds
    }

    pub fn preview(&self, blocks: &[BlockSpan], cfg: &FoldConfig, op: &FoldOp) -> FoldLayout {
        let mut scratch = self.clone();
        scratch.anim_duration = cfg.anim_duration;
        let _ = scratch.apply_op(op.clone(), blocks.len(), true);
        scratch.prune_zero_settled();
        scratch.layout(blocks, cfg)
    }

    pub fn commit(
        &mut self,
        blocks: &[BlockSpan],
        cfg: &FoldConfig,
        op: FoldOp,
        anchor_block: Option<BlockId>,
    ) -> CommitResult {
        self.anim_duration = cfg.anim_duration;
        let before_y = anchor_block.and_then(|id| self.layout(blocks, cfg).block_screen_y(blocks, id));
        let instant = cfg.anim_duration.0 == 0;
        let focus_block = self.apply_op(op, blocks.len(), instant);
        if instant {
            self.prune_zero_settled();
        }
        let scroll_delta = match (anchor_block, before_y) {
            (Some(id), Some(by)) => {
                let after_y = self
                    .layout(blocks, cfg)
                    .block_screen_y(blocks, id)
                    .unwrap_or(by);
                SubPx(after_y.0.0.saturating_sub(by.0.0))
            }
            _ => SubPx(0),
        };
        let animating = self.folds.iter().any(|f| f.is_animating());
        CommitResult {
            scroll_delta,
            animating,
            focus_block,
        }
    }

    pub fn step(&mut self, dt: Millis) -> bool {
        let dur = self.anim_duration.0;
        let mut still_animating = false;
        for fold in &mut self.folds {
            if !fold.is_animating() {
                continue;
            }
            let new_elapsed = fold.elapsed.0.saturating_add(dt.0);
            if dur == 0 || new_elapsed >= dur {
                fold.current_bps = fold.target_bps;
                fold.from_bps = fold.target_bps;
                fold.elapsed = Millis(dur);
            } else {
                fold.elapsed = Millis(new_elapsed);
                let t_bps = ((new_elapsed as u128 * (BPS_ONE.0 as u128)) / (dur as u128))
                    .min(BPS_ONE.0 as u128) as i128;
                let inv = (BPS_ONE.0 as i128) - t_bps;
                // Cubic ease-out: 1 - (1 - t)^3 in basis points (10_000^2 = 100_000_000).
                let eased = (BPS_ONE.0 as i128) - (inv * inv * inv) / 100_000_000i128;
                let from = fold.from_bps.0 as i128;
                let target = fold.target_bps.0 as i128;
                let next = from + ((target - from) * eased) / (BPS_ONE.0 as i128);
                fold.current_bps = Bps(next.clamp(0, BPS_ONE.0 as i128) as u16);
                if fold.is_animating() {
                    still_animating = true;
                }
            }
        }
        self.prune_zero_settled();
        still_animating
    }

    pub fn layout(&self, blocks: &[BlockSpan], cfg: &FoldConfig) -> FoldLayout {
        build_layout(blocks, &self.folds, cfg)
    }

    fn prune_zero_settled(&mut self) {
        let mut write = 0usize;
        let len = self.folds.len();
        for read in 0..len {
            let f = self.folds[read];
            if !(is_zero_bps(f.current_bps) && is_zero_bps(f.target_bps)) {
                self.folds[write] = f;
                write += 1;
            }
        }
        self.folds.truncate(write);
    }

    fn alloc_id(&mut self) -> FoldId {
        let id = FoldId(self.next_fold_id);
        self.next_fold_id = self.next_fold_id.wrapping_add(1);
        id
    }

    fn apply_op(&mut self, op: FoldOp, block_count: usize, instant: bool) -> Option<usize> {
        if block_count == 0 {
            self.folds.clear();
            return None;
        }
        match op {
            FoldOp::CollapseRange {
                start,
                end,
                target_bps,
            } => {
                let s = start.min(block_count - 1);
                let e = end.min(block_count - 1);
                if s <= e {
                    let _ = self.canonical_insert_merge(s, e, target_bps, block_count, instant);
                }
                None
            }
            FoldOp::Unfold(fold_id) => {
                if let Some(f) = self.folds.iter_mut().find(|f| f.id == fold_id) {
                    set_target(f, BPS_ZERO, instant);
                }
                None
            }
            FoldOp::UnfoldAllAndFocus(block_idx) => {
                for f in &mut self.folds {
                    set_target(f, BPS_ZERO, instant);
                }
                Some(block_idx.min(block_count - 1))
            }
            FoldOp::AggregateTargets {
                targets,
                context_margin,
                direction,
                intensity_bps,
            } => {
                let keep_ranges = build_keep_ranges(&targets, context_margin, block_count);
                let gap_ranges = build_gap_ranges(&keep_ranges, block_count, direction);
                // Smoothly unfold any existing folds not matching the new gap set,
                // then insert/merge desired gaps.
                if instant {
                    self.folds.clear();
                } else {
                    for f in &mut self.folds {
                        set_target(f, BPS_ZERO, false);
                    }
                }
                for (gs, ge) in gap_ranges {
                    let _ =
                        self.canonical_insert_merge(gs, ge, intensity_bps, block_count, instant);
                }
                None
            }
            FoldOp::AdjustBoundary {
                fold_id,
                edge,
                delta_blocks,
            } => {
                let idx = self.folds.iter().position(|f| f.id == fold_id)?;
                let entry = self.folds[idx];
                let (new_start, new_end) = match edge {
                    FoldEdge::Start => {
                        let s = shift_clamped(entry.start_block, delta_blocks, block_count - 1);
                        (s, entry.end_block)
                    }
                    FoldEdge::End => {
                        let e = shift_clamped(entry.end_block, delta_blocks, block_count - 1);
                        (entry.start_block, e)
                    }
                };
                if new_start > new_end {
                    set_target(&mut self.folds[idx], BPS_ZERO, instant);
                } else {
                    self.folds.remove(idx);
                    self.reinsert_preserving(entry, new_start, new_end, instant);
                }
                None
            }
        }
    }

    pub(crate) fn canonical_insert_merge(
        &mut self,
        start: usize,
        end: usize,
        target_bps: Bps,
        block_count: usize,
        instant: bool,
    ) -> Option<FoldId> {
        if block_count == 0 || start > end {
            return None;
        }
        let s = start.min(block_count - 1);
        let e = end.min(block_count - 1);
        if s > e {
            return None;
        }
        let clamped_target = clamp_bps(target_bps);

        let mut merged_start = s;
        let mut merged_end = e;
        let mut merged_target = clamped_target;
        let mut merged_current = if instant { clamped_target } else { BPS_ZERO };
        let mut chosen_id: Option<FoldId> = None;

        // Overlap check: strictly overlapping only (touching folds end + 1 == start remain distinct).
        // Compact in place via index loop + truncate so no `Vec::drain` drop-guard machinery runs.
        let mut write = 0usize;
        let len = self.folds.len();
        for read in 0..len {
            let existing = self.folds[read];
            let overlaps = existing.end_block >= merged_start && existing.start_block <= merged_end;
            if overlaps {
                merged_start = merged_start.min(existing.start_block);
                merged_end = merged_end.max(existing.end_block);
                if existing.target_bps > merged_target {
                    merged_target = existing.target_bps;
                }
                if existing.current_bps > merged_current {
                    merged_current = existing.current_bps;
                }
                chosen_id = Some(match chosen_id {
                    Some(prev) if prev.0 < existing.id.0 => prev,
                    _ => existing.id,
                });
            } else {
                self.folds[write] = existing;
                write += 1;
            }
        }
        self.folds.truncate(write);

        let id = chosen_id.unwrap_or_else(|| self.alloc_id());
        let mut entry = FoldEntry {
            id,
            start_block: merged_start,
            end_block: merged_end,
            from_bps: if instant { merged_target } else { merged_current },
            current_bps: if instant { merged_target } else { merged_current },
            target_bps: merged_target,
            elapsed: Millis(0),
        };
        if instant {
            entry.current_bps = entry.target_bps;
            entry.from_bps = entry.target_bps;
        }

        let mut insert_pos = 0usize;
        while insert_pos < self.folds.len()
            && self.folds[insert_pos].start_block < entry.start_block
        {
            insert_pos += 1;
        }
        self.folds.push(entry);
        let mut pos = self.folds.len() - 1;
        while pos > insert_pos {
            self.folds.swap(pos - 1, pos);
            pos -= 1;
        }

        if instant {
            self.prune_zero_settled();
        }
        Some(id)
    }

    fn reinsert_preserving(
        &mut self,
        orig: FoldEntry,
        start: usize,
        end: usize,
        instant: bool,
    ) {
        let mut merged_start = start;
        let mut merged_end = end;
        let mut merged_target = orig.target_bps;
        let mut merged_current = if instant { orig.target_bps } else { orig.current_bps };
        let mut chosen_id = orig.id;

        let mut kept = Vec::with_capacity(self.folds.len() + 1);
        for existing in self.folds.drain(..) {
            if existing.end_block >= merged_start && existing.start_block <= merged_end {
                merged_start = merged_start.min(existing.start_block);
                merged_end = merged_end.max(existing.end_block);
                if existing.target_bps > merged_target {
                    merged_target = existing.target_bps;
                }
                if existing.current_bps > merged_current {
                    merged_current = existing.current_bps;
                }
                if existing.id.0 < chosen_id.0 {
                    chosen_id = existing.id;
                }
            } else {
                kept.push(existing);
            }
        }
        let entry = FoldEntry {
            id: chosen_id,
            start_block: merged_start,
            end_block: merged_end,
            from_bps: if instant { merged_target } else { merged_current },
            current_bps: if instant { merged_target } else { merged_current },
            target_bps: merged_target,
            elapsed: Millis(0),
        };
        let insert_pos = kept.partition_point(|f| f.start_block < entry.start_block);
        kept.insert(insert_pos, entry);
        self.folds = kept;
    }
}

#[inline]
fn set_target(fold: &mut FoldEntry, target: Bps, instant: bool) {
    let clamped = clamp_bps(target);
    fold.target_bps = clamped;
    if instant {
        fold.current_bps = clamped;
        fold.from_bps = clamped;
        fold.elapsed = Millis(0);
    } else if fold.current_bps != clamped {
        fold.from_bps = fold.current_bps;
        fold.elapsed = Millis(0);
    }
}

#[inline]
fn shift_clamped(val: usize, delta: isize, max_val: usize) -> usize {
    if delta >= 0 {
        val.saturating_add(delta as usize).min(max_val)
    } else {
        let mag = delta.unsigned_abs();
        val.saturating_sub(mag)
    }
}

fn build_keep_ranges(
    targets: &[usize],
    context_margin: usize,
    block_count: usize,
) -> Vec<(usize, usize)> {
    let mut raw = Vec::with_capacity(targets.len());
    let max_idx = block_count - 1;
    for &t in targets {
        let clamped = t.min(max_idx);
        let s = clamped.saturating_sub(context_margin);
        let e = clamped.saturating_add(context_margin).min(max_idx);
        raw.push((s, e));
    }
    raw.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(raw.len());
    for (s, e) in raw {
        if let Some(last) = merged.last_mut()
            && s <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }
    merged
}

fn build_gap_ranges(
    keep_ranges: &[(usize, usize)],
    block_count: usize,
    direction: FoldDirection,
) -> Vec<(usize, usize)> {
    let mut gaps = Vec::new();
    let mut cursor = 0usize;
    for &(ks, ke) in keep_ranges {
        if cursor < ks {
            gaps.push((cursor, ks - 1));
        }
        cursor = ke.saturating_add(1);
    }
    if cursor < block_count {
        gaps.push((cursor, block_count - 1));
    }

    match direction {
        FoldDirection::All => gaps,
        FoldDirection::Above(anchor) => gaps
            .into_iter()
            .filter_map(|(s, e)| {
                if anchor == 0 || s >= anchor {
                    None
                } else {
                    Some((s, e.min(anchor - 1)))
                }
            })
            .collect(),
        FoldDirection::Below(anchor) => gaps
            .into_iter()
            .filter_map(|(s, e)| {
                let min_s = anchor.saturating_add(1);
                if e < min_s || min_s >= block_count {
                    None
                } else {
                    Some((s.max(min_s), e))
                }
            })
            .collect(),
    }
}
