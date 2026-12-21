use core_units::{Bps, Millis, SubPx};

use crate::{
    HARD_MIN_OPACITY_BPS, accumulate_edit_count, accumulate_read_ms, compute_edit_wear_bps,
    compute_read_wear_bps, compute_target_opacity, effective_floor_bps, project_scrollbar_mark,
};

#[kani::proof]
fn kani_opacity_legible_floor_always_holds() {
    let min_opacity_raw: u16 = kani::any();
    let modulation_strength_raw: u16 = kani::any();
    let saliency_raw: u16 = kani::any();
    let is_focused: bool = kani::any();

    let min_opacity_bps = Bps(min_opacity_raw);
    let modulation_strength_bps = Bps(modulation_strength_raw);
    let saliency_bps = Bps(saliency_raw);
    let result = compute_target_opacity(
        min_opacity_bps,
        modulation_strength_bps,
        saliency_bps,
        is_focused,
    );
    let floor = effective_floor_bps(min_opacity_bps);

    assert!(HARD_MIN_OPACITY_BPS <= floor.0);
    assert!(floor.0 <= 10_000);
    assert!(HARD_MIN_OPACITY_BPS <= result.0);
    assert!(floor.0 <= result.0);
    assert!(result.0 <= 10_000);
    if is_focused || modulation_strength_raw == 0 {
        assert_eq!(result.0, 10_000);
    }
    if min_opacity_raw >= 10_000 {
        assert_eq!(result.0, 10_000);
    }
    kani::cover!(
        result.0 == HARD_MIN_OPACITY_BPS,
        "reachable: hard minimum floor"
    );
    kani::cover!(result.0 == 10_000, "reachable: full contrast");
}

#[kani::proof]
#[kani::unwind(12)]
fn kani_wear_saturation_no_overflow() {
    let read_ms: u64 = kani::any();
    let dt_raw: u64 = kani::any();
    let dwell_saturation_ms: u64 = kani::any();
    let edit_count: u32 = kani::any();
    let edit_weight_bps: u16 = kani::any();

    let accumulated_ms = accumulate_read_ms(read_ms, Millis(dt_raw));
    assert!(accumulated_ms >= read_ms);
    assert!(accumulated_ms >= dt_raw);
    let read_wear = compute_read_wear_bps(accumulated_ms, Millis(dwell_saturation_ms));
    assert!(read_wear.0 <= 10_000);
    let saturation = if dwell_saturation_ms == 0 {
        1
    } else {
        dwell_saturation_ms
    };
    if accumulated_ms >= saturation {
        assert_eq!(read_wear.0, 10_000);
    }

    let edit_next = accumulate_edit_count(edit_count, 1);
    assert!(edit_next >= edit_count);
    let edit_wear_before = compute_edit_wear_bps(edit_count, Bps(edit_weight_bps));
    assert!(edit_wear_before.0 <= 10_000);
    let edit_wear_next = compute_edit_wear_bps(edit_next, Bps(edit_weight_bps));
    assert!(edit_wear_next.0 <= 10_000);
}

#[kani::proof]
fn kani_scrollbar_marks_in_bounds() {
    let y0: i64 = kani::any();
    let height: i64 = kani::any();
    let min_mark_h: i64 = kani::any();
    let total_doc_h = SubPx(1_048_576);
    let track_height = SubPx(4_096);

    let mark = project_scrollbar_mark(
        SubPx(y0),
        SubPx(height),
        total_doc_h,
        track_height,
        SubPx(min_mark_h),
    );
    assert!(mark.y0.0 >= 0);
    assert!(mark.height.0 >= 0);
    assert!(mark.height.0 <= track_height.0);
    assert!(mark.y0.0 + mark.height.0 <= track_height.0);
    kani::cover!(mark.y0.0 == 0 && mark.height.0 == 0, "reachable: zero mark");
    kani::cover!(
        mark.y0.0 + mark.height.0 == track_height.0,
        "reachable: track bottom"
    );
}
