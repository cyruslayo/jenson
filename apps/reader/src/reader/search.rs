//! In-document search: a small slip under the top bar, matches washed in cool slate, and Enter to
//! step through them, opening whatever fold hides the next one.
//!
//! Matches are found once per change of the query and kept as authored byte ranges. Painting them
//! never moves text, and a block is rebuilt only when its own matches change.

use std::ops::Range;

use rune::{Color, El, Key, KeyEvent, TextDecoration, TextEdit, TextHighlight, Tx, row, text, text_input};

use super::links::{Jump, Landing};
use super::markdown::{Block, BlockKind};
use super::{
    Cue, HEADER_SANS_FAMILY, ReaderShell, ReaderState, SCROLLBAR_W, TOPBAR_H, ink, mix_sig, peek_bg,
    secondary_ink, slip_shadow, toolbar_border,
};

pub const SLIP_W: f32 = 280.0;
pub const SLIP_H: f32 = 34.0;
/// Space between the top bar and the slip.
pub const SLIP_GAP: f32 = 8.0;
const SLIP_PAD_X: f32 = 12.0;
const COUNT_W: f32 = 72.0;
/// Kept clear at the viewport's edges when stepping, so a match never stops behind the slip.
pub const REVEAL_MARGIN: f32 = SLIP_GAP + SLIP_H + 14.0;
/// Key of the match Enter last stepped to, or would step to first.
pub const ACTIVE_KEY: &str = "reader:search:active";

/// Cool slate, apart from the ochre of highlights and the sage of a selection.
pub fn match_wash() -> Color {
    Color::srgb(0xD3DEEA)
}
pub fn active_wash() -> Color {
    Color::srgb(0xA9C2DC)
}
pub fn active_rule() -> Color {
    Color::srgb(0x3F6187)
}

/// Text made comparable: lowercase, plain quotes, plain spaces.
#[derive(Clone, Debug, Default)]
struct Folded {
    text: String,
    /// Authored byte where the character behind each byte of `text` starts, and the end.
    origin: Vec<u32>,
}

fn fold_char(c: char, mut push: impl FnMut(char)) {
    match c {
        '‘' | '’' => push('\''),
        '“' | '”' => push('"'),
        '\u{A0}' | '\u{202F}' => push(' '),
        'ς' => push('σ'),
        c => c.to_lowercase().for_each(push),
    }
}

impl Folded {
    /// Folds the text at `at`; `source` is the whole block.
    fn new(source: &str, at: Range<usize>) -> Self {
        let mut out = Self::default();
        for (i, c) in source[at.clone()].char_indices() {
            fold_char(c, |f| {
                out.text.push(f);
                out.origin.resize(out.text.len(), (at.start + i) as u32);
            });
        }
        out.origin.push(at.end as u32);
        out
    }

    /// Authored ranges of `query`, left to right, never overlapping.
    fn find(&self, query: &str, mut found: impl FnMut(Range<usize>)) {
        for (at, hit) in self.text.match_indices(query) {
            let start = self.origin[at];
            let last = self.origin[at + hit.len() - 1];
            // A letter that folds to two is matched whole or not at all.
            let whole = at == 0 || self.origin[at - 1] != start;
            let end = self.origin[at + hit.len()];
            if whole && end != last {
                found(start as usize..end as usize);
            }
        }
    }
}

fn fold_query(raw: &str) -> String {
    let mut out = String::new();
    raw.chars().for_each(|c| fold_char(c, |f| out.push(f)));
    if out.trim().is_empty() { String::new() } else { out }
}

