use core_units::{
    BPS_ONE, BaseY, BlockId, Bps, ExpandedY, GlossId, Millis, SUBPX_PER_PX, SubPx,
};

use crate::{
    BaseBlockSpan, GlossConfig, GlossEntry, GlossHit, GlossOp, GlossState, GradientStage,
    MAX_UNRAVEL_DEPTH, PlacementPreference, ResolvedPlacement, UnravelResult,
};

fn synthetic_entry(
    id: u32,
    anchor_block: usize,
    depth: u8,
    content_height: SubPx,
    preference: PlacementPreference,
    bps: Bps,
) -> GlossEntry {
    GlossEntry {
        id: GlossId(id),
        anchor_block,
        parent: None,
        depth,
        stage: GradientStage::Preview,
        content_height,
        preference,
        from_bps: bps,
        current_bps: bps,
        target_bps: bps,
        elapsed: Millis(0),
    }
}

fn fixed_cfg() -> GlossConfig {
    GlossConfig {
        margin_width: SubPx(280 * SUBPX_PER_PX),
        min_margin_width: SubPx(200 * SUBPX_PER_PX),
        margin_gap: SubPx(256),
        interline_pad: SubPx(256),
        max_margin_drift: SubPx(4096),
        anim_duration: Millis(220),
    }
}

#[kani::proof]
#[kani::unwind(6)]
fn kani_interline_layout_no_overflow_or_panic() {
    let h0: i64 = kani::any();
    let h1: i64 = kani::any();
    kani::assume((0..=2048).contains(&h0));
    kani::assume((0..=2048).contains(&h1));

    let blocks = [
        BaseBlockSpan::new(BlockId(0), BaseY(SubPx(0)), SubPx(h0)),
        BaseBlockSpan::new(BlockId(1), BaseY(SubPx(h0)), SubPx(h1)),
    ];

    let content: i64 = kani::any();
    kani::assume((0..=2048).contains(&content));
    let bps_raw: u16 = kani::any();
    kani::assume(bps_raw <= BPS_ONE.0);

    let entries = [synthetic_entry(
        0,
        0,
        0,
        SubPx(content),
        PlacementPreference::ForceInterline,
        Bps(bps_raw),
    )];
    let cfg = GlossConfig {
        interline_pad: SubPx(1024),
        anim_duration: Millis(220),
        ..fixed_cfg()
    };

    let mut state = GlossState::with_capacity(1);
    state.entries.push(entries[0]);
    let layout = state.layout(&blocks, &cfg);

    match layout.expanded_blocks() {
        [b0, b1] => {
            assert_eq!(b0.id, BlockId(0));
            assert_eq!(b1.id, BlockId(1));
            assert_eq!(b0.height, SubPx(h0));
            assert_eq!(b1.height, SubPx(h1));
            assert!(b0.y0.0.0 >= 0);
            assert!(b1.y0.0 >= b0.y0.0);
        }
        _ => panic!("expected two expanded blocks"),
    }
    assert!(layout.total_expanded_h().0 >= 0);

    let y_raw: i64 = kani::any();
    kani::assume((0..=8192).contains(&y_raw));
    let y = BaseY(SubPx(y_raw));
    let ey = layout.base_to_expanded(y);
    assert!(ey.0.0 >= y_raw);
}

#[kani::proof]
#[kani::unwind(8)]
fn kani_block_roundtrip_exact() {
    let h0: i64 = kani::any();
    let h1: i64 = kani::any();
    kani::assume((1..=1024).contains(&h0));
    kani::assume((1..=1024).contains(&h1));
    let total = h0 + h1;

    let blocks = [
        BaseBlockSpan::new(BlockId(0), BaseY(SubPx(0)), SubPx(h0)),
        BaseBlockSpan::new(BlockId(1), BaseY(SubPx(h0)), SubPx(h1)),
    ];

    let c0: i64 = kani::any();
    let c1: i64 = kani::any();
    kani::assume((0..=1024).contains(&c0));
    kani::assume((0..=1024).contains(&c1));

    let entries = [
        synthetic_entry(
            0,
            0,
            0,
            SubPx(c0),
            PlacementPreference::ForceInterline,
            BPS_ONE,
        ),
        synthetic_entry(
            1,
            0,
            0,
            SubPx(c1),
            PlacementPreference::ForceInterline,
            BPS_ONE,
        ),
    ];
    let cfg = fixed_cfg();

    let mut state = GlossState::with_capacity(2);
    state.entries.push(entries[0]);
    state.entries.push(entries[1]);
    let layout = state.layout(&blocks, &cfg);

    let y_raw: i64 = kani::any();
    kani::assume(y_raw >= 0);
    kani::assume(y_raw < total);
    let by = BaseY(SubPx(y_raw));
    let ey = layout.base_to_expanded(by);
    let expected_block = if y_raw < h0 { 0 } else { 1 };

    match layout.expanded_to_base(ey) {
        GlossHit::Block {
            block_index,
            base_y,
        } => {
            assert_eq!(base_y, by);
            assert_eq!(block_index, expected_block);
        }
        _ => panic!("expected exact block hit"),
    }
}

