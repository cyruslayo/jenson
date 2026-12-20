use doc_fold::{
    BlockId, BlockSpan, Bps, ExpandedY, FlipPreview, FoldConfig, FoldDirection, FoldId, FoldOp,
    FoldSegment, FoldState, Millis, ScreenY, SegmentKind, SubPx,
};
use rune::tok::{self, type_};
use rune::{Color, Cx, El, Key, KeyEvent, ScrollSpec, Tx, col, el, oklch, row, text};

use super::{ReaderState, SceneId};

pub const FOLD_FIXTURE_MD: &str = include_str!("../../../../verification/fixtures/fold_fixture.md");

const HEADING_H_PX: i32 = 32;
const PARA_H_PX: i32 = 72;
const DOC_WIDTH: f32 = 720.0;
const TOOLBAR_H: f32 = 36.0;
const PAGE_PAD_X: f32 = 40.0;
const PAGE_PAD_TOP: f32 = 16.0;

#[derive(Clone, Debug)]
pub struct FoldLabState {
    pub fold_state: FoldState,
    pub cfg: FoldConfig,
    pub blocks: Vec<BlockSpan>,
    pub texts: Vec<(&'static str, bool)>,
    pub scroll_offset_y: SubPx,
    pub anchor_block: Option<BlockId>,
    pub last_t_sec: Option<f64>,
    pub flip_preview: Option<FlipPreview>,
    pub hovered_spine: Option<(FoldId, u32)>,
    pub mode_label: &'static str,
}

impl Default for FoldLabState {
    fn default() -> Self {
        let mut blocks = Vec::new();
        let mut texts = Vec::new();
        let mut cursor_y = SubPx(0);
        for raw in FOLD_FIXTURE_MD.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let is_heading = trimmed.starts_with('#');
            let content = trimmed.trim_start_matches('#').trim();
            let h_px = if is_heading { HEADING_H_PX } else { PARA_H_PX };
            let h = SubPx::from_px(h_px);
            let idx = blocks.len();
            blocks.push(BlockSpan::new(BlockId(idx as u32), ExpandedY(cursor_y), h));
            texts.push((content, is_heading));
            cursor_y = cursor_y.saturating_add(h);
        }
        Self {
            fold_state: FoldState::new(),
            cfg: FoldConfig::default(),
            blocks,
            texts,
            scroll_offset_y: SubPx(0),
            anchor_block: None,
            last_t_sec: None,
            flip_preview: None,
            hovered_spine: None,
            mode_label: "1 Open",
        }
    }
}

impl FoldLabState {
    pub fn apply_open_all(&mut self) {
        let instant_cfg = FoldConfig {
            anim_duration: Millis(0),
            ..self.cfg
        };
        let _ = self
            .fold_state
            .commit(&self.blocks, &instant_cfg, FoldOp::UnfoldAllAndFocus(0), None);
        self.scroll_offset_y = SubPx(0);
        self.anchor_block = None;
        self.flip_preview = None;
        self.hovered_spine = None;
        self.mode_label = "1 Open";
    }

    pub fn apply_single_deep_fold(&mut self) {
        self.apply_open_all();
        let instant_cfg = FoldConfig {
            anim_duration: Millis(0),
            ..self.cfg
        };
        let anchor = self.blocks.get(3).map(|b| b.id);
        let res = self.fold_state.commit(
            &self.blocks,
            &instant_cfg,
            FoldOp::CollapseRange {
                start: 4,
                end: 32,
                target_bps: Bps(10_000),
            },
            anchor,
        );
        self.scroll_offset_y = SubPx(self.scroll_offset_y.0.saturating_add(res.scroll_delta.0));
        self.anchor_block = anchor;
        self.mode_label = "2 Deep Fold (4..=32)";
    }

    pub fn apply_multi_focus(&mut self) {
        self.apply_open_all();
        let instant_cfg = FoldConfig {
            anim_duration: Millis(0),
            ..self.cfg
        };
        let anchor = self.blocks.get(2).map(|b| b.id);
        let res = self.fold_state.commit(
            &self.blocks,
            &instant_cfg,
            FoldOp::AggregateTargets {
                targets: vec![2, 18, 36],
                context_margin: 1,
                direction: FoldDirection::All,
                intensity_bps: Bps(10_000),
            },
            anchor,
        );
        self.scroll_offset_y = SubPx(self.scroll_offset_y.0.saturating_add(res.scroll_delta.0));
        self.anchor_block = anchor;
        self.mode_label = "3 Multi-Focus [2, 18, 36]";
    }

