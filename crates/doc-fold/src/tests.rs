use alloc::vec;
use alloc::vec::Vec;
use core_units::{BPS_ONE, BPS_ZERO, BlockId, Bps, ExpandedY, MAX_SUBPX, Millis, SUBPX_PER_PX, ScreenY, SubPx};

use crate::layout::compute_fold_metrics;
use crate::ops::FoldState;
use crate::types::{
    BlockSpan, FoldConfig, FoldDirection, FoldEdge, FoldOp, HitResult, SegmentKind,
};

fn build_blocks_from_heights(heights_px: &[u16], gap_px: u16) -> Vec<BlockSpan> {
    let mut blocks = Vec::with_capacity(heights_px.len());
    let mut y = 0i64;
    for (i, &h_px) in heights_px.iter().enumerate() {
        let h = (h_px as i64) * SUBPX_PER_PX;
        blocks.push(BlockSpan::new(
            BlockId(i as u32),
            ExpandedY(SubPx(y)),
            SubPx(h),
        ));
        y = y.saturating_add(h).saturating_add((gap_px as i64) * SUBPX_PER_PX);
    }
    blocks
}

fn build_blocks_from_raw(heights: &[i64]) -> Vec<BlockSpan> {
    let mut blocks = Vec::with_capacity(heights.len());
    let mut y = 0i64;
    for (i, &h_raw) in heights.iter().enumerate() {
        let h = h_raw.clamp(0, 100_000 * SUBPX_PER_PX);
        blocks.push(BlockSpan::new(
            BlockId(i as u32),
            ExpandedY(SubPx(y)),
            SubPx(h),
        ));
        y = y.saturating_add(h);
    }
    blocks
}

fn apply_seq(state: &mut FoldState, blocks: &[BlockSpan], cfg: &FoldConfig, ops: &[(u8, u8, u8, u16)]) {
    if blocks.is_empty() {
        return;
    }
    let n = blocks.len();
    for &(kind, a, b, bps_raw) in ops {
        let bps = Bps(bps_raw.min(BPS_ONE.0));
        let op = match kind % 5 {
            0 => {
                let s = (a as usize) % n;
                let e = (b as usize) % n;
                FoldOp::CollapseRange {
                    start: s.min(e),
                    end: s.max(e),
                    target_bps: bps,
                }
            }
            1 => {
                if let Some(f) = state.folds().get((a as usize) % state.folds().len().max(1)) {
                    FoldOp::Unfold(f.id)
                } else {
                    continue;
                }
            }
            2 => {
                let t0 = (a as usize) % n;
                let t1 = (b as usize) % n;
                let dir = match bps_raw % 3 {
                    0 => FoldDirection::All,
                    1 => FoldDirection::Above(t0),
                    _ => FoldDirection::Below(t0),
                };
                FoldOp::AggregateTargets {
                    targets: vec![t0, t1],
                    context_margin: (bps_raw as usize) % 3,
                    direction: dir,
                    intensity_bps: bps,
                }
            }
            3 => {
                if let Some(f) = state.folds().get((a as usize) % state.folds().len().max(1)) {
                    let edge = if b & 1 == 0 {
                        FoldEdge::Start
                    } else {
                        FoldEdge::End
                    };
                    let delta = ((bps_raw as isize) % 5) - 2;
                    FoldOp::AdjustBoundary {
                        fold_id: f.id,
                        edge,
                        delta_blocks: delta,
                    }
                } else {
                    continue;
                }
            }
            _ => FoldOp::UnfoldAllAndFocus((a as usize) % n),
        };
        let _ = state.commit(blocks, cfg, op, None);
        if bps_raw & 1 == 0 {
            let _ = state.step(Millis(500));
        } else {
            let _ = state.step(Millis(60));
        }
    }
}

