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
    ListItem { ordered: bool, marker: String },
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

    fn last_char(&self) -> Option<char> {
        self.plain.chars().next_back()
    }

    fn push_raw(&mut self, text: &str, style: InlineStyle) {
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
                let optical = ((self.base_size * 0.86) * 2.0).round() / 2.0;
                span = span
                    .mono()
                    .size(optical.clamp(12.0, 28.0))
                    .bg(code_bg(), 2.5);
            }
            self.spans.push(span);
        }
    }

    fn flush_chunk(&mut self, buf: &mut String, style: InlineStyle) {
        if !buf.is_empty() {
            let chunk = std::mem::take(buf);
            self.push_raw(&chunk, style);
        }
    }

    /// Replaces the whitespace before an inline citation with a non-breaking space so `[1]`
    /// never orphans at the start of a line.
    fn glue_citation(&mut self) {
        let Some(last) = self.last_char() else {
            return;
        };
        if last == '\u{00A0}' || last == '[' {
            return;
        }
        if last.is_whitespace() {
            let old_len = self.plain.len();
            let last_len = last.len_utf8();
            self.plain.truncate(old_len - last_len);
            self.plain.push('\u{00A0}');
            let new_len = self.plain.len() as u32;
            for span in &mut self.spans {
                if span.end as usize == old_len {
                    span.end = new_len;
                }
            }
        } else {
            self.plain.push('\u{00A0}');
        }
    }

    /// Appends prose with deterministic micro-typography: curly quotes/apostrophes, en/em dashes,
    /// ellipses, and non-breaking citation glue. Inline code bypasses this via `push_raw`.
    fn push_prose(&mut self, text: &str, style: InlineStyle) {
        if text.is_empty() {
            return;
        }
        let mut buf = String::new();
        let mut i = 0usize;
        while i < text.len() {
            let rest = &text[i..];
            let ch = rest.chars().next().unwrap_or('\0');

            if ch == '['
                && let Some(len) = citation_len(rest)
            {
                self.flush_chunk(&mut buf, style);
                self.glue_citation();
                self.push_raw(&rest[..len], style);
                i += len;
                continue;
            }

            if rest.starts_with("---") {
                buf.push('—');
                i += 3;
                continue;
            }
            if rest.starts_with("--") {
                buf.push('–');
                i += 2;
                continue;
            }
            if rest.starts_with("...") {
                buf.push('…');
                i += 3;
                continue;
            }

            let prev = buf.chars().next_back().or_else(|| self.last_char());
            let next = rest[ch.len_utf8()..].chars().next();

            match ch {
                '"' => {
                    let open = prev.is_none_or(|c| {
                        c.is_whitespace()
                            || matches!(c, '(' | '[' | '{' | '—' | '–' | '“' | '‘')
                    });
                    buf.push(if open { '“' } else { '”' });
                    i += 1;
                }
                '\'' => {
                    let prev_alnum = prev.is_some_and(|c| c.is_alphanumeric());
                    let next_alnum = next.is_some_and(|c| c.is_alphanumeric());
                    let open_ctx = prev.is_none_or(|c| {
                        c.is_whitespace() || matches!(c, '(' | '[' | '{' | '—' | '–')
                    });
                    let out = if prev_alnum && next_alnum {
                        '’'
                    } else if open_ctx {
                        if next.is_some_and(|c| c.is_ascii_digit()) {
                            '’'
                        } else {
                            '‘'
                        }
                    } else {
                        '’'
                    };
                    buf.push(out);
                    i += 1;
                }
                _ => {
                    buf.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
        self.flush_chunk(&mut buf, style);
    }
}

fn citation_len(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut j = 1usize;
    if bytes.get(j) == Some(&b'^') {
        j += 1;
    }
    let digits_start = j;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j > digits_start && bytes.get(j) == Some(&b']') {
        Some(j + 1)
    } else {
        None
    }
}

fn is_ascii_punctuation(c: char) -> bool {
    c.is_ascii_punctuation()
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
            let mut buf = [0u8; 4];
            b.push_raw(next.encode_utf8(&mut buf), style);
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
            b.push_raw(code, code_style);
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
            b.push_raw(&rest[..ch.len_utf8()], style);
            i += ch.len_utf8();
            continue;
        }

        let run_start = i;
        while i < s.len() {
            let c = s[i..].chars().next().unwrap_or('\0');
            if matches!(c, '\\' | '`' | '*' | '_') {
                break;
            }
            i += c.len_utf8();
        }
        if i > run_start {
            b.push_prose(&s[run_start..i], style);
        } else {
            b.push_raw(&rest[..ch.len_utf8()], style);
            i += ch.len_utf8();
        }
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
                1 => 30.0,
                2 => 22.0,
                _ => 18.0,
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
                let inline = parse_inline(&joined, 17.0);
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
            let inline = parse_inline(&content, 18.0);
            blocks.push(Block {
                kind: BlockKind::ListItem { ordered, marker },
                label: inline.plain.clone(),
                text: inline.plain,
                spans: inline.spans,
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
        let inline = parse_inline(&joined, 18.0);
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
        assert_eq!(
            blocks[1].kind,
            BlockKind::ListItem {
                ordered: false,
                marker: "•".to_string()
            }
        );
        assert_eq!(blocks[1].text, "one");
        assert_eq!(
            blocks[2].kind,
            BlockKind::ListItem {
                ordered: false,
                marker: "•".to_string()
            }
        );
        assert_eq!(
            blocks[3].kind,
            BlockKind::ListItem {
                ordered: true,
                marker: "1.".to_string()
            }
        );
        assert_eq!(blocks[3].text, "first");
        assert_eq!(
            blocks[4].kind,
            BlockKind::ListItem {
                ordered: true,
                marker: "2.".to_string()
            }
        );
        assert_eq!(blocks[4].text, "second");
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

    #[test]
    fn smart_punctuation_applies_to_prose_only() {
        let md = "He said \"don't wait -- it's 'fine'...\" --- really.\n\nUse `\"raw\" -- 'code' ...` here.\n\n```text\n\"raw\" -- 'x' ... ---\n```\n";
        let blocks = parse_markdown(md);
        assert_eq!(
            blocks[0].label,
            "He said “don’t wait – it’s ‘fine’…” — really."
        );
        assert_eq!(
            blocks[1].label,
            "Use \"raw\" -- 'code' ... here."
        );
        assert_eq!(blocks[1].spans.len(), 1, "inline code span must survive");
        assert_eq!(blocks[2].kind, BlockKind::Code);
        assert_eq!(blocks[2].text, "\"raw\" -- 'x' ... ---");
    }

    #[test]
    fn citations_are_glued_with_nbsp_in_prose_only() {
        let md = "A claim [1] and another [12].\n\nSee `arr[1]` and `x [2]`.\n\n```text\nvalue [3]\n```\n";
        let blocks = parse_markdown(md);
        assert_eq!(
            blocks[0].label,
            "A claim\u{00A0}[1] and another\u{00A0}[12]."
        );
        assert!(!blocks[0].label.contains(" [1]"));
        assert!(!blocks[0].label.contains(" [12]"));
        assert_eq!(blocks[1].label, "See arr[1] and x [2].");
        assert_eq!(blocks[2].text, "value [3]");
    }

    #[test]
    fn inline_code_keeps_optical_size_for_body_prose() {
        let blocks = parse_markdown("Prose with `code` here.");
        assert_eq!(blocks[0].spans.len(), 1);
        assert!(blocks[0].spans[0].mono);
        assert_eq!(blocks[0].spans[0].size, Some(15.5));
    }

    #[test]
    fn smart_punctuation_preserves_span_byte_ranges() {
        let blocks = parse_markdown("A **\"quoted\" -- bold** claim [1].");
        let b = &blocks[0];
        assert_eq!(b.label, "A “quoted” – bold claim\u{00A0}[1].");
        assert!(b.spans.iter().any(|s| s.weight == Some(700.0)));
        for span in &b.spans {
            assert!(span.start < span.end);
            assert!(b.text.is_char_boundary(span.start as usize));
            assert!(b.text.is_char_boundary(span.end as usize));
        }
    }

}
