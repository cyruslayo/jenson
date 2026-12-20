use alloc::vec;
use alloc::vec::Vec;
use core_units::{
    BPS_ONE, BPS_ZERO, BaseY, BlockId, Bps, ExpandedY, GlossId, Millis, SUBPX_PER_PX, SubPx,
};

use crate::{
    BaseBlockSpan, CiteSignal, CiteTier, GlossConfig, GlossHit, GlossLayout, GlossOp, GlossState,
    GradientStage, MAX_UNRAVEL_DEPTH, PlacementPreference, PlacedGloss, ResolvedPlacement,
    ScopedDef, UnravelResult, cite_tier, resolve_scoped_def,
};

type OpSpec = (u8, u8, u8, u8, u16, u8);

fn blocks_from_heights_px(heights_px: &[u16], gap_px: u16) -> Vec<BaseBlockSpan> {
    let mut blocks = Vec::with_capacity(heights_px.len());
    let mut y = 0i64;
    for (i, &h_px) in heights_px.iter().enumerate() {
        let h = (h_px as i64) * SUBPX_PER_PX;
        blocks.push(BaseBlockSpan::new(
            BlockId(i as u32),
            BaseY(SubPx(y)),
            SubPx(h),
        ));
        y = y
            .saturating_add(h)
            .saturating_add((gap_px as i64) * SUBPX_PER_PX);
    }
    blocks
}

fn instant_cfg() -> GlossConfig {
    GlossConfig {
        anim_duration: Millis(0),
        ..GlossConfig::default()
    }
}

fn op_from_spec(spec: OpSpec, block_count: usize) -> GlossOp {
    let (kind_raw, id_raw, anchor_raw, mode_raw, content_raw, _time_raw) = spec;
    let id = GlossId((id_raw % 8) as u32);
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
    let content_height = SubPx(((content_raw as i64) % 200) * SUBPX_PER_PX);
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
            parent: Some(GlossId(((id_raw as u32) + 1) % 8)),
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

fn apply_seq(
    state: &mut GlossState,
    blocks: &[BaseBlockSpan],
    cfg: &GlossConfig,
    ops: &[OpSpec],
) {
    for &spec in ops {
        let op = op_from_spec(spec, blocks.len());
        let _ = state.commit(blocks, cfg, op, None);
        let dt = Millis(1 + (spec.5 as u64) * 2);
        let _ = state.step(dt);
    }
}

fn assert_canonical_state(state: &GlossState, block_count: usize) {
    let entries = state.entries();
    if block_count == 0 {
        assert!(entries.is_empty(), "empty block list must have zero active glosses");
        return;
    }
    for (i, e) in entries.iter().enumerate() {
        assert!(e.anchor_block < block_count, "anchor block out of bounds");
        assert!(e.depth <= MAX_UNRAVEL_DEPTH, "depth must stay bounded");
        assert!(e.current_bps.0 <= BPS_ONE.0);
        assert!(e.target_bps.0 <= BPS_ONE.0);
        if e.depth == 0 {
            assert!(e.parent.is_none(), "depth-0 glosses cannot have parents");
        }
        for other in entries.iter().skip(i + 1) {
            assert_ne!(e.id, other.id, "active GlossId must be unique");
        }
    }
}

fn margin_cards(layout: &GlossLayout) -> Vec<(PlacedGloss, ExpandedY, SubPx)> {
    let mut cards = Vec::new();
    for &placed in layout.placed() {
        if let ResolvedPlacement::Margin { y0, height } = placed.placement {
            cards.push((placed, y0, height));
        }
    }
    cards
}

// ---------------------------------------------------------------------------
// 9 Required bolero::check! Property Tests (SPEC.md section 4)
// ---------------------------------------------------------------------------

#[test]
fn bolero_non_overlapping_expanded_blocks() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>)>()
        .for_each(|(heights, ops)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(16).map(|&h| (h % 800) + 1).collect();
            let blocks = blocks_from_heights_px(&h_px, 0);
            let cfg = GlossConfig::default();
            let mut state = GlossState::new();
            let bounded: Vec<OpSpec> = ops.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            assert_canonical_state(&state, blocks.len());

            let layout = state.layout(&blocks, &cfg);
            let expanded = layout.expanded_blocks();
            assert_eq!(expanded.len(), blocks.len());
            for (k, b) in blocks.iter().enumerate() {
                assert_eq!(expanded[k].id, b.id);
                assert_eq!(expanded[k].height, b.height, "body height must be preserved 1:1");
            }
            for pair in expanded.windows(2) {
                let bottom = SubPx(pair[0].y0.0.0.saturating_add(pair[0].height.0.max(0)));
                assert!(bottom <= pair[1].y0.0, "expanded blocks must never overlap");
                assert!(pair[0].y0.0 < pair[1].y0.0, "expanded blocks must stay strictly ordered");
            }
            if let Some(last) = expanded.last() {
                let last_bottom = SubPx(last.y0.0.0.saturating_add(last.height.0.max(0)));
                assert!(layout.total_expanded_h() >= last_bottom);
            }
        });
}

