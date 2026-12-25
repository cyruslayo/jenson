//! Focus folding for UI Milestone 5: fold everything except highlighted passages, the headings
//! above them, and closely read blocks, without losing the folds the reader made by hand.

use doc_fold::{FoldDirection, FoldOp, SegmentKind};
use reader_pipeline::{Bps, Millis, PipelineConfig, PipelineLayout, PipelineOp};
use rune::Tx;

use super::{BOTTOM_PADDING, ReaderShell, block_margin_sequence, clamp_scroll, fold};

/// Read wear at which a block stays open in Focus (15 s of dwell). Provisional.
pub const FOCUS_READ_WEAR_BPS: u16 = 5_000;
/// Lowest place, as a share of the viewport, an off-screen anchor is brought to.
const ANCHOR_MAX_SHARE: f32 = 1.0 / 3.0;

/// Focus while it is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusState {
    /// Inclusive ranges the reader folded by hand, put back when Focus is turned off.
    pub saved: Vec<(usize, usize)>,
}

impl ReaderShell {
    /// Ranges folded or folding right now, leaving out folds that are opening.
    pub fn collapsed_ranges(&self) -> Vec<(usize, usize)> {
        self.pipeline
            .fold_state()
            .folds()
            .iter()
            .filter(|fold| fold.target_bps.0 > 0)
            .map(|fold| (fold.start_block, fold.end_block))
            .collect()
    }

    fn instant_fold_config(&self) -> PipelineConfig {
        let mut cfg = self.current_pipeline_config();
        cfg.fold.anim_duration = Millis(0);
        cfg
    }

    fn commit_fold(&mut self, cfg: &PipelineConfig, op: FoldOp) {
        let _ = self
            .pipeline
            .commit(&self.gloss_blocks, cfg, PipelineOp::Fold(op), None);
    }

    /// Instantly folds every block outside `targets`. Does nothing without a target, because
    /// `doc-fold` would then fold the whole document.
    pub fn fold_all_except(&mut self, targets: Vec<usize>) {
        if targets.is_empty() {
            return;
        }
        let cfg = self.instant_fold_config();
        self.commit_fold(
            &cfg,
            FoldOp::AggregateTargets {
                targets,
                context_margin: 0,
                direction: FoldDirection::All,
                intensity_bps: Bps(10_000),
            },
        );
    }

    /// Instantly replaces every fold with exactly `ranges`. They are collapsed one at a time:
    /// `doc-fold` keeps ranges that only touch apart, while a single `AggregateTargets` would
    /// join neighbouring sections into one spine.
    pub fn replace_folds(&mut self, ranges: &[(usize, usize)]) {
        self.fold_all_except((0..self.blocks.len()).collect());
        let cfg = self.instant_fold_config();
        for &(start, end) in ranges {
            self.commit_fold(
                &cfg,
                FoldOp::CollapseRange {
                    start,
                    end,
                    target_bps: Bps(10_000),
                },
            );
        }
    }

    /// Height of the scrolled content for `layout`. The measured metrics still describe the
    /// previous layout while a handler runs.
    pub fn content_height(&self, layout: &PipelineLayout) -> f32 {
        let origin = self.gloss_blocks.first().map_or(0.0, |b| b.y0.0.to_f32_px());
        let ends_folded = matches!(
            layout.fold_layout().segments().last().map(|seg| &seg.kind),
            Some(SegmentKind::Fold { .. })
        );
        let tail = match block_margin_sequence(&self.blocks).last() {
            Some(&(_, bottom)) if !ends_folded => bottom,
            _ => 0.0,
        };
        origin + layout.total_screen_h().to_f32_px() + tail + BOTTOM_PADDING
    }

    /// Top of a block in the scrolled content; a folded block reports its spine's top.
    pub fn block_screen_top(&self, layout: &PipelineLayout, idx: usize) -> f32 {
        let origin = self.gloss_blocks.first().map_or(0.0, |b| b.y0.0.to_f32_px());
        layout
            .gloss_layout()
            .expanded_blocks()
            .get(idx)
            .map_or(0.0, |b| origin + layout.fold_layout().expanded_to_screen(b.y0).0.to_f32_px())
    }

    /// Runs an instant fold change and keeps `anchor` where it was on screen. An anchor that
    /// was off screen is brought into the top third instead.
    pub fn swap_folds_around(
        &mut self,
        anchor: usize,
        tx: &mut Tx,
        swap: impl FnOnce(&mut Self),
    ) {
        let cfg = self.current_pipeline_config();
        let before = self.pipeline.layout(&self.gloss_blocks, &cfg);
        let viewport_h = self.metrics.get().viewport_h;
        let on_screen = self.block_screen_top(&before, anchor) - self.scroll_y;
        let height = self.gloss_blocks[anchor].height.to_f32_px();
        let on_screen = if on_screen >= viewport_h || on_screen + height <= 0.0 {
            viewport_h * ANCHOR_MAX_SHARE
        } else {
            on_screen
        };
        swap(self);
        self.scroll_to_block(anchor, on_screen, tx);
        self.hovered_spine = None;
        self.hovered_toggle = None;
        self.hovered_unfold_all = false;
        self.sync_pipeline_live_values();
        self.note_fold_structure();
        tx.instant();
    }

    /// Scrolls so block `idx` sits `on_screen` px below the viewport top, within the new content.
    pub fn scroll_to_block(&mut self, idx: usize, on_screen: f32, tx: &mut Tx) {
        let cfg = self.current_pipeline_config();
        let layout = self.pipeline.layout(&self.gloss_blocks, &cfg);
        let max = self.content_height(&layout) - self.metrics.get().viewport_h;
        let next = clamp_scroll(self.block_screen_top(&layout, idx) - on_screen, max);
        self.scroll_y = next;
        tx.scroll_to_instant("reader:viewport", 0.0, next);
    }

