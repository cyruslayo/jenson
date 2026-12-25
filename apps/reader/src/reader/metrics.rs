//! Minimal TrueType advance-width metrics for the bundled reader fonts.
//!
//! The reader's marginalia and interline cards need exact wrapped line counts so the
//! `fluid-gloss` fixed-point height bridge and the rendered Rune card agree. Reading `hmtx` and
//! `cmap` (format 4) directly from the bundled TTF bytes keeps the measurement dependency-free
//! and matches what Rune shapes on screen.

use std::sync::OnceLock;

const SOURCE_SERIF_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/SourceSerif4-Regular.ttf");
const SOURCE_SERIF_ITALIC: &[u8] =
    include_bytes!("../../assets/fonts/SourceSerif4-Italic.ttf");
const SOURCE_SERIF_SEMIBOLD: &[u8] =
    include_bytes!("../../assets/fonts/SourceSerif4-SemiBold.ttf");
const SOURCE_CODE_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/SourceCodePro-Regular.ttf");
const PLEX_SANS_MEDIUM: &[u8] =
    include_bytes!("../../assets/fonts/IBMPlexSans-Medium.ttf");

#[derive(Debug)]
pub struct FontMetrics {
    data: &'static [u8],
    units_per_em: u16,
    num_h_metrics: u16,
    hmtx: usize,
    seg_count: usize,
    end_codes: usize,
    start_codes: usize,
    id_deltas: usize,
    id_range_offsets: usize,
}

fn be_u16(data: &[u8], off: usize) -> Option<u16> {
    let bytes = data.get(off..off + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn be_i16(data: &[u8], off: usize) -> Option<i16> {
    be_u16(data, off).map(|v| v as i16)
}

fn be_u32(data: &[u8], off: usize) -> Option<u32> {
    let bytes = data.get(off..off + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn find_table(data: &'static [u8], tag: &[u8; 4]) -> Option<usize> {
    let num_tables = be_u16(data, 4)? as usize;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if data.get(rec..rec + 4)? == tag {
            return Some(be_u32(data, rec + 8)? as usize);
        }
    }
    None
}

fn find_cmap_format4(data: &[u8], cmap: usize) -> Option<usize> {
    let num_subtables = be_u16(data, cmap + 2)? as usize;
    let mut chosen: Option<(u8, usize)> = None;
    for i in 0..num_subtables {
        let rec = cmap + 4 + i * 8;
        let platform = be_u16(data, rec)?;
        let encoding = be_u16(data, rec + 2)?;
        let sub_off = be_u32(data, rec + 4)? as usize;
        let sub = cmap.checked_add(sub_off)?;
        let format = be_u16(data, sub)?;
        if format != 4 {
            continue;
        }
        let score = match (platform, encoding) {
            (3, 1) => 3,
            (0, _) => 2,
            (3, 0) => 1,
            _ => 0,
        };
        if score > 0 && chosen.is_none_or(|(best, _)| score > best) {
            chosen = Some((score, sub));
        }
    }
    chosen.map(|(_, sub)| sub)
}

impl FontMetrics {
    fn parse(data: &'static [u8]) -> Option<Self> {
        let head = find_table(data, b"head")?;
        let hhea = find_table(data, b"hhea")?;
        let hmtx = find_table(data, b"hmtx")?;
        let cmap_table = find_table(data, b"cmap")?;
        let units_per_em = be_u16(data, head + 18)?;
        let num_h_metrics = be_u16(data, hhea + 34)?;
        let cmap = find_cmap_format4(data, cmap_table)?;
        let seg_count_x2 = be_u16(data, cmap + 6)? as usize;
        let seg_count = seg_count_x2 / 2;
        let end_codes = cmap + 14;
        let start_codes = end_codes + seg_count_x2 + 2;
        let id_deltas = start_codes + seg_count_x2;
        let id_range_offsets = id_deltas + seg_count_x2;
        if units_per_em == 0 || num_h_metrics == 0 || seg_count == 0 {
            return None;
        }
        Some(Self {
            data,
            units_per_em,
            num_h_metrics,
            hmtx,
            seg_count,
            end_codes,
            start_codes,
            id_deltas,
            id_range_offsets,
        })
    }

    fn glyph_id(&self, ch: char) -> u16 {
        let cp = ch as u32;
        if cp > 0xFFFF {
            return 0;
        }
        let cp16 = cp as u16;
        let mut lo = 0usize;
        let mut hi = self.seg_count;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let end = be_u16(self.data, self.end_codes + mid * 2).unwrap_or(0);
            if end < cp16 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= self.seg_count {
            return 0;
        }
        let idx = lo;
        let end = be_u16(self.data, self.end_codes + idx * 2).unwrap_or(0);
        let start = be_u16(self.data, self.start_codes + idx * 2).unwrap_or(0xFFFF);
        if cp16 < start || cp16 > end {
            return 0;
        }
        let delta = be_i16(self.data, self.id_deltas + idx * 2).unwrap_or(0);
        let range_off = be_u16(self.data, self.id_range_offsets + idx * 2).unwrap_or(0);
        if range_off == 0 {
            return cp16.wrapping_add(delta as u16);
        }
        let addr = self.id_range_offsets
            + idx * 2
            + range_off as usize
            + (cp16 - start) as usize * 2;
        let glyph = be_u16(self.data, addr).unwrap_or(0);
        if glyph == 0 {
            0
        } else {
            glyph.wrapping_add(delta as u16)
        }
    }

    fn advance_units(&self, ch: char) -> u16 {
        let gid = self.glyph_id(ch) as usize;
        let n = self.num_h_metrics as usize;
        let idx = if gid < n { gid } else { n - 1 };
        be_u16(self.data, self.hmtx + idx * 4).unwrap_or(500)
    }

    /// Advance width of `ch` in logical pixels at `size_px`.
    pub fn char_width_px(&self, ch: char, size_px: f32) -> f32 {
        if ch == '\n' || ch == '\r' {
            return 0.0;
        }
        let units = if ch == '\t' {
            self.advance_units(' ')
        } else {
            self.advance_units(ch)
        };
        units as f32 * size_px / self.units_per_em as f32
    }

    /// Sum of glyph advances for `text` at `size_px` (no kerning; accurate to < 1 px for cues).
    pub fn measure_px(&self, text: &str, size_px: f32) -> f32 {
        text.chars().map(|c| self.char_width_px(c, size_px)).sum()
    }

    /// Greedy word-wrap line count for `text` in a box `max_width` wide.
    pub fn wrap_line_count(&self, text: &str, size_px: f32, max_width: f32) -> usize {
        let max_width = if max_width.is_finite() {
            max_width.max(1.0)
        } else {
            1.0
        };
        if text.trim().is_empty() {
            return 0;
        }
        let space = self.measure_px(" ", size_px);
        let mut lines = 1usize;
        let mut x = 0.0f32;
        for word in text.split_whitespace() {
            let w = self.measure_px(word, size_px);
            if x <= 0.0 {
                if w > max_width {
                    let extra = ((w - 0.001) / max_width).ceil() as usize;
                    lines += extra.saturating_sub(1);
                    x = w - (extra.saturating_sub(1) as f32) * max_width;
                } else {
                    x = w;
                }
            } else if x + space + w <= max_width + 0.01 {
                x += space + w;
            } else {
                lines += 1;
                x = w;
                if w > max_width {
                    let extra = ((w - 0.001) / max_width).ceil() as usize;
                    lines += extra.saturating_sub(1);
                    x = w - (extra.saturating_sub(1) as f32) * max_width;
                }
            }
        }
        lines
    }
}

pub fn source_serif_regular() -> &'static FontMetrics {
    static METRICS: OnceLock<FontMetrics> = OnceLock::new();
    METRICS.get_or_init(|| {
        FontMetrics::parse(SOURCE_SERIF_REGULAR)
            .expect("bundled Source Serif 4 Regular must contain hmtx/cmap format 4")
    })
}

pub fn source_serif_italic() -> &'static FontMetrics {
    static METRICS: OnceLock<FontMetrics> = OnceLock::new();
    METRICS.get_or_init(|| {
        FontMetrics::parse(SOURCE_SERIF_ITALIC)
            .expect("bundled Source Serif 4 Italic must contain hmtx/cmap format 4")
    })
}

pub fn source_serif_semibold() -> &'static FontMetrics {
    static METRICS: OnceLock<FontMetrics> = OnceLock::new();
    METRICS.get_or_init(|| {
        FontMetrics::parse(SOURCE_SERIF_SEMIBOLD)
            .expect("bundled Source Serif 4 SemiBold must contain hmtx/cmap format 4")
    })
}

