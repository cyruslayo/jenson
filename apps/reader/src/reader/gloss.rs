//! Real Markdown gloss extraction, responsive margin geometry, measured-height bridge,
//! and card copy for UI Milestone 2.
//!
//! This module is pure data and geometry (no Rune widgets) so the parser and fixed-point layout
//! math stay unit-testable. `reader/mod.rs` owns the Rune shell wiring and `fluid-gloss` state.

use std::collections::BTreeMap;

use fluid_gloss::{GlossId, SubPx};
use rune::Span;

use super::markdown::{Block, BlockKind, parse_inline};
use super::metrics::{source_serif_italic, source_serif_regular};

/// Minimum viewport width for the wide margin lane.
pub const MARGIN_MIN_WIDTH: f32 = 1120.0;
/// Left breathing margin at `1120 px`.
pub const MARGIN_LEFT_AT_MIN: f32 = 64.0;
/// Left breathing margin at `>= 1280 px`.
pub const MARGIN_LEFT_AT_MAX: f32 = 192.0;
/// Width at which the left margin finishes easing to its maximum.
pub const MARGIN_EASE_MAX_WIDTH: f32 = 1280.0;
/// Margin card width in wide mode.
pub const MARGIN_CARD_W: f32 = 292.0;
/// Gutter between the reading column and the margin card lane.
pub const MARGIN_GUTTER: f32 = 36.0;
/// Minimum clearance between the margin card lane and the scrollbar rail.
#[allow(dead_code)]
pub const MARGIN_RAIL_CLEARANCE: f32 = 24.0;
/// Interline nested-card horizontal indent.
pub const INTERLINE_NESTED_INDENT: f32 = 20.0;
/// Wide nested margin-card horizontal indent.
pub const MARGIN_NESTED_INDENT: f32 = 12.0;
/// Card body font size and leading.
pub const CARD_BODY_SIZE: f32 = 14.5;
pub const CARD_BODY_LH: f32 = 21.0;
/// Horizontal card padding.
pub const CARD_PAD_X: f32 = 14.0;
/// Vertical card padding in margin mode.
pub const CARD_PAD_Y_MARGIN: f32 = 12.0;
/// Vertical card padding in interline mode (fluid-gloss adds 8 px breathing pad).
pub const CARD_PAD_Y_INTERLINE: f32 = 14.0;
/// Header row height and gap before the body text.
pub const CARD_HEADER_H: f32 = 18.0;
pub const CARD_HEADER_GAP: f32 = 6.0;
/// Height reserved for a subtle "Depth limit" note.
pub const DEPTH_NOTICE_H: f32 = 16.0;
/// fluid-gloss interline breathing pad.
pub const INTERLINE_PAD_PX: f32 = 8.0;
/// Virtual-clock open/close duration in milliseconds.
pub const GLOSS_ANIM_MS: u64 = 180;
/// First gloss id used for defined terms / symbols (citations use their reference number).
pub const TERM_GLOSS_BASE: u32 = 1000;

pub fn subpx_from_px(px: f32) -> SubPx {
    let safe = if px.is_finite() { px.max(0.0) } else { 0.0 };
    SubPx((safe * 256.0).round() as i64)
}

/// True when the viewport is wide enough for the margin lane.
pub fn is_margin_mode(win_w: f32) -> bool {
    win_w.is_finite() && win_w >= MARGIN_MIN_WIDTH
}

/// Left breathing margin in wide mode: eases linearly from 64 px at 1120 px to 192 px at 1280 px.
pub fn margin_left(win_w: f32) -> f32 {
    let w = if win_w.is_finite() { win_w.max(0.0) } else { 0.0 };
    if w < MARGIN_MIN_WIDTH {
        return MARGIN_LEFT_AT_MIN;
    }
    let t = ((w - MARGIN_MIN_WIDTH) / (MARGIN_EASE_MAX_WIDTH - MARGIN_MIN_WIDTH))
        .clamp(0.0, 1.0);
    MARGIN_LEFT_AT_MIN + (MARGIN_LEFT_AT_MAX - MARGIN_LEFT_AT_MIN) * t
}

