pub mod fold;
pub mod gloss;
pub mod pipeline;
pub mod saliency;
pub mod smoke;

use core_units::{BaseY, BlockId, SubPx};
use rune::tok::type_;
use rune::{Color, Cx, El, KeyEvent, Tx, el, text};

pub const SMOKE_MD: &str = include_str!("../../../../verification/fixtures/m0_smoke.md");

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SceneId {
    #[default]
    Smoke,
    Reader,
    Fold,
    Gloss,
    Pipeline,
    Saliency,
}

#[derive(Clone, Debug)]
pub struct SmokeBlock {
    #[allow(dead_code)]
    pub id: BlockId,
    pub is_heading: bool,
    pub top: BaseY,
    pub text: &'static str,
}

pub struct ReaderState {
    pub scene: SceneId,
    pub blocks: Vec<SmokeBlock>,
    pub reader: crate::reader::ReaderShell,
    pub fold_lab: fold::FoldLabState,
    pub gloss_lab: gloss::GlossLabState,
    pub pipeline_lab: pipeline::PipelineLabState,
    pub saliency_lab: saliency::SaliencyLabState,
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
        Self {
            scene: SceneId::Smoke,
            blocks,
            reader: crate::reader::ReaderShell::default(),
            fold_lab: fold::FoldLabState::default(),
            gloss_lab: gloss::GlossLabState::default(),
            pipeline_lab: pipeline::PipelineLabState::default(),
            saliency_lab: saliency::SaliencyLabState::default(),
        }
    }
}

pub type SceneEnter = fn(&mut ReaderState);

pub const SCENES: &[(&str, SceneEnter)] = &[
    ("smoke", smoke::enter),
    ("fold", fold::enter),
    ("gloss", gloss::enter),
    ("pipeline", pipeline::enter),
    ("saliency", saliency::enter),
];

pub fn poll(s: &mut ReaderState, t_sec: f64, tx: &mut Tx) -> bool {
    match s.scene {
        SceneId::Reader => crate::reader::poll(s, t_sec, tx),
        SceneId::Fold => fold::poll(s, t_sec, tx),
        SceneId::Gloss => gloss::poll(s, t_sec, tx),
        SceneId::Pipeline => pipeline::poll(s, t_sec, tx),
        SceneId::Saliency => saliency::poll(s, t_sec, tx),
        _ => false,
    }
}

pub fn on_key(s: &mut ReaderState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match s.scene {
        SceneId::Reader => crate::reader::on_key(s, ev, tx),
        SceneId::Fold => fold::on_key(s, ev, tx),
        SceneId::Gloss => gloss::on_key(s, ev, tx),
        SceneId::Pipeline => pipeline::on_key(s, ev, tx),
        SceneId::Saliency => saliency::on_key(s, ev, tx),
        _ => false,
    }
}

pub fn view(s: &ReaderState, cx: &mut Cx<ReaderState>) -> El {
    match s.scene {
        SceneId::Reader => crate::reader::view(s, cx),
        SceneId::Smoke => smoke::view(s, cx),
        SceneId::Fold => fold::view(s, cx),
        SceneId::Gloss => gloss::view(s, cx),
        SceneId::Pipeline => pipeline::view(s, cx),
        SceneId::Saliency => saliency::view(s, cx),
    }
}

pub fn append_blocks(mut column: El, blocks: &[SmokeBlock], text_color: Color) -> El {
    for (i, block) in blocks.iter().enumerate() {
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
            .child(text(block.text).font(style).color(text_color));
        column = column.child(node);
    }
    column
}