pub fn source_code_regular() -> &'static FontMetrics {
    static METRICS: OnceLock<FontMetrics> = OnceLock::new();
    METRICS.get_or_init(|| {
        FontMetrics::parse(SOURCE_CODE_REGULAR)
            .expect("bundled Source Code Pro Regular must contain hmtx/cmap format 4")
    })
}

pub fn plex_sans_medium() -> &'static FontMetrics {
    static METRICS: OnceLock<FontMetrics> = OnceLock::new();
    METRICS.get_or_init(|| {
        FontMetrics::parse(PLEX_SANS_MEDIUM)
            .expect("bundled IBM Plex Sans Medium must contain hmtx/cmap format 4")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_latin_and_greek_advances() {
        let m = source_serif_regular();
        let a = m.measure_px("a", 18.0);
        let alpha = m.measure_px("α", 18.0);
        let theta = m.measure_px("θ", 18.0);
        assert!((a - 8.8).abs() < 2.0, "unexpected 'a' width {a}");
        assert!(alpha > 6.0 && alpha < 13.0, "unexpected α width {alpha}");
        assert!(theta > 6.0 && theta < 13.0, "unexpected θ width {theta}");
        assert!(m.measure_px("span anchor", 18.0) > 70.0);
    }

    #[test]
    fn wraps_lines_greedily() {
        let m = source_serif_regular();
        let lines = m.wrap_line_count("one two three four five six seven eight nine ten", 14.5, 120.0);
        assert!(lines >= 3, "sentence should wrap; got {lines} lines");
        assert_eq!(m.wrap_line_count("", 14.5, 120.0), 0);
        assert_eq!(m.wrap_line_count("short", 14.5, 120.0), 1);
    }
}
