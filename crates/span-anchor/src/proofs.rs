use core_units::Bps;

use crate::anchor::resolve_exact_fast_path;
use crate::fuzzy::bounded_edit_ratio_bps;
use crate::{
    AnchorConfig, AnchorResolution, BlockId, ResolutionTier, clamp_char_boundary_ceil,
    clamp_char_boundary_floor, combine_fuzzy_confidence, create_anchor,
};

#[kani::proof]
#[kani::unwind(6)]
fn kani_utf8_char_boundary_clamp_safe() {
    let s = "a\u{00E9}\u{20AC}\u{1F600}z";
    let byte_idx: usize = kani::any();

    let floor = clamp_char_boundary_floor(s, byte_idx);
    let ceil = clamp_char_boundary_ceil(s, byte_idx);

    assert!(floor <= s.len());
    assert!(ceil <= s.len());
    assert!(s.is_char_boundary(floor));
    assert!(s.is_char_boundary(ceil));
    assert!(floor <= ceil);
    if byte_idx <= s.len() {
        assert!(floor <= byte_idx);
        assert!(byte_idx <= ceil);
    } else {
        assert_eq!(floor, s.len());
        assert_eq!(ceil, s.len());
    }
    assert!(floor <= byte_idx || byte_idx > s.len());

    kani::cover!(byte_idx > s.len(), "reachable: clamp past end");
    kani::cover!(floor < ceil, "reachable: mid-scalar byte index");
    kani::cover!(
        floor == byte_idx && ceil == byte_idx,
        "reachable: exact boundary"
    );
}

#[kani::proof]
#[kani::unwind(7)]
fn kani_exact_fast_path_roundtrip_sound() {
    let raw_bytes: [u8; 6] = kani::any();
    let mut ascii = [0u8; 6];
    let mut i = 0usize;
    while i < 6 {
        ascii[i] = raw_bytes[i] & 0x7f;
        i += 1;
    }
    let text = match core::str::from_utf8(&ascii) {
        Ok(s) => s,
        Err(_) => return,
    };

    let start: usize = kani::any();
    let end: usize = kani::any();
    kani::assume(start < end);
    kani::assume(end <= 6);

    let doc = [text];
    let cfg = AnchorConfig {
        context_chars: 0,
        ..AnchorConfig::default()
    };
    let anchor = match create_anchor(&doc, BlockId(0), start, end, &cfg) {
        Some(a) => a,
        None => panic!("valid ASCII slice must create an anchor"),
    };

    let res = resolve_exact_fast_path(&doc, &anchor, &cfg);
    match res {
        Some(AnchorResolution::Resolved {
            span,
            tier,
            confidence,
            ambiguous,
        }) => {
            assert_eq!(tier, ResolutionTier::ExactFastPath);
            assert_eq!(confidence, Bps(10_000));
            assert_eq!(span.block, BlockId(0));
            assert_eq!(span.byte_start as usize, start);
            assert_eq!(span.byte_end as usize, end);
            assert!(!ambiguous);
        }
        _ => panic!("exact fast path must resolve"),
    }

    kani::cover!(start == 0 && end == 6, "reachable: whole block");
    kani::cover!(start > 0 && end < 6, "reachable: interior slice");
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_confidence_combiner_in_bounds() {
    let edit_dist: u32 = kani::any();
    let quote_len: u32 = kani::any();
    let context_raw: u16 = kani::any();
    let max_ratio_raw: u16 = kani::any();
    let min_floor_raw: u16 = kani::any();

    let result = combine_fuzzy_confidence(
        edit_dist,
        quote_len,
        Bps(context_raw),
        Bps(max_ratio_raw),
        Bps(min_floor_raw),
    );

    if quote_len == 0 {
        assert!(result.is_none());
    }
    if min_floor_raw > 7_499 {
        assert!(result.is_none());
    }
    if let Some(confidence) = result {
        assert!(quote_len != 0);
        assert!(confidence.0 >= min_floor_raw);
        assert!(confidence.0 <= 7_499);
    }
    if quote_len != 0 && max_ratio_raw == 0 && edit_dist > 0 {
        assert!(result.is_none());
    }
    if quote_len != 0 && edit_dist == 0 && min_floor_raw <= 5_600 {
        assert!(result.is_some());
    }
    if quote_len != 0 && edit_dist < quote_len {
        let ratio = bounded_edit_ratio_bps(edit_dist, quote_len);
        assert!(ratio <= 9_999);
    }

    kani::cover!(result.is_some(), "reachable: accepted fuzzy confidence");
    kani::cover!(
        result.is_none() && quote_len != 0,
        "reachable: rejected fuzzy confidence"
    );
}