#[test]
fn bolero_global_monotonicity() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, i64, i64)>()
        .for_each(|(heights, ops, raw_a, raw_b)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(16).map(|&h| (h % 800) + 1).collect();
            let blocks = blocks_from_heights_px(&h_px, 0);
            let cfg = GlossConfig::default();
            let mut state = GlossState::new();
            let bounded: Vec<OpSpec> = ops.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);

            let base_end = blocks
                .last()
                .map(|b| b.y0.0.0.saturating_add(b.height.0))
                .unwrap_or(0);
            let span = base_end.saturating_add(4 * SUBPX_PER_PX).max(1);
            let a = raw_a.rem_euclid(span + 1);
            let b = raw_b.rem_euclid(span + 1);
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            let y_lo = layout.base_to_expanded(BaseY(SubPx(lo)));
            let y_hi = layout.base_to_expanded(BaseY(SubPx(hi)));
            assert!(
                y_lo <= y_hi,
                "base_to_expanded must be globally monotone: {y_lo:?} vs {y_hi:?}"
            );
        });
}

#[test]
fn bolero_exact_block_bijection() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, u64)>()
        .for_each(|(heights, ops, probe)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(16).map(|&h| (h % 800) + 1).collect();
            let blocks = blocks_from_heights_px(&h_px, 0);
            let cfg = GlossConfig::default();
            let mut state = GlossState::new();
            let bounded: Vec<OpSpec> = ops.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);

            for (k, b) in blocks.iter().enumerate() {
                let len_raw = b.height.0;
                if len_raw <= 0 {
                    continue;
                }
                let mid_off = (probe % (len_raw as u64)) as i64;
                for off in [0, mid_off, len_raw - 1] {
                    let y = BaseY(SubPx(b.y0.0.0 + off));
                    let ey = layout.base_to_expanded(y);
                    assert_eq!(
                        layout.expanded_to_base(ey),
                        GlossHit::Block {
                            block_index: k,
                            base_y: y,
                        },
                        "block bijection must be exact for block {k} at offset {off}"
                    );
                }
            }
        });
}

#[test]
fn bolero_non_overlapping_margin_cards() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, u16, u16)>()
        .for_each(|(heights, ops, gap_px, drift_px)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(10).map(|&h| (h % 300) + 20).collect();
            let blocks = blocks_from_heights_px(&h_px, 0);
            let cfg = GlossConfig {
                margin_gap: SubPx::from_px((gap_px % 32) as i32),
                max_margin_drift: SubPx::from_px((drift_px % 200) as i32),
                ..GlossConfig::default()
            };
            let mut state = GlossState::new();
            let bounded: Vec<OpSpec> = ops.iter().take(10).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);
            let mut cards = margin_cards(&layout);
            cards.sort_by_key(|(_, y0, _)| y0.0);

            for &(placed, y0, _) in &cards {
                assert_eq!(placed.depth, 0, "only depth-0 glosses qualify for margins");
                let ideal = layout
                    .expanded_blocks()
                    .get(placed.anchor_block)
                    .map(|b| b.y0)
                    .expect("anchor block exists");
                assert!(y0 >= ideal, "margin card cannot sit above its ideal anchor");
                let drift = SubPx(y0.0.0 - ideal.0.0);
                assert!(
                    drift <= cfg.max_margin_drift,
                    "margin drift {drift:?} exceeded configured maximum"
                );
            }
            for pair in cards.windows(2) {
                let (_, y0_a, h_a) = pair[0];
                let (_, y0_b, _) = pair[1];
                let bottom_plus_gap = SubPx(
                    y0_a.0.0
                        .saturating_add(h_a.0)
                        .saturating_add(cfg.margin_gap.0),
                );
                assert!(
                    bottom_plus_gap <= y0_b.0,
                    "margin cards must be separated by at least margin_gap"
                );
            }
        });
}

#[test]
fn bolero_depth_cap_invariant() {
    bolero::check!()
        .with_type::<(Vec<OpSpec>, u8, u8)>()
        .for_each(|(ops, anchor_raw, mode_raw)| {
            let blocks = blocks_from_heights_px(&[120, 90, 160, 80], 0);
            let cfg = GlossConfig::default();
            let mut state = GlossState::new();
            let n = blocks.len();
            let pref = match mode_raw & 3 {
                0 => PlacementPreference::Auto,
                1 => PlacementPreference::ForceInterline,
                2 => PlacementPreference::ForceMargin,
                _ => PlacementPreference::ForceOverlay,
            };
            for &(kind, id_raw, a, _, content, time_raw) in ops.iter().take(14) {
                let id = GlossId((id_raw % 6) as u32);
                let anchor = (a as usize) % n;
                let height = SubPx(((content as i64) % 100) * SUBPX_PER_PX);
                let op = match kind % 5 {
                    0 => GlossOp::Open {
                        id,
                        anchor_block: anchor,
                        parent: None,
                        stage: GradientStage::Preview,
                        content_height: height,
                        preference: pref,
                    },
                    1 => GlossOp::Open {
                        id,
                        anchor_block: anchor,
                        parent: Some(GlossId(((id_raw as u32) + 1) % 6)),
                        stage: GradientStage::Excerpt,
                        content_height: height,
                        preference: pref,
                    },
                    2 => GlossOp::StepGradient {
                        id,
                        new_content_height: height,
                    },
                    3 => GlossOp::Close(id),
                    _ => GlossOp::Open {
                        id,
                        anchor_block: anchor,
                        parent: Some(GlossId((*anchor_raw as u32 + id_raw as u32) % 6)),
                        stage: GradientStage::Unraveled,
                        content_height: height,
                        preference: pref,
                    },
                };
                let _ = state.commit(&blocks, &cfg, op, None);
                assert_canonical_state(&state, n);
                let _ = state.step(Millis(1 + time_raw as u64));
                assert_canonical_state(&state, n);
            }
        });
}

