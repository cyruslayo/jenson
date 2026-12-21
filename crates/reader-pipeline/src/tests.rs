use alloc::vec;
use alloc::vec::Vec;
use core_units::{
    BPS_ONE, BaseY, BlockId, Bps, ExpandedY, FoldId, GlossId, Millis, SUBPX_PER_PX, ScreenY, SubPx,
};
use doc_fold::{FoldConfig, FoldDirection, FoldOp, SegmentKind};
use fluid_gloss::{
    BaseBlockSpan, GlossConfig, GlossOp, GradientStage, PlacementPreference, UnravelResult,
};

use crate::{
    PipelineConfig, PipelineHit, PipelineLayout, PipelineOp, PipelineState, ScreenGlossPlacement,
};

type GlossOpSpec = (u8, u8, u8, u8, u16, u8);
type FoldOpSpec = (u8, u8, u8, u16, u8);
type OpSpec = (u8, GlossOpSpec, FoldOpSpec);

fn blocks_from_heights_px(heights_px: &[u16]) -> Vec<BaseBlockSpan> {
    let mut blocks = Vec::with_capacity(heights_px.len());
    let mut y = 0i64;
    for (i, &h_px) in heights_px.iter().enumerate() {
        let h = (h_px as i64) * SUBPX_PER_PX;
        blocks.push(BaseBlockSpan::new(
            BlockId(i as u32),
            BaseY(SubPx(y)),
            SubPx(h),
        ));
        y = y.saturating_add(h);
    }
    blocks
}

fn instant_cfg() -> PipelineConfig {
    PipelineConfig {
        gloss: GlossConfig {
            anim_duration: Millis(0),
            ..GlossConfig::default()
        },
        fold: FoldConfig {
            anim_duration: Millis(0),
            ..FoldConfig::default()
        },
        ..PipelineConfig::default()
    }
}

fn new_state(block_count: usize) -> PipelineState {
    PipelineState::new(block_count, read_wear::WearConfig::default())
}

fn gloss_op_from_spec(spec: GlossOpSpec, block_count: usize) -> GlossOp {
    let (kind_raw, id_raw, anchor_raw, mode_raw, content_raw, _time_raw) = spec;
    let id = GlossId((id_raw % 6) as u32);
    let n = block_count.max(1);
    let anchor = (anchor_raw as usize) % n;
    let preference = match mode_raw & 3 {
        0 => PlacementPreference::Auto,
        1 => PlacementPreference::ForceInterline,
        2 => PlacementPreference::ForceMargin,
        _ => PlacementPreference::ForceOverlay,
    };
    let stage = match (mode_raw >> 2) & 3 {
        0 => GradientStage::Collapsed,
        1 => GradientStage::Preview,
        2 => GradientStage::Excerpt,
        _ => GradientStage::Unraveled,
    };
    let content_height = SubPx(((content_raw % 160) as i64) * SUBPX_PER_PX);
    match kind_raw % 6 {
        0 => GlossOp::Open {
            id,
            anchor_block: anchor,
            parent: None,
            stage,
            content_height,
            preference,
        },
        1 => GlossOp::Open {
            id,
            anchor_block: anchor,
            parent: Some(GlossId(((id_raw as u32) + 1) % 6)),
            stage,
            content_height,
            preference,
        },
        2 => GlossOp::StepGradient {
            id,
            new_content_height: content_height,
        },
        3 => GlossOp::Close(id),
        4 => GlossOp::CloseAll,
        _ => GlossOp::Open {
            id,
            anchor_block: anchor,
            parent: Some(id),
            stage,
            content_height,
            preference,
        },
    }
}

