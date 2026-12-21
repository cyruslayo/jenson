use read_wear::{Bps, Millis, SubPx, WearConfig, WearOp, WearState, effective_floor_bps};
use rune::tok::{self, type_};
use rune::{Color, Cx, El, Key, KeyEvent, ScrollSpec, Spring, Tx, col, el, oklch, row, text};

use super::{ReaderState, SceneId};

pub const SALIENCY_FIXTURE_MD: &str =
    include_str!("../../../../verification/fixtures/saliency_fixture.md");

const TOOLBAR_H: f32 = 44.0;
const DOC_WIDTH: f32 = 760.0;
const DOC_PAD_X: f32 = 28.0;
const RAIL_W: f32 = 8.0;
const RAIL_GAP: f32 = 10.0;
const TRACK_W: f32 = 34.0;
const TRACK_H_MARGIN: f32 = 40.0;
const MIN_MARK_PX: i32 = 6;
const LOW_SALIENCY_CEILING_BPS: u16 = 3_500;
const FOCUS_REVEAL_BLOCK: usize = 6;

#[derive(Clone, Copy, Debug)]
struct FixtureBlock {
    text: &'static str,
    is_heading: bool,
    saliency_bps: Bps,
    height_px: i32,
}

fn parse_saliency_prefix(rest: &'static str) -> (u16, &'static str) {
    if let Some(after_open) = rest.strip_prefix('[')
        && let Some(close) = after_open.find(']')
    {
        let tag = &after_open[..close];
        if let Some(val) = tag.strip_prefix("sal=")
            && let Ok(parsed) = val.parse::<u16>()
        {
            let text = after_open[close + 1..].trim_start();
            return (parsed, text);
        }
    }
    (5_000, rest)
}

fn block_height_px(block: &FixtureBlock) -> i32 {
    let chars = block.text.chars().count() as i32;
    if block.is_heading {
        if chars > 46 { 46 } else { 34 }
    } else {
        let lines = ((chars + 62) / 63).max(1);
        lines * 20 + 16
    }
}

fn parse_fixture() -> Vec<FixtureBlock> {
    let mut blocks = Vec::new();
    for raw in SALIENCY_FIXTURE_MD.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (is_heading, rest) = match trimmed.strip_prefix('#') {
            Some(heading) => (true, heading.trim()),
            None => (false, trimmed),
        };
        let (saliency_raw, text) = parse_saliency_prefix(rest);
        let mut block = FixtureBlock {
            text,
            is_heading,
            saliency_bps: Bps(saliency_raw.min(10_000)),
            height_px: 0,
        };
        block.height_px = block_height_px(&block);
        blocks.push(block);
    }
    blocks
}

#[derive(Clone, Debug)]
pub struct SaliencyLabState {
    state: WearState,
    blocks: Vec<FixtureBlock>,
    spans: Vec<(SubPx, SubPx)>,
    total_doc_h: SubPx,
    mode_label: &'static str,
    pinned_focus: Option<usize>,
    hover_focus: Option<usize>,
    last_t_sec: Option<f64>,
}

impl Default for SaliencyLabState {
    fn default() -> Self {
        let blocks = parse_fixture();
        let mut spans = Vec::with_capacity(blocks.len());
        let mut cursor = SubPx(0);
        for block in &blocks {
            let h = SubPx::from_px(block.height_px);
            spans.push((cursor, h));
            cursor = cursor.saturating_add(h);
        }
        let mut state = WearState::new(blocks.len(), WearConfig::default());
        for (idx, block) in blocks.iter().enumerate() {
            state.commit(WearOp::SetSaliency {
                block_index: idx,
                saliency_bps: block.saliency_bps,
            });
        }
        Self {
            state,
            blocks,
            spans,
            total_doc_h: cursor,
            mode_label: "1 Paper-Quiet",
            pinned_focus: None,
            hover_focus: None,
            last_t_sec: None,
        }
    }
}

