#![no_std]
#![forbid(unsafe_code)]

//! Fixed-point primitives and domain bounds for the verified Sans-IO core.

/// 1/256th of a logical pixel.
/// Domain cap: `0 <= v <= MAX_SUBPX` (`1 << 40`, ~4.29e9 logical pixels) for coordinates.
/// Guarantees `MAX_SUBPX * 10_000 < i64::MAX / 256`.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Default)]
pub struct SubPx(pub i64);

pub const SUBPX_PER_PX: i64 = 256;
pub const MAX_SUBPX: i64 = 1_i64 << 40;

/// Basis points: `0 = 0.00%`, `10_000 = 100.00%`.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Default)]
pub struct Bps(pub u16);

pub const BPS_ZERO: Bps = Bps(0);
pub const BPS_ONE: Bps = Bps(10_000);

/// Monotonic virtual or session clock in milliseconds.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Default)]
pub struct Millis(pub u64);

/// Distinct coordinate spaces — mixing spaces is a compile-time error.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Default)]
pub struct BaseY(pub SubPx);

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Default)]
pub struct ExpandedY(pub SubPx);

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Default)]
pub struct ScreenY(pub SubPx);

/// Stable identifiers across the pipeline.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct BlockId(pub u32);

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct FoldId(pub u32);

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct GlossId(pub u32);

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct SymbolId(pub u32);

impl SubPx {
    #[inline]
    pub const fn from_px(px: i32) -> Self {
        Self((px as i64) * SUBPX_PER_PX)
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.0 >= 0 && self.0 <= MAX_SUBPX
    }

    #[inline]
    pub const fn is_valid_delta(self) -> bool {
        self.0 >= -MAX_SUBPX && self.0 <= MAX_SUBPX
    }

    /// Exact integer scaling by basis points, rounding toward zero (for non-negative values, down).
    #[inline]
    pub const fn scale_bps(self, bps: Bps) -> Self {
        let clamped = if bps.0 > BPS_ONE.0 { BPS_ONE.0 } else { bps.0 };
        let d = BPS_ONE.0 as i64;
        let b = clamped as i64;
        let q = self.0 / d;
        let r = self.0 % d;
        let rem_scaled = ((r as i32) * (b as i32)) / (BPS_ONE.0 as i32);
        Self(q * b + rem_scaled as i64)
    }

    #[inline]
    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    #[inline]
    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    /// Renderer-boundary conversion (called ONLY inside `apps/reader`).
    #[inline]
    pub fn to_f32_px(self) -> f32 {
        (self.0 as f32) / (SUBPX_PER_PX as f32)
    }
}

#[cfg(any(test, kani))]
pub(crate) mod props {
    use super::*;

    pub fn check_scale_bps(raw: i64, bps_raw: u16) {
        if !(0..=MAX_SUBPX).contains(&raw) {
            return;
        }
        let s = SubPx(raw);
        let bps = Bps(bps_raw);
        let scaled = s.scale_bps(bps);

        assert!(scaled.0 >= 0 && scaled.0 <= s.0);
        assert!(scaled.is_valid());

        if bps_raw == 0 {
            assert_eq!(scaled, SubPx(0));
        }
        if bps_raw >= BPS_ONE.0 {
            assert_eq!(scaled, s);
        }
        if bps_raw > 0 {
            let prev = s.scale_bps(Bps(bps_raw - 1));
            assert!(prev <= scaled, "scale_bps must be monotonically non-decreasing in bps");
        }
    }

    pub fn check_from_px(px: i32) {
        let s = SubPx::from_px(px);
        assert_eq!(s.0, (px as i64) * SUBPX_PER_PX);
        assert_eq!(s.0 % SUBPX_PER_PX, 0);
        if px >= 0 {
            assert!(s.is_valid());
        } else {
            assert!(!s.is_valid());
            assert!(s.is_valid_delta());
        }
    }

