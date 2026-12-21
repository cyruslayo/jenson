use alloc::vec;
use alloc::vec::Vec;
use core_units::{BPS_ONE, BPS_ZERO, Bps, Millis, SubPx};

use crate::{
    HARD_MIN_OPACITY_BPS, SALIENCY_MARK_THRESHOLD_BPS, WearConfig, WearOp, WearState,
    accumulate_edit_count, accumulate_read_ms, compute_edit_wear_bps, compute_read_wear_bps,
    compute_target_opacity, effective_floor_bps, project_scrollbar_mark,
};

type OpSpec = (u8, u16, u16, u64);

fn px(v: i64) -> SubPx {
    SubPx(v * 256)
}

fn op_from_spec(spec: OpSpec, block_count: usize) -> WearOp {
    let (kind_raw, block_raw, bps_raw, amount_raw) = spec;
    let idx = if block_count == 0 {
        0
    } else {
        (block_raw as usize) % block_count
    };
    match kind_raw % 6 {
        0 => WearOp::SetSaliency {
            block_index: idx,
            saliency_bps: Bps(bps_raw),
        },
        1 => WearOp::RecordDwell {
            block_index: idx,
            dt: Millis(amount_raw),
        },
        2 => WearOp::RecordEdit {
            block_index: idx,
            count: amount_raw as u32,
        },
        3 => WearOp::SetFocus {
            block_index: if bps_raw % 5 == 0 { None } else { Some(idx) },
        },
        4 => WearOp::SetModulationStrength(Bps(bps_raw)),
        _ => WearOp::ResetWear,
    }
}

fn check_styles(state: &WearState, n: usize, floor: Bps) {
    let styles = state.styles();
    assert_eq!(styles.len(), n);
    for (i, style) in styles.iter().enumerate() {
        assert_eq!(style.block_index, i);
        assert!(style.opacity_bps.0 >= HARD_MIN_OPACITY_BPS);
        assert!(style.opacity_bps.0 >= floor.0);
        assert!(style.opacity_bps.0 <= 10_000);
        assert!(style.read_wear_bps.0 <= 10_000);
        assert!(style.edit_wear_bps.0 <= 10_000);
    }
}

fn settle(state: &mut WearState, step_ms: u64, max_steps: u32) {
    for _ in 0..max_steps {
        if !state.step(Millis(step_ms)) {
            return;
        }
    }
    panic!("state failed to converge within {max_steps} steps");
}

// ---------------------------------------------------------------------------
// Required bolero::check! property tests (SPEC.md section 4)
// ---------------------------------------------------------------------------

#[test]
fn bolero_legible_floor_invariant() {
    bolero::check!()
        .with_type::<(u16, u16, u64, u16, u64, Vec<OpSpec>)>()
        .for_each(|(min_raw, mod_raw, dwell_raw, edit_raw, fade_raw, ops)| {
            let cfg = WearConfig {
                min_opacity_bps: Bps(*min_raw),
                modulation_strength_bps: Bps(*mod_raw),
                dwell_saturation_ms: Millis(*dwell_raw),
                edit_weight_bps: Bps(*edit_raw),
                fade_duration: Millis(*fade_raw),
            };
            let n = 1 + (ops.len() % 5);
            let mut state = WearState::new(n, cfg);
            let floor = effective_floor_bps(cfg.min_opacity_bps);
            assert!(HARD_MIN_OPACITY_BPS <= floor.0 && floor.0 <= 10_000);
            check_styles(&state, n, floor);
            for &spec in ops.iter().take(12) {
                let op = op_from_spec(spec, n);
                state.commit(op);
                check_styles(&state, n, floor);
                let _ = state.step(Millis((spec.3 % 50) + 1));
                check_styles(&state, n, floor);
            }
        });
}

#[test]
fn bolero_saliency_monotonicity() {
    bolero::check!()
        .with_type::<(u16, u16, u16, u16)>()
        .for_each(|(min_raw, mod_raw, sal_a_raw, sal_b_raw)| {
            let (a, b) = if sal_a_raw <= sal_b_raw {
                (*sal_a_raw, *sal_b_raw)
            } else {
                (*sal_b_raw, *sal_a_raw)
            };
            let min_bps = Bps(*min_raw);
            let strength = Bps(*mod_raw);
            let target_a = compute_target_opacity(min_bps, strength, Bps(a), false);
            let target_b = compute_target_opacity(min_bps, strength, Bps(b), false);
            assert!(target_a <= target_b);

            let cfg = WearConfig {
                min_opacity_bps: min_bps,
                modulation_strength_bps: strength,
                ..WearConfig::default()
            };
            let state = WearState::new(1, cfg);
            let prev_a = state.preview(&WearOp::SetSaliency {
                block_index: 0,
                saliency_bps: Bps(a),
            });
            let prev_b = state.preview(&WearOp::SetSaliency {
                block_index: 0,
                saliency_bps: Bps(b),
            });
            assert_eq!(prev_a[0].opacity_bps, target_a);
            assert_eq!(prev_b[0].opacity_bps, target_b);
            assert!(prev_a[0].opacity_bps <= prev_b[0].opacity_bps);
        });
}