fn fold_op_from_spec(spec: FoldOpSpec, block_count: usize) -> FoldOp {
    let (kind_raw, a_raw, b_raw, bps_raw, _time_raw) = spec;
    let n = block_count.max(1);
    let anchor_a = (a_raw as usize) % n;
    let anchor_b = (b_raw as usize) % n;
    let (s, e) = if anchor_a <= anchor_b {
        (anchor_a, anchor_b)
    } else {
        (anchor_b, anchor_a)
    };
    let bps = Bps(bps_raw % (BPS_ONE.0 + 1));
    match kind_raw % 5 {
        0 => FoldOp::CollapseRange {
            start: s,
            end: e,
            target_bps: bps,
        },
        1 => FoldOp::Unfold(FoldId((a_raw % 4) as u32)),
        2 => FoldOp::UnfoldAllAndFocus(anchor_a),
        3 => FoldOp::AggregateTargets {
            targets: vec![anchor_a],
            context_margin: (b_raw % 2) as usize,
            direction: match a_raw % 3 {
                0 => FoldDirection::All,
                1 => FoldDirection::Above(anchor_a),
                _ => FoldDirection::Below(anchor_a),
            },
            intensity_bps: bps,
        },
        _ => FoldOp::CollapseRange {
            start: s,
            end: s,
            target_bps: bps,
        },
    }
}

fn op_from_spec(spec: OpSpec, block_count: usize) -> PipelineOp {
    let (kind_raw, g, f) = spec;
    let gloss_op = gloss_op_from_spec(g, block_count);
    let fold_op = fold_op_from_spec(f, block_count);
    match kind_raw % 5 {
        0 => PipelineOp::Gloss(gloss_op),
        1 => PipelineOp::Fold(fold_op),
        2 => PipelineOp::Batch {
            gloss: Some(gloss_op),
            fold: Some(fold_op),
            wear: None,
        },
        3 => PipelineOp::Batch {
            gloss: Some(gloss_op),
            fold: None,
            wear: None,
        },
        _ => PipelineOp::Batch {
            gloss: None,
            fold: Some(fold_op),
            wear: None,
        },
    }
}

fn apply_seq(
    state: &mut PipelineState,
    blocks: &[BaseBlockSpan],
    cfg: &PipelineConfig,
    specs: &[OpSpec],
) {
    for &spec in specs {
        let op = op_from_spec(spec, blocks.len());
        let _ = state.commit(blocks, cfg, op, None);
        let dt = Millis(10 + (spec.1.5 as u64) * 20);
        let _ = state.step(dt);
    }
}

fn active_fold_for_block(layout: &PipelineLayout, block_index: usize) -> Option<FoldId> {
    for seg in layout.fold_layout().segments() {
        if let SegmentKind::Fold {
            id,
            start_block,
            end_block,
            current_bps,
            ..
        } = seg.kind
            && current_bps.0 > 0
            && block_index >= start_block
            && block_index <= end_block
        {
            return Some(id);
        }
    }
    None
}

fn block_in_focus(layout: &PipelineLayout, block_index: usize) -> bool {
    for seg in layout.fold_layout().segments() {
        if let SegmentKind::Focus {
            start_block,
            end_block,
        } = seg.kind
            && block_index >= start_block
            && block_index <= end_block
        {
            return true;
        }
    }
    false
}

fn placement_anchor(placement: ScreenGlossPlacement) -> (GlossId, usize) {
    match placement {
        ScreenGlossPlacement::Margin {
            id, anchor_block, ..
        }
        | ScreenGlossPlacement::Interline {
            id, anchor_block, ..
        }
        | ScreenGlossPlacement::DimOverlay {
            id, anchor_block, ..
        } => (id, anchor_block),
    }
}

// ---------------------------------------------------------------------------
// 7 Required bolero::check! Property Tests (SPEC.md section 4)
// ---------------------------------------------------------------------------

