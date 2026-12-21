use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Deterministic 64-bit FNV-1a hash.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    for &byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Largest UTF-8 char boundary at or below `byte_idx`, clamped to `s.len()`.
pub fn clamp_char_boundary_floor(s: &str, byte_idx: usize) -> usize {
    let len = s.len();
    if byte_idx >= len {
        return len;
    }
    let mut idx = byte_idx;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Smallest UTF-8 char boundary at or above `byte_idx`, clamped to `s.len()`.
pub fn clamp_char_boundary_ceil(s: &str, byte_idx: usize) -> usize {
    let len = s.len();
    if byte_idx >= len {
        return len;
    }
    let mut idx = byte_idx;
    while idx < len && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Unicode White_Space property (matches `char::is_whitespace`).
fn is_unicode_whitespace(cp: u32) -> bool {
    matches!(
        cp,
        0x09..=0x0D
            | 0x20
            | 0x85
            | 0xA0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
    )
}

fn decode_utf8(bytes: &[u8], idx: usize) -> (u32, usize) {
    let b0 = bytes[idx];
    if b0 < 0x80 {
        return (b0 as u32, 1);
    }
    if b0 < 0xE0 {
        let b1 = bytes[idx + 1];
        return ((((b0 & 0x1F) as u32) << 6) | ((b1 & 0x3F) as u32), 2);
    }
    if b0 < 0xF0 {
        let b1 = bytes[idx + 1];
        let b2 = bytes[idx + 2];
        return (
            (((b0 & 0x0F) as u32) << 12) | (((b1 & 0x3F) as u32) << 6) | ((b2 & 0x3F) as u32),
            3,
        );
    }
    let b1 = bytes[idx + 1];
    let b2 = bytes[idx + 2];
    let b3 = bytes[idx + 3];
    (
        (((b0 & 0x07) as u32) << 18)
            | (((b1 & 0x3F) as u32) << 12)
            | (((b2 & 0x3F) as u32) << 6)
            | ((b3 & 0x3F) as u32),
        4,
    )
}

fn put_byte(out: &mut [u8], w: &mut usize, byte: u8) -> bool {
    match out.get_mut(*w) {
        Some(slot) => {
            *slot = byte;
            *w += 1;
            true
        }
        None => false,
    }
}

fn put_map(map: &mut [u32], w: &mut usize, off: u32) -> bool {
    match map.get_mut(*w) {
        Some(slot) => {
            *slot = off;
            *w += 1;
            true
        }
        None => false,
    }
}

fn fallback(raw_len: usize) -> (String, Vec<u32>) {
    (String::new(), vec![raw_len as u32])
}

/// Normalize text into a canonical stream while recording the monotonic raw byte map.
///
/// `norm_to_raw[i]` is the raw UTF-8 byte offset corresponding to normalized byte `i`;
/// the trailing sentinel equals `raw.len()`. Every entry is a valid raw char boundary.
pub fn normalize_with_map(raw: &str) -> (String, Vec<u32>) {
    let bytes = raw.as_bytes();
    let bytes_len = bytes.len();
    let Some(map_cap) = bytes_len.checked_add(1) else {
        return fallback(bytes_len);
    };
    let mut out_bytes = vec![0u8; bytes_len];
    let mut map_buf = vec![0u32; map_cap];
    let mut out_len = 0usize;
    let mut map_len = 0usize;
    let mut in_ws = false;
    let mut idx = 0usize;

    while idx < bytes_len {
        let lead = bytes[idx];
        let (cp, clen) = if lead < 0x80 {
            (lead as u32, 1)
        } else {
            decode_utf8(bytes, idx)
        };

        if cp == 0x00AD {
            idx += clen;
            continue;
        }

        if lead == b'-' {
            let after = idx + 1;
            if after < bytes_len {
                let next = bytes[after];
                if next == b'\n' {
                    idx = after + 1;
                    in_ws = false;
                    continue;
                }
                if next == b'\r' && after + 1 < bytes_len && bytes[after + 1] == b'\n' {
                    idx = after + 2;
                    in_ws = false;
                    continue;
                }
            }
        }

        if is_unicode_whitespace(cp) {
            if !in_ws
                && (!put_byte(&mut out_bytes, &mut out_len, b' ')
                    || !put_map(&mut map_buf, &mut map_len, idx as u32))
            {
                return fallback(bytes_len);
            }
            in_ws = true;
            idx += clen;
            continue;
        }

        in_ws = false;
        let mapped = match cp {
            0x41..=0x5A => cp + 32,
            0x2018 | 0x2019 => 0x27,
            0x201C | 0x201D => 0x22,
            0x2013 | 0x2014 => 0x2D,
            _ => cp,
        };
        if mapped == cp && cp >= 0x80 {
            let mut k = 0usize;
            while k < clen {
                let b = bytes[idx + k];
                if !put_byte(&mut out_bytes, &mut out_len, b)
                    || !put_map(&mut map_buf, &mut map_len, idx as u32)
                {
                    return fallback(bytes_len);
                }
                k += 1;
            }
        } else {
            if !put_byte(&mut out_bytes, &mut out_len, mapped as u8)
                || !put_map(&mut map_buf, &mut map_len, idx as u32)
            {
                return fallback(bytes_len);
            }
        }
        idx += clen;
    }

    if !put_map(&mut map_buf, &mut map_len, bytes_len as u32) {
        return fallback(bytes_len);
    }
    out_bytes.truncate(out_len);
    map_buf.truncate(map_len);
    match String::from_utf8(out_bytes) {
        Ok(out) => (out, map_buf),
        Err(_) => fallback(bytes_len),
    }
}