#[test]
fn bolero_modulation_strength_monotonicity() {
    bolero::check!()
        .with_type::<(u16, u16, u16, u16)>()
        .for_each(|(min_raw, sal_raw, str_a_raw, str_b_raw)| {
            let (a, b) = if str_a_raw <= str_b_raw {
                (*str_a_raw, *str_b_raw)
            } else {
                (*str_b_raw, *str_a_raw)
            };
            let min_bps = Bps(*min_raw);
            let saliency = Bps(*sal_raw);
            let target_a = compute_target_opacity(min_bps, Bps(a), saliency, false);
            let target_b = compute_target_opacity(min_bps, Bps(b), saliency, false);
            assert!(target_a >= target_b);

            let cfg = WearConfig {
                min_opacity_bps: min_bps,
                modulation_strength_bps: Bps(0),
                ..WearConfig::default()
            };
            let mut state = WearState::new(1, cfg);
            state.commit(WearOp::SetSaliency {
                block_index: 0,
                saliency_bps: saliency,
            });
            let _ = state.step(Millis(1_000));
            let prev_a = state.preview(&WearOp::SetModulationStrength(Bps(a)));
            let prev_b = state.preview(&WearOp::SetModulationStrength(Bps(b)));
            assert_eq!(prev_a[0].opacity_bps, target_a);
            assert_eq!(prev_b[0].opacity_bps, target_b);
            assert!(prev_a[0].opacity_bps >= prev_b[0].opacity_bps);
        });
}

#[test]
fn bolero_focus_reveal_and_paper_quiet_reset() {
    bolero::check!()
        .with_type::<(u16, u16, u16, u64, Vec<OpSpec>)>()
        .for_each(|(min_raw, mod_raw, focus_raw, fade_raw, ops)| {
            let n = 1 + (ops.len() % 5);
            let k = (*focus_raw as usize) % n;
            let cfg = WearConfig {
                min_opacity_bps: Bps(*min_raw),
                modulation_strength_bps: Bps(*mod_raw),
                dwell_saturation_ms: Millis(30_000),
                edit_weight_bps: Bps(2_500),
                fade_duration: Millis(*fade_raw % 500),
            };
            let mut state = WearState::new(n, cfg);
            for &spec in ops.iter().take(8) {
                state.commit(op_from_spec(spec, n));
                let _ = state.step(Millis(37));
            }

            let pv = state.preview(&WearOp::SetFocus {
                block_index: Some(k),
            });
            assert_eq!(pv[k].opacity_bps, Bps(10_000));
            assert!(pv[k].is_revealed);
            state.commit(WearOp::SetFocus {
                block_index: Some(k),
            });
            assert_eq!(state.target_opacity_bps(k), Some(Bps(10_000)));
            settle(&mut state, 50, 100);
            let styles = state.styles();
            assert_eq!(styles[k].opacity_bps, Bps(10_000));
            assert!(styles[k].is_revealed);
            for (i, style) in styles.iter().enumerate() {
                assert_eq!(style.is_revealed, i == k);
            }

            let pv0 = state.preview(&WearOp::SetModulationStrength(Bps(0)));
            for style in &pv0 {
                assert_eq!(style.opacity_bps, Bps(10_000));
            }
            state.commit(WearOp::SetModulationStrength(Bps(0)));
            settle(&mut state, 50, 100);
            for style in state.styles() {
                assert_eq!(style.opacity_bps, Bps(10_000));
            }
        });
}

#[test]
fn bolero_wear_saturation_monotonicity_dwell() {
    bolero::check!()
        .with_type::<(u64, Vec<u64>)>()
        .for_each(|(sat_raw, dts)| {
            let cfg = WearConfig {
                dwell_saturation_ms: Millis(*sat_raw),
                edit_weight_bps: Bps(2_500),
                ..WearConfig::default()
            };
            let mut state = WearState::new(2, cfg);
            let mut prev = Bps(0);
            let mut acc_ms: u64 = 0;
            for &dt in dts.iter().take(10) {
                state.commit(WearOp::RecordDwell {
                    block_index: 0,
                    dt: Millis(dt),
                });
                acc_ms = acc_ms.saturating_add(dt);
                let styles = state.styles();
                let wear = styles[0].read_wear_bps;
                assert!(wear >= prev);
                assert!(wear.0 <= 10_000);
                let s = (*sat_raw).max(1);
                let expected =
                    Bps((((acc_ms as u128) * 10_000u128) / (s as u128)).min(10_000) as u16);
                assert_eq!(wear, expected);
                assert_eq!(compute_read_wear_bps(acc_ms, Millis(*sat_raw)), expected);
                if acc_ms >= s {
                    assert_eq!(wear, Bps(10_000));
                }
                assert_eq!(styles[1].read_wear_bps, Bps(0));
                prev = wear;
            }
        });
}

#[test]
fn bolero_wear_saturation_monotonicity_edit() {
    bolero::check!()
        .with_type::<(u16, Vec<u32>)>()
        .for_each(|(weight_raw, counts)| {
            let cfg = WearConfig {
                edit_weight_bps: Bps(*weight_raw),
                ..WearConfig::default()
            };
            let mut state = WearState::new(2, cfg);
            let mut prev = Bps(0);
            let mut acc_count: u32 = 0;
            for &count in counts.iter().take(10) {
                state.commit(WearOp::RecordEdit {
                    block_index: 0,
                    count,
                });
                acc_count = acc_count.saturating_add(count);
                let styles = state.styles();
                let wear = styles[0].edit_wear_bps;
                assert!(wear >= prev);
                assert!(wear.0 <= 10_000);
                let saturated = (acc_count as u128) * (*weight_raw as u128);
                let expected = Bps(saturated.min(10_000) as u16);
                assert_eq!(wear, expected);
                assert_eq!(compute_edit_wear_bps(acc_count, Bps(*weight_raw)), expected);
                if saturated >= 10_000 {
                    assert_eq!(wear, Bps(10_000));
                }
                assert_eq!(styles[1].edit_wear_bps, Bps(0));
                prev = wear;
            }
        });
}

