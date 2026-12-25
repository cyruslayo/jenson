//! Structural saliency, Skim Mode, and live read wear for UI Milestone 4.
//!
//! `crates/read-wear` (through `reader-pipeline`) owns opacity easing, dwell counters, and
//! `ScreenY` scrollbar marks. This module decides what to feed it: a deterministic score per
//! Markdown block, an idle-gated engagement clock, and the hovered block. Results are published
//! into Rune `Live` bindings, so a tick never rebuilds the document view.

use std::collections::BTreeMap;

use doc_fold::SegmentKind;
use read_wear::{WearConfig, WearOp};
use reader_pipeline::{Bps, Millis, PipelineConfig, PipelineLayout, PipelineOp, SubPx};
use rune::{Color, El, Live, Tx, el};

use super::gloss::GlossDocument;
use super::markdown::{Block, BlockKind};
use super::{ReaderShell, SCROLLBAR_W, pipeline_config};

/// Blocks that keep full ink in Skim Mode.
pub const SALIENCY_HIGH: Bps = Bps(10_000);
/// Supporting paragraphs and list items. Over the `3_500` bps floor this settles at
/// `3_500 + 6_500 * 0.2 = 4_800` bps: 48% ink, never below the 45% comfort floor.
pub const SALIENCY_ELABORATION: Bps = Bps(2_000);

/// Engagement lapses this long after the last pointer, wheel, or key input. Long enough to read
/// a few paragraphs without touching anything.
pub const IDLE_AFTER_SEC: f64 = 20.0;
/// Poll cadence while engaged and nothing is animating.
pub const DWELL_TICK_MS: u64 = 250;
/// Longest first step of a newly started animation, so a sleep before it never snaps the ease.
pub const FIRST_STEP_MS: u64 = 17;

/// Wear is published in steps of this many bps (0.75 s of dwell) to stay near-zero CPU.
pub const WEAR_QUANTUM_BPS: u16 = 250;
/// Rail marks mount after about 3 s of dwell, patina hairlines after about 6 s.
pub const RAIL_THRESHOLD_BPS: u16 = 1_000;
pub const PATINA_THRESHOLD_BPS: u16 = 2_000;
pub const RAIL_MARK_MIN_H: f32 = 3.0;
pub const PATINA_W: f32 = 2.0;
/// Clear distance between the prose axis and the patina's right edge. Hanging list markers reach
/// 30 px left of the axis (`10.` and wider) and fold chevrons 32 px, so this clears both.
pub const PATINA_CLEARANCE: f32 = 34.0;
/// Left gutter kept unclipped beside the column where patina is shown.
pub const PATINA_GUTTER: f32 = 40.0;
pub const PATINA_MAX_OPACITY: f32 = 0.65;
/// Patina is omitted below this viewport width.
pub const PATINA_MIN_WIDTH: f32 = 760.0;
/// Share of the remaining contrast that fully accumulated wear restores in Skim Mode.
const WARMTH_SHARE_BPS: u32 = 5_000;

pub fn rail_mark_color() -> Color {
    Color::srgb(0xC9A97E)
}
pub fn patina_color() -> Color {
    Color::srgb(0xD4C4A8)
}

pub fn wear_config() -> WearConfig {
    WearConfig {
        min_opacity_bps: Bps(3_500),
        ..WearConfig::default()
    }
}

/// Deterministic structural saliency for every block, in document order.
pub fn score_blocks(blocks: &[Block], gloss_doc: &GlossDocument) -> Vec<Bps> {
    blocks
        .iter()
        .enumerate()
        .map(|(idx, block)| {
            let has_cue = gloss_doc.cue_blocks.get(idx).is_some_and(|c| !c.is_empty());
            let follows_heading = idx > 0 && blocks[idx - 1].heading_level().is_some();
            let high = has_cue
                || !block.quotes.is_empty()
                || match block.kind {
                    BlockKind::Heading(_)
                    | BlockKind::Quote
                    | BlockKind::Code
                    | BlockKind::Source
                    | BlockKind::Table(_)
                    | BlockKind::Rule => true,
                    BlockKind::Paragraph => follows_heading,
                    BlockKind::ListItem { .. } => false,
                };
            if high { SALIENCY_HIGH } else { SALIENCY_ELABORATION }
        })
        .collect()
}