#[test]
fn bolero_absorbed_span_contiguity() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>)>()
        .for_each(|(heights, specs)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(12).map(|&h| (h % 320) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig::default();
            let mut state = new_state(blocks.len());
            let bounded: Vec<OpSpec> = specs.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);

            let layout = state.layout(&blocks, &cfg);
            let absorbed = layout.absorbed_spans();
            assert_eq!(absorbed.len(), blocks.len());
            let total = layout.gloss_layout().total_expanded_h();
            for (k, span) in absorbed.iter().enumerate() {
                assert_eq!(span.id, blocks[k].id);
                assert!(span.y0.0.0 >= 0, "absorbed span y0 must be non-negative");
                assert!(
                    span.height.0 >= 0,
                    "absorbed span height must be non-negative"
                );
                if k + 1 < absorbed.len() {
                    assert_eq!(
                        span.y0.0.0 + span.height.0,
                        absorbed[k + 1].y0.0.0,
                        "absorbed spans must be contiguous at {k}"
                    );
                } else {
                    assert_eq!(
                        span.y0.0.0 + span.height.0,
                        total.0,
                        "last absorbed span must end at total_expanded_h"
                    );
                }
            }
            let sum_h: i64 = absorbed.iter().map(|s| s.height.0).sum();
            assert_eq!(sum_h, total.0 - absorbed[0].y0.0.0);
        });
}

#[test]
fn bolero_global_monotonicity_base_to_screen() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, i64, i64)>()
        .for_each(|(heights, specs, raw_a, raw_b)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(12).map(|&h| (h % 320) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig::default();
            let mut state = new_state(blocks.len());
            let bounded: Vec<OpSpec> = specs.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);

            let base_end = blocks
                .last()
                .map(|b| b.y0.0.0.saturating_add(b.height.0))
                .unwrap_or(0);
            let span = base_end.max(1);
            let a = raw_a.rem_euclid(span + 1);
            let b = raw_b.rem_euclid(span + 1);
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            let y_lo = layout.base_to_screen(BaseY(SubPx(lo)));
            let y_hi = layout.base_to_screen(BaseY(SubPx(hi)));
            assert!(
                y_lo <= y_hi,
                "base_to_screen must be globally monotone: {y_lo:?} vs {y_hi:?}"
            );
        });
}

#[test]
fn bolero_exact_composed_focus_bijection() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, u64)>()
        .for_each(|(heights, specs, probe)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(12).map(|&h| (h % 320) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig::default();
            let mut state = new_state(blocks.len());
            let bounded: Vec<OpSpec> = specs.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);

            for (k, b) in blocks.iter().enumerate() {
                if !block_in_focus(&layout, k) {
                    continue;
                }
                let len_raw = b.height.0;
                if len_raw <= 0 {
                    continue;
                }
                let mid_off = (probe % (len_raw as u64)) as i64;
                for off in [0, mid_off, len_raw - 1] {
                    let y = BaseY(SubPx(b.y0.0.0 + off));
                    let hit = layout.screen_to_base(layout.base_to_screen(y));
                    assert_eq!(
                        hit,
                        PipelineHit::BlockBody {
                            block_index: k,
                            base_y: y,
                        },
                        "exact focus bijection failed for block {k} offset {off}"
                    );
                }
            }
        });
}

#[test]
fn bolero_folded_anchor_gloss_suppression() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>)>()
        .for_each(|(heights, specs)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 240) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig::default();
            let mut state = new_state(blocks.len());
            let bounded: Vec<OpSpec> = specs.iter().take(10).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);

            for &placement in layout.placements() {
                let (_, anchor) = placement_anchor(placement);
                assert!(
                    active_fold_for_block(&layout, anchor).is_none(),
                    "placement anchored in an active Fold segment at block {anchor}"
                );
            }

            let mut suppressed = 0u32;
            for placed in layout.gloss_layout().placed() {
                if active_fold_for_block(&layout, placed.anchor_block).is_some() {
                    suppressed += 1;
                }
            }
            let total_count: u32 = layout
                .fold_summaries()
                .iter()
                .map(|s| s.folded_gloss_count)
                .sum();
            assert_eq!(
                total_count, suppressed,
                "sum of folded_gloss_count must equal suppressed active glosses"
            );
        });
}