#[test]
fn bolero_read_wear_matches_u128_oracle() {
    bolero::check!()
        .with_type::<(u64, u64)>()
        .for_each(|(read_raw, sat_raw)| {
            let s = (*sat_raw).max(1);
            let expected =
                Bps((((*read_raw as u128) * 10_000u128) / (s as u128)).min(10_000) as u16);
            assert_eq!(compute_read_wear_bps(*read_raw, Millis(*sat_raw)), expected);
            if *read_raw >= s {
                assert_eq!(expected, Bps(10_000));
            }
        });
}

#[test]
fn bolero_scrollbar_bounds_and_order() {
    bolero::check!()
        .with_type::<(Vec<u16>, u16, u16, Vec<OpSpec>)>()
        .for_each(|(heights_raw, track_raw, min_mark_raw, ops)| {
            if heights_raw.is_empty() {
                return;
            }
            let heights: Vec<u16> = heights_raw.iter().take(8).map(|h| (h % 400) + 1).collect();
            let n = heights.len();
            let mut spans = Vec::with_capacity(n);
            let mut y = 0i64;
            for &h in &heights {
                let h_sub = (h as i64) * 256;
                spans.push((SubPx(y), SubPx(h_sub)));
                y += h_sub;
            }
            let total = SubPx(y);
            let track = SubPx((((*track_raw % 600) as i64) + 1) * 256);
            let min_mark = SubPx((((*min_mark_raw % 40) as i64) + 1) * 256);
            let cfg = WearConfig {
                dwell_saturation_ms: Millis(30_000),
                edit_weight_bps: Bps(2_500),
                ..WearConfig::default()
            };
            let mut state = WearState::new(n, cfg);
            for &spec in ops.iter().take(12) {
                state.commit(op_from_spec(spec, n));
            }
            let styles = state.styles();
            let marks = state.scrollbar_marks(&spans, total, track, min_mark);
            let mut prev_y0 = 0i64;
            let mut prev_block: Option<usize> = None;
            for mark in &marks {
                assert!(mark.y0.0 >= 0);
                assert!(mark.height.0 >= 0);
                assert!(mark.y0.0 + mark.height.0 <= track.0);
                assert!(mark.height.0 >= min_mark.0.min(track.0));
                assert!(mark.read_wear_bps.0 <= 10_000);
                assert!(mark.edit_wear_bps.0 <= 10_000);
                if let Some(pb) = prev_block {
                    assert!(mark.block_index > pb);
                }
                assert!(mark.y0.0 >= prev_y0);
                prev_y0 = mark.y0.0;
                prev_block = Some(mark.block_index);
                let style = styles[mark.block_index];
                assert_eq!(mark.read_wear_bps, style.read_wear_bps);
                assert_eq!(mark.edit_wear_bps, style.edit_wear_bps);
                assert!(mark.read_wear_bps.0 > 0 || mark.edit_wear_bps.0 > 0);
            }
        });
}

#[test]
fn bolero_scrollbar_projection_never_exceeds_track() {
    bolero::check!()
        .with_type::<(i64, i64, i64)>()
        .for_each(|(y0, height, min_mark_h)| {
            let total = SubPx(1_000_000);
            let track = SubPx(16_384);
            let mark = project_scrollbar_mark(
                SubPx(*y0),
                SubPx(*height),
                total,
                track,
                SubPx(*min_mark_h),
            );
            assert!(mark.y0.0 >= 0);
            assert!(mark.height.0 >= 0);
            assert!(mark.height.0 <= track.0);
            assert!(mark.y0.0 + mark.height.0 <= track.0);
        });
}

#[test]
fn bolero_preview_purity_and_animation_convergence() {
    bolero::check!()
        .with_type::<(u16, u16, u64, u16, u64, Vec<OpSpec>, OpSpec)>()
        .for_each(
            |(min_raw, mod_raw, dwell_raw, edit_raw, fade_raw, ops, final_spec)| {
                let n = 1 + (ops.len() % 4);
                let cfg = WearConfig {
                    min_opacity_bps: Bps(*min_raw),
                    modulation_strength_bps: Bps(*mod_raw),
                    dwell_saturation_ms: Millis(*dwell_raw),
                    edit_weight_bps: Bps(*edit_raw),
                    fade_duration: Millis(*fade_raw % 400),
                };
                let mut state = WearState::new(n, cfg);
                for &spec in ops.iter().take(8) {
                    state.commit(op_from_spec(spec, n));
                    let _ = state.step(Millis((spec.3 % 60) + 1));
                }
                let snapshot = state.clone();
                let preview_ops = [
                    op_from_spec(*final_spec, n),
                    WearOp::SetFocus {
                        block_index: Some(0),
                    },
                    WearOp::SetFocus { block_index: None },
                    WearOp::ResetWear,
                    WearOp::SetModulationStrength(Bps(0)),
                    WearOp::SetSaliency {
                        block_index: 0,
                        saliency_bps: Bps(10_000),
                    },
                ];
                for op in &preview_ops {
                    let _ = state.preview(op);
                    assert!(state == snapshot, "preview must not mutate state");
                }

                let mut settled = snapshot.clone();
                let step_ms = 10u64;
                settle(&mut settled, step_ms, 50);
                for op in &preview_ops {
                    let preview_styles = settled.preview(op);
                    let mut committed = settled.clone();
                    committed.commit(*op);
                    settle(&mut committed, step_ms, 50);
                    assert_eq!(preview_styles, committed.styles());
                }

                let op = op_from_spec(*final_spec, n);
                state.commit(op);
                let floor = effective_floor_bps(cfg.min_opacity_bps);
                let mut steps = 0u32;
                loop {
                    check_styles(&state, n, floor);
                    let animating = state.step(Millis(step_ms));
                    steps += 1;
                    check_styles(&state, n, floor);
                    if !animating {
                        break;
                    }
                    assert!(steps < 100, "animation must converge in bounded steps");
                }
                assert!(!state.step(Millis(step_ms)));
                for i in 0..n {
                    assert_eq!(
                        state.current_opacity_bps(i),
                        state.target_opacity_bps(i),
                        "block {i} must settle at its target"
                    );
                }
                assert_eq!(
                    state.styles()[0].opacity_bps,
                    state.target_opacity_bps(0).unwrap()
                );
            },
        );
}

