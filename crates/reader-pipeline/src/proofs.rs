use alloc::vec::Vec;
use core_units::{BPS_ONE, BaseY, BlockId, ExpandedY, GlossId, Millis, ScreenY, SubPx};
use doc_fold::{BlockSpan, FoldConfig, FoldOp, FoldState};
use fluid_gloss::{
    BaseBlockSpan, GlossConfig, GlossOp, GlossState, GradientStage, PlacementPreference,
};

use crate::compose::{
    MarginCandidate, MarginStacker, absorb_block_spans, sort_margin_candidates,
};
use crate::state::PipelineLayout;
use crate::{PipelineConfig, PipelineHit, ScreenGlossPlacement};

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