#[test]
fn bolero_post_fold_margin_separation() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, u16, u16)>()
        .for_each(|(heights, specs, gap_px, drift_px)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 240) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig {
                gloss: GlossConfig {
                    margin_gap: SubPx::from_px((*gap_px % 16) as i32),
                    max_margin_drift: SubPx::from_px((*drift_px % 60) as i32),
                    ..GlossConfig::default()
                },
                fold: FoldConfig::default(),
                ..PipelineConfig::default()
            };
            let mut state = new_state(blocks.len());
            let bounded: Vec<OpSpec> = specs.iter().take(10).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);

            let mut cards: Vec<(ScreenY, SubPx, usize)> = Vec::new();
            for &placement in layout.placements() {
                if let ScreenGlossPlacement::Margin {
                    anchor_block,
                    y0,
                    height,
                    ..
                } = placement
                {
                    cards.push((y0, height, anchor_block));
                }
            }
            cards.sort_unstable_by_key(|&(y0, _, anchor)| (y0.0.0, anchor));

            for &(y0, _height, anchor) in &cards {
                let ideal_exp = layout
                    .gloss_layout()
                    .expanded_blocks()
                    .get(anchor)
                    .map(|b| b.y0)
                    .expect("margin anchor block exists");
                let ideal = layout.fold_layout().expanded_to_screen(ideal_exp);
                assert!(y0 >= ideal, "margin card cannot sit above its ideal ScreenY");
                let drift = SubPx(y0.0.0.saturating_sub(ideal.0.0));
                assert!(
                    drift <= cfg.gloss.max_margin_drift,
                    "margin drift exceeds max_margin_drift"
                );
            }
            for pair in cards.windows(2) {
                let (y0_a, h_a, _) = pair[0];
                let (y0_b, _, _) = pair[1];
                assert!(
                    y0_a.0.0 + h_a.0 + cfg.gloss.margin_gap.0 <= y0_b.0.0,
                    "margin cards violate margin_gap separation"
                );
            }
        });
}

#[test]
fn bolero_stationary_scroll_delta_anchor_stability() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, u8)>()
        .for_each(|(heights, specs, anchor_sel)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 240) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig::default();
            let mut state = new_state(blocks.len());
            let bounded: Vec<OpSpec> = specs.iter().take(8).copied().collect();
            let k = (*anchor_sel as usize) % blocks.len();
            let anchor = BlockId(k as u32);
            for &spec in &bounded {
                let op = op_from_spec(spec, blocks.len());
                let before_layout = state.layout(&blocks, &cfg);
                let before_y = before_layout.base_to_screen(blocks[k].y0);
                let res = state.commit(&blocks, &cfg, op, Some(anchor));
                let after_layout = state.layout(&blocks, &cfg);
                if block_in_focus(&after_layout, k) {
                    let after_y = after_layout.base_to_screen(blocks[k].y0);
                    assert_eq!(
                        before_y.0.0 + res.scroll_delta.0,
                        after_y.0.0,
                        "scroll_delta must keep focus anchor stationary"
                    );
                }
                let _ = state.step(Millis(60));
            }
        });
}

#[test]
fn bolero_preview_purity_and_unified_convergence() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, OpSpec)>()
        .for_each(|(heights, specs, preview_spec)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 240) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig::default();
            let mut state = new_state(blocks.len());
            let bounded: Vec<OpSpec> = specs.iter().take(6).copied().collect();
            for &spec in &bounded {
                let op = op_from_spec(spec, blocks.len());
                let _ = state.commit(&blocks, &cfg, op, None);
                let _ = state.step(Millis(40 + (spec.0 as u64) * 10));
            }

            let before = state.clone();
            let preview_op = op_from_spec(*preview_spec, blocks.len());
            let preview_layout = state.preview(&blocks, &cfg, &preview_op);
            assert_eq!(state, before, "preview must not mutate PipelineState");

            let mut scratch = before.clone();
            let instant = instant_cfg();
            let _ = scratch.commit(&blocks, &instant, preview_op, None);
            let expected_layout = scratch.layout(&blocks, &cfg);
            assert_eq!(
                preview_layout, expected_layout,
                "preview must equal the instantaneous feed-forward layout"
            );

            let dt = Millis(70);
            let mut steps = 0;
            loop {
                let active = state.step(dt);
                steps += 1;
                if !active {
                    break;
                }
                assert!(
                    steps < 64,
                    "pipeline must converge within bounded virtual steps"
                );
            }
            assert!(
                state
                    .gloss_state()
                    .entries()
                    .iter()
                    .all(|e| !e.is_animating())
            );
            assert!(
                state
                    .fold_state()
                    .folds()
                    .iter()
                    .all(|f| !f.is_animating())
            );
            assert!(
                !state.step(dt),
                "settled pipeline must return false from step"
            );
        });
}

