use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core_units::{
    BPS_ONE, BaseY, BlockId, Bps, FoldId, GlossId, Millis, SUBPX_PER_PX, ScreenY, SubPx,
};
use doc_fold::{FoldConfig, FoldDirection, FoldOp, SegmentKind};
use fluid_gloss::{
    BaseBlockSpan, GlossConfig, GlossOp, GradientStage, PlacementPreference,
};
use read_wear::{
    HARD_MIN_OPACITY_BPS, WearConfig, WearOp, compute_edit_wear_bps, compute_read_wear_bps,
};
use span_anchor::{AnchorConfig, ResolutionTier, create_anchor};

use crate::{
    AnchorEntry, AnchorId, PipelineConfig, PipelineHit, PipelineLayout, PipelineOp, PipelineState,
};

type GlossOpSpec = (u8, u8, u8, u8, u16, u8);
type FoldOpSpec = (u8, u8, u8, u16, u8);
type OpSpec = (u8, GlossOpSpec, FoldOpSpec);
type WearOpSpec = (u8, u8, u16, u32);
type FullOpSpec = (u8, GlossOpSpec, FoldOpSpec, WearOpSpec);
type AnchorSpec = (u8, u8, u8, u8);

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

fn wear_op_from_spec(spec: WearOpSpec, block_count: usize) -> WearOp {
    let (kind_raw, idx_raw, amount_raw, count_raw) = spec;
    let n = block_count.max(1);
    let idx = (idx_raw as usize) % n;
    match kind_raw % 6 {
        0 => WearOp::SetSaliency {
            block_index: idx,
            saliency_bps: Bps(amount_raw % 12_000),
        },
        1 => WearOp::RecordDwell {
            block_index: idx,
            dt: Millis((amount_raw as u64) * 97),
        },
        2 => WearOp::RecordEdit {
            block_index: idx,
            count: count_raw % 5,
        },
        3 => WearOp::SetFocus {
            block_index: if idx_raw & 0x80 != 0 { None } else { Some(idx) },
        },
        4 => WearOp::SetModulationStrength(Bps(amount_raw % 12_000)),
        _ => WearOp::ResetWear,
    }
}

