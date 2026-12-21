use doc_fold::{FoldSegment, SegmentKind};
use fluid_gloss::{GradientStage, PlacementPreference, ScopedDef, resolve_scoped_def};
use reader_pipeline::{
    AnchorConfig, AnchorEntry, AnchorId, BaseBlockSpan, BaseY, BlockId, Bps, FoldOp, GlossId,
    GlossOp, Millis, PipelineConfig, PipelineLayout, PipelineOp, PipelineState, ResolutionTier,
    ScreenGlossPlacement, ScreenY, SubPx, WearConfig, WearOp,
};
use rune::tok::{self, type_};
use rune::{Color, Cx, El, Key, KeyEvent, ScrollSpec, Spring, Tx, col, el, oklch, row, text};
use span_anchor::create_anchor;

use super::{ReaderState, SceneId};

pub const PIPELINE_FIXTURE_MD: &str =
    include_str!("../../../../verification/fixtures/pipeline_fixture.md");

const TOOLBAR_H: f32 = 44.0;
const DOC_WIDTH: f32 = 720.0;
const DOC_PAD_X: f32 = 28.0;
const GUTTER_W: f32 = 280.0;
const GUTTER_GAP: f32 = 24.0;
const WIDE_MIN_WIDTH: f32 = 1040.0;
const ANIM_MS: u64 = 150;
const CUE_GLOSS_HEIGHT_PX: i32 = 100;
const RAIL_W: f32 = 6.0;
const RAIL_GAP: f32 = 8.0;
const TRACK_W: f32 = 34.0;
const TRACK_H_MARGIN: f32 = 40.0;

const SYMBOL_THETA: u32 = 1;
const SYMBOL_ALPHA: u32 = 2;
const SYMBOL_LAMBDA: u32 = 3;

#[derive(Clone, Copy, Debug)]
struct GlossCopy {
    title: &'static str,
    body: &'static str,
    badge: &'static str,
}

fn gloss_copy(id: u32) -> GlossCopy {
    match id {
        100 => GlossCopy {
            title: "θ · Sampling temperature (S1)",
            body: "Scales softmax logits during sampling; higher values flatten the token distribution.",
            badge: "definition · Section 1 scope",
        },
        101 => GlossCopy {
            title: "α · Learning-rate decay (S1)",
            body: "Multiplies each gradient update by a global decay factor across training steps.",
            badge: "definition · Section 1 scope",
        },
        102 => GlossCopy {
            title: "λ · Display weight (S2)",
            body: "Weights each term in the display equation; defined only inside Section 2 scope.",
            badge: "definition · Section 2 scope",
        },
        103 => GlossCopy {
            title: "θ · Margin resolution (S3)",
            body: "Returns to sampling temperature after the fold while anchoring the Section 3 margin card.",
            badge: "definition · Section 3 scope",
        },
        104 => GlossCopy {
            title: "α · Global decay (S3)",
            body: "Returns to global learning-rate decay across every experimental protocol run.",
            badge: "definition · Section 3 scope",
        },
        110 => GlossCopy {
            title: "λ · Folded anchor (S2)",
            body: "Weights display terms; this card must disappear inside the collapsed fold spine.",
            badge: "folded anchor · suppressed",
        },
        120 => GlossCopy {
            title: "θ · Margin card above fold",
            body: "Anchored on block 2; stays above the fold spine while its ScreenY margin slot resolves collisions.",
            badge: "margin · ScreenY stacked",
        },
        121 => GlossCopy {
            title: "α · Margin card below fold",
            body: "Anchored on block 21; projects past the fold spine and stacks after block 2 or degrades to DimOverlay.",
            badge: "margin · ScreenY stacked",
        },
        130 => GlossCopy {
            title: "Edit note · live reflow",
            body: "Anchored on block 1; shifts block 2 down in ScreenY so its provenance highlight relocates live.",
            badge: "edit-resilient · ScreenY projected",
        },
        _ => GlossCopy {
            title: "Pipeline gloss",
            body: "Contextual gloss card.",
            badge: "composed pipeline",
        },
    }
}

#[derive(Clone, Copy, Debug)]
struct BlockText {
    text: &'static str,
    is_heading: bool,
}

#[derive(Clone, Copy, Debug)]
struct CueSpec {
    key: &'static str,
    block_index: usize,
    glyph: &'static str,
    caption: &'static str,
    gloss_id: u32,
}

fn default_cues() -> Vec<CueSpec> {
    vec![
        CueSpec {
            key: "pipe:cue:theta_s1",
            block_index: 2,
            glyph: "θ",
            caption: "temp · S1",
            gloss_id: 100,
        },
        CueSpec {
            key: "pipe:cue:alpha_s1",
            block_index: 2,
            glyph: "α",
            caption: "decay · S1",
            gloss_id: 101,
        },
        CueSpec {
            key: "pipe:cue:lambda_s2",
            block_index: 10,
            glyph: "λ",
            caption: "weight · S2",
            gloss_id: 102,
        },
        CueSpec {
            key: "pipe:cue:theta_s3",
            block_index: 21,
            glyph: "θ",
            caption: "margin · S3",
            gloss_id: 103,
        },
        CueSpec {
            key: "pipe:cue:alpha_s3",
            block_index: 21,
            glyph: "α",
            caption: "decay · S3",
            gloss_id: 104,
        },
    ]
}

fn block_height_px(block: &BlockText, cue_count: usize) -> i32 {
    let cue_h = if cue_count > 0 { 28 } else { 0 };
    if block.is_heading {
        let base = if block.text.chars().count() > 55 {
            42
        } else {
            32
        };
        base + cue_h
    } else {
        let chars = block.text.chars().count() as i32;
        let lines = ((chars + 75) / 76).max(1);
        (lines * 17 + 10 + cue_h).max(32)
    }
}

fn glyph_offset(text: &str, glyph: char) -> u32 {
    text.find(glyph)
        .map(|byte_idx| byte_idx as u32)
        .unwrap_or(0)
}