// ---------------------------------------------------------------------------
// Targeted edge unit tests
// ---------------------------------------------------------------------------

#[test]
fn empty_document_is_safe_and_inert() {
    let blocks: [BaseBlockSpan; 0] = [];
    let cfg = instant_cfg();
    let mut state = new_state(blocks.len());
    let layout = state.layout(&blocks, &cfg);

    assert!(layout.absorbed_spans().is_empty());
    assert!(layout.placements().is_empty());
    assert!(layout.fold_summaries().is_empty());
    assert_eq!(layout.total_screen_h(), SubPx(0));
    assert_eq!(layout.base_to_screen(BaseY(SubPx(0))), ScreenY(SubPx(0)));
    assert_eq!(
        layout.base_to_screen(BaseY(SubPx(1024))),
        ScreenY(SubPx(0))
    );
    assert_eq!(
        layout.screen_to_base(ScreenY(SubPx(0))),
        PipelineHit::OutOfBounds
    );
    assert_eq!(layout.hit_margin(ScreenY(SubPx(0))), None);
    assert_eq!(layout.hover_flip(ScreenY(SubPx(0))), None);

    let open = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(0),
            anchor_block: 0,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(40),
            preference: PlacementPreference::ForceInterline,
        }),
        None,
    );
    assert_eq!(open.gloss_result, Some(UnravelResult::AnchorOutOfBounds));
    assert_eq!(open.scroll_delta, SubPx(0));
    let fold = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Fold(FoldOp::CollapseRange {
            start: 0,
            end: 3,
            target_bps: BPS_ONE,
        }),
        Some(BlockId(0)),
    );
    assert_eq!(fold.scroll_delta, SubPx(0));
    assert!(state.gloss_state().entries().is_empty());
    assert!(state.fold_state().folds().is_empty());
    assert!(!state.step(Millis(100)));

    let preview = state.preview(&blocks, &cfg, &PipelineOp::Gloss(GlossOp::CloseAll));
    assert_eq!(preview, layout);
}

#[test]
fn batch_op_opens_gloss_and_folds_in_single_commit() {
    let heights = [100u16; 8];
    let blocks = blocks_from_heights_px(&heights);
    let cfg = instant_cfg();
    let mut state = new_state(blocks.len());

    let op = PipelineOp::Batch {
        gloss: Some(GlossOp::Open {
            id: GlossId(7),
            anchor_block: 2,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(50),
            preference: PlacementPreference::ForceInterline,
        }),
        fold: Some(FoldOp::CollapseRange {
            start: 4,
            end: 6,
            target_bps: BPS_ONE,
        }),
        wear: None,
    };
    let res = state.commit(&blocks, &cfg, op, Some(BlockId(3)));
    assert_eq!(res.gloss_result, Some(UnravelResult::Applied));
    assert_eq!(res.fold_focus_block, None);
    assert!(!res.animating);
    assert_eq!(res.scroll_delta, SubPx::from_px(58));

    let layout = state.layout(&blocks, &cfg);
    assert_eq!(layout.gloss_layout().placed().len(), 1);
    assert_eq!(layout.fold_summaries().len(), 1);
    assert_eq!(layout.fold_summaries()[0].fold_id, FoldId(0));
    assert_eq!(layout.fold_summaries()[0].folded_gloss_count, 0);

    let interline = layout
        .placements()
        .iter()
        .find_map(|p| match *p {
            ScreenGlossPlacement::Interline {
                id,
                anchor_block,
                y0,
                height,
            } => Some((id, anchor_block, y0, height)),
            _ => None,
        })
        .expect("interline gloss placement");
    assert_eq!(interline.0, GlossId(7));
    assert_eq!(interline.1, 2);
    assert_eq!(interline.2, ScreenY(SubPx::from_px(300)));
    assert_eq!(interline.3, SubPx::from_px(58));

    assert!(block_in_focus(&layout, 3));
    assert_eq!(
        layout.base_to_screen(blocks[3].y0),
        ScreenY(SubPx::from_px(358))
    );
    assert_eq!(
        layout.screen_to_base(ScreenY(SubPx::from_px(368))),
        PipelineHit::BlockBody {
            block_index: 3,
            base_y: BaseY(SubPx::from_px(310)),
        }
    );

    let mut folded = false;
    for seg in layout.fold_layout().segments() {
        if let SegmentKind::Fold {
            start_block,
            end_block,
            current_bps,
            ..
        } = seg.kind
            && start_block == 4
            && end_block == 6
            && current_bps == BPS_ONE
        {
            folded = true;
        }
    }
    assert!(folded, "batch fold must be installed on blocks 4..=6");
}