#[test]
fn bolero_preview_purity() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>)>()
        .for_each(|(heights, ops)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(12).map(|&h| (h % 400) + 1).collect();
            let blocks = blocks_from_heights_px(&h_px, 0);
            let cfg = GlossConfig::default();
            let mut state = GlossState::new();
            let seed: Vec<OpSpec> = ops.iter().take(4).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &seed);
            let preview_spec = ops.last().copied().unwrap_or((0, 1, 1, 0, 60, 0));
            let op = op_from_spec(preview_spec, blocks.len());
            let before = state.clone();
            let layout_a = state.preview(&blocks, &cfg, &op);
            assert_eq!(state, before, "preview must leave GlossState bit-for-bit identical");
            let layout_b = state.preview(&blocks, &cfg, &op);
            assert_eq!(layout_a, layout_b, "preview must be deterministic");
            assert_eq!(state, before);
        });
}

#[test]
fn bolero_animation_convergence_and_pruning() {
    bolero::check!()
        .with_type::<(u16, u16, u16, u16)>()
        .for_each(|&(dur_ms, dt_ms, h_a, h_b)| {
            let blocks = blocks_from_heights_px(&[120, 160, 90], 0);
            let dur = Millis((dur_ms % 600) as u64);
            let dt = Millis(1 + (dt_ms % 120) as u64);
            let cfg = GlossConfig {
                anim_duration: dur,
                ..GlossConfig::default()
            };
            let mut state = GlossState::new();
            let h0 = SubPx::from_px(((h_a % 80) + 1) as i32);
            let h1 = SubPx::from_px(((h_b % 80) + 1) as i32);
            let _ = state.commit(
                &blocks,
                &cfg,
                GlossOp::Open {
                    id: GlossId(0),
                    anchor_block: 0,
                    parent: None,
                    stage: GradientStage::Preview,
                    content_height: h0,
                    preference: PlacementPreference::Auto,
                },
                None,
            );
            let _ = state.commit(
                &blocks,
                &cfg,
                GlossOp::Open {
                    id: GlossId(1),
                    anchor_block: 1,
                    parent: None,
                    stage: GradientStage::Excerpt,
                    content_height: h1,
                    preference: PlacementPreference::ForceInterline,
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
            assert!(!still, "open animation must converge within bounded steps");
            assert!(!state.step(dt), "settled state must keep returning false");
            assert_eq!(state.entries().len(), 2);
            for e in state.entries() {
                assert_eq!(e.current_bps, BPS_ONE);
                assert_eq!(e.target_bps, BPS_ONE);
            }

            let res = state.commit(&blocks, &cfg, GlossOp::Close(GlossId(0)), None);
            assert_eq!(res.result, UnravelResult::Applied);
            for _ in 0..max_steps {
                still = state.step(dt);
                if !still {
                    break;
                }
            }
            assert!(!still, "close animation must converge within bounded steps");
            assert_eq!(state.entries().len(), 1, "closed gloss must be pruned");
            assert_eq!(state.entries()[0].id, GlossId(1));
            assert_eq!(state.entries()[0].current_bps, BPS_ONE);

            let _ = state.commit(&blocks, &cfg, GlossOp::CloseAll, None);
            for _ in 0..max_steps {
                still = state.step(dt);
                if !still {
                    break;
                }
            }
            assert!(!still, "close-all animation must converge within bounded steps");
            assert!(state.entries().is_empty(), "all closed glosses must be pruned");
            assert!(!state.step(dt));
        });
}

#[test]
fn bolero_scoped_lookup_determinism() {
    bolero::check!()
        .with_type::<(Vec<(u8, u8, u8, u8)>, u8, u8, u8)>()
        .for_each(|(raw_defs, q_symbol, q_block, q_offset)| {
            let mut defs = Vec::with_capacity(raw_defs.len().min(12));
            for &(symbol, block, offset, scope) in raw_defs.iter().take(12) {
                defs.push(ScopedDef {
                    symbol_id: (symbol % 4) as u32,
                    def_block: (block % 8) as usize,
                    def_offset: (offset % 5) as u32,
                    scope_end_block: if scope == 0 {
                        None
                    } else {
                        Some((scope - 1) as usize)
                    },
                });
            }
            let symbol_id = (q_symbol % 4) as u32;
            let query_block = (q_block % 8) as usize;
            let query_offset = (q_offset % 5) as u32;

            let chosen = resolve_scoped_def(&defs, symbol_id, query_block, query_offset);
            assert_eq!(
                chosen,
                resolve_scoped_def(&defs, symbol_id, query_block, query_offset),
                "scope resolution must be deterministic"
            );

            let is_valid = |d: &ScopedDef| -> bool {
                d.symbol_id == symbol_id
                    && (d.def_block, d.def_offset) <= (query_block, query_offset)
                    && d.scope_end_block.is_none_or(|end| query_block <= end)
            };
            match chosen {
                Some(idx) => {
                    let picked = defs.get(idx).expect("returned index must be in range");
                    assert!(is_valid(picked), "selected definition must be valid");
                    for (other_idx, other) in defs.iter().enumerate() {
                        if other_idx != idx && is_valid(other) {
                            assert!(
                                (other.def_block, other.def_offset)
                                    <= (picked.def_block, picked.def_offset),
                                "no other valid definition may be strictly closer"
                            );
                        }
                    }
                }
                None => {
                    for other in &defs {
                        assert!(!is_valid(other), "must not return None when a valid definition exists");
                    }
                }
            }
        });
}

#[test]
fn bolero_differential_linear_scan_oracle() {
    bolero::check!()
        .with_type::<(Vec<u16>, Vec<OpSpec>, i64, i64)>()
        .for_each(|(heights, ops, probe_base, probe_expanded)| {
            if heights.is_empty() {
                return;
            }
            let h_px: Vec<u16> = heights.iter().take(16).map(|&h| (h % 600) + 1).collect();
            let blocks = blocks_from_heights_px(&h_px, 0);
            let cfg = GlossConfig::default();
            let mut state = GlossState::new();
            let bounded: Vec<OpSpec> = ops.iter().take(8).copied().collect();
            apply_seq(&mut state, &blocks, &cfg, &bounded);
            let layout = state.layout(&blocks, &cfg);

            let base_end = blocks
                .last()
                .map(|b| b.y0.0.0.saturating_add(b.height.0))
                .unwrap_or(0);
            let base_probe =
                BaseY(SubPx((probe_base.rem_euclid(base_end + 4 * SUBPX_PER_PX)) - SUBPX_PER_PX));
            for y in [
                base_probe,
                BaseY(SubPx(0)),
                BaseY(SubPx(base_end.saturating_sub(1))),
                BaseY(SubPx(base_end)),
            ] {
                assert_eq!(
                    layout.base_to_expanded(y),
                    layout.base_to_expanded_linear(y),
                    "base_to_expanded binary search must match linear oracle at {y:?}"
                );
            }

            let total = layout.total_expanded_h().0;
            let span = total.saturating_add(4 * SUBPX_PER_PX).max(1);
            let expanded_probe =
                ExpandedY(SubPx(probe_expanded.rem_euclid(span) - SUBPX_PER_PX));
            for y in [
                expanded_probe,
                ExpandedY(SubPx(0)),
                ExpandedY(SubPx(total.saturating_sub(1))),
                ExpandedY(SubPx(total)),
            ] {
                assert_eq!(
                    layout.expanded_to_base(y),
                    layout.expanded_to_base_linear(y),
                    "expanded_to_base binary search must match linear oracle at {y:?}"
                );
            }
        });
}

// ---------------------------------------------------------------------------
// Targeted Edge-Case Unit Tests
// ---------------------------------------------------------------------------

fn open_op(
    id: u32,
    anchor_block: usize,
    parent: Option<u32>,
    stage: GradientStage,
    content_height: SubPx,
    preference: PlacementPreference,
) -> GlossOp {
    GlossOp::Open {
        id: GlossId(id),
        anchor_block,
        parent: parent.map(GlossId),
        stage,
        content_height,
        preference,
    }
}

#[test]
fn edge_empty_state_and_blocks() {
    let cfg = GlossConfig::default();
    let blocks: [BaseBlockSpan; 0] = [];
    let mut state = GlossState::new();
    let layout = state.layout(&blocks, &cfg);
    assert!(layout.expanded_blocks().is_empty());
    assert!(layout.placed().is_empty());
    assert_eq!(layout.total_expanded_h(), SubPx(0));
    assert_eq!(
        layout.base_to_expanded(BaseY(SubPx(123))),
        ExpandedY(SubPx(123))
    );
    assert_eq!(
        layout.expanded_to_base(ExpandedY(SubPx(0))),
        GlossHit::OutOfBounds
    );
    assert!(layout.hit_margin(ExpandedY(SubPx(0))).is_none());

    let op = open_op(
        0,
        0,
        None,
        GradientStage::Preview,
        SubPx::from_px(40),
        PlacementPreference::Auto,
    );
    let res = state.commit(&blocks, &cfg, op, None);
    assert_eq!(res.result, UnravelResult::AnchorOutOfBounds);
    assert_eq!(res.scroll_delta, SubPx(0));
    assert!(!res.animating);
    assert!(state.entries().is_empty());
    assert!(!state.step(Millis(16)));
}

#[test]
fn edge_margin_placement_wide_preserves_body() {
    let cfg = instant_cfg();
    let blocks = blocks_from_heights_px(&[100, 80, 120], 0);
    let mut state = GlossState::new();
    let h = SubPx::from_px(60);
    let res = state.commit(
        &blocks,
        &cfg,
        open_op(0, 1, None, GradientStage::Excerpt, h, PlacementPreference::Auto),
        None,
    );
    assert_eq!(res.result, UnravelResult::Applied);
    let layout = state.layout(&blocks, &cfg);
    let placed = layout.placed();
    assert_eq!(placed.len(), 1);
    assert_eq!(
        placed[0].placement,
        ResolvedPlacement::Margin {
            y0: ExpandedY(SubPx::from_px(100)),
            height: h,
        }
    );
    for (k, b) in blocks.iter().enumerate() {
        assert_eq!(layout.expanded_blocks()[k].y0, ExpandedY(b.y0.0));
        assert_eq!(layout.expanded_blocks()[k].height, b.height);
    }
    assert_eq!(layout.total_expanded_h(), SubPx::from_px(300));
    assert_eq!(
        layout.hit_margin(ExpandedY(SubPx::from_px(100))),
        Some(GlossId(0))
    );
    assert_eq!(
        layout.hit_margin(ExpandedY(SubPx::from_px(159))),
        Some(GlossId(0))
    );
    assert!(layout.hit_margin(ExpandedY(SubPx::from_px(160))).is_none());
    assert!(layout.hit_margin(ExpandedY(SubPx::from_px(99))).is_none());
}

#[test]
fn edge_narrow_margin_falls_back_to_interline() {
    let cfg = GlossConfig {
        margin_width: SubPx::from_px(120),
        min_margin_width: SubPx::from_px(200),
        anim_duration: Millis(0),
        ..GlossConfig::default()
    };
    let blocks = blocks_from_heights_px(&[100, 80, 120], 0);
    for pref in [PlacementPreference::Auto, PlacementPreference::ForceMargin] {
        let mut state = GlossState::new();
        let content = SubPx::from_px(60);
        let _ = state.commit(
            &blocks,
            &cfg,
            open_op(0, 0, None, GradientStage::Preview, content, pref),
            None,
        );
        let layout = state.layout(&blocks, &cfg);
        let padded = SubPx::from_px(68);
        assert_eq!(
            layout.placed()[0].placement,
            ResolvedPlacement::Interline {
                y0: ExpandedY(SubPx::from_px(100)),
                height: padded,
            }
        );
        assert_eq!(
            layout.expanded_blocks()[1].y0,
            ExpandedY(SubPx::from_px(168))
        );
        assert_eq!(
            layout.expanded_blocks()[2].y0,
            ExpandedY(SubPx::from_px(248))
        );
        assert_eq!(layout.total_expanded_h(), SubPx::from_px(368));
        assert_eq!(
            layout.expanded_to_base(ExpandedY(SubPx::from_px(100))),
            GlossHit::InterlineGloss {
                id: GlossId(0),
                anchor_block: 0,
                local_y: SubPx(0),
            }
        );
        assert_eq!(
            layout.expanded_to_base(ExpandedY(SubPx::from_px(168))),
            GlossHit::Block {
                block_index: 1,
                base_y: BaseY(SubPx::from_px(100)),
            }
        );
    }
}

#[test]
fn edge_depth_forces_interline_and_overlay_stays_in_place() {
    let cfg = instant_cfg();
    let blocks = blocks_from_heights_px(&[100, 100], 0);
    let mut state = GlossState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(10),
            PlacementPreference::Auto,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            1,
            0,
            Some(0),
            GradientStage::Excerpt,
            SubPx::from_px(20),
            PlacementPreference::ForceMargin,
        ),
        None,
    );
    let layout = state.layout(&blocks, &cfg);
    let child = layout
        .placed()
        .iter()
        .find(|p| p.id == GlossId(1))
        .expect("child placed");
    assert_eq!(child.depth, 1);
    assert_eq!(
        child.placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: SubPx::from_px(28),
        }
    );

    let mut overlay_state = GlossState::new();
    let _ = overlay_state.commit(
        &blocks,
        &cfg,
        open_op(
            5,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(40),
            PlacementPreference::ForceOverlay,
        ),
        None,
    );
    let overlay_layout = overlay_state.layout(&blocks, &cfg);
    assert_eq!(
        overlay_layout.placed()[0].placement,
        ResolvedPlacement::DimOverlay {
            anchor_y0: ExpandedY(SubPx(0)),
            height: SubPx::from_px(40),
        }
    );
    assert_eq!(
        overlay_layout.expanded_blocks()[1].y0,
        ExpandedY(SubPx::from_px(100))
    );
    assert_eq!(overlay_layout.total_expanded_h(), SubPx::from_px(200));
}