    pub fn apply_animated_collapse(&mut self) {
        self.apply_open_all();
        self.cfg.anim_duration = Millis(220);
        let anchor = self.blocks.get(3).map(|b| b.id);
        let res = self.fold_state.commit(
            &self.blocks,
            &self.cfg,
            FoldOp::CollapseRange {
                start: 4,
                end: 32,
                target_bps: Bps(10_000),
            },
            anchor,
        );
        self.scroll_offset_y = SubPx(self.scroll_offset_y.0.saturating_add(res.scroll_delta.0));
        self.anchor_block = anchor;
        self.last_t_sec = None;
        self.mode_label = "4 Anim Collapse (4..=32)";
    }

    pub fn update_hover(&mut self, fold_id: FoldId, tick_idx: u32, over: bool) {
        if !over {
            if self.hovered_spine == Some((fold_id, tick_idx)) {
                self.hovered_spine = None;
                self.flip_preview = None;
            }
            return;
        }
        let layout = self.fold_state.layout(&self.blocks, &self.cfg);
        let Some(seg) = layout
            .segments()
            .iter()
            .find(|s| matches!(s.kind, SegmentKind::Fold { id, .. } if id == fold_id))
        else {
            return;
        };
        let SegmentKind::Fold { visible_pages, .. } = seg.kind else {
            return;
        };
        let denom = visible_pages.max(1) as i64;
        let offset = ((tick_idx as i64) * seg.screen_h.0 + seg.screen_h.0 / 2) / denom;
        let clamped_off = offset.clamp(0, seg.screen_h.0.saturating_sub(1));
        let query_y = ScreenY(SubPx(seg.screen_y0.0.0.saturating_add(clamped_off)));
        self.hovered_spine = Some((fold_id, tick_idx));
        self.flip_preview = layout.hover_flip(&self.blocks, query_y);
    }
}

pub fn enter(s: &mut ReaderState) {
    s.scene = SceneId::Fold;
    s.fold_lab = FoldLabState::default();
}

pub fn poll(s: &mut ReaderState, t_sec: f64, _tx: &mut Tx) -> bool {
    let lab = &mut s.fold_lab;
    let prev = lab.last_t_sec.replace(t_sec);
    let dt_ms = match prev {
        Some(p) if t_sec > p => ((t_sec - p) * 1000.0).round().max(1.0) as u64,
        _ => 16,
    };
    let anchor_before = lab.anchor_block.and_then(|id| {
        lab.fold_state
            .layout(&lab.blocks, &lab.cfg)
            .block_screen_y(&lab.blocks, id)
    });
    let animating = lab.fold_state.step(Millis(dt_ms));
    if let (Some(id), Some(before)) = (lab.anchor_block, anchor_before)
        && let Some(after) = lab
            .fold_state
            .layout(&lab.blocks, &lab.cfg)
            .block_screen_y(&lab.blocks, id)
    {
        let delta = after.0.0.saturating_sub(before.0.0);
        lab.scroll_offset_y = SubPx(lab.scroll_offset_y.0.saturating_add(delta));
    }
    animating
}

pub fn on_key(s: &mut ReaderState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    match &ev.key {
        Key::Text(k) if k == "1" => {
            s.fold_lab.apply_open_all();
            true
        }
        Key::Text(k) if k == "2" => {
            s.fold_lab.apply_single_deep_fold();
            true
        }
        Key::Text(k) if k == "3" => {
            s.fold_lab.apply_multi_focus();
            true
        }
        Key::Text(k) if k == "4" => {
            s.fold_lab.apply_animated_collapse();
            true
        }
        _ => false,
    }
}