#[test]
fn dim_overlay_degrades_when_screen_drift_exceeds_max_margin_drift() {
    let heights = [2u16, 64, 2];
    let blocks = blocks_from_heights_px(&heights);
    let cfg = instant_cfg();

    let build = |card0_h_px: i32| {
        let mut state = new_state(blocks.len());
        let _ = state.commit(
            &blocks,
            &cfg,
            PipelineOp::Gloss(GlossOp::Open {
                id: GlossId(0),
                anchor_block: 0,
                parent: None,
                stage: GradientStage::Preview,
                content_height: SubPx::from_px(card0_h_px),
                preference: PlacementPreference::ForceMargin,
            }),
            None,
        );
        let _ = state.commit(
            &blocks,
            &cfg,
            PipelineOp::Gloss(GlossOp::Open {
                id: GlossId(1),
                anchor_block: 2,
                parent: None,
                stage: GradientStage::Preview,
                content_height: SubPx::from_px(40),
                preference: PlacementPreference::ForceMargin,
            }),
            None,
        );
        let _ = state.commit(
            &blocks,
            &cfg,
            PipelineOp::Fold(FoldOp::CollapseRange {
                start: 1,
                end: 1,
                target_bps: BPS_ONE,
            }),
            None,
        );
        state.layout(&blocks, &cfg)
    };

    // Default gap = 12px, max_margin_drift = 120px; block 2 ideal ScreenY = 2px + 18px = 20px.
    // 140px-tall card 0 pushes the cursor to 152px: drift = 152 - 20 = 132px > 120px.
    let degraded = build(140);
    assert_eq!(degraded.placements().len(), 2);
    match (degraded.placements()[0], degraded.placements()[1]) {
        (
            ScreenGlossPlacement::Margin {
                id: id0,
                anchor_block: a0,
                y0,
                height: h0,
            },
            ScreenGlossPlacement::DimOverlay {
                id: id1,
                anchor_block: a1,
                anchor_y0,
                height: h1,
            },
        ) => {
            assert_eq!(id0, GlossId(0));
            assert_eq!(a0, 0);
            assert_eq!(y0, ScreenY(SubPx(0)));
            assert_eq!(h0, SubPx::from_px(140));
            assert_eq!(id1, GlossId(1));
            assert_eq!(a1, 2);
            assert_eq!(anchor_y0, ScreenY(SubPx::from_px(20)));
            assert_eq!(h1, SubPx::from_px(40));
        }
        other => panic!("expected Margin + DimOverlay, got {other:?}"),
    }
    assert_eq!(
        degraded.hit_margin(ScreenY(SubPx::from_px(25))),
        Some(GlossId(0))
    );
    assert_eq!(degraded.hit_margin(ScreenY(SubPx::from_px(141))), None);

    // 128px-tall card 0 pushes the cursor to 140px: drift = 140 - 20 = 120px <= 120px.
    let borderline = build(128);
    assert_eq!(borderline.placements().len(), 2);
    match (borderline.placements()[0], borderline.placements()[1]) {
        (
            ScreenGlossPlacement::Margin {
                id: id0,
                y0,
                height: h0,
                ..
            },
            ScreenGlossPlacement::Margin {
                id: id1,
                anchor_block: a1,
                y0: y1,
                height: h1,
            },
        ) => {
            assert_eq!(id0, GlossId(0));
            assert_eq!(y0, ScreenY(SubPx(0)));
            assert_eq!(h0, SubPx::from_px(128));
            assert_eq!(id1, GlossId(1));
            assert_eq!(a1, 2);
            assert_eq!(y1, ScreenY(SubPx::from_px(140)));
            assert_eq!(h1, SubPx::from_px(40));
            assert!(y0.0.0 + h0.0 + SubPx::from_px(12).0 <= y1.0.0);
        }
        other => panic!("expected two Margin placements, got {other:?}"),
    }
    assert_eq!(
        borderline.hit_margin(ScreenY(SubPx::from_px(145))),
        Some(GlossId(1))
    );
}