#[test]
fn edge_margin_drift_fallback_to_interline() {
    let cfg = instant_cfg();
    let blocks = blocks_from_heights_px(&[100, 100, 100], 0);
    let mut state = GlossState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Excerpt,
            SubPx::from_px(260),
            PlacementPreference::ForceMargin,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            1,
            1,
            None,
            GradientStage::Preview,
            SubPx::from_px(50),
            PlacementPreference::Auto,
        ),
        None,
    );
    let layout = state.layout(&blocks, &cfg);
    let first = layout
        .placed()
        .iter()
        .find(|p| p.id == GlossId(0))
        .expect("first placed");
    let second = layout
        .placed()
        .iter()
        .find(|p| p.id == GlossId(1))
        .expect("second placed");
    assert_eq!(
        first.placement,
        ResolvedPlacement::Margin {
            y0: ExpandedY(SubPx(0)),
            height: SubPx::from_px(260),
        }
    );
    assert_eq!(
        second.placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(200)),
            height: SubPx::from_px(58),
        }
    );
    assert_eq!(
        layout.expanded_blocks()[1].y0,
        ExpandedY(SubPx::from_px(100))
    );
    assert_eq!(
        layout.expanded_blocks()[2].y0,
        ExpandedY(SubPx::from_px(258))
    );
    assert_eq!(layout.total_expanded_h(), SubPx::from_px(358));
}

