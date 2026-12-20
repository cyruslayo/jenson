use fluid_gloss::{
    BaseBlockSpan, BaseY, BlockId, CiteSignal, CiteTier, GlossConfig, GlossId, GlossOp,
    GlossState, GradientStage, Millis, PlacedGloss, PlacementPreference, ResolvedPlacement,
    ScopedDef, SubPx, UnravelResult, cite_tier, resolve_scoped_def,
};
use rune::tok::{self, type_};
use rune::{Color, Cx, El, Key, KeyEvent, ScrollSpec, Tx, col, el, oklch, row, text};

use super::{ReaderState, SceneId};

pub const GLOSS_FIXTURE_MD: &str = include_str!("../../../../verification/fixtures/gloss_fixture.md");

const TOOLBAR_H: f32 = 44.0;
const DOC_WIDTH: f32 = 720.0;
const DOC_PAD_X: f32 = 28.0;
const GUTTER_W: f32 = 280.0;
const GUTTER_GAP: f32 = 24.0;
const WIDE_MIN_WIDTH: f32 = 1040.0;
const ANIM_MS: u64 = 150;

const SYMBOL_ALPHA: u32 = 1;
const SYMBOL_THETA: u32 = 2;
const SYMBOL_LAMBDA: u32 = 3;

const SYMBOL_GLOSS_HEIGHT_PX: i32 = 100;
const CITATION_GLOSS_HEIGHT_PX: i32 = 72;
const ROOT_CITATION_HEIGHT_PX: i32 = 60;
const FIRST_DEGREE_HEIGHT_PX: i32 = 72;
const SECOND_DEGREE_HEIGHT_PX: i32 = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Valence {
    Supports,
    Contradicts,
}

