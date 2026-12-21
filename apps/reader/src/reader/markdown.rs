//! A small, dependency-free Markdown reader for the paper-quiet shell.
//!
//! It intentionally supports the subset the reader shell renders: ATX headings (H1-H3),
//! paragraphs, blockquotes, bulleted/numbered list items, fenced code blocks, and inline bold,
//! italic, and code spans. Unicode text (including math glyphs) is preserved byte-for-byte and
//! every span is recorded as a UTF-8 byte range into the block's rendered plain text.

use rune::Span;

use super::code_bg;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Heading(u8),
    Paragraph,
    Quote,
    ListItem { ordered: bool },
    Code,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub text: String,
    pub spans: Vec<Span>,
    pub label: String,
}

impl Block {
    pub fn heading_level(&self) -> Option<u8> {
        match self.kind {
            BlockKind::Heading(level) => Some(level),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    code: bool,
}

struct InlineBuilder {
    plain: String,
    spans: Vec<Span>,
    base_size: f32,
}

impl InlineBuilder {
    fn new(base_size: f32) -> Self {
        Self {
            plain: String::new(),
            spans: Vec::new(),
            base_size,
        }
    }

    fn push_text(&mut self, text: &str, style: InlineStyle) {
        if text.is_empty() {
            return;
        }
        let start = self.plain.len();
        self.plain.push_str(text);
        let end = self.plain.len();
        if style.bold || style.italic || style.code {
            let mut span = Span::new(start, end);
            if style.bold {
                span = span.weight(700.0);
            }
            if style.italic {
                span = span.italic();
            }
            if style.code {
                span = span
                    .mono()
                    .size((self.base_size * 0.9).max(12.0))
                    .bg(code_bg(), 3.0);
            }
            self.spans.push(span);
        }
    }
}

fn is_ascii_punctuation(c: char) -> bool {
    c.is_ascii_punctuation()
}

fn push_literal_char(b: &mut InlineBuilder, ch: char, style: InlineStyle) {
    let mut buf = [0u8; 4];
    b.push_text(ch.encode_utf8(&mut buf), style);
}

fn parse_inline_into(s: &str, style: InlineStyle, b: &mut InlineBuilder) {
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        let ch = rest.chars().next().unwrap_or('\0');

        if ch == '\\'
            && let Some(next) = rest[1..].chars().next()
            && is_ascii_punctuation(next)
        {
            push_literal_char(b, next, style);
            i += 1 + next.len_utf8();
            continue;
        }

        if ch == '`'
            && let Some(rel) = rest[1..].find('`')
        {
            let mut code = &rest[1..1 + rel];
            if code.len() >= 2 && code.starts_with(' ') && code.ends_with(' ') {
                code = &code[1..code.len() - 1];
            }
            let code_style = InlineStyle { code: true, ..style };
            b.push_text(code, code_style);
            i += 1 + rel + 1;
            continue;
        }

        let double = if rest.starts_with("**") {
            Some("**")
        } else if rest.starts_with("__") {
            Some("__")
        } else {
            None
        };
        if let Some(marker) = double
            && let Some(rel) = rest[2..].find(marker)
            && rel > 0
        {
            let inner = &rest[2..2 + rel];
            let bold_style = InlineStyle { bold: true, ..style };
            parse_inline_into(inner, bold_style, b);
            i += 2 + rel + 2;
            continue;
        }

        if ch == '*' || ch == '_' {
            let prev_is_word = if i == 0 {
                false
            } else {
                s[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric())
            };
            let next = rest[1..].chars().next();
            let can_open = next.is_some_and(|c| !c.is_whitespace())
                && !(ch == '_' && prev_is_word);
            if can_open
                && let Some(rel) = find_closing_single(&rest[1..], ch)
                && rel > 0
            {
                let inner = &rest[1..1 + rel];
                let italic_style = InlineStyle { italic: true, ..style };
                parse_inline_into(inner, italic_style, b);
                i += 1 + rel + 1;
                continue;
            }
        }

        push_literal_char(b, ch, style);
        i += ch.len_utf8();
    }
}

fn find_closing_single(s: &str, marker: char) -> Option<usize> {
    for (idx, c) in s.char_indices() {
        if c != marker {
            continue;
        }
        if marker == '_' {
            let after_word = s[idx + c.len_utf8()..]
                .chars()
                .next()
                .is_some_and(|next| next.is_alphanumeric());
            if after_word {
                continue;
            }
        }
        return Some(idx);
    }
    None
}

pub struct Inline {
    pub plain: String,
    pub spans: Vec<Span>,
}

pub fn parse_inline(text: &str, base_size: f32) -> Inline {
    let mut b = InlineBuilder::new(base_size);
    parse_inline_into(text, InlineStyle::default(), &mut b);
    Inline {
        plain: b.plain,
        spans: b.spans,
    }
}

fn is_fence(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let ch = t.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = t.chars().take_while(|&c| c == ch).count();
    (count >= 3).then_some((ch, count))
}

fn is_fence_close(line: &str, fence: char, min_len: usize) -> bool {
    let t = line.trim_start();
    let count = t.chars().take_while(|&c| c == fence).count();
    count >= min_len && t[count..].trim().is_empty()
}

fn heading_info(line: &str) -> Option<(u8, &str)> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let after = &line[hashes..];
    if !after.is_empty() && !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let content = after.trim();
    let content = content.trim_end_matches('#').trim_end();
    Some((hashes.min(3) as u8, content))
}

