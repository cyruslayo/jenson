//! Markdown section-range extraction and fold copy for UI Milestone 3.
//!
//! Pure data and text helpers shared by the reader shell and Layer 1 tests. Section ranges are
//! deterministic over the parsed `Block` list: every non-empty `H2`/`H3` section is
//! collapsible, `H1` document titles are never collapsible, and nested `H3` ranges sit inside
//! their parent `H2` range so `doc-fold` canonical merge absorbs them cleanly.

use super::markdown::{Block, BlockKind};
use super::metrics::source_serif_regular;

/// Maximum source characters read for a fold-spine hover peek excerpt.
const PEEK_MAX_CHARS: usize = 220;
/// True ELLIPSIS glyph (U+2026), never three ASCII periods.
const PEEK_ELLIPSIS: char = '\u{2026}';

/// A collapsible Markdown section anchored at heading block `heading_index`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionRange {
    /// Block index of the collapsible H2/H3 heading.
    pub heading_index: usize,
    /// Heading level (`2` = H2, `3` = H3).
    pub level: u8,
    /// First block of the section body (`heading_index + 1`).
    pub body_start: usize,
    /// Exclusive end of the section body: first subsequent heading with level <= `level`
    /// (or `blocks.len()`).
    pub end_excl: usize,
}

impl SectionRange {
    /// Inclusive `doc-fold` range collapsed by this section: heading + body.
    #[inline]
    pub fn fold_end_inclusive(&self) -> usize {
        self.end_excl.saturating_sub(1)
    }
}

/// Extract every collapsible `H2`/`H3` section range from `blocks`.
///
/// Empty sections (`h + 1 == end`, a heading immediately followed by a peer/parent heading or
/// EOF) are omitted. Nested `H3` ranges remain independently selectable inside their parent
/// `H2` range.
pub fn extract_section_ranges(blocks: &[Block]) -> Vec<SectionRange> {
    let mut out = Vec::new();
    for (h, block) in blocks.iter().enumerate() {
        let Some(level) = block.heading_level() else {
            continue;
        };
        if level != 2 && level != 3 {
            continue;
        }
        let mut end = h + 1;
        while end < blocks.len() {
            if let Some(next_level) = blocks[end].heading_level()
                && next_level <= level
            {
                break;
            }
            end += 1;
        }
        let body_start = h + 1;
        if body_start == end {
            continue;
        }
        out.push(SectionRange {
            heading_index: h,
            level,
            body_start,
            end_excl: end,
        });
    }
    out
}

/// Returns the extracted section range anchored at `heading_index`, if any.
pub fn section_for_heading(
    sections: &[SectionRange],
    heading_index: usize,
) -> Option<SectionRange> {
    sections
        .iter()
        .copied()
        .find(|section| section.heading_index == heading_index)
}

/// First readable prose block (paragraph, quote, or list item) in `start..end_excl`.
fn opening_prose(blocks: &[Block], start: usize, end_excl: usize) -> Option<&str> {
    let end = end_excl.min(blocks.len());
    let mut i = start.min(end);
    while i < end {
        let block = &blocks[i];
        if matches!(
            block.kind,
            BlockKind::Paragraph | BlockKind::Quote | BlockKind::ListItem { .. }
        ) {
            let text = block.label.trim();
            if !text.is_empty() {
                return Some(text);
            }
        }
        i += 1;
    }
    None
}

pub fn blocks_label(count: usize) -> String {
    if count == 1 {
        "1 block".to_string()
    } else {
        format!("{count} blocks")
    }
}

/// The heading a fold opens with, or `None` when it starts mid-section. A Focus fold can run over
/// several sections; it then names the last one at the same level or above, too.
pub fn fold_title(blocks: &[Block], start: usize, end: usize) -> Option<String> {
    let name = |b: &Block| Some(b.label.trim().to_string()).filter(|t| !t.is_empty());
    let first = blocks.get(start)?;
    let level = first.heading_level()?;
    let title = name(first).unwrap_or_else(|| "Section".to_string());
    let last = blocks
        .get(start + 1..=end.min(blocks.len() - 1))
        .unwrap_or_default()
        .iter()
        .rev()
        .find(|b| b.heading_level().is_some_and(|l| l <= level))
        .and_then(name);
    Some(match last {
        Some(last) => format!("{title} … {last}"),
        None => title,
    })
}

/// Gap kept between the hover peek card and an open margin card.
const PEEK_OPEN_CARD_GAP: f32 = 8.0;
/// Maximum vertical distance the hover peek may move from its spine-aligned slot to avoid
/// covering an open margin card.
const PEEK_AVOID_SHIFT_MAX: f32 = 192.0;