#[kani::proof]
#[kani::unwind(7)]
fn kani_margin_slots_non_overlapping() {
    let h0: i64 = kani::any();
    let h1: i64 = kani::any();
    kani::assume((1..=1024).contains(&h0));
    kani::assume((1..=1024).contains(&h1));

    let blocks = [
        BaseBlockSpan::new(BlockId(0), BaseY(SubPx(0)), SubPx(h0)),
        BaseBlockSpan::new(BlockId(1), BaseY(SubPx(h0)), SubPx(h1)),
    ];

    let c0: i64 = kani::any();
    let c1: i64 = kani::any();
    kani::assume((0..=1024).contains(&c0));
    kani::assume((0..=1024).contains(&c1));

    let gap: i64 = kani::any();
    let drift: i64 = kani::any();
    kani::assume((0..=1024).contains(&gap));
    kani::assume((0..=4096).contains(&drift));

    let cfg = GlossConfig {
        margin_gap: SubPx(gap),
        max_margin_drift: SubPx(drift),
        ..fixed_cfg()
    };

    let mut state = GlossState::with_capacity(2);
    state.entries.push(synthetic_entry(
        0,
        0,
        0,
        SubPx(c0),
        PlacementPreference::ForceMargin,
        BPS_ONE,
    ));
    state.entries.push(synthetic_entry(
        1,
        0,
        0,
        SubPx(c1),
        PlacementPreference::ForceMargin,
        BPS_ONE,
    ));

    let layout = state.layout(&blocks, &cfg);

    let pa = layout.placement_for(GlossId(0));
    let pb = layout.placement_for(GlossId(1));

    match pa {
        Some(ResolvedPlacement::Margin {
            y0: ya,
            height: ha,
        }) => {
            assert!(ya.0.0 >= 0);
            assert!(ha.0 >= 0 && ha.0 <= c0);
            let cursor = (ya.0.0 as i128) + (ha.0 as i128) + (gap as i128);
            match pb {
                Some(ResolvedPlacement::Margin { y0: yb, .. }) => {
                    assert!((yb.0.0 as i128) >= cursor);
                    let drift_b = (yb.0.0 as i128) - (ya.0.0 as i128);
                    assert!(drift_b <= drift as i128);
                }
                Some(ResolvedPlacement::Interline { y0: yi, height: hi }) => {
                    assert_eq!(yi, ExpandedY(SubPx(h0)));
                    assert_eq!(hi, SubPx(c1.saturating_add(256)));
                    assert!(cursor > drift as i128);
                }
                _ => panic!("second margin gloss must demote cleanly to interline"),
            }
        }
        _ => panic!("first margin-eligible gloss must be placed in margin"),
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn kani_unravel_depth_and_prune_sound() {
    let blocks = [
        BaseBlockSpan::new(BlockId(0), BaseY(SubPx(0)), SubPx::from_px(100)),
        BaseBlockSpan::new(
            BlockId(1),
            BaseY(SubPx::from_px(100)),
            SubPx::from_px(100),
        ),
    ];
    let cfg = GlossConfig {
        margin_width: SubPx::from_px(280),
        min_margin_width: SubPx::from_px(200),
        margin_gap: SubPx::from_px(12),
        interline_pad: SubPx::from_px(8),
        max_margin_drift: SubPx::from_px(120),
        anim_duration: Millis(220),
    };

    let a0: usize = kani::any();
    let a1: usize = kani::any();
    kani::assume(a0 < 2);
    kani::assume(a1 < 2);

    let mut state = GlossState::with_capacity(2);
    state.entries.push(GlossEntry {
        id: GlossId(0),
        anchor_block: a0,
        parent: None,
        depth: MAX_UNRAVEL_DEPTH,
        stage: GradientStage::Unraveled,
        content_height: SubPx(1_024),
        preference: PlacementPreference::Auto,
        from_bps: BPS_ONE,
        current_bps: BPS_ONE,
        target_bps: BPS_ONE,
        elapsed: Millis(0),
    });
    state.entries.push(GlossEntry {
        id: GlossId(1),
        anchor_block: a1,
        parent: None,
        depth: 1,
        stage: GradientStage::Excerpt,
        content_height: SubPx(1_024),
        preference: PlacementPreference::Auto,
        from_bps: BPS_ONE,
        current_bps: BPS_ONE,
        target_bps: BPS_ONE,
        elapsed: Millis(0),
    });

    let attempt = state.commit(
        &blocks,
        &cfg,
        GlossOp::Open {
            id: GlossId(2),
            anchor_block: 0,
            parent: Some(GlossId(0)),
            stage: GradientStage::Unraveled,
            content_height: SubPx(1_024),
            preference: PlacementPreference::Auto,
        },
        None,
    );
    assert_eq!(attempt.result, UnravelResult::DepthLimitReached);

    match state.entries() {
        [e0, e1] => {
            assert_eq!(e0.id, GlossId(0));
            assert_eq!(e1.id, GlossId(1));
            assert_ne!(e0.id, e1.id);
            assert!(e0.depth <= MAX_UNRAVEL_DEPTH);
            assert!(e1.depth <= MAX_UNRAVEL_DEPTH);
            assert!(e0.anchor_block < 2);
            assert!(e1.anchor_block < 2);
        }
        _ => panic!("depth rejection must leave two active entries"),
    }

    let close = state.commit(&blocks, &cfg, GlossOp::Close(GlossId(0)), None);
    assert_eq!(close.result, UnravelResult::Applied);
    let still = state.step(Millis(500));
    assert!(!still);

    match state.entries() {
        [e] => {
            assert_eq!(e.id, GlossId(1));
            assert!(e.depth <= MAX_UNRAVEL_DEPTH);
            assert!(e.anchor_block < 2);
            assert_eq!(e.current_bps, BPS_ONE);
            assert_eq!(e.target_bps, BPS_ONE);
        }
        _ => panic!("in-place compaction must retain exactly one survivor"),
    }
}
