use alloc::vec::Vec;
use core_units::Bps;

const TIER4_MAX_BPS: u32 = 7_499;
const MAX_FUZZY_EDITS: u32 = 64;

#[inline]
fn subtract_weight(remainder: &mut u64, chunk: u64, weight: u32, digit: &mut u32) {
    let ge = *remainder >= chunk;
    let bit = ge as u64;
    let mask = 0u64.wrapping_sub(bit);
    *remainder -= chunk & mask;
    *digit += (bit as u32) * weight;
}

#[inline]
fn extract_ratio_digit(remainder: &mut u64, divisor: u64) -> u32 {
    let mut digit = 0u32;
    subtract_weight(remainder, divisor << 3, 8, &mut digit);
    subtract_weight(remainder, divisor << 2, 4, &mut digit);
    subtract_weight(remainder, divisor << 1, 2, &mut digit);
    subtract_weight(remainder, divisor, 1, &mut digit);
    digit
}

/// Exact `floor(edit_dist * 10_000 / quote_len)` capped at `10_000`, without division.
///
/// For `edit_dist < quote_len` this extracts four decimal digits via unrolled,
/// branchless bounded subtraction; otherwise the ratio saturates to `10_000`.
pub(crate) fn bounded_edit_ratio_bps(edit_dist: u32, quote_len: u32) -> u32 {
    if quote_len == 0 || edit_dist >= quote_len {
        return 10_000;
    }
    let divisor = quote_len as u64;
    let mut remainder = edit_dist as u64;
    remainder *= 10;
    let d1 = extract_ratio_digit(&mut remainder, divisor);
    remainder *= 10;
    let d2 = extract_ratio_digit(&mut remainder, divisor);
    remainder *= 10;
    let d3 = extract_ratio_digit(&mut remainder, divisor);
    remainder *= 10;
    let d4 = extract_ratio_digit(&mut remainder, divisor);
    ((d1 * 10 + d2) * 10 + d3) * 10 + d4
}

/// Combine fuzzy similarity and context into a Tier 4 confidence in `0..=7_499`.
///
/// Returns `None` for an empty quote, when the edit ratio exceeds `max_ratio_bps`,
/// or when the combined confidence is below `min_floor_bps`.
pub fn combine_fuzzy_confidence(
    edit_dist: u32,
    quote_len: u32,
    context_bps: Bps,
    max_ratio_bps: Bps,
    min_floor_bps: Bps,
) -> Option<Bps> {
    if quote_len == 0 {
        return None;
    }
    let lhs = (edit_dist as u64) * 10_000u64;
    let rhs = (max_ratio_bps.0 as u64) * (quote_len as u64);
    if lhs > rhs {
        return None;
    }
    let ratio = bounded_edit_ratio_bps(edit_dist, quote_len);
    let sim = 10_000u32 - ratio;
    let ctx = if context_bps.0 > 10_000 {
        10_000u32
    } else {
        context_bps.0 as u32
    };
    let raw_conf = (sim * 7u32 + ctx * 3u32) / 10u32;
    let scaled = (raw_conf * 4u32) / 5u32;
    let conf = if scaled > TIER4_MAX_BPS {
        TIER4_MAX_BPS
    } else {
        scaled
    };
    if conf < min_floor_bps.0 as u32 {
        None
    } else {
        Some(Bps(conf as u16))
    }
}

fn bounded_levenshtein_chars(a: &[char], b: &[char], max_edits: u32) -> Option<u32> {
    let m = a.len();
    let n = b.len();
    let diff = m.abs_diff(n);
    if diff as u64 > max_edits as u64 {
        return None;
    }
    if m == 0 {
        return if (n as u64) <= (max_edits as u64) {
            Some(n as u32)
        } else {
            None
        };
    }
    if n == 0 {
        return if (m as u64) <= (max_edits as u64) {
            Some(m as u32)
        } else {
            None
        };
    }
    let k = max_edits as usize;
    let inf = max_edits.saturating_add(1);
    let mut prev: Vec<u32> = Vec::with_capacity(n + 1);
    let mut j = 0usize;
    while j <= n {
        let value = if (j as u64) <= (max_edits as u64) {
            j as u32
        } else {
            inf
        };
        prev.push(value);
        j += 1;
    }
    let mut cur: Vec<u32> = Vec::with_capacity(n + 1);
    let mut i = 1usize;
    while i <= m {
        cur.clear();
        cur.resize(n + 1, inf);
        if (i as u64) <= (max_edits as u64) {
            cur[0] = i as u32;
        }
        let j_start = if k > i - 1 { 1 } else { i - k };
        let j_end = if k > n.saturating_sub(i) { n } else { i + k };
        let mut row_min = cur[0];
        if j_start <= j_end {
            let mut j = j_start;
            while j <= j_end {
                let sub = if a[i - 1] == b[j - 1] { 0u32 } else { 1u32 };
                let diag = prev[j - 1].saturating_add(sub);
                let up = prev[j].saturating_add(1);
                let left = cur[j - 1].saturating_add(1);
                let mut best = diag;
                if up < best {
                    best = up;
                }
                if left < best {
                    best = left;
                }
                let capped = if best > inf { inf } else { best };
                cur[j] = capped;
                if capped < row_min {
                    row_min = capped;
                }
                j += 1;
            }
        }
        if row_min > max_edits {
            return None;
        }
        core::mem::swap(&mut prev, &mut cur);
        i += 1;
    }
    let dist = prev[n];
    if dist <= max_edits { Some(dist) } else { None }
}