/// Places the Option A hover peek card in margin-lane flow coordinates.
///
/// The desired slot is first clamped inside the visible viewport range so a spine near the
/// bottom of the window never shows a clipped peek. If an open margin card already occupies
/// that slot, the nearest collision-free gap within `PEEK_AVOID_SHIFT_MAX` is used instead;
/// when no such gap exists the peek is suppressed (`None`) rather than covering the card.
pub fn place_peek_y(
    desired_y: f32,
    card_h: f32,
    min_y: f32,
    max_y: f32,
    occupied: &[(f32, f32)],
) -> Option<f32> {
    if !desired_y.is_finite()
        || !card_h.is_finite()
        || card_h <= 0.0
        || !min_y.is_finite()
        || !max_y.is_finite()
        || max_y < min_y
    {
        return None;
    }
    let base = desired_y.clamp(min_y, max_y);
    let collides = |y: f32| {
        occupied.iter().any(|&(top, bottom)| {
            top.is_finite()
                && bottom.is_finite()
                && y < bottom + PEEK_OPEN_CARD_GAP
                && y + card_h > top - PEEK_OPEN_CARD_GAP
        })
    };
    if !collides(base) {
        return Some(base);
    }
    let mut best: Option<f32> = None;
    let mut consider = |candidate: f32| {
        if !candidate.is_finite()
            || candidate < min_y
            || candidate > max_y
            || (candidate - base).abs() > PEEK_AVOID_SHIFT_MAX
            || collides(candidate)
        {
            return;
        }
        if best.is_none_or(|current| {
            (candidate - base).abs() < (current - base).abs()
        }) {
            best = Some(candidate);
        }
    };
    for &(top, bottom) in occupied {
        if !top.is_finite() || !bottom.is_finite() {
            continue;
        }
        consider(top - PEEK_OPEN_CARD_GAP - card_h);
        consider(bottom + PEEK_OPEN_CARD_GAP);
    }
    best
}