#[test]
fn edge_interline_stacking_order_and_total_height() {
    let cfg = instant_cfg();
    let blocks = blocks_from_heights_px(&[100, 100], 0);
    let mut state = GlossState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            5,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(30),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            2,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(20),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            6,
            1,
            None,
            GradientStage::Preview,
            SubPx::from_px(10),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let layout = state.layout(&blocks, &cfg);
    let p2 = layout
        .placed()
        .iter()
        .find(|p| p.id == GlossId(2))
        .expect("id 2 placed");
    let p5 = layout
        .placed()
        .iter()
        .find(|p| p.id == GlossId(5))
        .expect("id 5 placed");
    let p6 = layout
        .placed()
        .iter()
        .find(|p| p.id == GlossId(6))
        .expect("id 6 placed");
    assert_eq!(
        p2.placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: SubPx::from_px(28),
        }
    );
    assert_eq!(
        p5.placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(128)),
            height: SubPx::from_px(38),
        }
    );
    assert_eq!(
        layout.expanded_blocks()[1].y0,
        ExpandedY(SubPx::from_px(166))
    );
    assert_eq!(
        p6.placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(266)),
            height: SubPx::from_px(18),
        }
    );
    assert_eq!(layout.total_expanded_h(), SubPx::from_px(284));
}