fn full_op_from_spec(spec: FullOpSpec, block_count: usize) -> PipelineOp {
    let (kind_raw, g, f, w) = spec;
    let gloss_op = gloss_op_from_spec(g, block_count);
    let fold_op = fold_op_from_spec(f, block_count);
    let wear_op = wear_op_from_spec(w, block_count);
    match kind_raw % 8 {
        0 => PipelineOp::Gloss(gloss_op),
        1 => PipelineOp::Fold(fold_op),
        2 => PipelineOp::Wear(wear_op),
        3 => PipelineOp::FoldToHighInterest {
            threshold_bps: Bps(w.2 % 12_000),
            margin_blocks: (w.1 as usize) % 3,
        },
        4 | 5 => PipelineOp::Batch {
            gloss: Some(gloss_op),
            fold: Some(fold_op),
            wear: Some(wear_op),
        },
        6 => PipelineOp::Batch {
            gloss: None,
            fold: Some(fold_op),
            wear: Some(wear_op),
        },
        _ => PipelineOp::Batch {
            gloss: Some(gloss_op),
            fold: None,
            wear: Some(wear_op),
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

fn apply_full_seq(
    state: &mut PipelineState,
    blocks: &[BaseBlockSpan],
    cfg: &PipelineConfig,
    specs: &[FullOpSpec],
) {
    for (i, &spec) in specs.iter().enumerate() {
        let op = full_op_from_spec(spec, blocks.len());
        let _ = state.commit(blocks, cfg, op, None);
        let dt = Millis(10 + ((i as u64) * 17) % 80);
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

fn find_anchor_entry(
    id: u32,
    doc_refs: &[&str],
    block_index: usize,
    needle: &str,
    anchor_cfg: &AnchorConfig,
) -> AnchorEntry {
    let text = doc_refs[block_index];
    let start = text.find(needle).expect("needle exists in fixture block");
    let anchor = create_anchor(
        doc_refs,
        BlockId(block_index as u32),
        start,
        start + needle.len(),
        anchor_cfg,
    )
    .expect("valid anchor range");
    AnchorEntry {
        id: AnchorId(id),
        anchor,
    }
}

// ---------------------------------------------------------------------------
// Stage 2 Required bolero::check! Property Tests (SPEC.md section 4)
// ---------------------------------------------------------------------------

#[test]
fn bolero_stage2_wear_orthogonality_geometry_bit_identical() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, Vec<WearOpSpec>, (i64, i64))>()
        .for_each(|(heights, ops, wear_specs, probes)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 240) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = PipelineConfig::default();
            let mut state = PipelineState::new(blocks.len(), WearConfig::default());
            let bounded: Vec<OpSpec> = ops.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            for _ in 0..64 {
                if !state.step(Millis(500)) {
                    break;
                }
            }

            let before = state.layout(&blocks, &cfg);
            let bounded_wear: Vec<WearOpSpec> = wear_specs.iter().take(10).copied().collect();
            for &w in &bounded_wear {
                let wear_op = wear_op_from_spec(w, blocks.len());
                let res = state.commit(
                    &blocks,
                    &cfg,
                    PipelineOp::Wear(wear_op),
                    Some(blocks[0].id),
                );
                assert_eq!(
                    res.scroll_delta,
                    SubPx(0),
                    "wear op must never produce a layout scroll delta"
                );
                let _ = state.step(Millis(20 + (w.0 as u64) * 13));
            }
            let after = state.layout(&blocks, &cfg);

            assert_eq!(after.absorbed_spans(), before.absorbed_spans());
            assert_eq!(after.placements(), before.placements());

            let base_end = blocks
                .last()
                .map(|b| b.y0.0.0.saturating_add(b.height.0))
                .unwrap_or(0);
            let base_span = base_end.max(1);
            let screen_span = before.total_screen_h().0.max(0).max(1);
            for raw in [probes.0, probes.1, 0, base_end, base_end / 2] {
                let y = BaseY(SubPx(raw.rem_euclid(base_span + 1)));
                assert_eq!(
                    after.base_to_screen(y),
                    before.base_to_screen(y),
                    "wear must not shift base_to_screen"
                );
                let s_raw = raw.rem_euclid(screen_span + 1);
                let s = ScreenY(SubPx(s_raw));
                assert_eq!(
                    after.screen_to_base(s),
                    before.screen_to_base(s),
                    "wear must not shift screen_to_base"
                );
                assert_eq!(
                    after.hit_margin(s),
                    before.hit_margin(s),
                    "wear must not shift margin hit-testing"
                );
            }
        });
}

#[test]
fn bolero_stage2_anchor_partition_conservation() {
    bolero::check!()
        .with_type::<(Vec<String>, Vec<OpSpec>, Vec<AnchorSpec>)>()
        .for_each(|(texts, ops, seeds)| {
            let doc: Vec<String> = texts
                .iter()
                .take(6)
                .map(|s| {
                    let truncated: String = s.chars().take(64).collect();
                    if truncated.is_empty() {
                        String::from("alpha beta gamma delta epsilon")
                    } else {
                        truncated
                    }
                })
                .collect();
            if doc.is_empty() {
                return;
            }
            let heights: Vec<u16> = doc
                .iter()
                .map(|s| ((s.chars().count() as u16) % 160) + 30)
                .collect();
            let blocks = blocks_from_heights_px(&heights);
            let doc_refs: Vec<&str> = doc.iter().map(|s| s.as_str()).collect();
            let cfg = PipelineConfig::default();
            let mut state = PipelineState::new(blocks.len(), WearConfig::default());
            let bounded: Vec<OpSpec> = ops.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);

            let anchor_cfg = AnchorConfig::default();
            let mut anchors: Vec<AnchorEntry> = Vec::new();
            for (i, &seed) in seeds.iter().take(10).enumerate() {
                let (kind, block_raw, start_raw, len_raw) = seed;
                let bi = (block_raw as usize) % doc.len();
                let text = doc[bi].as_str();
                let mut bounds: Vec<usize> = text.char_indices().map(|(idx, _)| idx).collect();
                bounds.push(text.len());
                let start_slot = (start_raw as usize) % bounds.len();
                let start = bounds[start_slot];
                let end_slot = (start_slot + 1 + ((len_raw as usize) % 6)).min(bounds.len() - 1);
                let end = bounds[end_slot];
                let Some(mut anchor) = create_anchor(
                    &doc_refs,
                    BlockId(bi as u32),
                    start,
                    end,
                    &anchor_cfg,
                ) else {
                    continue;
                };
                if kind % 3 == 2 {
                    anchor.quote =
                        String::from("\u{2603}__missing_provenance_quote__\u{2604}");
                    anchor.prefix = String::new();
                    anchor.suffix = String::new();
                    anchor.block_hash = 0;
                    anchor.hint_byte_range = (0, anchor.quote.len() as u32);
                }
                anchors.push(AnchorEntry {
                    id: AnchorId(i as u32),
                    anchor,
                });
            }

            let layout = state.layout_with_anchors(&blocks, &doc_refs, &anchors, &cfg);
            let folded: usize = layout
                .fold_summaries()
                .iter()
                .map(|s| s.folded_anchor_count as usize)
                .sum();
            assert_eq!(
                folded + layout.highlights().len() + layout.orphaned_anchors().len(),
                anchors.len(),
                "anchor partition must conserve every input anchor"
            );
            for orphan in layout.orphaned_anchors() {
                let entry = anchors
                    .iter()
                    .find(|a| a.id == orphan.id)
                    .expect("orphan id came from input");
                assert_eq!(
                    orphan.quote, entry.anchor.quote,
                    "orphaned anchor must preserve original quote"
                );
            }
            for highlight in layout.highlights() {
                let idx = highlight.block.0 as usize;
                assert!(idx < blocks.len());
                assert!(
                    active_fold_for_block(&layout, idx).is_none(),
                    "highlight must never target a block inside an active fold"
                );
                let exp_y = layout.gloss_layout().expanded_blocks()[idx].y0;
                assert_eq!(
                    highlight.block_y0,
                    layout.fold_layout().expanded_to_screen(exp_y)
                );
                assert_eq!(highlight.block_height, blocks[idx].height);
                assert_eq!(
                    layout.highlights_for_block(highlight.block).count(),
                    layout
                        .highlights()
                        .iter()
                        .filter(|h| h.block == highlight.block)
                        .count()
                );
            }
        });
}

