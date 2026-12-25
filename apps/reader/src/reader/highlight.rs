//! Highlights for UI Milestone 5: byte mapping from a native text selection, the in-memory
//! highlight set, and re-anchoring through `crates/span-anchor` after a reload.
//!
//! Ranges are resolved when a highlight is made or the document reloads, never per frame: the
//! text cannot change in between.

use std::collections::BTreeSet;
use std::ops::Range;

use reader_pipeline::BlockId;
use rune::{Color, El, TextDecoration, TextHighlight, Tx};
use span_anchor::{
    AnchorConfig, AnchorResolution, ResolutionTier, SpanAnchor, create_anchor, resolve_anchor,
};

use super::markdown::{Block, BlockKind};
use super::{Cue, ReaderShell, mix_sig, search};

/// Longest quote stored whole. The crate's 256-byte default shortens longer highlights when they
/// resolve, so this only has to exceed any real paragraph.
pub const MAX_QUOTE_BYTES: usize = 1 << 20;
/// `ExactRelocated` starts at 9_000 for the bare quote, so a short quote found in an unrelated
/// sentence still scores high. Only matching context lifts it past this.
pub const RELOCATED_TRUST_BPS: u16 = 9_600;
/// The same idea for `NormalizedMatch`, which starts at 7_500.
pub const NORMALIZED_TRUST_BPS: u16 = 8_400;

pub type BlockRange = (usize, Range<usize>);

/// Soft ochre highlight wash: `#EBCB7A` at 45% on paper, mixed ahead of time. It is opaque so a
/// cue can overlap the wash around it without a darker band. Provisional
/// until Layer 3 review.
pub fn highlight_wash() -> Color {
    Color::srgb(0xF3E3BC)
}
/// Cool sage-grey selection, so it never reads as a saved highlight. Provisional.
pub fn selection_wash() -> Color {
    Color::srgb(0xDDE0D6)
}
/// Darkened ochre of the dotted rule under an approximate match.
pub fn approximate_rule() -> Color {
    Color::srgb(0x94681A)
}

pub fn anchor_config() -> AnchorConfig {
    AnchorConfig {
        max_quote_bytes: MAX_QUOTE_BYTES,
        ..AnchorConfig::default()
    }
}

/// Maps a selection on drawn text to bytes of the authored text.
///
/// `concealed` holds the cue ranges in authored bytes, in order. An endpoint resting against a
/// cue leaves that cue out, so a cue is taken only when the selection passes it on both sides.
/// `marker_len` bytes of list marker precede the authored text. Returns `None` when only a
/// marker or a cue was selected.
pub fn displayed_to_authored(
    range: Range<usize>,
    concealed: &[Range<usize>],
    marker_len: usize,
) -> Option<Range<usize>> {
    if range.start >= range.end {
        return None;
    }
    let mut start = range.start.saturating_sub(marker_len);
    let mut end = range.end.saturating_sub(marker_len);
    for cue in concealed {
        let len = cue.end - cue.start;
        if cue.start <= start {
            start += len;
        }
        if cue.start < end {
            end += len;
        }
    }
    (start < end).then_some(start..end)
}

fn trimmed(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let part = text.get(range.clone())?;
    let start = range.start + (part.len() - part.trim_start().len());
    let end = range.end - (part.len() - part.trim_end().len());
    (start < end).then_some(start..end)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    Exact,
    /// Found, but not certainly the same passage.
    Approximate,
    /// Not in the current document. Kept for the next reload.
    Missing,
}

/// The piece of a highlight inside one block.
#[derive(Clone, Debug)]
pub struct Part {
    pub block: usize,
    pub range: Range<usize>,
    pub anchor: SpanAnchor,
    pub state: Match,
}

impl Part {
    fn new(texts: &[&str], block: usize, range: Range<usize>) -> Option<Self> {
        let id = BlockId(u32::try_from(block).ok()?);
        let anchor = create_anchor(texts, id, range.start, range.end, &anchor_config())?;
        Some(Self {
            block,
            range,
            anchor,
            state: Match::Exact,
        })
    }

    fn is_live(&self) -> bool {
        self.state != Match::Missing
    }

