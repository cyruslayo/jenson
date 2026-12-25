//! Markdown for the paper-quiet shell: `rune-markdown` events folded into a flat list of blocks.
//!
//! Every text-bearing block carries its rendered plain text, with spans, links, strikes, and table
//! cells recorded as UTF-8 byte ranges into it. Micro-typography (curly quotes, dashes, glued
//! citations) is applied here and not by the parser, so it stays what it was in M1-M5.

use std::collections::HashSet;
use std::ops::Range;

use rune::Span;
use rune_markdown::{Alignment, Event, LinkType, Options, Parser, Tag, TagEnd};

use super::{code_bg, secondary_ink};

/// Deepest nesting drawn. Deeper content keeps its text and stops indenting.
const MAX_QUOTES: usize = 5;
const MAX_INDENT: u8 = 6;
pub const TABLE_TEXT_SIZE: f32 = 16.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// Level `1..=6`.
    Heading(u8),
    Paragraph,
    Quote,
    ListItem { ordered: bool, marker: String },
    Code,
    /// Shown as written: raw HTML, display math, and YAML front matter.
    Source,
    Table(Table),
    Rule,
}

/// A GFM table over its block's text: cells joined by `\t`, rows by `\n`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub align: Vec<Alignment>,
    /// Byte range of every cell. Row 0 is the header; every row has the same number of cells.
    pub rows: Vec<Vec<Range<usize>>>,
}

/// One block quote around a block, outermost first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteLevel {
    /// Blocks inside the same quote share this.
    pub id: u32,
    /// List steps between this quote and what encloses it.
    pub indent: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRange {
    pub range: Range<usize>,
    pub dest: String,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub text: String,
    pub spans: Vec<Span>,
    pub label: String,
    pub links: Vec<LinkRange>,
    pub strikes: Vec<Range<usize>>,
    pub quotes: Vec<QuoteLevel>,
    /// List steps inside the innermost quote, or from the column when there is none.
    pub indent: u8,
    /// Inside a quote or a list.
    pub nested: bool,
    /// `Some(checked)` for a task-list item. Its marker is then empty.
    pub task: Option<bool>,
    /// GitHub-style anchor of a heading, unique in the document.
    pub slug: Option<String>,
}

impl Block {
    /// Level of a heading that structures the document. A heading quoted or listed inside other
    /// content neither opens nor ends a section.
    pub fn heading_level(&self) -> Option<u8> {
        match self.kind {
            BlockKind::Heading(level) if !self.nested => Some(level),
            _ => None,
        }
    }