impl Valence {
    fn label(self) -> &'static str {
        match self {
            Self::Supports => "supports",
            Self::Contradicts => "contradicts",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CitationMeta {
    ref_id: u32,
    title: &'static str,
    excerpt: &'static str,
    valence: Valence,
    signal: CiteSignal,
    badge: &'static str,
}

fn citation_meta(ref_id: u32) -> Option<CitationMeta> {
    let meta = match ref_id {
        1 => CitationMeta {
            ref_id: 1,
            title: "Citation [1] · Aperture Bound (2021)",
            excerpt: "Own paper: establishes the aperture bound and motivates the Section 2 derivations.",
            valence: Valence::Supports,
            signal: CiteSignal::OwnPaper,
            badge: "supports · Primary (OwnPaper)",
        },
        2 => CitationMeta {
            ref_id: 2,
            title: "Citation [2] · Rao & Li (2024)",
            excerpt: "Ablation shows monotone gains fail at low sampling temperature.",
            valence: Valence::Contradicts,
            signal: CiteSignal::Visited,
            badge: "contradicts · Familiar (Visited)",
        },
        3 => CitationMeta {
            ref_id: 3,
            title: "Citation [3] · Display Equation Source",
            excerpt: "Source of λ in the display equation; preview stays paper-quiet.",
            valence: Valence::Supports,
            signal: CiteSignal::Unexplored,
            badge: "supports · Unexplored",
        },
        4 => CitationMeta {
            ref_id: 4,
            title: "Citation [4] · Follow-up Survey (2025)",
            excerpt: "Surveys [2], confirms the contradiction, and extends aperture analysis to multi-head routing.",
            valence: Valence::Contradicts,
            signal: CiteSignal::CitedByUser,
            badge: "contradicts · Primary (CitedByUser)",
        },
        5 => CitationMeta {
            ref_id: 5,
            title: "Citation [5] · Open Preview Note",
            excerpt: "Unexplored citation kept paper-quiet until the reader engages.",
            valence: Valence::Supports,
            signal: CiteSignal::Unexplored,
            badge: "supports · Unexplored",
        },
        6 => CitationMeta {
            ref_id: 6,
            title: "Citation [6] · Single-Head Runs",
            excerpt: "Single-head runs support the original aperture bound.",
            valence: Valence::Supports,
            signal: CiteSignal::Saved,
            badge: "supports · Familiar (Saved)",
        },
        7 => CitationMeta {
            ref_id: 7,
            title: "Citation [7] · Multi-Head Runs",
            excerpt: "Multi-head runs contradict the aperture bound with reencountered counts.",
            valence: Valence::Contradicts,
            signal: CiteSignal::Reencountered { count: 4 },
            badge: "contradicts · Recurring (x4)",
        },
        8 => CitationMeta {
            ref_id: 8,
            title: "Citation [8] · Routing Addendum",
            excerpt: "Confirms multi-head routing contradicts monotone low-temperature gains.",
            valence: Valence::Contradicts,
            signal: CiteSignal::Reencountered { count: 2 },
            badge: "contradicts · Recurring (x2)",
        },
        _ => return None,
    };
    Some(meta)
}

fn tier_label(tier: CiteTier) -> &'static str {
    match tier {
        CiteTier::Primary => "Primary",
        CiteTier::Familiar => "Familiar",
        CiteTier::Recurring => "Recurring",
        CiteTier::Unexplored => "Unexplored",
    }
}

#[derive(Clone, Copy, Debug)]
struct GlossCopy {
    title: &'static str,
    body: &'static str,
    badge: &'static str,
}

fn gloss_copy(id: u32) -> GlossCopy {
    match id {
        10 => GlossCopy {
            title: "θ · Sampling temperature (S1)",
            body: "Scales softmax logits during sampling; higher values flatten the token distribution.",
            badge: "definition · Section 1 scope",
        },
        11 => GlossCopy {
            title: "α · Learning-rate decay (S1)",
            body: "Multiplies each gradient update by a global decay factor across training steps.",
            badge: "definition · Section 1 scope",
        },
        12 => GlossCopy {
            title: "λ · Display weight (S1)",
            body: "Weights each term in the display equation; introduced only in Section 1.",
            badge: "definition · Section 1 scope",
        },
        13 => GlossCopy {
            title: "θ · Aperture threshold (S2)",
            body: "Redefined in Section 2 as the angular threshold that gates sparse routing heads.",
            badge: "redefinition · Section 2 scope",
        },
        14 => GlossCopy {
            title: "α · Per-head sparsity (S2)",
            body: "Redefined in Section 2 as the fraction of heads masked by the aperture bound.",
            badge: "redefinition · Section 2 scope",
        },
        15 => GlossCopy {
            title: "θ · Sampling temperature (S3)",
            body: "Returns to its Section 1 meaning as softmax sampling temperature after the break.",
            badge: "redefinition · Section 3 scope",
        },
        16 => GlossCopy {
            title: "α · Global learning decay (S3)",
            body: "Returns to global learning-rate decay across every experimental protocol run.",
            badge: "redefinition · Section 3 scope",
        },
        20 => GlossCopy {
            title: "Citation [2] · Rao & Li (2024) · Excerpt",
            body: "Ablation shows monotone gains fail at low sampling temperature.",
            badge: "contradicts · Familiar (Visited) · Unraveled",
        },
        21 => GlossCopy {
            title: "1st-degree source · [4] Follow-up survey",
            body: "Surveys [2], confirms the contradiction, and extends aperture analysis to multi-head routing.",
            badge: "contradicts · Primary (CitedByUser)",
        },
        22 => GlossCopy {
            title: "2nd-degree source · [8] Routing addendum",
            body: "Confirms multi-head routing contradicts monotone low-temperature gains.",
            badge: "depth 2 of 2 · depth-3 trigger capped",
        },
        31..=38 => {
            let ref_id = id - 30;
            match citation_meta(ref_id) {
                Some(meta) => GlossCopy {
                    title: meta.title,
                    body: meta.excerpt,
                    badge: meta.badge,
                },
                None => GlossCopy {
                    title: "Citation",
                    body: "Citation context.",
                    badge: "",
                },
            }
        }
        _ => GlossCopy {
            title: "Gloss",
            body: "Contextual gloss.",
            badge: "",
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
    citation_ref: Option<u32>,
    content_height_px: i32,
}

fn symbol_cue(
    key: &'static str,
    block_index: usize,
    glyph: &'static str,
    caption: &'static str,
    gloss_id: u32,
) -> CueSpec {
    CueSpec {
        key,
        block_index,
        glyph,
        caption,
        gloss_id,
        citation_ref: None,
        content_height_px: SYMBOL_GLOSS_HEIGHT_PX,
    }
}

fn citation_cue(key: &'static str, block_index: usize, ref_id: u32) -> CueSpec {
    CueSpec {
        key,
        block_index,
        glyph: "",
        caption: "",
        gloss_id: 30 + ref_id,
        citation_ref: Some(ref_id),
        content_height_px: CITATION_GLOSS_HEIGHT_PX,
    }
}

fn default_cues() -> Vec<CueSpec> {
    vec![
        citation_cue("gloss:cue:abstract_cite_1", 1, 1),
        citation_cue("gloss:cue:abstract_cite_2", 1, 2),
        symbol_cue("gloss:cue:theta_sec1", 3, "θ", "temp · S1", 10),
        symbol_cue("gloss:cue:alpha_sec1", 3, "α", "decay · S1", 11),
        symbol_cue("gloss:cue:lambda_sec1", 4, "λ", "weight · S1", 12),
        symbol_cue("gloss:cue:theta_sec2", 7, "θ", "aperture · S2", 13),
        symbol_cue("gloss:cue:alpha_sec2", 7, "α", "sparsity · S2", 14),
        citation_cue("gloss:cue:cite_1_b8", 8, 1),
        citation_cue("gloss:cue:cite_2_b8", 8, 2),
        citation_cue("gloss:cue:cite_4_b9", 9, 4),
        symbol_cue("gloss:cue:theta_sec3", 11, "θ", "temp · S3", 15),
        symbol_cue("gloss:cue:alpha_sec3", 11, "α", "decay · S3", 16),
        citation_cue("gloss:cue:cite_2_b12", 12, 2),
        citation_cue("gloss:cue:cite_5_b12", 12, 5),
        citation_cue("gloss:cue:cite_6_b13", 13, 6),
        citation_cue("gloss:cue:cite_7_b13", 13, 7),
    ]
}

fn block_height_px(block: &BlockText, cue_count: usize) -> i32 {
    if block.is_heading {
        if block.text.chars().count() > 55 {
            42
        } else {
            32
        }
    } else {
        let chars = block.text.chars().count() as i32;
        let lines = ((chars + 75) / 76).max(1);
        let cue_h = if cue_count > 0 { 28 } else { 0 };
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
    push(&mut defs, SYMBOL_THETA, 3, 'θ', Some(6));
    push(&mut defs, SYMBOL_ALPHA, 3, 'α', Some(6));
    push(&mut defs, SYMBOL_LAMBDA, 4, 'λ', Some(5));
    push(&mut defs, SYMBOL_THETA, 7, 'θ', Some(10));
    push(&mut defs, SYMBOL_ALPHA, 7, 'α', Some(10));
    push(&mut defs, SYMBOL_THETA, 11, 'θ', None);
    push(&mut defs, SYMBOL_ALPHA, 11, 'α', None);
    defs
}

#[derive(Clone, Debug)]
pub struct GlossLabState {
    gloss_state: GlossState,
    cfg: GlossConfig,
    blocks: Vec<BaseBlockSpan>,
    texts: Vec<BlockText>,
    cues: Vec<CueSpec>,
    scoped_defs: Vec<ScopedDef>,
    mode_label: &'static str,
    last_t_sec: Option<f64>,
    depth_cap_notice: bool,
}

impl Default for GlossLabState {
    fn default() -> Self {
        let mut texts = Vec::new();
        for raw in GLOSS_FIXTURE_MD.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let is_heading = trimmed.starts_with('#');
            let content = trimmed.trim_start_matches('#').trim();
            texts.push(BlockText {
                text: content,
                is_heading,
            });
        }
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
        let cfg = GlossConfig {
            margin_width: SubPx::from_px(280),
            min_margin_width: SubPx::from_px(200),
            margin_gap: SubPx::from_px(12),
            interline_pad: SubPx::from_px(8),
            max_margin_drift: SubPx::from_px(120),
            anim_duration: Millis(ANIM_MS),
        };
        Self {
            gloss_state: GlossState::new(),
            cfg,
            blocks,
            texts,
            cues,
            scoped_defs,
            mode_label: "1 Quiet",
            last_t_sec: None,
            depth_cap_notice: false,
        }
    }
}

impl GlossLabState {
    fn reset_quiet(&mut self, mode_label: &'static str) {
        let instant = GlossConfig {
            anim_duration: Millis(0),
            ..self.cfg
        };
        let _ = self
            .gloss_state
            .commit(&self.blocks, &instant, GlossOp::CloseAll, None);
        self.mode_label = mode_label;
        self.depth_cap_notice = false;
        self.last_t_sec = None;
    }

    fn open_gloss(
        &mut self,
        id: GlossId,
        anchor_block: usize,
        parent: Option<GlossId>,
        stage: GradientStage,
        content_height_px: i32,
        preference: PlacementPreference,
    ) -> UnravelResult {
        let op = GlossOp::Open {
            id,
            anchor_block,
            parent,
            stage,
            content_height: SubPx::from_px(content_height_px),
            preference,
        };
        self.gloss_state
            .commit(&self.blocks, &self.cfg, op, None)
            .result
    }

    fn step_gradient(&mut self, id: GlossId, new_content_height_px: i32) {
        let op = GlossOp::StepGradient {
            id,
            new_content_height: SubPx::from_px(new_content_height_px),
        };
        let _ = self
            .gloss_state
            .commit(&self.blocks, &self.cfg, op, None);
    }

    pub fn apply_quiet(&mut self) {
        self.reset_quiet("1 Quiet");
    }

    pub fn apply_margin_scenario(&mut self) {
        self.reset_quiet("2 Margin (2 adjacent definitions)");
        let _ = self.open_gloss(
            GlossId(10),
            3,
            None,
            GradientStage::Excerpt,
            SYMBOL_GLOSS_HEIGHT_PX,
            PlacementPreference::Auto,
        );
        let _ = self.open_gloss(
            GlossId(11),
            3,
            None,
            GradientStage::Excerpt,
            SYMBOL_GLOSS_HEIGHT_PX,
            PlacementPreference::Auto,
        );
    }

    pub fn apply_interline_scenario(&mut self) {
        self.reset_quiet("3 Interline (ForceInterline)");
        let _ = self.open_gloss(
            GlossId(10),
            3,
            None,
            GradientStage::Excerpt,
            SYMBOL_GLOSS_HEIGHT_PX,
            PlacementPreference::ForceInterline,
        );
    }

    pub fn apply_unravel_scenario(&mut self) {
        self.reset_quiet("4 Unravel (2nd-degree cap)");
        let root = GlossId(20);
        let child = GlossId(21);
        let grandchild = GlossId(22);
        let _ = self.open_gloss(
            root,
            1,
            None,
            GradientStage::Excerpt,
            ROOT_CITATION_HEIGHT_PX,
            PlacementPreference::ForceInterline,
        );
        self.step_gradient(root, ROOT_CITATION_HEIGHT_PX);
        let _ = self.open_gloss(
            child,
            1,
            Some(root),
            GradientStage::Excerpt,
            FIRST_DEGREE_HEIGHT_PX,
            PlacementPreference::Auto,
        );
        self.step_gradient(child, FIRST_DEGREE_HEIGHT_PX);
        let _ = self.open_gloss(
            grandchild,
            1,
            Some(child),
            GradientStage::Unraveled,
            SECOND_DEGREE_HEIGHT_PX,
            PlacementPreference::Auto,
        );
        let attempt = self.open_gloss(
            GlossId(23),
            1,
            Some(grandchild),
            GradientStage::Preview,
            48,
            PlacementPreference::Auto,
        );
        self.depth_cap_notice = attempt == UnravelResult::DepthLimitReached;
    }

    pub fn apply_anim_scenario(&mut self) {
        self.reset_quiet("5 Anim Open (Interline)");
        let _ = self.open_gloss(
            GlossId(10),
            3,
            None,
            GradientStage::Excerpt,
            SYMBOL_GLOSS_HEIGHT_PX,
            PlacementPreference::ForceInterline,
        );
    }

    fn on_cue_press(&mut self, cue_index: usize) {
        let Some(cue) = self.cues.get(cue_index).copied() else {
            return;
        };
        let id = GlossId(cue.gloss_id);
        let is_open = self
            .gloss_state
            .entry(id)
            .is_some_and(|entry| !entry.is_closing());
        if is_open {
            let cfg = self.cfg;
            let _ = self
                .gloss_state
                .commit(&self.blocks, &cfg, GlossOp::Close(id), None);
            self.mode_label = "Interactive: cue pinned";
            self.depth_cap_notice = false;
        } else {
            let preference = if cue.citation_ref.is_some() {
                PlacementPreference::ForceInterline
            } else {
                PlacementPreference::Auto
            };
            let _ = self.open_gloss(
                id,
                cue.block_index,
                None,
                GradientStage::Excerpt,
                cue.content_height_px,
                preference,
            );
            self.mode_label = "Interactive: cue opened";
            self.depth_cap_notice = false;
        }
        self.last_t_sec = None;
    }
}

pub fn enter(s: &mut ReaderState) {
    s.scene = SceneId::Gloss;
    s.gloss_lab = GlossLabState::default();
}

pub fn poll(s: &mut ReaderState, t_sec: f64, _tx: &mut Tx) -> bool {
    let lab = &mut s.gloss_lab;
    let prev = lab.last_t_sec.replace(t_sec);
    let dt_ms = match prev {
        Some(p) if t_sec > p => (((t_sec - p) * 1000.0).round().max(0.0) as u64).max(1),
        _ => 0,
    };
    // `poll` returns true when state changed: include the completion frame so the
    // settled 10,000 bps layout is committed before polling goes idle.
    let was_animating = lab
        .gloss_state
        .entries()
        .iter()
        .any(|entry| entry.is_animating());
    let animating = lab.gloss_state.step(Millis(dt_ms));
    was_animating || animating
}

pub fn on_key(s: &mut ReaderState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    match &ev.key {
        Key::Text(k) if k == "1" => {
            s.gloss_lab.apply_quiet();
            true
        }
        Key::Text(k) if k == "2" => {
            s.gloss_lab.apply_margin_scenario();
            true
        }
        Key::Text(k) if k == "3" => {
            s.gloss_lab.apply_interline_scenario();
            true
        }
        Key::Text(k) if k == "4" => {
            s.gloss_lab.apply_unravel_scenario();
            true
        }
        Key::Text(k) if k == "5" => {
            s.gloss_lab.apply_anim_scenario();
            true
        }
        _ => false,
    }
}

fn cite_colors(tier: CiteTier) -> (Color, Color, Color) {
    match tier {
        CiteTier::Primary => (
            oklch(0.90, 0.07, 255.0),
            oklch(0.64, 0.13, 255.0),
            oklch(0.24, 0.08, 255.0),
        ),
        CiteTier::Familiar => (
            oklch(0.92, 0.05, 165.0),
            oklch(0.66, 0.09, 165.0),
            oklch(0.25, 0.05, 165.0),
        ),
        CiteTier::Recurring => (
            oklch(0.91, 0.008, 250.0),
            oklch(0.75, 0.012, 250.0),
            oklch(0.36, 0.015, 250.0),
        ),
        CiteTier::Unexplored => (
            oklch(0.982, 0.002, 255.0),
            oklch(0.88, 0.004, 255.0),
            oklch(0.50, 0.008, 255.0),
        ),
    }
}

fn cue_style(cue: &CueSpec) -> (String, Color, Color, Color) {
    if let Some(ref_id) = cue.citation_ref {
        if let Some(meta) = citation_meta(ref_id) {
            let tier = cite_tier(meta.signal);
            let (fill, border, color) = cite_colors(tier);
            let label = format!(
                "[{}] {} · {}",
                meta.ref_id,
                meta.valence.label(),
                tier_label(tier)
            );
            return (label, fill, border, color);
        }
    }
    (
        format!("{} · {}", cue.glyph, cue.caption),
        oklch(0.94, 0.025, 250.0),
        oklch(0.78, 0.045, 250.0),
        oklch(0.28, 0.05, 250.0),
    )
}

fn depth_colors(depth: u8) -> (Color, Color, Color) {
    match depth {
        0 => (
            oklch(0.985, 0.004, 85.0),
            oklch(0.68, 0.08, 250.0),
            oklch(0.32, 0.10, 250.0),
        ),
        1 => (
            oklch(0.975, 0.012, 160.0),
            oklch(0.66, 0.07, 165.0),
            oklch(0.28, 0.07, 165.0),
        ),
        _ => (
            oklch(0.975, 0.012, 40.0),
            oklch(0.68, 0.08, 40.0),
            oklch(0.34, 0.08, 35.0),
        ),
    }
}

fn render_block(lab: &GlossLabState, block_index: usize, text_color: Color) -> El {
    let Some(block) = lab.texts.get(block_index) else {
        return el();
    };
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

    let mut inner = col()
        .w_full()
        .gap(4.0)
        .child(text(block.text).font(style).color(text_color).wrap().w_full());

    let mut cue_row = row()
        .key(format!("gloss:cues:{block_index}"))
        .w_full()
        .gap(6.0);
    let mut has_cues = false;
    for (cue_idx, cue) in lab.cues.iter().enumerate() {
        if cue.block_index != block_index {
            continue;
        }
        has_cues = true;
        let (label, fill, border, color) = cue_style(cue);
        let chip = el()
            .key(cue.key.to_string())
            .px(8.0)
            .py(2.0)
            .radius(4.0)
            .fill(fill)
            .border(1.0, border)
            .role("button")
            .label(&label)
            .on_press(move |st: &mut ReaderState| st.gloss_lab.on_cue_press(cue_idx))
            .child(text(label).font(type_::LABEL).color(color));
        cue_row = cue_row.child(chip);
    }
    if has_cues {
        inner = inner.child(cue_row);
    }

    el()
        .key(format!("gloss:block:{block_index}"))
        .w_full()
        .h(h_px)
        .py(4.0)
        .role(role)
        .label(block.text)
        .child(inner)
}

fn render_interline_card(lab: &GlossLabState, placed: PlacedGloss, cfg: GlossConfig) -> Option<El> {
    let ResolvedPlacement::Interline { height, .. } = placed.placement else {
        return None;
    };
    let height_px = height.to_f32_px();
    if height_px <= 0.25 {
        return None;
    }
    let entry = lab.gloss_state.entry(placed.id)?;
    let full_px = entry.content_height.to_f32_px() + cfg.interline_pad.to_f32_px();
    let show_text = height_px + 0.05 >= full_px;
    let copy = gloss_copy(placed.id.0);
    let (fill, border, accent) = depth_colors(placed.depth);
    let indent = 14.0 + (placed.depth as f32) * 22.0;

    let mut card = col()
        .key(format!("gloss:interline:{}", placed.id.0))
        .w_full()
        .h(height_px)
        .pl(indent)
        .pr(14.0)
        .py(4.0)
        .gap(2.0)
        .radius(6.0)
        .fill(fill)
        .border(1.5, border)
        .role("note")
        .label(copy.title);
    if show_text {
        card = card
            .child(
                text(copy.title)
                    .font(type_::LABEL)
                    .color(accent)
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
                    .color(border)
                    .wrap()
                    .w_full(),
            );
        }
        if placed.depth >= 2 && lab.depth_cap_notice {
            card = card.child(
                el()
                    .key(format!("gloss:depth-note:{}", placed.id.0))
                    .opacity(0.62)
                    .child(
                        text("depth-3 trigger disabled by MAX_UNRAVEL_DEPTH = 2")
                            .font(type_::LABEL)
                            .color(accent)
                            .wrap()
                            .w_full(),
                    ),
            );
        }
    }
    Some(card)
}

fn render_margin_card(lab: &GlossLabState, placed: PlacedGloss) -> Option<El> {
    let ResolvedPlacement::Margin { height, .. } = placed.placement else {
        return None;
    };
    let height_px = height.to_f32_px();
    if height_px <= 0.25 {
        return None;
    }
    let entry = lab.gloss_state.entry(placed.id)?;
    let full_px = entry.content_height.to_f32_px();
    let show_text = height_px + 0.05 >= full_px;
    let copy = gloss_copy(placed.id.0);
    let mut card = col()
        .key(format!("gloss:margin:{}", placed.id.0))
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

pub fn view(s: &ReaderState, cx: &mut Cx<ReaderState>) -> El {
    let t = tok::theme(false);
    let lab = &s.gloss_lab;
    let (win_w, win_h) = cx.window_size();
    let wide = win_w >= WIDE_MIN_WIDTH;
    let mut effective_cfg = lab.cfg;
    if !wide {
        effective_cfg.margin_width = SubPx::from_px(160);
    }
    let layout = lab.gloss_state.layout(&lab.blocks, &effective_cfg);
    let page_pad = if wide { 48.0 } else { 20.0 };
    let scroll_h = (win_h - TOOLBAR_H).max(1.0);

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
        .key("gloss:toolbar")
        .w_full()
        .h(TOOLBAR_H)
        .px(16.0)
        .gap(6.0)
        .center_y()
        .fill(oklch(0.96, 0.003, 255.0))
        .border(1.0, oklch(0.86, 0.005, 255.0))
        .child(
            mode_btn(
                "gloss:btn:quiet",
                "1 Quiet",
                lab.mode_label.starts_with('1'),
            )
            .on_press(|st: &mut ReaderState| st.gloss_lab.apply_quiet()),
        )
        .child(
            mode_btn(
                "gloss:btn:margin",
                "2 Margin",
                lab.mode_label.starts_with('2'),
            )
            .on_press(|st: &mut ReaderState| st.gloss_lab.apply_margin_scenario()),
        )
        .child(
            mode_btn(
                "gloss:btn:interline",
                "3 Interline",
                lab.mode_label.starts_with('3'),
            )
            .on_press(|st: &mut ReaderState| st.gloss_lab.apply_interline_scenario()),
        )
        .child(
            mode_btn(
                "gloss:btn:unravel",
                "4 Unravel",
                lab.mode_label.starts_with('4'),
            )
            .on_press(|st: &mut ReaderState| st.gloss_lab.apply_unravel_scenario()),
        )
        .child(
            mode_btn(
                "gloss:btn:anim",
                "5 Anim",
                lab.mode_label.starts_with('5'),
            )
            .on_press(|st: &mut ReaderState| st.gloss_lab.apply_anim_scenario()),
        )
        .child(
            el()
                .key("gloss:status")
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
                .key("gloss:scope-readout")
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

    if lab.depth_cap_notice {
        let cap_label = "depth-3 capped (disabled)";
        toolbar = toolbar.child(
            el()
                .key("gloss:depth-cap")
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(oklch(0.89, 0.008, 30.0))
                .opacity(0.62)
                .role("button")
                .label(cap_label)
                .disabled(true)
                .child(text(cap_label).font(type_::LABEL).color(oklch(0.38, 0.03, 30.0))),
        );
    }

    let mut body = col()
        .key("gloss:document")
        .w(DOC_WIDTH)
        .px(DOC_PAD_X)
        .py(0.0)
        .gap(0.0);
    for k in 0..lab.texts.len() {
        body = body.child(render_block(lab, k, t.text));
        let mut interlines: Vec<PlacedGloss> = layout
            .placed()
            .iter()
            .filter(|p| {
                p.anchor_block == k && matches!(p.placement, ResolvedPlacement::Interline { .. })
            })
            .copied()
            .collect();
        interlines.sort_by_key(|p| match p.placement {
            ResolvedPlacement::Interline { y0, .. } => y0.0,
            _ => SubPx(0),
        });
        for placed in interlines {
            if let Some(card) = render_interline_card(lab, placed, effective_cfg) {
                body = body.child(card);
            }
        }
    }

    let mut content_row = row()
        .key("gloss:content")
        .w_full()
        .pl(page_pad)
        .gap(if wide { GUTTER_GAP } else { 0.0 })
        .child(body);

    if wide {
        let mut gutter = col()
            .key("gloss:gutter")
            .w(GUTTER_W)
            .px(0.0)
            .py(0.0)
            .gap(0.0);
        let mut margins: Vec<PlacedGloss> = layout
            .placed()
            .iter()
            .filter(|p| matches!(p.placement, ResolvedPlacement::Margin { .. }))
            .copied()
            .collect();
        margins.sort_by_key(|p| match p.placement {
            ResolvedPlacement::Margin { y0, .. } => y0.0,
            _ => SubPx(0),
        });
        let mut cursor_px = 0.0f32;
        for placed in margins {
            let ResolvedPlacement::Margin { y0, height } = placed.placement else {
                continue;
            };
            let h_px = height.to_f32_px();
            if h_px <= 0.25 {
                continue;
            }
            let y0_px = y0.0.to_f32_px();
            let spacer_px = (y0_px - cursor_px).max(0.0);
            if spacer_px > 0.01 {
                gutter = gutter.child(el().w_full().h(spacer_px));
            }
            if let Some(card) = render_margin_card(lab, placed) {
                gutter = gutter.child(card);
            }
            cursor_px = y0_px + h_px;
        }
        content_row = content_row.child(gutter);
    }

    let scroll_area = col()
        .key("gloss:scroll")
        .w_full()
        .h(scroll_h)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content_row);

    let mut root = el()
        .key("gloss:root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(col().w_full().h_full().child(toolbar).child(scroll_area));

    let overlay_x = page_pad + DOC_PAD_X;
    let overlay_w = DOC_WIDTH - 2.0 * DOC_PAD_X;
    for placed in layout.placed() {
        let ResolvedPlacement::DimOverlay {
            anchor_y0,
            height,
        } = placed.placement
        else {
            continue;
        };
        let height_px = height.to_f32_px();
        if height_px <= 0.25 {
            continue;
        }
        let Some(entry) = lab.gloss_state.entry(placed.id) else {
            continue;
        };
        let show_text = height_px + 0.05 >= entry.content_height.to_f32_px();
        let copy = gloss_copy(placed.id.0);
        let y_px = TOOLBAR_H + anchor_y0.0.to_f32_px();
        let dim = el()
            .key(format!("gloss:overlay-dim:{}", placed.id.0))
            .pin(Some(overlay_x), Some(y_px), None, None)
            .w(overlay_w)
            .h(height_px)
            .radius(6.0)
            .fill(oklch(0.22, 0.02, 255.0))
            .opacity(0.28);
        let mut card = col()
            .key(format!("gloss:overlay:{}", placed.id.0))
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

    root
}
