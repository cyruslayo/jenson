//! Book-style tables: three horizontal hairlines, no vertical ones, and columns that always fit
//! the measure.

use std::ops::Range;

use rune::{Color, El, Span, col, rich, row};
use rune_markdown::Alignment;

use super::highlight::{selection_wash, serif_line_pad};
use super::markdown::{Block, TABLE_TEXT_SIZE, Table};
use super::metrics::{
    FontMetrics, source_code_regular, source_serif_italic, source_serif_regular,
    source_serif_semibold,
};
use super::{CueTextStyle, ReaderShell, attach_cues, ink, links, search, serif_font};

pub const TABLE_LINE_H: f32 = 24.0;
const COLUMN_GAP: f32 = 28.0;
/// Most room a column takes beyond its content, so a small table is not spread over the page.
const COLUMN_SLACK: f32 = 48.0;
const CELL_PAD_Y: f32 = 4.0;
const HEADER_PAD_Y: f32 = 7.0;
/// Room for kerning and rounding between these metrics and the shaped text.
const SHAPING_SLACK: f32 = 2.0;

pub fn table_rule() -> Color {
    Color::srgb(0xD8D2C5)
}

fn cell_width(block: &Block, cell: Range<usize>, header: bool) -> (f32, f32) {
    let metrics_at = |at: usize| -> (&'static FontMetrics, f32) {
        let span = block.spans.iter().find(|s| (s.start as usize..s.end as usize).contains(&at));
        match span {
            Some(s) if s.mono => (source_code_regular(), s.size.unwrap_or(TABLE_TEXT_SIZE)),
            Some(s) if s.weight.is_some() => (source_serif_semibold(), TABLE_TEXT_SIZE),
            _ if header => (source_serif_semibold(), TABLE_TEXT_SIZE),
            Some(s) if s.italic => (source_serif_italic(), TABLE_TEXT_SIZE),
            _ => (source_serif_regular(), TABLE_TEXT_SIZE),
        }
    };
    let (mut total, mut word, mut longest) = (0.0f32, 0.0f32, 0.0f32);
    for (at, ch) in block.text[cell.clone()].char_indices() {
        let (metrics, size) = metrics_at(cell.start + at);
        // Tabular digits are all as wide as the widest one.
        let width = if ch.is_ascii_digit() {
            metrics.char_width_px('0', size).max(metrics.char_width_px(ch, size))
        } else {
            metrics.char_width_px(ch, size)
        };
        total += width;
        word = if ch == ' ' { 0.0 } else { word + width };
        longest = longest.max(word);
    }
    (total + SHAPING_SLACK, longest + SHAPING_SLACK)
}

/// Column widths and the gap between them. Together they never exceed `room`.
fn column_widths(block: &Block, table: &Table, room: f32) -> (Vec<f32>, f32) {
    let count = table.align.len().max(1);
    let gaps = (count - 1) as f32;
    let gap = if gaps > 0.0 { COLUMN_GAP.min(room * 0.25 / gaps) } else { 0.0 };
    let room = (room - gap * gaps).max(1.0);
    let mut natural = vec![0.0f32; count];
    let mut least = vec![0.0f32; count];
    for (r, cells) in table.rows.iter().enumerate() {
        for (c, cell) in cells.iter().enumerate().take(count) {
            let (total, word) = cell_width(block, cell.clone(), r == 0);
            natural[c] = natural[c].max(total);
            least[c] = least[c].max(word);
        }
    }
    let total: f32 = natural.iter().sum();
    if total <= room {
        let slack = ((room - total) / count as f32).min(COLUMN_SLACK);
        return (natural.iter().map(|w| w + slack).collect(), gap);
    }
    // Grows the columns not in `whole` from their longest word toward one line, by how much they
    // hold. None when even the longest words need more than is left.
    let grown = |whole: &[bool]| -> Option<Vec<f32>> {
        let start = |c: usize| if whole[c] { natural[c] } else { least[c] };
        let floor: f32 = (0..count).map(start).sum();
        let part = (room - floor) / (total - floor).max(1.0);
        (floor < room)
            .then(|| (0..count).map(|c| start(c) + (natural[c] - start(c)) * part).collect())
    };
    // Best: short columns stay on one line. Next: every column wraps, and no word breaks.
    let widths = grown(&even_share(&natural, room).1)
        .or_else(|| grown(&vec![false; count]))
        .unwrap_or_else(|| {
            // Some word is too long for the page. Only the longest ones break.
            let share = even_share(&least, room).0;
            least.iter().map(|w| w.min(share)).collect()
        });
    (widths, gap)
}

/// The width at which columns capped to it fill `room`, and which columns stay under the cap.
fn even_share(widths: &[f32], room: f32) -> (f32, Vec<bool>) {
    let mut under = vec![false; widths.len()];
    let mut left = room;
    loop {
        let open = under.iter().filter(|u| !**u).count().max(1);
        let share = left / open as f32;
        let Some(c) = (0..widths.len()).find(|&c| !under[c] && widths[c] <= share) else {
            return (share, under);
        };
        under[c] = true;
        left -= widths[c];
    }
}