#[test]
fn edge_animated_partial_bps_layout() {
    let blocks = blocks_from_heights_px(&[100, 100], 0);
    let cfg = GlossConfig {
        anim_duration: Millis(200),
        ..GlossConfig::default()
    };
    let mut state = GlossState::new();
    let res = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(100),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    assert!(res.animating);
    let initial = state.layout(&blocks, &cfg);
    assert_eq!(
        initial.placed()[0].placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: SubPx(0),
        }
    );
    assert_eq!(
        initial.expanded_blocks()[1].y0,
        ExpandedY(SubPx::from_px(100))
    );

    assert!(state.step(Millis(100)));
    let mid = state.layout(&blocks, &cfg);
    let expected_mid = SubPx::from_px(108).scale_bps(Bps(8_750));
    assert_eq!(
        mid.placed()[0].placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: expected_mid,
        }
    );
    assert_eq!(
        mid.expanded_blocks()[1].y0,
        ExpandedY(SubPx::from_px(100).saturating_add(expected_mid))
    );

    assert!(!state.step(Millis(150)));
    let done = state.layout(&blocks, &cfg);
    assert_eq!(
        done.placed()[0].placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: SubPx::from_px(108),
        }
    );
    assert!(!state.step(Millis(150)));
}

#[test]
fn edge_depth_cap_rejects_third_level_and_close_prunes_subtree() {
    let cfg = instant_cfg();
    let blocks = blocks_from_heights_px(&[100, 100, 100], 0);
    let mut state = GlossState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(10),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            1,
            0,
            Some(0),
            GradientStage::Excerpt,
            SubPx::from_px(20),
            PlacementPreference::Auto,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            2,
            1,
            Some(1),
            GradientStage::Unraveled,
            SubPx::from_px(30),
            PlacementPreference::Auto,
        ),
        None,
    );
    assert_eq!(
        state
            .entries()
            .iter()
            .map(|e| (e.id.0, e.depth))
            .collect::<Vec<_>>(),
        vec![(0, 0), (1, 1), (2, 2)]
    );
    let blocked = state.commit(
        &blocks,
        &cfg,
        open_op(
            3,
            2,
            Some(2),
            GradientStage::Unraveled,
            SubPx::from_px(10),
            PlacementPreference::Auto,
        ),
        None,
    );
    assert_eq!(blocked.result, UnravelResult::DepthLimitReached);
    assert_eq!(blocked.scroll_delta, SubPx(0));
    assert_eq!(state.entries().len(), 3);

    let missing_parent = state.commit(
        &blocks,
        &cfg,
        open_op(
            4,
            0,
            Some(99),
            GradientStage::Preview,
            SubPx::from_px(10),
            PlacementPreference::Auto,
        ),
        None,
    );
    assert_eq!(missing_parent.result, UnravelResult::NotFound);

    let out_of_bounds = state.commit(
        &blocks,
        &cfg,
        open_op(
            4,
            9,
            None,
            GradientStage::Preview,
            SubPx::from_px(10),
            PlacementPreference::Auto,
        ),
        None,
    );
    assert_eq!(out_of_bounds.result, UnravelResult::AnchorOutOfBounds);
    assert_eq!(state.entries().len(), 3);

    let close_missing = state.commit(&blocks, &cfg, GlossOp::Close(GlossId(77)), None);
    assert_eq!(close_missing.result, UnravelResult::NotFound);

    let close = state.commit(&blocks, &cfg, GlossOp::Close(GlossId(0)), None);
    assert_eq!(close.result, UnravelResult::Applied);
    assert!(state.entries().is_empty(), "instant close must prune whole subtree");
}

#[test]
fn edge_close_non_instant_closes_descendants_and_keeps_siblings() {
    let blocks = blocks_from_heights_px(&[100, 100, 100], 0);
    let cfg = GlossConfig {
        anim_duration: Millis(100),
        ..GlossConfig::default()
    };
    let mut state = GlossState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(10),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            1,
            0,
            Some(0),
            GradientStage::Excerpt,
            SubPx::from_px(20),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            2,
            1,
            None,
            GradientStage::Preview,
            SubPx::from_px(15),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let _ = state.step(Millis(200));
    assert_eq!(state.entries().len(), 3);
    assert_eq!(state.entries()[0].current_bps, BPS_ONE);

    let res = state.commit(&blocks, &cfg, GlossOp::Close(GlossId(0)), None);
    assert_eq!(res.result, UnravelResult::Applied);
    assert!(res.animating);
    for e in state.entries() {
        if e.id.0 == 2 {
            assert_eq!(e.target_bps, BPS_ONE, "sibling must stay open");
        } else {
            assert_eq!(e.target_bps, BPS_ZERO, "root and child must be closing");
        }
    }
    assert!(state.step(Millis(50)));
    assert_eq!(state.entries().len(), 3);
    assert!(!state.step(Millis(100)));
    assert_eq!(state.entries().len(), 1);
    assert_eq!(state.entries()[0].id, GlossId(2));
    assert_eq!(state.entries()[0].current_bps, BPS_ONE);
}