// ---------------------------------------------------------------------------
// Targeted edge-case unit tests
// ---------------------------------------------------------------------------

#[test]
fn edge_defaults_and_effective_floor_match_spec() {
    let cfg = WearConfig::default();
    assert_eq!(cfg.min_opacity_bps, Bps(3_500));
    assert_eq!(cfg.modulation_strength_bps, Bps(0));
    assert_eq!(cfg.dwell_saturation_ms, Millis(30_000));
    assert_eq!(cfg.edit_weight_bps, Bps(2_500));
    assert_eq!(cfg.fade_duration, Millis(180));
    assert_eq!(HARD_MIN_OPACITY_BPS, 2_500);
    assert_eq!(SALIENCY_MARK_THRESHOLD_BPS, Bps(10_001));

    assert_eq!(effective_floor_bps(Bps(0)), Bps(2_500));
    assert_eq!(effective_floor_bps(Bps(2_499)), Bps(2_500));
    assert_eq!(effective_floor_bps(Bps(2_500)), Bps(2_500));
    assert_eq!(effective_floor_bps(Bps(3_500)), Bps(3_500));
    assert_eq!(effective_floor_bps(Bps(10_000)), Bps(10_000));
    assert_eq!(effective_floor_bps(Bps(60_000)), Bps(10_000));
}

#[test]
fn edge_idle_timeout_gating_and_zero_wear_baseline() {
    let mut state = WearState::new(3, WearConfig::default());
    assert_eq!(state.block_count(), 3);
    for style in state.styles() {
        assert_eq!(style.opacity_bps, Bps(10_000));
        assert_eq!(style.read_wear_bps, BPS_ZERO);
        assert_eq!(style.edit_wear_bps, BPS_ZERO);
        assert!(!style.is_revealed);
    }
    assert!(
        state
            .scrollbar_marks(
                &[(px(0), px(50)), (px(50), px(50)), (px(100), px(50))],
                px(150),
                px(100),
                px(4)
            )
            .is_empty()
    );

    // Saliency, focus, and modulation changes never accumulate wear on idle blocks.
    state.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(10_000),
    });
    state.commit(WearOp::SetModulationStrength(Bps(10_000)));
    state.commit(WearOp::SetFocus {
        block_index: Some(1),
    });
    for style in state.styles() {
        assert_eq!(style.read_wear_bps, BPS_ZERO);
        assert_eq!(style.edit_wear_bps, BPS_ZERO);
    }

    // Zero-duration dwell is gated out; dwell on one block never warms neighbors.
    state.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(0),
    });
    assert_eq!(state.styles()[0].read_wear_bps, BPS_ZERO);
    state.commit(WearOp::RecordDwell {
        block_index: 1,
        dt: Millis(1_000),
    });
    assert_eq!(state.styles()[1].read_wear_bps, Bps(333));
    assert_eq!(state.styles()[0].read_wear_bps, BPS_ZERO);
    assert_eq!(state.styles()[2].read_wear_bps, BPS_ZERO);
    state.commit(WearOp::RecordEdit {
        block_index: 2,
        count: 1,
    });
    assert_eq!(state.styles()[2].edit_wear_bps, Bps(2_500));
    assert_eq!(state.styles()[0].edit_wear_bps, BPS_ZERO);

    // dwell_saturation_ms = 0 is clamped to 1 ms.
    let mut zero_sat = WearState::new(
        1,
        WearConfig {
            dwell_saturation_ms: Millis(0),
            ..WearConfig::default()
        },
    );
    zero_sat.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(0),
    });
    assert_eq!(zero_sat.styles()[0].read_wear_bps, BPS_ZERO);
    zero_sat.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(1),
    });
    assert_eq!(zero_sat.styles()[0].read_wear_bps, Bps(10_000));
}