#[test]
fn bolero_stage2_legible_floor_under_composition() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<FullOpSpec>, (u16, u16, u64, u16, u64))>()
        .for_each(|(heights, specs, wear_raw)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 240) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let wear_cfg = WearConfig {
                min_opacity_bps: Bps(wear_raw.0),
                modulation_strength_bps: Bps(wear_raw.1),
                dwell_saturation_ms: Millis(wear_raw.2 % 10_000),
                edit_weight_bps: Bps(wear_raw.3),
                fade_duration: Millis(wear_raw.4 % 240),
            };
            let cfg = PipelineConfig {
                wear: wear_cfg,
                ..PipelineConfig::default()
            };
            let mut state = PipelineState::new(blocks.len(), wear_cfg);
            let bounded: Vec<FullOpSpec> = specs.iter().take(8).copied().collect();
            apply_full_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);
            assert_eq!(layout.block_styles().len(), blocks.len());
            for (k, style) in layout.block_styles().iter().enumerate() {
                assert_eq!(style.block_index, k);
                assert!(
                    style.opacity_bps.0 >= HARD_MIN_OPACITY_BPS,
                    "opacity floor violated at block {k}: {:?}",
                    style.opacity_bps
                );
                assert!(
                    style.opacity_bps.0 <= 10_000,
                    "opacity ceiling violated at block {k}: {:?}",
                    style.opacity_bps
                );
                assert_eq!(layout.block_style(k), Some(*style));
            }
        });
}

#[test]
fn bolero_stage2_scrollbar_marks_bounded_in_screen_space() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<FullOpSpec>, (u16, u16))>()
        .for_each(|(heights, specs, track_raw)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 240) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let track_height = SubPx::from_px((track_raw.0 % 400) as i32);
            let min_mark = SubPx::from_px((track_raw.1 % 16) as i32);
            let cfg = PipelineConfig {
                scrollbar_track_height: track_height,
                scrollbar_min_mark_height: min_mark,
                ..PipelineConfig::default()
            };
            let mut state = PipelineState::new(blocks.len(), WearConfig::default());
            let bounded: Vec<FullOpSpec> = specs.iter().take(8).copied().collect();
            apply_full_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);
            if track_height.0 <= 0 {
                assert!(layout.scrollbar_marks().is_empty());
            }
            for mark in layout.scrollbar_marks() {
                assert!(mark.block_index < blocks.len());
                assert!(mark.y0.0 >= 0, "scrollbar mark y0 must be non-negative");
                assert!(mark.height.0 >= 0, "scrollbar mark height must be non-negative");
                assert!(
                    mark.y0.0.saturating_add(mark.height.0) <= track_height.0,
                    "scrollbar mark exceeds track bounds: {:?} vs {:?}",
                    mark,
                    track_height
                );
            }
        });
}

