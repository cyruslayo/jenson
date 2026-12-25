//! Links: a quiet underline, a destination preview in the corner, and anchors that unfold what
//! they point into.

use std::ops::Range;
use std::time::Duration;

use rune::{Color, El, Link, LinkPaint, TextDecoration, Tx, row, text};

use super::markdown::{Block, LinkRange, slugify};
use super::metrics::plex_sans_medium;
use super::search::ACTIVE_KEY;
use super::{
    BASELINE, ReaderShell, ReaderState, SCROLLBAR_W, accent_ink, clamp_scroll, hint_width, peek_bg,
    secondary_ink, toolbar_border, top_hint_font,
};
use crate::reader::gloss::GlossDef;

const PREVIEW_MAX_W: f32 = 420.0;
const PREVIEW_PAD_X: f32 = 10.0;
const PREVIEW_H: f32 = 26.0;
const PREVIEW_EDGE: f32 = 12.0;

/// Archival underline: firmer than the `#C8C0B2` hairline under glossary terms.
pub fn link_underline() -> Color {
    Color::srgb(0x8C8170)
}

pub fn strike_color() -> Color {
    Color::srgb(0x7A7368)
}

/// An anchor on its way. The frame that unfolds the page is instant, and so would be any scroll in
/// it; the glide starts one frame later.
#[derive(Clone, Copy, Debug)]
pub struct Jump {
    target: usize,
    landing: Landing,
    /// Whether the unfolded page has had its frame.
    drawn: bool,
}

impl Jump {
    pub fn new(target: usize, landing: Landing) -> Self {
        Self { target, landing, drawn: false }
    }
}

/// How a jump ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Glides until the heading rests under the top bar.
    Heading,
    /// The same without the way there, for a page that has just been opened.
    HeadingAtOnce,
    /// Brings the active search match into view, if it is not already.
    Match,
}

/// What a link's address asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination<'a> {
    /// Heading in this document, without the `#`.
    Anchor(&'a str),
    Web(&'a str),
    /// Another file next to this one.
    File(&'a str),
    /// A scheme the reader does not open, such as `file:` or `javascript:`.
    Unsupported,
}

pub fn destination(dest: &str) -> Destination<'_> {
    if let Some(anchor) = dest.strip_prefix('#') {
        return Destination::Anchor(anchor);
    }
    let scheme = dest
        .split_once(':')
        .map(|(scheme, _)| scheme)
        .filter(|s| s.starts_with(|c: char| c.is_ascii_alphabetic()))
        .filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')));
    match scheme.map(str::to_ascii_lowercase).as_deref() {
        Some("http" | "https" | "mailto") => Destination::Web(dest),
        Some(_) => Destination::Unsupported,
        None => Destination::File(dest),
    }
}

pub fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| char::from(*b).to_digit(16));
        if bytes[at] == b'%'
            && let (Some(high), Some(low)) = (hex(at + 1), hex(at + 2))
        {
            out.push((high * 16 + low) as u8);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Shortens `text` in the middle to `width`, so both the site and the end of a long address show.
pub fn elided(text: &str, width: f32) -> String {
    let metrics = plex_sans_medium();
    let measure = |s: &str| metrics.measure_px(s, top_hint_font().size);
    if measure(text) <= width {
        return text.to_string();
    }
    let room = width - measure("…");
    let take = |chars: &mut dyn Iterator<Item = char>, room: f32| {
        let mut used = 0.0;
        let mut out = Vec::new();
        for c in chars {
            used += measure(c.encode_utf8(&mut [0; 4]));
            if used > room {
                break;
            }
            out.push(c);
        }
        out
    };
    let head: String = take(&mut text.chars(), room * 0.6).into_iter().collect();
    let tail: String = take(&mut text.chars().rev(), room * 0.4).into_iter().rev().collect();
    format!("{head}…{tail}")
}

/// Without control characters and the invisible marks that reorder or hide part of an address.
pub fn printable(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
    };
    text.chars().filter(|&c| !hidden(c)).collect()
}