fn assert_canonical_folds(state: &FoldState, block_count: usize) {
    let folds = state.folds();
    for (i, f) in folds.iter().enumerate() {
        assert!(f.start_block <= f.end_block, "fold start > end");
        assert!(f.end_block < block_count, "fold end out of bounds");
        assert!(f.current_bps.0 <= BPS_ONE.0);
        assert!(f.target_bps.0 <= BPS_ONE.0);
        if i + 1 < folds.len() {
            assert!(
                f.end_block < folds[i + 1].start_block,
                "folds must be strictly sorted and non-overlapping"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 9 Required bolero::check! Property Tests (SPEC.md §4)
// ---------------------------------------------------------------------------

#[test]
fn bolero_partition_coverage() {
    bolero::check!()
        .with_type::<(Vec<u16>, u16, Vec<(u8, u8, u8, u16)>)>()
        .for_each(|(heights, gap, ops)| {
            if heights.is_empty() {
                return;
            }
            let h_bounded: Vec<u16> = heights.iter().take(24).map(|&h| h % 2000).collect();
            let blocks = build_blocks_from_heights(&h_bounded, gap % 32);
            let ops_bounded: Vec<_> = ops.iter().take(8).copied().collect();
            let cfg = FoldConfig::default();
            let mut state = FoldState::new();
            apply_seq(&mut state, &blocks, &cfg, &ops_bounded);
            assert_canonical_folds(&state, blocks.len());

            let layout = state.layout(&blocks, &cfg);
            let segs = layout.segments();
            assert!(!segs.is_empty(), "non-empty blocks must emit segments");

            let expected_start = blocks[0].y0;
            let expected_end = blocks[blocks.len() - 1].y1();
            assert_eq!(segs[0].doc_y0, expected_start);

            let mut screen_cursor = ScreenY(SubPx(0));
            let mut doc_cursor = expected_start;
            for seg in segs {
                assert_eq!(seg.doc_y0, doc_cursor, "contiguous doc coverage");
                assert!(seg.doc_y1.0 >= seg.doc_y0.0, "non-negative doc span");
                assert_eq!(seg.screen_y0, screen_cursor, "contiguous screen coverage");
                assert!(seg.screen_h.0 >= 0, "non-negative screen height");
                doc_cursor = seg.doc_y1;
                screen_cursor = ScreenY(screen_cursor.0.saturating_add(seg.screen_h));
            }
            assert_eq!(doc_cursor, expected_end);
            assert_eq!(screen_cursor.0, layout.total_screen_h());
            assert_eq!(expected_end.0.saturating_sub(expected_start.0), layout.total_expanded_h());
        });
}

#[test]
fn bolero_global_monotonicity() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<(u8, u8, u8, u16)>, i64, i64)>()
        .for_each(|(heights, ops, raw_a, raw_b)| {
            if heights.is_empty() {
                return;
            }
            let h_bounded: Vec<u16> = heights.iter().take(16).map(|&h| (h % 1200).max(1)).collect();
            let blocks = build_blocks_from_heights(&h_bounded, 0);
            let ops_bounded: Vec<_> = ops.iter().take(6).copied().collect();
            let cfg = FoldConfig::default();
            let mut state = FoldState::new();
            apply_seq(&mut state, &blocks, &cfg, &ops_bounded);
            let layout = state.layout(&blocks, &cfg);
            let total = layout.total_expanded_h().0;
            let a = raw_a.rem_euclid(total + 1);
            let b = raw_b.rem_euclid(total + 1);
            let (y1, y2) = (ExpandedY(SubPx(a.min(b))), ExpandedY(SubPx(a.max(b))));
            assert!(
                layout.expanded_to_screen(y1) <= layout.expanded_to_screen(y2),
                "expanded_to_screen must be monotonically non-decreasing"
            );
        });
}

#[test]
fn bolero_exact_focus_bijection() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<(u8, u8, u8, u16)>, u64)>()
        .for_each(|(heights, ops, probe)| {
            if heights.is_empty() {
                return;
            }
            let h_bounded: Vec<u16> = heights.iter().take(16).map(|&h| (h % 900).max(1)).collect();
            let blocks = build_blocks_from_heights(&h_bounded, 0);
            let ops_bounded: Vec<_> = ops.iter().take(6).copied().collect();
            let cfg = FoldConfig::default();
            let mut state = FoldState::new();
            apply_seq(&mut state, &blocks, &cfg, &ops_bounded);
            let layout = state.layout(&blocks, &cfg);

            for seg in layout.segments() {
                if let SegmentKind::Focus { .. } = seg.kind {
                    let span = seg.doc_y1.0.saturating_sub(seg.doc_y0.0).0;
                    if span <= 0 {
                        continue;
                    }
                    // Test start, interior probe, and last interior subpixel.
                    let offsets = [0, (probe % (span as u64)) as i64, span - 1];
                    for off in offsets {
                        let y = ExpandedY(SubPx(seg.doc_y0.0.0 + off));
                        let sy = layout.expanded_to_screen(y);
                        match layout.screen_to_expanded(sy) {
                            HitResult::Focus { doc_y, .. } => {
                                assert_eq!(doc_y, y, "focus roundtrip must be exact");
                            }
                            other => panic!("expected Focus hit for {y:?} -> {sy:?}, got {other:?}"),
                        }
                    }
                }
            }
        });
}