impl SaliencyLabState {
    fn reset(&mut self, cfg: WearConfig, mode_label: &'static str) {
        let mut state = WearState::new(self.blocks.len(), cfg);
        for (idx, block) in self.blocks.iter().enumerate() {
            state.commit(WearOp::SetSaliency {
                block_index: idx,
                saliency_bps: block.saliency_bps,
            });
        }
        self.state = state;
        self.mode_label = mode_label;
        self.pinned_focus = None;
        self.hover_focus = None;
        self.last_t_sec = None;
    }

    fn apply_effective_focus(&mut self) {
        let target = self.pinned_focus.or(self.hover_focus);
        if self.state.focused_block() != target {
            self.state.commit(WearOp::SetFocus { block_index: target });
            self.last_t_sec = None;
        }
    }

    pub fn apply_quiet(&mut self) {
        self.reset(WearConfig::default(), "1 Paper-Quiet");
    }

    pub fn apply_gptsm(&mut self) {
        self.reset(WearConfig::default(), "2 GP-TSM Modulation");
        self.state
            .commit(WearOp::SetModulationStrength(Bps(10_000)));
    }

    pub fn apply_wear(&mut self) {
        let cfg = WearConfig {
            modulation_strength_bps: Bps(10_000),
            ..WearConfig::default()
        };
        self.reset(cfg, "3 ReadWear + EditWear");
        // Dwell on blocks 2..=5 with tiered totals for a visible read-wear histogram.
        self.state.commit(WearOp::RecordDwell {
            block_index: 2,
            dt: Millis(30_000),
        });
        self.state.commit(WearOp::RecordDwell {
            block_index: 3,
            dt: Millis(21_000),
        });
        self.state.commit(WearOp::RecordDwell {
            block_index: 4,
            dt: Millis(12_000),
        });
        self.state.commit(WearOp::RecordDwell {
            block_index: 5,
            dt: Millis(7_500),
        });
        // Edit/annotation events on blocks 4 and 12.
        self.state.commit(WearOp::RecordEdit {
            block_index: 4,
            count: 1,
        });
        self.state.commit(WearOp::RecordEdit {
            block_index: 12,
            count: 2,
        });
    }

    pub fn apply_focus_reveal(&mut self) {
        let cfg = WearConfig {
            modulation_strength_bps: Bps(10_000),
            ..WearConfig::default()
        };
        self.reset(cfg, "4 Focus Reveal");
        let focus_idx = FOCUS_REVEAL_BLOCK.min(self.blocks.len().saturating_sub(1));
        self.pinned_focus = Some(focus_idx);
        self.apply_effective_focus();
    }

    pub fn apply_anim(&mut self) {
        self.reset(WearConfig::default(), "5 Anim Toggle");
        self.state
            .commit(WearOp::SetModulationStrength(Bps(10_000)));
    }

    pub fn set_focus(&mut self, block: Option<usize>) {
        self.pinned_focus = block;
        if block.is_none() {
            self.hover_focus = None;
        }
        self.apply_effective_focus();
    }