#[test]
fn edge_wear_saturation_and_normalization() {
    assert_eq!(compute_read_wear_bps(0, Millis(30_000)), BPS_ZERO);
    assert_eq!(compute_read_wear_bps(14_999, Millis(30_000)), Bps(4_999));
    assert_eq!(compute_read_wear_bps(15_000, Millis(30_000)), Bps(5_000));
    assert_eq!(compute_read_wear_bps(29_999, Millis(30_000)), Bps(9_999));
    assert_eq!(compute_read_wear_bps(30_000, Millis(30_000)), BPS_ONE);
    assert_eq!(compute_read_wear_bps(u64::MAX, Millis(30_000)), BPS_ONE);
    assert_eq!(
        compute_read_wear_bps(u64::MAX - 1, Millis(u64::MAX)),
        Bps(9_999)
    );
    assert_eq!(compute_read_wear_bps(u64::MAX, Millis(u64::MAX)), BPS_ONE);
    assert_eq!(compute_read_wear_bps(0, Millis(0)), BPS_ZERO);
    assert_eq!(compute_read_wear_bps(1, Millis(0)), BPS_ONE);

    assert_eq!(compute_edit_wear_bps(0, Bps(2_500)), BPS_ZERO);
    assert_eq!(compute_edit_wear_bps(1, Bps(2_500)), Bps(2_500));
    assert_eq!(compute_edit_wear_bps(3, Bps(2_500)), Bps(7_500));
    assert_eq!(compute_edit_wear_bps(4, Bps(2_500)), BPS_ONE);
    assert_eq!(compute_edit_wear_bps(1, Bps(10_001)), BPS_ONE);
    assert_eq!(compute_edit_wear_bps(u32::MAX, Bps(2_500)), BPS_ONE);
    assert_eq!(compute_edit_wear_bps(u32::MAX, Bps(u16::MAX)), BPS_ONE);

    assert_eq!(accumulate_read_ms(10, Millis(5)), 15);
    assert_eq!(accumulate_read_ms(u64::MAX, Millis(1)), u64::MAX);
    assert_eq!(accumulate_edit_count(3, 2), 5);
    assert_eq!(accumulate_edit_count(u32::MAX, 1), u32::MAX);

    let mut state = WearState::new(1, WearConfig::default());
    state.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(u64::MAX),
    });
    state.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(1),
    });
    assert_eq!(state.read_ms(0), Some(u64::MAX));
    assert_eq!(state.styles()[0].read_wear_bps, BPS_ONE);
    state.commit(WearOp::RecordEdit {
        block_index: 0,
        count: u32::MAX,
    });
    state.commit(WearOp::RecordEdit {
        block_index: 0,
        count: 1,
    });
    assert_eq!(state.edit_count(0), Some(u32::MAX));
    assert_eq!(state.styles()[0].edit_wear_bps, BPS_ONE);
}

#[test]
fn edge_gptsm_legible_contrast_floor() {
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(0), Bps(0), false),
        BPS_ONE
    );
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(10_000), Bps(0), false),
        Bps(3_500)
    );
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(10_000), Bps(5_000), false),
        Bps(6_750)
    );
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(10_000), Bps(10_000), false),
        BPS_ONE
    );
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(10_000), Bps(0), true),
        BPS_ONE
    );
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(0), Bps(0), true),
        BPS_ONE
    );
    assert_eq!(
        compute_target_opacity(Bps(0), Bps(10_000), Bps(0), false),
        Bps(2_500)
    );
    assert_eq!(
        compute_target_opacity(Bps(1_000), Bps(10_000), Bps(0), false),
        Bps(2_500)
    );
    assert_eq!(
        compute_target_opacity(Bps(5_000), Bps(10_000), Bps(0), false),
        Bps(5_000)
    );
    assert_eq!(
        compute_target_opacity(Bps(20_000), Bps(10_000), Bps(0), false),
        BPS_ONE
    );
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(u16::MAX), Bps(0), false),
        compute_target_opacity(Bps(3_500), Bps(10_000), Bps(0), false)
    );
    assert_eq!(
        compute_target_opacity(Bps(3_500), Bps(10_000), Bps(u16::MAX), false),
        BPS_ONE
    );

    let cfg = WearConfig {
        min_opacity_bps: Bps(3_500),
        modulation_strength_bps: Bps(10_000),
        fade_duration: Millis(180),
        ..WearConfig::default()
    };
    let mut state = WearState::new(3, cfg);
    state.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(1_000),
    });
    state.commit(WearOp::SetSaliency {
        block_index: 1,
        saliency_bps: Bps(5_000),
    });
    state.commit(WearOp::SetSaliency {
        block_index: 2,
        saliency_bps: Bps(10_000),
    });
    settle(&mut state, 30, 20);
    let styles = state.styles();
    assert_eq!(styles[0].opacity_bps, Bps(4_150));
    assert_eq!(styles[1].opacity_bps, Bps(6_750));
    assert_eq!(styles[2].opacity_bps, BPS_ONE);
}