fn build_scoped_defs(texts: &[BlockText]) -> Vec<ScopedDef> {
    let mut defs = Vec::new();
    let push = |defs: &mut Vec<ScopedDef>,
                symbol_id: u32,
                def_block: usize,
                glyph: char,
                scope_end_block: Option<usize>| {
        if let Some(block) = texts.get(def_block) {
            defs.push(ScopedDef {
                symbol_id,
                def_block,
                def_offset: glyph_offset(block.text, glyph),
                scope_end_block,
            });
        }
    };
    push(&mut defs, SYMBOL_THETA, 2, 'θ', Some(3));
    push(&mut defs, SYMBOL_ALPHA, 2, 'α', Some(3));
    push(&mut defs, SYMBOL_THETA, 5, 'θ', Some(20));
    push(&mut defs, SYMBOL_ALPHA, 5, 'α', Some(20));
    push(&mut defs, SYMBOL_LAMBDA, 10, 'λ', Some(20));
    push(&mut defs, SYMBOL_THETA, 21, 'θ', None);
    push(&mut defs, SYMBOL_ALPHA, 21, 'α', None);
    defs
}

type AnchorSpec = (u32, usize, &'static str);

fn parse_pipeline_fixture() -> (Vec<BlockText>, Vec<(usize, Bps)>, Vec<AnchorSpec>) {
    let mut texts = Vec::new();
    let mut saliency = Vec::new();
    let mut anchor_specs = Vec::new();
    for raw in PIPELINE_FIXTURE_MD.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("<!--@sal ") {
            let rest = rest.strip_suffix("-->").unwrap_or(rest).trim();
            for tok in rest.split_whitespace() {
                if let Some((idx_raw, val_raw)) = tok.split_once('=')
                    && let (Ok(idx), Ok(val)) = (idx_raw.parse::<usize>(), val_raw.parse::<u16>())
                {
                    saliency.push((idx, Bps(val.min(10_000))));
                }
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("<!--@anchor ") {
            let rest = rest.strip_suffix("-->").unwrap_or(rest).trim();
            let mut parts = rest.splitn(3, ' ');
            let id_part = parts.next().unwrap_or("");
            let block_part = parts.next().unwrap_or("");
            let quote_part = parts.next().unwrap_or("");
            let id = id_part.strip_prefix("id=").and_then(|s| s.parse::<u32>().ok());
            let block = block_part
                .strip_prefix("block=")
                .and_then(|s| s.parse::<usize>().ok());
            let quote = quote_part.strip_prefix("quote=");
            if let (Some(id), Some(block), Some(quote)) = (id, block, quote) {
                anchor_specs.push((id, block, quote));
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            continue;
        }
        let is_heading = trimmed.starts_with('#');
        let content = trimmed.trim_start_matches('#').trim();
        texts.push(BlockText {
            text: content,
            is_heading,
        });
    }
    (texts, saliency, anchor_specs)
}

fn build_anchor_entries(texts: &[BlockText], specs: &[AnchorSpec]) -> Vec<AnchorEntry> {
    let doc_refs: Vec<&str> = texts.iter().map(|b| b.text).collect();
    let anchor_cfg = AnchorConfig::default();
    let mut anchors = Vec::with_capacity(specs.len());
    for &(id, block, quote) in specs {
        let Some(text) = doc_refs.get(block) else {
            continue;
        };
        let Some(start) = text.find(quote) else {
            continue;
        };
        let Some(anchor) = create_anchor(
            &doc_refs,
            BlockId(block as u32),
            start,
            start + quote.len(),
            &anchor_cfg,
        ) else {
            continue;
        };
        anchors.push(AnchorEntry {
            id: AnchorId(id),
            anchor,
        });
    }
    anchors
}

fn default_pipeline_cfg() -> PipelineConfig {
    PipelineConfig {
        gloss: fluid_gloss::GlossConfig {
            anim_duration: Millis(ANIM_MS),
            ..fluid_gloss::GlossConfig::default()
        },
        fold: doc_fold::FoldConfig {
            anim_duration: Millis(ANIM_MS),
            ..doc_fold::FoldConfig::default()
        },
        wear: WearConfig::default(),
        anchor: AnchorConfig::default(),
        scrollbar_track_height: SubPx(0),
        scrollbar_min_mark_height: SubPx::from_px(4),
    }
}

fn stage2_pipeline_cfg() -> PipelineConfig {
    let mut cfg = default_pipeline_cfg();
    cfg.wear.modulation_strength_bps = Bps(10_000);
    cfg
}

fn build_lab_state(
    blocks: &[BaseBlockSpan],
    saliency: &[(usize, Bps)],
    cfg: &PipelineConfig,
) -> PipelineState {
    let mut quiet_wear = cfg.wear;
    let target_modulation = cfg.wear.modulation_strength_bps;
    quiet_wear.modulation_strength_bps = Bps(0);
    let mut state = PipelineState::new(blocks.len(), quiet_wear);
    for &(idx, bps) in saliency {
        let _ = state.commit(
            blocks,
            cfg,
            PipelineOp::Wear(WearOp::SetSaliency {
                block_index: idx,
                saliency_bps: bps,
            }),
            None,
        );
    }
    if target_modulation.0 != 0 {
        let _ = state.commit(
            blocks,
            cfg,
            PipelineOp::Wear(WearOp::SetModulationStrength(target_modulation)),
            None,
        );
    }
    state
}

#[derive(Clone, Debug)]
pub struct PipelineLabState {
    state: PipelineState,
    cfg: PipelineConfig,
    blocks: Vec<BaseBlockSpan>,
    texts: Vec<BlockText>,
    render_texts: Vec<String>,
    saliency: Vec<(usize, Bps)>,
    anchors: Vec<AnchorEntry>,
    stage2_mode: bool,
    cues: Vec<CueSpec>,
    scoped_defs: Vec<ScopedDef>,
    mode_label: &'static str,
    last_t_sec: Option<f64>,
    scroll_offset_y: SubPx,
    anchor_block: Option<BlockId>,
}

impl Default for PipelineLabState {
    fn default() -> Self {
        let (texts, saliency, anchor_specs) = parse_pipeline_fixture();
        let anchors = build_anchor_entries(&texts, &anchor_specs);
        let render_texts: Vec<String> = texts.iter().map(|b| String::from(b.text)).collect();
        let cues = default_cues();
        let mut blocks = Vec::with_capacity(texts.len());
        let mut cursor_y = SubPx(0);
        for (idx, block) in texts.iter().enumerate() {
            let cue_count = cues.iter().filter(|c| c.block_index == idx).count();
            let h_px = block_height_px(block, cue_count);
            let height = SubPx::from_px(h_px);
            blocks.push(BaseBlockSpan::new(
                BlockId(idx as u32),
                BaseY(cursor_y),
                height,
            ));
            cursor_y = cursor_y.saturating_add(height);
        }
        let scoped_defs = build_scoped_defs(&texts);
        let cfg = default_pipeline_cfg();
        let state = build_lab_state(&blocks, &saliency, &cfg);
        Self {
            state,
            cfg,
            blocks,
            texts,
            render_texts,
            saliency,
            anchors,
            stage2_mode: false,
            cues,
            scoped_defs,
            mode_label: "1 Quiet",
            last_t_sec: None,
            scroll_offset_y: SubPx(0),
            anchor_block: None,
        }
    }
}

impl PipelineLabState {
    fn instant_cfg(&self) -> PipelineConfig {
        let mut cfg = self.cfg;
        cfg.gloss.anim_duration = Millis(0);
        cfg.fold.anim_duration = Millis(0);
        cfg
    }

    fn reset_with_cfg(
        &mut self,
        mode_label: &'static str,
        cfg: PipelineConfig,
        stage2_mode: bool,
    ) {
        self.state = build_lab_state(&self.blocks, &self.saliency, &cfg);
        self.cfg = cfg;
        self.render_texts = self.texts.iter().map(|b| String::from(b.text)).collect();
        self.stage2_mode = stage2_mode;
        self.mode_label = mode_label;
        self.last_t_sec = None;
        self.scroll_offset_y = SubPx(0);
        self.anchor_block = None;
    }

    fn reset_quiet(&mut self, mode_label: &'static str) {
        self.reset_with_cfg(mode_label, default_pipeline_cfg(), false);
    }

    fn current_text(&self, block_index: usize) -> &str {
        if let Some(text) = self.render_texts.get(block_index) {
            return text.as_str();
        }
        self.texts
            .get(block_index)
            .map(|b| b.text)
            .unwrap_or("")
    }

    fn track_anchor_delta(&mut self, delta: SubPx) {
        self.scroll_offset_y = SubPx(self.scroll_offset_y.0.saturating_add(delta.0));
    }

    pub fn apply_quiet(&mut self) {
        self.reset_quiet("1 Quiet");
    }

    pub fn apply_interline_fold(&mut self) {
        self.reset_quiet("2 Interline above Fold 4..=20");
        let instant = self.instant_cfg();
        let anchor = self.blocks.get(2).map(|b| b.id);
        let res = self.state.commit(
            &self.blocks,
            &instant,
            PipelineOp::Batch {
                gloss: Some(GlossOp::Open {
                    id: GlossId(100),
                    anchor_block: 2,
                    parent: None,
                    stage: GradientStage::Excerpt,
                    content_height: SubPx::from_px(100),
                    preference: PlacementPreference::ForceInterline,
                }),
                fold: Some(FoldOp::CollapseRange {
                    start: 4,
                    end: 20,
                    target_bps: Bps(10_000),
                }),
                wear: None,
            },
            anchor,
        );
        self.track_anchor_delta(res.scroll_delta);
        self.anchor_block = anchor;
    }

    pub fn apply_margin_fold(&mut self) {
        self.reset_quiet("3 Margin Collision + Fold 4..=20");
        let instant = self.instant_cfg();
        let anchor = self.blocks.get(2).map(|b| b.id);
        let _ = self.state.commit(
            &self.blocks,
            &instant,
            PipelineOp::Gloss(GlossOp::Open {
                id: GlossId(120),
                anchor_block: 2,
                parent: None,
                stage: GradientStage::Excerpt,
                content_height: SubPx::from_px(200),
                preference: PlacementPreference::ForceMargin,
            }),
            anchor,
        );
        let _ = self.state.commit(
            &self.blocks,
            &instant,
            PipelineOp::Gloss(GlossOp::Open {
                id: GlossId(121),
                anchor_block: 21,
                parent: None,
                stage: GradientStage::Excerpt,
                content_height: SubPx::from_px(100),
                preference: PlacementPreference::ForceMargin,
            }),
            anchor,
        );
        let res = self.state.commit(
            &self.blocks,
            &instant,
            PipelineOp::Fold(FoldOp::CollapseRange {
                start: 4,
                end: 20,
                target_bps: Bps(10_000),
            }),
            anchor,
        );
        self.track_anchor_delta(res.scroll_delta);
        self.anchor_block = anchor;
    }

    pub fn apply_suppressed(&mut self) {
        self.reset_quiet("4 Suppressed Gloss + Fold 4..=20");
        let instant = self.instant_cfg();
        let anchor = self.blocks.get(2).map(|b| b.id);
        let _ = self.state.commit(
            &self.blocks,
            &instant,
            PipelineOp::Gloss(GlossOp::Open {
                id: GlossId(110),
                anchor_block: 10,
                parent: None,
                stage: GradientStage::Excerpt,
                content_height: SubPx::from_px(100),
                preference: PlacementPreference::Auto,
            }),
            anchor,
        );
        let res = self.state.commit(
            &self.blocks,
            &instant,
            PipelineOp::Fold(FoldOp::CollapseRange {
                start: 4,
                end: 20,
                target_bps: Bps(10_000),
            }),
            anchor,
        );
        self.track_anchor_delta(res.scroll_delta);
        self.anchor_block = anchor;
    }

    pub fn apply_anim(&mut self) {
        self.reset_quiet("5 Anim Interline + Fold 4..=20");
        self.cfg = default_pipeline_cfg();
        let cfg = self.cfg;
        let anchor = self.blocks.get(2).map(|b| b.id);
        let res = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Batch {
                gloss: Some(GlossOp::Open {
                    id: GlossId(100),
                    anchor_block: 2,
                    parent: None,
                    stage: GradientStage::Excerpt,
                    content_height: SubPx::from_px(100),
                    preference: PlacementPreference::ForceInterline,
                }),
                fold: Some(FoldOp::CollapseRange {
                    start: 4,
                    end: 20,
                    target_bps: Bps(10_000),
                }),
                wear: None,
            },
            anchor,
        );
        self.track_anchor_delta(res.scroll_delta);
        self.anchor_block = anchor;
        self.last_t_sec = None;
    }

    pub fn apply_unified(&mut self) {
        self.reset_with_cfg("6 Unified", stage2_pipeline_cfg(), true);
        let cfg = self.cfg;
        for (block_index, dt) in [
            (0usize, 30_000u64),
            (2, 16_000),
            (5, 8_000),
            (22, 22_000),
        ] {
            let _ = self.state.commit(
                &self.blocks,
                &cfg,
                PipelineOp::Wear(WearOp::RecordDwell {
                    block_index,
                    dt: Millis(dt),
                }),
                None,
            );
        }
        for (block_index, count) in [(10usize, 2u32), (24, 1)] {
            let _ = self.state.commit(
                &self.blocks,
                &cfg,
                PipelineOp::Wear(WearOp::RecordEdit { block_index, count }),
                None,
            );
        }
        let anchor = self.blocks.get(2).map(|b| b.id);
        let res = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Batch {
                gloss: Some(GlossOp::Open {
                    id: GlossId(100),
                    anchor_block: 2,
                    parent: None,
                    stage: GradientStage::Excerpt,
                    content_height: SubPx::from_px(100),
                    preference: PlacementPreference::ForceInterline,
                }),
                fold: Some(FoldOp::CollapseRange {
                    start: 10,
                    end: 20,
                    target_bps: Bps(10_000),
                }),
                wear: None,
            },
            anchor,
        );
        self.track_anchor_delta(res.scroll_delta);
        self.anchor_block = anchor;
    }

    pub fn apply_wear_fold(&mut self) {
        self.reset_with_cfg("7 Wear Fold", stage2_pipeline_cfg(), true);
        let cfg = self.cfg;
        let _ = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Wear(WearOp::RecordDwell {
                block_index: 5,
                dt: Millis(30_000),
            }),
            None,
        );
        let _ = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Wear(WearOp::RecordEdit {
                block_index: 19,
                count: 2,
            }),
            None,
        );
        let anchor = self.blocks.get(2).map(|b| b.id);
        let _ = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Gloss(GlossOp::Open {
                id: GlossId(110),
                anchor_block: 10,
                parent: None,
                stage: GradientStage::Excerpt,
                content_height: SubPx::from_px(100),
                preference: PlacementPreference::ForceInterline,
            }),
            anchor,
        );
        let res = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::FoldToHighInterest {
                threshold_bps: Bps(5_000),
                margin_blocks: 0,
            },
            anchor,
        );
        self.track_anchor_delta(res.scroll_delta);
        self.anchor_block = anchor;
    }

    pub fn apply_anchor_drift(&mut self) {
        self.reset_with_cfg("8 Anchor Drift", stage2_pipeline_cfg(), true);
        let cfg = self.cfg;
        let edited_anchor_block = self.texts[2].text.replace(
            "a sampling temperature",
            "a  sampling temperatuer",
        );
        self.render_texts[2] = edited_anchor_block;
        self.render_texts[24] = String::from(
            "24 Conclusion — This concluding paragraph was rewritten during a live edit session and no longer carries the anchored excerpt.",
        );
        let _ = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Wear(WearOp::RecordDwell {
                block_index: 2,
                dt: Millis(20_000),
            }),
            None,
        );
        let _ = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Wear(WearOp::RecordEdit {
                block_index: 21,
                count: 1,
            }),
            None,
        );
        let anchor = self.blocks.get(2).map(|b| b.id);
        let res = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Batch {
                gloss: Some(GlossOp::Open {
                    id: GlossId(130),
                    anchor_block: 1,
                    parent: None,
                    stage: GradientStage::Excerpt,
                    content_height: SubPx::from_px(100),
                    preference: PlacementPreference::ForceInterline,
                }),
                fold: Some(FoldOp::CollapseRange {
                    start: 10,
                    end: 20,
                    target_bps: Bps(10_000),
                }),
                wear: None,
            },
            anchor,
        );
        self.track_anchor_delta(res.scroll_delta);
        self.anchor_block = anchor;
        let _ = self.state.commit(
            &self.blocks,
            &cfg,
            PipelineOp::Gloss(GlossOp::Open {
                id: GlossId(110),
                anchor_block: 10,
                parent: None,
                stage: GradientStage::Excerpt,
                content_height: SubPx::from_px(100),
                preference: PlacementPreference::ForceInterline,
            }),
            anchor,
        );
    }

    fn on_cue_press(&mut self, cue_index: usize) {
        let Some(cue) = self.cues.get(cue_index).copied() else {
            return;
        };
        let id = GlossId(cue.gloss_id);
        let is_open = self
            .state
            .gloss_state()
            .entry(id)
            .is_some_and(|entry| !entry.is_closing());
        let cfg = self.cfg;
        if is_open {
            let _ = self.state.commit(
                &self.blocks,
                &cfg,
                PipelineOp::Gloss(GlossOp::Close(id)),
                self.anchor_block,
            );
            self.mode_label = "Interactive: cue pinned";
        } else {
            let _ = self.state.commit(
                &self.blocks,
                &cfg,
                PipelineOp::Gloss(GlossOp::Open {
                    id,
                    anchor_block: cue.block_index,
                    parent: None,
                    stage: GradientStage::Excerpt,
                    content_height: SubPx::from_px(CUE_GLOSS_HEIGHT_PX),
                    preference: PlacementPreference::Auto,
                }),
                self.anchor_block,
            );
            self.mode_label = "Interactive: cue opened";
        }
        self.last_t_sec = None;
    }
}