    pub fn cycle_focus(&mut self) {
        let low: Vec<usize> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.saliency_bps.0 <= LOW_SALIENCY_CEILING_BPS)
            .map(|(idx, _)| idx)
            .collect();
        if low.is_empty() {
            return;
        }
        let current = self.pinned_focus.or(self.state.focused_block());
        let next = match current {
            Some(current) => {
                let pos = low
                    .iter()
                    .position(|&idx| idx == current)
                    .map(|p| (p + 1) % low.len())
                    .unwrap_or(0);
                low[pos]
            }
            None => low[0],
        };
        self.pinned_focus = Some(next);
        self.hover_focus = None;
        self.apply_effective_focus();
        self.mode_label = "Interactive: focus cycle";
        self.last_t_sec = None;
    }

    pub fn toggle_modulation(&mut self) {
        let current = self.state.config().modulation_strength_bps.0;
        let next = if current == 0 { 10_000 } else { 0 };
        self.state.commit(WearOp::SetModulationStrength(Bps(next)));
        self.mode_label = "Interactive: modulation toggle";
        self.last_t_sec = None;
    }

    fn on_block_press(&mut self, block_index: usize) {
        if self.pinned_focus == Some(block_index) {
            self.pinned_focus = None;
        } else {
            self.pinned_focus = Some(block_index);
        }
        self.apply_effective_focus();
        self.mode_label = "Interactive: block focus";
        self.last_t_sec = None;
    }

    fn on_block_hover(&mut self, block_index: usize, inside: bool) {
        if inside {
            self.hover_focus = Some(block_index);
        } else if self.hover_focus == Some(block_index) {
            self.hover_focus = None;
        } else {
            return;
        }
        self.apply_effective_focus();
        self.mode_label = if inside {
            "Interactive: hover focus"
        } else {
            "Interactive: hover clear"
        };
        self.last_t_sec = None;
    }
}

pub fn enter(s: &mut ReaderState) {
    s.scene = SceneId::Saliency;
    s.saliency_lab = SaliencyLabState::default();
}

pub fn poll(s: &mut ReaderState, t_sec: f64, _tx: &mut Tx) -> bool {
    let lab = &mut s.saliency_lab;
    let prev = lab.last_t_sec.replace(t_sec);
    let dt_ms = match prev {
        Some(p) if t_sec > p => (((t_sec - p) * 1000.0).round().max(0.0) as u64).max(1),
        _ => 0,
    };
    let was_animating = (0..lab.state.block_count())
        .any(|idx| lab.state.current_opacity_bps(idx) != lab.state.target_opacity_bps(idx));
    let animating = lab.state.step(Millis(dt_ms));
    was_animating || animating
}

pub fn on_key(s: &mut ReaderState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let handled = match &ev.key {
        Key::Text(k) if k == "1" => {
            s.saliency_lab.apply_quiet();
            true
        }
        Key::Text(k) if k == "2" => {
            s.saliency_lab.apply_gptsm();
            true
        }
        Key::Text(k) if k == "3" => {
            s.saliency_lab.apply_wear();
            true
        }
        Key::Text(k) if k == "4" => {
            s.saliency_lab.apply_focus_reveal();
            true
        }
        Key::Text(k) if k == "5" => {
            s.saliency_lab.apply_anim();
            true
        }
        Key::Text(k) if k == "f" || k == "F" => {
            s.saliency_lab.cycle_focus();
            true
        }
        Key::Text(k) if k == "m" || k == "M" => {
            s.saliency_lab.toggle_modulation();
            true
        }
        Key::Text(k) if k == "0" => {
            s.saliency_lab.set_focus(None);
            s.saliency_lab.mode_label = "Interactive: focus cleared";
            true
        }
        _ => false,
    };
    if handled {
        tx.instant();
    }
    handled
}

fn render_scrollbar(lab: &SaliencyLabState, track_height: SubPx, track_h_px: f32) -> El {
    let marks = lab.state.scrollbar_marks(
        &lab.spans,
        lab.total_doc_h,
        track_height,
        SubPx::from_px(MIN_MARK_PX),
    );
    let mut track = col()
        .key("sal:track")
        .w(TRACK_W)
        .h(track_h_px)
        .radius(4.0)
        .fill(oklch(0.93, 0.005, 255.0))
        .border(1.0, oklch(0.82, 0.01, 255.0));
    let mut cursor_px = 0.0_f32;
    for mark in &marks {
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
            .key(format!("sal:mark:{}", mark.block_index))
            .w(TRACK_W)
            .h(h_px);
        if mark.read_wear_bps.0 > 0 {
            let read_w = (5.0 + 21.0 * read_ratio).min(TRACK_W - 7.0);
            mark_row = mark_row.child(
                el().key(format!("sal:mark:{}:read", mark.block_index))
                    .w(read_w)
                    .h(h_px)
                    .fill(oklch(0.68, 0.10, 62.0))
                    .opacity(0.35 + 0.5 * read_ratio),
            );
        }
        if mark.edit_wear_bps.0 > 0 {
            let edit_w = 7.0;
            mark_row = mark_row.child(
                el().key(format!("sal:mark:{}:edit", mark.block_index))
                    .w(edit_w)
                    .h(h_px)
                    .fill(oklch(0.52, 0.16, 252.0))
                    .opacity(0.45 + 0.5 * edit_ratio),
            );
        }
        track = track.child(mark_row);
        cursor_px = y0_px + h_px;
    }
    col().key("sal:scrollbar").w(TRACK_W).gap(0.0).child(track)
}