/// Non-overlap invariant for wide mode:
/// `left_margin + 660 + 36 + 292 + 24 + 12 <= width` for every width `>= 1120`.
#[allow(dead_code)]
pub fn margin_lane_fits(win_w: f32, column_w: f32, scrollbar_w: f32) -> bool {
    if !is_margin_mode(win_w) {
        return true;
    }
    let lhs = margin_left(win_w)
        + column_w
        + MARGIN_GUTTER
        + MARGIN_CARD_W
        + MARGIN_RAIL_CLEARANCE
        + scrollbar_w;
    lhs <= win_w + 0.001
}

/// Left x coordinate of the margin card lane for a viewport width.
#[allow(dead_code)]
pub fn margin_lane_x(win_w: f32, column_w: f32) -> f32 {
    margin_left(win_w) + column_w + MARGIN_GUTTER
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CueKind {
    Citation,
    Term,
}

#[derive(Clone, Debug)]
pub struct Cue {
    /// Byte range in the block's rendered plain text (`Block::text`).
    pub start: usize,
    pub end: usize,
    pub gloss_id: GlossId,
    pub kind: CueKind,
    /// Exact authored text to draw in the cue slot (e.g. `[1]`, `α`, `span anchor`).
    pub display: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlossKind {
    Reference { number: u32 },
    Notation { term_index: usize },
}

#[derive(Clone, Debug)]
pub struct GlossDef {
    pub id: GlossId,
    #[allow(dead_code)]
    pub kind: GlossKind,
    /// Marginalia header, e.g. `REFERENCE [1]` or `NOTATION · α`. The category prefix is
    /// uppercase while the symbol/term suffix keeps its literal authored case.
    pub header: String,
    /// Smart-punctuated plain card body.
    pub body: String,
    pub body_spans: Vec<Span>,
    /// Clickable nested citation cues inside `body`.
    pub nested_cues: Vec<Cue>,
}

impl GlossDef {
    /// Splits the header into its category prefix (`REFERENCE`, `NOTATION`, `GLOSSARY`) and
    /// the literal-case suffix (`[1]`, `α`, `span anchor`).
    pub fn header_parts(&self) -> (&str, &str) {
        match self.kind {
            GlossKind::Reference { .. } => {
                self.header.split_once(' ').unwrap_or((self.header.as_str(), ""))
            }
            GlossKind::Notation { .. } => {
                self.header.split_once(" · ").unwrap_or((self.header.as_str(), ""))
            }
        }
    }

    /// Symbols and glossary terms render in Source Serif 4 so Greek glyphs match the prose;
    /// reference markers keep the compact header sans face.
    pub fn header_label_uses_serif(&self) -> bool {
        matches!(self.kind, GlossKind::Notation { .. })
    }
}

#[derive(Clone, Debug, Default)]
pub struct GlossDocument {
    pub defs: Vec<GlossDef>,
    /// Per rendered block index: inline cues matched strictly in prose runs.
    pub cue_blocks: Vec<Vec<Cue>>,
}

impl GlossDocument {
    pub fn def(&self, id: GlossId) -> Option<&GlossDef> {
        self.defs.iter().find(|d| d.id == id)
    }

    #[allow(dead_code)]
    pub fn reference_count(&self) -> usize {
        self.defs
            .iter()
            .filter(|d| matches!(d.kind, GlossKind::Reference { .. }))
            .count()
    }

    #[allow(dead_code)]
    pub fn term_count(&self) -> usize {
        self.defs
            .iter()
            .filter(|d| matches!(d.kind, GlossKind::Notation { .. }))
            .count()
    }
}

#[derive(Default)]
struct RawGlosses {
    refs: BTreeMap<u32, String>,
    terms: Vec<RawTerm>,
}

struct RawTerm {
    kind_label: &'static str,
    term: String,
    body: String,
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

fn footnote_def(line: &str) -> Option<(u32, &str)> {
    let s = line.trim_start();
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
    if j == digits_start || bytes.get(j) != Some(&b']') || bytes.get(j + 1) != Some(&b':') {
        return None;
    }
    let number: u32 = s[digits_start..j].parse().ok()?;
    let body = s[j + 2..].trim_start();
    Some((number, body))
}

fn bracket_ref_def(line: &str) -> Option<(u32, &str)> {
    let s = line.trim_start();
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
    if j == digits_start || bytes.get(j) != Some(&b']') {
        return None;
    }
    let number: u32 = s[digits_start..j].parse().ok()?;
    let rest = s[j + 1..].trim_start();
    if rest.is_empty() {
        return None;
    }
    Some((number, rest))
}

fn numbered_ref_def(line: &str) -> Option<(u32, &str)> {
    let s = line.trim_start();
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let after = &s[digits..];
    let rest = after
        .strip_prefix('.')
        .or_else(|| after.strip_prefix(')'))?;
    if !(rest.starts_with(' ') || rest.starts_with('\t')) {
        return None;
    }
    let number: u32 = s[..digits].parse().ok()?;
    let body = rest.trim_start();
    if body.is_empty() {
        None
    } else {
        Some((number, body))
    }
}

fn strip_term_markup(s: &str) -> String {
    let mut t = s.trim();
    for marker in ["**", "__", "*", "_", "`"] {
        if t.len() >= 2 * marker.len()
            && t.starts_with(marker)
            && t.ends_with(marker)
        {
            t = &t[marker.len()..t.len() - marker.len()];
            break;
        }
    }
    t.trim().to_string()
}

fn strip_separator(s: &str) -> &str {
    let t = s.trim_start();
    for sep in ["—", "–", "-", ":", "="] {
        if let Some(rest) = t.strip_prefix(sep) {
            return rest.trim_start();
        }
    }
    t
}

fn parse_term_entry(content: &str) -> Option<(String, String)> {
    let s = content.trim();
    if s.is_empty() {
        return None;
    }
    // `- **term** — definition`, `- \`term\` — definition`, etc.
    if let Some(rest) = s.strip_prefix("**")
        && let Some(end) = rest.find("**")
    {
        let term = rest[..end].trim();
        let def = strip_separator(&rest[end + 2..]);
        if !term.is_empty() && !def.is_empty() {
            return Some((strip_term_markup(term), def.to_string()));
        }
    }
    if let Some(rest) = s.strip_prefix("`")
        && let Some(end) = rest.find('`')
    {
        let term = rest[..end].trim();
        let def = strip_separator(&rest[end + 1..]);
        if !term.is_empty() && !def.is_empty() {
            return Some((strip_term_markup(term), def.to_string()));
        }
    }
    if let Some(rest) = s.strip_prefix('*')
        && let Some(end) = rest.find('*')
    {
        let term = rest[..end].trim();
        let def = strip_separator(&rest[end + 1..]);
        if !term.is_empty() && !def.is_empty() {
            return Some((strip_term_markup(term), def.to_string()));
        }
    }
    for sep in [" — ", " – ", " - ", ": ", "—", "–"] {
        if let Some(idx) = s.find(sep) {
            let term = strip_term_markup(&s[..idx]);
            let def = s[idx + sep.len()..].trim();
            if !term.is_empty() && !def.is_empty() {
                return Some((term, def.to_string()));
            }
        }
    }
    None
}

fn list_content(line: &str) -> Option<&str> {
    let s = line.trim_start();
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(bullet) {
            return Some(rest.trim_start());
        }
    }
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 9 {
        let after = &s[digits..];
        if let Some(rest) = after.strip_prefix('.').or_else(|| after.strip_prefix(')'))
            && (rest.starts_with(' ') || rest.starts_with('\t'))
        {
            return Some(rest.trim_start());
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Body,
    References,
    Glossary,
    Notation,
}

fn raw_glosses(source: &str) -> RawGlosses {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut out = RawGlosses::default();
    let mut section = Section::Body;
    let mut fence: Option<(char, usize)> = None;
    let mut pending_ref: Option<u32> = None;
    let mut pending_term: Option<usize> = None;

    for &line in &lines {
        if let Some((f, min_len)) = fence {
            if is_fence_close(line, f, min_len) {
                fence = None;
            }
            continue;
        }
        if let Some((f, min_len)) = is_fence(line) {
            fence = Some((f, min_len));
            pending_ref = None;
            pending_term = None;
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            pending_ref = None;
            pending_term = None;
            continue;
        }
        if let Some((level, text)) = heading_info(line) {
            pending_ref = None;
            pending_term = None;
            if level == 2 || level == 1 {
                let lower = text.trim().to_ascii_lowercase();
                section = match lower.as_str() {
                    "references" => Section::References,
                    "glossary" => Section::Glossary,
                    "notation" => Section::Notation,
                    _ => Section::Body,
                };
            }
            continue;
        }

        // Footnote/reference definitions may appear in any section: `[^1]: ...` or `[1]: ...`.
        if let Some((number, body)) = footnote_def(line) {
            let entry = out.refs.entry(number).or_default();
            if !entry.is_empty() {
                entry.push(' ');
            }
            entry.push_str(body.trim());
            pending_ref = Some(number);
            pending_term = None;
            continue;
        }

        if let Some(number) = pending_ref
            && (line.starts_with(' ') || line.starts_with('\t'))
        {
            let entry = out.refs.entry(number).or_default();
            if !entry.is_empty() {
                entry.push(' ');
            }
            entry.push_str(trimmed);
            continue;
        }

        match section {
            Section::References => {
                if let Some((number, body)) = bracket_ref_def(line)
                    .or_else(|| numbered_ref_def(line))
                {
                    let entry = out.refs.entry(number).or_default();
                    if !entry.is_empty() {
                        entry.push(' ');
                    }
                    entry.push_str(body.trim());
                    pending_ref = Some(number);
                    pending_term = None;
                } else {
                    pending_ref = None;
                }
            }
            Section::Glossary | Section::Notation => {
                let kind_label = if section == Section::Glossary {
                    "GLOSSARY"
                } else {
                    "NOTATION"
                };
                if let Some(content) = list_content(line) {
                    if let Some((term, body)) = parse_term_entry(content) {
                        out.terms.push(RawTerm {
                            kind_label,
                            term,
                            body,
                        });
                        pending_term = Some(out.terms.len() - 1);
                    } else {
                        pending_term = None;
                    }
                    pending_ref = None;
                } else if let Some(idx) = pending_term
                    && (line.starts_with(' ') || line.starts_with('\t'))
                {
                    if let Some(term) = out.terms.get_mut(idx) {
                        if !term.body.is_empty() {
                            term.body.push(' ');
                        }
                        term.body.push_str(trimmed);
                    }
                } else {
                    pending_term = None;
                }
            }
            Section::Body => {
                pending_ref = None;
                pending_term = None;
            }
        }
    }
    out
}

/// Strips `[^n]: ...` / `[n]: ...` footnote definition blocks (and indented continuations) so the
/// page body does not render definitions twice. Fenced code is left untouched.
pub fn strip_footnote_definition_lines(source: &str) -> String {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    let mut in_def = false;
    for &line in &lines {
        if let Some((f, min_len)) = fence {
            out.push(line);
            if is_fence_close(line, f, min_len) {
                fence = None;
            }
            continue;
        }
        if let Some((f, min_len)) = is_fence(line) {
            fence = Some((f, min_len));
            in_def = false;
            out.push(line);
            continue;
        }
        if footnote_def(line).is_some() {
            in_def = true;
            continue;
        }
        if in_def && (line.starts_with(' ') || line.starts_with('\t')) && !line.trim().is_empty() {
            continue;
        }
        if !line.trim().is_empty() {
            in_def = false;
        }
        out.push(line);
    }
    out.join("\n")
}

fn in_ranges(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
    ranges.iter().any(|&(a, b)| start < b && end > a)
}

fn citation_at(s: &str, i: usize) -> Option<(u32, usize)> {
    let rest = &s[i..];
    let bytes = rest.as_bytes();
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
    if j == digits_start || bytes.get(j) != Some(&b']') {
        return None;
    }
    let number: u32 = rest[digits_start..j].parse().ok()?;
    Some((number, j + 1))
}

fn term_boundary_ok(text: &str, start: usize, end: usize, term: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let first = term.chars().next();
    let last = term.chars().next_back();
    let prev = text[..start].chars().next_back();
    let next = text[end..].chars().next();
    if first.is_some_and(is_word) && prev.is_some_and(is_word) {
        return false;
    }
    if last.is_some_and(is_word) && next.is_some_and(is_word) {
        return false;
    }
    true
}

fn collect_cues_in_text(
    text: &str,
    mono_ranges: &[(usize, usize)],
    refs: &BTreeMap<u32, String>,
    terms: &[(GlossId, String)],
    allow_terms: bool,
) -> Vec<Cue> {
    let mut cues: Vec<Cue> = Vec::new();
    let mut seen_gloss: Vec<GlossId> = Vec::new();
    let mut occupied: Vec<(usize, usize)> = mono_ranges.to_vec();

    // Citations first.
    let mut i = 0usize;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap_or('\0');
        let ch_len = ch.len_utf8();
        if ch == '['
            && let Some((number, len)) = citation_at(text, i)
        {
            let end = i + len;
            if refs.contains_key(&number)
                && !in_ranges(&occupied, i, end)
                && !seen_gloss.contains(&GlossId(number))
            {
                let id = GlossId(number);
                cues.push(Cue {
                    start: i,
                    end,
                    gloss_id: id,
                    kind: CueKind::Citation,
                    display: text[i..end].to_string(),
                });
                occupied.push((i, end));
                seen_gloss.push(id);
            }
            i = end;
            continue;
        }
        i += ch_len;
    }

    if allow_terms {
        // Longest defined terms first so multi-word terms win over symbols.
        let mut ordered: Vec<&(GlossId, String)> = terms.iter().collect();
        ordered.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
        for (id, term) in ordered {
            if term.is_empty() || seen_gloss.contains(id) {
                continue;
            }
            let mut from = 0usize;
            while from <= text.len() {
                let Some(rel) = text[from..].find(term.as_str()) else {
                    break;
                };
                let start = from + rel;
                let end = start + term.len();
                from = start + term.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                if !term_boundary_ok(text, start, end, term)
                    || in_ranges(&occupied, start, end)
                    || seen_gloss.contains(id)
                {
                    continue;
                }
                cues.push(Cue {
                    start,
                    end,
                    gloss_id: *id,
                    kind: CueKind::Term,
                    display: text[start..end].to_string(),
                });
                occupied.push((start, end));
                seen_gloss.push(*id);
                break;
            }
        }
    }

    cues.sort_by_key(|c| c.start);
    cues
}

fn block_is_definition_block(idx: usize, blocks: &[Block], section: &mut Section) -> bool {
    let block = &blocks[idx];
    if let BlockKind::Heading(level) = block.kind {
        if level <= 2 {
            let lower = block.label.trim().to_ascii_lowercase();
            *section = match lower.as_str() {
                "references" => Section::References,
                "glossary" => Section::Glossary,
                "notation" => Section::Notation,
                _ => Section::Body,
            };
        }
        return true;
    }
    match section {
        Section::References => {
            matches!(block.kind, BlockKind::Paragraph)
                && (bracket_ref_def(&block.label).is_some()
                    || numbered_ref_def(&block.label).is_some())
        }
        Section::Glossary | Section::Notation => matches!(block.kind, BlockKind::ListItem { .. }),
        Section::Body => false,
    }
}

/// Parses references, nested citation links, glossary/notation entries, and prose-only cues for
/// the rendered `blocks`.
pub fn parse_gloss_document(source: &str, blocks: &[Block]) -> GlossDocument {
    let raw = raw_glosses(source);

    let mut defs: Vec<GlossDef> = Vec::new();
    for (&number, body_raw) in &raw.refs {
        let inline = parse_inline(body_raw, CARD_BODY_SIZE);
        let nested = collect_cues_in_text(&inline.plain, &[], &raw.refs, &[], false)
            .into_iter()
            .filter(|cue| cue.gloss_id != GlossId(number))
            .collect();
        defs.push(GlossDef {
            id: GlossId(number),
            kind: GlossKind::Reference { number },
            header: format!("REFERENCE [{}]", number),
            body: inline.plain,
            body_spans: inline.spans,
            nested_cues: nested,
        });
    }

    let mut terms: Vec<(GlossId, String)> = Vec::new();
    for (idx, term) in raw.terms.iter().enumerate() {
        let id = GlossId(TERM_GLOSS_BASE + idx as u32);
        let inline = parse_inline(&term.body, CARD_BODY_SIZE);
        let nested = collect_cues_in_text(&inline.plain, &[], &raw.refs, &[], false);
        defs.push(GlossDef {
            id,
            kind: GlossKind::Notation { term_index: idx },
            header: format!("{} · {}", term.kind_label, term.term),
            body: inline.plain,
            body_spans: inline.spans,
            nested_cues: nested,
        });
        terms.push((id, term.term.clone()));
    }

    let mut cue_blocks = Vec::with_capacity(blocks.len());
    let mut section = Section::Body;
    for idx in 0..blocks.len() {
        let is_def = block_is_definition_block(idx, blocks, &mut section);
        let block = &blocks[idx];
        let eligible = !is_def
            && !matches!(
                block.kind,
                BlockKind::Heading(_) | BlockKind::Code
            );
        if !eligible || block.text.is_empty() {
            cue_blocks.push(Vec::new());
            continue;
        }
        let mono_ranges: Vec<(usize, usize)> = block
            .spans
            .iter()
            .filter(|s| s.mono)
            .map(|s| (s.start as usize, s.end as usize))
            .collect();
        cue_blocks.push(collect_cues_in_text(
            &block.text,
            &mono_ranges,
            &raw.refs,
            &terms,
            true,
        ));
    }

    GlossDocument { defs, cue_blocks }
}

fn wrap_lines_for(self_metrics: &super::metrics::FontMetrics, body: &str, max_width: f32) -> usize {
    self_metrics
        .wrap_line_count(body, CARD_BODY_SIZE, max_width)
        .max(1)
}

/// Full visual height of a margin card (root or nested) at `indent_px`.
pub fn margin_card_visual_height(def: &GlossDef, indent_px: f32, notice: bool) -> f32 {
    let card_w = (MARGIN_CARD_W - indent_px).max(80.0);
    let inner_w = (card_w - 2.0 * CARD_PAD_X).max(40.0);
    let lines = wrap_lines_for(source_serif_regular(), &def.body, inner_w) as f32;
    let body_h = lines * CARD_BODY_LH;
    let notice_h = if notice { DEPTH_NOTICE_H } else { 0.0 };
    2.0 * CARD_PAD_Y_MARGIN + CARD_HEADER_H + CARD_HEADER_GAP + body_h + notice_h
}

/// `fluid-gloss` content height (before its +8 px interline pad) for an interline card
/// `card_w` wide (padding included).
pub fn interline_card_content_height(def: &GlossDef, card_w: f32, notice: bool) -> f32 {
    let inner_w = (card_w - 2.0 * CARD_PAD_X).max(40.0);
    let lines = wrap_lines_for(source_serif_regular(), &def.body, inner_w) as f32;
    let body_h = lines * CARD_BODY_LH;
    let notice_h = if notice { DEPTH_NOTICE_H } else { 0.0 };
    2.0 * CARD_PAD_Y_INTERLINE + CARD_HEADER_H + CARD_HEADER_GAP + body_h + notice_h
}

/// Converts the semantic card height into the `fixed-point` content height `fluid-gloss` expects.
pub fn content_height_for(
    def: &GlossDef,
    margin_mode: bool,
    column_w: f32,
    depth: u8,
    notice: bool,
) -> SubPx {
    let depth_steps = (depth as f32).min(2.0);
    let px = if margin_mode {
        let indent = MARGIN_NESTED_INDENT * depth_steps;
        let visual = margin_card_visual_height(def, indent, notice);
        if depth == 0 {
            visual
        } else {
            // fluid-gloss routes depth > 0 to interline placement and adds +8 px pad.
            (visual - INTERLINE_PAD_PX).max(0.0)
        }
    } else {
        let indent = INTERLINE_NESTED_INDENT * depth_steps;
        let card_w = (column_w - indent).max(80.0);
        interline_card_content_height(def, card_w, notice)
    };
    subpx_from_px(px)
}

/// Width used when measuring a cue child glyph (exact TTF advance + small shaping slack).
pub fn cue_slot_width(display: &str, kind: CueKind, font_size: f32, italic: bool) -> f32 {
    let m = if italic {
        source_serif_italic()
    } else {
        source_serif_regular()
    };
    let size = match kind {
        CueKind::Citation => 15.5,
        CueKind::Term => font_size,
    };
    m.measure_px(display, size) + 0.6
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::markdown::parse_markdown;

    const SAMPLE_GLOSS_MD: &str = r#"# Title

A claim [1] and a term span anchor with code `span anchor [2]` only.

```text
span anchor [3]
```

## References

[1] First reference citing [2] and [3].
[2] Second reference.
[3] Third reference.

## Notation

- **α** — Scaling coefficient.
- **θ** — Threshold.

## Glossary

- **span anchor** — Durable quote-bound reference.
"#;

    #[test]
    fn parses_references_nested_citations_and_terms() {
        let blocks = parse_markdown(&strip_footnote_definition_lines(SAMPLE_GLOSS_MD));
        let doc = parse_gloss_document(SAMPLE_GLOSS_MD, &blocks);
        assert_eq!(doc.reference_count(), 3);
        assert_eq!(doc.term_count(), 3);
        let ref1 = doc.def(GlossId(1)).expect("reference 1");
        assert_eq!(ref1.header, "REFERENCE [1]");
        assert_eq!(
            ref1.nested_cues
                .iter()
                .map(|c| c.gloss_id.0)
                .collect::<Vec<_>>(),
            vec![2, 3],
            "reference [1] must expose nested [2] and [3] cues"
        );
        let alpha = doc.def(GlossId(TERM_GLOSS_BASE)).expect("alpha");
        assert_eq!(alpha.header, "NOTATION · α");
        assert!(alpha.body.contains("Scaling coefficient"));
        let anchor = doc.def(GlossId(TERM_GLOSS_BASE + 2)).expect("span anchor");
        assert_eq!(anchor.header, "GLOSSARY · span anchor");
    }

    #[test]
    fn header_prefix_uppercases_category_but_preserves_greek_case() {
        let src = "## Notation\n\n- **α** — Scaling coefficient.\n- **θ** — Threshold.\n\n## Glossary\n\n- **span anchor** — Durable reference.\n";
        let blocks = parse_markdown(src);
        let doc = parse_gloss_document(src, &blocks);
        let alpha = doc.def(GlossId(TERM_GLOSS_BASE)).expect("alpha");
        let theta = doc.def(GlossId(TERM_GLOSS_BASE + 1)).expect("theta");
        let anchor = doc.def(GlossId(TERM_GLOSS_BASE + 2)).expect("span anchor");
        assert_eq!(alpha.header, "NOTATION · α");
        assert_eq!(theta.header, "NOTATION · θ");
        assert_eq!(alpha.header_parts(), ("NOTATION", "α"));
        assert_eq!(theta.header_parts(), ("NOTATION", "θ"));
        assert_eq!(anchor.header_parts(), ("GLOSSARY", "span anchor"));
        assert_eq!(anchor.header, "GLOSSARY · span anchor");
        for (def, symbol) in [(&alpha, "α"), (&theta, "θ")] {
            assert!(def.header_label_uses_serif(), "math symbol must use serif face");
            assert!(!def.header.contains('Α'), "alpha must not be uppercased: {}", def.header);
            assert!(!def.header.contains('Θ'), "theta must not be uppercased: {}", def.header);
            assert_eq!(def.header_parts().1, symbol);
        }
        assert!(!anchor.header.contains("SPAN ANCHOR"));
        assert_eq!(anchor.header_parts().1, "span anchor");
    }

    #[test]
    fn cues_match_prose_only_never_inline_code_or_fences() {
        let src = "Prose [1] and span anchor. Code `[2] span anchor`.

```
[1] span anchor
```

## References

[1] Ref one. See [2].
[2] Ref two.

## Glossary

- **span anchor** — A durable reference.
";
        let blocks = parse_markdown(src);
        let doc = parse_gloss_document(src, &blocks);
        let prose = &doc.cue_blocks[0];
        let kinds: Vec<(usize, u32, CueKind)> = prose
            .iter()
            .map(|c| (c.start, c.gloss_id.0, c.kind))
            .collect();
        assert_eq!(kinds.len(), 2, "prose has one citation and one term cue");
        let cite_at = blocks[0].text.find("[1]").expect("citation in prose");
        assert!(kinds.contains(&(cite_at, 1, CueKind::Citation)));
        assert!(
            prose
                .iter()
                .any(|c| c.gloss_id == GlossId(TERM_GLOSS_BASE) && c.display == "span anchor")
        );
        assert!(
            !prose.iter().any(|c| blocks[0].spans.iter().any(|s| {
                s.mono && c.start >= s.start as usize && c.end <= s.end as usize
            })),
            "no cue may sit inside inline code"
        );
        let fenced = doc
            .cue_blocks
            .iter()
            .enumerate()
            .find(|(i, _)| matches!(blocks[*i].kind, BlockKind::Code))
            .map(|(_, cues)| cues.len())
            .unwrap_or(0);
        assert_eq!(fenced, 0, "fenced blocks never emit cues");
    }

    #[test]
    fn footnote_definitions_parse_and_strip_without_panicking_on_messy_files() {
        let messy = "```\n[^9]: inside fence\n```\n\nBody [^1] here.\n\n[^1]: First note.\n    Continued line.\n[^2]: Second [^1] note.\n";
        let stripped = strip_footnote_definition_lines(messy);
        assert!(!stripped.contains("[^1]: First note."));
        assert!(stripped.contains("[^9]: inside fence"), "fenced text stays untouched");
        let blocks = parse_markdown(&stripped);
        let doc = parse_gloss_document(messy, &blocks);
        let note1 = doc.def(GlossId(1)).expect("footnote 1");
        assert!(note1.body.contains("Continued line"));
        let note2 = doc.def(GlossId(2)).expect("footnote 2");
        assert!(note2.nested_cues.iter().any(|c| c.gloss_id == GlossId(1)));
        // Reference-free and messy documents never panic.
        let empty = parse_gloss_document("plain prose with [1] but no definitions\n\n```\nunclosed\n", &parse_markdown("plain prose with [1] but no definitions\n\n```\nunclosed\n"));
        assert_eq!(empty.defs.len(), 0);
        assert_eq!(parse_gloss_document("", &[]).defs.len(), 0);
        let _ = parse_gloss_document("## References\n[\n[1]:\n-\n## Glossary\n- **\n", &parse_markdown("## References"));
    }

    #[test]
    fn responsive_breakpoint_and_non_overlap_invariant() {
        assert!(!is_margin_mode(1119.0));
        assert!(is_margin_mode(1120.0));
        assert!(is_margin_mode(1280.0));
        assert!((margin_left(1120.0) - 64.0).abs() < 0.01);
        assert!((margin_left(1200.0) - 128.0).abs() < 0.01);
        assert!((margin_left(1280.0) - 192.0).abs() < 0.01);
        assert!((margin_left(1600.0) - 192.0).abs() < 0.01);
        for w in [1120.0, 1121.0, 1150.0, 1200.0, 1279.5, 1280.0, 1440.0, 1920.0, 3840.0] {
            assert!(
                margin_lane_fits(w, 660.0, 12.0),
                "margin lane must fit at {w}px"
            );
        }
        // Exact stated inequality form.
        let w = 1120.0;
        let lhs = margin_left(w) + 660.0 + MARGIN_GUTTER + MARGIN_CARD_W + MARGIN_RAIL_CLEARANCE + 12.0;
        assert!(lhs <= w + 0.001, "lhs {lhs} > {w}");
    }

    #[test]
    fn card_height_formulas_are_monotonic_and_fixed_point() {
        let src = "## References\n\n[1] One two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty.\n\n## Notation\n\n- **α** — Short definition.\n";
        let blocks = parse_markdown(src);
        let doc = parse_gloss_document(src, &blocks);
        let long = doc.def(GlossId(1)).unwrap();
        let short = doc.def(GlossId(TERM_GLOSS_BASE)).unwrap();
        let long_h = content_height_for(long, true, 660.0, 0, false);
        let short_h = content_height_for(short, true, 660.0, 0, false);
        assert!(long_h.0 > short_h.0);
        let narrow = content_height_for(long, false, 760.0, 0, false);
        let narrow_nested = content_height_for(long, false, 760.0, 1, false);
        assert!(narrow.0 > 0 && narrow_nested.0 > 0);
        assert!(narrow_nested.0 <= narrow.0 + 1000);
        let wide_nested = content_height_for(long, true, 660.0, 1, false);
        assert!(wide_nested.0 > 0);
        let noticed = content_height_for(short, true, 660.0, 0, true);
        assert!(noticed.0 > short_h.0);
    }
}