/// Builds a cleanly ellipsized 2-3 line preview of the folded section's opening prose for the
/// Option A margin peek card. Returns `(text, line_count)`; `line_count` is bounded by
/// `max_lines` and fits `max_width` in the bundled Source Serif 4 Regular metrics at `size`.
pub fn peek_excerpt(
    blocks: &[Block],
    start: usize,
    end_excl: usize,
    size: f32,
    max_width: f32,
    max_lines: usize,
) -> (String, usize) {
    let Some(prose) = opening_prose(blocks, start, end_excl) else {
        return (String::new(), 0);
    };
    let metrics = source_serif_regular();
    let max_width = if max_width.is_finite() {
        max_width.max(1.0)
    } else {
        1.0
    };
    let max_lines = max_lines.max(1);
    let total_chars = prose.chars().count();
    let mut capped: String = if total_chars > PEEK_MAX_CHARS {
        prose.chars().take(PEEK_MAX_CHARS).collect()
    } else {
        prose.to_string()
    };
    let mut truncated = total_chars > PEEK_MAX_CHARS;

    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut words = capped.split_whitespace().peekable();
    for word in words.by_ref() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if metrics.measure_px(&candidate, size) <= max_width {
            current = candidate;
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if lines.len() >= max_lines {
            truncated = true;
            break;
        }
        if metrics.measure_px(word, size) <= max_width {
            current = word.to_string();
        } else {
            // Hard-break an over-long token so the peek never overflows its box.
            for ch in word.chars() {
                let mut trial = current.clone();
                trial.push(ch);
                if metrics.measure_px(&trial, size) <= max_width {
                    current = trial;
                } else {
                    if !current.is_empty() {
                        lines.push(std::mem::take(&mut current));
                    }
                    if lines.len() >= max_lines {
                        truncated = true;
                        break;
                    }
                    current.push(ch);
                }
            }
            if lines.len() >= max_lines && !current.is_empty() {
                // The remaining word tail must be dropped when the line budget is exhausted.
                current.clear();
                truncated = true;
            }
        }
    }
    if !current.is_empty() {
        if lines.len() < max_lines {
            lines.push(current);
        } else {
            truncated = true;
        }
    }
    if words.peek().is_some() {
        truncated = true;
    }
    if truncated {
        loop {
            if lines.is_empty() {
                lines.push(PEEK_ELLIPSIS.to_string());
                break;
            }
            let last_idx = lines.len() - 1;
            let trimmed = lines[last_idx].trim_end().to_string();
            let trial = format!("{trimmed}{PEEK_ELLIPSIS}");
            if metrics.measure_px(&trial, size) <= max_width {
                lines[last_idx] = trial;
                break;
            }
            if let Some(pos) = trimmed.rfind(' ') {
                lines[last_idx] = trimmed[..pos].to_string();
            } else if lines.len() > 1 {
                lines.pop();
            } else {
                lines[last_idx] = PEEK_ELLIPSIS.to_string();
                break;
            }
        }
    }
    if lines.is_empty() {
        return (String::new(), 0);
    }
    let line_count = lines.len().min(max_lines);
    let text = lines.join(" ");
    capped.clear();
    (text, line_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::markdown::parse_markdown;

    #[test]
    fn extracts_exact_h2_h3_ranges_skipping_h1_and_empty_sections() {
        let md = "# Paper Title\n\nIntro paragraph.\n\n## Section One\n\nBody one.\n\n### Sub One\n\nSub body.\n\n## Section Two\n\n### Empty Sub\n\n## Section Three\n\nBody three.\n";
        let blocks = parse_markdown(md);
        let sections = extract_section_ranges(&blocks);
        let ranges: Vec<(usize, u8, usize, usize)> = sections
            .iter()
            .map(|s| (s.heading_index, s.level, s.body_start, s.end_excl))
            .collect();
        // Blocks: 0 H1, 1 intro, 2 H2 One, 3 Body one, 4 H3 Sub One, 5 Sub body,
        // 6 H2 Two, 7 H3 Empty Sub, 8 H2 Three, 9 Body three.
        assert_eq!(
            ranges,
            vec![
                (2, 2, 3, 6), // H2 Section One spans body + nested H3 subsection
                (4, 3, 5, 6), // H3 Sub One nests inside H2 Section One
                (6, 2, 7, 8), // H2 Section Two contains only the H3 heading block
                (8, 2, 9, 10), // H2 Section Three to EOF
            ],
            "H1 and the empty H3 (block 7) must be omitted"
        );
        assert_eq!(sections[0].fold_end_inclusive(), 5);
        assert_eq!(sections[0].end_excl - sections[0].heading_index, 4);
        assert!(section_for_heading(&sections, 0).is_none(), "H1 never folds");
        assert!(section_for_heading(&sections, 7).is_none(), "empty H3 never folds");
        assert!(section_for_heading(&sections, 4).is_some());
    }

    #[test]
    fn h4_does_not_end_h3_fold() {
        let md = "## Two\n\nBody.\n\n### Three\n\nA.\n\n#### Four\n\nB.\n\n##### Five\n\n###### Six\n\nC.\n\n> ## Quoted\n\n- # Listed\n\nD.\n\n### Next\n\nE.\n\n## Last\n\nF.\n";
        let blocks = parse_markdown(md);
        let at = |text: &str| blocks.iter().position(|b| b.text == text).expect(text);
        let ranges: Vec<_> = extract_section_ranges(&blocks)
            .iter()
            .map(|s| (s.heading_index, s.level, s.end_excl))
            .collect();
        assert_eq!(
            ranges,
            [
                (at("Two"), 2, at("Last")),
                (at("Three"), 3, at("Next")),
                (at("Next"), 3, at("Last")),
                (at("Last"), 2, blocks.len()),
            ],
            "only H2 and H3 fold, and only a peer or a parent ends them"
        );
        assert_eq!(blocks[at("Five")].heading_level(), Some(5));
    }

    #[test]
    fn section_with_no_body_or_only_trailing_heading_is_omitted() {
        let blocks = parse_markdown("## Only Heading\n");
        assert!(extract_section_ranges(&blocks).is_empty());
        let blocks = parse_markdown("## One\n\n## Two\n\nBody.\n");
        let sections = extract_section_ranges(&blocks);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].heading_index, 1, "empty H2 One is omitted");
    }

    #[test]
    fn peek_excerpt_is_bounded_ellipsized_and_uses_opening_prose() {
        let long = "Reading is an act of construction. ".repeat(12);
        let md = format!("## Section\n\n{long}\n\nSecond paragraph.\n");
        let blocks = parse_markdown(&md);
        let sections = extract_section_ranges(&blocks);
        let (text, lines) = peek_excerpt(&blocks, sections[0].body_start, sections[0].end_excl, 14.0, 264.0, 3);
        assert!(text.starts_with("Reading is an act of construction."));
        assert!(
            text.ends_with(PEEK_ELLIPSIS),
            "truncated peek must end in true U+2026 ellipsis: {text:?}"
        );
        assert!(!text.contains("..."), "peek must never use three ASCII periods: {text:?}");
        assert!((1..=3).contains(&lines), "peek lines must stay within 3: {lines}");
        let metrics = source_serif_regular();
        assert!(
            metrics.wrap_line_count(&text, 14.0, 264.0) <= 3,
            "peek must fit within 3 wrapped lines: {text:?}"
        );
        assert!(!text.contains("Second paragraph"));
    }

    #[test]
    fn peek_placement_clamps_to_viewport_and_avoids_open_margin_cards() {
        let empty: [(f32, f32); 0] = [];
        assert_eq!(place_peek_y(558.0, 136.0, 4.0, 620.0, &empty), Some(558.0));
        // A spine near the bottom clamps the peek up so the whole card stays readable.
        assert_eq!(place_peek_y(760.0, 136.0, 4.0, 620.0, &empty), Some(620.0));
        // An open margin card overlapping the aligned slot pushes the peek to the nearest
        // collision-free gap (708 = card bottom 700 + 8 gap) rather than covering it.
        let occupied = [(600.0, 700.0)];
        assert_eq!(place_peek_y(620.0, 136.0, 4.0, 900.0, &occupied), Some(708.0));
        // When every nearby slot is occupied the peek is suppressed cleanly.
        let blocked = [(0.0, 1000.0)];
        assert_eq!(place_peek_y(200.0, 136.0, 4.0, 900.0, &blocked), None);
    }
}