    /// Resolves against new text. Only a certain match refreshes the stored anchor, so an
    /// uncertain one is always judged against what the reader originally marked.
    fn resolve(&mut self, texts: &[&str]) {
        self.state = match resolve_anchor(texts, &self.anchor, &anchor_config()) {
            AnchorResolution::Orphaned => Match::Missing,
            AnchorResolution::Resolved {
                span,
                tier,
                confidence,
                ambiguous,
            } => {
                self.block = span.block.0 as usize;
                self.range = span.byte_start as usize..span.byte_end as usize;
                match certainty(tier, confidence.0, ambiguous) {
                    Match::Exact => match Self::new(texts, self.block, self.range.clone()) {
                        Some(fresh) => {
                            *self = fresh;
                            Match::Exact
                        }
                        None => Match::Missing,
                    },
                    state => state,
                }
            }
        };
    }
}

pub fn certainty(tier: ResolutionTier, confidence_bps: u16, ambiguous: bool) -> Match {
    let certain = match tier {
        ResolutionTier::ExactFastPath => true,
        ResolutionTier::ExactRelocated => confidence_bps >= RELOCATED_TRUST_BPS,
        ResolutionTier::NormalizedMatch => confidence_bps >= NORMALIZED_TRUST_BPS,
        ResolutionTier::FuzzyContextMatch => false,
    };
    if certain && !ambiguous {
        Match::Exact
    } else {
        Match::Approximate
    }
}

#[derive(Clone, Debug)]
pub struct Highlight {
    pub id: u32,
    pub parts: Vec<Part>,
}