#[test]
fn bolero_bounded_fold_projection() {
    bolero::check!()
        .with_type::<(Vec<u16>, u8, u8, u16, u64)>()
        .for_each(|(heights, a, b, bps_raw, probe)| {
            if heights.is_empty() {
                return;
            }
            let h_bounded: Vec<u16> = heights.iter().take(20).map(|&h| h % 1500).collect();
            let blocks = build_blocks_from_heights(&h_bounded, 0);
            let n = blocks.len();
            let s = (*a as usize) % n;
            let e = (*b as usize) % n;
            let cfg = FoldConfig::default();
            let mut state = FoldState::new();
            let _ = state.commit(
                &blocks,
                &cfg,
                FoldOp::CollapseRange {
                    start: s.min(e),
                    end: s.max(e),
                    target_bps: Bps((*bps_raw).min(BPS_ONE.0)),
                },
                None,
            );
            let _ = state.step(Millis(500));
            let layout = state.layout(&blocks, &cfg);
            for seg in layout.segments() {
                if let SegmentKind::Fold {
                    id, total_pages, ..
                } = seg.kind
                {
                    if seg.screen_h.0 <= 0 {
                        continue;
                    }
                    let offsets = [0, (probe % (seg.screen_h.0 as u64)) as i64, seg.screen_h.0 - 1];
                    for off in offsets {
                        let sy = ScreenY(SubPx(seg.screen_y0.0.0 + off));
                        match layout.screen_to_expanded(sy) {
                            HitResult::Fold {
                                id: hit_id,
                                page_index,
                                total_pages: hit_total,
                                doc_y,
                            } => {
                                assert_eq!(hit_id, id);
                                assert_eq!(hit_total, total_pages);
                                assert!(page_index < total_pages);
                                assert!(doc_y >= seg.doc_y0 && doc_y <= seg.doc_y1);
                            }
                            other => panic!("expected Fold hit for {sy:?}, got {other:?}"),
                        }
                    }
                }
            }
        });
}

#[test]
fn bolero_distance_awareness_monotonicity() {
    bolero::check!()
        .with_type::<(i64, i64)>()
        .for_each(|&(raw_a, raw_b)| {
            let cap = 200_000 * SUBPX_PER_PX;
            let ha = SubPx(raw_a.rem_euclid(cap + 1));
            let hb = SubPx(raw_b.rem_euclid(cap + 1));
            let (small, large) = if ha <= hb { (ha, hb) } else { (hb, ha) };
            let cfg = FoldConfig::default();
            let ma = compute_fold_metrics(large, BPS_ONE, &cfg);
            let mb = compute_fold_metrics(small, BPS_ONE, &cfg);
            assert!(ma.total_pages >= mb.total_pages);
            assert!(ma.screen_h >= mb.screen_h);
        });
}

#[test]
fn bolero_non_expansion_guarantee() {
    bolero::check!()
        .with_type::<(i64, u16, u16, u16, u32, u16)>()
        .for_each(|&(raw_h, bps_raw, vp_px, min_h_px, max_pages, overflow_px)| {
            let raw = SubPx(raw_h.rem_euclid(500_000 * SUBPX_PER_PX + 1));
            let cfg = FoldConfig {
                viewport_height: SubPx::from_px((vp_px % 4000) as i32),
                min_fold_h: SubPx::from_px((min_h_px % 200) as i32),
                page_thickness: SubPx::from_px(3),
                max_visual_pages: max_pages % 64,
                overflow_cap_h: SubPx::from_px((overflow_px % 50) as i32),
                anim_duration: Millis(220),
            };
            let m = compute_fold_metrics(raw, Bps(bps_raw), &cfg);
            assert!(m.collapsed_h <= raw);
            assert!(m.screen_h <= raw);
            assert!(m.screen_h.0 >= 0);
        });
}