#[test]
fn bolero_stage2_fold_to_high_interest_preserves_targets() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<WearOpSpec>, FoldOpSpec, (u16, u8))>()
        .for_each(|(heights, wear_specs, pre_fold, fold_raw)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 200) + 30).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let cfg = instant_cfg();
            let mut state = PipelineState::new(blocks.len(), cfg.wear);
            let _ = state.commit(
                &blocks,
                &cfg,
                PipelineOp::Fold(fold_op_from_spec(*pre_fold, blocks.len())),
                None,
            );
            for &w in wear_specs.iter().take(8) {
                let _ = state.commit(
                    &blocks,
                    &cfg,
                    PipelineOp::Wear(wear_op_from_spec(w, blocks.len())),
                    None,
                );
            }
            let threshold = Bps(fold_raw.0 % 12_001);
            let margin_blocks = (fold_raw.1 as usize) % 4;
            let mut manual_targets = Vec::new();
            for k in 0..blocks.len() {
                let saliency = state
                    .wear_state()
                    .saliency_bps(k)
                    .expect("wear block exists")
                    .0;
                let read = compute_read_wear_bps(
                    state.wear_state().read_ms(k).expect("wear block exists"),
                    cfg.wear.dwell_saturation_ms,
                )
                .0;
                let edit = compute_edit_wear_bps(
                    state
                        .wear_state()
                        .edit_count(k)
                        .expect("wear block exists"),
                    cfg.wear.edit_weight_bps,
                )
                .0;
                if saliency.max(read).max(edit) >= threshold.0 {
                    manual_targets.push(k);
                }
            }
            assert_eq!(
                manual_targets,
                state.wear_state().high_interest_targets(threshold)
            );

            let res = state.commit(
                &blocks,
                &cfg,
                PipelineOp::FoldToHighInterest {
                    threshold_bps: threshold,
                    margin_blocks,
                },
                None,
            );
            assert_eq!(res.gloss_result, None);
            let layout = state.layout(&blocks, &cfg);
            for k in manual_targets {
                assert!(
                    block_in_focus(&layout, k),
                    "high-interest block {k} was folded away (threshold {:?})",
                    threshold
                );
            }
        });
}

#[test]
fn bolero_stage2_step_three_way_non_short_circuit_converges() {
    bolero::check!()
        .with_type::<(Vec<u16>, (u16, u64, u64))>()
        .for_each(|(heights, raw)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(8).map(|&h| (h % 180) + 40).collect();
            let blocks = blocks_from_heights_px(&h_px);
            let saliency = Bps(raw.0 % 9_000);
            let wear_cfg = WearConfig {
                fade_duration: Millis((raw.1 % 240) + 1),
                ..WearConfig::default()
            };
            let cfg = PipelineConfig {
                gloss: GlossConfig {
                    anim_duration: Millis(220),
                    ..GlossConfig::default()
                },
                fold: FoldConfig {
                    anim_duration: Millis(220),
                    ..FoldConfig::default()
                },
                wear: wear_cfg,
                ..PipelineConfig::default()
            };
            let mut state = PipelineState::new(blocks.len(), wear_cfg);
            let _ = state.commit(
                &blocks,
                &cfg,
                PipelineOp::Wear(WearOp::SetSaliency {
                    block_index: 0,
                    saliency_bps: saliency,
                }),
                None,
            );
            let fold_start = if blocks.len() > 1 { 1 } else { 0 };
            let fold_end = blocks.len() - 1;
            let res = state.commit(
                &blocks,
                &cfg,
                PipelineOp::Batch {
                    gloss: Some(GlossOp::Open {
                        id: GlossId(1),
                        anchor_block: 0,
                        parent: None,
                        stage: GradientStage::Excerpt,
                        content_height: SubPx::from_px(60),
                        preference: PlacementPreference::ForceInterline,
                    }),
                    fold: Some(FoldOp::CollapseRange {
                        start: fold_start,
                        end: fold_end,
                        target_bps: BPS_ONE,
                    }),
                    wear: Some(WearOp::SetModulationStrength(Bps(10_000))),
                },
                None,
            );
            assert!(res.animating, "all three animations must be active");
            assert!(
                state
                    .gloss_state()
                    .entries()
                    .iter()
                    .any(|e| e.is_animating())
            );
            assert!(
                state
                    .fold_state()
                    .folds()
                    .iter()
                    .any(|f| f.is_animating())
            );
            assert_ne!(
                state.wear_state().current_opacity_bps(0),
                state.wear_state().target_opacity_bps(0)
            );

            let dt_ms = (raw.2 % 120) + 1;
            let active = state.step(Millis(dt_ms));
            assert!(active);
            assert!(state.gloss_state().entries()[0].current_bps.0 > 0);
            assert!(state.fold_state().folds()[0].current_bps.0 > 0);
            assert_ne!(
                state.wear_state().current_opacity_bps(0),
                Some(Bps(10_000))
            );

            let mut steps = 0u32;
            while state.step(Millis(dt_ms)) {
                steps += 1;
                assert!(steps < 512, "three-way animation must converge in bounded steps");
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
            for k in 0..blocks.len() {
                assert_eq!(
                    state.wear_state().current_opacity_bps(k),
                    state.wear_state().target_opacity_bps(k)
                );
            }
            assert!(
                !state.step(Millis(dt_ms)),
                "settled three-way pipeline must return false from step"
            );
        });
}

// ---------------------------------------------------------------------------
// Stage 2 Targeted Edge Unit Tests
// ---------------------------------------------------------------------------

