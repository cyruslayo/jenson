use rune::tok::{self, type_};
use rune::{Cx, El, col, el, text};

use super::{ReaderState, SceneId, append_blocks};

const HEADER: &str = "Scene Lab: Fold (Stub)";

pub fn enter(s: &mut ReaderState) {
    s.scene = SceneId::Fold;
}

pub fn view(s: &ReaderState, _: &mut Cx<ReaderState>) -> El {
    let t = tok::theme(false);
    let column = col()
        .w_full()
        .h_full()
        .padding(48.0)
        .gap(12.0)
        .fill(t.bg)
        .child(
            el().key("scene:fold:header")
                .role("heading")
                .label(HEADER)
                .child(text(HEADER).font(type_::TITLE).color(t.text)),
        );

    append_blocks(column, &s.blocks, t.text)
}