#[test]
fn bolero_preview_purity() {
    bolero::check!()
        .with_type::<(Vec<u16>, u8, u8, u16)>()
        .for_each(|(heights, a, b, bps_raw)| {
            if heights.is_empty() {
                return;
            }
            let h_bounded: Vec<u16> = heights.iter().take(12).map(|&h| h % 1200).collect();
            let blocks = build_blocks_from_heights(&h_bounded, 0);
            let n = blocks.len();
            let cfg = FoldConfig::default();
            let state = FoldState::new();
            let before = state.clone();
            let op = FoldOp::CollapseRange {
                start: ((*a as usize) % n).min((*b as usize) % n),
                end: ((*a as usize) % n).max((*b as usize) % n),
                target_bps: Bps((*bps_raw).min(BPS_ONE.0)),
            };
            let _ = state.preview(&blocks, &cfg, &op);
            assert_eq!(state, before, "preview must leave FoldState bit-for-bit identical");
        });
}

#[test]
fn bolero_animation_convergence() {
    bolero::check!()
        .with_type::<(u16, u16, u16)>()
        .for_each(|&(dur_ms, dt_ms, target_raw)| {
            let dur = Millis((dur_ms % 1000) as u64);
            let dt = Millis(((dt_ms % 120) + 1) as u64);
            let cfg = FoldConfig {
                anim_duration: dur,
                ..FoldConfig::default()
            };
            let blocks = build_blocks_from_heights(&[400, 400, 400, 400], 0);
            let mut state = FoldState::new();
            let target = Bps(target_raw.min(BPS_ONE.0));
            let _ = state.commit(
                &blocks,
                &cfg,
                FoldOp::CollapseRange {
                    start: 1,
                    end: 2,
                    target_bps: target,
                },
                None,
            );
            let max_steps = (dur.0 / dt.0) + 4;
            let mut still = true;
            for _ in 0..max_steps {
                still = state.step(dt);
                if !still {
                    break;
                }
            }
            assert!(!still, "animation must converge within bounded steps");
            assert!(!state.step(dt), "settled step must keep returning false");
            if target == BPS_ZERO {
                assert!(state.folds().is_empty(), "0 bps folds must be pruned");
            } else {
                assert_eq!(state.folds().len(), 1);
                assert_eq!(state.folds()[0].current_bps, target);
                assert_eq!(state.folds()[0].target_bps, target);
            }
        });
}

#[test]
fn bolero_differential_linear_scan_oracle() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<(u8, u8, u8, u16)>, i64, i64)>()
        .for_each(|(heights, ops, doc_probe, scr_probe)| {
            if heights.is_empty() {
                return;
            }
            let h_bounded: Vec<u16> = heights.iter().take(16).map(|&h| h % 1200).collect();
            let blocks = build_blocks_from_heights(&h_bounded, 0);
            let ops_bounded: Vec<_> = ops.iter().take(6).copied().collect();
            let cfg = FoldConfig::default();
            let mut state = FoldState::new();
            apply_seq(&mut state, &blocks, &cfg, &ops_bounded);
            let layout = state.layout(&blocks, &cfg);

            let max_doc = layout.total_expanded_h().0.saturating_add(SUBPX_PER_PX);
            let dy = ExpandedY(SubPx(doc_probe.rem_euclid(max_doc + 1) - SUBPX_PER_PX / 2));
            assert_eq!(
                layout.expanded_to_screen(dy),
                layout.expanded_to_screen_linear(dy),
                "expanded_to_screen binary search must match linear oracle"
            );

            let max_scr = layout.total_screen_h().0.saturating_add(SUBPX_PER_PX);
            let sy = ScreenY(SubPx(scr_probe.rem_euclid(max_scr + 1) - SUBPX_PER_PX / 2));
            assert_eq!(
                layout.screen_to_expanded(sy),
                layout.screen_to_expanded_linear(sy),
                "screen_to_expanded binary search must match linear oracle"
            );
        });
}

