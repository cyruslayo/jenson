use alloc::vec::Vec;
use core_units::{Bps, Millis, SubPx};

use crate::math::{
    accumulate_edit_count, accumulate_read_ms, compute_edit_wear_bps, compute_read_wear_bps,
    compute_target_opacity, effective_floor_bps, project_scrollbar_mark,
};
use crate::types::{
    BlockVisualStyle, MAX_BPS, SALIENCY_MARK_THRESHOLD_BPS, ScrollbarMark, WearConfig, WearOp,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct BlockWear {
    read_ms: u64,
    edit_count: u32,
    saliency_bps: Bps,
    current_opacity_bps: Bps,
    from_opacity_bps: Bps,
    target_opacity_bps: Bps,
    elapsed: Millis,
}

/// Per-document wear, saliency, and opacity-transition state on a virtual clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WearState {
    cfg: WearConfig,
    blocks: Vec<BlockWear>,
    focus: Option<usize>,
}

impl WearState {
    /// Create a paper-quiet state with `block_count` blocks. With the default config
    /// (modulation strength zero) every block starts at full `10_000` bps contrast.
    pub fn new(block_count: usize, cfg: WearConfig) -> Self {
        let initial_target = compute_target_opacity(
            cfg.min_opacity_bps,
            cfg.modulation_strength_bps,
            Bps(0),
            false,
        );
        let initial_target = Bps(initial_target
            .0
            .clamp(effective_floor_bps(cfg.min_opacity_bps).0, MAX_BPS));
        let mut blocks = Vec::with_capacity(block_count);
        for _ in 0..block_count {
            blocks.push(BlockWear {
                read_ms: 0,
                edit_count: 0,
                saliency_bps: Bps(0),
                current_opacity_bps: initial_target,
                from_opacity_bps: initial_target,
                target_opacity_bps: initial_target,
                elapsed: Millis(0),
            });
        }
        Self {
            cfg,
            blocks,
            focus: None,
        }
    }

    #[inline]
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    #[inline]
    pub fn config(&self) -> WearConfig {
        self.cfg
    }

    #[inline]
    pub fn focused_block(&self) -> Option<usize> {
        self.focus
    }

    #[inline]
    pub fn target_opacity_bps(&self, block_index: usize) -> Option<Bps> {
        self.blocks.get(block_index).map(|b| b.target_opacity_bps)
    }

    #[inline]
    pub fn current_opacity_bps(&self, block_index: usize) -> Option<Bps> {
        self.blocks.get(block_index).map(|b| b.current_opacity_bps)
    }

    #[inline]
    pub fn read_ms(&self, block_index: usize) -> Option<u64> {
        self.blocks.get(block_index).map(|b| b.read_ms)
    }

    #[inline]
    pub fn edit_count(&self, block_index: usize) -> Option<u32> {
        self.blocks.get(block_index).map(|b| b.edit_count)
    }

    #[inline]
    pub fn saliency_bps(&self, block_index: usize) -> Option<Bps> {
        self.blocks.get(block_index).map(|b| b.saliency_bps)
    }

    /// Pure non-mutating feedforward preview of `op` applied instantaneously to a
    /// settled copy of the current state.
    pub fn preview(&self, op: &WearOp) -> Vec<BlockVisualStyle> {
        let mut scratch = self.clone();
        for block in &mut scratch.blocks {
            block.current_opacity_bps = block.target_opacity_bps;
            block.from_opacity_bps = block.target_opacity_bps;
            block.elapsed = Millis(0);
        }
        scratch.apply_op(*op, true);
        scratch.styles()
    }

    /// Apply an operation and retarget opacities, honoring `cfg.fade_duration`.
    pub fn commit(&mut self, op: WearOp) {
        let snap = self.cfg.fade_duration.0 == 0;
        self.apply_op(op, snap);
    }