    /// Text a highlight or the reading place may attach to. Table cells cannot be selected yet, so
    /// nothing may resolve into them either.
    pub fn anchor_text(&self) -> &str {
        match self.kind {
            BlockKind::Table(_) => "",
            _ => &self.text,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    code: bool,
    /// Image placeholder.
    figure: bool,
}

/// Rendered inline text of one block, one table cell, or one gloss body.
#[derive(Clone, Debug, Default)]
pub struct Inline {
    pub plain: String,
    pub spans: Vec<Span>,
    pub links: Vec<LinkRange>,
    pub strikes: Vec<Range<usize>>,
}

struct InlineBuilder {
    plain: String,
    spans: Vec<Span>,
    links: Vec<LinkRange>,
    strikes: Vec<Range<usize>>,
    /// Where the links and strikes still open began.
    open_links: Vec<(usize, String)>,
    open_strikes: Vec<usize>,
    base_size: f32,
}

impl InlineBuilder {
    fn new(base_size: f32) -> Self {
        Self {
            plain: String::new(),
            spans: Vec::new(),
            links: Vec::new(),
            strikes: Vec::new(),
            open_links: Vec::new(),
            open_strikes: Vec::new(),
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
        if style.bold || style.italic || style.code || style.figure {
            let mut span = Span::new(start, end);
            if style.bold {
                span = span.weight(700.0);
            }
            if style.italic || style.figure {
                span = span.italic();
            }
            if style.figure {
                span = span.color(secondary_ink());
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
        if matches!(last, '\u{00A0}' | '[' | '\n') {
            return;
        }
        let old_len = self.plain.len();
        let replaced = last.is_whitespace();
        if replaced {
            self.plain.truncate(old_len - last.len_utf8());
        }
        self.plain.push('\u{00A0}');
        let new_len = self.plain.len();
        if replaced {
            // What ended with the old space ends with the new one.
            for span in &mut self.spans {
                if span.end as usize == old_len {
                    span.end = new_len as u32;
                }
            }
            for range in self.links.iter_mut().map(|l| &mut l.range).chain(&mut self.strikes) {
                if range.end == old_len {
                    range.end = new_len;
                }
            }
        }
        // What opened right after it still does.
        for start in self.open_links.iter_mut().map(|l| &mut l.0).chain(&mut self.open_strikes) {
            if *start == old_len {
                *start = new_len;
            }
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

/// Builds one run of inline content from parser events.
struct Inliner<'s> {
    source: &'s str,
    out: InlineBuilder,
    bold: u32,
    italic: u32,
    /// Prose waiting for its end: the parser splits text at every possible delimiter, while quotes
    /// and dashes have to see their neighbours.
    run: String,
    /// Alt text collected inside this many nested images.
    images: u32,
    alt: String,
    /// Links written out as their source: `[1]` stays a citation even where `[1]: url` exists.
    literal_links: u32,
    /// Inside `<https://…>`, whose text is an address and not prose.
    verbatim: bool,
    /// Whether a hard break may start a new line here.
    breaks: bool,
    /// Text as written, for heading anchors.
    raw: String,
}

impl<'s> Inliner<'s> {
    fn new(source: &'s str, base_size: f32, breaks: bool) -> Self {
        Self {
            source,
            out: InlineBuilder::new(base_size),
            bold: 0,
            italic: 0,
            run: String::new(),
            images: 0,
            alt: String::new(),
            literal_links: 0,
            verbatim: false,
            breaks,
            raw: String::new(),
        }
    }

    fn style(&self) -> InlineStyle {
        InlineStyle {
            bold: self.bold > 0,
            italic: self.italic > 0,
            ..InlineStyle::default()
        }
    }

    fn flush(&mut self) {
        let run = std::mem::take(&mut self.run);
        self.out.push_prose(&run, self.style());
    }

    /// Text the typography must leave alone.
    fn literal(&mut self, text: &str, style: InlineStyle) {
        self.flush();
        self.out.push_raw(text, style);
    }

    fn event(&mut self, event: &Event<'_>, range: Range<usize>) {
        if self.literal_links > 0 {
            match event {
                Event::Start(Tag::Link { .. }) => self.literal_links += 1,
                Event::End(TagEnd::Link) => self.literal_links -= 1,
                _ => {}
            }
            return;
        }
        if self.images > 0 {
            match event {
                Event::Start(Tag::Image { .. }) => self.images += 1,
                Event::End(TagEnd::Image) => {
                    self.images -= 1;
                    if self.images == 0 {
                        self.figure();
                    }
                }
                Event::Text(t) | Event::Code(t) => self.alt.push_str(t),
                Event::SoftBreak | Event::HardBreak => self.alt.push(' '),
                _ => {}
            }
            return;
        }
        match event {
            Event::Text(text) => {
                self.raw.push_str(text);
                let source = self.source.get(range.clone()).unwrap_or_default();
                let escaped = text.len() == 1
                    && text.as_bytes()[0].is_ascii_punctuation()
                    && self.source[..range.start].ends_with('\\');
                // Entities differ from their source.
                if self.verbatim || escaped || source != text.as_ref() {
                    self.literal(text, self.style());
                } else {
                    self.run.push_str(text);
                }
            }
            Event::Code(code) => {
                self.raw.push_str(code);
                let style = InlineStyle { code: true, ..self.style() };
                self.literal(code, style);
            }
            Event::InlineMath(math) => self.source_text(&format!("${math}$")),
            Event::DisplayMath(math) => self.source_text(&format!("$${math}$$")),
            Event::Html(html) | Event::InlineHtml(html) => self.source_text(html),
            Event::SoftBreak => {
                self.raw.push(' ');
                self.run.push(' ');
            }
            Event::HardBreak => {
                self.raw.push(' ');
                if self.breaks {
                    self.literal("\n", InlineStyle::default());
                } else {
                    self.run.push(' ');
                }
            }
            Event::Start(tag) => self.open(tag, range),
            Event::End(tag) => self.close(tag),
            Event::FootnoteReference(_) | Event::Rule | Event::TaskListMarker(_) => {}
        }
    }

    fn source_text(&mut self, text: &str) {
        self.raw.push_str(text);
        self.literal(&text.replace(['\n', '\t'], " "), self.style());
    }

    fn open(&mut self, tag: &Tag<'_>, range: Range<usize>) {
        match tag {
            Tag::Strong => {
                self.flush();
                self.bold += 1;
            }
            Tag::Emphasis => {
                self.flush();
                self.italic += 1;
            }
            Tag::Strikethrough => {
                self.flush();
                self.out.open_strikes.push(self.out.plain.len());
            }
            Tag::Image { .. } => {
                self.images = 1;
                self.alt.clear();
            }
            Tag::Link { link_type, dest_url, .. } => {
                let written = self.source.get(range).unwrap_or_default();
                if matches!(link_type, LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut)
                    && is_citation_run(written)
                {
                    self.run.push_str(written);
                    self.literal_links = 1;
                    return;
                }
                self.flush();
                self.verbatim = matches!(link_type, LinkType::Autolink | LinkType::Email);
                let dest = match link_type {
                    LinkType::Email if !dest_url.starts_with("mailto:") => format!("mailto:{dest_url}"),
                    _ => dest_url.trim().to_string(),
                };
                self.out.open_links.push((self.out.plain.len(), dest));
            }
            _ => {}
        }
    }

    fn close(&mut self, tag: &TagEnd) {
        self.flush();
        match tag {
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => {
                let end = self.out.plain.len();
                if let Some(start) = self.out.open_strikes.pop()
                    && start < end
                {
                    self.out.strikes.push(start..end);
                }
            }
            TagEnd::Link => {
                self.verbatim = false;
                let end = self.out.plain.len();
                if let Some((start, dest)) = self.out.open_links.pop()
                    && start < end
                    && !dest.is_empty()
                {
                    self.out.links.push(LinkRange { range: start..end, dest });
                }
            }
            _ => {}
        }
    }

    fn figure(&mut self) {
        let alt = self.alt.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = if alt.is_empty() { "[Figure]".to_string() } else { format!("[Figure: {alt}]") };
        self.literal(&text, InlineStyle { figure: true, ..self.style() });
    }

    fn finish(mut self) -> (Inline, String) {
        self.flush();
        let inline = Inline {
            plain: self.out.plain,
            spans: self.out.spans,
            links: self.out.links,
            strikes: self.out.strikes,
        };
        (inline, self.raw)
    }
}

/// `[1]`, `[^2]`, `[1][2]`: bracketed numbers and nothing else.
fn is_citation_run(written: &str) -> bool {
    let mut rest = written;
    while let Some(len) = citation_len(rest) {
        rest = &rest[len..];
    }
    rest.is_empty() || rest == "[]"
}

pub fn options() -> Options {
    // Smart punctuation is ours, `[^1]` belongs to the glosses, and GFM mode would drop `[!NOTE]`.
    Options::ENABLE_TABLES
        .union(Options::ENABLE_STRIKETHROUGH)
        .union(Options::ENABLE_TASKLISTS)
        .union(Options::ENABLE_MATH)
        .union(Options::ENABLE_AUTOLINKS)
}

pub fn parse_inline(text: &str, base_size: f32) -> Inline {
    let mut inliner = Inliner::new(text, base_size, false);
    for (event, range) in Parser::new_inline(text, options()).into_offset_iter() {
        inliner.event(&event, range);
    }
    inliner.finish().0
}

/// Lowercase letters, digits, `-` and `_`, with spaces as `-`: GitHub's heading anchors.
pub fn slugify(heading: &str) -> String {
    heading
        .trim()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Bytes of a leading YAML front matter block, closing fence included. `0` without one.
pub fn front_matter_len(source: &str) -> usize {
    let Some(body) = source.strip_prefix("---\n") else {
        return 0;
    };
    if !body.lines().next().is_some_and(|line| line.contains(':')) {
        return 0;
    }
    let mut at = source.len() - body.len();
    for line in body.split_inclusive('\n') {
        at += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return at;
        }
    }
    0
}

/// Line endings as `\n`, without a byte-order mark.
pub fn normalize(source: &str) -> String {
    source
        .strip_prefix('\u{FEFF}')
        .unwrap_or(source)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

enum Container {
    Quote(u32),
    List(Option<u64>),
    Item,
}

struct Marker {
    ordered: bool,
    text: String,
    task: Option<bool>,
}

struct OpenText<'s> {
    heading: Option<u8>,
    marker: Option<Marker>,
    inliner: Inliner<'s>,
    /// Opened by loose text in a tight item, so no event closes it.
    implicit: bool,
    /// Display math seen, as long as nothing else was.
    only_math: Option<String>,
}

struct OpenTable<'s> {
    align: Vec<Alignment>,
    rows: Vec<Vec<Range<usize>>>,
    inline: Inline,
    cell: Option<Inliner<'s>>,
}

struct Walker<'s> {
    source: &'s str,
    blocks: Vec<Block>,
    stack: Vec<Container>,
    marker: Option<Marker>,
    text: Option<OpenText<'s>>,
    table: Option<OpenTable<'s>>,
    /// Code or HTML collected as written.
    verbatim: Option<String>,
    next_quote: u32,
    slugs: HashSet<String>,
}

pub fn parse_markdown(source: &str) -> Vec<Block> {
    let normalized = normalize(source);
    let (front, body) = normalized.split_at(front_matter_len(&normalized));
    let mut walker = Walker {
        source: body,
        blocks: Vec::new(),
        stack: Vec::new(),
        marker: None,
        text: None,
        table: None,
        verbatim: None,
        next_quote: 0,
        slugs: HashSet::new(),
    };
    if !front.is_empty() {
        walker.push_source(BlockKind::Source, front);
    }
    for (event, range) in Parser::new_ext(body, options()).into_offset_iter() {
        walker.event(&event, range);
    }
    walker.blocks
}

impl<'s> Walker<'s> {
    fn event(&mut self, event: &Event<'_>, range: Range<usize>) {
        if let Some(verbatim) = &mut self.verbatim {
            match event {
                Event::Text(text) | Event::Html(text) => verbatim.push_str(text),
                Event::End(end @ (TagEnd::CodeBlock | TagEnd::HtmlBlock)) => {
                    let text = self.verbatim.take().unwrap_or_default();
                    let kind = if matches!(end, TagEnd::CodeBlock) { BlockKind::Code } else { BlockKind::Source };
                    self.push_source(kind, &text);
                }
                _ => {}
            }
            return;
        }
        if self.table.is_some() {
            self.table_event(event, range);
            return;
        }
        match event {
            Event::Start(Tag::Paragraph) => self.open_text(None, false),
            Event::Start(Tag::Heading { level, .. }) => {
                self.end_item_text();
                self.open_text(Some(*level as u8), false);
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => self.close_text(),
            Event::Start(Tag::BlockQuote(_)) => {
                self.end_item_text();
                self.stack.push(Container::Quote(self.next_quote));
                self.next_quote += 1;
            }
            Event::Start(Tag::List(first)) => {
                self.end_item_text();
                self.stack.push(Container::List(*first));
            }
            Event::Start(Tag::Item) => {
                let marker = self.next_marker();
                self.marker = Some(marker);
                self.stack.push(Container::Item);
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item) => {
                self.end_item_text();
                self.stack.pop();
            }
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock) => {
                self.end_item_text();
                self.verbatim = Some(String::new());
            }
            Event::Start(Tag::Table(align)) => {
                self.end_item_text();
                self.table = Some(OpenTable {
                    align: align.clone(),
                    rows: Vec::new(),
                    inline: Inline::default(),
                    cell: None,
                });
            }
            Event::Rule => {
                self.end_item_text();
                let block = self.block(BlockKind::Rule, Inline::default());
                self.blocks.push(block);
            }
            Event::TaskListMarker(checked) => {
                let marker = match &mut self.text {
                    Some(text) => &mut text.marker,
                    None => &mut self.marker,
                };
                if let Some(marker) = marker {
                    marker.task = Some(*checked);
                    marker.text.clear();
                }
            }
            _ => {
                if self.text.is_none() {
                    self.open_text(None, true);
                }
                if let Some(text) = &mut self.text {
                    text.only_math = match (text.only_math.take(), event) {
                        (Some(seen), Event::DisplayMath(math)) => Some(seen + &format!("$${math}$$\n")),
                        (seen, Event::SoftBreak) => seen,
                        _ => None,
                    };
                    text.inliner.event(event, range);
                }
            }
        }
    }

    fn next_marker(&mut self) -> Marker {
        let bullets = self
            .stack
            .iter()
            .filter(|c| matches!(c, Container::List(None)))
            .count();
        let (ordered, text) = match self.stack.last_mut() {
            Some(Container::List(Some(number))) => {
                let text = format!("{number}.");
                *number += 1;
                (true, text)
            }
            // Alternate, so a nested list is told apart by more than its indent.
            _ => (false, if bullets % 2 == 1 { "•" } else { "–" }.to_string()),
        };
        Marker { ordered, text, task: None }
    }

    fn open_text(&mut self, heading: Option<u8>, implicit: bool) {
        let marker = match heading {
            None => self.marker.take(),
            Some(_) => None,
        };
        let quoted = self.stack.iter().any(|c| matches!(c, Container::Quote(_)));
        let size = match heading {
            Some(1) => 30.0,
            Some(2) => 22.0,
            None if quoted => 17.0,
            _ => 18.0,
        };
        // A forced line start would hang at a list item's marker, and headings stay on one line.
        let breaks = heading.is_none() && marker.is_none();
        self.text = Some(OpenText {
            heading,
            marker,
            inliner: Inliner::new(self.source, size, breaks),
            implicit,
            only_math: Some(String::new()),
        });
    }

    /// Before another block starts inside a list item: closes its loose text, or shows its marker
    /// on a line of its own when it had none.
    fn end_item_text(&mut self) {
        if self.text.as_ref().is_some_and(|t| t.implicit) {
            self.close_text();
        }
        if self.marker.is_some() {
            self.open_text(None, true);
            self.close_text();
        }
    }

    fn close_text(&mut self) {
        let Some(open) = self.text.take() else {
            return;
        };
        let math = open.only_math.filter(|m| !m.is_empty());
        let (inline, raw) = open.inliner.finish();
        if let Some(marker) = open.marker {
            let kind = BlockKind::ListItem { ordered: marker.ordered, marker: marker.text };
            let mut block = self.block(kind, inline);
            block.task = marker.task;
            self.blocks.push(block);
        } else if let Some(level) = open.heading {
            let mut block = self.block(BlockKind::Heading(level), inline);
            block.slug = Some(self.unique_slug(&raw));
            self.blocks.push(block);
        } else if let Some(math) = math {
            self.push_source(BlockKind::Source, &math);
        } else if !inline.plain.trim().is_empty() {
            let mut block = self.block(BlockKind::Paragraph, inline);
            if !block.quotes.is_empty() {
                block.kind = BlockKind::Quote;
            }
            self.blocks.push(block);
        }
    }

    fn unique_slug(&mut self, raw: &str) -> String {
        let base = slugify(raw);
        let mut slug = base.clone();
        let mut n = 0;
        while !self.slugs.insert(slug.clone()) {
            n += 1;
            slug = format!("{base}-{n}");
        }
        slug
    }

    fn push_source(&mut self, kind: BlockKind, text: &str) {
        let plain = text.strip_suffix('\n').unwrap_or(text).to_string();
        let block = self.block(kind, Inline { plain, ..Inline::default() });
        self.blocks.push(block);
    }

    /// A block at the current place among quotes and lists.
    fn block(&self, kind: BlockKind, inline: Inline) -> Block {
        let mut quotes = Vec::new();
        let (mut steps, mut left) = (0u8, MAX_INDENT);
        // The outermost list hangs its markers in the page margin, so it takes no step.
        let mut hangs = true;
        for container in &self.stack {
            match container {
                Container::Quote(id) => {
                    if quotes.len() < MAX_QUOTES {
                        quotes.push(QuoteLevel { id: *id, indent: std::mem::take(&mut steps) });
                    }
                    hangs = false;
                }
                Container::List(_) if hangs => hangs = false,
                Container::List(_) if left > 0 => {
                    steps += 1;
                    left -= 1;
                }
                _ => {}
            }
        }
        Block {
            kind,
            label: inline.plain.clone(),
            text: inline.plain,
            spans: inline.spans,
            links: inline.links,
            strikes: inline.strikes,
            quotes,
            indent: steps,
            nested: !self.stack.is_empty(),
            task: None,
            slug: None,
        }
    }

    fn table_event(&mut self, event: &Event<'_>, range: Range<usize>) {
        let Some(table) = &mut self.table else {
            return;
        };
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) => table.rows.push(Vec::new()),
            Event::Start(Tag::TableCell) => {
                table.cell = Some(Inliner::new(self.source, TABLE_TEXT_SIZE, false));
            }
            Event::End(TagEnd::TableCell) => table.close_cell(),
            Event::End(TagEnd::Table) => {
                if let Some(table) = self.table.take() {
                    let kind = BlockKind::Table(Table { align: table.align, rows: table.rows });
                    let block = self.block(kind, table.inline);
                    self.blocks.push(block);
                }
            }
            _ => {
                if let Some(cell) = &mut table.cell {
                    cell.event(event, range);
                }
            }
        }
    }
}

impl OpenTable<'_> {
    fn close_cell(&mut self) {
        let first_row = self.rows.len() == 1;
        let (Some(cell), Some(row)) = (self.cell.take(), self.rows.last_mut()) else {
            return;
        };
        let (cell, _) = cell.finish();
        let out = &mut self.inline;
        if !row.is_empty() {
            out.plain.push('\t');
        } else if !first_row {
            out.plain.push('\n');
        }
        let at = out.plain.len();
        // Both separators are one byte, and so is a space: ranges inside the cell still hold.
        out.plain.push_str(&cell.plain.replace(['\t', '\n'], " "));
        row.push(at..out.plain.len());
        let shift = |r: Range<usize>| r.start + at..r.end + at;
        out.spans.extend(cell.spans.into_iter().map(|s| Span {
            start: s.start + at as u32,
            end: s.end + at as u32,
            ..s
        }));
        out.links.extend(cell.links.into_iter().map(|l| LinkRange { range: shift(l.range), ..l }));
        out.strikes.extend(cell.strikes.into_iter().map(shift));
    }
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

    fn kinds(blocks: &[Block]) -> Vec<&BlockKind> {
        blocks.iter().map(|b| &b.kind).collect()
    }

    fn linked(block: &Block) -> Vec<(&str, &str)> {
        block.links.iter().map(|l| (&block.text[l.range.clone()], l.dest.as_str())).collect()
    }

    fn item(marker: &str) -> BlockKind {
        BlockKind::ListItem {
            ordered: marker.ends_with('.'),
            marker: marker.to_string(),
        }
    }

    #[test]
    fn gfm_constructs_parse() {
        let md = "\
# Real files

| Name | Score [1] | Note |
|:-----|:---------:|-----:|
| *Ada* | 1,204 | \"quoted\" [site](https://a.test) |
| | ~~2~~ | a \\| b |

- one
  - two
    1. three
- [ ] open
- [x] done

> outer
>
> > inner
>
> - quoted item

---

#### Real files

~~gone~~ and ![A chart](x.png) and ![](y.png).

$$
a_1 * b
$$

<div align=\"center\">raw *html*</div>
";
        let blocks = parse_markdown(md);
        let BlockKind::Table(table) = &blocks[1].kind else {
            panic!("expected a table, got {:?}", blocks[1].kind);
        };
        assert_eq!(table.align, [Alignment::Left, Alignment::Center, Alignment::Right]);
        let text = &blocks[1].text;
        assert_eq!(
            text,
            "Name\tScore\u{a0}[1]\tNote\nAda\t1,204\t“quoted” site\n\t2\ta | b"
        );
        let cells: Vec<Vec<&str>> =
            table.rows.iter().map(|row| row.iter().map(|r| &text[r.clone()]).collect()).collect();
        assert_eq!(cells[0], ["Name", "Score\u{a0}[1]", "Note"]);
        assert_eq!(cells[1], ["Ada", "1,204", "“quoted” site"]);
        assert_eq!(cells[2], ["", "2", "a | b"]);
        let italic = blocks[1].spans.iter().find(|s| s.italic).expect("italic cell");
        assert_eq!(&text[italic.start as usize..italic.end as usize], "Ada");
        assert_eq!(linked(&blocks[1]), [("site", "https://a.test")]);
        assert_eq!(blocks[1].strikes.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(), ["2"]);
        assert_eq!(blocks[1].anchor_text(), "", "highlights never anchor in a table");

        assert_eq!(kinds(&blocks[2..7]), [&item("•"), &item("–"), &item("1."), &item(""), &item("")]);
        assert_eq!(blocks[2..7].iter().map(|b| b.indent).collect::<Vec<_>>(), [0, 1, 2, 0, 0]);
        assert_eq!((blocks[5].task, blocks[6].task, blocks[2].task), (Some(false), Some(true), None));
        assert_eq!((blocks[5].text.as_str(), blocks[6].text.as_str()), ("open", "done"));

        let quotes: Vec<_> = blocks[7..10]
            .iter()
            .map(|b| (b.text.as_str(), b.quotes.iter().map(|q| q.id).collect::<Vec<_>>(), b.indent))
            .collect();
        assert_eq!(quotes, [("outer", vec![0], 0), ("inner", vec![0, 1], 0), ("quoted item", vec![0], 1)]);
        assert_eq!(kinds(&blocks[7..10]), [&BlockKind::Quote, &BlockKind::Quote, &item("•")]);

        assert_eq!(blocks[10].kind, BlockKind::Rule);
        assert_eq!(blocks[10].text, "");
        assert_eq!(blocks[11].kind, BlockKind::Heading(4));
        assert_eq!(blocks[0].slug.as_deref(), Some("real-files"));
        assert_eq!(blocks[11].slug.as_deref(), Some("real-files-1"));

        assert_eq!(blocks[12].text, "gone and [Figure: A chart] and [Figure].");
        assert_eq!(blocks[12].strikes, std::slice::from_ref(&(0..4)));
        assert_eq!((&blocks[13].kind, blocks[13].text.as_str()), (&BlockKind::Source, "$$\na_1 * b\n$$"));
        assert_eq!(blocks[14].kind, BlockKind::Source);
        assert_eq!(blocks[14].text, "<div align=\"center\">raw *html*</div>");
        assert_eq!(blocks.len(), 15);
    }

    #[test]
    fn bold_italic_and_fences_in_lists_leave_no_stray_marks() {
        let blocks = parse_markdown(
            "A ***strong slant*** here.\n\n1. Run this:\n\n   ```sh\n   cargo test\n     --all\n   ```\n\n   Then read on.\n2. Next\n",
        );
        assert_eq!(blocks[0].text, "A strong slant here.");
        assert!(blocks[0].spans.iter().any(|s| s.italic && s.weight == Some(700.0)));
        assert_eq!(
            kinds(&blocks[1..]),
            [&item("1."), &BlockKind::Code, &BlockKind::Paragraph, &item("2.")]
        );
        assert_eq!(blocks[2].text, "cargo test\n  --all");
    }

    #[test]
    fn links_keep_their_text_and_address() {
        let blocks = parse_markdown(
            "See [the \"guide\" [9]](guide.md#start), <me@a.test>, https://a.test/x--y and [Two][b].\n\nCite [1] and [1][2] not [three][1].\n\n[b]: #two\n[1]: https://one.test\n[2]: https://two.test\n",
        );
        let text = &blocks[0].text;
        assert_eq!(text, "See the “guide”\u{a0}[9], me@a.test, https://a.test/x--y and Two.");
        assert_eq!(
            linked(&blocks[0]),
            [
                ("the “guide”\u{a0}[9]", "guide.md#start"),
                ("me@a.test", "mailto:me@a.test"),
                ("https://a.test/x--y", "https://a.test/x--y"),
                ("Two", "#two"),
            ]
        );
        assert_eq!(blocks[1].text, "Cite\u{a0}[1] and\u{a0}[1]\u{a0}[2] not three.");
        assert_eq!(linked(&blocks[1]), [("three", "https://one.test")]);
    }

    #[test]
    fn front_matter_breaks_escapes_and_entities_read_as_written() {
        let blocks = parse_markdown("\u{feff}---\r\ntitle: A \"B\"\r\n---\r\n\r\nOne  \r\ntwo \\*three\\* &quot;x&quot; -- four\r\n");
        assert_eq!((&blocks[0].kind, blocks[0].text.as_str()), (&BlockKind::Source, "---\ntitle: A \"B\"\n---"));
        assert_eq!(blocks[1].text, "One\ntwo *three* \"x\" – four");
        // A rule at the very top is still a rule.
        assert_eq!(parse_markdown("---\n\nText\n\n---\n")[0].kind, BlockKind::Rule);
    }

    #[test]
    fn slugs_match_github() {
        for (heading, slug) in [
            ("Hello, World!", "hello-world"),
            ("  2.1 Layout & Type  ", "21-layout--type"),
            ("snake_case -- `Code`", "snake_case----code"),
            ("Über Größe", "über-größe"),
        ] {
            assert_eq!(slugify(heading), slug);
        }
    }

    #[test]
    fn any_input_yields_ranges_inside_its_text() {
        const PIECES: [&str; 28] = [
            "a", " ", "\n", "\n\n", "*", "**", "_", "~~", "`", "[1]", "[^2]: ", "[", "](", ")", "![", "|", "|-|-|\n",
            "> ", "- ", "1. ", "    ", "---\n", "\"", "α", "$$", "<b>", "- [x] ", "\\",
        ];
        bolero::check!().with_type::<Vec<u8>>().for_each(|picks| {
            let md: String = picks.iter().take(60).map(|&p| PIECES[p as usize % PIECES.len()]).collect();
            let source = crate::reader::gloss::strip_footnote_definition_lines(&md);
            let blocks = parse_markdown(&source);
            let gloss = crate::reader::gloss::parse_gloss_document(&md, &blocks);
            assert_eq!(gloss.cue_blocks.len(), blocks.len());
            for (block, cues) in blocks.iter().zip(&gloss.cue_blocks) {
                let mut ranges: Vec<Range<usize>> = block.strikes.clone();
                ranges.extend(block.spans.iter().map(|s| s.start as usize..s.end as usize));
                ranges.extend(block.links.iter().map(|l| l.range.clone()));
                ranges.extend(cues.iter().map(|c| c.start..c.end));
                for range in ranges {
                    assert!(range.start < range.end, "{md:?}: {range:?}");
                    assert!(block.text.get(range.clone()).is_some(), "{md:?}: {range:?}");
                }
                if let BlockKind::Table(table) = &block.kind {
                    let cells = |row: &Vec<Range<usize>>| {
                        row.iter().map(|r| &block.text[r.clone()]).collect::<Vec<_>>().join("\t")
                    };
                    let rows: Vec<_> = table.rows.iter().map(cells).collect();
                    assert_eq!(rows.join("\n"), block.text);
                    assert!(table.rows.iter().all(|r| r.len() == table.align.len()));
                }
            }
        });
    }
}