// ---------------------------------------------------------------------------
// Targeted Edge-Case Unit Tests
// ---------------------------------------------------------------------------

#[test]
fn edge_empty_and_single_block() {
    let cfg = FoldConfig::default();
    let mut state = FoldState::new();
    let empty: [BlockSpan; 0] = [];
    let layout = state.layout(&empty, &cfg);
    assert!(layout.segments().is_empty());
    assert_eq!(layout.total_screen_h(), SubPx(0));
    assert_eq!(layout.screen_to_expanded(ScreenY(SubPx(0))), HitResult::OutOfBounds);
    assert_eq!(layout.hover_flip(&empty, ScreenY(SubPx(0))), None);

    let one = build_blocks_from_heights(&[100], 0);
    let _ = state.commit(
        &one,
        &cfg,
        FoldOp::CollapseRange {
            start: 0,
            end: 0,
            target_bps: BPS_ONE,
        },
        None,
    );
    let _ = state.step(Millis(500));
    let l1 = state.layout(&one, &cfg);
    assert_eq!(l1.segments().len(), 1);
    assert!(l1.total_screen_h() <= SubPx::from_px(100));
}

#[test]
fn edge_zero_height_block() {
    let cfg = FoldConfig::default();
    let blocks = build_blocks_from_raw(&[0, 100 * SUBPX_PER_PX, 0, 200 * SUBPX_PER_PX]);
    let mut state = FoldState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        FoldOp::CollapseRange {
            start: 0,
            end: 0,
            target_bps: BPS_ONE,
        },
        None,
    );
    let _ = state.step(Millis(500));
    let layout = state.layout(&blocks, &cfg);
    assert_eq!(layout.segments()[0].screen_h, SubPx(0));
    assert_eq!(layout.total_screen_h(), SubPx::from_px(300));
    let sy = layout.expanded_to_screen(ExpandedY(SubPx::from_px(150)));
    assert_eq!(sy, ScreenY(SubPx::from_px(150)));
}

#[test]
fn edge_touching_folds_stay_distinct_and_overlapping_merge() {
    let cfg = FoldConfig::default();
    let blocks = build_blocks_from_heights(&[100; 10], 0);
    let mut state = FoldState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        FoldOp::CollapseRange {
            start: 1,
            end: 3,
            target_bps: Bps(6_000),
        },
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        FoldOp::CollapseRange {
            start: 4,
            end: 6,
            target_bps: Bps(8_000),
        },
        None,
    );
    assert_eq!(state.folds().len(), 2, "touching folds remain distinct");
    let first_id = state.folds()[0].id;

    let _ = state.commit(
        &blocks,
        &cfg,
        FoldOp::CollapseRange {
            start: 2,
            end: 5,
            target_bps: Bps(5_000),
        },
        None,
    );
    assert_eq!(state.folds().len(), 1, "overlapping folds must merge");
    assert_eq!(state.folds()[0].id, first_id, "retain earlier FoldId");
    assert_eq!(state.folds()[0].start_block, 1);
    assert_eq!(state.folds()[0].end_block, 6);
    assert_eq!(state.folds()[0].target_bps, Bps(8_000), "preserve higher target_bps");
}

#[test]
fn edge_overflow_cap_above_twelve_screens() {
    let cfg = FoldConfig::default();
    // 15 viewports of 800 px = 12,000 px
    let raw = SubPx::from_px(15 * 800);
    let m = compute_fold_metrics(raw, BPS_ONE, &cfg);
    assert_eq!(m.total_pages, 15);
    assert_eq!(m.visible_pages, 12);
    assert_eq!(m.overflow_pages, 3);
    // 18 + (12 - 1) * 3 + 6 = 57 px
    assert_eq!(m.collapsed_h, SubPx::from_px(57));
    assert_eq!(m.screen_h, SubPx::from_px(57));
}