pub fn view(s: &ReaderState, cx: &mut Cx<ReaderState>) -> El {
    let t = tok::theme(false);
    let lab = &s.saliency_lab;
    let (win_w, win_h) = cx.window_size();
    let scroll_h = (win_h - TOOLBAR_H).max(1.0);
    let track_h_px = (scroll_h - TRACK_H_MARGIN).max(120.0);
    let track_height = SubPx::from_px(track_h_px.round() as i32);
    let scrollbar_x = (win_w - TRACK_W - 22.0).max(0.0);
    let scrollbar_y = TOOLBAR_H + 20.0;
    let page_pad = ((win_w - DOC_WIDTH - 88.0) * 0.5).max(24.0);
    let inner_w = DOC_WIDTH - 2.0 * DOC_PAD_X;
    let prose_w = inner_w - RAIL_W - RAIL_GAP;

    let cfg = lab.state.config();
    let floor_bps = effective_floor_bps(cfg.min_opacity_bps).0;
    let mod_bps = cfg.modulation_strength_bps.0;
    let focus_text = lab
        .state
        .focused_block()
        .map(|idx| format!("block {idx}"))
        .unwrap_or_else(|| "none".to_string());
    let status_text = format!(
        "{} · floor {}% · mod {}% · focus {}",
        lab.mode_label,
        floor_bps / 100,
        mod_bps / 100,
        focus_text
    );

    let mode_btn = |key: &'static str, label: &'static str, width: f32, active: bool| {
        el().key(key)
            .w(width)
            .px(6.0)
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
                    .color(if active { Color::WHITE } else { t.text })
                    .wrap()
                    .w_full(),
            )
    };

    let toolbar = row()
        .key("sal:toolbar")
        .w_full()
        .h(TOOLBAR_H)
        .px(14.0)
        .gap(5.0)
        .center_y()
        .fill(oklch(0.96, 0.003, 255.0))
        .border(1.0, oklch(0.86, 0.005, 255.0))
        .child(
            mode_btn(
                "sal:btn:quiet",
                "1 Quiet",
                96.0,
                lab.mode_label.starts_with('1'),
            )
            .on_press(|st: &mut ReaderState| st.saliency_lab.apply_quiet()),
        )
        .child(
            mode_btn(
                "sal:btn:gptsm",
                "2 GP-TSM",
                96.0,
                lab.mode_label.starts_with('2'),
            )
            .on_press(|st: &mut ReaderState| st.saliency_lab.apply_gptsm()),
        )
        .child(
            mode_btn(
                "sal:btn:wear",
                "3 Wear",
                96.0,
                lab.mode_label.starts_with('3'),
            )
            .on_press(|st: &mut ReaderState| st.saliency_lab.apply_wear()),
        )
        .child(
            mode_btn(
                "sal:btn:focus",
                "4 Focus",
                96.0,
                lab.mode_label.starts_with('4'),
            )
            .on_press(|st: &mut ReaderState| st.saliency_lab.apply_focus_reveal()),
        )
        .child(
            mode_btn(
                "sal:btn:anim",
                "5 Anim",
                96.0,
                lab.mode_label.starts_with('5'),
            )
            .on_press(|st: &mut ReaderState| st.saliency_lab.apply_anim()),
        )
        .child(
            mode_btn("sal:btn:focus-cycle", "F FocusLow", 100.0, false)
                .on_press(|st: &mut ReaderState| st.saliency_lab.cycle_focus()),
        )
        .child(
            mode_btn("sal:btn:mod-toggle", "M Mod", 84.0, false)
                .on_press(|st: &mut ReaderState| st.saliency_lab.toggle_modulation()),
        )
        .child(
            el().key("sal:status")
                .w(400.0)
                .px(4.0)
                .role("status")
                .label(&status_text)
                .child(
                    text(&status_text)
                        .font(type_::LABEL)
                        .color(t.text)
                        .wrap()
                        .w_full(),
                ),
        );

    let styles = lab.state.styles();
    let mut body = col()
        .key("sal:document")
        .w(DOC_WIDTH)
        .px(DOC_PAD_X)
        .py(8.0)
        .gap(0.0);
    for (k, block) in lab.blocks.iter().enumerate() {
        let style = styles.get(k).copied();
        let opacity = style
            .map(|st| st.opacity_bps.0 as f32 / 10_000.0)
            .unwrap_or(1.0);
        let read_wear = style.map(|st| st.read_wear_bps.0).unwrap_or(0);
        let edit_wear = style.map(|st| st.edit_wear_bps.0).unwrap_or(0);
        let h_px = block.height_px as f32;
        let bar_h = (h_px - 8.0).max(4.0);
        let worn_peak = read_wear.max(edit_wear) as f32 / 10_000.0;
        let patina_opacity = if worn_peak > 0.0 {
            0.10 + 0.35 * worn_peak
        } else {
            0.0
        };
        let patina_fill = if read_wear > 0 {
            oklch(0.72, 0.09, 65.0)
        } else {
            oklch(0.52, 0.16, 252.0)
        };
        let rail = col().key(format!("sal:rail:{k}")).w(RAIL_W).h(bar_h).child(
            el().key(format!("sal:patina:{k}"))
                .w(RAIL_W)
                .h(bar_h)
                .radius(3.0)
                .fill(patina_fill)
                .opacity(patina_opacity),
        );
        let font = if block.is_heading {
            type_::TITLE
        } else {
            type_::BODY
        };
        let role = if block.is_heading {
            "heading"
        } else {
            "paragraph"
        };
        let prose = col()
            .key(format!("sal:block:{k}"))
            .w(prose_w)
            .h(h_px)
            .py(4.0)
            .opacity(opacity)
            .role(role)
            .label(block.text)
            .child(text(block.text).font(font).color(t.text).wrap().w_full());
        let block_row = row()
            .key(format!("sal:row:{k}"))
            .w(inner_w)
            .h(h_px)
            .gap(RAIL_GAP)
            .center_y()
            .child(rail)
            .child(prose)
            .on_press(move |st: &mut ReaderState| st.saliency_lab.on_block_press(k))
            .on_hover_change(move |st: &mut ReaderState, inside: bool, tx: &mut Tx| {
                st.saliency_lab.on_block_hover(k, inside);
                tx.instant();
            });
        body = body.child(block_row);
    }

    let scroll_area = col()
        .key("sal:scroll")
        .w_full()
        .h(scroll_h)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().pl(page_pad).py(16.0).child(body));

    let scrollbar = render_scrollbar(lab, track_height, track_h_px).pin(
        Some(scrollbar_x),
        Some(scrollbar_y),
        None,
        None,
    );

    el().key("sal:root")
        .w_full()
        .h_full()
        .instant_changes()
        .motion(Spring::NONE)
        .fill(t.bg)
        .child(col().w_full().h_full().child(toolbar).child(scroll_area))
        .child(scrollbar)
}