#[test]
fn edge_anti_discard_reveal_reset_and_non_destructive_cycle() {
    let cfg = WearConfig {
        min_opacity_bps: Bps(3_500),
        modulation_strength_bps: Bps(10_000),
        fade_duration: Millis(180),
        ..WearConfig::default()
    };
    let mut state = WearState::new(3, cfg);
    state.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(1_000),
    });
    state.commit(WearOp::SetSaliency {
        block_index: 1,
        saliency_bps: Bps(5_000),
    });
    state.commit(WearOp::SetSaliency {
        block_index: 2,
        saliency_bps: Bps(10_000),
    });
    settle(&mut state, 30, 20);
    let base = state.styles();
    assert_eq!(base[0].opacity_bps, Bps(4_150));
    assert_eq!(base[1].opacity_bps, Bps(6_750));
    assert_eq!(base[2].opacity_bps, BPS_ONE);

    // Local reveal restores the focused low-saliency block without removing words.
    state.commit(WearOp::SetFocus {
        block_index: Some(0),
    });
    settle(&mut state, 30, 20);
    let focused = state.styles();
    assert_eq!(focused[0].opacity_bps, BPS_ONE);
    assert!(focused[0].is_revealed);
    assert_eq!(focused[1].opacity_bps, Bps(6_750));
    assert!(!focused[1].is_revealed);
    assert_eq!(focused[2].opacity_bps, BPS_ONE);

    // Hover/focus leaving animates back toward the modulated target, never below floor.
    state.commit(WearOp::SetFocus { block_index: None });
    let mut prev = focused[0].opacity_bps;
    for _ in 0..10 {
        let animating = state.step(Millis(20));
        let now = state.styles()[0].opacity_bps;
        assert!(now <= prev);
        assert!(now >= Bps(3_500));
        prev = now;
        if !animating {
            break;
        }
    }
    settle(&mut state, 30, 20);
    assert_eq!(state.styles()[0].opacity_bps, Bps(4_150));

    // Paper-quiet reset restores every block to 100% without losing saliency.
    state.commit(WearOp::SetModulationStrength(Bps(0)));
    settle(&mut state, 30, 20);
    for style in state.styles() {
        assert_eq!(style.opacity_bps, BPS_ONE);
    }
    state.commit(WearOp::SetModulationStrength(Bps(10_000)));
    settle(&mut state, 30, 20);
    let restored = state.styles();
    assert_eq!(restored[0].opacity_bps, Bps(4_150));
    assert_eq!(restored[1].opacity_bps, Bps(6_750));
    assert_eq!(restored[2].opacity_bps, BPS_ONE);

    // ResetWear clears wear counters while preserving saliency and modulation.
    state.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(30_000),
    });
    state.commit(WearOp::RecordEdit {
        block_index: 1,
        count: 2,
    });
    assert_eq!(state.styles()[0].read_wear_bps, BPS_ONE);
    assert_eq!(state.styles()[1].edit_wear_bps, Bps(5_000));
    state.commit(WearOp::ResetWear);
    let cleared = state.styles();
    assert_eq!(cleared[0].read_wear_bps, BPS_ZERO);
    assert_eq!(cleared[1].edit_wear_bps, BPS_ZERO);
    assert_eq!(cleared[0].opacity_bps, Bps(4_150));
    assert_eq!(cleared[1].opacity_bps, Bps(6_750));
    assert_eq!(cleared[2].opacity_bps, BPS_ONE);

    // Out-of-range operations and empty state are ignored safely.
    state.commit(WearOp::SetFocus {
        block_index: Some(99),
    });
    assert_eq!(state.focused_block(), None);
    state.commit(WearOp::SetSaliency {
        block_index: 99,
        saliency_bps: Bps(9_000),
    });
    state.commit(WearOp::RecordDwell {
        block_index: 99,
        dt: Millis(1_000),
    });
    state.commit(WearOp::RecordEdit {
        block_index: 99,
        count: 3,
    });
    let unchanged = state.styles();
    assert_eq!(unchanged[0].opacity_bps, Bps(4_150));

    let mut empty = WearState::new(0, WearConfig::default());
    empty.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(100),
    });
    empty.commit(WearOp::SetFocus {
        block_index: Some(0),
    });
    assert!(empty.styles().is_empty());
    assert!(!empty.step(Millis(10)));
    assert!(
        empty
            .scrollbar_marks(&[], px(100), px(50), px(2))
            .is_empty()
    );
    assert!(empty.high_interest_targets(Bps(0)).is_empty());
}

#[test]
fn edge_toggle_override_purity_and_preview() {
    let cfg = WearConfig {
        min_opacity_bps: Bps(3_500),
        modulation_strength_bps: Bps(0),
        fade_duration: Millis(180),
        ..WearConfig::default()
    };
    let mut state = WearState::new(2, cfg);
    state.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(1_000),
    });
    state.commit(WearOp::SetSaliency {
        block_index: 1,
        saliency_bps: Bps(10_000),
    });
    settle(&mut state, 30, 20);

    let before = state.clone();
    let preview = state.preview(&WearOp::SetModulationStrength(Bps(10_000)));
    assert!(state == before, "preview must be bit-for-bit pure");
    assert_eq!(preview[0].opacity_bps, Bps(4_150));
    assert_eq!(preview[1].opacity_bps, BPS_ONE);
    assert_eq!(state.styles()[0].opacity_bps, BPS_ONE);

    let focus_preview = state.preview(&WearOp::SetFocus {
        block_index: Some(0),
    });
    assert!(state == before);
    assert_eq!(focus_preview[0].opacity_bps, BPS_ONE);
    assert!(focus_preview[0].is_revealed);
    assert_eq!(state.focused_block(), None);

    let dwell_preview = state.preview(&WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(15_000),
    });
    assert!(state == before);
    assert_eq!(dwell_preview[0].read_wear_bps, Bps(5_000));
    assert_eq!(state.styles()[0].read_wear_bps, BPS_ZERO);

    let edit_preview = state.preview(&WearOp::RecordEdit {
        block_index: 1,
        count: 2,
    });
    assert!(state == before);
    assert_eq!(edit_preview[1].edit_wear_bps, Bps(5_000));
    assert_eq!(state.styles()[1].edit_wear_bps, BPS_ZERO);

    let reset_preview = state.preview(&WearOp::ResetWear);
    assert!(state == before);
    assert_eq!(reset_preview[0].read_wear_bps, BPS_ZERO);

    // Committing the same strength mid-flight is a bit-for-bit no-op.
    state.commit(WearOp::SetModulationStrength(Bps(10_000)));
    assert!(state.step(Millis(1)));
    let mid_flight = state.clone();
    state.commit(WearOp::SetModulationStrength(Bps(10_000)));
    assert!(state == mid_flight);
    settle(&mut state, 30, 20);
    let settled_now = state.clone();
    state.commit(WearOp::SetModulationStrength(Bps(10_000)));
    assert!(state == settled_now);
    assert!(!state.step(Millis(10)));

    // Toggling modulation off then on settles back to the same targets.
    state.commit(WearOp::SetModulationStrength(Bps(0)));
    settle(&mut state, 30, 20);
    state.commit(WearOp::SetModulationStrength(Bps(10_000)));
    settle(&mut state, 30, 20);
    assert_eq!(state.styles()[0].opacity_bps, Bps(4_150));
    assert_eq!(state.styles()[1].opacity_bps, BPS_ONE);
}