impl Highlight {
    pub fn is_live(&self) -> bool {
        self.parts.iter().any(Part::is_live)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MatchCounts {
    pub approximate: usize,
    pub missing: usize,
}

#[derive(Clone, Debug, Default)]
pub struct HighlightSet {
    /// How often every anchor was resolved again: once per reload that changed the text.
    pub resolve_passes: u32,
    pub items: Vec<Highlight>,
    next_id: u32,
}

impl HighlightSet {
    pub fn has_live(&self) -> bool {
        self.items.iter().any(Highlight::is_live)
    }

    /// Drawn parts with the id of their highlight.
    pub fn live_parts(&self) -> impl Iterator<Item = (u32, &Part)> {
        self.items
            .iter()
            .flat_map(|h| h.parts.iter().map(move |p| (h.id, p)))
            .filter(|(_, p)| p.is_live())
    }

    pub fn in_block(&self, block: usize) -> impl Iterator<Item = (u32, &Part)> {
        self.live_parts().filter(move |(_, p)| p.block == block)
    }

    pub fn blocks(&self) -> BTreeSet<usize> {
        self.live_parts().map(|(_, p)| p.block).collect()
    }

    /// Distinct highlights with a part inside the inclusive block range.
    pub fn count_in(&self, start: usize, end: usize) -> usize {
        self.live_parts()
            .filter(|(_, p)| (start..=end).contains(&p.block))
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// Whether every byte of `selection` is already highlighted.
    pub fn covers(&self, selection: &[BlockRange]) -> bool {
        !selection.is_empty()
            && selection.iter().all(|(block, range)| {
                let mut parts: Vec<_> = self.in_block(*block).map(|(_, p)| p.range.clone()).collect();
                parts.sort_by_key(|r| r.start);
                let mut at = range.start;
                for part in parts {
                    if part.start <= at {
                        at = at.max(part.end);
                    }
                }
                at >= range.end
            })
    }

    /// Highlights `selection`, merging it with every highlight it overlaps or touches.
    pub fn add(&mut self, texts: &[&str], selection: &[BlockRange]) {
        let mut merged = BTreeSet::new();
        let mut parts = Vec::new();
        for (block, range) in selection {
            let mut range = range.clone();
            // Each pass may reach a further highlight, so repeat until nothing new touches.
            loop {
                let before = range.clone();
                for (id, part) in self.in_block(*block) {
                    if part.range.start <= range.end && part.range.end >= range.start {
                        range = range.start.min(part.range.start)..range.end.max(part.range.end);
                        merged.insert(id);
                    }
                }
                if range == before {
                    break;
                }
            }
            parts.extend(Part::new(texts, *block, range));
        }
        if parts.is_empty() {
            return;
        }
        let id = merged.first().copied().unwrap_or_else(|| self.new_id());
        for highlight in self.items.extract_if(.., |h| merged.contains(&h.id)) {
            for old in highlight.parts {
                let absorbed = old.is_live()
                    && parts.iter().any(|p| {
                        p.block == old.block
                            && p.range.start <= old.range.start
                            && p.range.end >= old.range.end
                    });
                if !absorbed {
                    parts.push(old);
                }
            }
        }
        parts.sort_by_key(|p| (p.block, p.range.start));
        self.items.push(Highlight { id, parts });
    }

    /// Clears `selection` from every highlight. What is left before and after it becomes two
    /// highlights.
    pub fn remove(&mut self, texts: &[&str], selection: &[BlockRange]) {
        let (Some(first), Some(last)) = (selection.first(), selection.last()) else {
            return;
        };
        let from = (first.0, first.1.start);
        let to = (last.0, last.1.end);
        let hit = |p: &Part| {
            p.is_live()
                && selection.iter().any(|(block, range)| {
                    *block == p.block && range.start < p.range.end && range.end > p.range.start
                })
        };
        let mut kept = Vec::new();
        for highlight in std::mem::take(&mut self.items) {
            if !highlight.parts.iter().any(hit) {
                kept.push(highlight);
                continue;
            }
            let (mut before, mut after, mut missing) = (Vec::new(), Vec::new(), Vec::new());
            for part in highlight.parts {
                if !part.is_live() {
                    missing.push(part);
                    continue;
                }
                if !hit(&part) {
                    if (part.block, part.range.end) <= from {
                        before.push(part);
                    } else {
                        after.push(part);
                    }
                    continue;
                }
                let piece = |range: Range<usize>, side: &mut Vec<Part>| {
                    if let Some(range) = texts.get(part.block).and_then(|t| trimmed(t, range)) {
                        side.extend(Part::new(texts, part.block, range));
                    }
                };
                if (part.block, part.range.start) < from {
                    piece(part.range.start..from.1, &mut before);
                }
                if (part.block, part.range.end) > to {
                    piece(to.1..part.range.end, &mut after);
                }
            }
            let mut id = Some(highlight.id);
            for parts in [before, after] {
                if !parts.is_empty() {
                    let id = id.take().unwrap_or_else(|| self.new_id());
                    kept.push(Highlight { id, parts });
                }
            }
            // Passages that were not in the document could not have been selected; keep them.
            if !missing.is_empty() {
                match id {
                    Some(id) => kept.push(Highlight { id, parts: missing }),
                    None => {
                        if let Some(h) = kept.iter_mut().find(|h| h.id == highlight.id) {
                            h.parts.extend(missing);
                        }
                    }
                }
            }
        }
        self.items = kept;
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    pub fn resolve_all(&mut self, texts: &[&str]) {
        self.resolve_passes += 1;
        for part in self.items.iter_mut().flat_map(|h| &mut h.parts) {
            part.resolve(texts);
        }
    }

    /// Highlights, not parts: one counts as missing only when none of it was found, and as
    /// approximate when any of it is uncertain or gone.
    pub fn counts(&self) -> MatchCounts {
        let mut counts = MatchCounts::default();
        for h in &self.items {
            if !h.is_live() {
                counts.missing += 1;
            } else if h.parts.iter().any(|p| p.state != Match::Exact) {
                counts.approximate += 1;
            }
        }
        counts
    }

    /// Everything a block draws from its highlights, for its `memo` key.
    pub fn signature(&self, block: usize) -> u64 {
        self.in_block(block).fold(0, |sig, (id, p)| {
            let bounds = ((p.range.start as u64) << 32) | p.range.end as u64;
            mix_sig(mix_sig(sig, bounds), (u64::from(id) << 2) | 2 | u64::from(p.state == Match::Exact))
        })
    }
}

/// What the toolbar and `H` do with the current selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionAction {
    Highlight,
    Remove,
}

impl SelectionAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Highlight => "Highlight · H",
            Self::Remove => "Remove · H",
        }
    }
}

pub fn text_key(idx: usize) -> String {
    format!("reader:text:{idx}")
}

pub fn marker_len(block: &Block) -> usize {
    match &block.kind {
        BlockKind::ListItem { marker, .. } => marker.len(),
        _ => 0,
    }
}