pub fn view(s: &ReaderState, _: &mut Cx<ReaderState>) -> El {
    let t = tok::theme(false);
    let lab = &s.fold_lab;
    let layout = lab.fold_state.layout(&lab.blocks, &lab.cfg);

    let mode_btn = |key: &'static str, label: &'static str, active: bool| {
        el().key(key)
            .px(10.0)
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

    let toolbar = row()
        .key("fold:toolbar")
        .w_full()
        .h(TOOLBAR_H)
        .px(PAGE_PAD_X)
        .gap(8.0)
        .center_y()
        .fill(oklch(0.96, 0.003, 255.0))
        .border(1.0, oklch(0.86, 0.005, 255.0))
        .child(
            mode_btn("fold:btn:open", "1 Open", lab.mode_label.starts_with('1'))
                .on_press(|st: &mut ReaderState| st.fold_lab.apply_open_all()),
        )
        .child(
            mode_btn(
                "fold:btn:single",
                "2 Deep Fold",
                lab.mode_label.starts_with('2'),
            )
            .on_press(|st: &mut ReaderState| st.fold_lab.apply_single_deep_fold()),
        )
        .child(
            mode_btn(
                "fold:btn:multi",
                "3 Multi-Focus",
                lab.mode_label.starts_with('3'),
            )
            .on_press(|st: &mut ReaderState| st.fold_lab.apply_multi_focus()),
        )
        .child(
            mode_btn(
                "fold:btn:anim",
                "4 Animate",
                lab.mode_label.starts_with('4'),
            )
            .on_press(|st: &mut ReaderState| st.fold_lab.apply_animated_collapse()),
        );

    let mut doc_col = col()
        .key("fold:document")
        .w(DOC_WIDTH)
        .px(PAGE_PAD_X)
        .py(PAGE_PAD_TOP)
        .gap(0.0);

    for seg in layout.segments() {
        doc_col = match seg.kind {
            SegmentKind::Focus {
                start_block,
                end_block,
            } => append_focus_band(doc_col, lab, start_block, end_block, t.text),
            SegmentKind::Fold { .. } => doc_col.child(render_fold_spine(seg, lab, t.text)),
        };
    }

    let scroll_area = col()
        .key("fold:scroll")
        .w_full()
        .h(800.0 - TOOLBAR_H)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(doc_col);

    let mut root = el()
        .key("fold:root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(col().w_full().h_full().child(toolbar).child(scroll_area));

    if let Some(fp) = lab.flip_preview {
        let preview_idx = fp.preview_blocks.0.min(lab.texts.len().saturating_sub(1));
        let snippet = lab
            .texts
            .get(preview_idx)
            .map(|(txt, _)| *txt)
            .unwrap_or("");
        let title = format!(
            "Page {} / {} · Blocks {:02}..={:02}",
            fp.page_index + 1,
            fp.total_pages,
            fp.preview_blocks.0,
            fp.preview_blocks.1
        );
        let card = col()
            .key("fold:flip-preview")
            .pin(Some(790.0), Some(64.0), None, None)
            .w(440.0)
            .padding(16.0)
            .gap(8.0)
            .radius(8.0)
            .fill(oklch(0.985, 0.004, 85.0))
            .border(1.0, oklch(0.72, 0.03, 250.0))
            .role("dialog")
            .label(&title)
            .child(
                text(title)
                    .font(type_::TITLE)
                    .color(oklch(0.28, 0.06, 250.0))
                    .wrap()
                    .w_full(),
            )
            .child(text(snippet).font(type_::BODY).color(t.text).wrap().w_full());
        root = root.child(card);
    }

    root
}

fn append_focus_band(
    mut doc_col: El,
    lab: &FoldLabState,
    start_block: usize,
    end_block: usize,
    text_color: Color,
) -> El {
    for idx in start_block..=end_block {
        let Some(&(content, is_heading)) = lab.texts.get(idx) else {
            continue;
        };
        let h_px = if is_heading {
            HEADING_H_PX as f32
        } else {
            PARA_H_PX as f32
        };
        let style = if is_heading {
            type_::TITLE
        } else {
            type_::BODY
        };
        let role = if is_heading { "heading" } else { "paragraph" };
        let key = format!("fold:block:{idx}");
        let node = el()
            .key(key)
            .w_full()
            .h(h_px)
            .py(4.0)
            .role(role)
            .label(content)
            .child(text(content).font(style).color(text_color).wrap().w_full());
        doc_col = doc_col.child(node);
    }
    doc_col
}

fn render_fold_spine(seg: &FoldSegment, lab: &FoldLabState, text_color: Color) -> El {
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
        let is_active = lab.hovered_spine == Some((id, tick_idx));
        let base_tone = if tick_idx % 2 == 0 {
            oklch(0.84, 0.015, 250.0)
        } else {
            oklch(0.78, 0.02, 250.0)
        };
        let key = if is_active {
            format!("fold:spine:{}:active-tick", id.0)
        } else {
            format!("fold:spine:{}:tick:{}", id.0, tick_idx)
        };
        let tick = el()
            .key(key)
            .w_full()
            .h(tick_h)
            .fill(if is_active {
                oklch(0.56, 0.16, 250.0)
            } else {
                base_tone
            })
            .on_hover_change(move |st: &mut ReaderState, over, _| {
                st.fold_lab.update_hover(id, tick_idx, over);
            });
        tick_stack = tick_stack.child(tick);
    }

    let badge_text = if current_bps.0 < 10_000 {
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

    let mut spine_row = row()
        .key(format!("fold:spine:{}", id.0))
        .w_full()
        .h(spine_h)
        .clip_soft(0.0)
        .gap(12.0)
        .center_y()
        .fill(oklch(0.91, 0.008, 250.0))
        .border(1.0, oklch(0.76, 0.015, 250.0))
        .role("region")
        .label(&badge_text)
        .child(tick_stack)
        .child(
            text(badge_text)
                .font(type_::LABEL)
                .color(text_color),
        );

    if overflow_pages > 0 {
        let cap_label = format!("+{overflow_pages} overflow");
        spine_row = spine_row.child(
            el().key(format!("fold:spine:{}:overflow", id.0))
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(oklch(0.42, 0.12, 35.0))
                .child(text(cap_label).font(type_::LABEL).color(Color::WHITE)),
        );
    }

    spine_row
}