#[test]
fn step_is_non_short_circuiting_and_both_animations_advance() {
    let heights = [100u16; 8];
    let blocks = blocks_from_heights_px(&heights);
    let cfg = PipelineConfig::default();
    let mut state = new_state(blocks.len());

    let res = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Batch {
            gloss: Some(GlossOp::Open {
                id: GlossId(1),
                anchor_block: 2,
                parent: None,
                stage: GradientStage::Preview,
                content_height: SubPx::from_px(50),
                preference: PlacementPreference::ForceInterline,
            }),
            fold: Some(FoldOp::CollapseRange {
                start: 4,
                end: 6,
                target_bps: BPS_ONE,
            }),
            wear: None,
        },
        None,
    );
    assert!(res.animating);
    assert_eq!(state.gloss_state().entries()[0].current_bps.0, 0);
    assert_eq!(state.gloss_state().entries()[0].target_bps, BPS_ONE);
    assert_eq!(state.fold_state().folds()[0].current_bps.0, 0);
    assert_eq!(state.fold_state().folds()[0].target_bps, BPS_ONE);

    let active = state.step(Millis(50));
    assert!(active);
    let gloss_progress = state.gloss_state().entries()[0].current_bps.0;
    let fold_progress = state.fold_state().folds()[0].current_bps.0;
    assert!(
        gloss_progress > 0 && gloss_progress < BPS_ONE.0,
        "gloss animation must advance on step"
    );
    assert!(
        fold_progress > 0 && fold_progress < BPS_ONE.0,
        "fold animation must also advance on the same step (no short-circuit)"
    );

    let still = state.step(Millis(220));
    assert!(!still);
    assert_eq!(state.gloss_state().entries()[0].current_bps, BPS_ONE);
    assert_eq!(state.gloss_state().entries()[0].target_bps, BPS_ONE);
    assert_eq!(state.fold_state().folds()[0].current_bps, BPS_ONE);
    assert_eq!(state.fold_state().folds()[0].target_bps, BPS_ONE);
    assert!(!state.step(Millis(16)));
}

