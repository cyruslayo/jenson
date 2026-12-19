use rune::tok;
use rune::{Cx, El, col};

use super::{ReaderState, SceneId, append_blocks};

pub fn enter(s: &mut ReaderState) {
    s.scene = SceneId::Smoke;
}

pub fn view(s: &ReaderState, _: &mut Cx<ReaderState>) -> El {
    let t = tok::theme(false);
    let column = col()
        .w_full()
        .h_full()
        .padding(48.0)
        .gap(12.0)
        .fill(t.bg);

    append_blocks(column, &s.blocks, t.text)
}
