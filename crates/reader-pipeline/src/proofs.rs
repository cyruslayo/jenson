use alloc::vec::Vec;
use core_units::{BPS_ONE, BaseY, BlockId, Bps, ExpandedY, GlossId, Millis, ScreenY, SubPx};
use doc_fold::{BlockSpan, FoldConfig, FoldOp, FoldState};
use fluid_gloss::{
    BaseBlockSpan, GlossConfig, GlossOp, GlossState, GradientStage, PlacementPreference,
};
use read_wear::{HARD_MIN_OPACITY_BPS, WearConfig, WearOp};

use crate::compose::{
    AnchorClass, MarginCandidate, MarginStacker, absorb_block_spans, classify_resolved_anchor,
    sort_margin_candidates,
};
use crate::state::PipelineLayout;
use crate::{PipelineConfig, PipelineHit, PipelineOp, PipelineState, ScreenGlossPlacement};

fn instant_cfg() -> PipelineConfig {
    PipelineConfig {
        gloss: GlossConfig {
            anim_duration: Millis(0),
            interline_pad: SubPx(256),
            margin_gap: SubPx(256),
            max_margin_drift: SubPx(768),
            ..GlossConfig::default()
        },
        fold: FoldConfig {
            anim_duration: Millis(0),
            ..FoldConfig::default()
        },
        ..PipelineConfig::default()
    }
}

#[kani::proof]
#[kani::unwind(7)]
fn kani_absorbed_spans_contiguous() {
    let h0_raw: u16 = kani::any();
    let h1_raw: u16 = kani::any();
    let content_raw: u16 = kani::any();
    kani::assume(h0_raw <= 2048);
    kani::assume(h1_raw <= 2048);
    kani::assume(content_raw <= 2048);
    let h0 = h0_raw as i64;
    let h1 = h1_raw as i64;
    let content = content_raw as i64;

    let blocks = [
        BaseBlockSpan::new(BlockId(0), BaseY(SubPx(0)), SubPx(h0)),
        BaseBlockSpan::new(BlockId(1), BaseY(SubPx(h0)), SubPx(h1)),
    ];
    let cfg = instant_cfg();
    let mut gloss = GlossState::with_capacity(1);
    let _ = gloss.commit(
        &blocks,
        &cfg.gloss,
        GlossOp::Open {
            id: GlossId(0),
            anchor_block: 0,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx(content),
            preference: PlacementPreference::ForceInterline,
        },
        None,
    );

    let gloss_layout = gloss.layout(&blocks, &cfg.gloss);
    let total = gloss_layout.total_expanded_h();
    let absorbed = absorb_block_spans(&blocks, &gloss_layout);
    match absorbed.as_slice() {
        [s0, s1] => {
            assert_eq!(s0.id, BlockId(0));
            assert_eq!(s1.id, BlockId(1));
            assert!(s0.y0.0.0 >= 0);
            assert!(s0.height.0 >= 0);
            assert!(s1.height.0 >= 0);
            assert_eq!(s0.y0.0.0 + s0.height.0, s1.y0.0.0);
            assert_eq!(s1.y0.0.0 + s1.height.0, total.0);
            assert_eq!(s0.height.0 + s1.height.0, total.0);
            assert_eq!(s0.height, SubPx(h0 + content + 256));
            assert_eq!(s1.height, SubPx(h1));
        }
        _ => panic!("expected two absorbed spans"),
    }
}