/// Whether a cue is inside a highlight, and if so whether that match is certain.
pub fn cue_state(shell: &ReaderShell, idx: usize, cue: &Cue) -> Option<Match> {
    let mut found = None;
    for (_, part) in shell.highlights.in_block(idx) {
        if part.range.start < cue.end && part.range.end > cue.start {
            found = Some(part.state);
            if part.state == Match::Exact {
                break;
            }
        }
    }
    found
}

/// Ascent plus descent of the bundled faces, in em (from their `hhea` tables).
const SERIF_EM_HEIGHT: f32 = 1.371;
pub const MONO_EM_HEIGHT: f32 = 1.257;

/// Padding that grows Rune's glyph-high highlight box to the whole line, so the wash runs unbroken
/// over wrapped lines and meets the 28 px cue slots edge to edge.
pub fn line_pad(size: f32, line_height: f32, em_height: f32) -> f32 {
    ((line_height - size * em_height) * 0.5).max(0.0)
}

pub fn serif_line_pad(font: rune::TextStyle) -> f32 {
    line_pad(font.size, font.line_height, SERIF_EM_HEIGHT)
}

/// Fills a cue's slot with the wash, running a hair past both sides. Slots rarely start on a whole
/// pixel, and two antialiased edges that only touch leave a pale line between them. The overhang is
/// a pair of hard shadows: they sit behind the cue, so its text and underline stay on top.
pub fn wash_cue(el: El) -> El {
    let side = |x: f32| rune::Shadow {
        x,
        color: highlight_wash(),
        ..Default::default()
    };
    el.fill(highlight_wash())
        .box_shadow(side(-1.0))
        .box_shadow(side(1.0))
}

/// Makes a block's text selectable and paints its highlights. Paint only: neither can move text.
pub fn decorate_text(
    shell: &ReaderShell,
    idx: usize,
    block: &Block,
    el: El,
    line_pad: f32,
) -> El {
    let offset = marker_len(block);
    let mut el = el
        .key(text_key(idx))
        .selectable(true)
        .selection_color(selection_wash());
    for (id, part) in shell.highlights.in_block(idx) {
        let range = part.range.start + offset..part.range.end + offset;
        el = el.text_highlight(
            // Cue slots interrupt the wash; `wash_cue` carries it across them.
            TextHighlight::new(range.clone(), highlight_wash())
                .pad(1.5)
                .vpad(line_pad)
                .radius(0.0)
                .key(format!("reader:highlight:{id}:{idx}")),
        );
        if part.state == Match::Approximate {
            el = el.text_decoration(approximate_underline(range));
        }
    }
    search::wash_text(shell, idx, el, 0..block.text.len(), offset, line_pad)
}

/// Dotted, thicker, and darker than the solid hairline under resting glossary terms.
pub fn approximate_underline(range: Range<usize>) -> TextDecoration {
    TextDecoration::underline(range)
        .dotted()
        .color(approximate_rule())
        .thickness(2.0)
}

/// Said when a drag asks for a highlight inside a table.
pub const TABLES_NOT_HIGHLIGHTED: &str = "Tables can't be highlighted yet";

fn selects_a_cell(selection: &rune::TextSelection) -> bool {
    selection
        .texts()
        .iter()
        .any(|t| t.is_selected() && t.key().is_some_and(|k| k.starts_with("reader:cell:")))
}

impl ReaderShell {
    /// What highlights anchor in: every block's text, with `""` for tables and rules.
    pub fn block_texts(&self) -> Vec<&str> {
        self.blocks.iter().map(Block::anchor_text).collect()
    }

    /// The selection as trimmed authored ranges, in document order.
    pub fn authored_selection(&self, selection: &rune::TextSelection) -> Vec<BlockRange> {
        let texts: Vec<_> = selection
            .texts()
            .iter()
            .filter_map(|t| {
                let idx: usize = t.key()?.strip_prefix("reader:text:")?.parse().ok()?;
                Some((idx, t.range()))
            })
            .collect();
        self.authored_ranges(&texts)
    }

