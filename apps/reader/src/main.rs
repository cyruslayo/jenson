#![forbid(unsafe_code)]

use core_units::{BaseY, BlockId, SubPx};
use rune::tok::{self, type_};
use rune::{AppSpec, Cx, El, col, el, text};

const SMOKE_MD: &str = include_str!("../../../verification/fixtures/m0_smoke.md");

#[derive(Clone, Debug)]
struct SmokeBlock {
    id: BlockId,
    is_heading: bool,
    top: BaseY,
    text: &'static str,
}

struct ReaderState {
    blocks: Vec<SmokeBlock>,
}

impl Default for ReaderState {
    fn default() -> Self {
        let mut blocks = Vec::new();
        let mut cursor_y = SubPx::from_px(32);
        for (idx, raw) in SMOKE_MD.lines().enumerate() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let is_heading = trimmed.starts_with('#');
            let content = trimmed.trim_start_matches('#').trim();
            let line_h = if is_heading {
                SubPx::from_px(36)
            } else {
                SubPx::from_px(24)
            };
            blocks.push(SmokeBlock {
                id: BlockId(idx as u32),
                is_heading,
                top: BaseY(cursor_y),
                text: content,
            });
            cursor_y = cursor_y.saturating_add(line_h);
        }
        Self { blocks }
    }
}

fn view(s: &ReaderState, _: &mut Cx<ReaderState>) -> El {
    let t = tok::theme(false);
    let mut column = col()
        .w_full()
        .h_full()
        .padding(48.0)
        .gap(12.0)
        .fill(t.bg);

    for (i, block) in s.blocks.iter().enumerate() {
        let role = if block.is_heading { "heading" } else { "paragraph" };
        let style = if block.is_heading {
            type_::TITLE
        } else {
            type_::BODY
        };
        let _settled_y_px = block.top.0.to_f32_px();
        let key = format!("block:{}", i);
        let node = el()
            .key(key)
            .role(role)
            .label(block.text)
            .child(text(block.text).font(style).color(t.text));
        column = column.child(node);
    }

    column
}

fn main() {
    rune::run(AppSpec::<ReaderState>::new(
        "Fluid Reader (M0)",
        (1280.0, 800.0),
        ReaderState::default,
        view,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn smoke_fixture_renders_calm_blocks() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(ReaderState::default(), view, (1280.0, 800.0), env);
        rt.frame(0.0);
        assert!(rt.find("block:0").is_some(), "first block must be mounted");
        assert!(rt.find("block:1").is_some(), "second block must be mounted");
        let rect0 = rt.presented("block:0").expect("block:0 presented");
        let rect1 = rt.presented("block:1").expect("block:1 presented");
        assert!(
            rect0.0[1] < rect1.0[1],
            "blocks must stack monotonically: {} < {}",
            rect0.0[1],
            rect1.0[1]
        );
    }
}