pub fn enter(s: &mut ReaderState) {
    s.scene = SceneId::Pipeline;
    s.pipeline_lab = PipelineLabState::default();
}

pub fn poll(s: &mut ReaderState, t_sec: f64, _tx: &mut Tx) -> bool {
    let lab = &mut s.pipeline_lab;
    let prev = lab.last_t_sec.replace(t_sec);
    let dt_ms = match prev {
        Some(p) if t_sec > p => (((t_sec - p) * 1000.0).round().max(0.0) as u64).max(1),
        _ => 0,
    };
    let was_animating = lab
        .state
        .gloss_state()
        .entries()
        .iter()
        .any(|entry| entry.is_animating())
        || lab
            .state
            .fold_state()
            .folds()
            .iter()
            .any(|fold| fold.is_animating())
        || lab.state.wear_is_animating();
    let animating = lab.state.step(Millis(dt_ms));
    was_animating || animating
}

pub fn on_key(s: &mut ReaderState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let handled = match &ev.key {
        Key::Text(k) if k == "1" => {
            s.pipeline_lab.apply_quiet();
            true
        }
        Key::Text(k) if k == "2" => {
            s.pipeline_lab.apply_interline_fold();
            true
        }
        Key::Text(k) if k == "3" => {
            s.pipeline_lab.apply_margin_fold();
            true
        }
        Key::Text(k) if k == "4" => {
            s.pipeline_lab.apply_suppressed();
            true
        }
        Key::Text(k) if k == "5" => {
            s.pipeline_lab.apply_anim();
            true
        }
        Key::Text(k) if k == "6" => {
            s.pipeline_lab.apply_unified();
            true
        }
        Key::Text(k) if k == "7" => {
            s.pipeline_lab.apply_wear_fold();
            true
        }
        Key::Text(k) if k == "8" => {
            s.pipeline_lab.apply_anchor_drift();
            true
        }
        _ => false,
    };
    if handled {
        tx.instant();
    }
    handled
}