pub fn quantize_wear(bps: u16) -> u16 {
    bps / WEAR_QUANTUM_BPS * WEAR_QUANTUM_BPS
}

/// Structural score lifted by the read wear a block had when Skim Mode was switched on.
pub fn warmed_saliency(base: Bps, wear_bps: u16) -> Bps {
    let base_raw = u32::from(base.0.min(10_000));
    let lift = (10_000 - base_raw) * u32::from(wear_bps.min(10_000)) / 10_000;
    Bps((base_raw + lift * WARMTH_SHARE_BPS / 10_000) as u16)
}

pub fn rail_mark_opacity(wear_bps: u16) -> f32 {
    0.10 + 0.50 * (f32::from(wear_bps.min(10_000)) / 10_000.0)
}

pub fn patina_opacity(wear_bps: u16) -> f32 {
    let span = f32::from(8_000 - PATINA_THRESHOLD_BPS);
    let over = f32::from(wear_bps.saturating_sub(PATINA_THRESHOLD_BPS));
    0.05 + (PATINA_MAX_OPACITY - 0.05) * (over / span).min(1.0)
}

/// Counts only the time the reader was actively engaged. Input extends a deadline; time past the
/// deadline (including a slept-through gap before the next input) is never counted.
#[derive(Clone, Copy, Debug, Default)]
pub struct EngagementClock {
    last_t: Option<f64>,
    deadline: Option<f64>,
    carry_ms: f64,
}

impl EngagementClock {
    /// Engaged milliseconds since the previous call, judged by the deadline that was in force
    /// before `active` input extends it.
    pub fn advance(&mut self, t_sec: f64, active: bool, window_visible: bool) -> u64 {
        let mut engaged = 0u64;
        if let (Some(last), Some(deadline)) = (self.last_t, self.deadline) {
            let overlap = t_sec.min(deadline) - last;
            if window_visible && overlap > 0.0 {
                let total = overlap * 1000.0 + self.carry_ms;
                // The epsilon keeps sums such as 60 * (1/60) s from losing a millisecond.
                engaged = (total + 1e-6).floor() as u64;
                self.carry_ms = (total - engaged as f64).max(0.0);
            }
        }
        self.last_t = Some(t_sec);
        if active {
            self.deadline = Some(t_sec + IDLE_AFTER_SEC);
        }
        engaged
    }

    pub fn is_engaged(&self, t_sec: f64) -> bool {
        self.deadline.is_some_and(|deadline| t_sec < deadline)
    }
}

/// One mounted rail mark or patina hairline.
pub struct WearCue {
    pub rect: Live<[f32; 4]>,
    pub opacity: Live<f32>,
}

/// A block's current place in the scrolled content, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BlockGeometry {
    top: f32,
    height: f32,
    folded: bool,
}

#[derive(Default)]
pub struct WearUi {
    pub skim: bool,
    pub hovered_block: Option<usize>,
    pub clock: EngagementClock,
    pub structural: Vec<Bps>,
    /// Quantized read wear per block at the moment Skim Mode was last switched on. Frozen while
    /// skimming so the page does not drift under the reader.
    warmth: Vec<u16>,
    pub block_opacity: Vec<Live<f32>>,
    pub rail: BTreeMap<usize, WearCue>,
    pub patina: BTreeMap<usize, WearCue>,
    geometry: Vec<BlockGeometry>,
    published_wear: Vec<u16>,
    /// Viewport height the rail marks were last scaled to.
    published_viewport_h: f32,
    /// Set when a rail mark or hairline mounts or unmounts; the next poll commits one view.
    pub structure_changed: bool,
    /// Whether the last poll left an animation running.
    pub anim_in_flight: bool,
}

impl WearUi {
    pub fn new(blocks: &[Block], gloss_doc: &GlossDocument) -> Self {
        Self {
            structural: score_blocks(blocks, gloss_doc),
            warmth: vec![0; blocks.len()],
            block_opacity: blocks.iter().map(|_| Live::new(1.0)).collect(),
            published_wear: vec![0; blocks.len()],
            ..Self::default()
        }
    }
}

fn set_live(live: &Live<f32>, value: f32) -> bool {
    let changed = live.get() != value;
    if changed {
        live.set(value);
    }
    changed
}