    /// Scrolls to `target`, limited to the current layout's content.
    pub fn scroll_within_content(&mut self, target: f32, tx: &mut Tx) {
        let top = {
            let cfg = self.current_pipeline_config();
            let layout = self.pipeline.layout(&self.gloss_blocks, &cfg);
            self.block_screen_top(&layout, 0)
        };
        self.scroll_to_block(0, top - target, tx);
    }

    /// Blocks Focus leaves open: highlights, the document title, the headings above each
    /// highlight, and closely read blocks. Never consults saliency, which is only set once Skim
    /// Mode has been used.
    pub fn focus_targets(&self) -> Vec<usize> {
        let mut targets = self.highlights.blocks();
        for idx in targets.clone() {
            let mut level = self.blocks[idx].heading_level().unwrap_or(u8::MAX);
            for above in (0..idx).rev() {
                if let Some(above_level) = self.blocks[above].heading_level()
                    && above_level < level
                {
                    targets.insert(above);
                    level = above_level;
                }
            }
        }
        let styles = self.pipeline.wear_state().styles();
        for (idx, block) in self.blocks.iter().enumerate() {
            let read = styles.get(idx).is_some_and(|s| s.read_wear_bps.0 >= FOCUS_READ_WEAR_BPS);
            if read || block.heading_level() == Some(1) {
                targets.insert(idx);
            }
        }
        targets.into_iter().collect()
    }

    /// `F` or the top-bar control. Returns false when there is nothing to focus on.
    pub fn toggle_focus(&mut self, tx: &mut Tx) -> bool {
        if self.focus.is_some() {
            self.leave_focus(tx);
            return true;
        }
        if !self.highlights.has_live() || self.gloss_blocks.len() != self.blocks.len() {
            return false;
        }
        self.clear_selection(tx);
        self.focus = Some(FocusState {
            saved: self.collapsed_ranges(),
        });
        let targets = self.focus_targets();
        let anchor = self.swap_anchor(|idx| targets.contains(&idx));
        self.swap_folds_around(anchor, tx, |shell| shell.fold_all_except(targets));
        true
    }

    /// Turns Focus off and puts the reader's own folds back.
    pub fn leave_focus(&mut self, tx: &mut Tx) {
        let Some(FocusState { saved }) = self.focus.take() else {
            return;
        };
        self.clear_selection(tx);
        let folds_again = |idx: usize| saved.iter().any(|&(a, b)| (a..=b).contains(&idx));
        let anchor = self.swap_anchor(|idx| !folds_again(idx));
        self.swap_folds_around(anchor, tx, |shell| shell.replace_folds(&saved));
    }

    /// Keeps ink and Focus in step after highlights were added or cleared.
    pub fn after_highlights_changed(&mut self, tx: &mut Tx) {
        self.sync_skim_inputs();
        if self.pipeline.wear_is_animating() {
            tx.wake_after(std::time::Duration::ZERO);
        }
        if !self.highlights.has_live() {
            self.leave_focus(tx);
        }
        if self.highlights.items.is_empty() {
            // Nothing left to ask about.
            self.pending_open = None;
        }
    }

    /// Unfolding one spine by hand: sections inside it must not fold again when Focus ends.
    pub fn forget_saved_folds_in(&mut self, start: usize, end: usize) {
        if let Some(focus) = &mut self.focus {
            focus.saved.retain(|fold| fold.1 < start || fold.0 > end);
        }
        if self.collapsed_ranges().is_empty() {
            self.focus = None;
        }
    }

    /// A section folded by hand during Focus is one of the reader's own folds too.
    pub fn remember_manual_fold(&mut self, section: fold::SectionRange) {
        if let Some(focus) = &mut self.focus {
            focus.saved.push((section.heading_index, section.fold_end_inclusive()));
        }
    }

    /// The block to hold still while folds are swapped: the first highlighted one on screen that
    /// satisfies `stays`, else any such block. In Focus the first block is often the title, far
    /// from what is being read.
    pub fn swap_anchor(&self, stays: impl Fn(usize) -> bool) -> usize {
        let highlighted = self.highlights.blocks();
        self.first_on_screen(|idx| highlighted.contains(&idx) && stays(idx))
            .or_else(|_| self.first_on_screen(&stays))
            .unwrap_or_else(|nearest| nearest)
    }

    /// The first unfolded block on screen that satisfies `stays`, or as `Err` the one nearest to
    /// the top of the viewport.
    pub fn first_on_screen(&self, stays: impl Fn(usize) -> bool) -> Result<usize, usize> {
        let cfg = self.current_pipeline_config();
        let layout = self.pipeline.layout(&self.gloss_blocks, &cfg);
        let folded = |idx: usize| {
            layout.fold_layout().segments().iter().any(|seg| {
                matches!(seg.kind, SegmentKind::Fold { start_block, end_block, .. }
                    if (start_block..=end_block).contains(&idx))
            })
        };
        let bottom = self.scroll_y + self.metrics.get().viewport_h;
        let mut nearest = (f32::INFINITY, 0);
        for (idx, block) in self.gloss_blocks.iter().enumerate().filter(|&(i, _)| stays(i)) {
            let top = self.block_screen_top(&layout, idx);
            if !folded(idx)
                && top + block.height.to_f32_px() > self.scroll_y + 0.5
                && top < bottom
            {
                return Ok(idx);
            }
            let distance = (top - self.scroll_y).abs();
            if distance < nearest.0 {
                nearest = (distance, idx);
            }
        }
        Err(nearest.1)
    }
}