fn render_block(
    lab: &PipelineLabState,
    layout: &PipelineLayout,
    block_index: usize,
    text_color: Color,
) -> El {
    let Some(block) = lab.texts.get(block_index) else {
        return el();
    };
    let block_text = lab.current_text(block_index);
    let h_px = lab
        .blocks
        .get(block_index)
        .map(|b| b.height.to_f32_px())
        .unwrap_or(32.0);
    let style = if block.is_heading {
        type_::TITLE
    } else {
        type_::BODY
    };
    let role = if block.is_heading {
        "heading"
    } else {
        "paragraph"
    };

    let mut content = col()
        .w_full()
        .gap(4.0)
        .child(text(block_text).font(style).color(text_color).wrap().w_full());

    let mut cue_row = row()
        .key(format!("pipe:cues:{block_index}"))
        .w_full()
        .gap(6.0);
    let mut has_cues = false;
    for (cue_idx, cue) in lab.cues.iter().enumerate() {
        if cue.block_index != block_index {
            continue;
        }
        has_cues = true;
        let label = format!("{} · {}", cue.glyph, cue.caption);
        let chip = el()
            .key(cue.key.to_string())
            .px(8.0)
            .py(2.0)
            .radius(4.0)
            .fill(oklch(0.94, 0.025, 250.0))
            .border(1.0, oklch(0.78, 0.045, 250.0))
            .role("button")
            .label(&label)
            .on_press(move |st: &mut ReaderState| st.pipeline_lab.on_cue_press(cue_idx))
            .child(text(label).font(type_::LABEL).color(oklch(0.28, 0.05, 250.0)));
        cue_row = cue_row.child(chip);
    }
    if has_cues {
        content = content.child(cue_row);
    }

    let inner = if lab.stage2_mode {
        let (read_wear, edit_wear) = layout
            .block_style(block_index)
            .map(|st| (st.read_wear_bps.0, st.edit_wear_bps.0))
            .unwrap_or((0, 0));
        let peak = read_wear.max(edit_wear) as f32 / 10_000.0;
        let patina_opacity = if peak > 0.0 { 0.10 + 0.35 * peak } else { 0.0 };
        let patina_fill = if read_wear > 0 {
            oklch(0.72, 0.09, 65.0)
        } else {
            oklch(0.52, 0.16, 252.0)
        };
        let rail_h = (h_px - 8.0).max(4.0);
        let prose_w = DOC_WIDTH - 2.0 * DOC_PAD_X - RAIL_W - RAIL_GAP;
        let rail = el()
            .key(format!("pipe:patina:{block_index}"))
            .w(RAIL_W)
            .h(rail_h)
            .radius(3.0)
            .fill(patina_fill)
            .opacity(patina_opacity);
        row()
            .w_full()
            .gap(RAIL_GAP)
            .child(rail)
            .child(content.w(prose_w))
    } else {
        content
    };

    let mut node = el()
        .key(format!("pipe:block:{block_index}"))
        .w_full()
        .h(h_px)
        .py(4.0)
        .role(role)
        .label(block_text)
        .child(inner);
    if lab.stage2_mode
        && let Some(style) = layout.block_style(block_index)
    {
        node = node.opacity(style.opacity_bps.0 as f32 / 10_000.0);
    }
    node
}