/// Bounded banded Levenshtein distance over Unicode scalar values.
///
/// Returns `Some(distance)` when the true edit distance is `<= max_edits`,
/// otherwise `None`.
pub fn bounded_banded_levenshtein(a: &str, b: &str, max_edits: u32) -> Option<u32> {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    bounded_levenshtein_chars(&a_chars, &b_chars, max_edits)
}

/// One approximate substring hit in normalized text, expressed in normalized byte offsets.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct FuzzyMatch {
    pub norm_start_byte: usize,
    pub norm_end_byte: usize,
    pub edit_dist: u32,
}

/// Approximate substring search over normalized text.
///
/// Enumerates every substring whose edit distance to the quote is at most `max_edits`.
/// Each starting offset runs the bounded banded DP over a window of at most
/// `quote_len + max_edits` scalars, keeping the per-start cost O(quote_len * max_edits).
pub(crate) fn fuzzy_search(quote: &str, text: &str, max_edits: u32) -> Vec<FuzzyMatch> {
    let pattern: Vec<char> = quote.chars().collect();
    let haystack: Vec<char> = text.chars().collect();
    let m = pattern.len();
    let n = haystack.len();
    let mut results: Vec<FuzzyMatch> = Vec::new();
    if m == 0 || n == 0 {
        return results;
    }
    let k = max_edits as usize;
    // Empty substrings are rejected; a quote with k >= m still needs at least 1 text scalar.
    let min_len = if m > k { m - k } else { 1 };
    if n < min_len {
        return results;
    }
    let max_len = match m.checked_add(k) {
        Some(v) if v < n => v,
        _ => n,
    };
    if max_len < min_len {
        return results;
    }

    let mut offsets: Vec<usize> = Vec::with_capacity(n + 1);
    for (byte_idx, _) in text.char_indices() {
        offsets.push(byte_idx);
    }
    offsets.push(text.len());

    let inf = max_edits.saturating_add(1);
    let mut prev: Vec<u32> = Vec::with_capacity(max_len + 1);
    prev.resize(max_len + 1, inf);
    let mut cur: Vec<u32> = Vec::with_capacity(max_len + 1);
    cur.resize(max_len + 1, inf);

    let starts = n - min_len;
    let mut start = 0usize;
    while start <= starts {
        let avail = n - start;
        let window = if avail < max_len { avail } else { max_len };

        let mut j = 0usize;
        while j <= window {
            prev[j] = if (j as u64) <= (max_edits as u64) {
                j as u32
            } else {
                inf
            };
            j += 1;
        }

        let mut i = 1usize;
        while i <= m {
            let mut clear_j = 0usize;
            while clear_j <= window {
                cur[clear_j] = inf;
                clear_j += 1;
            }
            let band_lo = i.saturating_sub(k);
            let band_hi = match i.checked_add(k) {
                Some(v) if v < window => v,
                _ => window,
            };
            if i <= k {
                cur[0] = i as u32;
            }
            let mut j = if band_lo > 1 { band_lo } else { 1 };
            while j <= band_hi {
                let sub = if pattern[i - 1] == haystack[start + j - 1] {
                    0u32
                } else {
                    1u32
                };
                let diag = prev[j - 1].saturating_add(sub);
                let up = prev[j].saturating_add(1);
                let left = cur[j - 1].saturating_add(1);
                let mut best = diag;
                if up < best {
                    best = up;
                }
                if left < best {
                    best = left;
                }
                cur[j] = if best > inf { inf } else { best };
                j += 1;
            }
            core::mem::swap(&mut prev, &mut cur);
            i += 1;
        }

        let j_lo = m.saturating_sub(k);
        let j_hi = match m.checked_add(k) {
            Some(v) if v < window => v,
            _ => window,
        };
        let mut j = if j_lo > 1 { j_lo } else { 1 };
        while j <= j_hi {
            let dist = prev[j];
            if dist <= max_edits {
                results.push(FuzzyMatch {
                    norm_start_byte: offsets[start],
                    norm_end_byte: offsets[start + j],
                    edit_dist: dist,
                });
            }
            j += 1;
        }
        start += 1;
    }
    results
}

pub(crate) fn fuzzy_max_edits(quote_chars: usize, max_ratio_raw: u16) -> u32 {
    let ratio = if max_ratio_raw > 10_000 {
        10_000u64
    } else {
        max_ratio_raw as u64
    };
    let raw = ((quote_chars as u64) * ratio) / 10_000u64;
    if raw > MAX_FUZZY_EDITS as u64 {
        MAX_FUZZY_EDITS
    } else {
        raw as u32
    }
}