fn is_horizontal_rule(line: &str) -> bool {
    let t = line.trim();
    if t.len() < 3 {
        return false;
    }
    let first = t.chars().next().unwrap_or('\0');
    if first != '-' && first != '*' && first != '_' {
        return false;
    }
    t.chars().all(|c| c == first || c == ' ')
        && t.chars().filter(|&c| c == first).count() >= 3
}

fn list_item_info(line: &str) -> Option<(bool, String, &str)> {
    let s = line.trim_start();
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(bullet) {
            return Some((false, "•".to_string(), rest.trim_start()));
        }
    }
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 9 {
        let after_digits = &s[digits..];
        if let Some(rest) = after_digits
            .strip_prefix('.')
            .or_else(|| after_digits.strip_prefix(')'))
            && (rest.starts_with(' ') || rest.starts_with('\t'))
        {
            let marker = format!("{}.", &s[..digits]);
            return Some((true, marker, rest.trim_start()));
        }
    }
    None
}

fn starts_block(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('>')
        || is_fence(line).is_some()
        || heading_info(t).is_some()
        || is_horizontal_rule(line)
        || list_item_info(line).is_some()
}

pub fn parse_markdown(source: &str) -> Vec<Block> {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        if let Some((fence, min_len)) = is_fence(line) {
            i += 1;
            let mut code_lines: Vec<&str> = Vec::new();
            while i < lines.len() {
                if is_fence_close(lines[i], fence, min_len) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            let text = code_lines.join("\n");
            blocks.push(Block {
                kind: BlockKind::Code,
                label: text.clone(),
                text,
                spans: Vec::new(),
            });
            continue;
        }

        if let Some((level, content)) = heading_info(line) {
            let base_size = match level {
                1 => 28.0,
                2 => 21.0,
                _ => 17.5,
            };
            let inline = parse_inline(content, base_size);
            blocks.push(Block {
                kind: BlockKind::Heading(level),
                label: inline.plain.clone(),
                text: inline.plain,
                spans: inline.spans,
            });
            i += 1;
            continue;
        }

        if is_horizontal_rule(line) {
            i += 1;
            continue;
        }

        if line.trim_start().starts_with('>') {
            let mut quote_lines: Vec<String> = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim_start();
                let Some(rest) = t.strip_prefix('>') else {
                    break;
                };
                let rest = rest.strip_prefix(' ').unwrap_or(rest);
                quote_lines.push(rest.trim_end().to_string());
                i += 1;
            }
            let mut para: Vec<&str> = Vec::new();
            let flush_quote = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
                if para.is_empty() {
                    return;
                }
                let joined = para.join(" ");
                let inline = parse_inline(&joined, 16.5);
                blocks.push(Block {
                    kind: BlockKind::Quote,
                    label: inline.plain.clone(),
                    text: inline.plain,
                    spans: inline.spans,
                });
                para.clear();
            };
            for q in &quote_lines {
                if q.trim().is_empty() {
                    flush_quote(&mut para, &mut blocks);
                } else {
                    para.push(q.as_str());
                }
            }
            flush_quote(&mut para, &mut blocks);
            continue;
        }

        if let Some((ordered, marker, first)) = list_item_info(line) {
            let mut content = first.trim().to_string();
            i += 1;
            while i < lines.len() {
                let next = lines[i];
                if next.trim().is_empty() {
                    break;
                }
                if starts_block(next) {
                    break;
                }
                if next.starts_with(' ') || next.starts_with('\t') {
                    content.push(' ');
                    content.push_str(next.trim());
                    i += 1;
                } else {
                    break;
                }
            }
            let inline = parse_inline(&content, 17.0);
            let prefix = format!("{marker}  ");
            let shift = prefix.len() as u32;
            let spans = inline
                .spans
                .into_iter()
                .map(|span| Span {
                    start: span.start + shift,
                    end: span.end + shift,
                    ..span
                })
                .collect();
            let text = format!("{prefix}{}", inline.plain);
            blocks.push(Block {
                kind: BlockKind::ListItem { ordered },
                label: inline.plain,
                text,
                spans,
            });
            continue;
        }

        let mut para_lines: Vec<&str> = vec![line.trim()];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            if next.trim().is_empty() || starts_block(next) {
                break;
            }
            para_lines.push(next.trim());
            i += 1;
        }
        let joined = para_lines.join(" ");
        let inline = parse_inline(&joined, 17.0);
        if !inline.plain.trim().is_empty() {
            blocks.push(Block {
                kind: BlockKind::Paragraph,
                label: inline.plain.clone(),
                text: inline.plain,
                spans: inline.spans,
            });
        }
    }

    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_and_paragraphs() {
        let blocks = parse_markdown("# Title\n\nFirst paragraph.\n\n## Section\n\n### Sub\n\nSecond.");
        assert_eq!(blocks.len(), 5);
        assert_eq!(blocks[0].kind, BlockKind::Heading(1));
        assert_eq!(blocks[0].label, "Title");
        assert_eq!(blocks[1].kind, BlockKind::Paragraph);
        assert_eq!(blocks[1].label, "First paragraph.");
        assert_eq!(blocks[2].kind, BlockKind::Heading(2));
        assert_eq!(blocks[3].kind, BlockKind::Heading(3));
        assert_eq!(blocks[4].label, "Second.");
    }

    #[test]
    fn parses_quotes_lists_and_fences() {
        let md = "> A quoted line.\n> Second line.\n\n- one\n- two\n\n1. first\n2. second\n\n```text\nalpha = 1\n```\n";
        let blocks = parse_markdown(md);
        assert_eq!(blocks[0].kind, BlockKind::Quote);
        assert_eq!(blocks[0].label, "A quoted line. Second line.");
        assert_eq!(blocks[1].kind, BlockKind::ListItem { ordered: false });
        assert!(blocks[1].text.starts_with("•  one"));
        assert_eq!(blocks[2].kind, BlockKind::ListItem { ordered: false });
        assert_eq!(blocks[3].kind, BlockKind::ListItem { ordered: true });
        assert!(blocks[3].text.starts_with("1.  first"));
        assert_eq!(blocks[4].kind, BlockKind::ListItem { ordered: true });
        assert!(blocks[4].text.starts_with("2.  second"));
        assert_eq!(blocks[5].kind, BlockKind::Code);
        assert_eq!(blocks[5].text, "alpha = 1");
    }

    #[test]
    fn parses_inline_formatting_and_unicode_math() {
        let blocks = parse_markdown("A **bold** and *italic* claim about α, θ, and `sum` with ∑ notation.");
        assert_eq!(blocks.len(), 1);
        let b = &blocks[0];
        assert_eq!(b.label, "A bold and italic claim about α, θ, and sum with ∑ notation.");
        assert!(b.spans.iter().any(|s| s.weight == Some(700.0)));
        assert!(b.spans.iter().any(|s| s.italic));
        assert!(b.spans.iter().any(|s| s.mono));
        for s in &b.spans {
            assert!(s.start < s.end);
            assert!(b.text.is_char_boundary(s.start as usize));
            assert!(b.text.is_char_boundary(s.end as usize));
        }
    }

    #[test]
    fn does_not_treat_snake_case_underscores_as_emphasis() {
        let blocks = parse_markdown("Keep `reading_state` and reading_state intact, but _emphasize_ this.");
        assert_eq!(blocks[0].label, "Keep reading_state and reading_state intact, but emphasize this.");
        assert!(blocks[0].spans.iter().any(|s| s.mono));
        assert!(blocks[0].spans.iter().any(|s| s.italic));
    }

    #[test]
    fn handles_long_unwrapped_tokens_and_empty_input() {
        let long = format!("https://example.test/{}", "a".repeat(240));
        let blocks = parse_markdown(&format!("Before {long} after."));
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].label.contains(&long));
        assert!(parse_markdown("").is_empty());
        assert!(parse_markdown("   \n\n\t\n").is_empty());
    }

    #[test]
    fn unclosed_fence_and_unmatched_markers_do_not_panic() {
        let blocks = parse_markdown("```text\nunclosed **bold\n");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind, BlockKind::Code);
        let inline = parse_markdown("An unmatched ** marker and * star and ` tick");
        assert_eq!(inline.len(), 1);
        assert!(inline[0].label.contains("**"));
    }
}