fn render_interline_card(
    lab: &PipelineLabState,
    id: GlossId,
    height: SubPx,
    cfg: PipelineConfig,
) -> Option<El> {
    let height_px = height.to_f32_px();
    if height_px <= 0.25 {
        return None;
    }
    let entry = lab.state.gloss_state().entry(id)?;
    let full_px = entry.content_height.to_f32_px() + cfg.gloss.interline_pad.to_f32_px();
    let show_text = height_px + 0.05 >= full_px;
    let copy = gloss_copy(id.0);
    let indent = 14.0 + (entry.depth as f32) * 22.0;

    let mut card = col()
        .key(format!("pipe:interline:{}", id.0))
        .w_full()
        .h(height_px)
        .pl(indent)
        .pr(14.0)
        .py(4.0)
        .gap(2.0)
        .radius(6.0)
        .fill(oklch(0.985, 0.004, 85.0))
        .border(1.5, oklch(0.68, 0.08, 250.0))
        .role("note")
        .label(copy.title);
    if show_text {
        card = card
            .child(
                text(copy.title)
                    .font(type_::LABEL)
                    .color(oklch(0.32, 0.10, 250.0))
                    .wrap()
                    .w_full(),
            )
            .child(
                text(copy.body)
                    .font(type_::BODY)
                    .color(oklch(0.25, 0.02, 255.0))
                    .wrap()
                    .w_full(),
            );
        if !copy.badge.is_empty() {
            card = card.child(
                text(copy.badge)
                    .font(type_::LABEL)
                    .color(oklch(0.68, 0.08, 250.0))
                    .wrap()
                    .w_full(),
            );
        }
    }
    Some(card)
}

fn render_margin_card(lab: &PipelineLabState, id: GlossId, height: SubPx) -> Option<El> {
    let height_px = height.to_f32_px();
    if height_px <= 0.25 {
        return None;
    }
    let entry = lab.state.gloss_state().entry(id)?;
    let full_px = entry.content_height.to_f32_px();
    let show_text = height_px + 0.05 >= full_px;
    let copy = gloss_copy(id.0);
    let mut card = col()
        .key(format!("pipe:margin:{}", id.0))
        .w_full()
        .h(height_px)
        .px(12.0)
        .py(8.0)
        .gap(2.0)
        .radius(8.0)
        .fill(oklch(0.985, 0.004, 85.0))
        .border(1.5, oklch(0.68, 0.08, 250.0))
        .role("note")
        .label(copy.title);
    if show_text {
        card = card
            .child(
                text(copy.title)
                    .font(type_::LABEL)
                    .color(oklch(0.30, 0.09, 250.0))
                    .wrap()
                    .w_full(),
            )
            .child(
                text(copy.body)
                    .font(type_::BODY)
                    .color(oklch(0.25, 0.02, 255.0))
                    .wrap()
                    .w_full(),
            );
        if !copy.badge.is_empty() {
            card = card.child(
                text(copy.badge)
                    .font(type_::LABEL)
                    .color(oklch(0.50, 0.06, 250.0))
                    .wrap()
                    .w_full(),
            );
        }
    }
    Some(card)
}

