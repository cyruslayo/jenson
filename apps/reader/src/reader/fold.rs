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

    /// Number of blocks absorbed into the fold spine (heading + body blocks).
    #[inline]
    pub fn block_count(&self) -> usize {
        self.end_excl.saturating_sub(self.heading_index)
    }
}

fn heading_level(block: &Block) -> Option<u8> {
    match block.kind {
        BlockKind::Heading(level) => Some(level),
        _ => None,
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
        let Some(level) = heading_level(block) else {
            continue;
        };
        if level != 2 && level != 3 {
            continue;
        }
        let mut end = h + 1;
        while end < blocks.len() {
            if let Some(next_level) = heading_level(&blocks[end])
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

/// First readable prose block (paragraph, quote, or list item) inside the section body.
fn opening_prose<'a>(blocks: &'a [Block], range: &SectionRange) -> Option<&'a str> {
    let end = range.end_excl.min(blocks.len());
    let mut i = range.body_start.min(end);
    while i < end {
        let block = &blocks[i];
        if !matches!(block.kind, BlockKind::Heading(_) | BlockKind::Code) {
            let text = block.label.trim();
            if !text.is_empty() {
                return Some(text);
            }
        }
        i += 1;
    }
    None
}

/// Builds a cleanly ellipsized 2-3 line preview of the folded section's opening prose for the
/// Option A margin peek card. Returns `(text, line_count)`; `line_count` is bounded by
/// `max_lines` and fits `max_width` in the bundled Source Serif 4 Regular metrics at `size`.
pub fn peek_excerpt(
    blocks: &[Block],
    range: &SectionRange,
    size: f32,
    max_width: f32,
    max_lines: usize,
) -> (String, usize) {
    let Some(prose) = opening_prose(blocks, range) else {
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
                lines.push("…".to_string());
                break;
            }
            let last_idx = lines.len() - 1;
            let trimmed = lines[last_idx].trim_end().to_string();
            let trial = format!("{trimmed}…");
            if metrics.measure_px(&trial, size) <= max_width {
                lines[last_idx] = trial;
                break;
            }
            if let Some(pos) = trimmed.rfind(' ') {
                lines[last_idx] = trimmed[..pos].to_string();
            } else if lines.len() > 1 {
                lines.pop();
            } else {
                lines[last_idx] = "…".to_string();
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
        assert_eq!(sections[0].block_count(), 4);
        assert!(section_for_heading(&sections, 0).is_none(), "H1 never folds");
        assert!(section_for_heading(&sections, 7).is_none(), "empty H3 never folds");
        assert!(section_for_heading(&sections, 4).is_some());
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
        let (text, lines) = peek_excerpt(&blocks, &sections[0], 14.0, 264.0, 3);
        assert!(text.starts_with("Reading is an act of construction."));
        assert!(text.ends_with('…'), "truncated peek must ellipsize cleanly: {text:?}");
        assert!((1..=3).contains(&lines), "peek lines must stay within 3: {lines}");
        let metrics = source_serif_regular();
        assert!(
            metrics.wrap_line_count(&text, 14.0, 264.0) <= 3,
            "peek must fit within 3 wrapped lines: {text:?}"
        );
        assert!(!text.contains("Second paragraph"));
    }
}