/// The searchable pieces of a block: its text, or every cell of a table.
fn pieces(block: &Block) -> Vec<Folded> {
    let whole = 0..block.text.len();
    match &block.kind {
        BlockKind::Rule => Vec::new(),
        BlockKind::Table(table) => {
            table.rows.iter().flatten().map(|cell| Folded::new(&block.text, cell.clone())).collect()
        }
        _ => vec![Folded::new(&block.text, whole)],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub block: usize,
    pub range: Range<usize>,
}

pub struct Search {
    pub edit: TextEdit,
    /// The query `matches` belong to, as typed.
    query: String,
    texts: Vec<Vec<Folded>>,
    /// In document order.
    pub matches: Vec<Found>,
    pub active: Option<usize>,
    /// Whether the reader can see the active match, so that Enter goes on to the next one.
    landed: bool,
}

impl Search {
    fn new(blocks: &[Block]) -> Self {
        Self {
            edit: TextEdit::default(),
            query: String::new(),
            texts: blocks.iter().map(pieces).collect(),
            matches: Vec::new(),
            active: None,
            landed: false,
        }
    }

    /// The same query over another version of the document.
    pub fn moved_to(self, blocks: &[Block]) -> Self {
        Self { edit: self.edit, ..Self::new(blocks) }
    }

    /// Finds every match, and makes the first one at or after `from` the active one.
    fn run(&mut self, from: (usize, usize)) {
        self.query = self.edit.text.clone();
        self.matches.clear();
        let query = fold_query(&self.query);
        if !query.is_empty() {
            for (block, texts) in self.texts.iter().enumerate() {
                for folded in texts {
                    folded.find(&query, |range| self.matches.push(Found { block, range }));
                }
            }
        }
        let next = self.matches.partition_point(|m| (m.block, m.range.start) < from);
        self.active = match self.matches.len() {
            0 => None,
            len => Some(next % len),
        };
    }

    pub fn active_match(&self) -> Option<&Found> {
        self.matches.get(self.active?)
    }

    /// The matches of one block, and whether each is the active one.
    fn in_block(&self, block: usize) -> impl Iterator<Item = (Range<usize>, bool)> {
        let first = self.matches.partition_point(|m| m.block < block);
        self.matches[first..]
            .iter()
            .enumerate()
            .take_while(move |(_, m)| m.block == block)
            .map(move |(n, m)| (m.range.clone(), self.active == Some(first + n)))
    }

    fn signature(&self, block: usize) -> u64 {
        self.in_block(block).fold(0, |sig, (range, active)| {
            let bounds = ((range.start as u64) << 32) | range.end as u64;
            mix_sig(mix_sig(sig, bounds), 2 | u64::from(active))
        })
    }

    /// `2 / 7`, or nothing before anything is typed.
    pub fn count_text(&self) -> String {
        if fold_query(&self.query).is_empty() {
            return String::new();
        }
        format!("{} / {}", self.active.map_or(0, |n| n + 1), self.matches.len())
    }

    fn count_label(&self) -> String {
        match (self.active, self.matches.len()) {
            (None, _) if self.count_text().is_empty() => "Nothing typed yet".to_string(),
            (None, _) => "0 matches".to_string(),
            (Some(n), 1) => format!("Match {} of 1", n + 1),
            (Some(n), len) => format!("Match {} of {len}", n + 1),
        }
    }
}

/// Everything a block draws from the search, for its `memo` key.
pub fn signature(shell: &ReaderShell, idx: usize) -> u64 {
    shell.search.as_ref().map_or(0, |s| s.signature(idx))
}

fn washed(el: El, range: Range<usize>, active: bool, line_pad: f32, key: Option<String>) -> El {
    let mut wash = TextHighlight::new(range.clone(), if active { active_wash() } else { match_wash() })
        .pad(1.0)
        .vpad((line_pad - 2.0).max(0.0))
        .radius(2.0);
    if let Some(key) = key {
        wash = wash.key(key);
    }
    let el = el.text_highlight(wash);
    if active {
        el.text_decoration(TextDecoration::underline(range).color(active_rule()).thickness(1.5))
    } else {
        el
    }
}

/// Paints the matches inside `within`, a piece of the authored text drawn after `offset` bytes of
/// list marker. Cues are drawn on their own; see `wash_cue`.
pub fn wash_text(shell: &ReaderShell, idx: usize, mut el: El, within: Range<usize>, offset: usize, line_pad: f32) -> El {
    let Some(search) = &shell.search else {
        return el;
    };
    for (n, (range, active)) in search.in_block(idx).enumerate() {
        if within.start <= range.start && range.end <= within.end {
            let drawn = range.start - within.start + offset..range.end - within.start + offset;
            let key = if in_one_cue(shell, idx, &range) { None } else { Some(match_key(idx, n, active)) };
            el = washed(el, drawn, active, line_pad, key);
        }
    }
    el
}

fn match_key(idx: usize, n: usize, active: bool) -> String {
    if active { ACTIVE_KEY.to_string() } else { format!("reader:search:match:{idx}:{n}") }
}

/// Such a match shows nothing in the block's own text, so the cue has to carry its key.
fn in_one_cue(shell: &ReaderShell, idx: usize, range: &Range<usize>) -> bool {
    let cues = shell.gloss_doc.cue_blocks.get(idx).map_or(&[][..], Vec::as_slice);
    cues.iter().any(|c| c.start <= range.start && range.end <= c.end)
}

/// Paints the part of each match that runs through a cue.
pub fn wash_cue(shell: &ReaderShell, idx: usize, cue: &Cue, mut el: El, line_pad: f32) -> El {
    let Some(search) = &shell.search else {
        return el;
    };
    for (n, (range, active)) in search.in_block(idx).enumerate() {
        if range.start >= cue.end || range.end <= cue.start {
            continue;
        }
        let part = range.start.max(cue.start) - cue.start..range.end.min(cue.end) - cue.start;
        let part = if cue.display.get(part.clone()).is_some() { part } else { 0..cue.display.len() };
        let inside = cue.start <= range.start && range.end <= cue.end;
        el = washed(el, part, active, line_pad, inside.then(|| match_key(idx, n, active)));
    }
    el
}

fn slip_font() -> rune::TextStyle {
    rune::TextStyle::new(13.0, 500.0)
        .family(rune::Family::Named(HEADER_SANS_FAMILY))
        .lh(20.0)
}

/// `right` is where the top bar's own controls end, measured from the window's right edge.
pub fn render_slip(search: &Search, window_w: f32, right: f32) -> El {
    let right = right.max(SCROLLBAR_W + SLIP_GAP);
    let count = search.count_text();
    row()
        .key("reader:search:bar")
        .pin(None, Some(TOPBAR_H + SLIP_GAP), Some(right), None)
        .w(SLIP_W.min(window_w - right - SLIP_GAP))
        .h(SLIP_H)
        .px(SLIP_PAD_X)
        .gap(8.0)
        .items_center()
        .fill(peek_bg())
        .border(1.0, toolbar_border())
        .box_shadow(slip_shadow())
        .radius(4.0)
        .role("search")
        .label("Find in document")
        .keeps_text_selection()
        .child(
            text_input(&search.edit, slip_font())
                .single_line()
                .key("reader:search:input")
                .grow(1.0)
                .color(ink())
                .caret(ink(), match_wash())
                .placeholder("Find in document", secondary_ink())
                .label("Find in document")
                .on_edit_opt(|st: &mut ReaderState| st.reader.search.as_mut().map(|s| &mut s.edit))
                .on_input_key(|st: &mut ReaderState, ev: &KeyEvent, tx: &mut Tx| st.reader.on_search_key(ev, tx)),
        )
        .child(
            row()
                .key("reader:search:count")
                .w(COUNT_W)
                .justify_end()
                .role("status")
                .label(search.count_label())
                .child(
                    text(count)
                        .font(rune::TextStyle { size: 11.5, ..slip_font() })
                        .font_features([(*b"tnum", 1)])
                        .color(secondary_ink()),
                ),
        )
}

impl ReaderShell {
    /// `/` or `Ctrl+F`. When the slip is already open, its text is selected to type over.
    pub fn open_search(&mut self, tx: &mut Tx) -> bool {
        if self.error.is_some() {
            return false;
        }
        self.pending_open = None;
        let blocks = &self.blocks;
        let search = self.search.get_or_insert_with(|| Search::new(blocks));
        search.edit.focused = true;
        let len = search.edit.text.len();
        search.edit.set_selection(0, len);
        tx.instant();
        true
    }

    /// Returns false when no search was open.
    pub fn close_search(&mut self, tx: &mut Tx) -> bool {
        if self.search.take().is_none() {
            return false;
        }
        tx.blur();
        tx.instant();
        true
    }

    /// Keys of the search field. What it leaves goes on to the field itself.
    fn on_search_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        match ev.key {
            Key::Escape => self.close_search(tx),
            Key::Enter => {
                self.step_search(!ev.mods.shift, tx);
                true
            }
            _ => false,
        }
    }

    /// Searches again if the query changed. Returns true when it did.
    pub fn refresh_search(&mut self) -> bool {
        if self.search.as_ref().is_none_or(|s| s.query == s.edit.text) {
            return false;
        }
        let place = self.first_block_in_view();
        let Some(mut search) = self.search.take() else {
            return false;
        };
        // More letters keep to the match the reader stepped to.
        let from = match search.active_match() {
            Some(m) if search.landed && m.block >= place => (m.block, m.range.start),
            _ => (place, 0),
        };
        search.run(from);
        search.landed = search.active_match().is_some_and(|m| self.fully_in_view(m.block));
        self.search = Some(search);
        true
    }

    /// Enter and Shift+Enter: goes to the next or previous match, around the ends. The first Enter
    /// goes to the active match itself when it is out of sight.
    pub fn step_search(&mut self, forward: bool, tx: &mut Tx) {
        self.refresh_search();
        if self.gloss_blocks.len() != self.blocks.len() {
            return;
        }
        let Some(search) = &mut self.search else {
            return;
        };
        let (Some(at), len) = (search.active, search.matches.len()) else {
            return;
        };
        let next = match (forward, search.landed) {
            (true, false) => at,
            (true, true) => (at + 1) % len,
            (false, _) => (at + len - 1) % len,
        };
        search.active = Some(next);
        search.landed = true;
        let target = search.matches[next].block;
        self.unfold_around(target, None, tx);
        self.start_jump(Jump::new(target, Landing::Match), tx);
        tx.instant();
    }

    /// The first block reaching below the top of the viewport. Folded blocks count too.
    fn first_block_in_view(&self) -> usize {
        if self.gloss_blocks.len() != self.blocks.len() {
            return 0;
        }
        let layout = self.pipeline.layout(&self.gloss_blocks, &self.current_pipeline_config());
        (1..self.blocks.len())
            .find(|&next| self.block_screen_top(&layout, next) > self.scroll_y + 0.5)
            .map_or(self.blocks.len().saturating_sub(1), |next| next - 1)
    }

    fn fully_in_view(&self, idx: usize) -> bool {
        let folds = self.pipeline.fold_state().folds();
        if self.gloss_blocks.len() != self.blocks.len()
            || folds.iter().any(|f| (f.start_block..=f.end_block).contains(&idx))
        {
            return false;
        }
        let layout = self.pipeline.layout(&self.gloss_blocks, &self.current_pipeline_config());
        let top = self.block_screen_top(&layout, idx) - self.scroll_y;
        top >= 0.0 && top + self.gloss_blocks[idx].height.to_f32_px() <= self.metrics.get().viewport_h
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::markdown::parse_markdown;

    fn hits(source: &str, query: &str) -> Vec<(usize, String)> {
        let blocks = parse_markdown(source);
        let mut search = Search::new(&blocks);
        search.edit = TextEdit::new(query);
        search.run((0, 0));
        search
            .matches
            .iter()
            .map(|m| (m.block, blocks[m.block].text[m.range.clone()].to_string()))
            .collect()
    }

    #[test]
    fn search_ignores_case_and_typography() {
        assert_eq!(hits("Fold the FOLD, unfold.", "fold").len(), 3);
        assert_eq!(hits("It isn't \"here\".", "isn't \"H"), [(0, "isn’t “h".into())]);
        assert_eq!(hits("ΣΊΣΥΦΟΣ rolls", "σίσυφος"), [(0, "ΣΊΣΥΦΟΣ".into())]);
        assert_eq!(hits("a\u{A0}b", "A b"), [(0, "a\u{A0}b".into())]);
        assert!(hits("some text", "  ").is_empty(), "spaces alone find nothing");
        assert!(hits("some text", "").is_empty());
        assert_eq!(hits("aaaa", "aa").len(), 2, "matches never overlap");
        // `İ` lowercases to two characters; offsets after it stay right.
        assert_eq!(hits("İİ stop", "stop"), [(0, "stop".into())]);
        assert_eq!(hits("İx", "i\u{307}x"), [(0, "İx".into())]);
        assert!(hits("İx", "\u{307}x").is_empty(), "half a letter is no match");
    }

    #[test]
    fn search_keeps_table_cells_apart() {
        let source = "Before two.\n\n| one | two |\n|---|---|\n| Two | three |\n\n---\n\n- two\n";
        let all: Vec<_> = hits(source, "two").into_iter().collect();
        assert_eq!(all, [(0, "two".into()), (1, "two".into()), (1, "Two".into()), (3, "two".into())]);
        assert!(hits(source, "one two").is_empty(), "no match runs from cell to cell");
    }

    #[test]
    fn search_ranges_read_back_as_the_query() {
        bolero::check!().with_type::<(Vec<u8>, u8, u8)>().for_each(|(letters, a, b)| {
            let alphabet = ["a", "B", "İ", "’", "\u{A0}", "Σ", "ς", "é", "“"];
            let text: String = letters.iter().take(24).map(|l| alphabet[usize::from(*l) % alphabet.len()]).collect();
            let ends: Vec<_> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
            let (a, b) = (ends[usize::from(*a) % ends.len()], ends[usize::from(*b) % ends.len()]);
            let query = fold_query(&text[a.min(b)..a.max(b)]);
            if query.is_empty() {
                return;
            }
            let mut found = Vec::new();
            Folded::new(&text, 0..text.len()).find(&query, |r| found.push(r));
            assert!(!found.is_empty(), "{query:?} is in {text:?}");
            for range in &found {
                assert_eq!(fold_query(&text[range.clone()]), query);
            }
            assert!(found.windows(2).all(|w| w[0].end <= w[1].start));
        });
    }
}
