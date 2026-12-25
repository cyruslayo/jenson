//! Layer 1 parity: `assets/sample_paper.md` must parse exactly as it did under the hand-written
//! M1-M5 parser.
//!
//! `testdata/sample_paper_parity.txt` was written by that parser, before it was replaced by
//! `rune-markdown`. Do not regenerate it from the current parser: that would only prove the
//! parser equal to itself.

use std::fmt::Write as _;

use super::SAMPLE_PAPER;
use super::gloss::{GlossDocument, parse_gloss_document, strip_footnote_definition_lines};
use super::markdown::{Block, parse_markdown};

const GOLDEN: &str = include_str!("../../testdata/sample_paper_parity.txt");

fn dump(blocks: &[Block], gloss: &GlossDocument) -> String {
    let mut out = String::new();
    for (idx, block) in blocks.iter().enumerate() {
        let _ = writeln!(out, "block {idx} {:?}", block.kind);
        let _ = writeln!(out, "  text {:?}", block.text);
        let _ = writeln!(out, "  label {:?}", block.label);
        for span in &block.spans {
            let _ = writeln!(out, "  span {span:?}");
        }
        for cue in &gloss.cue_blocks[idx] {
            let _ = writeln!(out, "  cue {cue:?}");
        }
    }
    for def in &gloss.defs {
        let _ = writeln!(out, "gloss {:?} {:?} {:?}", def.id, def.kind, def.header);
        let _ = writeln!(out, "  body {:?}", def.body);
        for span in &def.body_spans {
            let _ = writeln!(out, "  span {span:?}");
        }
        for cue in &def.nested_cues {
            let _ = writeln!(out, "  cue {cue:?}");
        }
    }
    out
}

#[test]
fn sample_paper_parity() {
    let blocks = parse_markdown(&strip_footnote_definition_lines(SAMPLE_PAPER));
    let gloss = parse_gloss_document(SAMPLE_PAPER, &blocks);
    let now = dump(&blocks, &gloss);
    let golden = GOLDEN.replace("\r\n", "\n");
    for (line, (was, is)) in golden.lines().zip(now.lines()).enumerate() {
        assert_eq!(is, was, "parity line {}", line + 1);
    }
    assert_eq!(now.lines().count(), golden.lines().count());
}