fn render_fold_spine(seg: &FoldSegment, layout: &PipelineLayout, text_color: Color) -> El {
    let SegmentKind::Fold {
        id,
        start_block,
        end_block,
        current_bps,
        total_pages,
        visible_pages,
        overflow_pages,
    } = seg.kind
    else {
        return el();
    };
    let spine_h = seg.screen_h.to_f32_px().max(1.0);
    let ticks = visible_pages.max(1);
    let tick_h = (spine_h / (ticks as f32)).max(1.0);
    let mut tick_stack = col().w(180.0).h(spine_h).gap(0.0);
    for tick_idx in 0..ticks {
        let base_tone = if tick_idx % 2 == 0 {
            oklch(0.84, 0.015, 250.0)
        } else {
            oklch(0.78, 0.02, 250.0)
        };
        let tick = el()
            .key(format!("pipe:spine:{}:tick:{}", id.0, tick_idx))
            .w_full()
            .h(tick_h)
            .fill(base_tone);
        tick_stack = tick_stack.child(tick);
    }

    let page_label = if current_bps.0 < 10_000 {
        format!(
            "{}p · blocks {:02}..={:02} · {}%",
            total_pages,
            start_block,
            end_block,
            current_bps.0 / 100
        )
    } else {
        format!(
            "{}p · blocks {:02}..={:02}",
            total_pages, start_block, end_block
        )
    };
    let folded_count = layout.folded_gloss_count(id);
    let hidden_label = if folded_count > 0 {
        if folded_count == 1 {
            "1 gloss hidden".to_string()
        } else {
            format!("{folded_count} glosses hidden")
        }
    } else {
        String::new()
    };
    let folded_anchors = layout.folded_anchor_count(id);
    let anchor_hidden_label = if folded_anchors > 0 {
        if folded_anchors == 1 {
            "1 anchor hidden".to_string()
        } else {
            format!("{folded_anchors} anchors hidden")
        }
    } else {
        String::new()
    };
    let mut spine_label = page_label.clone();
    if !hidden_label.is_empty() {
        spine_label = format!("{spine_label} · {hidden_label}");
    }
    if !anchor_hidden_label.is_empty() {
        spine_label = format!("{spine_label} · {anchor_hidden_label}");
    }

    let mut spine_row = row()
        .key(format!("pipe:spine:{}", id.0))
        .w_full()
        .h(spine_h)
        .clip_soft(0.0)
        .gap(12.0)
        .center_y()
        .fill(oklch(0.91, 0.008, 250.0))
        .border(1.0, oklch(0.76, 0.015, 250.0))
        .role("region")
        .label(&spine_label)
        .child(tick_stack)
        .child(text(page_label).font(type_::LABEL).color(text_color));

    if folded_count > 0 {
        spine_row = spine_row.child(
            el()
                .key(format!("pipe:spine:{}:hidden", id.0))
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(oklch(0.42, 0.12, 35.0))
                .role("status")
                .label(&hidden_label)
                .child(text(hidden_label).font(type_::LABEL).color(Color::WHITE)),
        );
    }
    if folded_anchors > 0 {
        spine_row = spine_row.child(
            el()
                .key(format!("pipe:spine:{}:anchors", id.0))
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(oklch(0.30, 0.12, 250.0))
                .role("status")
                .label(&anchor_hidden_label)
                .child(text(anchor_hidden_label).font(type_::LABEL).color(Color::WHITE)),
        );
    }
    if overflow_pages > 0 {
        let cap_label = format!("+{overflow_pages} overflow");
        spine_row = spine_row.child(
            el()
                .key(format!("pipe:spine:{}:overflow", id.0))
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(oklch(0.42, 0.12, 35.0))
                .child(text(cap_label).font(type_::LABEL).color(Color::WHITE)),
        );
    }
    spine_row
}

fn tier_label(tier: ResolutionTier) -> &'static str {
    match tier {
        ResolutionTier::ExactFastPath => "ExactFastPath",
        ResolutionTier::ExactRelocated => "ExactRelocated",
        ResolutionTier::NormalizedMatch => "NormalizedMatch",
        ResolutionTier::FuzzyContextMatch => "FuzzyContextMatch",
    }
}

fn render_scrollbar(layout: &PipelineLayout, track_h_px: f32) -> El {
    let mut track = col()
        .key("pipe:track")
        .w(TRACK_W)
        .h(track_h_px)
        .radius(4.0)
        .fill(oklch(0.93, 0.005, 255.0))
        .border(1.0, oklch(0.82, 0.01, 255.0));
    let mut cursor_px = 0.0_f32;
    for mark in layout.scrollbar_marks() {
        let y0_px = mark.y0.to_f32_px();
        let spacer = (y0_px - cursor_px).max(0.0);
        if spacer > 0.01 {
            track = track.child(el().w(TRACK_W).h(spacer));
        }
        let fit_px = (track_h_px - cursor_px).max(2.0);
        let h_px = mark.height.to_f32_px().min(fit_px);
        let read_ratio = mark.read_wear_bps.0 as f32 / 10_000.0;
        let edit_ratio = mark.edit_wear_bps.0 as f32 / 10_000.0;
        let mut mark_row = row()
            .key(format!("pipe:mark:{}", mark.block_index))
            .w(TRACK_W)
            .h(h_px);
        if mark.read_wear_bps.0 > 0 {
            let read_w = (5.0 + 21.0 * read_ratio).min(TRACK_W - 7.0);
            mark_row = mark_row.child(
                el()
                    .key(format!("pipe:mark:{}:read", mark.block_index))
                    .w(read_w)
                    .h(h_px)
                    .fill(oklch(0.68, 0.10, 62.0))
                    .opacity(0.35 + 0.5 * read_ratio),
            );
        }
        if mark.edit_wear_bps.0 > 0 {
            let edit_w = 7.0;
            mark_row = mark_row.child(
                el()
                    .key(format!("pipe:mark:{}:edit", mark.block_index))
                    .w(edit_w)
                    .h(h_px)
                    .fill(oklch(0.52, 0.16, 252.0))
                    .opacity(0.45 + 0.5 * edit_ratio),
            );
        }
        track = track.child(mark_row);
        cursor_px = y0_px + h_px;
    }
    col()
        .key("pipe:scrollbar")
        .w(TRACK_W)
        .gap(0.0)
        .child(track)
}