    /// Advance opacity transitions on the virtual clock. Returns `true` while any
    /// block is still animating after this step.
    pub fn step(&mut self, dt: Millis) -> bool {
        let cfg = self.cfg;
        let duration = cfg.fade_duration.0;
        let floor = effective_floor_bps(cfg.min_opacity_bps).0 as i128;
        let full = MAX_BPS as i128;
        let mut animating = false;
        for block in &mut self.blocks {
            if block.current_opacity_bps == block.target_opacity_bps {
                continue;
            }
            if duration == 0 {
                block.current_opacity_bps = block.target_opacity_bps;
                block.from_opacity_bps = block.target_opacity_bps;
                block.elapsed = Millis(0);
                continue;
            }
            let elapsed = block.elapsed.0.saturating_add(dt.0);
            if elapsed >= duration {
                block.current_opacity_bps = block.target_opacity_bps;
                block.from_opacity_bps = block.target_opacity_bps;
                block.elapsed = Millis(duration);
            } else {
                block.elapsed = Millis(elapsed);
                let eased = ease_out_cubic_bps(elapsed, duration);
                let from = block.from_opacity_bps.0 as i128;
                let target = block.target_opacity_bps.0 as i128;
                let next = from + ((target - from) * eased) / full;
                let clamped = next.clamp(floor, full);
                block.current_opacity_bps = Bps(clamped as u16);
                if block.current_opacity_bps != block.target_opacity_bps {
                    animating = true;
                }
            }
        }
        animating
    }

    /// Current per-block visual styles in ascending block-index order.
    pub fn styles(&self) -> Vec<BlockVisualStyle> {
        let mut out = Vec::with_capacity(self.blocks.len());
        for (idx, block) in self.blocks.iter().enumerate() {
            out.push(BlockVisualStyle {
                block_index: idx,
                opacity_bps: block.current_opacity_bps,
                read_wear_bps: compute_read_wear_bps(block.read_ms, self.cfg.dwell_saturation_ms),
                edit_wear_bps: compute_edit_wear_bps(block.edit_count, self.cfg.edit_weight_bps),
                is_revealed: self.focus == Some(idx),
            });
        }
        out
    }

    /// Project worn blocks onto the scrollbar track using the default saliency threshold.
    pub fn scrollbar_marks(
        &self,
        spans: &[(SubPx, SubPx)],
        total_doc_h: SubPx,
        track_height: SubPx,
        min_mark_h: SubPx,
    ) -> Vec<ScrollbarMark> {
        self.scrollbar_marks_with_threshold(
            spans,
            total_doc_h,
            track_height,
            min_mark_h,
            SALIENCY_MARK_THRESHOLD_BPS,
        )
    }

    /// Project blocks with wear or `saliency_bps >= mark_threshold` onto the track.
    pub fn scrollbar_marks_with_threshold(
        &self,
        spans: &[(SubPx, SubPx)],
        total_doc_h: SubPx,
        track_height: SubPx,
        min_mark_h: SubPx,
        mark_threshold: Bps,
    ) -> Vec<ScrollbarMark> {
        let mut marks = Vec::new();
        if total_doc_h.0 <= 0 || track_height.0 <= 0 {
            return marks;
        }
        for (idx, (block, &(y0, height))) in self.blocks.iter().zip(spans.iter()).enumerate() {
            let read_wear = compute_read_wear_bps(block.read_ms, self.cfg.dwell_saturation_ms);
            let edit_wear = compute_edit_wear_bps(block.edit_count, self.cfg.edit_weight_bps);
            if read_wear.0 == 0 && edit_wear.0 == 0 && block.saliency_bps.0 < mark_threshold.0 {
                continue;
            }
            let span = project_scrollbar_mark(y0, height, total_doc_h, track_height, min_mark_h);
            marks.push(ScrollbarMark {
                block_index: idx,
                y0: span.y0,
                height: span.height,
                read_wear_bps: read_wear,
                edit_wear_bps: edit_wear,
            });
        }
        marks
    }