#[test]
fn edge_stage2_gptsm_legible_floor_and_zero_coordinate_shift() {
    let heights = [90u16, 120, 80, 110, 95, 100];
    let blocks = blocks_from_heights_px(&heights);
    let wear_cfg = WearConfig {
        min_opacity_bps: Bps(1_000),
        modulation_strength_bps: Bps(10_000),
        fade_duration: Millis(0),
        ..WearConfig::default()
    };
    let cfg = PipelineConfig {
        gloss: GlossConfig {
            anim_duration: Millis(0),
            ..GlossConfig::default()
        },
        fold: FoldConfig {
            anim_duration: Millis(0),
            ..FoldConfig::default()
        },
        wear: wear_cfg,
        scrollbar_track_height: SubPx::from_px(240),
        scrollbar_min_mark_height: SubPx::from_px(4),
        ..PipelineConfig::default()
    };

    let mut state = PipelineState::new(blocks.len(), wear_cfg);
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Batch {
            gloss: Some(GlossOp::Open {
                id: GlossId(9),
                anchor_block: 1,
                parent: None,
                stage: GradientStage::Preview,
                content_height: SubPx::from_px(40),
                preference: PlacementPreference::ForceInterline,
            }),
            fold: Some(FoldOp::CollapseRange {
                start: 4,
                end: 4,
                target_bps: BPS_ONE,
            }),
            wear: None,
        },
        None,
    );
    let geometry_before = state.layout(&blocks, &cfg);
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetSaliency {
            block_index: 0,
            saliency_bps: Bps(10_000),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetSaliency {
            block_index: 1,
            saliency_bps: Bps(0),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::RecordDwell {
            block_index: 2,
            dt: Millis(15_000),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::RecordEdit {
            block_index: 3,
            count: 2,
        }),
        None,
    );
    let _ = state.step(Millis(0));
    let layout = state.layout(&blocks, &cfg);

    // Effective floor clamps 1_000 bps up to the hard 25% legibility floor.
    let style0 = layout.block_style(0).expect("style 0");
    let style1 = layout.block_style(1).expect("style 1");
    assert_eq!(style0.opacity_bps, Bps(10_000));
    assert_eq!(style1.opacity_bps, Bps(HARD_MIN_OPACITY_BPS));
    for (k, style) in layout.block_styles().iter().enumerate() {
        assert_eq!(style.block_index, k);
        assert!(style.opacity_bps.0 >= HARD_MIN_OPACITY_BPS);
        assert!(style.opacity_bps.0 <= 10_000);
    }
    assert_eq!(layout.block_style(2).unwrap().read_wear_bps, Bps(5_000));
    assert_eq!(layout.block_style(3).unwrap().edit_wear_bps, Bps(5_000));

    // Focus reveal restores block 1 to full contrast without moving geometry.
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetFocus {
            block_index: Some(1),
        }),
        None,
    );
    let layout_focused = state.layout(&blocks, &cfg);
    assert_eq!(
        layout_focused.block_style(1).unwrap().opacity_bps,
        Bps(10_000)
    );
    assert!(layout_focused.block_style(1).unwrap().is_revealed);

    // Wear/focus state must never perturb composed geometry bit-for-bit.
    let base_end = blocks
        .last()
        .map(|b| b.y0.0.0 + b.height.0)
        .unwrap_or(0);
    for raw in (0..=base_end).step_by(4096) {
        let y = BaseY(SubPx(raw));
        assert_eq!(
            layout_focused.base_to_screen(y),
            geometry_before.base_to_screen(y)
        );
        assert_eq!(
            layout_focused.screen_to_base(ScreenY(SubPx(raw))),
            geometry_before.screen_to_base(ScreenY(SubPx(raw)))
        );
    }
    assert_eq!(layout_focused.absorbed_spans(), geometry_before.absorbed_spans());
    assert_eq!(layout_focused.placements(), geometry_before.placements());
    let res = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetModulationStrength(Bps(0))),
        Some(blocks[2].id),
    );
    assert_eq!(res.scroll_delta, SubPx(0));
    let quiet_again = state.layout(&blocks, &cfg);
    assert!(quiet_again
        .block_styles()
        .iter()
        .all(|s| s.opacity_bps == Bps(10_000)));
}

