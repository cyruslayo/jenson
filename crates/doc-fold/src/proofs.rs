use core_units::{BPS_ONE, BlockId, Bps, ExpandedY, MAX_SUBPX, Millis, SUBPX_PER_PX, SubPx};

use crate::layout::{build_layout, compute_fold_metrics};
use crate::ops::FoldState;
use crate::types::{BlockSpan, FoldConfig, FoldEntry, SegmentKind};

#[kani::proof]
fn kani_fold_height_no_overflow_or_panic() {
    let raw: i64 = kani::any();
    let bps_raw: u16 = kani::any();
    // Use representative concrete viewport heights so CBMC sees constant divisors
    // rather than bit-blasting an unconstrained 128-bit symbolic divider.
    let vp_raw: i64 = if kani::any() {
        800 * SUBPX_PER_PX
    } else {
        400 * SUBPX_PER_PX
    };
    let min_h: i64 = kani::any();
    let thick: i64 = kani::any();
    let max_pages: u32 = kani::any();
    let cap_h: i64 = kani::any();

    kani::assume((0..=MAX_SUBPX).contains(&raw));
    kani::assume((0..=10_000 * SUBPX_PER_PX).contains(&min_h));
    kani::assume((0..=1_000 * SUBPX_PER_PX).contains(&thick));
    kani::assume(max_pages <= 16);
    kani::assume((0..=10_000 * SUBPX_PER_PX).contains(&cap_h));

    let cfg = FoldConfig {
        viewport_height: SubPx(vp_raw),
        min_fold_h: SubPx(min_h),
        page_thickness: SubPx(thick),
        max_visual_pages: max_pages,
        overflow_cap_h: SubPx(cap_h),
        anim_duration: Millis(220),
    };

    let m = compute_fold_metrics(SubPx(raw), Bps(bps_raw), &cfg);
    assert!(m.collapsed_h.0 >= 0 && m.collapsed_h.0 <= raw);
    assert!(m.screen_h.0 >= 0 && m.screen_h.0 <= raw);
    assert!(m.total_pages >= 1);
    assert!(m.visible_pages <= m.total_pages);
}

#[kani::proof]
#[kani::unwind(8)]
fn kani_canonical_merge_sound() {
    let n: usize = kani::any();
    kani::assume((1..=4).contains(&n));

    let s1: usize = kani::any();
    let e1: usize = kani::any();
    let b1: u16 = kani::any();
    let s2: usize = kani::any();
    let e2: usize = kani::any();
    let b2: u16 = kani::any();
    kani::assume(s1 < n && e1 < n && s1 <= e1);
    kani::assume(s2 < n && e2 < n && s2 <= e2);
    kani::assume(b1 <= BPS_ONE.0 && b2 <= BPS_ONE.0);

    let mut state = FoldState::new();
    let _ = state.canonical_insert_merge(s1, e1, Bps(b1), n, true);
    let _ = state.canonical_insert_merge(s2, e2, Bps(b2), n, true);

    let folds = state.folds();
    assert!(folds.len() <= 2);
    for (i, f) in folds.iter().enumerate() {
        assert!(f.start_block <= f.end_block);
        assert!(f.end_block < n);
        if i + 1 < folds.len() {
            assert!(f.end_block < folds[i + 1].start_block);
        }
    }
}

#[kani::proof]
#[kani::unwind(8)]
fn kani_focus_roundtrip_exact() {
    let h0: i64 = kani::any();
    let h1: i64 = kani::any();
    let h2: i64 = kani::any();
    kani::assume((1..=2_000 * SUBPX_PER_PX).contains(&h0));
    kani::assume((1..=2_000 * SUBPX_PER_PX).contains(&h1));
    kani::assume((1..=2_000 * SUBPX_PER_PX).contains(&h2));

    let blocks = [
        BlockSpan::new(BlockId(0), ExpandedY(SubPx(0)), SubPx(h0)),
        BlockSpan::new(BlockId(1), ExpandedY(SubPx(h0)), SubPx(h1)),
        BlockSpan::new(BlockId(2), ExpandedY(SubPx(h0 + h1)), SubPx(h2)),
    ];
    let folds = [FoldEntry::new_settled(
        core_units::FoldId(0),
        1,
        1,
        BPS_ONE,
    )];
    let cfg = FoldConfig::default();
    let layout = build_layout(&blocks, &folds, &cfg);

    let y: i64 = kani::any();
    let in_focus_0 = y >= 0 && y < h0;
    let in_focus_2 = y >= h0 + h1 && y < h0 + h1 + h2;
    kani::assume(in_focus_0 || in_focus_2);

    let ey = ExpandedY(SubPx(y));
    let sy = layout.expanded_to_screen(ey);
    match layout.screen_to_expanded(sy) {
        crate::types::HitResult::Focus { doc_y, .. } => {
            assert_eq!(doc_y, ey);
        }
        _ => panic!("expected exact Focus hit"),
    }
    let _ = SegmentKind::Focus {
        start_block: 0,
        end_block: 0,
    };
}

#[kani::proof]
#[kani::unwind(8)]
fn kani_monotonic_projection() {
    let h0: i64 = kani::any();
    // Pick fold height from 4 representative concrete regimes (zero, sub-min-fold,
    // 1-page, and multi-page) so CBMC avoids symbolic 128-bit division by `raw_h`.
    let h1: i64 = match kani::any::<u8>() % 4 {
        0 => 0,
        1 => 10 * SUBPX_PER_PX,
        2 => 400 * SUBPX_PER_PX,
        _ => 1_600 * SUBPX_PER_PX,
    };
    let h2: i64 = kani::any();
    let bps: u16 = kani::any();
    kani::assume((0..=2_000 * SUBPX_PER_PX).contains(&h0));
    kani::assume((0..=2_000 * SUBPX_PER_PX).contains(&h2));
    kani::assume(bps <= BPS_ONE.0);

    let total = h0 + h1 + h2;
    let blocks = [
        BlockSpan::new(BlockId(0), ExpandedY(SubPx(0)), SubPx(h0)),
        BlockSpan::new(BlockId(1), ExpandedY(SubPx(h0)), SubPx(h1)),
        BlockSpan::new(BlockId(2), ExpandedY(SubPx(h0 + h1)), SubPx(h2)),
    ];
    let folds = [FoldEntry::new_settled(
        core_units::FoldId(0),
        1,
        1,
        Bps(bps),
    )];
    let cfg = FoldConfig::default();
    let layout = build_layout(&blocks, &folds, &cfg);

    let y1: i64 = kani::any();
    let y2: i64 = kani::any();
    kani::assume(0 <= y1 && y1 <= y2 && y2 <= total);

    assert!(
        layout.expanded_to_screen(ExpandedY(SubPx(y1)))
            <= layout.expanded_to_screen(ExpandedY(SubPx(y2)))
    );
}
