use alloc::vec::Vec;
use core_units::{BPS_ONE, BPS_ZERO, BlockId, Bps, GlossId, Millis, SubPx};

use crate::MAX_UNRAVEL_DEPTH;
use crate::layout::{GlossLayout, build_layout};
use crate::types::{
    BaseBlockSpan, GlossConfig, GlossEntry, GlossOp, clamp_bps, nonneg,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UnravelResult {
    Applied,
    DepthLimitReached,
    NotFound,
    AnchorOutOfBounds,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GlossCommitResult {
    pub scroll_delta: SubPx,
    pub animating: bool,
    pub result: UnravelResult,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlossState {
    pub(crate) entries: Vec<GlossEntry>,
    pub(crate) anim_duration: Millis,
}

impl Default for GlossState {
    fn default() -> Self {
        Self::new()
    }
}

impl GlossState {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            anim_duration: Millis(220),
        }
    }

    #[cfg(kani)]
    pub(crate) fn with_capacity(cap: usize) -> Self {
        Self {
            entries: Vec::with_capacity(cap),
            anim_duration: Millis(220),
        }
    }

    #[inline]
    pub fn entries(&self) -> &[GlossEntry] {
        &self.entries
    }

    #[inline]
    pub fn entry(&self, id: GlossId) -> Option<&GlossEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Pure non-mutating feedforward preview of `op` applied instantaneously.
    pub fn preview(
        &self,
        blocks: &[BaseBlockSpan],
        cfg: &GlossConfig,
        op: &GlossOp,
    ) -> GlossLayout {
        let mut scratch = self.clone();
        scratch.anim_duration = cfg.anim_duration;
        let _ = scratch.apply_op(op.clone(), blocks.len(), true);
        scratch.prune_zero_settled();
        scratch.layout(blocks, cfg)
    }

    /// Mutate state, enforce `MAX_UNRAVEL_DEPTH`, start deterministic transitions,
    /// and return the scroll delta keeping `anchor_block` stationary on screen.
    pub fn commit(
        &mut self,
        blocks: &[BaseBlockSpan],
        cfg: &GlossConfig,
        op: GlossOp,
        anchor_block: Option<BlockId>,
    ) -> GlossCommitResult {
        self.anim_duration = cfg.anim_duration;
        let anchor_before = if let Some(anchor_id) = anchor_block {
            blocks.iter().position(|b| b.id == anchor_id).and_then(|idx| {
                let y0 = self
                    .layout(blocks, cfg)
                    .expanded_blocks()
                    .get(idx)
                    .map(|b| b.y0)?;
                Some((idx, y0))
            })
        } else {
            None
        };

        let instant = cfg.anim_duration.0 == 0;
        let result = self.apply_op(op, blocks.len(), instant);
        if instant {
            self.prune_zero_settled();
        }

        let scroll_delta = match anchor_before {
            Some((idx, before)) => match self.layout(blocks, cfg).expanded_blocks().get(idx) {
                Some(after) => SubPx(after.y0.0.0.saturating_sub(before.0.0)),
                None => SubPx(0),
            },
            None => SubPx(0),
        };

        let mut animating = false;
        for entry in &self.entries {
            if entry.is_animating() {
                animating = true;
                break;
            }
        }

        GlossCommitResult {
            scroll_delta,
            animating,
            result,
        }
    }

    /// Advance animations on the virtual clock; prune settled `0 bps` entries
    /// in place; return `true` while any entry is still animating.
    pub fn step(&mut self, dt: Millis) -> bool {
        let dur = self.anim_duration.0;
        let mut still_animating = false;
        for entry in &mut self.entries {
            if !entry.is_animating() {
                continue;
            }
            let new_elapsed = entry.elapsed.0.saturating_add(dt.0);
            if dur == 0 || new_elapsed >= dur {
                entry.current_bps = entry.target_bps;
                entry.from_bps = entry.target_bps;
                entry.elapsed = Millis(dur);
            } else {
                entry.elapsed = Millis(new_elapsed);
                let t_bps = ((new_elapsed as u128 * (BPS_ONE.0 as u128)) / (dur as u128))
                    .min(BPS_ONE.0 as u128) as i128;
                let inv = (BPS_ONE.0 as i128) - t_bps;
                // Cubic ease-out: 1 - (1 - t)^3 in basis points (10_000^2 = 100_000_000).
                let eased = (BPS_ONE.0 as i128) - (inv * inv * inv) / 100_000_000i128;
                let from = entry.from_bps.0 as i128;
                let target = entry.target_bps.0 as i128;
                let next = from + ((target - from) * eased) / (BPS_ONE.0 as i128);
                entry.current_bps = Bps(next.clamp(0, BPS_ONE.0 as i128) as u16);
                if entry.is_animating() {
                    still_animating = true;
                }
            }
        }
        self.prune_zero_settled();
        still_animating
    }

    /// Materialize the current expanded layout for `blocks`.
    pub fn layout(&self, blocks: &[BaseBlockSpan], cfg: &GlossConfig) -> GlossLayout {
        build_layout(blocks, &self.entries, cfg)
    }

    fn prune_zero_settled(&mut self) {
        let mut write = 0usize;
        let len = self.entries.len();
        for read in 0..len {
            let entry = self.entries[read];
            if !(entry.current_bps.0 == 0 && entry.target_bps.0 == 0) {
                self.entries[write] = entry;
                write += 1;
            }
        }
        self.entries.truncate(write);
    }

    fn apply_op(&mut self, op: GlossOp, block_count: usize, instant: bool) -> UnravelResult {
        match op {
            GlossOp::Open {
                id,
                anchor_block,
                parent,
                stage,
                content_height,
                preference,
            } => {
                if block_count == 0 || anchor_block >= block_count {
                    return UnravelResult::AnchorOutOfBounds;
                }
                let depth = match parent {
                    None => 0,
                    Some(parent_id) => {
                        if parent_id == id {
                            return UnravelResult::NotFound;
                        }
                        let parent_depth = match self.entry(parent_id) {
                            Some(parent_entry) => parent_entry.depth,
                            None => return UnravelResult::NotFound,
                        };
                        let next_depth = parent_depth.saturating_add(1);
                        if next_depth > MAX_UNRAVEL_DEPTH {
                            return UnravelResult::DepthLimitReached;
                        }
                        next_depth
                    }
                };
                let content = nonneg(content_height);
                if let Some(existing) = self.entries.iter_mut().find(|e| e.id == id) {
                    existing.anchor_block = anchor_block;
                    existing.parent = parent;
                    existing.depth = depth;
                    existing.stage = stage;
                    existing.content_height = content;
                    existing.preference = preference;
                    animate_to(existing, BPS_ONE, instant);
                } else {
                    let target = BPS_ONE;
                    let initial = if instant { target } else { BPS_ZERO };
                    self.entries.push(GlossEntry {
                        id,
                        anchor_block,
                        parent,
                        depth,
                        stage,
                        content_height: content,
                        preference,
                        from_bps: initial,
                        current_bps: initial,
                        target_bps: target,
                        elapsed: Millis(0),
                    });
                }
                UnravelResult::Applied
            }
            GlossOp::StepGradient {
                id,
                new_content_height,
            } => {
                let Some(idx) = self.entries.iter().position(|e| e.id == id) else {
                    return UnravelResult::NotFound;
                };
                let entry = &mut self.entries[idx];
                entry.stage = entry.stage.next();
                entry.content_height = nonneg(new_content_height);
                animate_to(entry, BPS_ONE, instant);
                UnravelResult::Applied
            }
            GlossOp::Close(id) => {
                let mut found = false;
                for entry in &self.entries {
                    if entry.id == id {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return UnravelResult::NotFound;
                }
                let len = self.entries.len();
                for read in 0..len {
                    let candidate = self.entries[read];
                    if is_self_or_descendant(candidate, id, &self.entries) {
                        let entry = &mut self.entries[read];
                        animate_to(entry, BPS_ZERO, instant);
                    }
                }
                UnravelResult::Applied
            }
            GlossOp::CloseAll => {
                for entry in &mut self.entries {
                    animate_to(entry, BPS_ZERO, instant);
                }
                UnravelResult::Applied
            }
        }
    }
}

#[inline]
fn animate_to(entry: &mut GlossEntry, target: Bps, instant: bool) {
    let clamped = clamp_bps(target);
    entry.target_bps = clamped;
    if instant {
        entry.current_bps = clamped;
        entry.from_bps = clamped;
        entry.elapsed = Millis(0);
    } else if entry.current_bps != clamped {
        entry.from_bps = entry.current_bps;
        entry.elapsed = Millis(0);
    }
}

fn is_self_or_descendant(
    entry: GlossEntry,
    ancestor_id: GlossId,
    entries: &[GlossEntry],
) -> bool {
    let mut current = entry.id;
    let mut parent = entry.parent;
    let mut hops: u8 = 0;
    loop {
        if current == ancestor_id {
            return true;
        }
        let Some(parent_id) = parent else {
            return false;
        };
        if hops > MAX_UNRAVEL_DEPTH {
            return false;
        }
        hops = hops.saturating_add(1);
        match entries.iter().find(|e| e.id == parent_id) {
            Some(parent_entry) => {
                current = parent_entry.id;
                parent = parent_entry.parent;
            }
            None => return false,
        }
    }
}