#[test]
fn edge_stage2_fold_to_high_interest_constructs_targets_and_preserves_focus() {
    let heights = [60u16; 12];
    let blocks = blocks_from_heights_px(&heights);
    let cfg = instant_cfg();
    let mut state = PipelineState::new(blocks.len(), cfg.wear);
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetSaliency {
            block_index: 0,
            saliency_bps: Bps(9_000),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetSaliency {
            block_index: 6,
            saliency_bps: Bps(8_000),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::RecordDwell {
            block_index: 2,
            dt: Millis(30_000),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::RecordEdit {
            block_index: 9,
            count: 2,
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Fold(FoldOp::CollapseRange {
            start: 0,
            end: 1,
            target_bps: BPS_ONE,
        }),
        None,
    );
    let threshold = Bps(4_000);
    assert_eq!(
        state.wear_state().high_interest_targets(threshold),
        vec![0, 2, 6, 9]
    );
    let before_y = state.layout(&blocks, &cfg).base_to_screen(blocks[6].y0);
    let res = state.commit(
        &blocks,
        &cfg,
        PipelineOp::FoldToHighInterest {
            threshold_bps: threshold,
            margin_blocks: 0,
        },
        Some(blocks[6].id),
    );
    let layout = state.layout(&blocks, &cfg);
    let after_y = layout.base_to_screen(blocks[6].y0);
    assert_eq!(before_y.0.0 + res.scroll_delta.0, after_y.0.0);
    for k in [0usize, 2, 6, 9] {
        assert!(block_in_focus(&layout, k), "target block {k} must stay Focus");
    }
    for k in [1usize, 3, 4, 5, 7, 8, 10, 11] {
        assert!(
            active_fold_for_block(&layout, k).is_some(),
            "non-target block {k} must be folded"
        );
        assert!(layout.screen_to_base(layout.base_to_screen(blocks[k].y0)) != PipelineHit::BlockBody {
            block_index: k,
            base_y: blocks[k].y0,
        });
    }
    assert!(!layout.fold_summaries().is_empty());
}

#[test]
fn edge_stage2_scrollbar_marks_align_to_folded_screen_geometry() {
    let heights = [80u16; 8];
    let blocks = blocks_from_heights_px(&heights);
    let track_height = SubPx::from_px(200);
    let cfg = PipelineConfig {
        scrollbar_track_height: track_height,
        scrollbar_min_mark_height: SubPx::from_px(4),
        ..instant_cfg()
    };
    let mut state = PipelineState::new(blocks.len(), cfg.wear);
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::RecordDwell {
            block_index: 1,
            dt: Millis(20_000),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::RecordDwell {
            block_index: 4,
            dt: Millis(15_000),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::RecordEdit {
            block_index: 7,
            count: 1,
        }),
        None,
    );
    let unfolded = state.layout(&blocks, &cfg);
    let unfolded_marks = unfolded.scrollbar_marks().to_vec();

    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Fold(FoldOp::CollapseRange {
            start: 3,
            end: 5,
            target_bps: BPS_ONE,
        }),
        None,
    );
    let folded = state.layout(&blocks, &cfg);
    let folded_marks = folded.scrollbar_marks();
    assert_eq!(
        folded_marks
            .iter()
            .map(|m| m.block_index)
            .collect::<Vec<_>>(),
        vec![1, 4, 7]
    );
    for mark in folded_marks {
        assert!(mark.y0.0 >= 0);
        assert!(mark.height.0 >= 0);
        assert!(mark.y0.0 + mark.height.0 <= track_height.0);
    }
    // The folded block mark must be strictly above the post-fold block mark.
    let mark1 = folded_marks.iter().find(|m| m.block_index == 1).unwrap();
    let mark4 = folded_marks.iter().find(|m| m.block_index == 4).unwrap();
    let mark7 = folded_marks.iter().find(|m| m.block_index == 7).unwrap();
    assert!(mark1.y0 < mark4.y0);
    assert!(mark4.y0 < mark7.y0);
    assert_ne!(
        unfolded_marks.iter().find(|m| m.block_index == 7).unwrap().y0,
        mark7.y0,
        "scrollbar projection must follow folded ScreenY geometry"
    );

    // Projection uses exact folded screen spans: block 7 moves from 560px to 418px total.
    let total_folded = folded.total_screen_h();
    assert_eq!(total_folded, SubPx::from_px(240 + 18 + 160));
    assert!(folded_marks
        .iter()
        .all(|m| m.read_wear_bps.0 > 0 || m.edit_wear_bps.0 > 0));

    // Track height 0 disables emission.
    let disabled_cfg = PipelineConfig {
        scrollbar_track_height: SubPx(0),
        ..cfg
    };
    assert!(state.layout(&blocks, &disabled_cfg).scrollbar_marks().is_empty());
}

#[test]
fn edge_stage2_anchor_projection_edits_folds_and_orphans() {
    let texts = [
        "Alpha sampling temperature theta controls softmax logits in section one.",
        "Beta learning rate decay alpha multiplies each gradient update across training.",
        "Gamma aperture threshold theta routes sparse attention fields inside section two.",
        "Delta display weight lambda weights each term in the softmax equation.",
        "Epsilon fold compression collapses intervening context without shifting indices.",
        "Zeta scroll anchoring keeps the gaze line stationary across fold changes.",
        "Eta patina accumulates reading dwell and edit wear on a virtual clock.",
        "Theta margin cards stack deterministically in screen space after folding.",
    ];
    let heights = [80u16; 8];
    let blocks = blocks_from_heights_px(&heights);
    let doc_refs: Vec<&str> = texts.to_vec();
    let cfg = instant_cfg();
    let anchor_cfg = AnchorConfig::default();

    let anchors = vec![
        find_anchor_entry(0, &doc_refs, 0, "softmax logits", &anchor_cfg),
        find_anchor_entry(1, &doc_refs, 2, "sparse attention fields", &anchor_cfg),
        find_anchor_entry(2, &doc_refs, 5, "stationary across fold", &anchor_cfg),
        find_anchor_entry(3, &doc_refs, 3, "display weight lambda", &anchor_cfg),
    ];
    let mut state = PipelineState::new(blocks.len(), cfg.wear);
    let base_layout = state.layout_with_anchors(&blocks, &doc_refs, &anchors, &cfg);
    assert_eq!(base_layout.highlights().len(), 4);
    assert!(base_layout.orphaned_anchors().is_empty());
    assert!(base_layout
        .fold_summaries()
        .iter()
        .all(|s| s.folded_anchor_count == 0));
    let h0 = base_layout
        .highlights_for_block(BlockId(0))
        .next()
        .expect("block 0 highlight");
    assert_eq!(h0.id, AnchorId(0));
    assert_eq!(h0.tier, ResolutionTier::ExactFastPath);
    assert_eq!(h0.confidence, Bps(10_000));
    assert!(!h0.ambiguous);
    assert_eq!(h0.block_height, blocks[0].height);
    let base_h2_y = base_layout
        .highlights()
        .iter()
        .find(|h| h.id == AnchorId(1))
        .unwrap()
        .block_y0;

    // Opening an interline gloss shifts the ScreenY highlight for block 2 live.
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(1),
            anchor_block: 1,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx::from_px(40),
            preference: PlacementPreference::ForceInterline,
        }),
        None,
    );
    let gloss_layout = state.layout_with_anchors(&blocks, &doc_refs, &anchors, &cfg);
    let shifted_h1 = gloss_layout
        .highlights()
        .iter()
        .find(|h| h.id == AnchorId(1))
        .unwrap();
    assert_eq!(
        shifted_h1.block_y0.0.0,
        base_h2_y.0.0 + SubPx::from_px(48).0
    );

    // Folding blocks 2..=3 suppresses anchors 1 and 3 into the spine count.
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Fold(FoldOp::CollapseRange {
            start: 2,
            end: 3,
            target_bps: BPS_ONE,
        }),
        None,
    );
    let folded_layout = state.layout_with_anchors(&blocks, &doc_refs, &anchors, &cfg);
    assert_eq!(folded_layout.highlights().len(), 2);
    assert!(folded_layout.orphaned_anchors().is_empty());
    let folded_summary = folded_layout.fold_summaries()[0];
    assert_eq!(folded_summary.folded_anchor_count, 2);
    assert_eq!(
        folded_layout.folded_anchor_count(folded_summary.fold_id),
        2
    );
    for h in folded_layout.highlights() {
        assert!(active_fold_for_block(&folded_layout, h.block.0 as usize).is_none());
    }
    assert_eq!(
        folded_layout.highlights_for_block(BlockId(0)).count(),
        1
    );

    // Live edit: whitespace reflow keeps anchor 0 via NormalizedMatch.
    let edited_texts = [
        "Alpha sampling temperature theta controls softmax  logits in section one.",
        texts[1],
        texts[2],
        texts[3],
        texts[4],
        "Zeta scroll anchoring paragraph rewritten after revision.",
        "Eta patina accumulats reading dwell and edit wear on a virtual clock.",
        texts[7],
    ];
    let edited_refs: Vec<&str> = edited_texts.to_vec();
    let edited_layout = state.layout_with_anchors(&blocks, &edited_refs, &anchors, &cfg);
    let surviving0 = edited_layout
        .highlights()
        .iter()
        .find(|h| h.id == AnchorId(0))
        .expect("anchor 0 survives whitespace reflow");
    assert_eq!(surviving0.block, BlockId(0));
    assert_eq!(surviving0.tier, ResolutionTier::NormalizedMatch);
    assert!(surviving0.confidence.0 >= anchor_cfg.min_confidence_bps.0);
    assert!(matches!(
        &edited_refs[0][surviving0.byte_start as usize..surviving0.byte_end as usize],
        "softmax  logits"
    ));

    // Anchor 2's sentence is deleted -> surfaces as orphan preserving original quote.
    let orphan = edited_layout
        .orphaned_anchors()
        .iter()
        .find(|o| o.id == AnchorId(2))
        .expect("deleted anchor becomes orphan");
    assert_eq!(orphan.quote, anchors[2].anchor.quote);
    let folded_total: usize = edited_layout
        .fold_summaries()
        .iter()
        .map(|s| s.folded_anchor_count as usize)
        .sum();
    assert_eq!(
        folded_total + edited_layout.highlights().len() + edited_layout.orphaned_anchors().len(),
        anchors.len()
    );

    // Typo edit resolves through FuzzyContextMatch with a confidence badge.
    let typo_anchor = find_anchor_entry(
        4,
        &doc_refs,
        6,
        "accumulates reading dwell",
        &anchor_cfg,
    );
    let typo_anchors = vec![typo_anchor.clone()];
    let typo_layout =
        state.layout_with_anchors(&blocks, &edited_refs, &typo_anchors, &cfg);
    let fuzzy = typo_layout
        .highlights()
        .iter()
        .find(|h| h.id == AnchorId(4))
        .expect("typo anchor survives via fuzzy match");
    assert_eq!(fuzzy.block, BlockId(6));
    assert_eq!(fuzzy.tier, ResolutionTier::FuzzyContextMatch);
    assert!(fuzzy.confidence.0 >= anchor_cfg.min_confidence_bps.0);
    assert!(fuzzy.confidence.0 <= 7_499);
}