/// Reconciles the mounted cues with `wanted`. Returns true when the mounted set changed.
fn publish_cues(
    cues: &mut BTreeMap<usize, WearCue>,
    wanted: BTreeMap<usize, ([f32; 4], f32)>,
) -> bool {
    let before = cues.len();
    cues.retain(|idx, _| wanted.contains_key(idx));
    let mut changed = cues.len() != before;
    for (idx, (rect, opacity)) in wanted {
        if let Some(cue) = cues.get(&idx) {
            let current = cue.rect.get();
            if (0..4).any(|i| (current[i] - rect[i]).abs() > 0.01) {
                cue.rect.set(rect);
            }
            set_live(&cue.opacity, opacity);
        } else {
            cues.insert(
                idx,
                WearCue {
                    rect: Live::new(rect),
                    opacity: Live::new(opacity),
                },
            );
            changed = true;
        }
    }
    changed
}

/// Paints one wear cue: absolute, non-interactive, and driven only by its `Live` bindings.
pub fn render_cue(key: String, cue: &WearCue, color: Color, radius: f32) -> El {
    let rect = cue.rect.get();
    el().key(key)
        .absolute(rect[0], rect[1])
        .w(rect[2])
        .h(rect[3])
        .radius(radius)
        .fill(color)
        .live_rect(&cue.rect)
        .live_opacity(&cue.opacity)
}

impl ReaderShell {
    fn commit_wear(&mut self, op: WearOp) {
        let cfg = pipeline_config(false);
        let _ = self
            .pipeline
            .commit(&self.gloss_blocks, &cfg, PipelineOp::Wear(op), None);
    }

    pub fn geometry_is_animating(&self) -> bool {
        self.pipeline.gloss_state().entries().iter().any(|e| e.is_animating())
            || self.pipeline.fold_state().folds().iter().any(|f| f.is_animating())
    }

    pub fn set_skim(&mut self, on: bool, tx: &mut Tx) {
        if self.error.is_some() || self.wear.skim == on {
            return;
        }
        self.wear.skim = on;
        if on {
            self.wear.warmth = self
                .pipeline
                .wear_state()
                .styles()
                .iter()
                .map(|style| quantize_wear(style.read_wear_bps.0))
                .collect();
        }
        self.commit_wear(WearOp::SetModulationStrength(Bps(if on { 10_000 } else { 0 })));
        self.sync_skim_inputs();
        tx.instant();
        tx.wake_after(std::time::Duration::ZERO);
    }

    /// Pointer entered or left a block. Always tracked, so pressing `S` restores the block that is
    /// already under the pointer.
    pub fn on_block_hover(&mut self, idx: usize, inside: bool, tx: &mut Tx) {
        if inside {
            self.wear.hovered_block = Some(idx);
        } else if self.wear.hovered_block == Some(idx) {
            self.wear.hovered_block = None;
        }
        self.sync_skim_inputs();
        if self.pipeline.wear_is_animating() {
            tx.wake_after(std::time::Duration::ZERO);
        }
        tx.live_only();
    }

    /// Feeds saliency and focus to `read-wear`, committing only what differs. Highlighted blocks
    /// and anchors of open glosses are lifted through saliency because `read-wear` has a single focus slot and more
    /// than one gloss can be open.
    pub fn sync_skim_inputs(&mut self) {
        if self.wear.skim {
            let highlighted = self.highlights.blocks();
            for idx in 0..self.wear.structural.len() {
                let anchored = highlighted.contains(&idx) || self
                    .pipeline
                    .gloss_state()
                    .entries()
                    .iter()
                    .any(|e| e.anchor_block == idx && e.target_bps.0 > 0);
                let wanted = if anchored {
                    SALIENCY_HIGH
                } else {
                    let warmth = self.wear.warmth.get(idx).copied().unwrap_or(0);
                    warmed_saliency(self.wear.structural[idx], warmth)
                };
                if self.pipeline.wear_state().saliency_bps(idx) != Some(wanted) {
                    self.commit_wear(WearOp::SetSaliency {
                        block_index: idx,
                        saliency_bps: wanted,
                    });
                }
            }
        }
        let focus = self.wear.hovered_block.filter(|&idx| {
            self.wear.skim && !self.wear.geometry.get(idx).is_some_and(|g| g.folded)
        });
        if self.pipeline.wear_state().focused_block() != focus {
            self.commit_wear(WearOp::SetFocus { block_index: focus });
        }
    }