#[test]
fn edge_gradient_step_progression_and_preview_purity() {
    let cfg = instant_cfg();
    let blocks = blocks_from_heights_px(&[100, 100], 0);
    let mut state = GlossState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(20),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let before = state.clone();
    let preview_op = GlossOp::StepGradient {
        id: GlossId(0),
        new_content_height: SubPx::from_px(50),
    };
    let preview_layout = state.preview(&blocks, &cfg, &preview_op);
    assert_eq!(state, before, "preview StepGradient must not mutate state");
    assert_eq!(preview_layout.placed()[0].stage, GradientStage::Excerpt);
    assert_eq!(
        preview_layout.placed()[0].placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: SubPx::from_px(58),
        }
    );

    let after_close_preview = state.preview(&blocks, &cfg, &GlossOp::Close(GlossId(0)));
    assert_eq!(state, before, "preview Close must not mutate state");
    assert!(after_close_preview.placed().is_empty());
    assert_eq!(
        after_close_preview.expanded_blocks()[1].y0,
        ExpandedY(SubPx::from_px(100))
    );

    let res = state.commit(&blocks, &cfg, preview_op, None);
    assert_eq!(res.result, UnravelResult::Applied);
    assert_eq!(state.entries()[0].stage, GradientStage::Excerpt);
    assert_eq!(
        state.layout(&blocks, &cfg).placed()[0].placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: SubPx::from_px(58),
        }
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        GlossOp::StepGradient {
            id: GlossId(0),
            new_content_height: SubPx::from_px(30),
        },
        None,
    );
    assert_eq!(state.entries()[0].stage, GradientStage::Unraveled);
    let res = state.commit(
        &blocks,
        &cfg,
        GlossOp::StepGradient {
            id: GlossId(0),
            new_content_height: SubPx::from_px(40),
        },
        None,
    );
    assert_eq!(res.result, UnravelResult::Applied);
    assert_eq!(state.entries()[0].stage, GradientStage::Unraveled);
    assert_eq!(
        state.layout(&blocks, &cfg).placed()[0].placement,
        ResolvedPlacement::Interline {
            y0: ExpandedY(SubPx::from_px(100)),
            height: SubPx::from_px(48),
        }
    );
    let missing = state.commit(
        &blocks,
        &cfg,
        GlossOp::StepGradient {
            id: GlossId(9),
            new_content_height: SubPx::from_px(10),
        },
        None,
    );
    assert_eq!(missing.result, UnravelResult::NotFound);
    assert_eq!(
        state.preview(&blocks, &cfg, &GlossOp::CloseAll).placed().len(),
        0
    );
    assert_eq!(state.entries().len(), 1, "preview CloseAll must not mutate state");
    let _ = state.commit(&blocks, &cfg, GlossOp::CloseAll, None);
    assert!(state.entries().is_empty());
}

#[test]
fn edge_scroll_delta_keeps_anchor_stationary() {
    let cfg = instant_cfg();
    let blocks = blocks_from_heights_px(&[100, 100, 100], 0);
    let anchor = BlockId(2);
    let mut state = GlossState::new();
    let before_y = state.layout(&blocks, &cfg).expanded_blocks()[2].y0;
    assert_eq!(before_y, ExpandedY(SubPx::from_px(200)));

    let res = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(50),
            PlacementPreference::ForceInterline,
        ),
        Some(anchor),
    );
    assert_eq!(res.result, UnravelResult::Applied);
    assert_eq!(res.scroll_delta, SubPx::from_px(58));
    assert!(!res.animating);
    let after_y = state.layout(&blocks, &cfg).expanded_blocks()[2].y0;
    assert_eq!(
        SubPx(after_y.0.0 - before_y.0.0),
        res.scroll_delta,
        "scroll delta must equal anchor shift"
    );

    let close_res = state.commit(&blocks, &cfg, GlossOp::Close(GlossId(0)), Some(anchor));
    assert_eq!(close_res.scroll_delta, SubPx::from_px(-58));
    assert_eq!(
        state.layout(&blocks, &cfg).expanded_blocks()[2].y0,
        before_y
    );

    let margin_res = state.commit(
        &blocks,
        &cfg,
        open_op(
            1,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(30),
            PlacementPreference::ForceMargin,
        ),
        Some(anchor),
    );
    assert_eq!(margin_res.scroll_delta, SubPx(0));

    let unknown_anchor_res = state.commit(
        &blocks,
        &cfg,
        GlossOp::Close(GlossId(1)),
        Some(BlockId(99)),
    );
    assert_eq!(unknown_anchor_res.scroll_delta, SubPx(0));

    let non_instant_cfg = GlossConfig::default();
    let res = state.commit(
        &blocks,
        &non_instant_cfg,
        open_op(
            2,
            0,
            None,
            GradientStage::Preview,
            SubPx::from_px(40),
            PlacementPreference::ForceInterline,
        ),
        Some(anchor),
    );
    assert_eq!(res.scroll_delta, SubPx(0));
    assert!(res.animating);
}