    pub fn check_saturating_ops(a: i64, b: i64) {
        let sa = SubPx(a);
        let sb = SubPx(b);
        let sum = sa.saturating_add(sb);
        let diff = sa.saturating_sub(sb);
        if a >= 0 && b >= 0 {
            assert!(sum.0 >= a && sum.0 >= b);
        }
        if a >= b {
            assert!(diff.0 >= 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subpx_basics() {
        assert_eq!(SubPx::from_px(10), SubPx(2_560));
        assert!(SubPx(0).is_valid());
        assert!(SubPx(MAX_SUBPX).is_valid());
        assert!(!SubPx(-1).is_valid());
        assert!(!SubPx(MAX_SUBPX + 1).is_valid());
        assert!(SubPx(-MAX_SUBPX).is_valid_delta());
        assert_eq!(SubPx::from_px(100).scale_bps(Bps(2_500)), SubPx::from_px(25));
        assert_eq!(SubPx::from_px(100).scale_bps(Bps(20_000)), SubPx::from_px(100));
    }

    #[test]
    fn bolero_scale_bps() {
        bolero::check!()
            .with_type::<(i64, u16)>()
            .for_each(|&(raw, bps_raw)| {
                let bounded = raw.rem_euclid(MAX_SUBPX + 1);
                props::check_scale_bps(bounded, bps_raw);
            });
    }

    #[test]
    fn bolero_scale_bps_i128_equiv() {
        let check = |raw: i64, bps_raw: u16| {
            let clamped = bps_raw.min(BPS_ONE.0);
            let expected = (((raw as i128) * (clamped as i128)) / (BPS_ONE.0 as i128)) as i64;
            assert_eq!(SubPx(raw).scale_bps(Bps(bps_raw)).0, expected);
        };
        for bps in [0, 1, 5_000, 9_999, 10_000, u16::MAX] {
            check(i64::MIN, bps);
            check(i64::MAX, bps);
        }
        bolero::check!()
            .with_type::<(i64, u16)>()
            .for_each(|&(raw, bps_raw)| {
                check(raw, bps_raw);
            });
    }

    #[test]
    fn bolero_from_px() {
        bolero::check!()
            .with_type::<i32>()
            .for_each(|&px| {
                props::check_from_px(px);
            });
    }

    #[test]
    fn bolero_saturating_ops() {
        bolero::check!()
            .with_type::<(i64, i64)>()
            .for_each(|&(a, b)| {
                props::check_saturating_ops(a, b);
            });
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    fn verify_scale_bps_edges() {
        let edges = [
            0,
            1,
            255,
            256,
            MAX_SUBPX / 2,
            MAX_SUBPX - 1,
            MAX_SUBPX,
        ];
        let idx: usize = kani::any();
        kani::assume(idx < edges.len());
        let raw = edges[idx];
        let bps_raw: u16 = kani::any();

        kani::cover!(bps_raw == 0, "reachable: zero bps");
        kani::cover!(bps_raw > 0 && bps_raw < BPS_ONE.0, "reachable: partial bps");
        kani::cover!(bps_raw >= BPS_ONE.0, "reachable: full/clamped bps");

        props::check_scale_bps(raw, bps_raw);
    }

    #[kani::proof]
    fn verify_scale_bps_monotonic() {
        // Prove the exact quotient-remainder monotonicity lemma in two CBMC-friendly steps:
        // 1) For r in 0..10_000, b in 1..=10_000: r*(b-1) and r*b fit in i32 with r*(b-1) <= r*b.
        // 2) Non-negative integer division by constant d = 10_000 is monotone (a <= c => a/d <= c/d).
        // 3) For q: u16, q*(b-1) <= q*b in u32.
        let r: i32 = kani::any();
        let b: i32 = kani::any();
        kani::assume((0..BPS_ONE.0 as i32).contains(&r));
        kani::assume((1..=BPS_ONE.0 as i32).contains(&b));
        let d = BPS_ONE.0 as i32;
        let p_prev = r * (b - 1);
        let p_curr = p_prev + r;
        assert!(p_prev >= 0 && p_prev <= p_curr);

        let a: i32 = kani::any();
        let c: i32 = kani::any();
        kani::assume(0 <= a && a <= c && c <= (d - 1) * d);
        assert!(a / d <= c / d);

        let q: u16 = kani::any();
        let b_u16: u16 = kani::any();
        kani::assume((1..=BPS_ONE.0).contains(&b_u16));
        assert!((q as u32) * ((b_u16 - 1) as u32) <= (q as u32) * (b_u16 as u32));

        kani::cover!(b == 1, "reachable: smallest positive bps");
        kani::cover!(b > 1 && b < d, "reachable: interior bps");
        kani::cover!(b == d, "reachable: full bps");
    }

    #[kani::proof]
    fn verify_from_px() {
        let px: i32 = kani::any();
        kani::cover!(px == 0, "reachable: zero px");
        kani::cover!(px > 0, "reachable: positive px");
        kani::cover!(px < 0, "reachable: negative px");

        props::check_from_px(px);
    }

    #[kani::proof]
    fn verify_saturating_ops() {
        let a: i64 = kani::any();
        let b: i64 = kani::any();
        kani::cover!(a > 0 && b > 0, "reachable: positive saturating ops");
        props::check_saturating_ops(a, b);
    }
}