    /// Unfolded blocks at least half on screen (or filling half of it).
    pub fn blocks_in_view(&self) -> Vec<usize> {
        let viewport_h = self.metrics.get().viewport_h;
        let top = self.scroll_y;
        self.wear
            .geometry
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                let shown = (g.top + g.height).min(top + viewport_h) - g.top.max(top);
                !g.folded && shown > 0.0 && shown >= 0.5 * g.height.min(viewport_h)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Credits engaged time to the blocks in view. `PipelineState::step` already credits
    /// `step_ms` to the focused block, so that share is left out here.
    pub fn record_dwell(&mut self, engaged_ms: u64, step_ms: u64) {
        let focused = self.pipeline.wear_state().focused_block();
        for block_index in self.blocks_in_view() {
            // There is nothing to read in a rule, so it never wears.
            if self.blocks[block_index].kind == BlockKind::Rule {
                continue;
            }
            let ms = if focused == Some(block_index) {
                engaged_ms.saturating_sub(step_ms)
            } else {
                engaged_ms
            };
            if ms > 0 {
                self.commit_wear(WearOp::RecordDwell {
                    block_index,
                    dt: Millis(ms),
                });
            }
        }
    }

    /// Takes over reading time and Skim Mode after a reload. `same_text` names the old block each
    /// new one is an unchanged copy of.
    pub fn carry_wear_from(&mut self, old: &Self, same_text: &[Option<usize>]) {
        for (block_index, from) in same_text.iter().enumerate() {
            let Some(from) = *from else { continue };
            if let Some(ms) = old.pipeline.wear_state().read_ms(from).filter(|&ms| ms > 0) {
                self.commit_wear(WearOp::RecordDwell {
                    block_index,
                    dt: Millis(ms),
                });
            }
            if let Some(&warmth) = old.wear.warmth.get(from) {
                self.wear.warmth[block_index] = warmth;
            }
        }
        self.wear.clock = old.wear.clock;
        self.wear.skim = old.wear.skim;
        if self.wear.skim {
            self.commit_wear(WearOp::SetModulationStrength(Bps(10_000)));
            self.sync_skim_inputs();
            // The page was already dimmed, so do not fade it again.
            let _ = self.pipeline.step(Millis(u64::from(u32::MAX)));
            self.publish_block_opacity();
        }
    }

    pub fn publish_block_opacity(&mut self) {
        let mut published = 0;
        for (idx, live) in self.wear.block_opacity.iter().enumerate() {
            if let Some(bps) = self.pipeline.wear_state().current_opacity_bps(idx)
                && set_live(live, f32::from(bps.0) / 10_000.0)
            {
                published += 1;
            }
        }
        let perf = &self.perf.opacity_publishes;
        perf.set(perf.get() + published);
    }

    fn wear_pipeline_config(&self, margin_mode: bool) -> PipelineConfig {
        let viewport_h = self.metrics.get().viewport_h;
        PipelineConfig {
            scrollbar_track_height: super::gloss::subpx_from_px(viewport_h),
            scrollbar_min_mark_height: SubPx(0),
            ..pipeline_config(margin_mode)
        }
    }

    /// Republishes cues when the rail was resized or some block's quantized wear moved on.
    pub fn publish_wear_if_changed(&mut self) {
        let resized = self.metrics.get().viewport_h != self.wear.published_viewport_h;
        let moved = resized || self
            .pipeline
            .wear_state()
            .styles()
            .iter()
            .zip(&self.wear.published_wear)
            .any(|(style, &shown)| quantize_wear(style.read_wear_bps.0) != shown);
        if moved {
            self.publish_wear_geometry();
        }
    }

    /// Projects block geometry, rail marks, and patina from a fresh `PipelineLayout`.
    pub fn publish_wear_geometry(&mut self) {
        if self.gloss_blocks.len() != self.blocks.len() || self.gloss_blocks.is_empty() {
            return;
        }
        let margin_mode = super::gloss::is_margin_mode(self.current_gloss_width());
        let layout = self
            .pipeline
            .layout(&self.gloss_blocks, &self.wear_pipeline_config(margin_mode));
        let perf = &self.perf.wear_publishes;
        perf.set(perf.get() + 1);

        self.wear.published_viewport_h = self.metrics.get().viewport_h;
        let origin = self.gloss_blocks[0].y0.0.to_f32_px();
        self.wear.geometry = block_geometry(&layout, origin);
        self.wear.published_wear = layout
            .block_styles()
            .iter()
            .map(|style| quantize_wear(style.read_wear_bps.0))
            .collect();

        let rail = self.wanted_rail_marks(&layout, origin);
        let patina = self.wanted_patina();
        let rail_changed = publish_cues(&mut self.wear.rail, rail);
        let patina_changed = publish_cues(&mut self.wear.patina, patina);
        self.wear.structure_changed |= rail_changed || patina_changed;
    }

    /// Maps `ScreenY` marks onto the rail with the thumb's own scale (the whole scrolled content,
    /// including the space above the first block and below the last), so a mark sits where the
    /// thumb rests when that text is on screen. Blocks folded into one spine share one mark.
    fn wanted_rail_marks(
        &self,
        layout: &PipelineLayout,
        origin: f32,
    ) -> BTreeMap<usize, ([f32; 4], f32)> {
        let mut wanted: BTreeMap<usize, ([f32; 4], f32)> = BTreeMap::new();
        let track = self.metrics.get().viewport_h;
        let total = layout.total_screen_h().to_f32_px();
        if track <= 0.0 || total <= 0.0 {
            return wanted;
        }
        let content = self.content_height(layout).max(track);
        let mut bands: BTreeMap<usize, (f32, f32, u16)> = BTreeMap::new();
        for mark in layout.scrollbar_marks() {
            let key = layout
                .fold_layout()
                .segments()
                .iter()
                .find_map(|seg| match seg.kind {
                    SegmentKind::Fold { start_block, end_block, .. }
                        if (start_block..=end_block).contains(&mark.block_index) =>
                    {
                        Some(start_block)
                    }
                    _ => None,
                })
                .unwrap_or(mark.block_index);
            let y0 = mark.y0.to_f32_px();
            let y1 = y0 + mark.height.to_f32_px();
            let band = bands.entry(key).or_insert((y0, y1, 0));
            band.0 = band.0.min(y0);
            band.1 = band.1.max(y1);
            band.2 = band.2.max(quantize_wear(mark.read_wear_bps.0));
        }
        let to_rail = |y: f32| ((origin + y / track * total) / content * track).round();
        for (idx, (y0, y1, wear)) in bands {
            if wear < RAIL_THRESHOLD_BPS {
                continue;
            }
            let top = to_rail(y0);
            let h = (to_rail(y1) - top).max(RAIL_MARK_MIN_H).min(track);
            let top = top.clamp(0.0, track - h);
            wanted.insert(idx, ([0.0, top, SCROLLBAR_W, h], rail_mark_opacity(wear)));
        }
        wanted
    }

    /// Hairlines in column coordinates. Headings are skipped: their fold chevron owns that gutter.
    fn wanted_patina(&self) -> BTreeMap<usize, ([f32; 4], f32)> {
        if self.current_gloss_width() < PATINA_MIN_WIDTH {
            return BTreeMap::new();
        }
        let x = -(PATINA_CLEARANCE + PATINA_W);
        self.wear
            .geometry
            .iter()
            .enumerate()
            .filter(|&(idx, g)| !g.folded && self.blocks[idx].heading_level().is_none())
            .filter_map(|(idx, g)| {
                let wear = self.wear.published_wear[idx];
                (wear >= PATINA_THRESHOLD_BPS)
                    .then(|| (idx, ([x, g.top, PATINA_W, g.height], patina_opacity(wear))))
            })
            .collect()
    }
}

fn block_geometry(layout: &PipelineLayout, origin: f32) -> Vec<BlockGeometry> {
    let fold_layout = layout.fold_layout();
    let mut out: Vec<BlockGeometry> = layout
        .gloss_layout()
        .expanded_blocks()
        .iter()
        .map(|block| BlockGeometry {
            top: origin + fold_layout.expanded_to_screen(block.y0).0.to_f32_px(),
            height: block.height.to_f32_px(),
            folded: false,
        })
        .collect();
    for seg in fold_layout.segments() {
        if let SegmentKind::Fold { start_block, end_block, .. } = seg.kind {
            for g in out.iter_mut().take(end_block + 1).skip(start_block) {
                g.folded = true;
            }
        }
    }
    out
}