#[test]
fn edge_virtual_clock_transitions() {
    let cfg = WearConfig {
        min_opacity_bps: Bps(3_500),
        modulation_strength_bps: Bps(0),
        fade_duration: Millis(180),
        ..WearConfig::default()
    };
    let mut state = WearState::new(1, cfg);
    state.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(0),
    });
    state.commit(WearOp::SetModulationStrength(Bps(10_000)));
    assert_eq!(state.styles()[0].opacity_bps, BPS_ONE);
    assert_eq!(state.target_opacity_bps(0), Some(Bps(3_500)));

    // dt = 0 does not advance an in-flight transition.
    assert!(state.step(Millis(0)));
    assert_eq!(state.styles()[0].opacity_bps, BPS_ONE);

    // t = 50% => cubic ease-out eased = 8750 bps => 10_000 + (3500 - 10000)*8750/10000 = 4313.
    assert!(state.step(Millis(90)));
    assert_eq!(state.styles()[0].opacity_bps, Bps(4_313));
    assert!(state.styles()[0].opacity_bps >= Bps(3_500));

    // Remaining 90 ms completes the fade and reports settled.
    assert!(!state.step(Millis(90)));
    assert_eq!(state.styles()[0].opacity_bps, Bps(3_500));
    assert!(!state.step(Millis(90)));

    // Reveal animates monotonically upward to 10_000.
    state.commit(WearOp::SetFocus {
        block_index: Some(0),
    });
    let mut prev = state.styles()[0].opacity_bps;
    let mut saw_animating = false;
    for _ in 0..10 {
        let animating = state.step(Millis(20));
        let now = state.styles()[0].opacity_bps;
        assert!(now >= prev);
        assert!(now <= BPS_ONE);
        prev = now;
        if animating {
            saw_animating = true;
        } else {
            break;
        }
    }
    assert!(saw_animating);
    settle(&mut state, 30, 20);
    assert_eq!(state.styles()[0].opacity_bps, BPS_ONE);

    // Single huge dt converges immediately; zero fade snaps on commit.
    state.commit(WearOp::SetFocus { block_index: None });
    assert!(!state.step(Millis(u64::MAX)));
    assert_eq!(state.styles()[0].opacity_bps, Bps(3_500));

    let mut instant = WearState::new(
        1,
        WearConfig {
            min_opacity_bps: Bps(3_500),
            modulation_strength_bps: Bps(0),
            fade_duration: Millis(0),
            ..WearConfig::default()
        },
    );
    instant.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(0),
    });
    instant.commit(WearOp::SetModulationStrength(Bps(10_000)));
    assert_eq!(instant.styles()[0].opacity_bps, Bps(3_500));
    assert!(!instant.step(Millis(1)));
}