    pub fn authored_ranges(&self, texts: &[BlockRange]) -> Vec<BlockRange> {
        let last = texts.len().saturating_sub(1);
        texts
            .iter()
            .enumerate()
            .filter_map(|(at, (idx, range))| {
                let block = self.blocks.get(*idx)?;
                let cues: Vec<_> = self
                    .gloss_doc
                    .cue_blocks
                    .get(*idx)?
                    .iter()
                    .map(|c| c.start..c.end)
                    .collect();
                let mapped = displayed_to_authored(range.clone(), &cues, marker_len(block));
                // A selection that runs on past a block's edge also passes a cue at that edge.
                let shown = block.text.len() - cues.iter().map(|c| c.len()).sum::<usize>()
                    + marker_len(block);
                let mut mapped = mapped?;
                if at > 0 && range.start == 0 {
                    mapped.start = 0;
                }
                if at < last && range.end == shown {
                    mapped.end = block.text.len();
                }
                Some((*idx, trimmed(&block.text, mapped)?))
            })
            .collect()
    }

    pub fn on_selection_change(&mut self, change: &rune::SelectionChange, tx: &mut Tx) {
        let finished = change.selection().filter(|_| !change.dragging());
        // No toolbar will come up for these, so say why.
        let only_cells = finished
            .is_some_and(|sel| selects_a_cell(sel) && self.authored_selection(sel).is_empty());
        let action = finished
            .map(|sel| self.authored_selection(sel))
            .filter(|sel| !sel.is_empty())
            .map(|sel| self.selection_action(&sel));
        if only_cells {
            self.selection_toolbar = None;
            self.set_status(TABLES_NOT_HIGHLIGHTED.to_string(), tx);
            tx.instant();
        } else if action == self.selection_toolbar {
            tx.live_only();
        } else {
            self.selection_toolbar = action;
            tx.instant();
        }
    }

    fn selection_action(&self, selection: &[BlockRange]) -> SelectionAction {
        if self.highlights.covers(selection) {
            SelectionAction::Remove
        } else {
            SelectionAction::Highlight
        }
    }

    /// `H` or the toolbar: highlights the selection, or clears it when all of it already is.
    pub fn toggle_highlight(&mut self, tx: &mut Tx) -> bool {
        let (selection, cells) = match tx.text_selection() {
            Some(sel) => (self.authored_selection(sel), selects_a_cell(sel)),
            None => return false,
        };
        if cells {
            self.set_status(TABLES_NOT_HIGHLIGHTED.to_string(), tx);
        }
        if selection.is_empty() {
            return cells;
        }
        let action = self.selection_action(&selection);
        let mut highlights = std::mem::take(&mut self.highlights);
        let texts = self.block_texts();
        match action {
            SelectionAction::Highlight => highlights.add(&texts, &selection),
            SelectionAction::Remove => highlights.remove(&texts, &selection),
        }
        self.highlights = highlights;
        self.clear_selection(tx);
        self.after_highlights_changed(tx);
        true
    }