#[kani::proof]
#[kani::unwind(6)]
fn kani_composed_focus_body_roundtrip_exact() {
    let blocks = [
        BaseBlockSpan::new(BlockId(0), BaseY(SubPx(0)), SubPx(512)),
        BaseBlockSpan::new(BlockId(1), BaseY(SubPx(512)), SubPx(16_384)),
        BaseBlockSpan::new(BlockId(2), BaseY(SubPx(16_896)), SubPx(512)),
    ];
    let cfg = instant_cfg();
    let mut gloss = GlossState::with_capacity(1);
    let _ = gloss.commit(
        &blocks,
        &cfg.gloss,
        GlossOp::Open {
            id: GlossId(0),
            anchor_block: 0,
            parent: None,
            stage: GradientStage::Preview,
            content_height: SubPx(256),
            preference: PlacementPreference::ForceInterline,
        },
        None,
    );
    let gloss_layout = gloss.layout(&blocks, &cfg.gloss);
    let absorbed = absorb_block_spans(&blocks, &gloss_layout);
    let mut fold = FoldState::with_capacity(1);
    let _ = fold.commit(
        &absorbed,
        &cfg.fold,
        FoldOp::CollapseRange {
            start: 1,
            end: 1,
            target_bps: BPS_ONE,
        },
        None,
    );
    let fold_layout = fold.layout(&absorbed, &cfg.fold);
    let layout = PipelineLayout {
        absorbed,
        gloss_layout,
        fold_layout,
        placements: Vec::new(),
        summaries: Vec::new(),
        block_styles: Vec::new(),
        scrollbar_marks: Vec::new(),
        highlights: Vec::new(),
        orphaned_anchors: Vec::new(),
    };

    let y_off: u16 = kani::any();
    kani::assume(y_off < 512);
    let y = BaseY(SubPx(16_896 + y_off as i64));
    let screen = layout.base_to_screen(y);
    match layout.screen_to_base(screen) {
        PipelineHit::BlockBody {
            block_index,
            base_y,
        } => {
            assert_eq!(block_index, 2);
            assert_eq!(base_y, y);
        }
        _ => panic!("expected exact Focus BlockBody hit"),
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn kani_screen_margin_cards_non_overlapping() {
    let c0_raw: u8 = kani::any();
    let c1_raw: u8 = kani::any();
    kani::assume(c0_raw <= 48);
    kani::assume(c1_raw <= 16);
    let c0 = (c0_raw as i64) * 8;
    let c1 = (c1_raw as i64) * 8;

    // Grounded collapsed fold between the upper anchor (block 0) and lower anchor (block 2).
    let absorbed = [
        BlockSpan::new(BlockId(0), ExpandedY(SubPx(0)), SubPx(0)),
        BlockSpan::new(BlockId(1), ExpandedY(SubPx(0)), SubPx(16_384)),
        BlockSpan::new(BlockId(2), ExpandedY(SubPx(16_384)), SubPx(0)),
    ];
    let mut fold = FoldState::with_capacity(1);
    let fold_cfg = FoldConfig {
        min_fold_h: SubPx(0),
        page_thickness: SubPx(0),
        max_visual_pages: 1,
        overflow_cap_h: SubPx(0),
        anim_duration: Millis(0),
        ..FoldConfig::default()
    };
    let _ = fold.commit(
        &absorbed,
        &fold_cfg,
        FoldOp::CollapseRange {
            start: 1,
            end: 1,
            target_bps: BPS_ONE,
        },
        None,
    );
    let fold_layout = fold.layout(&absorbed, &fold_cfg);
    let ideal_a = fold_layout.expanded_to_screen(ExpandedY(SubPx(0)));
    let ideal_b = fold_layout.expanded_to_screen(ExpandedY(SubPx(16_384)));
    assert_eq!(ideal_a, ScreenY(SubPx(0)));
    assert_eq!(ideal_b, ScreenY(SubPx(0)));

    let mut cands = [
        MarginCandidate {
            id: GlossId(0),
            anchor_block: 0,
            ideal_y: ideal_a,
            height: SubPx(c0),
        },
        MarginCandidate {
            id: GlossId(1),
            anchor_block: 2,
            ideal_y: ideal_b,
            height: SubPx(c1),
        },
    ];
    sort_margin_candidates(&mut cands);
    let mut stacker = MarginStacker::new(SubPx(0), SubPx(256));
    let first = stacker.place(cands[0]);
    let second = stacker.place(cands[1]);

    let ideal = ScreenY(SubPx(0));
    match (first, second) {
        (
            ScreenGlossPlacement::Margin {
                id: a_id,
                anchor_block: a_blk,
                y0: ya,
                height: ha,
            },
            ScreenGlossPlacement::Margin {
                id: b_id,
                anchor_block: b_blk,
                y0: yb,
                height: hb,
            },
        ) => {
            assert_eq!(a_id, GlossId(0));
            assert_eq!(a_blk, 0);
            assert_eq!(b_id, GlossId(1));
            assert_eq!(b_blk, 2);
            assert_eq!(ya, ideal);
            assert_eq!(ha, SubPx(c0));
            assert_eq!(hb, SubPx(c1));
            assert!(ya.0.0 + ha.0 <= yb.0.0);
            assert!(yb.0.0 >= ideal.0.0);
            assert!(yb.0.0 - ideal.0.0 <= 256);
        }
        (
            ScreenGlossPlacement::Margin {
                id: a_id,
                anchor_block: a_blk,
                y0: ya,
                height: ha,
            },
            ScreenGlossPlacement::DimOverlay {
                id: b_id,
                anchor_block: b_blk,
                anchor_y0,
                height: hb,
            },
        ) => {
            assert_eq!(a_id, GlossId(0));
            assert_eq!(a_blk, 0);
            assert_eq!(ya, ideal);
            assert_eq!(ha, SubPx(c0));
            assert_eq!(b_id, GlossId(1));
            assert_eq!(b_blk, 2);
            assert_eq!(anchor_y0, ideal);
            assert_eq!(hb, SubPx(c1));
            assert!(ha.0 > 256);
        }
        _ => panic!("expected Margin/Margin or Margin/DimOverlay placements"),
    }
}

fn account_anchor_class(class: AnchorClass) -> (u32, u32, u32, u32) {
    // (active, folded_in_slot_0, folded_in_slot_1, orphaned)
    match class {
        AnchorClass::Active => (1, 0, 0, 0),
        AnchorClass::Folded(0) => (0, 1, 0, 0),
        AnchorClass::Folded(1) => (0, 0, 1, 0),
        AnchorClass::Folded(_) => panic!("fold slot stays within two symbolic slots"),
        AnchorClass::Orphaned => (0, 0, 0, 1),
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn kani_anchor_partition_conservation() {
    let resolved0: bool = kani::any();
    let resolved1: bool = kani::any();
    let is_folded0: bool = kani::any();
    let is_folded1: bool = kani::any();
    let slot0_raw: bool = kani::any();
    let slot1_raw: bool = kani::any();
    let slot0 = slot0_raw as usize;
    let slot1 = slot1_raw as usize;

    let classes = [
        classify_resolved_anchor(resolved0, is_folded0, slot0),
        classify_resolved_anchor(resolved1, is_folded1, slot1),
    ];
    let (a0, f00, f01, o0) = account_anchor_class(classes[0]);
    let (a1, f10, f11, o1) = account_anchor_class(classes[1]);
    let active = a0 + a1;
    let folded = f00 + f01 + f10 + f11;
    let orphaned = o0 + o1;
    let total = 2u32;

    assert_eq!(active + folded + orphaned, total);
    assert_eq!(
        active,
        (resolved0 && !is_folded0) as u32 + (resolved1 && !is_folded1) as u32
    );
    assert_eq!(orphaned, (!resolved0) as u32 + (!resolved1) as u32);
    assert_eq!(
        folded,
        (resolved0 && is_folded0) as u32 + (resolved1 && is_folded1) as u32
    );

    if resolved0 && is_folded0 {
        assert!(!matches!(classes[0], AnchorClass::Active));
        assert!(matches!(classes[0], AnchorClass::Folded(_)));
    }
    if resolved1 && is_folded1 {
        assert!(!matches!(classes[1], AnchorClass::Active));
        assert!(matches!(classes[1], AnchorClass::Folded(_)));
    }
    assert!(!matches!(classes[0], AnchorClass::Active) || !is_folded0);
    assert!(!matches!(classes[1], AnchorClass::Active) || !is_folded1);

    kani::cover!(
        active > 0 && folded > 0 && orphaned > 0,
        "reachable: active, folded, and orphaned partitions"
    );
    kani::cover!(folded == 2, "reachable: both folded");
    kani::cover!(folded == 0 && orphaned == 2, "reachable: both orphaned");
}

#[kani::proof]
#[kani::unwind(12)]
fn kani_stage2_wear_preserves_screen_projection() {
    let saliency_raw: u16 = kani::any();
    let modulation_raw: u16 = kani::any();
    let is_focused: bool = kani::any();
    let y_off: u16 = kani::any();
    kani::assume(y_off < 5_120);

    let blocks = [
        BaseBlockSpan::new(BlockId(0), BaseY(SubPx(0)), SubPx(512)),
        BaseBlockSpan::new(BlockId(1), BaseY(SubPx(512)), SubPx(4_096)),
        BaseBlockSpan::new(BlockId(2), BaseY(SubPx(4_608)), SubPx(512)),
    ];
    let wear_cfg = WearConfig {
        fade_duration: Millis(0),
        ..WearConfig::default()
    };
    let mut cfg = instant_cfg();
    cfg.wear = wear_cfg;
    let mut state = PipelineState::new(3, wear_cfg);
    let before = state.layout(&blocks, &cfg);

    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetSaliency {
            block_index: 1,
            saliency_bps: Bps(saliency_raw),
        }),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetModulationStrength(Bps(modulation_raw))),
        None,
    );
    let _ = state.commit(
        &blocks,
        &cfg,
        PipelineOp::Wear(WearOp::SetFocus {
            block_index: if is_focused { Some(1) } else { None },
        }),
        None,
    );
    let after = state.layout(&blocks, &cfg);

    let y = BaseY(SubPx(y_off as i64));
    assert_eq!(after.base_to_screen(y), before.base_to_screen(y));

    let style0 = match after.block_style(0) {
        Some(style) => style,
        None => panic!("block 0 style must exist"),
    };
    let style1 = match after.block_style(1) {
        Some(style) => style,
        None => panic!("block 1 style must exist"),
    };
    let style2 = match after.block_style(2) {
        Some(style) => style,
        None => panic!("block 2 style must exist"),
    };
    assert!(style0.opacity_bps.0 >= HARD_MIN_OPACITY_BPS);
    assert!(style1.opacity_bps.0 >= HARD_MIN_OPACITY_BPS);
    assert!(style2.opacity_bps.0 >= HARD_MIN_OPACITY_BPS);
    assert!(style0.opacity_bps.0 <= 10_000);
    assert!(style1.opacity_bps.0 <= 10_000);
    assert!(style2.opacity_bps.0 <= 10_000);
    if is_focused {
        assert_eq!(style1.opacity_bps.0, 10_000);
    }

    kani::cover!(
        style1.opacity_bps.0 == HARD_MIN_OPACITY_BPS,
        "reachable: hard legible floor"
    );
    kani::cover!(
        style1.opacity_bps.0 == 10_000 && modulation_raw == 0,
        "reachable: paper-quiet contrast"
    );
}