/// Adds the links and strikes of `within`, a piece of the authored text drawn after `offset`
/// bytes of list marker.
fn attach(
    links: &[LinkRange],
    strikes: &[Range<usize>],
    label: &str,
    within: Range<usize>,
    offset: usize,
    id: impl Fn(usize) -> String,
    mut el: El,
) -> El {
    let inside = |r: &Range<usize>| within.start <= r.start && r.end <= within.end;
    let drawn = |r: &Range<usize>| r.start - within.start + offset..r.end - within.start + offset;
    let mut linked = false;
    for (n, link) in links.iter().enumerate().filter(|(_, l)| inside(&l.range)) {
        let lit = LinkPaint::new().color(accent_ink());
        el = el
            .text_decoration(TextDecoration::underline(drawn(&link.range)).color(link_underline()))
            .link(
                Link::new(drawn(&link.range), id(n))
                    .label(label[link.range.clone()].to_string())
                    .hover(lit)
                    .pressed(lit),
            );
        linked = true;
    }
    for strike in strikes.iter().filter(|r| inside(r)) {
        el = el.text_decoration(TextDecoration::strikethrough(drawn(strike)).color(strike_color()));
    }
    if linked {
        el = el
            .on_link(|st: &mut ReaderState, id: &str, tx: &mut Tx| st.reader.follow_link(id, tx))
            .on_link_hover(|st: &mut ReaderState, id: Option<&str>, _, tx: &mut Tx| {
                st.reader.hover_link(id, tx);
            });
    }
    el
}

pub fn attach_block_links(
    idx: usize,
    block: &Block,
    within: Range<usize>,
    offset: usize,
    el: El,
) -> El {
    let id = |n| format!("reader:link:{idx}:{n}");
    attach(&block.links, &block.strikes, &block.text, within, offset, id, el)
}

pub fn attach_card_links(def: &GlossDef, el: El) -> El {
    let id = |n| format!("reader:gloss:link:{}:{n}", def.id.0);
    attach(&def.body_links, &def.body_strikes, &def.body, 0..def.body.len(), 0, id, el)
}

pub fn render_link_preview(preview: &str, window_w: f32) -> El {
    let room = PREVIEW_MAX_W.min(window_w - SCROLLBAR_W - 2.0 * PREVIEW_EDGE) - 2.0 * PREVIEW_PAD_X;
    let shown = elided(preview, room);
    row()
        .key("reader:link:preview")
        .pin(None, None, Some(SCROLLBAR_W + PREVIEW_EDGE), Some(PREVIEW_EDGE))
        .w(hint_width(&shown) + 2.0 * PREVIEW_PAD_X)
        .h(PREVIEW_H)
        .items_center()
        .justify_center()
        .radius(4.0)
        .fill(peek_bg())
        .border(1.0, toolbar_border())
        .role("status")
        .label(preview.to_string())
        .child(text(shown.as_str()).font(top_hint_font()).color(secondary_ink()))
}

impl ReaderShell {
    fn link_dest(&self, id: &str) -> Option<&str> {
        let (place, n) = id.rsplit_once(':')?;
        let n: usize = n.parse().ok()?;
        let links = if let Some(gloss) = place.strip_prefix("reader:gloss:link:") {
            &self.gloss_doc.def(super::GlossId(gloss.parse().ok()?))?.body_links
        } else {
            &self.blocks.get(place.strip_prefix("reader:link:")?.parse::<usize>().ok()?)?.links
        };
        links.get(n).map(|l| l.dest.as_str())
    }

    /// Heading an anchor names, whether written as its slug or as its title.
    pub fn anchor_target(&self, anchor: &str) -> Option<usize> {
        let decoded = percent_decoded(anchor);
        let find = |slug: &str| self.blocks.iter().position(|b| b.slug.as_deref() == Some(slug));
        find(&decoded).or_else(|| find(&slugify(&decoded)))
    }

    fn link_preview_text(&self, dest: &str) -> String {
        let text = match destination(dest) {
            Destination::Anchor(anchor) => match self.anchor_target(anchor) {
                Some(idx) => format!("§ {}", self.blocks[idx].label),
                None => dest.to_string(),
            },
            _ => dest.to_string(),
        };
        printable(&text)
    }

    pub fn hover_link(&mut self, id: Option<&str>, tx: &mut Tx) {
        let preview = id.and_then(|id| self.link_dest(id)).map(|dest| self.link_preview_text(dest));
        if preview == self.link_preview {
            tx.live_only();
        } else {
            self.link_preview = preview;
            tx.instant();
        }
    }

    pub fn follow_link(&mut self, id: &str, tx: &mut Tx) {
        let Some(dest) = self.link_dest(id).map(str::to_string) else {
            return;
        };
        let from = id
            .strip_prefix("reader:link:")
            .and_then(|rest| rest.split_once(':')?.0.parse().ok());
        let note = match destination(&dest) {
            Destination::Anchor(anchor) => {
                self.go_to_anchor(anchor, from, tx);
                None
            }
            Destination::Web(url) => {
                tx.open_url(url).err().map(|_| "Couldn't open that link".to_string())
            }
            Destination::File(path) => {
                self.follow_file_link(path, from, tx);
                None
            }
            Destination::Unsupported => Some("This kind of link isn't opened".to_string()),
        };
        if let Some(note) = note {
            self.set_status(note, tx);
            tx.instant();
        }
    }