    /// Drops the selection and its toolbar. Returns false when nothing was selected.
    pub fn clear_selection(&mut self, tx: &mut Tx) -> bool {
        let selected = tx
            .text_selection()
            .is_some_and(|sel| sel.texts().iter().any(|t| t.is_selected()));
        if selected || self.selection_toolbar.is_some() {
            self.selection_toolbar = None;
            tx.clear_text_selection();
            tx.instant();
        }
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bolero::check;

    const DOC: [&str; 3] = [
        "The first paragraph sets out α and a claim.",
        "Second paragraph, with rather more to say about reading.",
        "Third and last.",
    ];

    fn marked(set: &HighlightSet, texts: &[&str]) -> Vec<Vec<String>> {
        set.items
            .iter()
            .map(|h| h.parts.iter().map(|p| texts[p.block][p.range.clone()].to_string()).collect())
            .collect()
    }

    fn at(texts: &[&str], block: usize, needle: &str) -> BlockRange {
        let start = texts[block].find(needle).expect("needle");
        (block, start..start + needle.len())
    }

    #[test]
    fn displayed_offsets_map_around_concealed_cues() {
        // "see [1] and [2]" is drawn as "see  and " with cues at 4..7 and 12..15.
        let cues = [4..7, 12..15];
        assert_eq!(displayed_to_authored(0..3, &cues, 0), Some(0..3));
        assert_eq!(displayed_to_authored(0..4, &cues, 0), Some(0..4), "end stays before the cue");
        assert_eq!(displayed_to_authored(4..8, &cues, 0), Some(7..11), "start goes after the cue");
        assert_eq!(displayed_to_authored(0..5, &cues, 0), Some(0..8), "a passed cue is taken");
        assert_eq!(displayed_to_authored(4..4, &cues, 0), None, "a cue alone");
        // Adjacent cues, and cues at both ends.
        assert_eq!(displayed_to_authored(0..2, &[1..4, 4..7], 0), Some(0..8));
        assert_eq!(displayed_to_authored(1..2, &[1..4, 4..7], 0), Some(7..8));
        assert_eq!(displayed_to_authored(0..3, &[0..2, 5..7], 0), Some(2..5));
        // List markers.
        assert_eq!(displayed_to_authored(0..3, &[], 3), None, "marker only");
        assert_eq!(displayed_to_authored(1..6, &[], 3), Some(0..3));
        assert_eq!(displayed_to_authored(3..9, std::slice::from_ref(&(2..5)), 3), Some(0..9));
    }

    #[test]
    fn mapped_ranges_read_back_as_the_selected_text() {
        check!()
            .with_type::<(Vec<(u8, bool)>, u8, u8, u8)>()
            .for_each(|(pieces, a, b, marker)| {
                let marker_len = usize::from(marker % 4);
                let (mut authored, mut drawn, mut cues) = (String::new(), "m".repeat(marker_len), Vec::new());
                for (len, cue) in pieces.iter().take(12) {
                    let text = ["α", "’", "\u{a0}", "x"][usize::from(len % 4)].repeat(usize::from(len % 5) + 1);
                    if *cue {
                        cues.push(authored.len()..authored.len() + text.len());
                    } else {
                        drawn.push_str(&text);
                    }
                    authored.push_str(&text);
                }
                let ends: Vec<_> = drawn.char_indices().map(|(i, _)| i).chain([drawn.len()]).collect();
                let (a, b) = (ends[usize::from(*a) % ends.len()], ends[usize::from(*b) % ends.len()]);
                let picked = a.min(b)..a.max(b);
                let expected = drawn.get(picked.start.max(marker_len)..picked.end).unwrap_or("");
                match displayed_to_authored(picked, &cues, marker_len) {
                    Some(range) => {
                        let shown: String = authored
                            .char_indices()
                            .filter(|(i, _)| range.contains(i) && !cues.iter().any(|c| c.contains(i)))
                            .map(|(_, c)| c)
                            .collect();
                        assert_eq!(shown, expected);
                    }
                    None => assert_eq!(expected, ""),
                }
            });
    }

    #[test]
    fn highlights_merge_split_and_clear() {
        let mut set = HighlightSet::default();
        set.add(&DOC, &[at(&DOC, 0, "first")]);
        set.add(&DOC, &[at(&DOC, 0, "claim")]);
        assert_eq!(set.items.len(), 2);
        // A multi-block selection joins the highlight it overlaps and leaves the other alone.
        let tail = DOC[0].find("claim").unwrap() + 2;
        set.add(&DOC, &[(0, tail..DOC[0].len()), at(&DOC, 1, "Second paragraph")]);
        assert_eq!(marked(&set, &DOC), [vec!["first"], vec!["claim.", "Second paragraph"]]);
        assert!(set.covers(&[at(&DOC, 0, "laim."), at(&DOC, 1, "Second")]));
        assert!(!set.covers(&[at(&DOC, 0, "a claim")]));
        assert!(!set.covers(&[]));
        // Touching ranges merge.
        set.add(&DOC, &[at(&DOC, 0, " paragraph")]);
        assert_eq!(marked(&set, &DOC)[1], ["first paragraph"]);
        // Clearing the middle leaves two highlights with trimmed ends.
        set.remove(&DOC, &[at(&DOC, 1, "cond")]);
        let ids: BTreeSet<_> = set.items.iter().map(|h| h.id).collect();
        assert_eq!(ids.len(), 3);
        assert!(marked(&set, &DOC).contains(&vec!["claim.".to_string(), "Se".to_string()]));
        assert!(marked(&set, &DOC).contains(&vec!["paragraph".to_string()]));
        for h in set.items.clone() {
            let all: Vec<_> = h.parts.iter().map(|p| (p.block, p.range.clone())).collect();
            set.remove(&DOC, &all);
        }
        assert!(set.items.is_empty());
    }

    #[test]
    fn a_middle_block_can_be_cleared_from_a_long_highlight() {
        let whole: Vec<_> = DOC.iter().enumerate().map(|(i, t)| (i, 0..t.len())).collect();
        let mut set = HighlightSet::default();
        set.add(&DOC, &whole);
        set.remove(&DOC, &whole[1..2]);
        assert_eq!(marked(&set, &DOC), [vec![DOC[0]], vec![DOC[2]]]);
        assert_eq!((set.count_in(0, 2), set.count_in(1, 1)), (2, 0));
    }

    #[test]
    fn long_highlights_resolve_whole() {
        let long = "a steady sentence about reading. ".repeat(20);
        let texts = [long.as_str()];
        let mut set = HighlightSet::default();
        set.add(&texts, &[(0, 20..400)]);
        let moved = ["A new opening.", long.as_str()];
        set.resolve_all(&moved);
        let part = &set.items[0].parts[0];
        assert_eq!((part.block, part.range.clone()), (1, 20..400));
    }

    /// One highlight of `needle`, resolved against `new`: its state and the text it covers.
    fn reanchor(old: &[&str], block: usize, needle: &str, new: &[&str]) -> (Match, String) {
        let mut set = HighlightSet::default();
        set.add(old, &[at(old, block, needle)]);
        set.resolve_all(new);
        let part = &set.items[0].parts[0];
        let text = if part.is_live() { new[part.block][part.range.clone()].to_string() } else { String::new() };
        (part.state, text)
    }

    #[test]
    fn reanchoring_judges_every_kind_of_edit() {
        let old = [
            "Opening words.",
            "When the reader slows down and builds a bridge between pages, attention holds.",
            "Closing words on another matter entirely.",
        ];
        let is = |new: &[&str], needle: &str, state: Match, text: &str| {
            assert_eq!(reanchor(&old, 1, needle, new), (state, text.to_string()), "{new:?}");
        };
        let quote = "the reader slows down and builds a bridge";
        is(&old, quote, Match::Exact, quote);
        is(&["New.", old[0], old[1], old[2]], quote, Match::Exact, quote);
        // A whole paragraph has no context to compare, and still counts as itself when moved.
        is(&["New.", old[0], old[1], old[2]], old[1], Match::Exact, old[1]);
        // Only spacing changed.
        let spaced = old[1].replace("slows down", "slows\u{a0}down");
        is(&[old[0], &spaced, old[2]], quote, Match::Exact, &quote.replace("slows down", "slows\u{a0}down"));
        // Reworded.
        let reworded = old[1].replace("a bridge", "a small bridge");
        let (state, text) = reanchor(&old, 1, quote, &[old[0], &reworded, old[2]]);
        assert_eq!(state, Match::Approximate);
        assert!(text.contains("reader slows down"), "{text}");
        // The passage is gone but its one word still appears elsewhere.
        is(&[old[0], "Any reader may leave.", old[2]], "reader", Match::Approximate, "reader");
        // Gone altogether, then an empty document.
        is(&[old[0], old[2]], quote, Match::Missing, "");
        is(&[], quote, Match::Missing, "");
    }

    #[test]
    fn missing_passages_return_and_uncertain_ones_keep_their_anchor() {
        let old = [DOC[0], DOC[1], DOC[2]];
        let mut set = HighlightSet::default();
        let quote = "with rather more to say about reading";
        set.add(&old, &[at(&old, 1, quote)]);
        set.resolve_all(&[DOC[0], DOC[2]]);
        assert_eq!(set.counts(), MatchCounts { approximate: 0, missing: 1 });
        assert!(!set.has_live() && set.blocks().is_empty());
        let edited = DOC[1].replace("rather more", "much more");
        set.resolve_all(&[DOC[0], &edited, DOC[2]]);
        assert_eq!(set.counts(), MatchCounts { approximate: 1, missing: 0 });
        assert_eq!(set.items[0].parts[0].anchor.quote, quote, "judged against the original");
        set.resolve_all(&old);
        assert_eq!(set.counts(), MatchCounts::default());
        assert_eq!(marked(&set, &old), [[quote]]);
    }
}