    /// Export block indices where `max(saliency, read_wear, edit_wear) >= threshold`.
    pub fn high_interest_targets(&self, threshold_bps: Bps) -> Vec<usize> {
        let mut out = Vec::new();
        for (idx, block) in self.blocks.iter().enumerate() {
            let read_wear = compute_read_wear_bps(block.read_ms, self.cfg.dwell_saturation_ms);
            let edit_wear = compute_edit_wear_bps(block.edit_count, self.cfg.edit_weight_bps);
            let peak = block.saliency_bps.0.max(read_wear.0).max(edit_wear.0);
            if peak >= threshold_bps.0 {
                out.push(idx);
            }
        }
        out
    }

    fn apply_op(&mut self, op: WearOp, snap: bool) {
        match op {
            WearOp::SetSaliency {
                block_index,
                saliency_bps,
            } => {
                let clamped = clamp_bps(saliency_bps);
                if let Some(block) = self.blocks.get_mut(block_index)
                    && block.saliency_bps != clamped
                {
                    block.saliency_bps = clamped;
                    self.retarget_block(block_index, snap);
                }
            }
            WearOp::RecordDwell { block_index, dt } => {
                if let Some(block) = self.blocks.get_mut(block_index) {
                    block.read_ms = accumulate_read_ms(block.read_ms, dt);
                }
            }
            WearOp::RecordEdit { block_index, count } => {
                if let Some(block) = self.blocks.get_mut(block_index) {
                    block.edit_count = accumulate_edit_count(block.edit_count, count);
                }
            }
            WearOp::SetFocus { block_index } => {
                let next_focus = block_index.filter(|&idx| idx < self.blocks.len());
                if next_focus != self.focus {
                    let previous = self.focus;
                    self.focus = next_focus;
                    if let Some(idx) = previous {
                        self.retarget_block(idx, snap);
                    }
                    if let Some(idx) = next_focus {
                        self.retarget_block(idx, snap);
                    }
                }
            }
            WearOp::SetModulationStrength(strength) => {
                let clamped = clamp_bps(strength);
                if self.cfg.modulation_strength_bps != clamped {
                    self.cfg.modulation_strength_bps = clamped;
                    self.retarget_all(snap);
                }
            }
            WearOp::ResetWear => {
                for block in &mut self.blocks {
                    block.read_ms = 0;
                    block.edit_count = 0;
                }
            }
        }
    }

    fn retarget_all(&mut self, snap: bool) {
        for idx in 0..self.blocks.len() {
            self.retarget_block(idx, snap);
        }
    }

    fn retarget_block(&mut self, idx: usize, snap: bool) {
        let Some(block) = self.blocks.get(idx) else {
            return;
        };
        let saliency = block.saliency_bps;
        let focused = self.focus == Some(idx);
        let floor = effective_floor_bps(self.cfg.min_opacity_bps);
        let target_raw = compute_target_opacity(
            self.cfg.min_opacity_bps,
            self.cfg.modulation_strength_bps,
            saliency,
            focused,
        );
        let target = Bps(target_raw.0.clamp(floor.0, MAX_BPS));
        let fade_zero = self.cfg.fade_duration.0 == 0;
        let block = &mut self.blocks[idx];
        if block.target_opacity_bps == target {
            return;
        }
        block.target_opacity_bps = target;
        if snap || fade_zero {
            block.from_opacity_bps = target;
            block.current_opacity_bps = target;
            block.elapsed = Millis(0);
        } else {
            block.from_opacity_bps = block.current_opacity_bps;
            block.elapsed = Millis(0);
        }
    }
}

#[inline]
fn clamp_bps(bps: Bps) -> Bps {
    if bps.0 > MAX_BPS { Bps(MAX_BPS) } else { bps }
}

fn ease_out_cubic_bps(elapsed: u64, duration: u64) -> i128 {
    let elapsed_128 = elapsed as u128;
    let duration_128 = duration as u128;
    let scale = MAX_BPS as u128;
    let t_bps = (elapsed_128 * scale) / duration_128;
    let inv = scale - t_bps.min(scale);
    let eased = scale - (inv * inv * inv) / 100_000_000u128;
    eased as i128
}