#[test]
fn edge_scrollbar_track_projection_bounds_and_normalization() {
    // 500 px document projected onto a 250 px track = exact 0.5 ratio.
    let spans = [
        (px(0), px(100)),
        (px(100), px(200)),
        (px(300), px(50)),
        (px(350), px(150)),
    ];
    let cfg = WearConfig::default();
    let mut state = WearState::new(4, cfg);
    state.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(10_000),
    });
    state.commit(WearOp::RecordDwell {
        block_index: 1,
        dt: Millis(15_000),
    });
    state.commit(WearOp::RecordEdit {
        block_index: 2,
        count: 1,
    });
    // Default threshold is above 10_000, so unworn saliency block 0 emits no tick.
    let marks = state.scrollbar_marks(&spans, px(500), px(250), px(4));
    assert_eq!(marks.len(), 2);
    assert_eq!(marks[0].block_index, 1);
    assert_eq!(marks[0].y0, px(50));
    assert_eq!(marks[0].height, px(100));
    assert_eq!(marks[0].read_wear_bps, Bps(5_000));
    assert_eq!(marks[0].edit_wear_bps, BPS_ZERO);
    assert_eq!(marks[1].block_index, 2);
    assert_eq!(marks[1].y0, px(150));
    assert_eq!(marks[1].height, px(25));
    assert_eq!(marks[1].read_wear_bps, BPS_ZERO);
    assert_eq!(marks[1].edit_wear_bps, Bps(2_500));

    // Minimum mark height and bottom-edge clamping when blocks overflow the track.
    let min_mark = px(10);
    let small = project_scrollbar_mark(px(0), px(5), px(500), px(250), min_mark);
    assert_eq!(
        small,
        crate::MarkSpan {
            y0: px(0),
            height: min_mark
        }
    );
    let tall = project_scrollbar_mark(px(450), px(400), px(500), px(250), px(4));
    assert_eq!(tall.height, px(200));
    assert_eq!(tall.y0, px(50));
    assert!(tall.y0.0 >= 0 && tall.y0.0 + tall.height.0 <= px(250).0);
    let oversized_min = project_scrollbar_mark(px(100), px(10), px(500), px(20), px(100));
    assert_eq!(oversized_min.height, px(20));
    assert_eq!(oversized_min.y0, px(0));
    let negative = project_scrollbar_mark(SubPx(-999), SubPx(-50), px(500), px(250), SubPx(-5));
    assert!(negative.y0.0 >= 0 && negative.y0.0 + negative.height.0 <= px(250).0);

    // Degenerate tracks emit no marks.
    assert!(
        state
            .scrollbar_marks(&spans, SubPx(0), px(250), px(4))
            .is_empty()
    );
    assert!(
        state
            .scrollbar_marks(&spans, px(500), SubPx(0), px(4))
            .is_empty()
    );
    assert!(
        state
            .scrollbar_marks(&spans, SubPx(-1), px(250), px(4))
            .is_empty()
    );
    assert!(
        state
            .scrollbar_marks(&spans, px(500), SubPx(-1), px(4))
            .is_empty()
    );

    // Explicit saliency threshold can opt in saliency-only marks.
    let sal_marks =
        state.scrollbar_marks_with_threshold(&spans, px(500), px(250), px(4), Bps(5_000));
    assert_eq!(sal_marks.len(), 3);
    assert_eq!(sal_marks[0].block_index, 0);
    assert_eq!(sal_marks[0].read_wear_bps, BPS_ZERO);
    assert_eq!(sal_marks[0].edit_wear_bps, BPS_ZERO);
    assert!(
        state
            .scrollbar_marks_with_threshold(&spans, px(500), px(250), px(4), Bps(10_000))
            .len()
            == 3
    );
    assert!(
        state
            .scrollbar_marks_with_threshold(
                &spans,
                px(500),
                px(250),
                px(4),
                SALIENCY_MARK_THRESHOLD_BPS
            )
            .len()
            == 2
    );

    // high_interest_targets checks max(saliency, read_wear, edit_wear) in ascending order.
    let mut hi = WearState::new(4, WearConfig::default());
    hi.commit(WearOp::SetSaliency {
        block_index: 0,
        saliency_bps: Bps(4_000),
    });
    hi.commit(WearOp::RecordDwell {
        block_index: 1,
        dt: Millis(15_000),
    });
    hi.commit(WearOp::RecordEdit {
        block_index: 3,
        count: 4,
    });
    assert_eq!(hi.high_interest_targets(Bps(4_000)), vec![0, 1, 3]);
    assert_eq!(hi.high_interest_targets(Bps(5_000)), vec![1, 3]);
    assert_eq!(hi.high_interest_targets(Bps(10_001)), Vec::<usize>::new());
    assert_eq!(hi.high_interest_targets(Bps(0)), vec![0, 1, 2, 3]);
}

#[test]
fn edge_scrollbar_marks_category_separation_and_reset() {
    let mut state = WearState::new(3, WearConfig::default());
    let spans = [(px(0), px(100)), (px(100), px(100)), (px(200), px(100))];
    state.commit(WearOp::RecordDwell {
        block_index: 0,
        dt: Millis(6_000),
    });
    state.commit(WearOp::RecordEdit {
        block_index: 1,
        count: 1,
    });
    state.commit(WearOp::RecordDwell {
        block_index: 2,
        dt: Millis(30_000),
    });
    state.commit(WearOp::RecordEdit {
        block_index: 2,
        count: 2,
    });
    state.commit(WearOp::SetSaliency {
        block_index: 1,
        saliency_bps: Bps(9_999),
    });
    let marks = state.scrollbar_marks(&spans, px(300), px(150), px(3));
    assert_eq!(marks.len(), 3);
    assert_eq!(
        (
            marks[0].block_index,
            marks[0].read_wear_bps,
            marks[0].edit_wear_bps
        ),
        (0, Bps(2_000), Bps(0))
    );
    assert_eq!(
        (
            marks[1].block_index,
            marks[1].read_wear_bps,
            marks[1].edit_wear_bps
        ),
        (1, Bps(0), Bps(2_500))
    );
    assert_eq!(
        (
            marks[2].block_index,
            marks[2].read_wear_bps,
            marks[2].edit_wear_bps
        ),
        (2, Bps(10_000), Bps(5_000))
    );
    assert_eq!(marks[0].y0, px(0));
    assert_eq!(marks[1].y0, px(50));
    assert_eq!(marks[2].y0, px(100));

    state.commit(WearOp::ResetWear);
    assert!(
        state
            .scrollbar_marks(&spans, px(300), px(150), px(3))
            .is_empty()
    );
    assert_eq!(state.saliency_bps(1), Some(Bps(9_999)));
}