    /// Opens every fold around the section `anchor` names, then glides to it. `from` is the block
    /// that holds the link; it stays put while the page above it unfolds.
    pub fn go_to_anchor(&mut self, anchor: &str, from: Option<usize>, tx: &mut Tx) {
        let target = match self.anchor_target(anchor) {
            Some(target) => target,
            None if matches!(anchor, "" | "top") => 0,
            None => return self.say_no_section(anchor, tx),
        };
        if self.gloss_blocks.len() == self.blocks.len() {
            self.unfold_around(target, from, tx);
            self.start_jump(Jump::new(target, Landing::Heading), tx);
        }
    }

    /// Opens every fold around block `target` at once.
    pub fn unfold_around(&mut self, target: usize, from: Option<usize>, tx: &mut Tx) {
        let hides = |fold: &(usize, usize)| (fold.0..=fold.1).contains(&target);
        let folds: Vec<_> = self
            .pipeline
            .fold_state()
            .folds()
            .iter()
            .map(|fold| (fold.start_block, fold.end_block))
            .collect();
        if folds.iter().any(hides) {
            let kept: Vec<_> =
                self.collapsed_ranges().into_iter().filter(|fold| !hides(fold)).collect();
            let anchor = from.unwrap_or_else(|| self.swap_anchor(|_| true));
            self.swap_folds_around(anchor, tx, |shell| shell.replace_folds(&kept));
            for (start, end) in folds.into_iter().filter(hides) {
                self.forget_saved_folds_in(start, end);
            }
        }
    }

    pub fn start_jump(&mut self, jump: Jump, tx: &mut Tx) {
        self.selection_toolbar = None;
        self.pending_jump = Some(jump);
        tx.wake_after(Duration::ZERO);
    }

    /// Second step of a jump, called on every poll.
    pub fn finish_jump(&mut self, tx: &mut Tx) {
        let Some(jump) = &mut self.pending_jump else {
            return;
        };
        if !std::mem::replace(&mut jump.drawn, true) {
            tx.wake_after(Duration::ZERO);
            return;
        }
        let Jump { target, landing, .. } = *jump;
        self.pending_jump = None;
        if self.gloss_blocks.len() != self.blocks.len() {
            return;
        }
        if landing == Landing::Match {
            if self.search.is_some() {
                tx.scroll_center_highlight_unless_visible_in(
                    "reader:viewport",
                    format!("reader:block:{target}"),
                    ACTIVE_KEY,
                );
            }
            return;
        }
        let cfg = self.current_pipeline_config();
        let layout = self.pipeline.layout(&self.gloss_blocks, &cfg);
        let max = self.content_height(&layout) - self.metrics.get().viewport_h;
        let top = if target == 0 { 0.0 } else { self.block_screen_top(&layout, target) - BASELINE };
        let top = clamp_scroll(top, max);
        if landing == Landing::HeadingAtOnce {
            self.scroll_y = top;
            tx.scroll_to_instant("reader:viewport", 0.0, top);
        } else {
            tx.scroll_to("reader:viewport", 0.0, top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_are_told_apart() {
        assert_eq!(destination("#a-b"), Destination::Anchor("a-b"));
        assert_eq!(destination("HTTPS://a.test"), Destination::Web("HTTPS://a.test"));
        assert_eq!(destination("mailto:me@a.test"), Destination::Web("mailto:me@a.test"));
        assert_eq!(destination("../notes/a b.md#x"), Destination::File("../notes/a b.md#x"));
        assert_eq!(destination("notes/1:2.md"), Destination::File("notes/1:2.md"));
        for dest in ["file:///etc/passwd", "javascript:alert(1)", "C:\\a.md", "data:text/html,x"] {
            assert_eq!(destination(dest), Destination::Unsupported, "{dest}");
        }
    }

    #[test]
    fn long_addresses_keep_both_ends() {
        let long = format!("https://example.test/{}/end.html", "path/".repeat(60));
        let shown = elided(&long, 300.0);
        assert!(shown.starts_with("https://example.test/") && shown.ends_with("end.html"), "{shown}");
        assert!(plex_sans_medium().measure_px(&shown, top_hint_font().size) <= 300.0);
        assert_eq!(elided("short", 300.0), "short");
    }

    #[test]
    fn anchors_decode_and_previews_hide_nothing() {
        assert_eq!(percent_decoded("%C3%BCber%20a%zz%"), "über a%zz%");
        assert_eq!(printable("https://a.test/\u{202E}gpj.exe\n"), "https://a.test/gpj.exe");
    }
}