#[test]
fn edge_aggregate_targets_directions() {
    let cfg = FoldConfig::default();
    let blocks = build_blocks_from_heights(&[200; 10], 0);

    let mut state = FoldState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        FoldOp::AggregateTargets {
            targets: vec![1, 8],
            context_margin: 1,
            direction: FoldDirection::All,
            intensity_bps: BPS_ONE,
        },
        None,
    );
    assert_eq!(state.folds().len(), 1);
    assert_eq!(state.folds()[0].start_block, 3);
    assert_eq!(state.folds()[0].end_block, 6);

    let mut above = FoldState::new();
    let _ = above.commit(
        &blocks,
        &cfg,
        FoldOp::AggregateTargets {
            targets: vec![8],
            context_margin: 1,
            direction: FoldDirection::Above(8),
            intensity_bps: BPS_ONE,
        },
        None,
    );
    assert_eq!(above.folds().len(), 1);
    assert_eq!(above.folds()[0].start_block, 0);
    assert_eq!(above.folds()[0].end_block, 6);

    let mut below = FoldState::new();
    let _ = below.commit(
        &blocks,
        &cfg,
        FoldOp::AggregateTargets {
            targets: vec![1],
            context_margin: 1,
            direction: FoldDirection::Below(1),
            intensity_bps: BPS_ONE,
        },
        None,
    );
    assert_eq!(below.folds().len(), 1);
    assert_eq!(below.folds()[0].start_block, 3);
    assert_eq!(below.folds()[0].end_block, 9);
}

#[test]
fn edge_adjust_boundary_unfold_and_hover_flip() {
    let cfg = FoldConfig::default();
    let blocks = build_blocks_from_heights(&[400; 12], 0);
    let mut state = FoldState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        FoldOp::CollapseRange {
            start: 2,
            end: 9,
            target_bps: BPS_ONE,
        },
        None,
    );
    let _ = state.step(Millis(500));
    let id = state.folds()[0].id;

    let layout = state.layout(&blocks, &cfg);
    let fold_seg = layout
        .segments()
        .iter()
        .find(|s| matches!(s.kind, SegmentKind::Fold { .. }))
        .expect("fold segment exists");
    let mid_y = ScreenY(SubPx(fold_seg.screen_y0.0.0 + fold_seg.screen_h.0 / 2));
    let preview = layout
        .hover_flip(&blocks, mid_y)
        .expect("hover over fold spine returns FlipPreview");
    assert_eq!(preview.fold_id, id);
    assert!(preview.page_index < preview.total_pages);
    assert!(preview.preview_y0 <= preview.preview_y1);
    assert!(preview.preview_blocks.0 <= preview.preview_blocks.1);

    let _ = state.commit(
        &blocks,
        &cfg,
        FoldOp::AdjustBoundary {
            fold_id: id,
            edge: FoldEdge::Start,
            delta_blocks: 1,
        },
        None,
    );
    assert_eq!(state.folds()[0].start_block, 3);

    let res = state.commit(&blocks, &cfg, FoldOp::UnfoldAllAndFocus(5), None);
    assert_eq!(res.focus_block, Some(5));
    let _ = state.step(Millis(500));
    assert!(state.folds().is_empty());
}

#[test]
fn edge_scroll_delta_keeps_anchor_stationary() {
    let cfg = FoldConfig::default();
    let blocks = build_blocks_from_heights(&[400; 12], 0);
    let mut state = FoldState::new();
    let anchor = blocks[10].id;
    let before = state
        .layout(&blocks, &cfg)
        .block_screen_y(&blocks, anchor)
        .unwrap();
    // Instant preview / settled check via zero-duration config
    let instant_cfg = FoldConfig {
        anim_duration: Millis(0),
        ..cfg
    };
    let res = state.commit(
        &blocks,
        &instant_cfg,
        FoldOp::CollapseRange {
            start: 1,
            end: 8,
            target_bps: BPS_ONE,
        },
        Some(anchor),
    );
    let after = state
        .layout(&blocks, &instant_cfg)
        .block_screen_y(&blocks, anchor)
        .unwrap();
    assert_eq!(after.0.0 - before.0.0, res.scroll_delta.0);
    assert!(res.scroll_delta.0 < 0, "collapsing above anchor shifts screen_y up");
    let _ = MAX_SUBPX;
}