#[test]
fn edge_stage2_unfolded_projection_fast_path_matches_materialized_layout() {
    let cfg = instant_cfg();
    let mut blocks = blocks_from_heights_px(&[90, 120, 80, 110]);
    for block in &mut blocks {
        block.y0 = BaseY(block.y0.0.saturating_add(SubPx::from_px(37)));
    }
    let state = PipelineState::new(blocks.len(), cfg.wear);
    let layout = state.layout(&blocks, &cfg);
    let total = blocks
        .last()
        .map(|b| b.y0.0.0.saturating_add(b.height.0))
        .unwrap_or(0);
    for raw in [-100i64, 0, 1, total / 2, total - 1, total, total + 256] {
        let y = BaseY(SubPx(raw));
        assert_eq!(
            state.project_base_to_screen(&blocks, &cfg, y),
            layout.base_to_screen(y),
            "lean unfolded projection must match materialized layout at {raw}"
        );
    }
    let empty: [BaseBlockSpan; 0] = [];
    let empty_state = PipelineState::new(0, cfg.wear);
    let empty_layout = empty_state.layout(&empty, &cfg);
    for raw in [-16i64, 0, 512] {
        let y = BaseY(SubPx(raw));
        assert_eq!(
            empty_state.project_base_to_screen(&empty, &cfg, y),
            empty_layout.base_to_screen(y)
        );
    }
}