pub fn view(s: &ReaderState, cx: &mut Cx<ReaderState>) -> El {
    let t = tok::theme(false);
    let lab = &s.pipeline_lab;
    let (win_w, win_h) = cx.window_size();
    let wide = win_w >= WIDE_MIN_WIDTH;
    let scroll_h = (win_h - TOOLBAR_H).max(1.0);
    let track_h_px = (scroll_h - TRACK_H_MARGIN).max(120.0);
    let track_height = SubPx::from_px(track_h_px.round() as i32);
    let mut effective_cfg = lab.cfg;
    if !wide {
        effective_cfg.gloss.margin_width = SubPx::from_px(160);
    }
    effective_cfg.scrollbar_track_height = track_height;
    let doc_refs: Vec<&str> = lab.render_texts.iter().map(|s| s.as_str()).collect();
    let layout = if lab.stage2_mode {
        lab.state.layout_with_anchors(
            &lab.blocks,
            &doc_refs,
            &lab.anchors,
            &effective_cfg,
        )
    } else {
        lab.state.layout(&lab.blocks, &effective_cfg)
    };
    let page_pad = if wide { 48.0 } else { 20.0 };

    let mode_btn = |key: &'static str, label: &'static str, active: bool| {
        el()
            .key(key)
            .px(9.0)
            .py(4.0)
            .radius(5.0)
            .fill(if active {
                oklch(0.28, 0.02, 255.0)
            } else {
                oklch(0.90, 0.005, 255.0)
            })
            .role("button")
            .label(label)
            .child(
                text(label)
                    .font(type_::LABEL)
                    .color(if active { Color::WHITE } else { t.text }),
            )
    };

    let mut toolbar = row()
        .key("pipe:toolbar")
        .w_full()
        .h(TOOLBAR_H)
        .px(16.0)
        .gap(6.0)
        .center_y()
        .fill(oklch(0.96, 0.003, 255.0))
        .border(1.0, oklch(0.86, 0.005, 255.0))
        .child(
            mode_btn("pipe:btn:quiet", "1 Quiet", lab.mode_label.starts_with('1'))
                .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_quiet()),
        )
        .child(
            mode_btn(
                "pipe:btn:interline",
                "2 Interline+Fold",
                lab.mode_label.starts_with('2'),
            )
            .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_interline_fold()),
        )
        .child(
            mode_btn(
                "pipe:btn:margin",
                "3 Margin+Fold",
                lab.mode_label.starts_with('3'),
            )
            .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_margin_fold()),
        )
        .child(
            mode_btn(
                "pipe:btn:suppressed",
                "4 Suppressed",
                lab.mode_label.starts_with('4'),
            )
            .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_suppressed()),
        )
        .child(
            mode_btn("pipe:btn:anim", "5 Anim", lab.mode_label.starts_with('5'))
                .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_anim()),
        )
        .child(
            mode_btn("pipe:btn:unified", "6 Unified", lab.mode_label.starts_with('6'))
                .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_unified()),
        )
        .child(
            mode_btn(
                "pipe:btn:wear-fold",
                "7 Wear Fold",
                lab.mode_label.starts_with('7'),
            )
            .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_wear_fold()),
        )
        .child(
            mode_btn(
                "pipe:btn:anchor-drift",
                "8 Anchor Drift",
                lab.mode_label.starts_with('8'),
            )
            .on_press(|st: &mut ReaderState| st.pipeline_lab.apply_anchor_drift()),
        )
        .child(
            el()
                .key("pipe:status")
                .px(4.0)
                .role("status")
                .label(lab.mode_label)
                .child(text(lab.mode_label).font(type_::LABEL).color(t.text)),
        );

    if wide {
        let scope_def_block = resolve_scoped_def(&lab.scoped_defs, SYMBOL_THETA, 7, u32::MAX)
            .and_then(|idx| lab.scoped_defs.get(idx))
            .map(|def| def.def_block)
            .unwrap_or(0);
        let scope_text = format!("ScholarPhi θ@block7 → def block {scope_def_block}");
        toolbar = toolbar.child(
            el()
                .key("pipe:scope-readout")
                .px(4.0)
                .role("status")
                .label(&scope_text)
                .child(
                    text(scope_text)
                        .font(type_::LABEL)
                        .color(oklch(0.42, 0.03, 250.0)),
                ),
        );
    }

    let mut body = col()
        .key("pipeline:document")
        .w(DOC_WIDTH)
        .px(DOC_PAD_X)
        .py(0.0)
        .gap(0.0);
    for seg in layout.fold_layout().segments() {
        match seg.kind {
            SegmentKind::Focus {
                start_block,
                end_block,
            } => {
                for k in start_block..=end_block {
                    body = body.child(render_block(lab, &layout, k, t.text));
                    let mut anchored: Vec<(ScreenY, GlossId, SubPx)> = layout
                        .placements()
                        .iter()
                        .filter_map(|p| match *p {
                            ScreenGlossPlacement::Interline {
                                id,
                                anchor_block,
                                y0,
                                height,
                            } if anchor_block == k => Some((y0, id, height)),
                            _ => None,
                        })
                        .collect();
                    anchored.sort_by_key(|&(y0, _, _)| y0.0.0);
                    for (_y0, id, height) in anchored {
                        if let Some(card) = render_interline_card(lab, id, height, effective_cfg) {
                            body = body.child(card);
                        }
                    }
                }
            }
            SegmentKind::Fold { .. } => {
                body = body.child(render_fold_spine(seg, &layout, t.text));
            }
        }
    }

    let mut content_row = row()
        .key("pipe:content")
        .w_full()
        .pl(page_pad)
        .gap(if wide { GUTTER_GAP } else { 0.0 })
        .child(body);

    if wide {
        let mut gutter = col()
            .key("pipe:gutter")
            .w(GUTTER_W)
            .px(0.0)
            .py(0.0)
            .gap(0.0);
        if lab.stage2_mode && !layout.orphaned_anchors().is_empty() {
            let mut panel = col()
                .key("pipe:orphans")
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(6.0)
                .radius(8.0)
                .fill(oklch(0.975, 0.012, 55.0))
                .border(1.5, oklch(0.70, 0.10, 55.0))
                .role("region")
                .label("Orphaned Excerpts")
                .child(
                    el()
                        .key("pipe:orphans:title")
                        .role("heading")
                        .label("Orphaned Excerpts")
                        .child(
                            text("Orphaned Excerpts")
                                .font(type_::LABEL)
                                .color(oklch(0.38, 0.10, 45.0))
                                .wrap()
                                .w_full(),
                        ),
                );
            for orphan in layout.orphaned_anchors() {
                let quote_label = format!("#{} · {}", orphan.id.0, orphan.quote);
                panel = panel.child(
                    col()
                        .key(format!("pipe:orphan:{}", orphan.id.0))
                        .w_full()
                        .gap(2.0)
                        .px(8.0)
                        .py(6.0)
                        .radius(6.0)
                        .fill(oklch(0.99, 0.006, 70.0))
                        .border(1.0, oklch(0.76, 0.07, 55.0))
                        .role("note")
                        .label(&quote_label)
                        .child(
                            text(&quote_label)
                                .font(type_::BODY)
                                .color(oklch(0.28, 0.03, 45.0))
                                .wrap()
                                .w_full(),
                        ),
                );
            }
            gutter = gutter.child(panel);
        }
        let mut margins: Vec<(ScreenY, GlossId, SubPx)> = layout
            .placements()
            .iter()
            .filter_map(|p| match *p {
                ScreenGlossPlacement::Margin {
                    id, y0, height, ..
                } => Some((y0, id, height)),
                _ => None,
            })
            .collect();
        margins.sort_by_key(|&(y0, _, _)| y0.0.0);
        let mut cursor_px = 0.0f32;
        for (y0, id, height) in margins {
            let h_px = height.to_f32_px();
            if h_px <= 0.25 {
                continue;
            }
            let y0_px = y0.0.to_f32_px();
            let spacer_px = (y0_px - cursor_px).max(0.0);
            if spacer_px > 0.01 {
                gutter = gutter.child(el().w_full().h(spacer_px));
            }
            if let Some(card) = render_margin_card(lab, id, height) {
                gutter = gutter.child(card);
            }
            cursor_px = y0_px + h_px;
        }
        content_row = content_row.child(gutter);
    }

    let scroll_area = col()
        .key("pipe:scroll")
        .w_full()
        .h(scroll_h)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content_row);

    let mut root = el()
        .key("pipe:root")
        .w_full()
        .h_full()
        .instant_changes()
        .motion(Spring::NONE)
        .fill(t.bg)
        .child(col().w_full().h_full().child(toolbar).child(scroll_area));

    if lab.stage2_mode {
        let scrollbar_x = (win_w - TRACK_W - 22.0).max(0.0);
        let scrollbar_y = TOOLBAR_H + 20.0;
        root = root.child(
            render_scrollbar(&layout, track_h_px).pin(
                Some(scrollbar_x),
                Some(scrollbar_y),
                None,
                None,
            ),
        );
    }

    let overlay_x = page_pad + DOC_PAD_X;
    let overlay_w = DOC_WIDTH - 2.0 * DOC_PAD_X;
    for &placement in layout.placements() {
        let ScreenGlossPlacement::DimOverlay {
            id,
            anchor_y0,
            height,
            ..
        } = placement
        else {
            continue;
        };
        let height_px = height.to_f32_px();
        if height_px <= 0.25 {
            continue;
        }
        let Some(entry) = lab.state.gloss_state().entry(id) else {
            continue;
        };
        let show_text = height_px + 0.05 >= entry.content_height.to_f32_px();
        let copy = gloss_copy(id.0);
        let y_px = TOOLBAR_H + anchor_y0.0.to_f32_px();
        let dim = el()
            .key(format!("pipe:overlay-dim:{}", id.0))
            .pin(Some(overlay_x), Some(y_px), None, None)
            .w(overlay_w)
            .h(height_px)
            .radius(6.0)
            .fill(oklch(0.22, 0.02, 255.0))
            .opacity(0.28);
        let mut card = col()
            .key(format!("pipe:overlay:{}", id.0))
            .pin(Some(overlay_x), Some(y_px), None, None)
            .w(overlay_w)
            .h(height_px)
            .px(12.0)
            .py(8.0)
            .gap(2.0)
            .radius(6.0)
            .fill(oklch(0.985, 0.004, 85.0))
            .border(2.0, oklch(0.55, 0.12, 250.0))
            .role("dialog")
            .label(copy.title);
        if show_text {
            card = card
                .child(
                    text(copy.title)
                        .font(type_::LABEL)
                        .color(oklch(0.30, 0.09, 250.0))
                        .wrap()
                        .w_full(),
                )
                .child(
                    text(copy.body)
                        .font(type_::BODY)
                        .color(oklch(0.25, 0.02, 255.0))
                        .wrap()
                        .w_full(),
                );
            if !copy.badge.is_empty() {
                card = card.child(
                    text(copy.badge)
                        .font(type_::LABEL)
                        .color(oklch(0.50, 0.06, 250.0))
                        .wrap()
                        .w_full(),
                );
            }
        }
        root = root.child(dim).child(card);
    }

    if lab.stage2_mode {
        for h in layout.highlights() {
            let tier = tier_label(h.tier);
            let confidence_pct = h.confidence.0 / 100;
            let band_label = format!(
                "anchor #{} · block {} · {} · {}%",
                h.id.0, h.block.0, tier, confidence_pct
            );
            let badge_label = format!("#{} · {} · {}%", h.id.0, tier, confidence_pct);
            let y_px = TOOLBAR_H + h.block_y0.0.to_f32_px();
            let h_px = h.block_height.to_f32_px().max(1.0);
            let band = el()
                .key(format!("pipe:highlight:{}", h.id.0))
                .pin(Some(overlay_x), Some(y_px), None, None)
                .w(overlay_w)
                .h(h_px)
                .radius(4.0)
                .fill(oklch(0.80, 0.16, 88.0))
                .opacity(0.18)
                .border(1.5, oklch(0.62, 0.15, 72.0))
                .role("mark")
                .label(&band_label);
            let (badge_x, badge_w) = if wide {
                (page_pad + DOC_WIDTH + GUTTER_GAP, GUTTER_W)
            } else {
                (overlay_x, 208.0)
            };
            let badge_y = y_px + 4.0;
            let badge = el()
                .key(format!("pipe:highlight:{}:badge", h.id.0))
                .pin(Some(badge_x), Some(badge_y), None, None)
                .w(badge_w)
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(oklch(0.97, 0.04, 88.0))
                .border(1.0, oklch(0.62, 0.15, 72.0))
                .role("status")
                .label(&badge_label)
                .child(
                    text(&badge_label)
                        .font(type_::LABEL)
                        .color(oklch(0.34, 0.10, 68.0))
                        .wrap()
                        .w_full(),
                );
            root = root.child(band).child(badge);
        }
    }

    root
}