pub fn render_table(shell: &ReaderShell, idx: usize, block: &Block, table: &Table, room: f32) -> El {
    let (widths, gap) = column_widths(block, table, room);
    let width = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
    let mut el = col()
        .key(format!("reader:table:{idx}"))
        .w(width)
        .gap(0.0)
        .role("table")
        .border_sides([1.0, 0.0, 1.0, 0.0], table_rule())
        .border_layout();
    let last = table.rows.len() - 1;
    for (r, cells) in table.rows.iter().enumerate() {
        let header = r == 0;
        let (top, bottom) = match r {
            0 => (HEADER_PAD_Y, HEADER_PAD_Y),
            _ => (
                if r == 1 { HEADER_PAD_Y } else { CELL_PAD_Y },
                if r == last { HEADER_PAD_Y } else { CELL_PAD_Y },
            ),
        };
        let mut line = row()
            .key(format!("reader:row:{idx}:{r}"))
            .w(width)
            .gap(gap)
            .items_start()
            .pt(top)
            .pb(bottom)
            .role("row");
        if header && last > 0 {
            line = line.border_sides([0.0, 0.0, 1.0, 0.0], table_rule()).border_layout();
        }
        for (c, cell) in cells.iter().enumerate().take(widths.len()) {
            let cell = render_cell(shell, idx, block, cell.clone(), header, table.align[c])
                .key(format!("reader:cell:{idx}:{r}:{c}"))
                .role(if header { "columnheader" } else { "cell" })
                .w(widths[c]);
            line = line.child(cell);
        }
        el = el.child(line);
    }
    el
}

fn render_cell(
    shell: &ReaderShell,
    idx: usize,
    block: &Block,
    cell: Range<usize>,
    header: bool,
    align: Alignment,
) -> El {
    let spans: Vec<Span> = block
        .spans
        .iter()
        .filter(|s| cell.start <= s.start as usize && s.end as usize <= cell.end)
        .map(|s| Span {
            start: s.start - cell.start as u32,
            end: s.end - cell.start as u32,
            ..s.clone()
        })
        .collect();
    let font = serif_font(TABLE_TEXT_SIZE, if header { 600.0 } else { 400.0 }, TABLE_LINE_H);
    // Selectable, so it can be copied, but under its own key: highlights only anchor in
    // `reader:text:*` and leave cells out (see `TABLES_NOT_HIGHLIGHTED`).
    let el = rich(&block.text[cell.clone()], spans)
        .font(font)
        .font_features([(*b"tnum", 1)])
        .color(ink())
        .selectable(true)
        .selection_color(selection_wash())
        .wrap()
        .wrap_anywhere();
    let el = match align {
        Alignment::Center => el.align(rune::Align::Center),
        Alignment::Right => el.align(rune::Align::End),
        Alignment::Left | Alignment::None => el,
    };
    let el = search::wash_text(shell, idx, el, cell.clone(), 0, serif_line_pad(font));
    let el = links::attach_block_links(idx, block, cell.clone(), 0, el);
    let style = CueTextStyle {
        font,
        color: ink(),
        size: TABLE_TEXT_SIZE,
        citation: 14.0,
        line_h: TABLE_LINE_H,
        metrics: if header { source_serif_semibold() } else { source_serif_regular() },
    };
    attach_cues(shell, idx, el, cell, 0, style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::markdown::{BlockKind, parse_markdown};

    fn widths(md: &str, room: f32) -> (Vec<f32>, f32) {
        let blocks = parse_markdown(md);
        let BlockKind::Table(table) = &blocks[0].kind else {
            panic!("not a table: {md}");
        };
        let (widths, gap) = column_widths(&blocks[0], table, room);
        let total = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
        assert!(total <= room + 0.01, "{total} > {room}");
        assert!(widths.iter().all(|w| *w > 0.0));
        (widths, gap)
    }

    #[test]
    fn columns_fit_the_measure() {
        let small = widths("| A | B |\n|---|---|\n| one | 2 |\n", 660.0).0;
        assert!(small.iter().sum::<f32>() < 200.0, "a small table stays small: {small:?}");
        let prose = "a long remark about reading ".repeat(12);
        let long = format!("| Key | Remark |\n|---|---|\n| identifier | {prose} |\n");
        let fitted = widths(&long, 660.0).0;
        assert!(fitted[0] >= 70.0, "a short column keeps its longest word: {fitted:?}");
        assert!(fitted[1] > 500.0);
        widths(&long, 456.0);
        let mixed = format!("| Setting | Measure (px) | Remark |\n|---|---|---|\n| Terminal, 80 columns | 1 | {prose} |\n");
        let fitted = widths(&mixed, 660.0).0;
        assert!(fitted[0] > 135.0 && fitted[1] > 85.0, "short columns stay on one line: {fitted:?}");
        let many = format!("|{}\n|{}\n|{}\n", "Heading |".repeat(24), "---|".repeat(24), "value |".repeat(24));
        widths(&many, 456.0);
        widths("| |\n|---|\n", 660.0);
        // Short columns give up their single line before any word breaks.
        let word = "w".repeat(24);
        let tight = widths(&format!("| A | B | C |\n|---|---|---|\n| two words here | two words here | {word} {word} |\n"), 456.0).0;
        assert!(tight[0] > 40.0 && tight[2] > 270.0, "{tight:?}");
        // One word longer than the page breaks alone; its neighbors keep theirs.
        let path = "unbroken_identifier".repeat(8);
        let table = format!("| Key | Value | OK |\n|---|---|:-:|\n| {path} | short | yes |\n");
        for room in [660.0, 456.0] {
            let fitted = widths(&table, room).0;
            assert!(fitted[1] > 38.0 && fitted[2] > 22.0 && fitted[0] > 200.0, "{fitted:?}");
        }
    }
}