#[test]
fn edge_scope_lookup_details() {
    let defs = [
        ScopedDef {
            symbol_id: 1,
            def_block: 0,
            def_offset: 4,
            scope_end_block: Some(2),
        },
        ScopedDef {
            symbol_id: 1,
            def_block: 1,
            def_offset: 2,
            scope_end_block: Some(4),
        },
        ScopedDef {
            symbol_id: 1,
            def_block: 5,
            def_offset: 0,
            scope_end_block: None,
        },
        ScopedDef {
            symbol_id: 2,
            def_block: 0,
            def_offset: 0,
            scope_end_block: Some(0),
        },
    ];
    assert_eq!(resolve_scoped_def(&defs, 1, 0, 3), None);
    assert_eq!(resolve_scoped_def(&defs, 1, 0, 4), Some(0));
    assert_eq!(resolve_scoped_def(&defs, 1, 1, 1), Some(0));
    assert_eq!(resolve_scoped_def(&defs, 1, 1, 2), Some(1));
    assert_eq!(resolve_scoped_def(&defs, 1, 2, 0), Some(1));
    assert_eq!(resolve_scoped_def(&defs, 1, 3, 0), Some(1));
    assert_eq!(resolve_scoped_def(&defs, 1, 4, 9), Some(1));
    assert_eq!(resolve_scoped_def(&defs, 1, 5, 0), Some(2));
    assert_eq!(resolve_scoped_def(&defs, 2, 0, 0), Some(3));
    assert_eq!(resolve_scoped_def(&defs, 2, 1, 0), None);
    assert_eq!(resolve_scoped_def(&defs, 9, 7, 3), None);
    assert_eq!(resolve_scoped_def(&[], 1, 0, 0), None);

    let tie = [
        ScopedDef {
            symbol_id: 7,
            def_block: 1,
            def_offset: 1,
            scope_end_block: Some(3),
        },
        ScopedDef {
            symbol_id: 7,
            def_block: 1,
            def_offset: 1,
            scope_end_block: None,
        },
    ];
    assert_eq!(resolve_scoped_def(&tie, 7, 2, 0), Some(0));
}

#[test]
fn edge_cite_tier_mapping() {
    assert_eq!(cite_tier(CiteSignal::OwnPaper), CiteTier::Primary);
    assert_eq!(cite_tier(CiteSignal::CitedByUser), CiteTier::Primary);
    assert_eq!(cite_tier(CiteSignal::Saved), CiteTier::Familiar);
    assert_eq!(cite_tier(CiteSignal::Visited), CiteTier::Familiar);
    assert_eq!(
        cite_tier(CiteSignal::Reencountered { count: 0 }),
        CiteTier::Unexplored
    );
    assert_eq!(
        cite_tier(CiteSignal::Reencountered { count: 1 }),
        CiteTier::Unexplored
    );
    assert_eq!(
        cite_tier(CiteSignal::Reencountered { count: 2 }),
        CiteTier::Recurring
    );
    assert_eq!(
        cite_tier(CiteSignal::Reencountered { count: 99 }),
        CiteTier::Recurring
    );
    assert_eq!(cite_tier(CiteSignal::Unexplored), CiteTier::Unexplored);
    assert_eq!(CiteSignal::Saved.tier(), CiteTier::Familiar);
}

#[test]
fn edge_nonzero_origin_and_sanitized_negative_lengths() {
    let cfg = GlossConfig {
        margin_gap: SubPx(-256),
        interline_pad: SubPx(-256),
        max_margin_drift: SubPx(-256),
        anim_duration: Millis(0),
        ..GlossConfig::default()
    };
    let blocks = vec![
        BaseBlockSpan::new(
            BlockId(0),
            BaseY(SubPx::from_px(10)),
            SubPx::from_px(50),
        ),
        BaseBlockSpan::new(
            BlockId(1),
            BaseY(SubPx::from_px(60)),
            SubPx::from_px(30),
        ),
    ];
    let mut state = GlossState::new();
    let _ = state.commit(
        &blocks,
        &cfg,
        open_op(
            0,
            0,
            None,
            GradientStage::Preview,
            SubPx(-512),
            PlacementPreference::ForceInterline,
        ),
        None,
    );
    let layout = state.layout(&blocks, &cfg);
    assert_eq!(
        layout.expanded_blocks()[0].y0,
        ExpandedY(SubPx::from_px(10))
    );
    assert_eq!(
        layout.base_to_expanded(BaseY(SubPx::from_px(10))),
        ExpandedY(SubPx::from_px(10))
    );
    assert_eq!(
        layout.base_to_expanded(BaseY(SubPx::from_px(60))),
        ExpandedY(SubPx::from_px(60))
    );
    assert_eq!(
        layout.expanded_to_base(ExpandedY(SubPx::from_px(60))),
        GlossHit::Block {
            block_index: 1,
            base_y: BaseY(SubPx::from_px(60)),
        }
    );
    assert_eq!(layout.total_expanded_h(), SubPx::from_px(90));
    assert!(layout.expanded_to_base(ExpandedY(SubPx::from_px(5))) == GlossHit::OutOfBounds);
    assert!(layout.expanded_to_base(ExpandedY(SubPx::from_px(90))) == GlossHit::OutOfBounds);

}