#[test]
fn folded_anchor_gloss_suppression_hit_and_hover_flip() {
    let heights = [100u16; 6];
    let blocks = blocks_from_heights_px(&heights);
    let cfg = instant_cfg();
    let mut state = new_state(blocks.len());

    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(1),
            anchor_block: 2,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(40),
            preference: PlacementPreference::ForceMargin,
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(2),
            anchor_block: 3,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(30),
            preference: PlacementPreference::ForceInterline,
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(3),
            anchor_block: 4,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(20),
            preference: PlacementPreference::ForceOverlay,
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(4),
            anchor_block: 1,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(20),
            preference: PlacementPreference::ForceMargin,
        }),
        None,
    );
    let res = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Fold(FoldOp::CollapseRange {
            start: 2,
            end: 4,
            target_bps: BPS_ONE,
        }),
        None,
    );
    assert!(!res.animating);

    let layout = state.layout(&blocks, &cfg);
    assert_eq!(layout.gloss_layout().placed().len(), 4);
    assert_eq!(layout.placements().len(), 1);
    match layout.placements()[0] {
        ScreenGlossPlacement::Margin {
            id,
            anchor_block,
            y0,
            height,
        } => {
            assert_eq!(id, GlossId(4));
            assert_eq!(anchor_block, 1);
            assert_eq!(y0, ScreenY(SubPx::from_px(100)));
            assert_eq!(height, SubPx::from_px(20));
        }
        other => panic!("expected only surviving margin placement, got {other:?}"),
    }
    assert_eq!(layout.fold_summaries().len(), 1);
    assert_eq!(layout.fold_summaries()[0].folded_gloss_count, 3);
    assert_eq!(
        layout.folded_gloss_count(layout.fold_summaries()[0].fold_id),
        3
    );

    assert_eq!(
        layout.hit_margin(ScreenY(SubPx::from_px(110))),
        Some(GlossId(4))
    );
    assert_eq!(layout.hit_margin(ScreenY(SubPx::from_px(205))), None);

    // Fold spine sits after the 200px focus region and collapses to 18px.
    assert_eq!(
        layout.base_to_screen(blocks[5].y0),
        ScreenY(SubPx::from_px(218))
    );
    let hit = layout.screen_to_base(ScreenY(SubPx::from_px(205)));
    match hit {
        PipelineHit::FoldSpine {
            fold_id,
            page_index,
            total_pages,
            expanded_y,
            folded_gloss_count,
        } => {
            assert_eq!(fold_id, layout.fold_summaries()[0].fold_id);
            assert_eq!(page_index, 0);
            assert_eq!(total_pages, 1);
            assert_eq!(folded_gloss_count, 3);
            assert!(expanded_y.0.0 >= SubPx::from_px(200).0);
        }
        other => panic!("expected FoldSpine hit, got {other:?}"),
    }

    assert_eq!(
        layout.screen_to_base(ScreenY(SubPx::from_px(120))),
        PipelineHit::BlockBody {
            block_index: 1,
            base_y: BaseY(SubPx::from_px(120)),
        }
    );

    let flip = layout
        .hover_flip(ScreenY(SubPx::from_px(205)))
        .expect("fold spine supports hover flip preview");
    assert_eq!(flip.page_index, 0);
    assert_eq!(flip.total_pages, 1);
    assert!(layout.hover_flip(ScreenY(SubPx::from_px(50))).is_none());
}

#[test]
fn commit_without_anchor_returns_zero_scroll_delta() {
    let heights = [100u16; 4];
    let blocks = blocks_from_heights_px(&heights);
    let cfg = instant_cfg();
    let mut state = new_state(blocks.len());
    let res = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(0),
            anchor_block: 0,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(30),
            preference: PlacementPreference::ForceInterline,
        }),
        None,
    );
    assert_eq!(res.scroll_delta, SubPx(0));
    assert_eq!(res.gloss_result, Some(UnravelResult::Applied));
    // Anchor out of bounds block id cannot perturb scroll delta.
    let res2 = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Close(GlossId(0))),
        Some(BlockId(99)),
    );
    assert_eq!(res2.scroll_delta, SubPx(0));
    // Sanity: ExpandedY is imported and used by the layout surface.
    assert_eq!(
        layout_expanded_origin(&state.layout(&blocks, &cfg)),
        ExpandedY(SubPx(0))
    );
}

fn layout_expanded_origin(layout: &PipelineLayout) -> ExpandedY {
    layout
        .gloss_layout()
        .expanded_blocks()
        .first()
        .map(|b| b.y0)
        .unwrap_or(ExpandedY(SubPx(0)))
}
