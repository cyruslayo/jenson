use core_units::{Bps, Millis, SubPx};

use crate::types::{HARD_MIN_OPACITY_BPS, MAX_BPS, MarkSpan};

/// Clamp a configured minimum opacity into the hard legibility floor range.
#[inline]
pub fn effective_floor_bps(min_opacity_bps: Bps) -> Bps {
    if min_opacity_bps.0 < HARD_MIN_OPACITY_BPS {
        Bps(HARD_MIN_OPACITY_BPS)
    } else if min_opacity_bps.0 > MAX_BPS {
        Bps(MAX_BPS)
    } else {
        min_opacity_bps
    }
}

/// GP-TSM target opacity for one block in pure fixed-point basis points.
///
/// A focused/hovered block (or any block while modulation strength is zero) resolves to
/// full contrast (`10_000`). Otherwise saliency interpolates between the effective
/// legibility floor and full contrast, then global strength blends from full contrast
/// toward that modulated value.
#[inline]
pub fn compute_target_opacity(
    min_opacity_bps: Bps,
    modulation_strength_bps: Bps,
    saliency_bps: Bps,
    is_focused: bool,
) -> Bps {
    let floor = effective_floor_bps(min_opacity_bps);
    if is_focused || modulation_strength_bps.0 == 0 {
        return Bps(MAX_BPS);
    }
    let strength = if modulation_strength_bps.0 > MAX_BPS {
        MAX_BPS
    } else {
        modulation_strength_bps.0
    } as u32;
    let saliency = if saliency_bps.0 > MAX_BPS {
        MAX_BPS
    } else {
        saliency_bps.0
    } as u32;
    let floor_raw = floor.0 as u32;
    let full_scale = MAX_BPS as u32;
    let full_mod = floor_raw + ((full_scale - floor_raw) * saliency) / full_scale;
    let target = full_scale - ((full_scale - full_mod) * strength) / full_scale;
    Bps(target as u16)
}

/// Saturating dwell accumulation on the virtual clock.
#[inline]
pub fn accumulate_read_ms(read_ms: u64, dt: Millis) -> u64 {
    read_ms.saturating_add(dt.0)
}

/// Saturating edit/annotation count accumulation.
#[inline]
pub fn accumulate_edit_count(edit_count: u32, count: u32) -> u32 {
    edit_count.saturating_add(count)
}

/// Normalized read-wear patina in basis points (`0..=10_000`).
pub fn compute_read_wear_bps(read_ms: u64, dwell_saturation_ms: Millis) -> Bps {
    let saturation = if dwell_saturation_ms.0 == 0 {
        1
    } else {
        dwell_saturation_ms.0
    };
    if read_ms >= saturation {
        return Bps(MAX_BPS);
    }
    Bps(scaled_ratio_below_one(read_ms, saturation))
}

/// Exact `floor(numerator * 10_000 / denominator)` for `numerator < denominator`
/// without division: four decimal long-division digits, each extracted with nine
/// branchless conditional subtractions (<= 9 per digit because `remainder < divisor`
/// before the multiply by ten).
fn scaled_ratio_below_one(numerator: u64, denominator: u64) -> u16 {
    let divisor = denominator as u128;
    let mut remainder = numerator as u128;
    let mut quotient: u32 = 0;
    for _ in 0..4 {
        remainder *= 10;
        let mut digit: u32 = 0;
        for _ in 0..9 {
            let ge = remainder >= divisor;
            let bit = ge as u128;
            let mask = 0u128.wrapping_sub(bit);
            remainder -= divisor & mask;
            digit += bit as u32;
        }
        quotient = quotient * 10 + digit;
    }
    quotient as u16
}

/// Normalized edit-wear patina in basis points (`0..=10_000`).
#[inline]
pub fn compute_edit_wear_bps(edit_count: u32, edit_weight_bps: Bps) -> Bps {
    let product = (edit_count as u64) * (edit_weight_bps.0 as u64);
    if product >= MAX_BPS as u64 {
        Bps(MAX_BPS)
    } else {
        Bps(product as u16)
    }
}

/// Project a block's `(y0, height)` document span onto the scrollbar track.
///
/// The mark is clamped strictly inside `[0, track_height]` and always keeps at least
/// `min_mark_h` height (clamped to the track). Degenerate tracks yield a zero mark.
pub fn project_scrollbar_mark(
    y0: SubPx,
    height: SubPx,
    total_doc_h: SubPx,
    track_height: SubPx,
    min_mark_h: SubPx,
) -> MarkSpan {
    if total_doc_h.0 <= 0 || track_height.0 <= 0 {
        return MarkSpan {
            y0: SubPx(0),
            height: SubPx(0),
        };
    }
    let total = total_doc_h.0 as i128;
    let track = track_height.0 as i128;
    let y0_nonneg = if y0.0 < 0 { 0 } else { y0.0 as i128 };
    let height_nonneg = if height.0 < 0 { 0 } else { height.0 as i128 };
    let min_mark_nonneg = if min_mark_h.0 < 0 {
        0
    } else {
        min_mark_h.0 as i128
    };
    let raw_y0 = (y0_nonneg * track) / total;
    let raw_height = (height_nonneg * track) / total;
    let mark_height = raw_height.max(min_mark_nonneg).min(track);
    let max_y0 = track - mark_height;
    let mark_y0 = raw_y0.clamp(0, max_y0);
    MarkSpan {
        y0: SubPx(mark_y0 as i64),
        height: SubPx(mark_height as i64),
    }
}