#[test]
fn edge_stage2_folded_anchor_counts_coexist_with_gloss_counts() {
    let heights = [100u16; 6];
    let blocks = blocks_from_heights_px(&heights);
    let texts = [
        "Block zero has alpha tokens.",
        "Block one has beta tokens.",
        "Block two has gamma tokens.",
        "Block three has delta tokens.",
        "Block four has epsilon tokens.",
        "Block five has zeta tokens.",
    ];
    let doc_refs: Vec<&str> = texts.to_vec();
    let cfg = instant_cfg();
    let anchor_cfg = AnchorConfig::default();
    let anchors = vec![
        find_anchor_entry(10, &doc_refs, 2, "gamma tokens", &anchor_cfg),
        find_anchor_entry(11, &doc_refs, 3, "delta tokens", &anchor_cfg),
        find_anchor_entry(12, &doc_refs, 4, "epsilon tokens", &anchor_cfg),
        find_anchor_entry(13, &doc_refs, 5, "zeta tokens", &anchor_cfg),
    ];
    let mut state = PipelineState::new(blocks.len(), cfg.wear);
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Gloss(GlossOp::Open {
            id: GlossId(1),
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
        PipelineOp::Fold(FoldOp::CollapseRange {
            start: 2,
            end: 4,
            target_bps: BPS_ONE,
        }),
        None,
    );
    let layout = state.layout_with_anchors(&blocks, &doc_refs, &anchors, &cfg);
    assert_eq!(layout.fold_summaries().len(), 1);
    let summary = layout.fold_summaries()[0];
    assert_eq!(summary.folded_gloss_count, 1);
    assert_eq!(summary.folded_anchor_count, 3);
    assert_eq!(layout.highlights().len(), 1);
    assert_eq!(layout.highlights()[0].id, AnchorId(13));
    assert_eq!(layout.orphaned_anchors().len(), 0);
    let _ = summary;
}
