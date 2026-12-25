//! UI Milestone 1 + Milestone 2: the paper-quiet Markdown reader shell with clickable margin and
//! interline glosses.
//!
//! When `apps/reader` launches without `--scene`, this module owns the default surface: a warm
//! paper page, a quiet 40 px top bar (title and reading progress), a 660 px reading column, a
//! proportional right-edge scrollbar, and (in Milestone 2) real Markdown reference/notation glosses
//! driven by the verified `fluid-gloss` fixed-point engine. CI scene labs remain untouched and
//! continue to run through `--scene smoke|fold|gloss|pipeline|saliency`.

pub mod focus;
pub mod fold;
pub mod gloss;
pub mod highlight;
pub mod links;
pub mod markdown;
pub mod metrics;
pub mod open;
#[cfg(test)]
mod parity;
pub mod reload;
pub mod search;
pub mod table;
pub mod wear;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use doc_fold::{FoldEntry, FoldSegment, SegmentKind};
use fluid_gloss::{
    GlossEntry, GlossOp, GlossState, GradientStage, PlacementPreference, UnravelResult,
};
use reader_pipeline::{
    BaseBlockSpan, BaseY, BlockId, Bps, ExpandedY, FoldConfig, FoldId, FoldOp, GlossConfig,
    GlossId, Millis, PipelineConfig, PipelineLayout, PipelineOp, PipelineState,
    ScreenGlossPlacement, ScreenY, SubPx,
};
use rune::{
    Anim, Color, Cursor, Cx, El, Family, InlineAlign, InlineBox, Key, KeyEvent, Link, LinkPaint,
    Live, PointerEvent, ScrollPos, ScrollSpec, Span, SpanBox, Spring, TextCase, TextDecoration, TextStyle, Tx, WakeKey,
    WheelEvent, col,
    el, memo, rich, row, text,
};

use crate::scenes::{ReaderState, SceneId};
use focus::FocusState;
use gloss::{Cue, CueKind, GlossDef, GlossDocument};
use highlight::{HighlightSet, Match, SelectionAction};
use markdown::{Block, BlockKind, parse_markdown};
use open::PendingOpen;
use reload::{PendingReload, Status};
use search::Search;
use wear::WearUi;

/// Bundled default document. Kept at the repository root so it is shared with tooling and docs.
pub const SAMPLE_PAPER: &str = include_str!("../../../../assets/sample_paper.md");

/// Default sans slot for the existing scene labs (kept in the bundled font set).
pub const DEFAULT_SANS_FAMILY: &str = "Inter";
/// Default mono slot, resolving `.mono()` to Source Code Pro.
pub const DEFAULT_MONO_FAMILY: &str = "Source Code Pro";
/// Serif reading face used by the default reader shell.
pub const SERIF_FAMILY: &str = "Source Serif 4";
/// Sans face used by the quiet running header and folio.
pub const HEADER_SANS_FAMILY: &str = "IBM Plex Sans";

/// Font bytes registered through `AppSpec::fonts`. Inter is included so the existing
/// `--scene` labs keep their exact default sans metrics; the reader shell uses Source Serif 4,
/// IBM Plex Sans, and Source Code Pro.
pub const READER_FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/SourceSerif4-Regular.ttf"),
    include_bytes!("../../assets/fonts/SourceSerif4-Medium.ttf"),
    include_bytes!("../../assets/fonts/SourceSerif4-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/SourceSerif4-Italic.ttf"),
    include_bytes!("../../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../../assets/fonts/SourceCodePro-Regular.ttf"),
];

pub const APP_FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    READER_FONTS[0],
    READER_FONTS[1],
    READER_FONTS[2],
    READER_FONTS[3],
    READER_FONTS[4],
    READER_FONTS[5],
];

pub const TOPBAR_H: f32 = 40.0;
pub const COLUMN_W: f32 = 660.0;
#[allow(dead_code)]
pub const WIDE_MIN_WIDTH: f32 = 1060.0;
#[allow(dead_code)]
pub const WIDE_LEFT_FRACTION: f32 = 0.15;
#[allow(dead_code)]
pub const WIDE_LEFT_MIN: f32 = 96.0;
pub const NARROW_PAD_X: f32 = 32.0;
pub const SCROLLBAR_W: f32 = 12.0;
pub const SCROLL_THUMB_W: f32 = 8.0;
pub const RAIL_CLEARANCE: f32 = 16.0;
pub const SCROLL_STEP_PX: f32 = 48.0;
pub const PAGE_FRACTION: f32 = 0.85;
pub const MIN_THUMB_H: f32 = 28.0;
/// Baseline unit of the Bringhurst vertical rhythm.
pub const BASELINE: f32 = 28.0;
/// First block top breathing room when it has no larger top margin of its own.
pub const TOP_BREATHING: f32 = BASELINE;
pub const BOTTOM_PADDING: f32 = 4.0 * BASELINE;
pub const HEADER_TRACKING_EM: f32 = 0.08;
pub const HEADER_FONT_SIZE: f32 = 12.0;
pub const LIST_MARKER_INDENT: f32 = 30.0;
pub const LIST_MARKER_GAP: f32 = 6.0;
/// Indent of one nested list level. It is as wide as the hanging marker, so a nested marker starts
/// on the text axis of the item above it and never reaches the page margin.
pub const LIST_STEP: f32 = LIST_MARKER_INDENT;
/// Side of a task-list checkbox.
const TASK_BOX: f32 = 14.0;
/// Clear space between a quote's hairline and its text.
const QUOTE_PAD: f32 = 26.5;
/// Space between blocks of the same quote.
const QUOTE_GAP: f32 = 14.0;
const RULE_W: f32 = 120.0;

/// Width reserved for the conditional `Esc · Close` top-bar action.
pub const TOP_HINT_W: f32 = 76.0;
/// Fixed line box height for prose inline cue slots (matches body leading).
pub const CUE_LINE_H: f32 = 28.0;
/// Virtual-clock collapse/expand duration for section folds in milliseconds.
pub const FOLD_ANIM_MS: u64 = 180;
/// Collapsed fold-segment height: 12 px breathing above and one 28 px Bringhurst baseline unit
/// below a 40 px spine surface, separating the bar cleanly from the next heading.
pub const FOLD_COLLAPSED_H: f32 = FOLD_SURFACE_BREATH + FOLD_SURFACE_H + FOLD_BOTTOM_BREATH;
/// Height of the editorial fold spine surface itself.
pub const FOLD_SURFACE_H: f32 = 40.0;
/// Vertical breathing inside a folded segment above the spine surface.
pub const FOLD_SURFACE_BREATH: f32 = 12.0;
/// Vertical breathing below the spine surface: one baseline unit of Bringhurst rhythm.
pub const FOLD_BOTTOM_BREATH: f32 = 28.0;
/// Horizontal offset of the quiet heading chevron from the 660 px prose axis.
pub const FOLD_GUTTER_OFFSET: f32 = 20.0;
/// Side of the invisible left-gutter chevron hit target.
pub const FOLD_HIT_SIZE: f32 = 24.0;
/// Gutter strip added left of a collapsible heading so the heading block rect stays unchanged:
/// 20 px offset to the chevron centre plus half of the 24 px invisible hit target.
pub const FOLD_GUTTER_STRIP: f32 = FOLD_GUTTER_OFFSET + FOLD_HIT_SIZE * 0.5;
/// Width reserved for the conditional `Unfold All` top-bar action.
pub const UNFOLD_ALL_W: f32 = 68.0;
/// Width reserved for the always-present `Skim` top-bar toggle.
pub const SKIM_W: f32 = 30.0;
/// Width reserved for the `Focus` top-bar toggle, mounted only while something is highlighted.
pub const FOCUS_W: f32 = 34.0;
/// Selection toolbar metrics.
pub const TOOLBAR_H: f32 = 26.0;
pub const TOOLBAR_PAD_X: f32 = 10.0;
pub const TOOLBAR_GAP: f32 = 6.0;
const TOOLBAR_EDGE: f32 = 8.0;
/// Replaceable poll wake used while reading dwell accumulates.
const DWELL_WAKE: WakeKey = WakeKey::new(0x4D34);
/// Option A hover-peek card metrics.
pub const PEEK_PAD: f32 = 14.0;
pub const PEEK_BODY_SIZE: f32 = 14.0;
pub const PEEK_BODY_LH: f32 = 20.0;
pub const PEEK_HEADER_H: f32 = 16.0;
pub const PEEK_GAP: f32 = 8.0;
pub const PEEK_FOOTER_H: f32 = 16.0;

pub fn paper() -> Color {
    Color::srgb(0xF9F7F2)
}
pub fn ink() -> Color {
    Color::srgb(0x1F1D1A)
}
pub fn secondary_ink() -> Color {
    Color::srgb(0x666057)
}
pub fn hairline() -> Color {
    Color::srgb(0xE6E1D6)
}
pub fn code_bg() -> Color {
    Color::srgb(0xF2EFE9)
}
pub fn code_border() -> Color {
    Color::srgb(0xE5DFD3)
}
pub fn quote_ink() -> Color {
    Color::srgb(0x3D3933)
}
pub fn quote_accent() -> Color {
    Color::srgb(0xD6CFC2)
}
/// Thematic break.
pub fn rule_color() -> Color {
    Color::srgb(0xDCD6CA)
}
/// Outline of an open task checkbox.
pub fn task_outline() -> Color {
    Color::srgb(0xA9A194)
}
pub fn thumb_color() -> Color {
    Color::srgb(0xC8C3B8)
}
pub fn thumb_hover_color() -> Color {
    Color::srgb(0x9E988B)
}
pub fn cue_ink() -> Color {
    Color::srgb(0x5C5449)
}
pub fn accent_ink() -> Color {
    Color::srgb(0x7A4E2D)
}
pub fn card_bg() -> Color {
    Color::srgb(0xF4F1EA)
}
pub fn card_border() -> Color {
    Color::srgb(0xE5DFD3)
}
pub fn card_body_ink() -> Color {
    Color::srgb(0x2A2723)
}
pub fn term_underline() -> Color {
    Color::srgb(0xC8BFB0)
}
/// Resting hairline underline for clickable notation/glossary terms.
pub fn term_cue_underline() -> Color {
    Color::srgb(0xC8C0B2)
}
/// Muted stone ink of the quiet fold chevron at rest.
pub fn fold_glyph_ink() -> Color {
    Color::srgb(0x8C857A)
}
/// Warm recessed paper of the editorial fold spine.
pub fn fold_spine_bg() -> Color {
    Color::srgb(0xF4F1EA)
}
/// Top/bottom hairline rule of the fold spine.
pub fn fold_spine_border() -> Color {
    Color::srgb(0xDFD9CC)
}
/// Slightly warmed spine surface while hovered.
pub fn fold_spine_hover_bg() -> Color {
    Color::srgb(0xEFECE3)
}
/// Deepened spine rule while hovered.
pub fn fold_spine_hover_border() -> Color {
    Color::srgb(0xC8BFB0)
}
/// Option A margin peek card surface, border, and body ink.
pub fn peek_bg() -> Color {
    Color::srgb(0xFAF8F3)
}
pub fn peek_border() -> Color {
    Color::srgb(0xD6CFC2)
}
pub fn peek_body_ink() -> Color {
    Color::srgb(0x4A4740)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadErrorKind {
    NotFound,
    Unreadable,
    Empty,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError {
    pub kind: LoadErrorKind,
    pub path: String,
    pub detail: String,
}

impl LoadError {
    pub fn heading(&self) -> &'static str {
        match self.kind {
            LoadErrorKind::NotFound => "Document not found",
            LoadErrorKind::Unreadable => "Document could not be read",
            LoadErrorKind::Empty => "Document is empty",
        }
    }

    pub fn message(&self) -> String {
        match self.kind {
            LoadErrorKind::NotFound => format!(
                "The file \"{}\" could not be found. Check the path and try again.",
                self.path
            ),
            LoadErrorKind::Unreadable => format!(
                "The file \"{}\" could not be read: {}",
                self.path, self.detail
            ),
            LoadErrorKind::Empty => format!(
                "The file \"{}\" is empty. Add some Markdown text and reopen it.",
                self.path
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollMetrics {
    pub offset_y: f32,
    pub max_y: f32,
    pub viewport_h: f32,
    pub content_h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbGeometry {
    pub height: f32,
    pub offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MarginCardSlot {
    id: GlossId,
    rect: [f32; 4],
}

fn entry_show_text(entry: &GlossEntry) -> bool {
    entry.target_bps.0 > 0 && entry.current_bps.0 >= 10_000
}

fn mix_sig(sig: u64, value: u64) -> u64 {
    (sig ^ value).wrapping_mul(0x1000_0000_01b3)
}

fn gloss_render_signature(state: &GlossState, notice: Option<GlossId>) -> u64 {
    let mut sig: u64 = 0xcbf2_9ce4_8422_2325;
    for entry in state.entries() {
        let show = u64::from(entry_show_text(entry));
        let is_notice = u64::from(notice == Some(entry.id));
        let value = u64::from(entry.id.0) | (show << 32) | (is_notice << 33);
        sig = mix_sig(sig, value);
    }
    sig
}

/// Deterministic margin-lane card placement (document coordinates inside the scrolled content),
/// projected from `PipelineLayout`'s ScreenY margin placements. Shared by the view and by
/// live-rect animation ticks so both agree on every card position, including folds above.
fn margin_card_slots(shell: &ReaderShell, layout: &PipelineLayout) -> Vec<MarginCardSlot> {
    let entries = shell.pipeline.gloss_state().entries();
    if entries.is_empty() {
        return Vec::new();
    }
    let origin = shell
        .gloss_blocks
        .first()
        .map(|b| b.y0.0.to_f32_px())
        .unwrap_or(0.0);
    let mut height_by_id: BTreeMap<u32, f32> = BTreeMap::new();
    for placement in layout.placements() {
        let (id, height) = match *placement {
            ScreenGlossPlacement::Margin { id, height, .. }
            | ScreenGlossPlacement::Interline { id, height, .. }
            | ScreenGlossPlacement::DimOverlay { id, height, .. } => (id, height),
        };
        height_by_id.insert(id.0, height.to_f32_px());
    }
    let mut roots: Vec<(f32, GlossId)> = entries
        .iter()
        .filter(|entry| entry.depth == 0)
        .filter_map(|entry| {
            layout.placements().iter().find_map(|p| match *p {
                ScreenGlossPlacement::Margin { id, y0, .. } if id == entry.id => {
                    Some((origin + y0.0.to_f32_px(), entry.id))
                }
                _ => None,
            })
        })
        .collect();
    roots.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.0.cmp(&b.1.0))
    });

    fn append_children(
        entries: &[GlossEntry],
        height_by_id: &BTreeMap<u32, f32>,
        parent: GlossId,
        slots: &mut Vec<MarginCardSlot>,
        cursor: &mut f32,
    ) {
        let mut children: Vec<(u32, GlossId, u8)> = entries
            .iter()
            .filter(|entry| entry.parent == Some(parent))
            .map(|entry| (entry.id.0, entry.id, entry.depth))
            .collect();
        children.sort_by_key(|child| child.0);
        for (_, child_id, depth) in children {
            let Some(&height) = height_by_id.get(&child_id.0) else {
                continue;
            };
            *cursor += 8.0;
            let y = *cursor;
            let indent = gloss::MARGIN_NESTED_INDENT * f32::from(depth.min(2));
            let w = (gloss::MARGIN_CARD_W - indent).max(60.0);
            slots.push(MarginCardSlot {
                id: child_id,
                rect: [indent, y, w, height],
            });
            *cursor = y + height;
            append_children(entries, height_by_id, child_id, slots, cursor);
        }
    }

    let mut slots = Vec::new();
    let mut cursor = 0.0_f32;
    let mut painted = false;
    for (screen_y0, root_id) in roots {
        let Some(&height) = height_by_id.get(&root_id.0) else {
            continue;
        };
        let min_y = if painted { cursor + 12.0 } else { 0.0 };
        let y = screen_y0.max(min_y);
        slots.push(MarginCardSlot {
            id: root_id,
            rect: [0.0, y, gloss::MARGIN_CARD_W, height],
        });
        cursor = y + height;
        painted = true;
        append_children(entries, &height_by_id, root_id, &mut slots, &mut cursor);
    }
    slots
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnGeometry {
    pub wide: bool,
    pub page_pad: f32,
    pub column_w: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollCommand {
    Relative(f32),
    Top,
    Bottom,
}

#[allow(dead_code)]
pub fn is_wide_width(win_w: f32) -> bool {
    win_w.is_finite() && win_w >= WIDE_MIN_WIDTH
}

/// Column geometry for a viewport width.
///
/// Wide (`>= 1060 px`): the asymmetric book-page canon — a 660 px measure set at a comfortable
/// left breathing margin (15% of the page, at least 96 px) with the generous remainder held on
/// the right for future marginalia and the scrollbar rail. Narrow: the available width minus
/// 32 px on each side, capped at 660 px and centered, staying clear of the 12 px rail down to
/// 520 px.
#[allow(dead_code)]
pub fn column_geometry(win_w: f32) -> ColumnGeometry {
    let w = if win_w.is_finite() { win_w.max(0.0) } else { 0.0 };
    if is_wide_width(w) {
        let page_pad = (w * WIDE_LEFT_FRACTION).max(WIDE_LEFT_MIN);
        ColumnGeometry {
            wide: true,
            page_pad,
            column_w: COLUMN_W,
        }
    } else {
        let available = (w - 2.0 * NARROW_PAD_X).max(0.0);
        let rail_x = (w - SCROLLBAR_W).max(0.0);
        let rail_bounded = (rail_x - RAIL_CLEARANCE - NARROW_PAD_X).max(0.0);
        let column_w = available.min(rail_bounded).min(COLUMN_W);
        let page_pad = ((w - column_w) * 0.5).max(0.0);
        ColumnGeometry {
            wide: false,
            page_pad,
            column_w,
        }
    }
}

/// UI Milestone 2 reader column geometry: the `1120 px` wide-margin breakpoint with a left
/// breathing margin easing from `64 px` to `192 px`, and M1-identical centered narrow columns
/// below `1120 px`.
pub fn reader_column_geometry(win_w: f32) -> ColumnGeometry {
    let w = if win_w.is_finite() { win_w.max(0.0) } else { 0.0 };
    if gloss::is_margin_mode(w) {
        ColumnGeometry {
            wide: true,
            page_pad: gloss::margin_left(w),
            column_w: COLUMN_W,
        }
    } else {
        let available = (w - 2.0 * NARROW_PAD_X).max(0.0);
        let rail_x = (w - SCROLLBAR_W).max(0.0);
        let rail_bounded = (rail_x - RAIL_CLEARANCE - NARROW_PAD_X).max(0.0);
        let column_w = available.min(rail_bounded).min(COLUMN_W);
        let page_pad = ((w - column_w) * 0.5).max(0.0);
        ColumnGeometry {
            wide: false,
            page_pad,
            column_w,
        }
    }
}

/// Effective `fluid-gloss` configuration for the current viewport mode.
pub fn gloss_config(margin_mode: bool) -> GlossConfig {
    GlossConfig {
        margin_width: if margin_mode {
            SubPx::from_px(gloss::MARGIN_CARD_W as i32)
        } else {
            SubPx::from_px(160)
        },
        min_margin_width: SubPx::from_px(gloss::MARGIN_CARD_W as i32),
        margin_gap: SubPx::from_px(12),
        interline_pad: SubPx::from_px(gloss::INTERLINE_PAD_PX as i32),
        // Root glosses always keep their margin lane in wide mode; they stack instead of
        // drifting into the prose column.
        max_margin_drift: SubPx::from_px(4096),
        anim_duration: Millis(gloss::GLOSS_ANIM_MS),
    }
}

/// `doc-fold` configuration: one calm collapsed spine (80 px segment: 40 px surface, 12 px
/// breathing above, and a 28 px baseline unit below) per folded section, independent of length.
pub fn fold_config() -> FoldConfig {
    FoldConfig {
        viewport_height: SubPx::from_px(1_000_000),
        min_fold_h: SubPx::from_px(FOLD_COLLAPSED_H as i32),
        page_thickness: SubPx(0),
        max_visual_pages: 1,
        overflow_cap_h: SubPx(0),
        anim_duration: Millis(FOLD_ANIM_MS),
    }
}

/// Composed `reader-pipeline` configuration for the reader shell.
pub fn pipeline_config(margin_mode: bool) -> PipelineConfig {
    PipelineConfig {
        gloss: gloss_config(margin_mode),
        fold: fold_config(),
        anchor: highlight::anchor_config(),
        ..PipelineConfig::default()
    }
}

/// Space between a table's last rule and a gloss opened from inside it. Part of the table's own
/// bottom margin, so nothing below moves.
const TABLE_GLOSS_GAP: f32 = 10.0;

/// Vertical margins `(top, bottom)` in points for a block, before adjacent-margin collapsing.
pub fn block_margins(kind: &BlockKind) -> (f32, f32) {
    match kind {
        BlockKind::Heading(1) => (42.0, 28.0),
        BlockKind::Heading(2) => (49.0, 14.0),
        BlockKind::Heading(3) => (35.0, 10.0),
        BlockKind::Heading(4) => (28.0, 8.0),
        BlockKind::Heading(_) => (24.0, 6.0),
        BlockKind::Paragraph => (0.0, 14.0),
        BlockKind::Quote => (28.0, 28.0),
        BlockKind::ListItem { .. } => (0.0, 6.0),
        BlockKind::Code | BlockKind::Source => (0.0, 14.0),
        BlockKind::Table(_) => (14.0, 24.0),
        BlockKind::Rule => (28.0, 28.0),
    }
}

/// Advance width of a list marker in the bundled Source Serif 4 Regular face at 18 px.
/// The metrics come from the font's hmtx table: bullet 305, period 301, digits 510 units/1000.
fn marker_advance_px(marker: &str) -> f32 {
    let units: f32 = marker
        .chars()
        .map(|c| match c {
            '•' => 305.0,
            '.' => 301.0,
            '–' => 500.0,
            '0'..='9' => 510.0,
            _ => 510.0,
        })
        .sum();
    units * 18.0 / 1000.0
}

fn serif_font(size: f32, weight: f32, line_height: f32) -> TextStyle {
    TextStyle::new(size, weight)
        .family(Family::Named(SERIF_FAMILY))
        .lh(line_height)
}

fn header_sans_font(weight: f32, line_height: f32) -> TextStyle {
    TextStyle::new(HEADER_FONT_SIZE, weight)
        .family(Family::Named(HEADER_SANS_FAMILY))
        .lh(line_height)
}

pub fn clamp_scroll(offset: f32, max_scroll: f32) -> f32 {
    let max = if max_scroll.is_finite() {
        max_scroll.max(0.0)
    } else {
        0.0
    };
    if !offset.is_finite() {
        return 0.0;
    }
    offset.clamp(0.0, max)
}

pub fn progress_percent(offset: f32, max_scroll: f32) -> u32 {
    let max = if max_scroll.is_finite() {
        max_scroll.max(0.0)
    } else {
        0.0
    };
    if max <= 0.0 || !offset.is_finite() {
        return 0;
    }
    let ratio = (offset / max).clamp(0.0, 1.0);
    (ratio * 100.0).round().clamp(0.0, 100.0) as u32
}

pub fn thumb_geometry(offset: f32, max_scroll: f32, viewport_h: f32, track_h: f32) -> ThumbGeometry {
    let track = if track_h.is_finite() {
        track_h.max(0.0)
    } else {
        0.0
    };
    if track <= 0.0 {
        return ThumbGeometry {
            height: 0.0,
            offset: 0.0,
        };
    }
    let max = if max_scroll.is_finite() {
        max_scroll.max(0.0)
    } else {
        0.0
    };
    if max <= 0.0 {
        return ThumbGeometry {
            height: track,
            offset: 0.0,
        };
    }
    let vp = if viewport_h.is_finite() {
        viewport_h.max(0.0)
    } else {
        0.0
    };
    let content_h = max + vp;
    let raw_h = if content_h > 0.0 {
        track * (vp / content_h)
    } else {
        track
    };
    let height = raw_h.clamp(MIN_THUMB_H.min(track), track);
    let ratio = (clamp_scroll(offset, max) / max).clamp(0.0, 1.0);
    let offset_y = ratio * (track - height);
    ThumbGeometry {
        height,
        offset: offset_y,
    }
}

pub fn scroll_command_for_key(key: &Key, viewport_h: f32) -> Option<ScrollCommand> {
    let vp = if viewport_h.is_finite() && viewport_h > 0.0 {
        viewport_h
    } else {
        0.0
    };
    match key {
        Key::Down => Some(ScrollCommand::Relative(SCROLL_STEP_PX)),
        Key::Up => Some(ScrollCommand::Relative(-SCROLL_STEP_PX)),
        Key::PageDown => Some(ScrollCommand::Relative(vp * PAGE_FRACTION)),
        Key::PageUp => Some(ScrollCommand::Relative(-vp * PAGE_FRACTION)),
        Key::Home => Some(ScrollCommand::Top),
        Key::End => Some(ScrollCommand::Bottom),
        Key::Text(k) if k == "j" => Some(ScrollCommand::Relative(SCROLL_STEP_PX)),
        Key::Text(k) if k == "k" => Some(ScrollCommand::Relative(-SCROLL_STEP_PX)),
        Key::Text(k) if k == " " => Some(ScrollCommand::Relative(vp * PAGE_FRACTION)),
        _ => None,
    }
}

/// Per-reader counters used by the Layer 1 performance regression tests.
#[derive(Default)]
pub struct GlossPerf {
    pub view_calls: Cell<u32>,
    pub poll_changed: Cell<u32>,
    pub gloss_steps: Cell<u32>,
    pub gloss_step_ticks: Cell<u32>,
    pub fold_step_ticks: Cell<u32>,
    pub gloss_layouts: Cell<u32>,
    pub fold_layouts: Cell<u32>,
    pub live_syncs: Cell<u32>,
    pub block_layout_cb: Cell<u32>,
    pub measure_commits: Cell<u32>,
    pub block_builds: Cell<u32>,
    pub card_builds: Cell<u32>,
    pub spine_builds: Cell<u32>,
    /// Skim fade ticks, block `Live` opacity writes, and wear geometry publications.
    pub wear_step_ticks: Cell<u32>,
    pub opacity_publishes: Cell<u32>,
    pub wear_publishes: Cell<u32>,
    pub click_ns: Cell<u64>,
    pub view_ns: Cell<u64>,
}

impl GlossPerf {
    fn record_click(&self, started: Instant) {
        let ns = started.elapsed().as_nanos() as u64;
        self.click_ns.set(self.click_ns.get().saturating_add(ns));
    }

    #[allow(dead_code)]
    fn reset(&self) {
        self.view_calls.set(0);
        self.poll_changed.set(0);
        self.gloss_steps.set(0);
        self.gloss_step_ticks.set(0);
        self.fold_step_ticks.set(0);
        self.gloss_layouts.set(0);
        self.fold_layouts.set(0);
        self.live_syncs.set(0);
        self.block_layout_cb.set(0);
        self.measure_commits.set(0);
        self.block_builds.set(0);
        self.card_builds.set(0);
        self.spine_builds.set(0);
        self.wear_step_ticks.set(0);
        self.opacity_publishes.set(0);
        self.wear_publishes.set(0);
        self.click_ns.set(0);
        self.view_ns.set(0);
    }
}

pub struct ReaderShell {
    pub blocks: Vec<Block>,
    pub title: String,
    pub error: Option<LoadError>,
    pub scroll_y: f32,
    pub last_metrics: ScrollMetrics,
    pub metrics: Rc<Cell<ScrollMetrics>>,
    /// True when `block 0` is an H1: the running title stays suppressed until it scrolls past.
    pub leading_h1: bool,
    /// Document-space bottom of the opening H1 (window y + scroll offset), measured by layout.
    pub h1_bottom_doc: f32,
    /// Parsed references, notation/glossary entries, and prose-only cues per block.
    pub gloss_doc: GlossDocument,
    /// Verified composed fixed-point pipeline (`crates/reader-pipeline`):
    /// BaseY -> ExpandedY -> ScreenY scroll projection for glosses, folds, wear, and anchors.
    pub pipeline: PipelineState,
    /// Measured base block spans fed into `reader-pipeline` (document-load / width-change only).
    pub gloss_blocks: Vec<BaseBlockSpan>,
    pub measured_width: f32,
    pub pending_measure_width: f32,
    pub pending_measures: Vec<Option<(f32, f32)>>,
    pub measure_sync_pending: bool,
    /// Last viewport width observed by the view (read by poll for resize refresh).
    pub view_width: Cell<f32>,
    pub gloss_refresh_width: f32,
    pub gloss_last_t_sec: Option<f64>,
    /// Card that most recently hit `MAX_UNRAVEL_DEPTH`; renders a subtle `Depth limit` note.
    pub depth_limit_notice: Option<GlossId>,
    /// Per-gloss live height (narrow interline cards) and live rect (wide margin cards). Driven
    /// by `fluid-gloss`'s virtual clock on every tick without rebuilding the Rune view.
    pub gloss_live_height: BTreeMap<u32, Live<f32>>,
    pub gloss_live_rect: BTreeMap<u32, Live<[f32; 4]>>,
    /// Hash of the last rendered gloss structure/content-visibility signature.
    pub gloss_last_sig: u64,
    /// Collapsible section ranges (`H2`/`H3` with body) extracted at document load.
    pub sections: Vec<fold::SectionRange>,
    /// Per-fold live height bindings (`doc-fold` segment `screen_h` in px), animated by the
    /// virtual clock on every tick without rebuilding the Rune view.
    pub fold_live_height: BTreeMap<u32, Live<f32>>,
    /// Fold id currently hovered for the Option A zero-shift margin peek.
    pub hovered_spine: Option<u32>,
    /// Collapsible heading index whose left-gutter toggle is directly hovered.
    pub hovered_toggle: Option<usize>,
    /// Whether the conditional top-bar `Unfold All` action is directly hovered.
    pub hovered_unfold_all: bool,
    /// Structural fold signature used to detect folds pruned after an unfold animation.
    pub fold_last_sig: u64,
    /// Skim Mode and live read-wear presentation state.
    pub wear: WearUi,
    /// Highlights, kept for this session and re-anchored on reload.
    pub highlights: HighlightSet,
    /// Set while a released selection offers its toolbar.
    pub selection_toolbar: Option<SelectionAction>,
    pub focus: Option<FocusState>,
    /// The open file and its text as last read. `None` for the bundled sample.
    pub source_path: Option<PathBuf>,
    pub source_text: String,
    /// Counts reloads. Part of every document-dependent `memo` key.
    pub generation: u64,
    pub pending_reload: Option<PendingReload>,
    pub status: Option<Status>,
    /// Where the link under the pointer leads.
    pub link_preview: Option<String>,
    /// Block a followed anchor glides to, once the page has been drawn unfolded.
    pub pending_jump: Option<links::Jump>,
    /// The search slip and its matches, while it is open.
    pub search: Option<Search>,
    /// File the reader is asked about, because opening it would discard highlights.
    pub pending_open: Option<PendingOpen>,
    /// Anchor to go to once a newly opened file has been measured.
    pub pending_anchor: Option<String>,
    /// Instrumentation for the Layer 1 performance regression tests.
    pub perf: GlossPerf,
}

fn fold_structure_signature(folds: &[FoldEntry]) -> u64 {
    let mut sig: u64 = 0xcbf2_9ce4_8422_2325;
    for fold in folds {
        let value = u64::from(fold.id.0)
            | ((fold.start_block as u64) << 32)
            | ((fold.end_block as u64) << 48);
        sig = mix_sig(sig, value);
    }
    sig
}

/// Effective top margin (after adjacent-margin collapsing) and bottom margin for every block in
/// document order. Used by both the folded and unfolded flow so block rects stay identical.
fn block_margin_sequence(blocks: &[Block]) -> Vec<(f32, f32)> {
    let mut out = Vec::with_capacity(blocks.len());
    let mut prev_bottom = 0.0_f32;
    for (idx, block) in blocks.iter().enumerate() {
        let next = blocks.get(idx + 1);
        let (mut top, mut bottom) = if block.quotes.is_empty() {
            inner_margins(block)
        } else {
            block_margins(&BlockKind::Quote)
        };
        if block.quotes.is_empty()
            && matches!(&block.kind, BlockKind::ListItem { .. })
            && !matches!(next.map(|next| &next.kind), Some(BlockKind::ListItem { .. }))
        {
            bottom = 14.0;
        }
        // Inside one quote the space between blocks is part of the quote; see `quote_lead`.
        if idx > 0 && shared_quotes(&blocks[idx - 1], block) > 0 {
            top = 0.0;
        }
        if next.is_some_and(|next| shared_quotes(block, next) > 0) {
            bottom = 0.0;
        }
        let effective_top = if idx == 0 {
            top.max(TOP_BREATHING)
        } else {
            (top - prev_bottom).max(0.0)
        };
        out.push((effective_top, bottom));
        prev_bottom = bottom;
    }
    out
}

/// Margins of a block by its own kind. Headings inside quotes and lists open no section, so they
/// keep close to what surrounds them.
fn inner_margins(block: &Block) -> (f32, f32) {
    match block.kind {
        BlockKind::Heading(_) if block.nested => (14.0, 6.0),
        BlockKind::Quote => (0.0, QUOTE_GAP),
        ref kind => block_margins(kind),
    }
}

/// How many quotes, from the outermost, two neighbouring blocks have in common.
fn shared_quotes(a: &Block, b: &Block) -> usize {
    a.quotes.iter().zip(&b.quotes).take_while(|(a, b)| a.id == b.id).count()
}

/// For a block that goes on with the quote above it: how many quotes it shares, and the space
/// between the two. That space is padding inside the shared quotes, so their hairlines run
/// through it unbroken.
fn quote_lead(blocks: &[Block], idx: usize) -> (usize, f32) {
    let Some((prev, block)) = idx.checked_sub(1).and_then(|p| blocks.get(p)).zip(blocks.get(idx)) else {
        return (0, 0.0);
    };
    let shared = shared_quotes(prev, block);
    if shared == 0 {
        return (0, 0.0);
    }
    let is_item = |b: &Block| matches!(b.kind, BlockKind::ListItem { .. });
    let gap = if is_item(prev) && is_item(block) && prev.quotes.len() == block.quotes.len() {
        block_margins(&block.kind).1
    } else {
        inner_margins(prev).1.max(inner_margins(block).0).clamp(6.0, BASELINE)
    };
    // An item is followed by more than its own small margin once the list ends.
    let gap = if is_item(prev) && !is_item(block) { gap.max(QUOTE_GAP) } else { gap };
    (shared, gap)
}

/// Whether the uppercase running title should be shown for the current scroll state.
///
/// Documents without a leading H1 show it from offset 0. With a leading H1, it is suppressed
/// while any part of the H1 is still visible below the 40 px top bar and revealed once the H1's
/// bottom edge has scrolled to or above the top bar.
pub fn running_title_visible(leading_h1: bool, scroll_y: f32, h1_bottom_doc: f32) -> bool {
    if !leading_h1 {
        return true;
    }
    if !h1_bottom_doc.is_finite() || h1_bottom_doc <= 0.0 {
        return false;
    }
    let s = if scroll_y.is_finite() {
        scroll_y.max(0.0)
    } else {
        0.0
    };
    s + TOPBAR_H >= h1_bottom_doc - 0.01
}

impl Default for ReaderShell {
    fn default() -> Self {
        Self::bundled()
    }
}

impl ReaderShell {
    pub fn bundled() -> Self {
        Self::from_source(SAMPLE_PAPER, "sample_paper.md")
    }

    fn with_error(error: LoadError) -> Self {
        Self {
            blocks: Vec::new(),
            title: "Jenson Reader".to_string(),
            error: Some(error),
            scroll_y: 0.0,
            last_metrics: ScrollMetrics::default(),
            metrics: Rc::new(Cell::new(ScrollMetrics::default())),
            leading_h1: false,
            h1_bottom_doc: 0.0,
            gloss_doc: GlossDocument::default(),
            pipeline: PipelineState::default(),
            gloss_blocks: Vec::new(),
            measured_width: 0.0,
            pending_measure_width: 0.0,
            pending_measures: Vec::new(),
            measure_sync_pending: false,
            view_width: Cell::new(0.0),
            gloss_refresh_width: 0.0,
            gloss_last_t_sec: None,
            depth_limit_notice: None,
            gloss_live_height: BTreeMap::new(),
            gloss_live_rect: BTreeMap::new(),
            gloss_last_sig: 0,
            sections: Vec::new(),
            fold_live_height: BTreeMap::new(),
            hovered_spine: None,
            hovered_toggle: None,
            hovered_unfold_all: false,
            fold_last_sig: fold_structure_signature(&[]),
            wear: WearUi::default(),
            highlights: HighlightSet::default(),
            selection_toolbar: None,
            focus: None,
            source_path: None,
            source_text: String::new(),
            generation: 0,
            pending_reload: None,
            status: None,
            link_preview: None,
            pending_jump: None,
            search: None,
            pending_open: None,
            pending_anchor: None,
            perf: GlossPerf::default(),
        }
    }

    fn fallback_title(name: &str) -> String {
        let trimmed = name.trim_end_matches(['/', '\\']);
        let file = trimmed
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled");
        file.to_string()
    }

    pub fn from_source(source: &str, name: &str) -> Self {
        if source.trim().is_empty() {
            return Self::with_error(LoadError {
                kind: LoadErrorKind::Empty,
                path: name.to_string(),
                detail: "the file contains only whitespace".to_string(),
            });
        }
        let body_source = gloss::strip_footnote_definition_lines(source);
        let blocks = parse_markdown(&body_source);
        if blocks.iter().all(|b| b.kind == BlockKind::Rule) {
            return Self::with_error(LoadError {
                kind: LoadErrorKind::Empty,
                path: name.to_string(),
                detail: "no readable Markdown blocks were found".to_string(),
            });
        }
        let gloss_doc = gloss::parse_gloss_document(source, &blocks);
        let mut gloss_live_height = BTreeMap::new();
        let mut gloss_live_rect = BTreeMap::new();
        for def in &gloss_doc.defs {
            gloss_live_height.insert(def.id.0, Live::new(0.0));
            gloss_live_rect.insert(def.id.0, Live::new([0.0_f32; 4]));
        }
        let title = blocks
            .iter()
            .find_map(|block| (block.heading_level() == Some(1)).then(|| block.label.clone()))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| Self::fallback_title(name));
        let leading_h1 = blocks.first().and_then(Block::heading_level) == Some(1);
        let pipeline = PipelineState::new(blocks.len(), wear::wear_config());
        let wear = WearUi::new(&blocks, &gloss_doc);
        let sections = fold::extract_section_ranges(&blocks);
        let fold_last_sig = fold_structure_signature(pipeline.fold_state().folds());
        Self {
            blocks,
            title,
            error: None,
            scroll_y: 0.0,
            last_metrics: ScrollMetrics::default(),
            metrics: Rc::new(Cell::new(ScrollMetrics::default())),
            leading_h1,
            h1_bottom_doc: 0.0,
            gloss_doc,
            pipeline,
            gloss_blocks: Vec::new(),
            measured_width: 0.0,
            pending_measure_width: 0.0,
            pending_measures: Vec::new(),
            measure_sync_pending: false,
            view_width: Cell::new(0.0),
            gloss_refresh_width: 0.0,
            gloss_last_t_sec: None,
            depth_limit_notice: None,
            gloss_live_height,
            gloss_live_rect,
            gloss_last_sig: 0,
            sections,
            fold_live_height: BTreeMap::new(),
            hovered_spine: None,
            hovered_toggle: None,
            hovered_unfold_all: false,
            fold_last_sig,
            wear,
            highlights: HighlightSet::default(),
            selection_toolbar: None,
            focus: None,
            source_path: None,
            source_text: source.to_string(),
            generation: 0,
            pending_reload: None,
            status: None,
            link_preview: None,
            pending_jump: None,
            search: None,
            pending_open: None,
            pending_anchor: None,
            perf: GlossPerf::default(),
        }
    }

    fn from_io_error(display: String, err: &std::io::Error) -> Self {
        let kind = if err.kind() == std::io::ErrorKind::NotFound {
            LoadErrorKind::NotFound
        } else {
            LoadErrorKind::Unreadable
        };
        Self::with_error(LoadError {
            kind,
            path: display,
            detail: err.to_string(),
        })
    }

    pub fn from_path(path: &Path) -> Self {
        // A file dialog may change the working directory; `R` and relative links must not notice.
        let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let display = path.display().to_string();
        match std::fs::read_to_string(path) {
            Ok(source) => Self {
                source_path: Some(full),
                ..Self::from_source(&source, &display)
            },
            Err(err) => Self::from_io_error(display, &err),
        }
    }

    /// Loads the first positional argument Rune left in `extra_args`, or the bundled sample.
    pub fn from_extra_args() -> Self {
        let args = rune::extra_args();
        if let Some(arg) = args
            .iter()
            .find(|a| !a.is_empty() && !a.starts_with('-'))
        {
            Self::from_path(Path::new(arg))
        } else {
            Self::bundled()
        }
    }

    /// Records the opening H1's document-space bottom from its laid-out window rect.
    pub fn record_h1_layout(&mut self, rect: [f32; 4]) {
        if !self.leading_h1 {
            return;
        }
        let bottom = rect[1] + rect[3] + self.scroll_y;
        if bottom.is_finite() && (bottom - self.h1_bottom_doc).abs() > 0.5 {
            self.h1_bottom_doc = bottom;
        }
    }

    fn current_gloss_width(&self) -> f32 {
        let w = self.view_width.get();
        if w.is_finite() && w > 0.0 {
            w
        } else {
            1280.0
        }
    }

    /// Records one block's Rune-measured rect. Measurements are accepted strictly for the
    /// current viewport width (document load or viewport-width change), never on mid-scroll moves.
    pub fn record_block_layout(&mut self, idx: usize, rect: [f32; 4]) {
        if self.error.is_some() || idx >= self.blocks.len() {
            return;
        }
        let width = self.view_width.get();
        if !width.is_finite() || width <= 0.0 {
            return;
        }
        if self.gloss_blocks.len() == self.blocks.len()
            && (self.measured_width - width).abs() < 0.01
            && self.pending_measure_width == 0.0
        {
            return;
        }
        self.perf.block_layout_cb.set(self.perf.block_layout_cb.get() + 1);
        if (self.pending_measure_width - width).abs() > 0.01
            || self.pending_measures.len() != self.blocks.len()
        {
            self.pending_measure_width = width;
            self.pending_measures = vec![None; self.blocks.len()];
        }
        let top_doc = rect[1] + self.scroll_y - TOPBAR_H;
        let height = rect[3];
        if top_doc.is_finite() && height.is_finite() {
            self.pending_measures[idx] = Some((top_doc, height.max(0.0)));
        }
        if self.pending_measures.iter().all(|m| m.is_some()) {
            let mut spans = Vec::with_capacity(self.blocks.len());
            // A reload can lay the page out before its clamped scroll offset is known here. The
            // first block always starts at its own margin, which gives the offset away.
            let first = self.pending_measures[0].map_or(0.0, |m| m.0);
            let expected = block_margin_sequence(&self.blocks).first().map_or(0.0, |m| m.0);
            let drift = if (first - expected).abs() > 0.5 { first - expected } else { 0.0 };
            for (i, measure) in self.pending_measures.iter().enumerate() {
                if let Some((top, h)) = *measure {
                    spans.push(BaseBlockSpan::new(
                        BlockId(i as u32),
                        BaseY(gloss::subpx_from_px((top - drift).max(0.0))),
                        gloss::subpx_from_px(h),
                    ));
                }
            }
            if spans.len() == self.blocks.len() {
                self.gloss_blocks = spans;
                self.measured_width = width;
                self.pending_measure_width = 0.0;
                self.pending_measures.clear();
                self.measure_sync_pending = true;
                self.perf.measure_commits.set(self.perf.measure_commits.get() + 1);
            }
        }
    }

    /// Applies `reader-pipeline`'s anchor-preserving `scroll_delta` when it is non-zero, keeping
    /// the stationary anchor block stable across gloss and fold commits.
    fn apply_pipeline_scroll_delta(&mut self, delta: SubPx, tx: &mut Tx) {
        let px = delta.to_f32_px();
        if !px.is_finite() || px.abs() < 0.01 {
            return;
        }
        let max = self.metrics.get().max_y.max(0.0);
        let next = clamp_scroll(self.scroll_y + px, max);
        self.scroll_y = next;
        tx.scroll_to_instant("reader:viewport", 0.0, next);
    }

    /// Visual open state used by cue styling and memo versions. True as soon as the gloss is
    /// opened (target > 0) so the cue accent changes on the click frame and stays stable through
    /// the virtual-clock open animation; false once closing starts.
    pub fn gloss_is_open(&self, id: GlossId) -> bool {
        self.pipeline
            .gloss_state()
            .entry(id)
            .is_some_and(|entry| entry.target_bps.0 > 0)
    }

    pub fn has_glosses(&self) -> bool {
        self.pipeline
            .gloss_state()
            .entries()
            .iter()
            .any(|entry| entry.current_bps.0 > 0 || entry.target_bps.0 > 0)
    }

    /// Publishes the composed `reader-pipeline` layout into the Live bindings: per-fold spine
    /// heights (`Live<f32>`) and per-gloss heights/rects (`Live<f32>` / `Live<[f32; 4]>`).
    /// Called on every virtual-clock tick so fold collapse/expand, ScreenY card positions, and
    /// gloss animations update in place without rebuilding the Rune view.
    fn sync_pipeline_live_values(&mut self) {
        if self.gloss_blocks.is_empty() {
            return;
        }
        let win_w = self.current_gloss_width();
        let margin_mode = gloss::is_margin_mode(win_w);
        let cfg = pipeline_config(margin_mode);
        self.perf
            .fold_layouts
            .set(self.perf.fold_layouts.get() + 1);
        self.perf
            .live_syncs
            .set(self.perf.live_syncs.get() + 1);
        self.publish_wear_geometry();
        let layout = self.pipeline.layout(&self.gloss_blocks, &cfg);

        let mut active_folds: Vec<u32> = Vec::new();
        for seg in layout.fold_layout().segments() {
            if let SegmentKind::Fold { id, .. } = seg.kind {
                active_folds.push(id.0);
                let px = seg.screen_h.to_f32_px();
                if let Some(live) = self.fold_live_height.get(&id.0) {
                    if (live.get() - px).abs() > 0.01 {
                        live.set(px);
                    }
                } else {
                    self.fold_live_height.insert(id.0, Live::new(px));
                }
            }
        }
        self.fold_live_height.retain(|id, _| active_folds.contains(id));

        if self.pipeline.gloss_state().entries().is_empty() {
            return;
        }
        if margin_mode {
            for slot in margin_card_slots(self, &layout) {
                if let Some(live) = self.gloss_live_rect.get(&slot.id.0) {
                    let current = live.get();
                    let target = slot.rect;
                    let changed = (0..4).any(|i| (current[i] - target[i]).abs() > 0.01);
                    if changed {
                        live.set(target);
                    }
                }
            }
        } else {
            for placement in layout.placements() {
                if let ScreenGlossPlacement::Interline { id, height, .. } = *placement
                    && let Some(live) = self.gloss_live_height.get(&id.0)
                {
                    let target = height.to_f32_px();
                    if (live.get() - target).abs() > 0.01 {
                        live.set(target);
                    }
                }
            }
        }
    }

    fn apply_entry_content_height(
        &mut self,
        cfg: &PipelineConfig,
        entry: GlossEntry,
        new_height: SubPx,
    ) -> bool {
        if entry.content_height == new_height {
            return false;
        }
        let op = GlossOp::Open {
            id: entry.id,
            anchor_block: entry.anchor_block,
            parent: entry.parent,
            stage: entry.stage,
            content_height: new_height,
            preference: entry.preference,
        };
        let _ = self.pipeline.commit(
            &self.gloss_blocks,
            cfg,
            PipelineOp::Gloss(op),
            None,
        );
        self.sync_pipeline_live_values();
        true
    }

    /// Recomputes open card heights for a new viewport width/mode (layout-width changes only).
    fn refresh_gloss_content_heights(&mut self, win_w: f32) -> bool {
        if self.pipeline.gloss_state().entries().is_empty() {
            return false;
        }
        let margin_mode = gloss::is_margin_mode(win_w);
        let column_w = reader_column_geometry(win_w).column_w;
        let cfg = pipeline_config(margin_mode);
        let entries: Vec<GlossEntry> = self.pipeline.gloss_state().entries().to_vec();
        let mut changed = false;
        for entry in entries {
            if entry.is_closing() {
                continue;
            }
            let Some(def) = self.gloss_doc.def(entry.id).cloned() else {
                continue;
            };
            let notice = self.depth_limit_notice == Some(entry.id);
            let new_h = gloss::content_height_for(
                &def,
                margin_mode,
                column_w,
                entry.depth,
                notice,
            );
            if self.apply_entry_content_height(&cfg, entry, new_h) {
                changed = true;
            }
        }
        if changed {
            self.sync_pipeline_live_values();
        }
        changed
    }

    fn clear_depth_notice(&mut self, cfg: &PipelineConfig, win_w: f32) {
        let Some(id) = self.depth_limit_notice.take() else {
            return;
        };
        let Some(entry) = self.pipeline.gloss_state().entry(id).copied() else {
            return;
        };
        if entry.is_closing() {
            return;
        }
        let Some(def) = self.gloss_doc.def(id).cloned() else {
            return;
        };
        let margin_mode = gloss::is_margin_mode(win_w);
        let column_w = reader_column_geometry(win_w).column_w;
        let new_h = gloss::content_height_for(&def, margin_mode, column_w, entry.depth, false);
        self.apply_entry_content_height(cfg, entry, new_h);
    }

    /// Clicking a document inline cue toggles its gloss, or re-anchors it when clicked from a
    /// different paragraph.
    pub fn toggle_cue(&mut self, block_idx: usize, gloss_id: GlossId, tx: &mut Tx) {
        let click_t0 = Instant::now();
        let win_w = self.current_gloss_width();
        let margin_mode = gloss::is_margin_mode(win_w);
        let column_w = reader_column_geometry(win_w).column_w;
        let cfg = pipeline_config(margin_mode);
        self.clear_depth_notice(&cfg, win_w);
        let Some(def) = self.gloss_doc.def(gloss_id).cloned() else {
            return;
        };
        let existing = self.pipeline.gloss_state().entry(gloss_id).copied();
        if let Some(entry) = existing
            && !entry.is_closing()
            && entry.parent.is_none()
            && entry.anchor_block == block_idx
        {
            let _ = self.pipeline.commit(
                &self.gloss_blocks,
                &cfg,
                PipelineOp::Gloss(GlossOp::Close(gloss_id)),
                None,
            );
            self.sync_pipeline_live_values();
            tx.instant();
            return;
        }
        let content_h = gloss::content_height_for(&def, margin_mode, column_w, 0, false);
        let op = GlossOp::Open {
            id: gloss_id,
            anchor_block: block_idx,
            parent: None,
            stage: GradientStage::Excerpt,
            content_height: content_h,
            preference: PlacementPreference::Auto,
        };
        let result = self.pipeline.commit(
            &self.gloss_blocks,
            &cfg,
            PipelineOp::Gloss(op),
            Some(BlockId(block_idx as u32)),
        );
        if result.gloss_result == Some(UnravelResult::Applied) {
            self.sync_pipeline_live_values();
            self.apply_pipeline_scroll_delta(result.scroll_delta, tx);
            tx.instant();
        }
        self.perf.record_click(click_t0);
    }

    /// Clicking a nested citation cue inside an open card unravels a 2nd-degree gloss or shows a
    /// subtle `Depth limit` note when `fluid-gloss` reaches `MAX_UNRAVEL_DEPTH`.
    pub fn open_nested_cue(&mut self, parent_id: GlossId, child_id: GlossId, tx: &mut Tx) {
        let click_t0 = Instant::now();
        let win_w = self.current_gloss_width();
        let margin_mode = gloss::is_margin_mode(win_w);
        let column_w = reader_column_geometry(win_w).column_w;
        let cfg = pipeline_config(margin_mode);
        self.clear_depth_notice(&cfg, win_w);
        let Some(parent) = self.pipeline.gloss_state().entry(parent_id).copied() else {
            return;
        };
        if parent.is_closing() {
            return;
        }
        let Some(child_def) = self.gloss_doc.def(child_id).cloned() else {
            return;
        };
        if let Some(existing) = self.pipeline.gloss_state().entry(child_id).copied()
            && !existing.is_closing()
            && existing.parent == Some(parent_id)
        {
            let _ = self.pipeline.commit(
                &self.gloss_blocks,
                &cfg,
                PipelineOp::Gloss(GlossOp::Close(child_id)),
                None,
            );
            tx.instant();
            return;
        }
        let child_depth = parent.depth.saturating_add(1);
        let content_h = gloss::content_height_for(&child_def, margin_mode, column_w, child_depth, false);
        let op = GlossOp::Open {
            id: child_id,
            anchor_block: parent.anchor_block,
            parent: Some(parent_id),
            stage: GradientStage::Excerpt,
            content_height: content_h,
            preference: PlacementPreference::Auto,
        };
        let result = self.pipeline.commit(
            &self.gloss_blocks,
            &cfg,
            PipelineOp::Gloss(op),
            Some(BlockId(parent.anchor_block as u32)),
        );
        match result.gloss_result {
            Some(UnravelResult::DepthLimitReached) => {
                self.depth_limit_notice = Some(parent_id);
                if let Some(parent_entry) = self.pipeline.gloss_state().entry(parent_id).copied()
                    && !parent_entry.is_closing()
                    && let Some(parent_def) = self.gloss_doc.def(parent_id).cloned()
                {
                    let new_h = gloss::content_height_for(
                        &parent_def,
                        margin_mode,
                        column_w,
                        parent_entry.depth,
                        true,
                    );
                    self.apply_entry_content_height(&cfg, parent_entry, new_h);
                }
                tx.instant();
            }
            Some(UnravelResult::Applied) => {
                self.sync_pipeline_live_values();
                self.apply_pipeline_scroll_delta(result.scroll_delta, tx);
                tx.instant();
            }
            _ => {}
        }
        self.perf.record_click(click_t0);
    }

    /// Card `×`: closes that gloss (and any child attached to it).
    pub fn close_gloss(&mut self, gloss_id: GlossId, tx: &mut Tx) {
        let win_w = self.current_gloss_width();
        let cfg = pipeline_config(gloss::is_margin_mode(win_w));
        self.clear_depth_notice(&cfg, win_w);
        if self.pipeline.gloss_state().entry(gloss_id).is_some() {
            let _ = self.pipeline.commit(
                &self.gloss_blocks,
                &cfg,
                PipelineOp::Gloss(GlossOp::Close(gloss_id)),
                None,
            );
            self.sync_pipeline_live_values();
            tx.instant();
        }
    }

    /// `Esc` / top-bar `Esc · Close`: closes every open gloss and restores the quiet page.
    pub fn close_all_glosses(&mut self, tx: &mut Tx) {
        if self.pipeline.gloss_state().entries().is_empty() {
            return;
        }
        let win_w = self.current_gloss_width();
        let cfg = pipeline_config(gloss::is_margin_mode(win_w));
        self.depth_limit_notice = None;
        let _ = self.pipeline.commit(
            &self.gloss_blocks,
            &cfg,
            PipelineOp::Gloss(GlossOp::CloseAll),
            None,
        );
        self.sync_pipeline_live_values();
        tx.instant();
    }

    /// True while any section fold is active (animating collapsed, collapsed, or unfolding).
    pub fn has_active_folds(&self) -> bool {
        !self.pipeline.fold_state().folds().is_empty()
    }

    pub fn current_pipeline_config(&self) -> PipelineConfig {
        pipeline_config(gloss::is_margin_mode(self.current_gloss_width()))
    }

    fn fold_entry(&self, fold_id: FoldId) -> Option<FoldEntry> {
        self.pipeline
            .fold_state()
            .folds()
            .iter()
            .copied()
            .find(|fold| fold.id == fold_id)
    }

    pub fn note_fold_structure(&mut self) {
        if let Some(hovered) = self.hovered_spine
            && !self
                .pipeline
                .fold_state()
                .folds()
                .iter()
                .any(|fold| fold.id.0 == hovered)
        {
            self.hovered_spine = None;
        }
        if let Some(toggle) = self.hovered_toggle
            && fold::section_for_heading(&self.sections, toggle).is_none()
        {
            self.hovered_toggle = None;
        }
        self.fold_last_sig = fold_structure_signature(self.pipeline.fold_state().folds());
    }

    /// Collapses the section anchored at collapsible heading `heading_idx` into an editorial fold
    /// spine (or unfolds it again when already folded). The folded range includes the heading
    /// block so the spine carries the section title.
    pub fn toggle_section_fold(&mut self, heading_idx: usize, tx: &mut Tx) {
        let Some(section) = fold::section_for_heading(&self.sections, heading_idx) else {
            return;
        };
        if self.gloss_blocks.len() != self.blocks.len() {
            return;
        }
        // Already folded (normally hidden, but keep the toggle idempotent).
        if let Some(fold) = self
            .pipeline
            .fold_state()
            .folds()
            .iter()
            .copied()
            .find(|fold| fold.start_block <= heading_idx && heading_idx <= fold.end_block)
        {
            if fold.target_bps.0 > 0 {
                self.unfold_fold(fold.id, tx);
            }
            return;
        }
        let cfg = self.current_pipeline_config();
        let op = PipelineOp::Fold(FoldOp::CollapseRange {
            start: heading_idx,
            end: section.fold_end_inclusive(),
            target_bps: Bps(10_000),
        });
        let result = self.pipeline.commit(
            &self.gloss_blocks,
            &cfg,
            op,
            Some(BlockId(heading_idx as u32)),
        );
        self.remember_manual_fold(section);
        self.hovered_toggle = None;
        self.hovered_spine = None;
        self.sync_pipeline_live_values();
        self.apply_pipeline_scroll_delta(result.scroll_delta, tx);
        self.note_fold_structure();
        tx.instant();
    }

    /// Unfolds one fold spine; blocks return after the virtual-clock expand completes.
    pub fn unfold_fold(&mut self, fold_id: FoldId, tx: &mut Tx) {
        let Some(fold) = self.fold_entry(fold_id) else {
            return;
        };
        if fold.target_bps.0 == 0 {
            return;
        }
        let cfg = self.current_pipeline_config();
        let result = self.pipeline.commit(
            &self.gloss_blocks,
            &cfg,
            PipelineOp::Fold(FoldOp::Unfold(fold_id)),
            Some(BlockId(fold.start_block as u32)),
        );
        self.forget_saved_folds_in(fold.start_block, fold.end_block);
        self.hovered_spine = None;
        self.hovered_toggle = None;
        self.sync_pipeline_live_values();
        self.apply_pipeline_scroll_delta(result.scroll_delta, tx);
        self.note_fold_structure();
        tx.instant();
    }

    /// Top-bar `Unfold All` / layered `Esc`: unfolds every folded section, anchoring the first
    /// visible focused block through `reader-pipeline`'s `scroll_delta`.
    pub fn unfold_all_folds(&mut self, tx: &mut Tx) {
        self.focus = None;
        if self.pipeline.fold_state().folds().is_empty() {
            return;
        }
        let cfg = self.current_pipeline_config();
        let anchor_idx = self.visible_anchor_block(&cfg);
        let result = self.pipeline.commit(
            &self.gloss_blocks,
            &cfg,
            PipelineOp::Fold(FoldOp::UnfoldAllAndFocus(anchor_idx)),
            Some(BlockId(anchor_idx as u32)),
        );
        self.hovered_spine = None;
        self.hovered_toggle = None;
        self.hovered_unfold_all = false;
        self.sync_pipeline_live_values();
        self.apply_pipeline_scroll_delta(result.scroll_delta, tx);
        self.note_fold_structure();
        tx.instant();
    }

    /// First block in a Focus segment still visible at (or below) the viewport's top edge.
    fn visible_anchor_block(&self, cfg: &PipelineConfig) -> usize {
        if self.gloss_blocks.is_empty() {
            return 0;
        }
        let layout = self.pipeline.layout(&self.gloss_blocks, cfg);
        let origin = self
            .gloss_blocks
            .first()
            .map(|b| b.y0.0.to_f32_px())
            .unwrap_or(0.0);
        let vp_top = self.scroll_y.max(0.0);
        let expanded = layout.gloss_layout().expanded_blocks();
        let fold_layout = layout.fold_layout();
        for seg in fold_layout.segments() {
            let SegmentKind::Focus {
                start_block,
                end_block,
            } = seg.kind
            else {
                continue;
            };
            let mut k = start_block;
            while k <= end_block {
                if let Some(block) = expanded.get(k) {
                    let top = origin + fold_layout.expanded_to_screen(block.y0).0.to_f32_px();
                    let h = block.height.to_f32_px();
                    if top + h > vp_top + 0.5 {
                        return k;
                    }
                }
                k += 1;
            }
        }
        0
    }

    fn sync_metrics_with_animation(&mut self, animation_in_flight: bool) -> bool {
        let next = self.metrics.get();
        if next == self.last_metrics {
            return false;
        }
        let prev = self.last_metrics;
        self.last_metrics = next;
        self.scroll_y = clamp_scroll(next.offset_y, next.max_y);
        if animation_in_flight && (next.offset_y - prev.offset_y).abs() <= 0.01 {
            // Tier 1 virtual-clock animations resize fold/card Live heights every tick; do not
            // rebuild the view per tick just because the scroll extent changed.
            return false;
        }
        true
    }

    fn apply_scroll(&mut self, target: f32, tx: &mut Tx) {
        let max = self.metrics.get().max_y.max(0.0);
        let next = clamp_scroll(target, max);
        self.scroll_y = next;
        self.selection_toolbar = None;
        tx.scroll_to_instant("reader:viewport", 0.0, next);
    }

    fn scroll_relative(&mut self, delta: f32, tx: &mut Tx) {
        let max = self.metrics.get().max_y.max(0.0);
        let current = clamp_scroll(self.scroll_y, max);
        self.apply_scroll(current + delta, tx);
    }
}

pub fn init_app() -> ReaderState {
    ReaderState {
        reader: ReaderShell::from_extra_args(),
        scene: SceneId::Reader,
        ..ReaderState::default()
    }
}

pub fn poll(s: &mut ReaderState, t_sec: f64, tx: &mut Tx) -> bool {
    let fold_was_animating = s
        .reader
        .pipeline
        .fold_state()
        .folds()
        .iter()
        .any(|fold| fold.is_animating());
    // Gloss/fold animations move geometry; Skim fades only change ink. They are tracked apart so
    // a fade never triggers a layout sync or a settle commit.
    let geometry_was_animating = s.reader.geometry_is_animating();
    let mut changed = s.reader.sync_metrics_with_animation(geometry_was_animating);
    if s.reader.measure_sync_pending {
        s.reader.measure_sync_pending = false;
        if let Some(pending) = s.reader.pending_reload.take() {
            s.reader.finish_reload(pending, tx);
        }
        s.reader.finish_open(tx);
        s.reader.publish_wear_geometry();
        changed = true;
    }
    s.reader.finish_jump(tx);
    changed |= s.reader.refresh_search();
    changed |= s.reader.poll_status(t_sec, tx);
    let view_width = s.reader.view_width.get();
    if view_width.is_finite()
        && view_width > 0.0
        && (view_width - s.reader.gloss_refresh_width).abs() > 0.01
    {
        s.reader.gloss_refresh_width = view_width;
        if s.reader.refresh_gloss_content_heights(view_width) {
            changed = true;
        }
    }
    s.reader.sync_skim_inputs();

    let prev = s.reader.gloss_last_t_sec.replace(t_sec);
    let dt_ms = match prev {
        Some(p) if t_sec > p => (((t_sec - p) * 1000.0).round().max(0.0) as u64).max(1),
        _ => 0,
    };
    let engaged_ms = s
        .reader
        .wear
        .clock
        .advance(t_sec, tx.input_waiting(), tx.window_visible());
    let wear_was_animating = s.reader.pipeline.wear_is_animating();
    let step_ms = if geometry_was_animating || wear_was_animating {
        if s.reader.wear.anim_in_flight {
            dt_ms
        } else {
            dt_ms.min(wear::FIRST_STEP_MS)
        }
    } else {
        // At rest only reading dwell advances, and only while the reader is engaged.
        engaged_ms
    };
    if engaged_ms > 0 {
        s.reader.record_dwell(engaged_ms, step_ms);
    }
    s.reader.perf.gloss_steps.set(s.reader.perf.gloss_steps.get() + 1);
    let animating = s.reader.pipeline.step(Millis(step_ms));
    s.reader.wear.anim_in_flight = animating;
    let geometry_animating = s.reader.geometry_is_animating();
    if fold_was_animating {
        s.reader
            .perf
            .fold_step_ticks
            .set(s.reader.perf.fold_step_ticks.get() + 1);
    }
    if geometry_was_animating || geometry_animating {
        s.reader.perf.gloss_step_ticks.set(s.reader.perf.gloss_step_ticks.get() + 1);
        // Animate in place: publish reader-pipeline's fold heights and ScreenY card rects to
        // Rune Live bindings; only request a view commit when a structure/content signature
        // actually changes (never per tick).
        s.reader.sync_pipeline_live_values();
    }
    if wear_was_animating {
        s.reader.perf.wear_step_ticks.set(s.reader.perf.wear_step_ticks.get() + 1);
        s.reader.publish_block_opacity();
    }
    s.reader.publish_wear_if_changed();
    if animating {
        tx.wake_after(Duration::ZERO);
    }
    if tx.window_visible() && s.reader.wear.clock.is_engaged(t_sec) {
        tx.wake_after_key(DWELL_WAKE, Duration::from_millis(wear::DWELL_TICK_MS));
    }
    if geometry_was_animating && !geometry_animating {
        // One settle commit refreshes the progress folio and scroll thumb after a virtual-clock
        // animation finishes (per-tick metric shifts stayed live-only).
        changed = true;
    }
    if std::mem::take(&mut s.reader.wear.structure_changed) {
        changed = true;
    }
    let sig = gloss_render_signature(
        s.reader.pipeline.gloss_state(),
        s.reader.depth_limit_notice,
    );
    if sig != s.reader.gloss_last_sig {
        s.reader.gloss_last_sig = sig;
        changed = true;
    }
    let fold_sig = fold_structure_signature(s.reader.pipeline.fold_state().folds());
    if fold_sig != s.reader.fold_last_sig {
        s.reader.fold_last_sig = fold_sig;
        if let Some(hovered) = s.reader.hovered_spine
            && !s
                .reader
                .pipeline
                .fold_state()
                .folds()
                .iter()
                .any(|fold| fold.id.0 == hovered)
        {
            s.reader.hovered_spine = None;
        }
        changed = true;
    }
    if changed {
        s.reader.perf.poll_changed.set(s.reader.perf.poll_changed.get() + 1);
    }
    changed
}

/// Ctrl (or Command) with a letter. AltGr arrives as Ctrl+Alt and types instead.
fn is_command(ev: &KeyEvent, letter: char) -> bool {
    matches!(ev.key, Key::Command(c) if c.eq_ignore_ascii_case(&letter))
        && (ev.mods.ctrl || ev.mods.cmd)
        && !ev.mods.alt
}

pub fn on_key(s: &mut ReaderState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if is_command(ev, 'o') {
        s.reader.show_open_dialog(tx);
        return true;
    }
    if is_command(ev, 'f') {
        return s.reader.open_search(tx);
    }
    // Everything else belongs to the field being typed in.
    if tx.text_focused() {
        return false;
    }
    if matches!(ev.key, Key::Enter) {
        if s.reader.pending_open.is_some() {
            s.reader.confirm_open(tx);
            return true;
        }
        if s.reader.search.is_some() {
            s.reader.step_search(!ev.mods.shift, tx);
            return true;
        }
        return false;
    }
    if matches!(ev.key, Key::Escape) {
        // An unanswered question about another file comes before the page itself.
        if s.reader.cancel_open(tx) {
            return true;
        }
        // Layered Esc unwind: search closes first (the field handles its own Esc; this one is for
        // when the reader has clicked back into the page), then a text selection clears, then open glosses close (the folded
        // reading workspace is preserved), then Focus ends and gives manual folds back, then
        // every folded section unfolds; last, it leaves Skim Mode. Highlights are never touched.
        if s.reader.close_search(tx) {
            return true;
        }
        if s.reader.clear_selection(tx) {
            return true;
        }
        if s.reader.has_glosses() || !s.reader.pipeline.gloss_state().entries().is_empty() {
            s.reader.close_all_glosses(tx);
            return true;
        }
        if s.reader.focus.is_some() {
            s.reader.leave_focus(tx);
            return true;
        }
        if s.reader.has_active_folds() {
            s.reader.unfold_all_folds(tx);
            return true;
        }
        if s.reader.wear.skim {
            s.reader.set_skim(false, tx);
            return true;
        }
        return false;
    }
    if let Key::Text(k) = &ev.key
        && !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo)
        && s.reader.error.is_none()
    {
        match k.to_ascii_lowercase().as_str() {
            "s" => {
                let on = !s.reader.wear.skim;
                s.reader.set_skim(on, tx);
                return true;
            }
            "h" => return s.reader.toggle_highlight(tx),
            "f" => return s.reader.toggle_focus(tx),
            "r" => return s.reader.reload(tx),
            "/" => return s.reader.open_search(tx),
            _ => {}
        }
    }
    let viewport_h = {
        let m = s.reader.metrics.get();
        if m.viewport_h > 0.0 {
            m.viewport_h
        } else {
            s.reader.last_metrics.viewport_h
        }
    };
    let Some(command) = scroll_command_for_key(&ev.key, viewport_h) else {
        return false;
    };
    let max = s.reader.metrics.get().max_y.max(0.0);
    match command {
        ScrollCommand::Relative(delta) => s.reader.scroll_relative(delta, tx),
        ScrollCommand::Top => s.reader.apply_scroll(0.0, tx),
        ScrollCommand::Bottom => s.reader.apply_scroll(max, tx),
    }
    true
}

fn on_wheel(shell: &mut ReaderShell, ev: WheelEvent, tx: &mut Tx) -> bool {
    if !ev.dy.is_finite() || ev.dy == 0.0 {
        return false;
    }
    let max = shell.metrics.get().max_y.max(0.0);
    let current = clamp_scroll(shell.scroll_y, max);
    let next = clamp_scroll(current - ev.dy, max);
    shell.scroll_y = next;
    shell.selection_toolbar = None;
    tx.scroll_to_instant("reader:viewport", 0.0, next);
    true
}

fn on_scrollbar_press(shell: &mut ReaderShell, tx: &mut Tx) {
    let Some(point) = tx.press_point() else {
        return;
    };
    let track_h = point.h.max(1.0);
    let ratio = ((point.window_y - TOPBAR_H) / track_h).clamp(0.0, 1.0);
    let max = shell.metrics.get().max_y.max(0.0);
    let target = clamp_scroll(ratio * max, max);
    shell.apply_scroll(target, tx);
}

fn card_header_font() -> TextStyle {
    TextStyle::new(11.5, 500.0)
        .family(Family::Named(HEADER_SANS_FAMILY))
        .lh(16.0)
        .tracking(11.5 * 0.06)
}

fn card_body_font() -> TextStyle {
    serif_font(gloss::CARD_BODY_SIZE, 400.0, gloss::CARD_BODY_LH)
}

fn top_hint_font() -> TextStyle {
    TextStyle::new(11.5, 500.0)
        .family(Family::Named(HEADER_SANS_FAMILY))
        .lh(16.0)
}

fn close_glyph_font() -> TextStyle {
    TextStyle::new(14.0, 400.0)
        .family(Family::Named(HEADER_SANS_FAMILY))
        .lh(16.0)
}

fn document_cue_el(
    shell: &ReaderShell,
    block_idx: usize,
    cue: &Cue,
    style: CueTextStyle,
) -> El {
    let open = shell.gloss_is_open(cue.gloss_id);
    let accent = accent_ink();
    let (font, rest_color, underline_rest) = match cue.kind {
        CueKind::Citation => {
            let color = if open { accent } else { cue_ink() };
            let underline = if open { Some(accent) } else { None };
            (serif_font(style.citation, 400.0, style.line_h), color, underline)
        }
        CueKind::Term => {
            let color = if open { accent } else { style.color };
            let underline = Some(if open { accent } else { term_cue_underline() });
            (style.font, color, underline)
        }
    };
    let display = cue.display.clone();
    let len = display.len();
    let mut span = Span::new(0, len).color(rest_color);
    if let Some(u) = underline_rest {
        span = span.underline(u);
    }
    let gloss_id = cue.gloss_id;
    let link_id = format!("cue:{}:{}", block_idx, gloss_id.0);
    let label = display.clone();
    let link = Link::new(0..len, link_id)
        .label(label.clone())
        .hover(LinkPaint::new().color(accent).underline(accent))
        .pressed(LinkPaint::new().color(accent).underline(accent));
    let cue_el = text(display)
        .key(format!("reader:cue:{}:{}", block_idx, gloss_id.0))
        .role("button")
        .label(label)
        .font(font)
        .color(rest_color)
        .spans(vec![span])
        .link(link)
        .on_link(move |st: &mut ReaderState, _id: &str, tx: &mut Tx| {
            st.reader.toggle_cue(block_idx, gloss_id, tx);
        });
    let struck = shell.blocks[block_idx]
        .strikes
        .iter()
        .any(|r| r.start <= cue.start && cue.end <= r.end);
    let cue_el = if struck {
        cue_el.text_decoration(TextDecoration::strikethrough(0..len).color(links::strike_color()))
    } else {
        cue_el
    };
    // The block's `TextHighlight` stops at this slot, so carry its wash across.
    let cue_el = match highlight::cue_state(shell, block_idx, cue) {
        None => cue_el,
        Some(Match::Approximate) => {
            highlight::wash_cue(cue_el).text_decoration(highlight::approximate_underline(0..len))
        }
        Some(_) => highlight::wash_cue(cue_el),
    };
    search::wash_cue(shell, block_idx, cue, cue_el, highlight::serif_line_pad(font))
}

fn nested_cue_el(shell: &ReaderShell, parent_id: GlossId, cue: &Cue) -> El {
    let open = shell.gloss_is_open(cue.gloss_id);
    let accent = accent_ink();
    let underline = if open { accent } else { term_underline() };
    let display = cue.display.clone();
    let len = display.len();
    let span = Span::new(0, len)
        .color(accent)
        .underline(underline);
    let child_id = cue.gloss_id;
    let link_id = format!("gloss-cue:{}:{}", parent_id.0, child_id.0);
    let label = display.clone();
    let link = Link::new(0..len, link_id)
        .label(label.clone())
        .hover(LinkPaint::new().color(accent).underline(accent))
        .pressed(LinkPaint::new().color(accent).underline(accent));
    text(display)
        .key(format!(
            "reader:gloss:cue:{}:{}",
            parent_id.0, child_id.0
        ))
        .role("button")
        .label(label)
        .font(card_body_font())
        .color(accent)
        .spans(vec![span])
        .link(link)
        .on_link(move |st: &mut ReaderState, _id: &str, tx: &mut Tx| {
            st.reader.open_nested_cue(parent_id, child_id, tx);
        })
}

/// How inline cues are set among the text around them.
#[derive(Clone, Copy)]
struct CueTextStyle {
    font: TextStyle,
    color: Color,
    size: f32,
    /// Size of a bracketed citation, a little under the prose.
    citation: f32,
    line_h: f32,
    metrics: &'static metrics::FontMetrics,
}

impl CueTextStyle {
    fn prose(font: TextStyle, color: Color, italic: bool) -> Self {
        Self {
            font,
            color,
            size: font.size,
            citation: 15.5,
            line_h: CUE_LINE_H,
            metrics: if italic { metrics::source_serif_italic() } else { metrics::source_serif_regular() },
        }
    }
}

/// Mounts the cues of `within`, a piece of the authored text drawn after `offset` bytes of list
/// marker.
fn attach_cues(
    shell: &ReaderShell,
    block_idx: usize,
    mut el: El,
    within: std::ops::Range<usize>,
    offset: usize,
    style: CueTextStyle,
) -> El {
    let Some(cues) = shell.gloss_doc.cue_blocks.get(block_idx) else {
        return el;
    };
    let cues: Vec<&Cue> =
        cues.iter().filter(|c| within.start <= c.start && c.end <= within.end).collect();
    if cues.is_empty() {
        return el;
    }
    let drawn = |at: usize| at - within.start + offset;
    el = el.conceal(cues.iter().map(|c| drawn(c.start)..drawn(c.end)).collect::<Vec<_>>());
    for cue in cues {
        let size = match cue.kind {
            CueKind::Citation => style.citation,
            CueKind::Term => style.size,
        };
        let width = gloss::cue_slot_width(&cue.display, size, style.metrics);
        let slot = InlineBox::new(width, style.line_h).align(InlineAlign::TextCenter);
        el = el.inline(drawn(cue.start), slot, document_cue_el(shell, block_idx, cue, style));
    }
    el
}

fn inline_element(
    shell: &ReaderShell,
    idx: usize,
    block: &Block,
    font: TextStyle,
    color: Color,
    italic: bool,
) -> El {
    let el = if block.spans.is_empty() {
        text(block.text.as_str())
    } else {
        rich(block.text.as_str(), block.spans.clone())
    };
    let el = el
        .font(font)
        .color(color)
        .wrap()
        .wrap_anywhere()
        .w_full();
    let el = highlight::decorate_text(shell, idx, block, el, highlight::serif_line_pad(font));
    let whole = 0..block.text.len();
    let el = links::attach_block_links(idx, block, whole.clone(), 0, el);
    attach_cues(shell, idx, el, whole, 0, CueTextStyle::prose(font, color, italic))
}

fn quote_font() -> TextStyle {
    serif_font(17.0, 400.0, 28.0).italic()
}

/// The hairline of one quote level around `el`.
fn quoted(el: El) -> El {
    el.pl(QUOTE_PAD)
        .border_sides([0.0, 0.0, 0.0, 1.5], quote_accent())
        .border_layout()
}

fn render_block(
    shell: &ReaderShell,
    idx: usize,
    block: &Block,
    column_w: f32,
    margin_top: f32,
    margin_bottom: f32,
) -> El {
    let key = format!("reader:block:{idx}");
    let base = col()
        .key(key)
        .w_full()
        .mt(margin_top)
        .mb(margin_bottom);
    let (shared, lead) = quote_lead(&shell.blocks, idx);
    let steps = |n: u8| f32::from(n) * LIST_STEP;
    let nesting: f32 = block.quotes.iter().map(|q| steps(q.indent) + QUOTE_PAD).sum();
    let room = column_w - nesting - steps(block.indent);
    let plain_quote = block.indent == 0 && matches!(block.quotes[..], [q] if q.indent == 0);
    if block.quotes.is_empty() && block.indent == 0 {
        return render_block_face(shell, idx, block, room, base);
    }
    if plain_quote && shared == 0 {
        return render_block_face(shell, idx, block, room, quoted(base));
    }
    let mut el = render_block_face(shell, idx, block, room, col().w_full());
    if block.indent > 0 {
        el = col().w_full().pl(steps(block.indent)).child(el);
    }
    for (depth, quote) in block.quotes.iter().enumerate().rev() {
        let pad = if depth + 1 == shared { lead } else { 0.0 };
        el = quoted(col().w_full().pt(pad)).child(el);
        if quote.indent > 0 {
            el = col().w_full().pl(steps(quote.indent)).child(el);
        }
    }
    base.child(el)
}

/// Read-only checkbox in the place of a list marker.
fn task_checkbox(idx: usize, checked: bool) -> El {
    let mark = el()
        .key(format!("reader:task:{idx}"))
        .absolute(-LIST_MARKER_GAP - TASK_BOX, (BASELINE - TASK_BOX) * 0.5)
        .w(TASK_BOX)
        .h(TASK_BOX)
        .radius(3.0)
        .border(1.0, if checked { accent_ink() } else { task_outline() })
        .role("img")
        .label(if checked { "Done" } else { "Not done" });
    if !checked {
        return mark;
    }
    // Drawn, because no reading face has a check mark.
    let strokes = rune::Shape::new().stroke([[3.7, 7.4], [6.1, 9.8], [10.4, 4.6]], 1.6, accent_ink());
    mark.child(rune::canvas(strokes).w(TASK_BOX).h(TASK_BOX))
}

/// The block itself, drawn into `base`; `room` is the width it may fill.
fn render_block_face(shell: &ReaderShell, idx: usize, block: &Block, room: f32, base: El) -> El {
    match &block.kind {
        BlockKind::Heading(level) => {
            let (font, color, italic) = match level {
                1 => (serif_font(30.0, 600.0, 38.0), ink(), false),
                2 => (serif_font(22.0, 500.0, 28.0), ink(), false),
                3 => (serif_font(18.0, 400.0, 28.0).italic(), ink(), true),
                4 => (serif_font(18.0, 600.0, 28.0).tracking(18.0 * 0.03), ink(), false),
                5 => (serif_font(18.0, 400.0, 28.0).italic(), secondary_ink(), true),
                _ => (serif_font(16.0, 400.0, 28.0).italic(), secondary_ink(), true),
            };
            let el = inline_element(shell, idx, block, font, color, italic);
            let el = if *level == 4 { el.font_features([(*b"smcp", 1)]) } else { el };
            base.role("heading").label(block.label.clone()).child(el)
        }
        BlockKind::Paragraph => base
            .role("paragraph")
            .label(block.label.clone())
            .child(inline_element(shell, idx, block, serif_font(18.0, 400.0, 28.0), ink(), false)),
        BlockKind::Quote => base
            .role("blockquote")
            .label(block.label.clone())
            .child(inline_element(shell, idx, block, quote_font(), quote_ink(), true)),
        BlockKind::ListItem { marker, .. } => {
            let in_quote = !block.quotes.is_empty();
            let (font, color) = if in_quote {
                (quote_font(), quote_ink())
            } else {
                (serif_font(18.0, 400.0, 28.0), ink())
            };
            let base = base.role("listitem").label(block.label.clone());
            if let Some(checked) = block.task {
                return base
                    .child(inline_element(shell, idx, block, font, color, in_quote))
                    .child(task_checkbox(idx, checked));
            }
            let marker_len = marker.len();
            let marker_w = marker_advance_px(marker);
            let lead = (LIST_MARKER_INDENT - LIST_MARKER_GAP - marker_w).max(0.0);
            let mut spans = Vec::with_capacity(block.spans.len() + 1);
            spans.push(Span::new(0, marker_len).color(secondary_ink()));
            for span in &block.spans {
                spans.push(Span {
                    start: span.start + marker_len as u32,
                    end: span.end + marker_len as u32,
                    ..span.clone()
                });
            }
            let mut content = String::with_capacity(marker_len + block.text.len());
            content.push_str(marker);
            content.push_str(&block.text);
            let marker_box = SpanBox::new()
                .pad_x(lead, LIST_MARKER_GAP)
                .pad_y(0.0, 0.0);
            let text_el = rich(content.as_str(), spans)
                .font(font)
                .color(color)
                .wrap()
                .wrap_anywhere()
                .w_full()
                .text_indent(-LIST_MARKER_INDENT)
                .span_box(0..marker_len, marker_box);
            let text_el = highlight::decorate_text(
                shell,
                idx,
                block,
                text_el,
                highlight::serif_line_pad(font),
            );
            let whole = 0..block.text.len();
            let text_el = links::attach_block_links(idx, block, whole.clone(), marker_len, text_el);
            let style = CueTextStyle::prose(font, color, in_quote);
            base.child(attach_cues(shell, idx, text_el, whole, marker_len, style))
        }
        BlockKind::Table(table) => {
            base.label(block.label.clone()).child(table::render_table(shell, idx, block, table, room))
        }
        BlockKind::Rule => base.items_center().child(
            el().key(format!("reader:hr:{idx}"))
                .w(RULE_W.min(room))
                .h(1.0)
                .fill(rule_color())
                .role("separator"),
        ),
        BlockKind::Code => base
            .padding(14.0)
            .radius(6.0)
            .fill(code_bg())
            .border(1.0, code_border())
            .role("code")
            .label(block.label.clone())
            .child(source_text(shell, idx, block, 14.5, 22.0, ink())),
        // Never boxed like code: it is the page's own text that could not be set.
        BlockKind::Source => base
            .role("code")
            .label(block.label.clone())
            .child(source_text(shell, idx, block, 13.5, 21.0, secondary_ink())),
    }
}

fn source_text(shell: &ReaderShell, idx: usize, block: &Block, size: f32, line_h: f32, color: Color) -> El {
    highlight::decorate_text(
        shell,
        idx,
        block,
        text(block.text.as_str())
            .font(TextStyle::new(size, 400.0).mono().lh(line_h))
            .color(color)
            .wrap()
            .wrap_anywhere()
            .w_full(),
        highlight::line_pad(size, line_h, highlight::MONO_EM_HEIGHT),
    )
}

fn render_card_body(shell: &ReaderShell, parent_id: GlossId, def: &GlossDef) -> El {
    let el = if def.body_spans.is_empty() {
        text(def.body.as_str())
    } else {
        rich(def.body.as_str(), def.body_spans.clone())
    };
    let el = el
        .font(card_body_font())
        .color(card_body_ink())
        .wrap()
        .wrap_anywhere()
        .w_full();
    let el = links::attach_card_links(def, el);
    if def.nested_cues.is_empty() {
        return el;
    }
    let mut ranges = Vec::with_capacity(def.nested_cues.len());
    let mut children = Vec::with_capacity(def.nested_cues.len());
    for cue in &def.nested_cues {
        ranges.push(cue.start..cue.end);
        let child = nested_cue_el(shell, parent_id, cue);
        children.push((cue.start, cue, child));
    }
    let mut el = el.conceal(ranges);
    for (at, cue, child) in children {
        let width = gloss::cue_slot_width(&cue.display, 15.5, metrics::source_serif_regular());
        let slot = InlineBox::new(width, gloss::CARD_BODY_LH)
            .align(InlineAlign::TextCenter);
        el = el.inline(at, slot, child);
    }
    el
}

fn block_cue_signature(shell: &ReaderShell, idx: usize) -> u64 {
    let mut sig: u64 = 0x9e37_79b9_7f4a_7c15;
    if let Some(cues) = shell.gloss_doc.cue_blocks.get(idx) {
        for cue in cues {
            let active = u64::from(shell.gloss_is_open(cue.gloss_id));
            let value = u64::from(cue.gloss_id.0) | (active << 32);
            sig = sig.rotate_left(7) ^ value.wrapping_mul(0x1000_0000_01b3);
        }
    }
    sig
}

fn nested_cue_signature(shell: &ReaderShell, def: &GlossDef) -> u64 {
    let mut sig: u64 = 0xcbf2_9ce4_8422_2325;
    for cue in &def.nested_cues {
        let active = u64::from(shell.gloss_is_open(cue.gloss_id));
        let value = u64::from(cue.gloss_id.0) | (active << 32);
        sig = sig.rotate_left(5) ^ value.wrapping_mul(0x1000_0000_01b3);
    }
    sig
}

/// Memoized margin/interline card content (header, body, optional depth note). Animation ticks
/// only change the card's outer height; this subtree is reused until its own inputs change.
fn render_gloss_card_content(
    shell: &ReaderShell,
    id: GlossId,
    def: &GlossDef,
    inner_w: f32,
    margin_mode: bool,
) -> El {
    let notice = shell.depth_limit_notice == Some(id);
    let signature = nested_cue_signature(shell, def);
    memo(
        format!("reader:gloss:content:{}", id.0),
        (
            inner_w.to_bits(),
            margin_mode as u8,
            notice as u8,
            signature,
            shell.generation,
        ),
        || {
            shell.perf.card_builds.set(shell.perf.card_builds.get() + 1);
            let close_id = id;
            let header_label = def.header.clone();
            let close_btn = row()
                .key(format!("reader:gloss:close:{}", id.0))
                .w(18.0)
                .h(18.0)
                .items_center()
                .justify_center()
                .radius(3.0)
                .role("button")
                .label(format!("Close {}", def.header))
                .hover_fill(hairline())
                .on_press(move |st: &mut ReaderState, tx: &mut Tx| {
                    st.reader.close_gloss(close_id, tx);
                })
                .child(
                    text("×")
                        .font(close_glyph_font())
                        .color(secondary_ink()),
                );
            let (category, label) = def.header_parts();
            let mut prefix = category.to_string();
            if def.header_label_uses_serif() {
                prefix.push_str(" ·");
            }
            let prefix_text = text(prefix.as_str())
                .font(card_header_font())
                .text_case(TextCase::Uppercase)
                .color(secondary_ink());
            let label_text = if def.header_label_uses_serif() {
                text(label)
                    .font(serif_font(13.0, 400.0, 16.0))
                    .color(secondary_ink())
            } else {
                text(label).font(card_header_font()).color(secondary_ink())
            };
            let header_title = row()
                .gap(4.0)
                .items_center()
                .label(header_label)
                .child(prefix_text)
                .child(label_text);
            let header = row()
                .w_full()
                .h(gloss::CARD_HEADER_H)
                .gap(6.0)
                .items_center()
                .justify_between()
                .child(header_title)
                .child(close_btn);
            let body_wrap = col()
                .w_full()
                .pt(gloss::CARD_HEADER_GAP)
                .child(render_card_body(shell, id, def));
            let mut content = col().w_full().gap(0.0).child(header).child(body_wrap);
            if notice {
                content = content.child(
                    row()
                        .key(format!("reader:gloss:depth-limit:{}", id.0))
                        .w_full()
                        .h(gloss::DEPTH_NOTICE_H)
                        .items_center()
                        .child(
                            text("Depth limit")
                                .font(top_hint_font())
                                .color(secondary_ink()),
                        ),
                );
            }
            content
        },
    )
}

fn render_gloss_card(
    shell: &ReaderShell,
    id: GlossId,
    entry: GlossEntry,
    def: &GlossDef,
    height_px: f32,
    margin_mode: bool,
    column_w: f32,
) -> Option<El> {
    let depth = entry.depth;
    let depth_steps = (depth as f32).min(2.0);
    let indent = if margin_mode {
        gloss::MARGIN_NESTED_INDENT * depth_steps
    } else {
        gloss::INTERLINE_NESTED_INDENT * depth_steps
    };
    let outer_w = if margin_mode {
        gloss::MARGIN_CARD_W
    } else {
        column_w
    };
    let inner_w = (outer_w - indent).max(60.0);
    let show_text = entry_show_text(&entry);
    let key = if margin_mode {
        format!("reader:gloss:margin:{}", id.0)
    } else {
        format!("reader:gloss:interline:{}", id.0)
    };
    let live_rect = shell.gloss_live_rect.get(&id.0);
    let rect = live_rect.map(|live| live.get()).unwrap_or([0.0, 0.0, inner_w, height_px]);
    let live_height = shell.gloss_live_height.get(&id.0);
    let bound_height = if margin_mode {
        rect[3].max(0.0)
    } else {
        live_height.map(|live| live.get()).unwrap_or(height_px).max(0.0)
    };
    let mut inner = col()
        .key(key)
        .w(inner_w)
        .h(bound_height)
        .role("note")
        .label(def.header.clone());
    if margin_mode {
        inner = inner
            .fill(card_bg())
            .border(1.0, card_border())
            .radius(4.0)
            .absolute(rect[0], rect[1])
            .w(rect[2].max(0.0))
            .h(rect[3].max(0.0));
        if let Some(live) = live_rect {
            inner = inner.live_rect(live);
        }
    } else {
        inner = inner
            .fill(card_bg())
            .border_sides([0.0, 0.0, 0.0, 2.0], term_underline())
            .border_layout()
            .radius(4.0);
        if let Some(live) = live_height {
            inner = inner.h(bound_height).live_height(live);
        }
    }
    if show_text {
        inner = if margin_mode {
            inner.px(gloss::CARD_PAD_X).pt(gloss::CARD_PAD_Y_MARGIN).pb(gloss::CARD_PAD_Y_MARGIN)
        } else {
            inner
                .px(gloss::CARD_PAD_X)
                .pt(gloss::CARD_PAD_Y_INTERLINE)
                .pb(gloss::CARD_PAD_Y_INTERLINE + gloss::INTERLINE_PAD_PX)
        };
        inner = inner.child(render_gloss_card_content(
            shell,
            id,
            def,
            inner_w,
            margin_mode,
        ));
    }
    if indent > 0.01 && !margin_mode {
        let mut wrapper = col().w(outer_w).pl(indent);
        wrapper = wrapper
            .border_sides([0.0, 0.0, 0.0, 1.0], hairline())
            .border_layout();
        Some(wrapper.child(inner))
    } else {
        Some(inner)
    }
}

fn fold_meta_font() -> TextStyle {
    TextStyle::new(11.5, 500.0)
        .family(Family::Named(HEADER_SANS_FAMILY))
        .lh(16.0)
}

/// Quiet section-heading affordance: a hover-revealed left-gutter chevron beside a collapsible
/// H2/H3 heading. The outer wrapper extends 32 px into the left gutter (with matching left
/// padding) so the keyed heading block keeps its exact Milestone 2 rect and text measure.
fn with_fold_affordance(
    shell: &ReaderShell,
    idx: usize,
    margin_top: f32,
    block_el: El,
) -> El {
    let title = shell
        .blocks
        .get(idx)
        .map(|b| b.label.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "section".to_string());
    let hovered = shell.hovered_toggle == Some(idx);
    let glyph_color = if hovered { accent_ink() } else { fold_glyph_ink() };
    // Invisible left-gutter hover bridge keeps the heading hover group lit continuously while
    // the pointer travels from the heading text to the overhanging chevron target.
    let hover_strip = el()
        .key(format!("reader:fold:hover-strip:{idx}"))
        .pin(
            Some(-FOLD_GUTTER_STRIP),
            Some(0.0),
            None,
            Some(0.0),
        )
        .w(FOLD_GUTTER_STRIP)
        .hit();
    let toggle = el()
        .key(format!("reader:fold:toggle:{idx}"))
        .absolute(
            -FOLD_GUTTER_STRIP,
            margin_top + (28.0 - FOLD_HIT_SIZE) * 0.5,
        )
        .w(FOLD_HIT_SIZE)
        .h(FOLD_HIT_SIZE)
        .items_center()
        .justify_center()
        .cursor(Cursor::Pointer)
        .role("button")
        .label(format!("Fold section {title}"))
        .group_opacity(0.0, 1.0)
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .on_press(move |st: &mut ReaderState, tx: &mut Tx| {
            st.reader.toggle_section_fold(idx, tx);
        })
        .on_hover_change(move |st: &mut ReaderState, inside: bool, tx: &mut Tx| {
            let current = st.reader.hovered_toggle;
            let next = if inside {
                Some(idx)
            } else if current == Some(idx) {
                None
            } else {
                current
            };
            if next != current {
                st.reader.hovered_toggle = next;
                tx.instant();
            }
        })
        .child(
            text("›")
                .font(serif_font(18.0, 500.0, 24.0))
                .color(glyph_color)
                .rotate(std::f32::consts::FRAC_PI_2),
        );
    col()
        .key(format!("reader:fold:zone:{idx}"))
        .w_full()
        .gap(0.0)
        .hover_group()
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .child(block_el)
        .child(hover_strip)
        .child(toggle)
}

/// Editorial fold spine for a collapsed section: a calm warm recessed band aligned to the 660 px
/// prose measure, with its height bound to the `Live<f32>` published from `PipelineState`.
fn render_fold_spine(
    shell: &ReaderShell,
    seg: &FoldSegment,
    folded_gloss_count: u32,
    margin_top: f32,
    live: Option<&Live<f32>>,
) -> El {
    let SegmentKind::Fold {
        id,
        start_block,
        end_block,
        ..
    } = seg.kind
    else {
        return el();
    };
    let screen_h = seg.screen_h;
    shell
        .perf
        .spine_builds
        .set(shell.perf.spine_builds.get() + 1);
    let block_count = end_block.saturating_sub(start_block).saturating_add(1);
    let heading = fold::fold_title(&shell.blocks, start_block, end_block);
    let blocks_label = fold::blocks_label(block_count);
    let title = heading.clone().unwrap_or_else(|| blocks_label.clone());
    let initial_h = live
        .map(|l| l.get())
        .unwrap_or_else(|| screen_h.to_f32_px())
        .max(0.0);

    let indicator = text("›")
        .font(serif_font(17.0, 500.0, 20.0))
        .color(fold_glyph_ink());
    let title_el = text(title.as_str())
        .font(serif_font(15.0, 500.0, 20.0))
        .color(card_body_ink())
        .truncate();
    let left = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .items_center()
        .child(indicator)
        .child(title_el);

    let mut right = row().gap(4.0).items_center();
    let mut separate = false;
    // A fold without a heading is already titled by its block count.
    if heading.is_some() {
        separate = true;
        right = right.child(
            text(blocks_label.as_str())
                .font(fold_meta_font())
                .font_features([(*b"tnum", 1)])
                .color(secondary_ink()),
        );
    }
    let mut badges = Vec::new();
    if folded_gloss_count > 0 {
        let gloss_label = if folded_gloss_count == 1 {
            "1 gloss".to_string()
        } else {
            format!("{folded_gloss_count} glosses")
        };
        badges.push(("gloss-badge", gloss_label));
    }
    let highlights = shell.highlights.count_in(start_block, end_block);
    if highlights > 0 {
        let label = if highlights == 1 {
            "1 highlight".to_string()
        } else {
            format!("{highlights} highlights")
        };
        badges.push(("highlight-badge", label));
    }
    for (kind, label) in badges {
        if separate {
            right = right.child(
                text(" · ")
                    .font(fold_meta_font())
                    .color(secondary_ink()),
            );
        }
        separate = true;
        right = right.child(
            text(label.as_str())
                .key(format!("reader:fold:spine:{kind}:{}", id.0))
                .font(fold_meta_font())
                .font_features([(*b"tnum", 1)])
                .color(secondary_ink())
                .role("status")
                .label(label),
        );
    }

    let surface = row()
        .key(format!("reader:fold:spine:surface:{}", id.0))
        .w_full()
        .h(FOLD_SURFACE_H)
        .px(14.0)
        .items_center()
        .justify_between()
        .gap(12.0)
        .fill(fold_spine_bg())
        .border_sides([1.0, 0.0, 1.0, 0.0], fold_spine_border())
        .border_layout()
        .radius(4.0)
        .group_fill(fold_spine_hover_bg())
        .group_border(fold_spine_hover_border())
        .child(left)
        .child(right);

    let spine_label = if heading.is_some() {
        format!("Unfold section {title}")
    } else {
        format!("Unfold {title}")
    };
    let mut spine = col()
        .key(format!("reader:fold:spine:{}", id.0))
        .w_full()
        .h(initial_h)
        .pt(FOLD_SURFACE_BREATH)
        .gap(0.0)
        .clip_soft(0.0)
        .instant_changes()
        .motion(Spring::NONE)
        .hover_group()
        .hover_motion(Anim::INSTANT, Anim::INSTANT)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(spine_label)
        .on_press(move |st: &mut ReaderState, tx: &mut Tx| {
            st.reader.unfold_fold(id, tx);
        })
        .on_hover_change(move |st: &mut ReaderState, inside: bool, tx: &mut Tx| {
            let current = st.reader.hovered_spine;
            let next = if inside {
                Some(id.0)
            } else if current == Some(id.0) {
                None
            } else {
                current
            };
            if next != current {
                st.reader.hovered_spine = next;
                tx.instant();
            }
        })
        .child(surface);
    if margin_top > 0.5 {
        spine = spine.mt(margin_top);
    }
    if let Some(live) = live {
        spine = spine.live_height(live);
    }
    spine
}

/// Extracted copy and height for an Option A hover peek card.
struct FoldPeekSpec {
    title: String,
    body: String,
    lines: usize,
}

impl FoldPeekSpec {
    fn card_height(&self) -> f32 {
        2.0 * PEEK_PAD
            + PEEK_HEADER_H
            + PEEK_GAP
            + (self.lines.max(1) as f32) * PEEK_BODY_LH
            + PEEK_GAP
            + PEEK_FOOTER_H
    }
}

fn fold_peek_spec(shell: &ReaderShell, id: FoldId) -> FoldPeekSpec {
    let fold = shell
        .pipeline
        .fold_state()
        .folds()
        .iter()
        .copied()
        .find(|fold| fold.id == id);
    let (start, end) = fold.map_or((0, 0), |fold| (fold.start_block, fold.end_block));
    let title = fold::fold_title(&shell.blocks, start, end)
        .unwrap_or_else(|| fold::blocks_label(end - start + 1));
    let inner_w = gloss::MARGIN_CARD_W - 2.0 * PEEK_PAD;
    let (body, lines) =
        fold::peek_excerpt(&shell.blocks, start, end + 1, PEEK_BODY_SIZE, inner_w, 3);
    FoldPeekSpec {
        title,
        body,
        lines,
    }
}

/// Option A zero-shift hover peek card: read-only preview of the folded section placed out of
/// flow in the right margin lane, aligned level with the hovered fold spine.
fn render_fold_peek(id: FoldId, peek_y: f32, spec: &FoldPeekSpec) -> El {
    let body_text = if spec.body.is_empty() {
        "…".to_string()
    } else {
        spec.body.clone()
    };
    let header = row()
        .w_full()
        .h(PEEK_HEADER_H)
        .gap(5.0)
        .items_center()
        .child(
            text("PEEK ·")
                .font(fold_meta_font().tracking(11.5 * 0.06))
                .text_case(TextCase::Uppercase)
                .color(secondary_ink()),
        )
        .child(
            text(spec.title.as_str())
                .font(serif_font(13.0, 500.0, 16.0))
                .color(card_body_ink())
                .truncate(),
        );
    let body_el = text(body_text.as_str())
        .font(serif_font(PEEK_BODY_SIZE, 400.0, PEEK_BODY_LH))
        .color(peek_body_ink())
        .wrap()
        .wrap_anywhere()
        .w_full();
    let footer = text("Click spine to unfold")
        .font(fold_meta_font())
        .color(fold_glyph_ink());
    col()
        .key(format!("reader:fold:peek:{}", id.0))
        .w(gloss::MARGIN_CARD_W)
        .h(spec.card_height())
        .absolute(0.0, peek_y)
        .px(PEEK_PAD)
        .py(PEEK_PAD)
        .gap(PEEK_GAP)
        .fill(peek_bg())
        .border(1.0, peek_border())
        .radius(4.0)
        .instant_changes()
        .motion(Spring::NONE)
        .role("note")
        .label(format!("PEEK · {}", spec.title))
        .child(header)
        .child(body_el)
        .child(footer)
}

fn error_view(error: &LoadError) -> El {
    let heading = error.heading();
    let message = error.message();
    el().key("reader:root")
        .w_full()
        .h_full()
        .fill(paper())
        .child(
            col()
                .w_full()
                .h_full()
                .justify_center()
                .items_center()
                .px(32.0)
                .child(
                    col()
                        .key("reader:error")
                        .w_full()
                        .max_w(520.0)
                        .gap(12.0)
                        .role("alert")
                        .label(message.clone())
                        .child(
                            text(heading)
                                .font(serif_font(24.0, 500.0, 32.0))
                                .color(ink())
                                .wrap()
                                .wrap_anywhere()
                                .w_full(),
                        )
                        .child(
                            text(message.as_str())
                                .font(serif_font(16.5, 400.0, 26.0))
                                .color(secondary_ink())
                                .wrap()
                                .wrap_anywhere()
                                .w_full(),
                        ),
                ),
        )
}

/// Quiet top-bar text toggle: muted ink when off, warm accent with a hairline underline when on.
fn render_topbar_toggle(
    key: &'static str,
    label: &'static str,
    width: f32,
    on: bool,
    press: fn(&mut ReaderShell, &mut Tx),
) -> El {
    let color = if on { accent_ink() } else { secondary_ink() };
    let mut span = Span::new(0, label.len()).color(color);
    if on {
        span = span.underline(color);
    }
    row()
        .key(key)
        .w(width)
        .h(18.0)
        .items_center()
        .justify_end()
        .radius(3.0)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(format!("{label}, {}", if on { "on" } else { "off" }))
        .on_press(move |st: &mut ReaderState, tx: &mut Tx| press(&mut st.reader, tx))
        .child(
            text(label)
                .font(top_hint_font())
                .color(color)
                .spans(vec![span]),
        )
}

fn hint_width(label: &str) -> f32 {
    metrics::plex_sans_medium().measure_px(label, 11.5).ceil() + 1.0
}

/// Top-left corner of the selection toolbar: above the first selected line, or below the last
/// one when the top bar is in the way, and always inside the window.
fn toolbar_position(first: [f32; 4], last: [f32; 4], width: f32, window: (f32, f32)) -> (f32, f32) {
    let above = first[1] - TOOLBAR_GAP - TOOLBAR_H;
    let min_y = TOPBAR_H + TOOLBAR_GAP;
    let y = if above >= min_y {
        above
    } else {
        last[1] + last[3] + TOOLBAR_GAP
    };
    let max_x = (window.0 - SCROLLBAR_W - TOOLBAR_EDGE - width).max(TOOLBAR_EDGE);
    let max_y = (window.1 - TOOLBAR_EDGE - TOOLBAR_H).max(min_y);
    (first[0].clamp(TOOLBAR_EDGE, max_x), y.clamp(min_y, max_y))
}

/// Soft warm shadow under everything that floats over the page.
fn slip_shadow() -> rune::Shadow {
    rune::Shadow {
        y: 2.0,
        blur: 8.0,
        color: Color::srgb(0x221C16).alpha(0.10),
        ..Default::default()
    }
}

/// Firmer than `hairline()`: the toolbar covers prose, so its edge has to read against text.
fn toolbar_border() -> Color {
    Color::srgb(0xCFC8BA)
}

fn render_selection_toolbar(action: SelectionAction, rects: &[[f32; 4]], window: (f32, f32)) -> Option<El> {
    let (&first, &last) = (rects.first()?, rects.last()?);
    let label = action.label();
    let width = hint_width(label) + 2.0 * TOOLBAR_PAD_X;
    let (x, y) = toolbar_position(first, last, width, window);
    Some(
        el().key("reader:selection:toolbar")
            .pin(Some(x), Some(y), None, None)
            .w(width)
            .h(TOOLBAR_H)
            .fill(paper())
            .border(1.0, toolbar_border())
            .box_shadow(slip_shadow())
            .radius(4.0)
            .role("toolbar")
            .label("Selection")
            .keeps_text_selection()
            .child(
                row()
                    .key("reader:selection:highlight")
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .radius(4.0)
                    .cursor(Cursor::Pointer)
                    .hover_fill(card_bg())
                    .role("button")
                    .label(label)
                    .on_press(|st: &mut ReaderState, tx: &mut Tx| {
                        st.reader.toggle_highlight(tx);
                    })
                    .child(text(label).font(top_hint_font()).color(secondary_ink())),
            ),
    )
}

fn header_fits(title: &str, width: f32) -> bool {
    let caps = title.to_uppercase();
    let tracking = HEADER_FONT_SIZE * HEADER_TRACKING_EM * caps.chars().count() as f32;
    metrics::plex_sans_medium().measure_px(&caps, HEADER_FONT_SIZE) + tracking <= width - 1.0
}

/// The running head, shortened to the part before a colon when the full title does not fit.
fn running_title_text(title: &str, width: f32) -> &str {
    match title.split_once(": ") {
        Some((short, _)) if !header_fits(title, width) => short,
        _ => title,
    }
}

pub fn view(s: &ReaderState, cx: &mut Cx<ReaderState>) -> El {
    let view_started = Instant::now();
    let shell = &s.reader;
    shell.perf.view_calls.set(shell.perf.view_calls.get() + 1);
    if let Some(error) = &shell.error {
        return open::accept_drops(error_view(error));
    }

    let (win_w, win_h) = cx.window_size();
    shell.view_width.set(win_w);
    let scroll_h = (win_h - TOPBAR_H).max(1.0);
    let geom = reader_column_geometry(win_w);
    let margin_mode = gloss::is_margin_mode(win_w);
    let column_w = geom.column_w;
    let metrics = shell.metrics.get();
    let max_scroll = metrics.max_y.max(0.0);
    let viewport_h = if metrics.viewport_h > 0.0 {
        metrics.viewport_h
    } else {
        scroll_h
    };
    let has_open_gloss = shell.has_glosses();
    let has_folds = shell.has_active_folds();
    let progress_text = format!("{}%", progress_percent(shell.scroll_y, max_scroll));
    let progress_w = 44.0;
    let header_gap = 12.0;
    let has_highlights = shell.highlights.has_live();
    let status_w = shell.status.as_ref().map(|status| hint_width(&status.text));
    let mut actions_w = progress_w + header_gap + SKIM_W;
    for (shown, w) in [
        (has_highlights, FOCUS_W),
        (has_folds, UNFOLD_ALL_W),
        (has_open_gloss, TOP_HINT_W),
        (status_w.is_some(), status_w.unwrap_or(0.0)),
    ] {
        if shown {
            actions_w += header_gap + w;
        }
    }
    let title_room = if margin_mode {
        (geom.column_w - header_gap - progress_w).min(
            column_w + gloss::MARGIN_GUTTER + gloss::MARGIN_CARD_W - actions_w - header_gap,
        )
    } else {
        geom.column_w - actions_w - header_gap
    };
    // A passing message may take the title's room, but never shows it cut off.
    let title_yields = shell.status.is_some()
        && !header_fits(running_title_text(&shell.title, title_room), title_room);
    let title_w = title_room.max(if title_yields { 0.0 } else { 80.0 });
    let topbar_left = geom.page_pad;
    let topbar_right = if margin_mode {
        // In wide mode the quiet action cluster right-aligns to the outer edge of the margin
        // lane, leaving the column-width running title completely untruncated.
        (win_w
            - (geom.page_pad + column_w + gloss::MARGIN_GUTTER + gloss::MARGIN_CARD_W))
            .max(0.0)
    } else {
        (win_w - (geom.page_pad + geom.column_w)).max(0.0)
    };
    let title_tracking = HEADER_FONT_SIZE * HEADER_TRACKING_EM;
    let show_header_title = running_title_visible(
        shell.leading_h1,
        shell.scroll_y,
        shell.h1_bottom_doc,
    );
    let mut title_slot = row()
        .key("reader:title")
        .w(title_w)
        .h(16.0)
        .items_center()
        .label(shell.title.clone());
    if show_header_title && !title_yields {
        title_slot = title_slot.child(
            text(running_title_text(&shell.title, title_w))
                .key("reader:header:title")
                .font(header_sans_font(500.0, 16.0).tracking(title_tracking))
                .text_case(TextCase::Uppercase)
                .color(secondary_ink())
                .w(title_w)
                .truncate()
                .label(shell.title.clone()),
        );
    }

    let progress_row = row()
        .key("reader:progress")
        .w(progress_w)
        .justify_end()
        .role("status")
        .label(progress_text.clone())
        .child(
            text(progress_text.as_str())
                .font(header_sans_font(500.0, 16.0))
                .font_features([(*b"tnum", 1)])
                .color(secondary_ink()),
        );
    // Conditional actions mount left of the folio, so the folio and `Skim` never move, and
    // `Focus` holds still beside them while the others come and go.
    let topbar_right_el = {
        let mut right_group = row().gap(header_gap).items_center();
        if let (Some(status), Some(w)) = (&shell.status, status_w) {
            right_group = right_group.child(
                row()
                    .key("reader:topbar:status")
                    .w(w)
                    .justify_end()
                    .role("status")
                    .label(status.text.clone())
                    .child(
                        text(status.text.as_str())
                            .font(top_hint_font())
                            .color(secondary_ink()),
                    ),
            );
        }
        if has_folds {
            let unfold_color = if shell.hovered_unfold_all {
                accent_ink()
            } else {
                secondary_ink()
            };
            let unfold_btn = row()
                .key("reader:topbar:unfold-all")
                .w(UNFOLD_ALL_W)
                .h(18.0)
                .items_center()
                .justify_end()
                .radius(3.0)
                .cursor(Cursor::Pointer)
                .role("button")
                .label("Unfold All")
                .hover_fill(hairline())
                .on_hover_change(|st: &mut ReaderState, inside: bool, tx: &mut Tx| {
                    if st.reader.hovered_unfold_all != inside {
                        st.reader.hovered_unfold_all = inside;
                        tx.instant();
                    }
                })
                .on_press(|st: &mut ReaderState, tx: &mut Tx| {
                    st.reader.unfold_all_folds(tx);
                })
                .child(
                    text("Unfold All")
                        .font(top_hint_font())
                        .color(unfold_color),
                );
            right_group = right_group.child(unfold_btn);
        }
        if has_open_gloss {
            let reset_btn = row()
                .key("reader:topbar:reset")
                .w(TOP_HINT_W)
                .h(18.0)
                .items_center()
                .justify_end()
                .radius(3.0)
                .role("button")
                .label("Esc · Close")
                .hover_fill(hairline())
                .on_press(|st: &mut ReaderState, tx: &mut Tx| {
                    st.reader.close_all_glosses(tx);
                })
                .child(
                    text("Esc · Close")
                        .font(top_hint_font())
                        .color(secondary_ink()),
                );
            right_group = right_group.child(reset_btn);
        }
        if has_highlights {
            right_group = right_group.child(render_topbar_toggle(
                "reader:topbar:focus",
                "Focus",
                FOCUS_W,
                shell.focus.is_some(),
                |shell, tx| {
                    shell.toggle_focus(tx);
                },
            ));
        }
        right_group.child(progress_row).child(render_topbar_toggle(
            "reader:topbar:skim",
            "Skim",
            SKIM_W,
            shell.wear.skim,
            |shell, tx| shell.set_skim(!shell.wear.skim, tx),
        ))
    };

    let topbar = row()
        .key("reader:topbar")
        .w_full()
        .h(TOPBAR_H)
        .pl(topbar_left)
        .pr(topbar_right)
        .gap(header_gap)
        .center_y()
        .justify_between()
        .fill(paper())
        .border_sides([0.0, 0.0, 1.0, 0.0], hairline())
        .raise()
        .child(title_slot)
        .child(topbar_right_el);

    let effective_cfg = pipeline_config(margin_mode);
    shell.perf.gloss_layouts.set(shell.perf.gloss_layouts.get() + 1);
    let layout = shell.pipeline.layout(&shell.gloss_blocks, &effective_cfg);
    let placements = layout.placements();
    let margins = block_margin_sequence(&shell.blocks);
    let origin_offset = shell
        .gloss_blocks
        .first()
        .map(|b| b.y0.0.to_f32_px())
        .unwrap_or(0.0);
    let measured = shell.gloss_blocks.len() == shell.blocks.len() && !shell.gloss_blocks.is_empty();
    let segments: Vec<FoldSegment> = if measured && !layout.fold_layout().segments().is_empty() {
        layout.fold_layout().segments().to_vec()
    } else if shell.blocks.is_empty() {
        Vec::new()
    } else {
        vec![FoldSegment {
            doc_y0: ExpandedY(SubPx(0)),
            doc_y1: ExpandedY(SubPx(0)),
            screen_y0: ScreenY(SubPx(0)),
            screen_h: SubPx(0),
            kind: SegmentKind::Focus {
                start_block: 0,
                end_block: shell.blocks.len() - 1,
            },
        }]
    };

    let mut interlines: Vec<Vec<ScreenGlossPlacement>> = vec![Vec::new(); shell.blocks.len()];
    if !margin_mode {
        for &p in placements {
            if let ScreenGlossPlacement::Interline { anchor_block, .. } = p
                && anchor_block < interlines.len()
            {
                interlines[anchor_block].push(p);
            }
        }
        for list in &mut interlines {
            list.sort_by_key(|p| match *p {
                ScreenGlossPlacement::Interline { y0, .. } => y0.0,
                _ => SubPx(0),
            });
        }
    }

    let mut column = col()
        .key("reader:column")
        .selection_group(true)
        .on_selection_change(|st: &mut ReaderState, change: &rune::SelectionChange, tx: &mut Tx| {
            st.reader.on_selection_change(change, tx);
        })
        .w(column_w)
        .pt(0.0)
        .pb(BOTTOM_PADDING)
        .gap(0.0);
    let mut prev_was_fold = false;
    for seg in &segments {
        match seg.kind {
            SegmentKind::Focus {
                start_block,
                end_block,
            } => {
                for idx in start_block..=end_block {
                    let Some(block) = shell.blocks.get(idx) else {
                        continue;
                    };
                    let (orig_top, bottom) = margins.get(idx).copied().unwrap_or((0.0, 0.0));
                    let effective_top = if prev_was_fold { 0.0 } else { orig_top };
                    let mut visible_cards: Vec<ScreenGlossPlacement> = interlines
                        .get(idx)
                        .map(|cards| {
                            cards
                                .iter()
                                .filter(|p| matches!(p, ScreenGlossPlacement::Interline { .. }))
                                .copied()
                                .collect()
                        })
                        .unwrap_or_default();
                    visible_cards.sort_by_key(|p| match *p {
                        ScreenGlossPlacement::Interline { y0, .. } => y0.0,
                        _ => SubPx(0),
                    });
                    // Open cards sit inside the block's bottom margin, which stays the same in all.
                    let (block_mb, card_mb) = match block.kind {
                        _ if visible_cards.is_empty() => (bottom, 0.0),
                        BlockKind::Table(_) => {
                            let gap = TABLE_GLOSS_GAP.min(bottom);
                            (gap, bottom - gap)
                        }
                        _ => (0.0, bottom),
                    };
                    let is_h1 = idx == 0 && shell.leading_h1;
                    let cue_sig = block_cue_signature(shell, idx);
                    let collapsible = fold::section_for_heading(&shell.sections, idx).is_some();
                    let block_el = memo(
                        format!("reader:block:{idx}"),
                        (
                            column_w.to_bits(),
                            effective_top.to_bits(),
                            block_mb.to_bits(),
                            cue_sig,
                            shell.highlights.signature(idx),
                            search::signature(shell, idx),
                            shell.generation,
                        ),
                        || {
                            shell
                                .perf
                                .block_builds
                                .set(shell.perf.block_builds.get() + 1);
                            let block_el = render_block(shell, idx, block, column_w, effective_top, block_mb);
                            let block_el = match shell.wear.block_opacity.get(idx) {
                                Some(ink) => block_el.live_opacity(ink),
                                None => block_el,
                            };
                            let block_el = block_el.on_hover_change(
                                move |st: &mut ReaderState, inside: bool, tx: &mut Tx| {
                                    st.reader.on_block_hover(idx, inside, tx);
                                },
                            );
                            block_el.on_layout_tx(
                                move |st: &mut ReaderState, rect: [f32; 4], tx: &mut Tx| {
                                    st.reader.record_block_layout(idx, rect);
                                    if is_h1 {
                                        st.reader.record_h1_layout(rect);
                                    }
                                    if st.reader.measure_sync_pending {
                                        tx.wake_after(Duration::ZERO);
                                    }
                                    tx.live_only();
                                },
                            )
                        },
                    );
                    let block_el = if collapsible {
                        with_fold_affordance(shell, idx, effective_top, block_el)
                    } else {
                        block_el
                    };
                    column = column.child(block_el);
                    if !visible_cards.is_empty() {
                        let last = visible_cards.len() - 1;
                        for (ci, placed_card) in visible_cards.iter().enumerate() {
                            let ScreenGlossPlacement::Interline { id, height, .. } = *placed_card
                            else {
                                continue;
                            };
                            let height_px = height.to_f32_px();
                            let Some(entry) =
                                shell.pipeline.gloss_state().entry(id).copied()
                            else {
                                continue;
                            };
                            let Some(def) = shell.gloss_doc.def(id) else {
                                continue;
                            };
                            if let Some(card) = render_gloss_card(
                                shell,
                                id,
                                entry,
                                def,
                                height_px,
                                false,
                                column_w,
                            ) {
                                let mb = if ci == last { card_mb } else { 0.0 };
                                column = column.child(card.mb(mb));
                            }
                        }
                    }
                    prev_was_fold = false;
                }
            }
            SegmentKind::Fold {
                id, start_block, ..
            } => {
                let margin_top = if prev_was_fold {
                    0.0
                } else {
                    margins.get(start_block).map(|m| m.0).unwrap_or(0.0)
                };
                let folded_gloss_count = layout.folded_gloss_count(id);
                let live = shell.fold_live_height.get(&id.0);
                let spine = render_fold_spine(
                    shell,
                    seg,
                    folded_gloss_count,
                    margin_top,
                    live,
                );
                column = column.child(spine);
                prev_was_fold = true;
            }
        }
    }

    for (idx, cue) in &shell.wear.patina {
        column = column.child(wear::render_cue(
            format!("reader:wear:margin-patina:{idx}"),
            cue,
            wear::patina_color(),
            1.0,
        ));
    }

    let gutter = if win_w >= wear::PATINA_MIN_WIDTH {
        wear::PATINA_GUTTER
    } else {
        FOLD_GUTTER_STRIP
    };
    let flow = col()
        .key("reader:flow")
        .w(column_w + gutter)
        .ml(-gutter)
        .pl(gutter)
        .gap(0.0)
        .clip_x()
        .instant_changes()
        .motion(Spring::NONE)
        // Rune reports an element's layout when it is new or moves. A reload needs every block
        // measured again, moved or not, so each generation mounts afresh.
        .child(
            col()
                .key(format!("reader:document:{}", shell.generation))
                .w(column_w)
                .instant_changes()
                .motion(Spring::NONE)
                .child(column),
        );
    let mut content_row = row()
        .w_full()
        .pl(geom.page_pad)
        .gap(0.0)
        .instant_changes()
        .motion(Spring::NONE)
        .child(flow);
    if margin_mode {
        let mut lane = col()
            .key("reader:margin-lane")
            .w(gloss::MARGIN_CARD_W)
            .h_full()
            .gap(0.0)
            .instant_changes()
            .motion(Spring::NONE);
        let slots = margin_card_slots(shell, &layout);
        for slot in &slots {
            let height_px = placements.iter().find_map(|p| match *p {
                ScreenGlossPlacement::Margin { id, height, .. }
                | ScreenGlossPlacement::Interline { id, height, .. }
                | ScreenGlossPlacement::DimOverlay { id, height, .. }
                    if id == slot.id =>
                {
                    Some(height.to_f32_px())
                }
                _ => None,
            });
            let Some(height_px) = height_px else {
                continue;
            };
            let Some(entry) = shell.pipeline.gloss_state().entry(slot.id).copied() else {
                continue;
            };
            let Some(def) = shell.gloss_doc.def(slot.id) else {
                continue;
            };
            if let Some(card) = render_gloss_card(
                shell,
                slot.id,
                entry,
                def,
                height_px,
                true,
                column_w,
            ) {
                lane = lane.child(card);
            }
        }
        if let Some(hovered_id) = shell.hovered_spine
            && let Some((desired_y, fold_id)) =
                layout.fold_layout().segments().iter().find_map(|seg| match seg.kind {
                    SegmentKind::Fold { id, .. } if id.0 == hovered_id => Some((
                        origin_offset + seg.screen_y0.0.to_f32_px() + FOLD_SURFACE_BREATH,
                        id,
                    )),
                    _ => None,
                })
            && shell
                .pipeline
                .fold_state()
                .folds()
                .iter()
                .any(|fold| fold.id == fold_id && fold.target_bps.0 > 0)
        {
            let spec = fold_peek_spec(shell, fold_id);
            let card_h = spec.card_height();
            let visible_top = shell.scroll_y.max(0.0);
            let min_y = visible_top + 4.0;
            let max_y = visible_top + scroll_h - card_h - 4.0;
            let occupied: Vec<(f32, f32)> = slots
                .iter()
                .filter(|slot| slot.rect[3] > 0.5)
                .map(|slot| (slot.rect[1], slot.rect[1] + slot.rect[3]))
                .collect();
            if max_y >= min_y
                && let Some(peek_y) =
                    fold::place_peek_y(desired_y, card_h, min_y, max_y, &occupied)
            {
                lane = lane.child(render_fold_peek(fold_id, peek_y, &spec));
            }
        }
        content_row = content_row.child(el().w(gloss::MARGIN_GUTTER)).child(lane);
    }

    let metrics_rc = shell.metrics.clone();
    let viewport = col()
        .key("reader:viewport")
        .w_full()
        .h(scroll_h)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(move |pos: ScrollPos| {
            metrics_rc.set(ScrollMetrics {
                offset_y: pos.offset[1],
                max_y: pos.max[1],
                viewport_h: pos.viewport[1],
                content_h: pos.max[1] + pos.viewport[1],
            });
        })
        .child(content_row);
    let viewport = match &shell.search {
        Some(_) => viewport.scroll_margin(search::REVEAL_MARGIN),
        None => viewport,
    };

    let thumb = thumb_geometry(shell.scroll_y, max_scroll, viewport_h, scroll_h);
    let mut rail = col()
        .key("reader:scrollbar")
        .w(SCROLLBAR_W)
        .h(scroll_h)
        .gap(0.0)
        .items_center()
        .role("scrollbar")
        .label("Reading progress")
        .on_press(|st: &mut ReaderState, tx: &mut Tx| {
            on_scrollbar_press(&mut st.reader, tx);
        });
    // Wear marks come first so the thumb always paints over them.
    for (idx, cue) in &shell.wear.rail {
        rail = rail.child(wear::render_cue(
            format!("reader:wear:rail-mark:{idx}"),
            cue,
            wear::rail_mark_color(),
            0.0,
        ));
    }
    if thumb.offset > 0.01 {
        rail = rail.child(el().w(SCROLLBAR_W).h(thumb.offset));
    }
    rail = rail.child(
        el().key("reader:scroll-thumb")
            .w(SCROLL_THUMB_W)
            .h(thumb.height)
            .radius(4.0)
            .fill(thumb_color())
            .hover_fill(thumb_hover_color()),
    );
    let scrollbar = rail.pin(
        Some((win_w - SCROLLBAR_W).max(0.0)),
        Some(TOPBAR_H),
        None,
        None,
    );

    let root = el().key("reader:root")
        .w_full()
        .h_full()
        .instant_changes()
        .motion(Spring::NONE)
        .fill(paper())
        .on_wheel(|st: &mut ReaderState, ev: WheelEvent, tx: &mut Tx| {
            on_wheel(&mut st.reader, ev, tx)
        })
        // Observing moves gives each one a frame, whose `poll` counts it as reading engagement.
        .on_pointer_move_local(|_: &mut ReaderState, _: PointerEvent, tx: &mut Tx| {
            tx.live_only();
        })
        .child(col().w_full().h_full().child(topbar).child(viewport))
        .child(scrollbar);
    let root = open::accept_drops(root);
    // Reading the boxes re-runs the view whenever they move, so only do it while they are used.
    let root = match shell
        .selection_toolbar
        .and_then(|action| render_selection_toolbar(action, &cx.selection_rects(), (win_w, win_h)))
    {
        Some(toolbar) => root.child(toolbar),
        None => root,
    };
    let root = match &shell.link_preview {
        Some(preview) => root.child(links::render_link_preview(preview, win_w)),
        None => root,
    };
    let root = match (&shell.pending_open, &shell.search) {
        (Some(pending), _) => root.child(open::render_confirm(shell, pending, win_w, topbar_right)),
        (None, Some(search)) => root.child(search::render_slip(search, win_w, topbar_right)),
        (None, None) => root,
    };
    let elapsed_ns = view_started.elapsed().as_nanos() as u64;
    shell
        .perf
        .view_ns
        .set(shell.perf.view_ns.get().saturating_add(elapsed_ns));
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes;
    use rune::{Env, Runtime};

    fn reader_state(shell: ReaderShell) -> ReaderState {
        ReaderState {
            reader: shell,
            scene: SceneId::Reader,
            ..ReaderState::default()
        }
    }

    fn install_reader_fonts(rt: &mut Runtime<ReaderState>) {
        for &font in READER_FONTS {
            let _ = rt.add_static_font(font);
        }
        rt.set_font_families(DEFAULT_SANS_FAMILY, DEFAULT_MONO_FAMILY);
    }

    fn render_reader(shell: ReaderShell, size: (f32, f32)) -> Runtime<ReaderState> {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(reader_state(shell), scenes::view, size, env);
        rt.poll = Some(crate::scenes::poll);
        rt.on_key = Some(crate::scenes::on_key);
        install_reader_fonts(&mut rt);
        rt.frame(0.0);
        rt
    }

    #[test]
    fn scroll_clamps_strictly_to_range() {
        assert_eq!(clamp_scroll(-50.0, 500.0), 0.0);
        assert_eq!(clamp_scroll(250.0, 500.0), 250.0);
        assert_eq!(clamp_scroll(999.0, 500.0), 500.0);
        assert_eq!(clamp_scroll(120.0, 0.0), 0.0);
        assert_eq!(clamp_scroll(120.0, -10.0), 0.0);
        assert_eq!(clamp_scroll(f32::NAN, 500.0), 0.0);
        assert_eq!(clamp_scroll(f32::INFINITY, 500.0), 0.0);
        assert_eq!(clamp_scroll(10.0, f32::NAN), 0.0);
    }

    #[test]
    fn progress_and_thumb_are_proportional() {
        assert_eq!(progress_percent(0.0, 1000.0), 0);
        assert_eq!(progress_percent(250.0, 1000.0), 25);
        assert_eq!(progress_percent(1000.0, 1000.0), 100);
        assert_eq!(progress_percent(500.0, 0.0), 0);
        assert_eq!(progress_percent(1200.0, 1000.0), 100);

        let top = thumb_geometry(0.0, 1000.0, 500.0, 800.0);
        let mid = thumb_geometry(500.0, 1000.0, 500.0, 800.0);
        let bottom = thumb_geometry(1000.0, 1000.0, 500.0, 800.0);
        assert!((top.height - 800.0 * 500.0 / 1500.0).abs() < 0.01);
        assert_eq!(top.offset, 0.0);
        assert!(mid.offset > top.offset);
        assert!((bottom.offset + bottom.height - 800.0).abs() < 0.01);
        assert_eq!(bottom.height, top.height);

        let short = thumb_geometry(50.0, 0.0, 500.0, 800.0);
        assert_eq!(short.height, 800.0);
        assert_eq!(short.offset, 0.0);
    }

    #[test]
    fn responsive_breakpoint_switches_at_1060() {
        assert!(!is_wide_width(1059.9));
        assert!(is_wide_width(1060.0));
        assert!(is_wide_width(1280.0));

        let wide = column_geometry(1280.0);
        assert!(wide.wide);
        assert_eq!(wide.column_w, 660.0);
        assert!(wide.page_pad >= WIDE_LEFT_MIN);
        assert!(wide.page_pad >= 1280.0 * 0.14 && wide.page_pad <= 1280.0 * 0.16);
        assert!((wide.page_pad - 192.0).abs() < 0.01);
        let wide_min = column_geometry(1060.0);
        assert!(wide_min.wide);
        assert!(wide_min.page_pad >= WIDE_LEFT_MIN);
        assert!(wide_min.page_pad >= 1060.0 * 0.14 && wide_min.page_pad <= 1060.0 * 0.16);
        // Generous right outer margin (future marginalia lane) is the remainder.
        assert!(1280.0 - wide.page_pad - wide.column_w > 400.0);

        let narrow = column_geometry(760.0);
        assert!(!narrow.wide);
        assert!(narrow.column_w <= 660.0);
        assert!((narrow.column_w - 660.0).abs() < 0.01);
        assert!((narrow.page_pad - 50.0).abs() < 0.01);
        let narrower = column_geometry(700.0);
        assert_eq!(narrower.column_w, 636.0);
        assert_eq!(narrower.page_pad, 32.0);

        let stress = column_geometry(520.0);
        assert!(!stress.wide);
        assert_eq!(stress.column_w, 456.0);
        assert_eq!(stress.page_pad, 32.0);
        let rail_x = 520.0 - SCROLLBAR_W;
        assert!(stress.page_pad + stress.column_w <= rail_x - RAIL_CLEARANCE);
    }

    #[test]
    fn key_map_covers_reader_shortcuts() {
        assert_eq!(
            scroll_command_for_key(&Key::Down, 800.0),
            Some(ScrollCommand::Relative(48.0))
        );
        assert_eq!(
            scroll_command_for_key(&Key::Text("j".into()), 800.0),
            Some(ScrollCommand::Relative(48.0))
        );
        assert_eq!(
            scroll_command_for_key(&Key::Up, 800.0),
            Some(ScrollCommand::Relative(-48.0))
        );
        assert_eq!(
            scroll_command_for_key(&Key::Text("k".into()), 800.0),
            Some(ScrollCommand::Relative(-48.0))
        );
        match scroll_command_for_key(&Key::PageDown, 800.0) {
            Some(ScrollCommand::Relative(d)) => assert!((d - 680.0).abs() < 0.01),
            other => panic!("unexpected page down mapping: {other:?}"),
        }
        match scroll_command_for_key(&Key::Text(" ".into()), 800.0) {
            Some(ScrollCommand::Relative(d)) => assert!((d - 680.0).abs() < 0.01),
            other => panic!("unexpected space mapping: {other:?}"),
        }
        assert_eq!(
            scroll_command_for_key(&Key::Home, 800.0),
            Some(ScrollCommand::Top)
        );
        assert_eq!(
            scroll_command_for_key(&Key::End, 800.0),
            Some(ScrollCommand::Bottom)
        );
        assert_eq!(scroll_command_for_key(&Key::Text("x".into()), 800.0), None);
    }

    #[test]
    fn missing_empty_and_unreadable_files_produce_structured_errors() {
        let dir = std::env::temp_dir();
        let tag = format!(
            "jenson-ui-m1-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let missing = dir.join(format!("{tag}-missing.md"));
        let shell = ReaderShell::from_path(&missing);
        let err = shell.error.clone().expect("missing file must produce error");
        assert_eq!(err.kind, LoadErrorKind::NotFound);
        assert!(err.message().contains("missing.md"));
        assert!(shell.blocks.is_empty());

        let empty = dir.join(format!("{tag}-empty.md"));
        std::fs::write(&empty, "   \n\t\n").unwrap();
        let shell_empty = ReaderShell::from_path(&empty);
        let err_empty = shell_empty.error.clone().expect("empty file must produce error");
        assert_eq!(err_empty.kind, LoadErrorKind::Empty);
        assert!(err_empty.message().contains("empty"));
        let _ = std::fs::remove_file(&empty);

        let shell_dir = ReaderShell::from_path(&dir);
        assert!(shell_dir.error.is_some(), "directory path must produce an error state");

        let denied = ReaderShell::from_io_error(
            "secret.md".to_string(),
            &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "permission denied"),
        );
        let err_denied = denied.error.clone().expect("io error must produce error state");
        assert_eq!(err_denied.kind, LoadErrorKind::Unreadable);
        assert!(err_denied.message().contains("secret.md"));

        let state = ReaderState {
            reader: ReaderShell::from_path(&missing),
            scene: SceneId::Reader,
            ..ReaderState::default()
        };
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(state, scenes::view, (1280.0, 800.0), env);
        install_reader_fonts(&mut rt);
        rt.frame(0.0);
        assert!(rt.find("reader:error").is_some(), "error state must mount reader:error");
        assert!(rt.find("reader:column").is_none(), "error state must not mount the document column");
    }

    #[test]
    fn bundled_paper_renders_quiet_shell_with_semantic_keys() {
        let rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        for key in [
            "reader:topbar",
            "reader:title",
            "reader:progress",
            "reader:viewport",
            "reader:column",
            "reader:block:0",
            "reader:scrollbar",
            "reader:scroll-thumb",
        ] {
            assert!(rt.find(key).is_some(), "missing semantic key {key}");
        }
        assert!(rt.find("reader:error").is_none());
        let els = rt.elements();
        let column = els.iter().find(|e| e.key.as_deref() == Some("reader:column")).expect("column");
        assert!(column.rect[2] <= 660.05, "wide column must be <= 660 px, got {}", column.rect[2]);
        assert!(column.rect[0] >= 96.0, "wide page left breathing margin must be >= 96 px");
        let progress = els.iter().find(|e| e.key.as_deref() == Some("reader:progress")).expect("progress");
        assert_eq!(progress.label.as_deref(), Some("0%"));
        let title = els.iter().find(|e| e.key.as_deref() == Some("reader:title")).expect("title");
        assert!(title.label.as_deref().unwrap_or("").contains("Margin as a Medium"));
        assert!(
            els.iter().all(|e| e.key.as_deref() != Some("reader:header:title")),
            "running title must be suppressed while the opening H1 is visible"
        );
        let topbar = els.iter().find(|e| e.key.as_deref() == Some("reader:topbar")).expect("topbar");
        assert_eq!(topbar.rect[3], TOPBAR_H);
        assert!(!els.iter().any(|e| e.text_cut), "default shell must not cut text");
        let block_count = els
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("reader:block:")))
            .count();
        assert!(block_count >= 20, "expected the full sample essay, got {block_count} blocks");
    }

    #[test]
    fn resolved_fonts_and_scale_match_bringhurst_roles() {
        let rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        let els = rt.elements();
        let style_for = |prefix: &str| -> rune::ResolvedTextStyle {
            els.iter()
                .find(|e| {
                    e.key.as_deref().is_none_or(|k| k.starts_with("reader:text:"))
                        && e.text_style.is_some()
                        && e.text
                            .as_deref()
                            .is_some_and(|t| t.starts_with(prefix))
                })
                .and_then(|e| e.text_style.clone())
                .unwrap_or_else(|| panic!("missing text starting with {prefix:?}"))
        };

        let h1 = style_for("The Margin as a Medium");
        assert_eq!(h1.family.as_deref(), Some(SERIF_FAMILY));
        assert_eq!(h1.size, 30.0);
        assert_eq!(h1.weight, 600.0);
        assert_eq!(h1.line_height, 38.0);
        assert!(!h1.italic);

        let body = style_for("A scientific paper");
        assert_eq!(body.family.as_deref(), Some(SERIF_FAMILY));
        assert_eq!(body.size, 18.0);
        assert_eq!(body.weight, 400.0);
        assert_eq!(body.line_height, 28.0);
        assert!(!body.italic);

        let h2 = style_for("1. Reading Is Not Passive Reception");
        assert_eq!(h2.family.as_deref(), Some(SERIF_FAMILY));
        assert_eq!(h2.size, 22.0);
        assert_eq!(h2.weight, 500.0);
        assert_eq!(h2.line_height, 28.0);

        let h3 = style_for("1.1 The Cost of Friction");
        assert_eq!(h3.family.as_deref(), Some(SERIF_FAMILY));
        assert_eq!(h3.size, 18.0);
        assert_eq!(h3.weight, 400.0);
        assert_eq!(h3.line_height, 28.0);
        assert!(h3.italic);

        let quote = style_for("The page is not a mirror");
        assert_eq!(quote.family.as_deref(), Some(SERIF_FAMILY));
        assert_eq!(quote.size, 17.0);
        assert_eq!(quote.line_height, 28.0);
        assert!(quote.italic);

        let code = style_for("∑_{i=1}");
        assert_eq!(code.family.as_deref(), Some(DEFAULT_MONO_FAMILY));
        assert_eq!(code.size, 14.5);
        assert_eq!(code.line_height, 22.0);

        let progress_text = els
            .iter()
            .find(|e| e.text.as_deref() == Some("0%") && e.text_style.is_some())
            .expect("progress folio text");
        let progress_style = progress_text.text_style.clone().unwrap();
        assert_eq!(progress_style.family.as_deref(), Some(HEADER_SANS_FAMILY));
        assert_eq!(progress_style.size, 12.0);

        assert!(els.iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains('α') && t.contains('θ'))));
        assert!(els.iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains('∑'))));
    }

    #[test]
    fn bundled_paper_applies_smart_punctuation_and_citation_glue() {
        let shell = ReaderShell::bundled();
        let quote = shell
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Quote))
            .expect("sample quote");
        assert!(quote.label.starts_with("The page is not a mirror"));
        assert!(quote.label.contains("author’s"));
        assert!(quote.label.ends_with("together."));

        let reference = shell
            .blocks
            .iter()
            .find(|b| b.label.contains("Journal of Reading Interfaces"))
            .expect("reference paragraph");
        assert!(reference.label.contains("“The Margin as a Medium,”"));
        assert!(reference.label.contains("41–58") || reference.label.contains("41-58"));

        let first_para = shell
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Paragraph))
            .expect("first paragraph");
        assert!(first_para.label.contains("thinking\u{00A0}[1]."));
        assert!(!first_para.label.contains("thinking [1]"));

        for block in shell.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Code)) {
            assert!(!block.text.contains('\u{00A0}'));
            assert!(!block.text.contains('“'));
            assert!(!block.text.contains('”'));
            assert!(!block.text.contains('’'));
            assert!(!block.text.contains('–'));
            assert!(!block.text.contains('—'));
            assert!(!block.text.contains('…'));
        }
    }

    #[test]
    fn wheel_scroll_updates_progress_and_clamps_at_bottom() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        let before_b0 = rt.presented("reader:block:0").expect("block 0").0[1];
        let before_thumb = rt.presented("reader:scroll-thumb").expect("thumb").0[1];
        rt.wheel_event(WheelEvent::new(0.0, -200.0).at(640.0, 420.0));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.reader.scroll_y > 0.0, "wheel must scroll down");
        let after_b0 = rt.presented("reader:block:0").expect("block 0").0[1];
        let after_thumb = rt.presented("reader:scroll-thumb").expect("thumb").0[1];
        assert!(after_b0 < before_b0, "content must move upward when scrolling down");
        assert!(after_thumb > before_thumb, "thumb must move downward when scrolling down");
        let progress = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("reader:progress"))
            .and_then(|e| e.label)
            .unwrap_or_default();
        assert_ne!(progress, "0%", "progress must advance after scrolling");

        rt.wheel_event(WheelEvent::new(0.0, -100_000.0).at(640.0, 420.0));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let max = rt.state.reader.metrics.get().max_y;
        assert!(max > 0.0);
        assert_eq!(rt.state.reader.scroll_y, max, "scroll must clamp at max_scroll");
        let bottom_progress = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("reader:progress"))
            .and_then(|e| e.label)
            .unwrap_or_default();
        assert_eq!(bottom_progress, "100%");
    }

    #[test]
    fn narrow_viewport_reflows_within_bounds() {
        let rt = render_reader(ReaderShell::bundled(), (760.0, 800.0));
        let els = rt.elements();
        let column = els.iter().find(|e| e.key.as_deref() == Some("reader:column")).expect("column");
        assert!(column.rect[2] <= 660.05, "narrow column must be <= 660 px, got {}", column.rect[2]);
        assert!(!els.iter().any(|e| e.text_cut), "narrow layout must not cut text");
        for e in els.iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("reader:block:"))) {
            assert!(e.rect[0] >= -0.01, "block starts left of viewport: {:?}", e.rect);
            assert!(e.rect[0] + e.rect[2] <= 760.05, "block overflows narrow viewport: {:?}", e.rect);
        }
    }

    #[test]
    fn narrow_520_reflows_without_scrollbar_collision() {
        let rt = render_reader(ReaderShell::bundled(), (520.0, 800.0));
        let els = rt.elements();
        let column = els.iter().find(|e| e.key.as_deref() == Some("reader:column")).expect("column");
        let rail = els.iter().find(|e| e.key.as_deref() == Some("reader:scrollbar")).expect("scrollbar");
        assert!(column.rect[2] <= 660.05);
        assert!(column.rect[0] >= 0.0);
        let col_right = column.rect[0] + column.rect[2];
        assert!(
            col_right <= rail.rect[0] - RAIL_CLEARANCE + 0.05,
            "column right {col_right} must stay clear of scrollbar rail at {}",
            rail.rect[0]
        );
        assert!(rail.rect[0] + rail.rect[2] <= 520.05, "scrollbar rail must remain inside viewport");
        let thumb = els.iter().find(|e| e.key.as_deref() == Some("reader:scroll-thumb")).expect("thumb");
        assert!(thumb.rect[0] >= rail.rect[0] - 0.01);
        assert!(thumb.rect[0] + thumb.rect[2] <= rail.rect[0] + rail.rect[2] + 0.01);
        assert!(thumb.rect[1] >= rail.rect[1] - 0.01);
        assert!(thumb.rect[1] + thumb.rect[3] <= rail.rect[1] + rail.rect[3] + 0.01);

        let blocks: Vec<_> = els
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("reader:block:")))
            .collect();
        assert!(blocks.len() >= 20);
        for block in &blocks {
            assert!(block.rect[0] >= -0.01, "block starts left of 520px viewport: {:?}", block.rect);
            assert!(
                block.rect[0] + block.rect[2] <= rail.rect[0] - RAIL_CLEARANCE + 0.05,
                "block {} collides with scrollbar rail: {:?}",
                block.key.as_deref().unwrap_or(""),
                block.rect
            );
            assert!(!block.text_cut, "block text must not be cut at 520px");
        }
        assert!(
            els.iter().all(|e| e.key.as_deref() != Some("reader:header:title")),
            "running title stays suppressed over the opening H1 at 520px"
        );
        assert!(
            !els.iter().any(|e| e.text_cut),
            "520px layout must not cut any text while the running title is suppressed"
        );
        assert!(
            !els.iter().any(|e| e.rect[0] < -0.01 || e.rect[0] + e.rect[2] > 520.05),
            "520px layout must have zero horizontal overflow"
        );
    }

    #[test]
    fn running_title_suppressed_at_top_and_revealed_past_opening_h1() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        assert!(rt.state.reader.leading_h1, "sample paper starts with H1");
        for _ in 0..2 {
            rt.frame(1.0 / 60.0);
        }
        let els = rt.elements();
        assert!(
            els.iter().all(|e| e.key.as_deref() != Some("reader:header:title")),
            "running title must be suppressed at 0% over the opening H1"
        );
        assert!(els.iter().any(|e| e.key.as_deref() == Some("reader:title")));
        let progress = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:progress"))
            .expect("progress folio");
        assert_eq!(progress.label.as_deref(), Some("0%"));
        let topbar = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:topbar"))
            .expect("topbar");
        let progress_rect = progress.rect;
        assert_eq!(topbar.rect[3], TOPBAR_H);

        // Scrolling 100 px leaves the H1's bottom below the top bar: still suppressed.
        rt.wheel_event(WheelEvent::new(0.0, -100.0).at(640.0, 420.0));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.elements()
                .iter()
                .all(|e| e.key.as_deref() != Some("reader:header:title")),
            "running title remains suppressed while part of H1 is below the top bar"
        );

        // Scroll past the H1 bottom (118 px for the sample at 1280 px wide).
        rt.wheel_event(WheelEvent::new(0.0, -60.0).at(640.0, 420.0));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let els = rt.elements();
        let header = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:header:title"))
            .expect("running title must reveal after H1 scrolls past top bar");
        assert!(header.label.as_deref().unwrap_or("").contains("Margin as a Medium"));
        let style = header.text_style.clone().expect("header text style");
        assert_eq!(style.family.as_deref(), Some(HEADER_SANS_FAMILY));
        assert_eq!(style.size, 12.0);
        assert_eq!(style.weight, 500.0);
        assert!((style.tracking - 0.96).abs() < 0.01, "tracking = +0.08em at 12px");
        let topbar = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:topbar"))
            .expect("topbar");
        let progress = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:progress"))
            .expect("progress folio");
        assert_eq!(topbar.rect[3], TOPBAR_H, "topbar height must not shift");
        assert_eq!(progress.rect, progress_rect, "progress folio must not shift");
        assert_ne!(progress.label.as_deref(), Some("0%"));
    }

    #[test]
    fn running_title_visible_at_top_without_leading_h1() {
        let shell = ReaderShell::from_source("## Section\n\nBody text without a leading H1.\n", "article.md");
        assert!(!shell.leading_h1);
        let rt = render_reader(shell, (1280.0, 800.0));
        let els = rt.elements();
        let header = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:header:title"))
            .expect("running title must be visible from 0% without a leading H1");
        assert_eq!(header.label.as_deref(), Some("article.md"));
        let progress = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:progress"))
            .expect("progress folio");
        assert_eq!(progress.label.as_deref(), Some("0%"));
    }

    #[test]
    fn running_title_predicate_handles_threshold_and_missing_measure() {
        assert!(running_title_visible(false, 0.0, 0.0));
        assert!(!running_title_visible(true, 0.0, 0.0));
        assert!(!running_title_visible(true, 0.0, 158.0));
        assert!(!running_title_visible(true, 117.0, 158.0));
        assert!(running_title_visible(true, 118.0, 158.0));
        assert!(running_title_visible(true, 2740.0, 158.0));
    }

    #[test]
    fn fenced_code_block_renders_three_clean_lines() {
        let rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        let els = rt.elements();
        let code_block = els
            .iter()
            .find(|e| {
                e.key.as_deref().is_some_and(|k| k.starts_with("reader:block:"))
                    && e.label.as_deref().is_some_and(|l| l.starts_with("let max_scroll"))
            })
            .expect("implementation code block");
        assert!(code_block.label.as_deref().unwrap().contains("let progress"));
        assert!(
            (code_block.rect[3] - 94.0).abs() < 0.05,
            "3 lines * 22px leading + 28px padding = 94px, got {}",
            code_block.rect[3]
        );
        assert!(!code_block.text_cut);
        let code_text = els
            .iter()
            .find(|e| {
                e.key.as_deref().is_some_and(|k| k.starts_with("reader:text:"))
                    && e.text.as_deref().is_some_and(|t| t.starts_with("let max_scroll"))
            })
            .expect("code text");
        let style = code_text.text_style.clone().expect("code style");
        assert_eq!(style.family.as_deref(), Some(DEFAULT_MONO_FAMILY));
        assert_eq!(style.size, 14.5);
        assert_eq!(style.line_height, 22.0);
        assert!(!code_text.text_cut);
    }

    fn settle(rt: &mut Runtime<ReaderState>, frames: usize) {
        for _ in 0..frames {
            rt.frame(1.0 / 60.0);
        }
    }

    fn press_escape(rt: &mut Runtime<ReaderState>) {
        rt.update(|st, tx| {
            let ev = KeyEvent {
                key: Key::Escape,
                mods: rune::Mods::default(),
            };
            assert!(crate::scenes::on_key(st, &ev, tx), "Esc must be consumed while glosses are open");
        });
        rt.frame(1.0 / 60.0);
    }

    fn element_rect(rt: &Runtime<ReaderState>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    }

    fn block_rects(rt: &Runtime<ReaderState>) -> Vec<(String, [f32; 4])> {
        let mut rects: Vec<(String, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter_map(|e| {
                let key = e.key?;
                if key.starts_with("reader:block:") {
                    Some((key, e.rect))
                } else {
                    None
                }
            })
            .collect();
        rects.sort_by(|a, b| a.0.cmp(&b.0));
        rects
    }

    fn assert_same_block_rects(before: &[(String, [f32; 4])], after: &[(String, [f32; 4])]) {
        assert_eq!(before.len(), after.len());
        for ((ka, ra), (kb, rb)) in before.iter().zip(after.iter()) {
            assert_eq!(ka, kb);
            for i in 0..4 {
                assert!(
                    (ra[i] - rb[i]).abs() < 0.01,
                    "block {ka} shifted on axis {i}: {} -> {}",
                    ra[i],
                    rb[i]
                );
            }
        }
    }

    #[test]
    fn bundled_gloss_document_has_references_notation_and_prose_cues() {
        let shell = ReaderShell::bundled();
        assert_eq!(shell.gloss_doc.reference_count(), 4, "sample must define [1]-[4]");
        assert_eq!(shell.gloss_doc.term_count(), 3, "sample must define α, θ, span anchor");
        let ref1 = shell.gloss_doc.def(GlossId(1)).expect("reference [1]");
        assert_eq!(ref1.header, "REFERENCE [1]");
        assert!(
            ref1.nested_cues.iter().any(|c| c.gloss_id == GlossId(2)),
            "reference [1] must cite [2] to exercise 2nd-degree unraveling: {:?}",
            ref1.body
        );
        let alpha = shell
            .gloss_doc
            .def(GlossId(gloss::TERM_GLOSS_BASE))
            .expect("notation α");
        assert_eq!(alpha.header, "NOTATION · α");
        let theta = shell
            .gloss_doc
            .def(GlossId(gloss::TERM_GLOSS_BASE + 1))
            .expect("notation θ");
        assert_eq!(theta.header, "NOTATION · θ");
        let anchor = shell
            .gloss_doc
            .def(GlossId(gloss::TERM_GLOSS_BASE + 2))
            .expect("glossary span anchor");
        assert_eq!(anchor.header, "GLOSSARY · span anchor");
        let cue1 = shell.gloss_doc.cue_blocks[1]
            .iter()
            .find(|c| c.gloss_id == GlossId(1))
            .expect("block 1 cues [1]");
        assert_eq!(cue1.kind, CueKind::Citation);
        assert!(
            shell.gloss_doc.cue_blocks[2]
                .iter()
                .any(|c| c.gloss_id == GlossId(2)),
            "block 2 cues [2] in a nearby paragraph"
        );
        for (idx, block) in shell.blocks.iter().enumerate() {
            if matches!(block.kind, BlockKind::Code) {
                assert!(
                    shell.gloss_doc.cue_blocks[idx].is_empty(),
                    "code block {idx} must never emit cues"
                );
            }
        }
    }

    #[test]
    fn gloss_card_headers_preserve_literal_greek_case_in_serif() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.update(|st, tx| {
            st.reader
                .toggle_cue(17, GlossId(gloss::TERM_GLOSS_BASE), tx);
        });
        settle(&mut rt, 20);
        let els = rt.elements();
        let alpha = els
            .iter()
            .find(|e| {
                e.text.as_deref() == Some("α")
                    && e.path.contains("reader:gloss:margin:1000")
            })
            .expect("rendered α header label");
        let alpha_style = alpha.text_style.clone().expect("α text style");
        assert_eq!(alpha_style.family.as_deref(), Some(SERIF_FAMILY));
        assert_eq!(alpha_style.size, 13.0);
        let prefix = els
            .iter()
            .find(|e| {
                e.text.as_deref() == Some("NOTATION ·")
                    && e.path.contains("reader:gloss:margin:1000")
            })
            .expect("uppercase category prefix");
        let prefix_style = prefix.text_style.clone().expect("prefix style");
        assert_eq!(prefix_style.family.as_deref(), Some(HEADER_SANS_FAMILY));
        assert_eq!(prefix_style.size, 11.5);
        let alpha_card = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:gloss:margin:1000"))
            .expect("α margin card");
        assert_eq!(alpha_card.label.as_deref(), Some("NOTATION · α"));
        assert!(
            !els.iter().any(|e| {
                e.text.as_deref().is_some_and(|t| {
                    t.contains('Α') || t.contains('Θ') || t.contains("NOTATION · A")
                })
            }),
            "must never uppercase Greek symbols or render them as Latin A"
        );

        rt.update(|st, tx| {
            st.reader
                .toggle_cue(17, GlossId(gloss::TERM_GLOSS_BASE + 1), tx);
        });
        settle(&mut rt, 20);
        let els = rt.elements();
        let theta = els
            .iter()
            .find(|e| {
                e.text.as_deref() == Some("θ")
                    && e.path.contains("reader:gloss:margin:1001")
            })
            .expect("rendered θ header label");
        let theta_style = theta.text_style.clone().expect("θ text style");
        assert_eq!(theta_style.family.as_deref(), Some(SERIF_FAMILY));
        assert_eq!(theta_style.size, 13.0);
        let theta_card = els
            .iter()
            .find(|e| e.key.as_deref() == Some("reader:gloss:margin:1001"))
            .expect("θ margin card");
        assert_eq!(theta_card.label.as_deref(), Some("NOTATION · θ"));
        assert!(
            !els.iter().any(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|t| t.contains('Α') || t.contains('Θ'))
            }),
            "must never uppercase Greek symbols"
        );
        assert!(els.iter().all(|e| !e.text_cut));
    }

    #[test]
    fn resting_term_cue_uses_whisper_hairline_underline() {
        assert_eq!(term_cue_underline(), Color::srgb(0xC8C0B2));
        assert_ne!(term_cue_underline(), accent_ink());
    }

    #[test]
    fn measured_height_bridge_tracks_load_and_ignores_mid_scroll() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let measured: Vec<_> = rt.state.reader.gloss_blocks.clone();
        assert_eq!(measured.len(), rt.state.reader.blocks.len());
        assert!((rt.state.reader.measured_width - 1280.0).abs() < 0.01);
        assert!(measured.iter().all(|b| b.height.0 > 0));
        assert!(
            measured.windows(2).all(|w| w[0].y0.0 <= w[1].y0.0),
            "measured base block spans must be monotonic in BaseY"
        );
        rt.wheel_event(WheelEvent::new(0.0, -200.0).at(640.0, 420.0));
        settle(&mut rt, 3);
        assert_eq!(
            rt.state.reader.gloss_blocks, measured,
            "mid-scroll layout moves must not re-measure or rewrite SubPx heights"
        );
    }

    #[test]
    fn margin_cards_keep_zero_prose_shift_and_esc_restores_baseline() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        assert!(element_rect(&rt, "reader:cue:1:1").is_some(), "inline [1] cue must mount");
        assert!(element_rect(&rt, "reader:cue:2:2").is_some(), "inline [2] cue must mount");
        assert!(rt.elements().iter().all(|e| !e.text_cut), "quiet baseline must not cut text");
        let baseline = block_rects(&rt);
        assert!(baseline.len() >= 20);
        assert!(element_rect(&rt, "reader:topbar:reset").is_none());

        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        let card1 = element_rect(&rt, "reader:gloss:margin:1").expect("margin card [1]");
        assert!((card1[2] - gloss::MARGIN_CARD_W).abs() < 0.05, "card width {}", card1[2]);
        assert!(element_rect(&rt, "reader:topbar:reset").is_some(), "reset hint must mount");
        assert_same_block_rects(&baseline, &block_rects(&rt));

        rt.click("reader:cue:2:2");
        settle(&mut rt, 24);
        let card2 = element_rect(&rt, "reader:gloss:margin:2").expect("margin card [2]");
        assert!(
            card2[1] >= card1[1] + card1[3] + 12.0 - 0.05,
            "margin cards must keep >= 12px separation: {card1:?} then {card2:?}"
        );
        assert_same_block_rects(&baseline, &block_rects(&rt));
        assert!(rt.elements().iter().all(|e| !e.text_cut));

        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_none());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_none());
        assert!(element_rect(&rt, "reader:topbar:reset").is_none());
        assert_same_block_rects(&baseline, &block_rects(&rt));
        assert!(rt.state.reader.pipeline.gloss_state().entries().is_empty());
    }

    #[test]
    fn narrow_cue_routes_to_interline_and_keeps_anchor_stationary() {
        let mut rt = render_reader(ReaderShell::bundled(), (760.0, 800.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        let anchor_before = element_rect(&rt, "reader:block:1").expect("anchor block 1");
        let next_before = element_rect(&rt, "reader:block:2").expect("next block 2");

        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_none(), "narrow has no margin lane");
        let card = element_rect(&rt, "reader:gloss:interline:1").expect("interline card [1]");
        let anchor_after = element_rect(&rt, "reader:block:1").expect("anchor after");
        let next_after = element_rect(&rt, "reader:block:2").expect("next after");
        for i in 0..4 {
            assert!(
                (anchor_before[i] - anchor_after[i]).abs() < 0.01,
                "anchor block shifted on axis {i}: {} -> {}",
                anchor_before[i],
                anchor_after[i]
            );
        }
        assert!(
            (card[1] - (anchor_after[1] + anchor_after[3])).abs() < 0.5,
            "card top {} must seat beneath anchor bottom {}",
            card[1],
            anchor_after[1] + anchor_after[3]
        );
        assert!(
            (next_after[1] - (next_before[1] + card[3])).abs() < 0.5,
            "next block top {} must shift by card height {} from baseline {}",
            next_after[1],
            card[3],
            next_before[1]
        );
        for e in rt.elements() {
            assert!(
                e.rect[0] >= -0.05 && e.rect[0] + e.rect[2] <= 760.05,
                "element {:?} overflows 760px viewport: {:?}",
                e.key,
                e.rect
            );
        }
        assert!(rt.elements().iter().all(|e| !e.text_cut));

        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(element_rect(&rt, "reader:gloss:interline:1").is_none());
        assert_same_block_rects(&baseline, &block_rects(&rt));
    }

    #[test]
    fn nested_citation_unravels_second_degree_and_close_button_works() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        let parent = element_rect(&rt, "reader:gloss:margin:1").expect("parent margin card");
        assert!(element_rect(&rt, "reader:gloss:cue:1:2").is_some(), "nested [2] cue in card");
        rt.click("reader:gloss:cue:1:2");
        settle(&mut rt, 24);
        let child = element_rect(&rt, "reader:gloss:margin:2").expect("unraveled child card");
        assert!(
            child[1] >= parent[1] + parent[3] - 0.05,
            "nested card must render cleanly below parent without overlap: {parent:?} / {child:?}"
        );
        assert_same_block_rects(&baseline, &block_rects(&rt));

        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_none());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_none());
        assert_same_block_rects(&baseline, &block_rects(&rt));
    }

    #[test]
    fn responsive_geometry_switches_at_1120_and_keeps_margin_lane_clear() {
        assert!(!gloss::is_margin_mode(1119.0));
        assert!(gloss::is_margin_mode(1120.0));
        assert!(!reader_column_geometry(1119.0).wide);
        assert!(reader_column_geometry(1120.0).wide);
        assert!((reader_column_geometry(1120.0).page_pad - 64.0).abs() < 0.01);
        assert!((reader_column_geometry(1280.0).page_pad - 192.0).abs() < 0.01);
        assert!((reader_column_geometry(1200.0).page_pad - 128.0).abs() < 0.01);
        for w in [1120.0, 1121.0, 1150.0, 1200.0, 1280.0, 1400.0, 1920.0] {
            let g = reader_column_geometry(w);
            assert!(g.wide);
            assert!((g.column_w - 660.0).abs() < 0.01);
            let lhs = g.page_pad
                + g.column_w
                + gloss::MARGIN_GUTTER
                + gloss::MARGIN_CARD_W
                + gloss::MARGIN_RAIL_CLEARANCE
                + SCROLLBAR_W;
            assert!(lhs <= w + 0.001, "margin geometry overflows at {w}: lhs {lhs}");
        }
        let narrow = reader_column_geometry(760.0);
        assert!(!narrow.wide);
        assert!((narrow.column_w - 660.0).abs() < 0.01);
        assert!((narrow.page_pad - 50.0).abs() < 0.01);
        let stress = reader_column_geometry(520.0);
        assert_eq!(stress.column_w, 456.0);
        assert!(stress.page_pad + stress.column_w <= 520.0 - SCROLLBAR_W - RAIL_CLEARANCE + 0.01);
    }

    #[test]
    fn close_button_arrow_and_topbar_reset_close_glosses_cleanly() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        rt.click("reader:gloss:cue:1:2");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_some());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_some());
        // The parent's × closes it and the attached 2nd-degree child.
        rt.click("reader:gloss:close:1");
        settle(&mut rt, 30);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_none());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_none());
        assert!(element_rect(&rt, "reader:topbar:reset").is_none());
        assert_same_block_rects(&baseline, &block_rects(&rt));

        // Top-bar `Esc · Close` closes every open gloss.
        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        rt.click("reader:cue:2:2");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_some());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_some());
        rt.click("reader:topbar:reset");
        settle(&mut rt, 30);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_none());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_none());
        assert!(element_rect(&rt, "reader:topbar:reset").is_none());
        assert_same_block_rects(&baseline, &block_rects(&rt));
        assert!(rt.state.reader.pipeline.gloss_state().entries().is_empty());
    }

    #[test]
    fn third_degree_unravel_shows_subtle_depth_limit_note() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        rt.click("reader:gloss:cue:1:2");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:gloss:cue:2:3").is_some());
        rt.click("reader:gloss:cue:2:3");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:gloss:margin:3").is_some(), "depth 2 card opens");
        assert!(element_rect(&rt, "reader:gloss:cue:3:4").is_some());
        rt.click("reader:gloss:cue:3:4");
        settle(&mut rt, 24);
        assert!(
            element_rect(&rt, "reader:gloss:margin:4").is_none(),
            "depth 3 must be rejected by MAX_UNRAVEL_DEPTH"
        );
        assert!(
            element_rect(&rt, "reader:gloss:depth-limit:3").is_some(),
            "depth-limited parent shows subtle Depth limit note"
        );
        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(rt.elements().iter().all(|e| !e.text_cut));
    }

    #[test]
    fn clicking_same_gloss_from_another_paragraph_reanchors() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.click("reader:cue:2:2");
        settle(&mut rt, 24);
        let first = element_rect(&rt, "reader:gloss:margin:2").expect("card anchored at block 2");
        let block4 = element_rect(&rt, "reader:block:4").expect("block 4");
        rt.click("reader:cue:4:2");
        settle(&mut rt, 24);
        let moved = element_rect(&rt, "reader:gloss:margin:2").expect("card re-anchored at block 4");
        assert!(
            (moved[1] - block4[1]).abs() < 0.5,
            "re-anchored card top {} should align with block 4 top {}",
            moved[1],
            block4[1]
        );
        assert!(moved[1] > first[1]);
        // Clicking the current anchor again toggles closed.
        rt.click("reader:cue:4:2");
        settle(&mut rt, 30);
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_none());
    }

    #[test]
    fn gloss_chain_is_fast_bounded_and_linear() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let quiet_nodes = rt.elements().len();
        let block_count = rt.state.reader.blocks.len();
        rt.state.reader.perf.reset();
        let frames_per_open = 14usize;
        let chain_started = Instant::now();

        rt.click("reader:cue:1:1");
        settle(&mut rt, frames_per_open);
        assert!(element_rect(&rt, "reader:gloss:margin:1").is_some());
        rt.click("reader:gloss:cue:1:2");
        settle(&mut rt, frames_per_open);
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_some());
        rt.click("reader:gloss:cue:2:3");
        settle(&mut rt, frames_per_open);
        assert!(element_rect(&rt, "reader:gloss:margin:3").is_some());
        rt.click("reader:gloss:cue:3:4");
        settle(&mut rt, 4);
        assert!(element_rect(&rt, "reader:gloss:margin:4").is_none());
        assert!(element_rect(&rt, "reader:gloss:depth-limit:3").is_some());
        let wall_ms = chain_started.elapsed().as_millis();

        let p = &rt.state.reader.perf;
        let chain_nodes = rt.elements().len();
        let click_ms = p.click_ns.get() as f64 / 1_000_000.0;
        let view_ms = p.view_ns.get() as f64 / 1_000_000.0;
        let block_builds = p.block_builds.get();
        let card_builds = p.card_builds.get();
        let view_calls = p.view_calls.get();
        let step_ticks = p.gloss_step_ticks.get();
        let frames = frames_per_open * 3 + 4;
        eprintln!(
            "M2PERF wall_ms={wall_ms} click_ms={click_ms:.3} view_ms={view_ms:.3} view_calls={view_calls} block_builds={block_builds} card_builds={card_builds} block_cb={} measure_commits={} step_ticks={step_ticks} frames={frames} nodes={chain_nodes} (quiet {quiet_nodes})",
            p.block_layout_cb.get(),
            p.measure_commits.get()
        );
        assert!(rt.elements().iter().all(|e| !e.text_cut));
        assert_eq!(p.measure_commits.get(), 0, "no re-measure on gloss clicks");
        assert_eq!(p.block_layout_cb.get(), 0, "no block layout callbacks on clicks in margin mode");
        assert!(
            block_builds <= 8,
            "memoized blocks must not mean full-document rebuild per tick: {block_builds} builds for {block_count} blocks"
        );
        assert!(card_builds <= 12, "card content builds must stay linear: {card_builds}");
        let dispatch_budget_ms = if cfg!(debug_assertions) { 150.0 } else { 50.0 };
        assert!(
            click_ms < 50.0,
            "click dispatch must stay under 50 ms even in debug builds: {click_ms}"
        );
        assert!(
            click_ms + view_ms < dispatch_budget_ms,
            "four-step click dispatch + Rune view construction exceeded the debug-safe budget ({dispatch_budget_ms} ms): click {click_ms} + view {view_ms}"
        );
        assert!(
            view_calls <= 16,
            "animation must run on Live bindings, not per-tick full view commits: {view_calls} views"
        );
        assert!(
            block_builds <= 6,
            "only the blocks whose cue open-state changed may rebuild (no full-document rebuilds): {block_builds}"
        );
        assert!(card_builds <= 8, "card content builds must stay linear: {card_builds}");
        assert!(
            step_ticks <= frames as u32,
            "single virtual-clock ticker: {step_ticks} animating ticks across {frames} frames"
        );
        assert!(
            p.gloss_steps.get() <= frames as u32 + 12,
            "bounded single poll/ticker: {} poll steps across {frames} frames",
            p.gloss_steps.get()
        );
        let wall_budget_ms = if cfg!(debug_assertions) { 12_000 } else { 2_000 };
        assert!(
            wall_ms < wall_budget_ms,
            "four-step chain wall-clock stayed within the debug-safe bound ({wall_budget_ms} ms): {wall_ms} ms"
        );
        assert!(
            chain_nodes <= quiet_nodes + 4 * 64,
            "open chain node growth must be linear: {chain_nodes} vs quiet {quiet_nodes}"
        );
    }

    fn hover_key(rt: &mut Runtime<ReaderState>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("missing hover target {key}"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
    }

    fn click_fold_toggle(rt: &mut Runtime<ReaderState>, heading: usize) {
        hover_key(rt, &format!("reader:block:{heading}"));
        rt.click(&format!("reader:fold:toggle:{heading}"));
        settle(rt, 24);
    }

    #[test]
    fn pipeline_composition_folding_section_suppresses_open_gloss_and_unfold_restores() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        rt.click("reader:cue:4:2");
        settle(&mut rt, 24);
        assert!(
            element_rect(&rt, "reader:gloss:margin:2").is_some(),
            "gloss [2] opens as a margin card anchored inside Section 1"
        );

        click_fold_toggle(&mut rt, 3);
        assert!(element_rect(&rt, "reader:fold:spine:0").is_some());
        let badge = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("reader:fold:spine:gloss-badge:0"))
            .expect("folded gloss badge must mount when folded_gloss_count > 0");
        assert_eq!(badge.label.as_deref(), Some("1 gloss"));
        assert!(
            element_rect(&rt, "reader:gloss:margin:2").is_none(),
            "margin card must be suppressed while its anchor block is folded"
        );
        let cfg = pipeline_config(true);
        let layout = rt
            .state
            .reader
            .pipeline
            .layout(&rt.state.reader.gloss_blocks, &cfg);
        assert_eq!(layout.folded_gloss_count(FoldId(0)), 1);
        assert!(
            layout.placements().iter().all(|p| match *p {
                ScreenGlossPlacement::Margin { id, .. }
                | ScreenGlossPlacement::Interline { id, .. }
                | ScreenGlossPlacement::DimOverlay { id, .. } => id != GlossId(2),
            }),
            "folded anchor placement must be absent from ScreenY placements"
        );

        rt.click("reader:fold:spine:0");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:fold:spine:0").is_none());
        assert!(
            element_rect(&rt, "reader:gloss:margin:2").is_some(),
            "unfolding restores the open margin gloss"
        );
        let layout = rt
            .state
            .reader
            .pipeline
            .layout(&rt.state.reader.gloss_blocks, &cfg);
        assert_eq!(layout.folded_gloss_count(FoldId(0)), 0);
        assert!(
            layout.placements().iter().any(|p| matches!(
                *p,
                ScreenGlossPlacement::Margin { id, .. } if id == GlossId(2)
            )),
            "unfolded gloss returns through PipelineLayout::placements"
        );
        assert_same_block_rects(&baseline, &block_rects(&rt));

        // Conditional top-bar Unfold All restores folds while preserving open glosses.
        click_fold_toggle(&mut rt, 3);
        assert!(element_rect(&rt, "reader:topbar:unfold-all").is_some());
        assert!(element_rect(&rt, "reader:topbar:reset").is_some());
        rt.click("reader:topbar:unfold-all");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:fold:spine:0").is_none());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_some());
        assert_same_block_rects(&baseline, &block_rects(&rt));
    }

    #[test]
    fn layered_esc_closes_glosses_first_then_unfolds_all_sections() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        rt.click("reader:cue:4:2");
        settle(&mut rt, 24);
        click_fold_toggle(&mut rt, 3);
        assert!(element_rect(&rt, "reader:fold:spine:0").is_some());
        assert!(element_rect(&rt, "reader:gloss:margin:2").is_none());

        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(
            rt.state.reader.pipeline.gloss_state().entries().is_empty(),
            "first Esc closes every open gloss"
        );
        assert!(
            rt.state.reader.has_active_folds() && element_rect(&rt, "reader:fold:spine:0").is_some(),
            "first Esc must preserve the folded reading workspace"
        );
        assert!(element_rect(&rt, "reader:topbar:unfold-all").is_some());
        assert!(element_rect(&rt, "reader:topbar:reset").is_none());

        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(!rt.state.reader.has_active_folds());
        assert!(element_rect(&rt, "reader:fold:spine:0").is_none());
        assert!(element_rect(&rt, "reader:topbar:unfold-all").is_none());
        assert_same_block_rects(&baseline, &block_rects(&rt));
    }

    #[test]
    fn spine_hover_peek_is_zero_shift_and_wide_only() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        click_fold_toggle(&mut rt, 3);
        let folded_blocks = block_rects(&rt);
        let spine = element_rect(&rt, "reader:fold:spine:0").expect("fold spine");
        assert!((spine[2] - 660.0).abs() < 0.05, "spine aligned to 660px measure");
        assert!(element_rect(&rt, "reader:fold:peek:0").is_none());

        hover_key(&mut rt, "reader:fold:spine:0");
        settle(&mut rt, 2);
        let peek = element_rect(&rt, "reader:fold:peek:0").expect("wide hover peek");
        assert!((peek[2] - 292.0).abs() < 0.05, "peek card width 292px");
        assert!(peek[0] > spine[0] + spine[2], "peek sits in the right margin lane");
        assert!(
            peek[1] >= spine[1] - 0.05 && peek[1] <= spine[1] + spine[3] + 0.05,
            "peek is level with the hovered spine: spine {spine:?}, peek {peek:?}"
        );
        assert_same_block_rects(&folded_blocks, &block_rects(&rt));
        assert_eq!(element_rect(&rt, "reader:fold:spine:0"), Some(spine));

        // Moving the pointer off the spine dismisses the peek immediately with zero shift.
        hover_key(&mut rt, "reader:block:0");
        settle(&mut rt, 2);
        assert!(element_rect(&rt, "reader:fold:peek:0").is_none());
        assert_same_block_rects(&folded_blocks, &block_rects(&rt));
        assert_eq!(element_rect(&rt, "reader:fold:spine:0"), Some(spine));

        // Narrow viewport (< 1120 px) skips the margin peek card entirely.
        let mut narrow = render_reader(ReaderShell::bundled(), (760.0, 800.0));
        settle(&mut narrow, 4);
        click_fold_toggle(&mut narrow, 3);
        let nspine = element_rect(&narrow, "reader:fold:spine:0").expect("narrow spine");
        assert!((nspine[2] - 660.0).abs() < 0.05);
        hover_key(&mut narrow, "reader:fold:spine:0");
        settle(&mut narrow, 2);
        assert_eq!(narrow.state.reader.hovered_spine, Some(0));
        assert!(
            element_rect(&narrow, "reader:fold:peek:0").is_none(),
            "narrow viewport must not mount Option A peek"
        );
        for e in narrow.elements() {
            assert!(
                e.rect[0] >= -0.05 && e.rect[0] + e.rect[2] <= 760.05,
                "narrow folded element overflows: {:?} {:?}",
                e.key,
                e.rect
            );
            assert!(!e.text_cut, "narrow folded element cut text: {:?}", e.key);
        }
    }

    #[test]
    fn fold_cycle_is_fast_bounded_and_linear() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        let quiet_nodes = rt.elements().len();
        let block_count = rt.state.reader.blocks.len();
        assert!(block_count >= 20);
        let baseline_y13 = element_rect(&rt, "reader:block:13").expect("section 2 heading")[1];
        rt.state.reader.perf.reset();
        let cycle_started = Instant::now();
        let frames_per_phase = 24usize;

        click_fold_toggle(&mut rt, 3);
        let spine = element_rect(&rt, "reader:fold:spine:0").expect("fold spine");
        assert!(element_rect(&rt, "reader:block:3").is_none(), "folded heading unmounts");
        assert!(element_rect(&rt, "reader:block:10").is_none(), "folded body unmounts");
        let next_h2 = element_rect(&rt, "reader:block:13").expect("next H2 remains");
        assert!(
            next_h2[1] < baseline_y13 - 50.0,
            "subsequent H2 must pull upward into view: {baseline_y13} -> {}",
            next_h2[1]
        );
        assert!(
            spine[1] + spine[3] <= next_h2[1] + 0.05,
            "fold spine must sit cleanly above the next H2 without overlap: {spine:?} / {next_h2:?}"
        );
        let surface = element_rect(&rt, "reader:fold:spine:surface:0")
            .expect("fold spine surface child");
        assert!(
            (surface[2] - 660.0).abs() < 0.05 && (surface[3] - 40.0).abs() < 0.05,
            "spine surface must be 660x40: {surface:?}"
        );
        assert!(
            (spine[3] - FOLD_COLLAPSED_H).abs() < 0.05,
            "collapsed spine segment must settle at {FOLD_COLLAPSED_H}px, got {}",
            spine[3]
        );
        assert!(
            (next_h2[1] - (surface[1] + surface[3]) - FOLD_BOTTOM_BREATH).abs() < 0.05,
            "next H2 must sit one {FOLD_BOTTOM_BREATH}px baseline below the spine surface hairline: surface bottom {}, H2 top {}",
            surface[1] + surface[3],
            next_h2[1]
        );
        assert!(rt.elements().iter().all(|e| !e.text_cut));
        let folded_nodes = rt.elements().len();

        rt.click("reader:fold:spine:0");
        settle(&mut rt, frames_per_phase);
        assert!(element_rect(&rt, "reader:fold:spine:0").is_none());
        assert_same_block_rects(&baseline, &block_rects(&rt));
        let unfolded_nodes = rt.elements().len();
        let wall_ms = cycle_started.elapsed().as_millis();

        let p = &rt.state.reader.perf;
        let view_calls = p.view_calls.get();
        let block_builds = p.block_builds.get();
        let spine_builds = p.spine_builds.get();
        let live_syncs = p.live_syncs.get();
        let fold_ticks = p.fold_step_ticks.get();
        let measure_commits = p.measure_commits.get();
        let block_cb = p.block_layout_cb.get();
        let frames = frames_per_phase * 2;
        eprintln!(
            "M3PERF wall_ms={wall_ms} view_calls={view_calls} block_builds={block_builds} spine_builds={spine_builds} live_syncs={live_syncs} fold_ticks={fold_ticks} measure_commits={measure_commits} block_cb={block_cb} nodes={unfolded_nodes} (quiet {quiet_nodes}, folded {folded_nodes}) blocks={block_count} frames={frames}"
        );
        assert_eq!(measure_commits, 0, "fold cycle must not re-measure block spans");
        assert_eq!(block_cb, 0, "no re-measurement callbacks accepted during fold animation");
        assert!(
            view_calls <= 12,
            "fold animation must run on Live bindings, not per-tick full-document commits: {view_calls} views over {frames} frames"
        );
        assert!(
            block_builds <= block_count as u32 + 8,
            "memoized blocks must not rebuild per tick: {block_builds} builds for {block_count} blocks"
        );
        assert!(spine_builds <= 8, "spine rebuilds must stay bounded: {spine_builds}");
        assert!(
            live_syncs >= 4 && fold_ticks >= 4,
            "virtual clock must drive Live updates: live_syncs={live_syncs} fold_ticks={fold_ticks}"
        );
        assert!(
            fold_ticks <= frames as u32 + 2,
            "single virtual-clock ticker: {fold_ticks} ticks across {frames} frames"
        );
        assert!(
            folded_nodes <= quiet_nodes && folded_nodes + 32 >= quiet_nodes.saturating_sub(block_count * 4),
            "folded node count must stay linear: folded {folded_nodes} vs quiet {quiet_nodes}"
        );
        assert_eq!(
            unfolded_nodes, quiet_nodes,
            "unfold restores the exact quiet node count"
        );
        let wall_budget_ms = if cfg!(debug_assertions) { 12_000 } else { 2_000 };
        assert!(
            wall_ms < wall_budget_ms,
            "fold cycle wall-clock stayed within the debug-safe bound ({wall_budget_ms} ms): {wall_ms} ms"
        );
    }

    #[test]
    fn heading_to_chevron_hover_has_no_dead_zone() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let heading = element_rect(&rt, "reader:block:3").expect("heading 3");
        let col = element_rect(&rt, "reader:column").expect("column");
        let y = heading[1] + heading[3] * 0.5;
        let xs = [
            heading[0] + 24.0,
            col[0] + 2.0,
            col[0] - 0.25,
            col[0] - 6.0,
            col[0] - 18.0,
            col[0] - 20.0,
        ];
        for x in xs {
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
            let toggle = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("reader:fold:toggle:3"))
                .expect("hover toggle target");
            assert!(
                toggle.opacity > 0.99,
                "chevron blinked out crossing the heading/gutter path at x={x} (column x={}): opacity {}",
                col[0],
                toggle.opacity
            );
        }
        rt.click("reader:fold:toggle:3");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:fold:spine:0").is_some());
    }

    #[test]
    fn spine_hover_peek_tracks_scroll_and_stays_inside_viewport_near_bottom() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        click_fold_toggle(&mut rt, 3);
        rt.wheel_event(WheelEvent::new(0.0, -300.0).at(640.0, 420.0));
        settle(&mut rt, 4);
        let spine = element_rect(&rt, "reader:fold:spine:0").expect("spine after scroll");
        assert!(
            spine[1] > 40.0 && spine[1] + spine[3] < 800.0,
            "spine must remain visible at mid-document scroll: {spine:?}"
        );
        hover_key(&mut rt, "reader:fold:spine:0");
        settle(&mut rt, 2);
        let peek = element_rect(&rt, "reader:fold:peek:0").expect("mid-scroll peek");
        assert!(
            (peek[1] - (spine[1] + FOLD_SURFACE_BREATH)).abs() < 0.05,
            "peek must track the spine under scroll: spine {spine:?}, peek {peek:?}"
        );
        assert!(
            peek[1] >= 40.0 && peek[1] + peek[3] <= 800.05,
            "mid-scroll peek must stay readable inside the viewport: {peek:?}"
        );
        assert!(
            rt.elements().iter().all(|e| !e.text_cut),
            "folded mid-scroll state must keep the running title and peek untruncated: {:?}",
            rt.elements()
                .into_iter()
                .filter(|e| e.text_cut)
                .map(|e| e.key.or(e.text))
                .collect::<Vec<_>>()
        );

        // Fold Section 2 while its heading sits near the bottom edge at scroll y=1100.
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.wheel_event(WheelEvent::new(0.0, -1100.0).at(640.0, 420.0));
        settle(&mut rt, 4);
        hover_key(&mut rt, "reader:block:13");
        rt.click("reader:fold:toggle:13");
        settle(&mut rt, 24);
        let spine = element_rect(&rt, "reader:fold:spine:0").expect("Section 2 spine");
        assert!(
            spine[1] + spine[3] > 660.0 && spine[1] + spine[3] <= 800.05,
            "Section 2 spine should sit near the bottom edge: {spine:?}"
        );
        hover_key(&mut rt, "reader:fold:spine:0");
        settle(&mut rt, 2);
        let peek = element_rect(&rt, "reader:fold:peek:0").expect("near-bottom peek");
        assert!(
            peek[1] >= 40.0 && peek[1] + peek[3] <= 800.05,
            "near-bottom spine must clamp its peek inside the viewport rather than clipping: spine {spine:?}, peek {peek:?}"
        );
        assert!(
            peek[1] <= spine[1] + spine[3] && peek[1] + peek[3] >= spine[1],
            "clamped peek must stay near the hovered spine: spine {spine:?}, peek {peek:?}"
        );
    }

    #[test]
    fn spine_hover_peek_never_covers_open_margin_cards() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.click("reader:cue:2:2");
        settle(&mut rt, 24);
        rt.click("reader:gloss:cue:2:3");
        settle(&mut rt, 24);
        let cards: Vec<[f32; 4]> = ["reader:gloss:margin:2", "reader:gloss:margin:3"]
            .iter()
            .map(|key| {
                element_rect(&rt, key)
                    .unwrap_or_else(|| panic!("expected open margin card {key}"))
            })
            .collect();
        click_fold_toggle(&mut rt, 3);
        let spine = element_rect(&rt, "reader:fold:spine:0").expect("folded Section 1 spine");
        assert!(spine[1] < cards[0][1] + cards[0][3] || cards[1][1] < spine[1] + spine[3]);
        hover_key(&mut rt, "reader:fold:spine:0");
        settle(&mut rt, 2);
        assert_eq!(rt.state.reader.hovered_spine, Some(0));
        if let Some(peek) = element_rect(&rt, "reader:fold:peek:0") {
            for card in &cards {
                let overlaps = peek[1] < card[1] + card[3] + 8.0
                    && peek[1] + peek[3] > card[1] - 8.0;
                assert!(
                    !overlaps,
                    "peek must not cover an open margin card: peek {peek:?}, card {card:?}"
                );
            }
            assert!(
                peek[1] >= 40.0 && peek[1] + peek[3] <= 800.05,
                "avoidance placement must keep peek inside viewport: {peek:?}"
            );
        } else {
            assert!(
                element_rect(&rt, "reader:fold:spine:0").is_some(),
                "suppressed peek must leave the spine hover target intact"
            );
        }
    }

    #[test]
    fn nested_h3_then_parent_h2_fold_merges_canonically_and_unfolds_cleanly() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.wheel_event(WheelEvent::new(0.0, -1600.0).at(640.0, 420.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        hover_key(&mut rt, "reader:block:16");
        rt.click("reader:fold:toggle:16");
        settle(&mut rt, 24);
        assert!(element_rect(&rt, "reader:fold:spine:0").is_some());
        assert!(element_rect(&rt, "reader:block:16").is_none());
        let r13 = element_rect(&rt, "reader:block:13").expect("Section 2 H2 visible");
        assert!(
            r13[1] >= 40.0 && r13[1] < 800.0,
            "Section 2 heading must stay in view: {r13:?}"
        );
        hover_key(&mut rt, "reader:block:13");
        rt.click("reader:fold:toggle:13");
        settle(&mut rt, 24);
        assert_eq!(
            rt.state.reader.pipeline.fold_state().folds().len(),
            1,
            "nested H3 fold must merge into one canonical parent fold"
        );
        let fold = rt.state.reader.pipeline.fold_state().folds()[0];
        assert_eq!((fold.start_block, fold.end_block), (13, 25));
        assert!(element_rect(&rt, "reader:fold:spine:0").is_some());
        for k in 13..=25 {
            assert!(
                element_rect(&rt, &format!("reader:block:{k}")).is_none(),
                "folded parent must hide block {k}"
            );
        }
        rt.click("reader:fold:spine:0");
        settle(&mut rt, 24);
        assert!(rt.state.reader.pipeline.fold_state().folds().is_empty());
        assert_same_block_rects(&baseline, &block_rects(&rt));
        assert!(rt.elements().iter().all(|e| !e.text_cut));
    }

    fn block_ink(rt: &Runtime<ReaderState>, idx: usize) -> f32 {
        let key = format!("reader:block:{idx}");
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .unwrap_or_else(|| panic!("missing {key}"))
            .opacity
    }

    fn keys_with(rt: &Runtime<ReaderState>, prefix: &str) -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.key)
            .filter(|k| k.starts_with(prefix))
            .collect()
    }

    fn press_key(rt: &mut Runtime<ReaderState>, key: Key, mods: rune::Mods) -> bool {
        let consumed = Rc::new(Cell::new(false));
        let seen = consumed.clone();
        rt.update(move |st, tx| {
            seen.set(crate::scenes::on_key(st, &KeyEvent { key, mods }, tx));
        });
        rt.frame(1.0 / 60.0);
        consumed.get()
    }

    fn press_s(rt: &mut Runtime<ReaderState>) {
        assert!(press_key(rt, Key::Text("s".into()), rune::Mods::default()));
    }

    /// Reads for `seconds`, nudging the pointer every five so engagement never lapses.
    fn read_actively(rt: &mut Runtime<ReaderState>, seconds: usize) {
        for sec in 0..seconds {
            if sec % 5 == 0 {
                rt.pointer_move(1000.0 + (sec % 2) as f32, 500.0);
            }
            for _ in 0..10 {
                rt.frame(0.1);
            }
        }
    }

    #[test]
    fn structural_saliency_scores_real_markdown_blocks() {
        let shell = ReaderShell::bundled();
        let scores = &shell.wear.structural;
        assert_eq!(scores.len(), shell.blocks.len());
        for (idx, block) in shell.blocks.iter().enumerate() {
            let cue = !shell.gloss_doc.cue_blocks[idx].is_empty();
            let after_heading = idx > 0 && shell.blocks[idx - 1].heading_level().is_some();
            let lead = after_heading && matches!(block.kind, BlockKind::Paragraph);
            let structural =
                matches!(block.kind, BlockKind::Heading(_) | BlockKind::Quote | BlockKind::Code);
            let expected = if cue || lead || structural { 10_000 } else { 2_000 };
            assert_eq!(scores[idx].0, expected, "block {idx}: {:?}", block.label);
        }
        for (idx, expected) in [(0, 10_000), (1, 10_000), (3, 10_000), (5, 10_000), (6, 2_000), (8, 10_000), (10, 2_000)] {
            assert_eq!(scores[idx].0, expected, "sample block {idx}");
        }
        assert_eq!(ReaderShell::bundled().wear.structural, *scores, "scorer is deterministic");
        // Lowest possible ink, for any score and any warmth.
        for wear in [0, 250, 5_000, 10_000] {
            let saliency = wear::warmed_saliency(wear::SALIENCY_ELABORATION, wear);
            let ink = read_wear::compute_target_opacity(
                wear::wear_config().min_opacity_bps,
                Bps(10_000),
                saliency,
                false,
            );
            assert!((4_500..10_000).contains(&ink.0), "ink {} at wear {wear}", ink.0);
        }
    }

    #[test]
    fn skim_dims_elaboration_without_layout_shift_and_hover_restores() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.wheel_event(WheelEvent::new(0.0, -500.0).at(1000.0, 420.0));
        settle(&mut rt, 4);
        let baseline = block_rects(&rt);
        for idx in 0..rt.state.reader.blocks.len() {
            assert_eq!(block_ink(&rt, idx), 1.0, "Skim is off at launch");
        }
        rt.click("reader:topbar:skim");
        settle(&mut rt, 20);
        assert_same_block_rects(&baseline, &block_rects(&rt));
        for idx in 0..rt.state.reader.blocks.len() {
            let expected = if rt.state.reader.wear.structural[idx].0 == 10_000 { 1.0 } else { 0.48 };
            assert!((block_ink(&rt, idx) - expected).abs() < 0.001, "block {idx}: {}", block_ink(&rt, idx));
        }

        hover_key(&mut rt, "reader:block:6");
        let mid = block_ink(&rt, 6);
        assert!(mid > 0.48 && mid < 1.0, "restore must ease rather than snap: {mid}");
        settle(&mut rt, 20);
        assert_eq!(rt.state.reader.pipeline.wear_state().focused_block(), Some(6));
        assert_eq!(block_ink(&rt, 6), 1.0);
        assert!((block_ink(&rt, 10) - 0.48).abs() < 0.001, "neighbours stay dimmed");
        assert_same_block_rects(&baseline, &block_rects(&rt));

        rt.pointer_move(1000.0, 500.0);
        settle(&mut rt, 20);
        assert_eq!(rt.state.reader.pipeline.wear_state().focused_block(), None);
        assert!((block_ink(&rt, 6) - 0.48).abs() < 0.001);

        // Pressing S twice over a block: the block under the pointer is restored at once.
        hover_key(&mut rt, "reader:block:6");
        press_s(&mut rt);
        settle(&mut rt, 20);
        assert!((0..rt.state.reader.blocks.len()).all(|i| block_ink(&rt, i) == 1.0));
        assert!(press_key(&mut rt, Key::Text("S".into()), rune::Mods { shift: true, ..Default::default() }));
        settle(&mut rt, 20);
        assert_eq!(block_ink(&rt, 6), 1.0);
        assert!((block_ink(&rt, 10) - 0.48).abs() < 0.001);
        for mods in [
            rune::Mods { cmd: true, ctrl: true, ..Default::default() },
            rune::Mods { alt: true, ..Default::default() },
        ] {
            assert!(!press_key(&mut rt, Key::Text("s".into()), mods));
            assert!(rt.state.reader.wear.skim, "modified S must not toggle Skim");
        }
        assert!(rt.elements().iter().all(|e| !e.text_cut));
    }

    #[test]
    fn open_gloss_keeps_its_dimmed_anchor_at_full_ink() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        // Cue-bearing blocks already score 10_000, so lower two to exercise the anchor rule.
        rt.state.reader.wear.structural[1] = wear::SALIENCY_ELABORATION;
        rt.state.reader.wear.structural[2] = wear::SALIENCY_ELABORATION;
        press_s(&mut rt);
        settle(&mut rt, 20);
        assert!((block_ink(&rt, 1) - 0.48).abs() < 0.001);
        rt.click("reader:cue:1:1");
        rt.pointer_move(1000.0, 780.0);
        settle(&mut rt, 24);
        rt.click("reader:cue:2:2");
        rt.pointer_move(1000.0, 780.0);
        settle(&mut rt, 24);
        assert_eq!((block_ink(&rt, 1), block_ink(&rt, 2)), (1.0, 1.0), "both anchors stay lit");
        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(rt.state.reader.wear.skim);
        assert!((block_ink(&rt, 1) - 0.48).abs() < 0.001);
        assert!((block_ink(&rt, 2) - 0.48).abs() < 0.001);
    }

    #[test]
    fn layered_esc_turns_skim_off_last() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        press_s(&mut rt);
        rt.click("reader:cue:4:2");
        settle(&mut rt, 24);
        click_fold_toggle(&mut rt, 3);
        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(!rt.state.reader.has_glosses());
        assert!(rt.state.reader.has_active_folds() && rt.state.reader.wear.skim);
        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(!rt.state.reader.has_active_folds() && rt.state.reader.wear.skim);
        press_escape(&mut rt);
        settle(&mut rt, 30);
        assert!(!rt.state.reader.wear.skim);
        assert!((0..rt.state.reader.blocks.len()).all(|i| block_ink(&rt, i) == 1.0));
        assert!(!press_key(&mut rt, Key::Escape, rune::Mods::default()), "quiet page ignores Esc");
    }

    #[test]
    fn engagement_clock_counts_only_active_time() {
        let mut clock = wear::EngagementClock::default();
        assert_eq!(clock.advance(0.0, false, true), 0);
        assert_eq!(clock.advance(5.0, false, true), 0, "no input yet: launch stays blank");
        assert_eq!(clock.advance(6.0, true, true), 0, "time before the first input never counts");
        assert_eq!(clock.advance(8.0, false, true), 2_000);
        // One long sleep: only the part before the deadline counts, even though input ends it.
        assert_eq!(clock.advance(100.0, true, true), 18_000);
        assert_eq!(clock.advance(101.0, false, false), 0, "hidden windows are not being read");
        assert!(clock.is_engaged(101.0) && !clock.is_engaged(120.0));
        let total: u64 = (1..=60).map(|i| clock.advance(101.0 + f64::from(i) / 60.0, false, true)).sum();
        assert!((999..=1_000).contains(&total), "sub-millisecond remainders carry: {total}");
    }

    #[test]
    fn dwell_projects_marks_and_patina_then_stops_when_idle() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        for _ in 0..100 {
            rt.frame(0.1);
        }
        assert!(keys_with(&rt, "reader:wear:").is_empty(), "untouched launch stays blank");
        rt.wheel_event(WheelEvent::new(0.0, -900.0).at(1000.0, 420.0));
        settle(&mut rt, 4);
        read_actively(&mut rt, 12);

        let shell = &rt.state.reader;
        let in_view = shell.blocks_in_view();
        assert!(in_view.len() >= 3);
        let read: Vec<u64> = (0..shell.blocks.len())
            .map(|i| shell.pipeline.wear_state().read_ms(i).unwrap())
            .collect();
        for (idx, &ms) in read.iter().enumerate() {
            if in_view.contains(&idx) {
                assert!((11_500..=12_200).contains(&ms), "block {idx} dwelt {ms} ms");
            } else {
                assert_eq!(ms, 0, "off-screen block {idx} must not accumulate");
            }
        }
        let rail = element_rect(&rt, "reader:scrollbar").unwrap();
        let thumb = element_rect(&rt, "reader:scroll-thumb").unwrap();
        for idx in &in_view {
            let mark = element_rect(&rt, &format!("reader:wear:rail-mark:{idx}")).expect("rail mark");
            assert!(mark[0] >= rail[0] - 0.01 && mark[0] + mark[2] <= rail[0] + rail[2] + 0.01);
            assert!(
                mark[1] >= thumb[1] - 12.0 && mark[1] + mark[3] <= thumb[1] + thumb[3] + 12.0,
                "text on screen must mark the rail where the thumb is: {mark:?} vs {thumb:?}"
            );
        }
        let order: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
        let pos = |k: &str| order.iter().position(|o| o == k).unwrap();
        assert!(
            pos(&format!("reader:wear:rail-mark:{}", in_view[0])) < pos("reader:scroll-thumb"),
            "marks paint behind the thumb"
        );
        let column = element_rect(&rt, "reader:column").unwrap();
        for idx in &in_view {
            let key = format!("reader:wear:margin-patina:{idx}");
            if rt.state.reader.blocks[*idx].heading_level().is_some() {
                assert!(element_rect(&rt, &key).is_none(), "headings keep their chevron gutter");
                continue;
            }
            let hair = element_rect(&rt, &key).expect("patina");
            let block = element_rect(&rt, &format!("reader:block:{idx}")).unwrap();
            assert!((hair[2] - 2.0).abs() < 0.01);
            assert!(column[0] - (hair[0] + hair[2]) >= 34.0 - 0.01, "clearance: {hair:?}");
            assert!((hair[1] - block[1]).abs() < 0.05 && (hair[3] - block[3]).abs() < 0.05);
            for toggle in rt.elements().into_iter().filter(|e| {
                e.key.as_deref().is_some_and(|k| k.starts_with("reader:fold:toggle:"))
            }) {
                let t = toggle.rect;
                let apart = hair[1] + hair[3] <= t[1] || hair[1] >= t[1] + t[3]
                    || hair[0] + hair[2] <= t[0] || hair[0] >= t[0] + t[2];
                assert!(apart, "patina {hair:?} meets chevron {t:?}");
            }
        }

        // Let engagement lapse, then stay idle: nothing more accrues.
        for _ in 0..220 {
            rt.frame(0.1);
        }
        let lapsed = rt.state.reader.pipeline.wear_state().clone();
        for _ in 0..300 {
            rt.frame(0.1);
        }
        assert_eq!(*rt.state.reader.pipeline.wear_state(), lapsed, "idle adds zero wear");
    }

    #[test]
    fn folding_reprojects_rail_marks_and_hides_folded_patina() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.wheel_event(WheelEvent::new(0.0, -500.0).at(1000.0, 420.0));
        settle(&mut rt, 4);
        read_actively(&mut rt, 10);
        let open = keys_with(&rt, "reader:wear:rail-mark:");
        assert!(open.len() >= 4, "{open:?}");
        click_fold_toggle(&mut rt, 3);
        settle(&mut rt, 4);
        let folded = keys_with(&rt, "reader:wear:rail-mark:");
        assert!(folded.contains(&"reader:wear:rail-mark:3".to_string()), "{folded:?}");
        assert!(folded.len() < open.len(), "a folded section shares one mark: {folded:?}");
        assert!(keys_with(&rt, "reader:wear:margin-patina:").iter().all(|k| {
            let idx: usize = k.rsplit(':').next().unwrap().parse().unwrap();
            !(3..=12).contains(&idx)
        }));
        let rail = element_rect(&rt, "reader:scrollbar").unwrap();
        let spine = element_rect(&rt, "reader:fold:spine:0").unwrap();
        let mark = element_rect(&rt, "reader:wear:rail-mark:3").unwrap();
        let m = rt.state.reader.metrics.get();
        let expected = rail[1] + (spine[1] - TOPBAR_H + m.offset_y) / m.content_h * rail[3];
        assert!((mark[1] - expected).abs() < 1.5, "mark {mark:?}, expected y {expected}");
        rt.click("reader:topbar:unfold-all");
        settle(&mut rt, 30);
        let restored = keys_with(&rt, "reader:wear:rail-mark:");
        assert!(open.iter().all(|k| restored.contains(k)), "{open:?} vs {restored:?}");
    }

    #[test]
    fn studied_paragraph_stays_warmer_when_skim_turns_on() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.wheel_event(WheelEvent::new(0.0, -500.0).at(1000.0, 420.0));
        settle(&mut rt, 4);
        read_actively(&mut rt, 15);
        press_s(&mut rt);
        settle(&mut rt, 20);
        let studied = block_ink(&rt, 6);
        assert!(studied > 0.55 && studied < 0.8, "studied paragraph: {studied}");
        assert!((block_ink(&rt, 15) - 0.48).abs() < 0.001, "unread paragraph stays at the floor");
        read_actively(&mut rt, 6);
        assert_eq!(block_ink(&rt, 6), studied, "ink must not drift while skimming");
    }

    #[test]
    fn narrow_skim_is_clean_and_running_title_never_cuts() {
        for width in [520.0, 700.0, 760.0, 1000.0, 1120.0, 1280.0] {
            let mut rt = render_reader(ReaderShell::bundled(), (width, 800.0));
            settle(&mut rt, 4);
            press_s(&mut rt);
            rt.wheel_event(WheelEvent::new(0.0, -500.0).at(width * 0.5, 420.0));
            settle(&mut rt, 4);
            read_actively(&mut rt, 9);
            assert!(element_rect(&rt, "reader:header:title").is_some());
            for e in rt.elements() {
                assert!(!e.text_cut, "{width}: cut {:?} {:?}", e.key, e.text);
                assert!(e.rect[0] >= -0.05 && e.rect[0] + e.rect[2] <= width + 0.05, "{width}: {:?}", e.key);
            }
            let patina = keys_with(&rt, "reader:wear:margin-patina:");
            assert_eq!(patina.is_empty(), width < 760.0, "{width}: {patina:?}");
            assert!(!keys_with(&rt, "reader:wear:rail-mark:").is_empty());
        }
    }

    #[test]
    fn skim_and_wear_are_fast_bounded_and_linear() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        rt.check_live_only(false);
        settle(&mut rt, 4);
        rt.wheel_event(WheelEvent::new(0.0, -500.0).at(1000.0, 420.0));
        settle(&mut rt, 4);
        let quiet_nodes = rt.elements().len();
        let blocks = rt.state.reader.blocks.len();
        let started = Instant::now();

        rt.state.reader.perf.reset();
        press_s(&mut rt);
        settle(&mut rt, 20);
        let p = &rt.state.reader.perf;
        let toggle = (p.view_calls.get(), p.block_builds.get(), p.wear_step_ticks.get(), p.opacity_publishes.get());
        assert!(toggle.0 <= 2, "one commit repaints the toggle: {toggle:?}");
        assert!(toggle.2 >= 8 && toggle.3 > 0, "the fade must run on Live ticks: {toggle:?}");
        let cost = (p.block_layout_cb.get(), p.measure_commits.get(), p.live_syncs.get());
        assert_eq!((toggle.1, cost), (0, (0, 0, 0)), "ink fades never rebuild, measure, or lay out");

        rt.state.reader.perf.reset();
        for key in ["reader:block:5", "reader:block:6", "reader:block:8", "reader:block:6"] {
            hover_key(&mut rt, key);
            settle(&mut rt, 15);
        }
        let p = &rt.state.reader.perf;
        let hover = (p.view_calls.get(), p.block_builds.get(), p.wear_step_ticks.get(), p.opacity_publishes.get());
        assert_eq!((hover.0, hover.1), (0, 0), "hover is Live-only: {hover:?}");
        assert!(hover.3 > 0);
        assert_eq!((p.block_layout_cb.get(), p.measure_commits.get()), (0, 0));

        rt.pointer_move(1000.0, 500.0);
        rt.state.reader.perf.reset();
        let mut frames = 0;
        for sec in 0..12 {
            if sec % 5 == 0 {
                rt.pointer_move(1000.0 + sec as f32, 500.0);
            }
            settle(&mut rt, 60);
            frames += 60;
        }
        let p = &rt.state.reader.perf;
        let dwell = (p.view_calls.get(), p.block_builds.get(), p.wear_publishes.get(), p.gloss_steps.get());
        let nodes = rt.elements().len();
        eprintln!(
            "M4PERF wall_ms={} blocks={blocks} toggle(view_calls,block_builds,fade_ticks,live_writes)={toggle:?} hover={hover:?} dwell(view_calls,block_builds,publishes,polls)={dwell:?} dwell_frames={frames} block_cb={} measure_commits={} nodes={nodes} (quiet {quiet_nodes})",
            started.elapsed().as_millis(),
            p.block_layout_cb.get(),
            p.measure_commits.get(),
        );
        // Blocks may carry different hover dwell, so each can mount a mark and a hairline apart.
        assert!(dwell.0 <= 12, "views only when cues mount: {dwell:?} over {frames} frames");
        assert_eq!(dwell.1, 0, "dwell never rebuilds a block");
        assert!(dwell.2 <= 80, "publications are quantized: {dwell:?}");
        assert_eq!((p.block_layout_cb.get(), p.measure_commits.get()), (0, 0));
        assert!(nodes <= quiet_nodes + 2 * blocks, "{nodes} vs quiet {quiet_nodes}");
    }

    #[test]
    fn patina_clears_wide_hanging_list_markers() {
        let source: String = std::iter::once("# Title\n\n".to_string())
            .chain((1..=120).map(|i| format!("{i}. Item number {i}\n")))
            .collect();
        let mut rt = render_reader(ReaderShell::from_source(&source, "list.md"), (1280.0, 800.0));
        settle(&mut rt, 4);
        for dy in [0.0, -9_999.0] {
            rt.wheel_event(WheelEvent::new(0.0, dy).at(1000.0, 420.0));
            read_actively(&mut rt, 9);
        }
        let column = element_rect(&rt, "reader:column").unwrap();
        for item in [10, 118] {
            let hair = element_rect(&rt, &format!("reader:wear:margin-patina:{item}")).expect("patina");
            let marker = marker_advance_px(&format!("{item}."));
            let marker_left = column[0] - LIST_MARKER_INDENT.min(LIST_MARKER_GAP + marker);
            assert!(hair[0] + hair[2] <= marker_left, "item {item}: {hair:?} vs marker at {marker_left}");
        }
    }

    #[test]
    fn rail_marks_follow_a_height_only_resize_while_idle() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.wheel_event(WheelEvent::new(0.0, -9_999.0).at(1000.0, 420.0));
        read_actively(&mut rt, 6);
        for _ in 0..250 {
            rt.frame(0.1);
        }
        let marks = keys_with(&rt, "reader:wear:rail-mark:");
        assert!(!marks.is_empty());
        rt.set_viewport((1280.0, 500.0), 1.0);
        settle(&mut rt, 6);
        let rail = element_rect(&rt, "reader:scrollbar").unwrap();
        assert!((rail[3] - 460.0).abs() < 0.05);
        for key in marks {
            let mark = element_rect(&rt, &key).unwrap();
            assert!(mark[1] + mark[3] <= rail[1] + rail[3] + 0.01, "{key} {mark:?} leaves {rail:?}");
        }
    }

    #[test]
    fn moving_the_pointer_over_prose_keeps_dwell_alive() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let block = element_rect(&rt, "reader:block:1").unwrap();
        for sec in 0..35 {
            if sec % 10 == 0 {
                rt.pointer_move(block[0] + 100.0 + sec as f32, block[1] + 40.0);
            }
            for _ in 0..10 {
                rt.frame(0.1);
            }
        }
        let ms = rt.state.reader.pipeline.wear_state().read_ms(1).unwrap();
        assert!((34_000..=35_100).contains(&ms), "moves inside one paragraph must count: {ms}");
    }

    // ---- UI Milestone 5 ----

    fn fold_ranges(rt: &Runtime<ReaderState>) -> Vec<(usize, usize)> {
        rt.state.reader.collapsed_ranges()
    }

    fn spine_rects(rt: &Runtime<ReaderState>) -> Vec<[f32; 4]> {
        rt.elements()
            .into_iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .and_then(|k| k.strip_prefix("reader:fold:spine:"))
                    .is_some_and(|k| k.parse::<u32>().is_ok())
            })
            .map(|e| e.rect)
            .collect()
    }

    /// The projected layout must agree with what Rune laid out.
    fn assert_projection_matches(rt: &Runtime<ReaderState>, what: &str) {
        let shell = &rt.state.reader;
        let cfg = shell.current_pipeline_config();
        let layout = shell.pipeline.layout(&shell.gloss_blocks, &cfg);
        let m = shell.metrics.get();
        assert!(
            (shell.content_height(&layout).max(m.viewport_h) - m.content_h).abs() < 0.6,
            "{what}: content {} vs {}",
            shell.content_height(&layout),
            m.content_h
        );
        assert!((shell.scroll_y - m.offset_y).abs() < 0.01, "{what}: scroll {} vs {}", shell.scroll_y, m.offset_y);
        for (key, rect) in block_rects(rt) {
            let Ok(idx) = key["reader:block:".len()..].parse::<usize>() else { continue };
            let top = shell.block_screen_top(&layout, idx) - shell.scroll_y + TOPBAR_H;
            assert!((top - rect[1]).abs() < 0.6, "{what}: block {idx} at {} not {top}", rect[1]);
        }
    }

    #[test]
    fn neighbouring_manual_folds_survive_an_instant_focus_swap() {
        for (width, settled, scroll) in [(1280.0, true, 0.0), (1280.0, false, 0.0), (760.0, true, 900.0), (1280.0, true, 1.0e6)] {
            let what = format!("{width} settled={settled} scroll={scroll}");
            let mut rt = render_reader(ReaderShell::bundled(), (width, 800.0));
            settle(&mut rt, 4);
            let h2: Vec<_> = rt.state.reader.sections.iter().copied().filter(|s| s.level == 2).collect();
            // The scrolled-to-the-end case uses the last two sections, so the page ends folded.
            let h2 = if scroll > 1.0e5 { h2[h2.len() - 2..].to_vec() } else { h2 };
            let wanted: Vec<_> = h2[..2].iter().map(|s| (s.heading_index, s.fold_end_inclusive())).collect();
            assert_eq!(wanted[0].1 + 1, wanted[1].0, "the sections must be neighbours");
            for s in &h2[..2] {
                rt.update(|st, tx| st.reader.toggle_section_fold(s.heading_index, tx));
                settle(&mut rt, if settled { 24 } else { 3 });
            }
            assert_eq!(fold_ranges(&rt), wanted, "{what}");
            let wheel = WheelEvent::new(0.0, -scroll).at(400.0, 420.0);
            rt.wheel_event(wheel);
            settle(&mut rt, 4);

            // A stand-in for Focus that keeps blocks inside, between, and past the manual folds.
            let saved = rt.state.reader.collapsed_ranges();
            let last = rt.state.reader.blocks.len() - 1;
            let targets = vec![0, wanted[0].0 + 1, wanted[1].0, (wanted[1].1 + 3).min(last)];
            rt.update(|st, tx| {
                let t = targets.clone();
                let anchor = st.reader.swap_anchor(|i| t.contains(&i));
                st.reader.swap_folds_around(anchor, tx, |shell| shell.fold_all_except(t));
            });
            settle(&mut rt, 4);
            assert!(!rt.state.reader.geometry_is_animating(), "{what}: instant");
            for &t in &targets {
                assert!(fold_ranges(&rt).iter().all(|r| !(r.0..=r.1).contains(&t)), "{what}: block {t} open");
            }
            assert_projection_matches(&rt, &format!("{what} on"));

            rt.update(|st, tx| {
                let anchor = st.reader.swap_anchor(|i| !saved.iter().any(|r| (r.0..=r.1).contains(&i)));
                st.reader.swap_folds_around(anchor, tx, |shell| shell.replace_folds(&saved));
            });
            settle(&mut rt, 4);
            assert_eq!(fold_ranges(&rt), wanted, "{what}: both folds return separately");
            let spines = spine_rects(&rt);
            assert_eq!(spines.len(), 2, "{what}: two spines");
            assert!(spines.iter().all(|r| (r[3] - FOLD_COLLAPSED_H).abs() < 0.05), "{what}: {spines:?}");
            assert_projection_matches(&rt, &format!("{what} off"));
        }
    }

    /// Presses a key the way the window does, so unhandled keys are left alone.
    fn key(rt: &mut Runtime<ReaderState>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: rune::Mods::default(),
        });
        settle(rt, 3);
    }

    fn letter(rt: &mut Runtime<ReaderState>, letter: &str) {
        key(rt, Key::Text(letter.into()));
    }

    /// Whether the reader consumes this key right now.
    fn consumes(rt: &mut Runtime<ReaderState>, letter: &str, mods: rune::Mods) -> bool {
        let mut used = false;
        rt.update(|st, tx| {
            used = crate::scenes::on_key(st, &KeyEvent { key: Key::Text(letter.into()), mods }, tx);
        });
        used
    }

    fn rect(rt: &Runtime<ReaderState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    }

    fn has(rt: &Runtime<ReaderState>, prefix: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
    }

    /// Scrolls so block `idx` sits 200 px below the top bar.
    fn bring_up(rt: &mut Runtime<ReaderState>, idx: usize) {
        let y = rect(rt, &format!("reader:block:{idx}"))[1];
        rt.wheel_event(WheelEvent::new(0.0, TOPBAR_H + 200.0 - y).at(200.0, 420.0));
        settle(rt, 3);
    }

    /// Window point of a drawn byte offset in a block's text.
    fn point_at(rt: &Runtime<ReaderState>, idx: usize, offset: usize) -> (f32, f32) {
        let key = format!("reader:text:{idx}");
        let [x, y, w, h] = rect(rt, &key);
        let mut line = y + 13.0;
        while line < y + h {
            if rt.text_offset_at(&key, x + w - 0.5, line).is_some_and(|end| end >= offset) {
                let mut at = x + 0.5;
                while at < x + w {
                    if rt.text_offset_at(&key, at, line) == Some(offset) {
                        return (at, line);
                    }
                    at += 1.5;
                }
            }
            line += 11.0;
        }
        panic!("offset {offset} not on screen in block {idx}");
    }

    /// Drawn byte offset of an authored one.
    fn drawn(rt: &Runtime<ReaderState>, idx: usize, authored: usize) -> usize {
        let shell = &rt.state.reader;
        let hidden: usize = shell.gloss_doc.cue_blocks[idx]
            .iter()
            .filter(|c| c.start < authored)
            .map(|c| c.end - c.start)
            .sum();
        authored - hidden + highlight::marker_len(&shell.blocks[idx])
    }

    fn drag(rt: &mut Runtime<ReaderState>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_move(from.0, from.1);
        rt.frame(0.016);
        rt.pointer_down(from.0, from.1);
        rt.frame(0.016);
        for step in 1..=8 {
            let f = step as f32 / 8.0;
            rt.pointer_move(from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
            rt.frame(0.016);
        }
        rt.pointer_up(to.0, to.1);
        settle(rt, 3);
        // Let the double-click window lapse before the next press.
        rt.frame(0.6);
    }

    fn block_with(rt: &Runtime<ReaderState>, needle: &str) -> usize {
        rt.state
            .reader
            .blocks
            .iter()
            .position(|b| b.text.contains(needle))
            .unwrap_or_else(|| panic!("no block has {needle:?}"))
    }

    /// Selects `needle` with a real drag.
    fn select(rt: &mut Runtime<ReaderState>, needle: &str) -> usize {
        let idx = block_with(rt, needle);
        bring_up(rt, idx);
        let start = rt.state.reader.blocks[idx].text.find(needle).unwrap();
        let from = point_at(rt, idx, drawn(rt, idx, start));
        let to = point_at(rt, idx, drawn(rt, idx, start + needle.len()));
        drag(rt, from, to);
        idx
    }

    fn mark(rt: &mut Runtime<ReaderState>, needle: &str) -> usize {
        let idx = select(rt, needle);
        letter(rt, "h");
        idx
    }

    /// Text under every drawn highlight part, in document order.
    fn highlighted(rt: &Runtime<ReaderState>) -> Vec<String> {
        let shell = &rt.state.reader;
        let mut parts: Vec<_> = shell.highlights.live_parts().map(|(_, p)| (p.block, p.range.clone())).collect();
        parts.sort_by_key(|p| (p.0, p.1.start));
        parts.into_iter().map(|(b, r)| shell.blocks[b].text[r].to_string()).collect()
    }

    fn topbar_label(rt: &Runtime<ReaderState>, key: &str) -> Option<String> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.label)
    }

    #[test]
    fn launch_offers_no_highlight_or_focus_chrome() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        for prefix in ["reader:selection:", "reader:highlight:", "reader:topbar:focus", "reader:topbar:status"] {
            assert!(!has(&rt, prefix), "{prefix} must not be mounted at launch");
        }
        for key in ["h", "H", "f", "F", "r", "R"] {
            assert!(!consumes(&mut rt, key, rune::Mods::default()), "{key} has nothing to act on");
        }
        // Reading alone never brings Focus in.
        read_actively(&mut rt, 16);
        let read = rt.state.reader.pipeline.wear_state().styles();
        assert!(read.iter().any(|s| s.read_wear_bps.0 >= focus::FOCUS_READ_WEAR_BPS));
        assert!(!has(&rt, "reader:topbar:focus"));
        assert!(!consumes(&mut rt, "f", rune::Mods::default()));
        for idx in 0..rt.state.reader.blocks.len() {
            assert!(has(&rt, &format!("reader:text:{idx}")), "block {idx} is selectable");
        }
    }

    #[test]
    fn ui_m5_drag_past_a_citation_selects_both_paragraphs_and_opens_nothing() {
        for width in [1280.0, 760.0] {
            let mut rt = render_reader(ReaderShell::bundled(), (width, 800.0));
            settle(&mut rt, 4);
            let before = block_rects(&rt);
            let cite = rt.state.reader.gloss_doc.cue_blocks[1][0].clone();
            assert_eq!(cite.display, "[1]");
            let from = point_at(&rt, 1, drawn(&rt, 1, cite.start) - 24);
            let to = point_at(&rt, 2, 40);
            drag(&mut rt, from, to);
            assert!(rt.state.reader.pipeline.gloss_state().entries().is_empty(), "no gloss opened");
            assert!(!has(&rt, "reader:gloss:"), "no gloss card mounted");
            assert_eq!(rt.state.reader.selection_toolbar, Some(SelectionAction::Highlight));
            letter(&mut rt, "h");
            let texts: Vec<_> = rt.state.reader.blocks[1..3].iter().map(|b| b.text.clone()).collect();
            assert_eq!(highlighted(&rt), [&texts[0][cite.start - 24..], texts[1][..40].trim_end()], "the citation is included");
            assert_eq!(rt.state.reader.highlights.items.len(), 1, "one highlight over two paragraphs");
            assert_same_block_rects(&before, &block_rects(&rt));
            assert_eq!(rt.live_only_warnings(), [] as [String; 0], "no drag left a stale view");
            // The washed citation still opens.
            rt.click("reader:cue:1:1");
            settle(&mut rt, 24);
            assert!(rt.state.reader.gloss_is_open(cite.gloss_id));
        }
    }

    #[test]
    fn toolbar_highlights_and_removes_and_hides_on_scroll() {
        for width in [1280.0, 520.0] {
            let mut rt = render_reader(ReaderShell::bundled(), (width, 800.0));
            settle(&mut rt, 4);
            let quote = "a small tax on attention";
            let idx = select(&mut rt, quote);
            let bar = rect(&rt, "reader:selection:toolbar");
            let text = rect(&rt, &format!("reader:text:{idx}"));
            assert!(bar[0] >= 0.0 && bar[0] + bar[2] <= width - SCROLLBAR_W && bar[1] > TOPBAR_H, "{bar:?}");
            assert!(bar[1] + bar[3] < text[1] + text[3]);
            assert_eq!(topbar_label(&rt, "reader:selection:highlight").as_deref(), Some("Highlight · H"));
            // Scrolling puts the toolbar away; the selection stays usable.
            rt.wheel_event(WheelEvent::new(0.0, -30.0).at(400.0, 420.0));
            settle(&mut rt, 3);
            assert!(!has(&rt, "reader:selection:"));
            assert_eq!(rt.selected_text().as_deref(), Some(quote));
            letter(&mut rt, "H");
            assert_eq!(highlighted(&rt), [quote]);
            assert_eq!(rt.selected_text(), None);

            select(&mut rt, quote);
            assert_eq!(topbar_label(&rt, "reader:selection:highlight").as_deref(), Some("Remove · H"));
            rt.click("reader:selection:highlight");
            settle(&mut rt, 3);
            assert!(rt.state.reader.highlights.items.is_empty());
            assert!(!has(&rt, "reader:selection:") && !has(&rt, "reader:topbar:focus"));
        }
        assert_eq!(toolbar_position([300.0, 60.0, 10.0, 28.0], [300.0, 88.0, 10.0, 28.0], 90.0, (760.0, 800.0)), (300.0, 122.0), "below when the top bar is in the way");
        assert_eq!(toolbar_position([740.0, 300.0, 10.0, 28.0], [740.0, 300.0, 10.0, 28.0], 90.0, (760.0, 800.0)).0, 650.0);
    }

    #[test]
    fn highlighted_blocks_keep_full_ink_in_skim() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let idx = mark(&mut rt, "It is to place information where it");
        let dim = (0..rt.state.reader.blocks.len())
            .find(|&i| rt.state.reader.wear.structural[i].0 < 10_000)
            .unwrap();
        bring_up(&mut rt, dim);
        let words: String = rt.state.reader.blocks[dim].text.split(' ').take(4).collect::<Vec<_>>().join(" ");
        letter(&mut rt, "s");
        settle(&mut rt, 20);
        rt.pointer_move(1000.0, 500.0);
        settle(&mut rt, 20);
        assert!(block_ink(&rt, dim) < 0.5);
        mark(&mut rt, &words);
        rt.pointer_move(1000.0, 500.0);
        settle(&mut rt, 30);
        assert_eq!((block_ink(&rt, dim), block_ink(&rt, idx)), (1.0, 1.0));
        // Clearing it lets the block dim again.
        mark(&mut rt, &words);
        rt.pointer_move(1000.0, 500.0);
        settle(&mut rt, 30);
        assert!(block_ink(&rt, dim) < 0.5);
    }

    #[test]
    fn focus_keeps_an_outline_and_gives_manual_folds_back() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        let idx = mark(&mut rt, "It is to place information where it");
        let h2: Vec<_> = rt.state.reader.sections.iter().copied().filter(|s| s.level == 2).collect();
        // The first section holds the highlight; it and its neighbour are folded by hand.
        assert!((h2[0].heading_index..=h2[0].fold_end_inclusive()).contains(&idx));
        let manual: Vec<_> = h2[..2].iter().map(|s| (s.heading_index, s.fold_end_inclusive())).collect();
        for s in &h2[..2] {
            rt.update(|st, tx| st.reader.toggle_section_fold(s.heading_index, tx));
            settle(&mut rt, 16);
        }
        let badges: Vec<_> = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.contains("highlight-badge"))).filter_map(|e| e.label).collect();
        assert_eq!(badges, ["1 highlight"]);

        let targets = rt.state.reader.focus_targets();
        rt.update(|st, tx| st.reader.set_skim(true, tx));
        assert_eq!(rt.state.reader.focus_targets(), targets, "Skim never changes what Focus keeps");
        rt.update(|st, tx| st.reader.set_skim(false, tx));
        letter(&mut rt, "f");
        assert_eq!(topbar_label(&rt, "reader:topbar:focus").as_deref(), Some("Focus, on"));
        let headings: Vec<_> = targets.iter().filter_map(|&t| rt.state.reader.blocks[t].heading_level()).collect();
        assert_eq!(headings, [1, 2, 3], "title, section, and subsection above the highlight");
        for t in 0..rt.state.reader.blocks.len() {
            assert_eq!(has(&rt, &format!("reader:text:{t}")), targets.contains(&t), "block {t}");
        }
        assert_projection_matches(&rt, "focus on");
        let on_screen = rect(&rt, &format!("reader:block:{idx}"));
        assert!(on_screen[1] + on_screen[3] > TOPBAR_H && on_screen[1] < 800.0, "the highlight stays in view");

        // Highlighting more does not refold.
        let folds = fold_ranges(&rt);
        select(&mut rt, "The alternative");
        letter(&mut rt, "h");
        assert_eq!(fold_ranges(&rt), folds);
        key(&mut rt, Key::Escape);
        assert_eq!(fold_ranges(&rt), manual, "Esc gives both manual folds back");
        // With nothing folded by hand, the highlight holds still while the page unfolds around it.
        rt.update(|st, tx| st.reader.unfold_all_folds(tx));
        settle(&mut rt, 20);
        bring_up(&mut rt, idx);
        letter(&mut rt, "f");
        let focused = rect(&rt, &format!("reader:block:{idx}"))[1];
        key(&mut rt, Key::Escape);
        let unfolded = rect(&rt, &format!("reader:block:{idx}"))[1];
        assert!((focused - unfolded).abs() < 0.6, "{focused} -> {unfolded}");
        rt.update(|st, tx| {
            st.reader.replace_folds(&manual);
            st.reader.scroll_within_content(0.0, tx);
            st.reader.sync_pipeline_live_values();
            st.reader.note_fold_structure();
        });
        settle(&mut rt, 4);
        assert!(rt.state.reader.focus.is_none() && rt.state.reader.highlights.has_live());
        assert_projection_matches(&rt, "focus off");

        // Opening a spine during Focus forgets the manual fold under it, but not the other.
        letter(&mut rt, "f");
        let over = rt.state.reader.pipeline.fold_state().folds().iter().find(|f| f.end_block >= manual[1].1).copied().unwrap();
        rt.update(|st, tx| st.reader.unfold_fold(over.id, tx));
        settle(&mut rt, 16);
        letter(&mut rt, "F");
        assert!((over.start_block..=over.end_block).contains(&manual[0].1), "it reached into both");
        assert_eq!(fold_ranges(&rt), []);
        rt.update(|st, tx| {
            st.reader.toggle_focus(tx);
            st.reader.focus = Some(FocusState { saved: vec![(3, 8), (13, 25), (31, 35)] });
            st.reader.forget_saved_folds_in(12, 14);
            assert_eq!(st.reader.focus.as_ref().unwrap().saved, [(3, 8), (31, 35)], "only what it touched");
            st.reader.unfold_all_folds(tx);
        });
        settle(&mut rt, 20);

        // `Unfold All` forgets everything.
        letter(&mut rt, "f");
        rt.click("reader:topbar:unfold-all");
        settle(&mut rt, 20);
        assert!(rt.state.reader.focus.is_none() && fold_ranges(&rt).is_empty());

        // Clearing the last highlight ends Focus.
        letter(&mut rt, "f");
        assert!(rt.state.reader.focus.is_some());
        let whole = rt.state.reader.blocks[idx].text.clone();
        select(&mut rt, &whole);
        letter(&mut rt, "h");
        // The whole block was not highlighted yet, so the first press extends it.
        select(&mut rt, &whole);
        letter(&mut rt, "h");
        assert!(rt.state.reader.focus.is_none() && fold_ranges(&rt).is_empty());
        assert!(!has(&rt, "reader:topbar:focus"));
    }

    #[test]
    fn layered_esc_clears_the_selection_first_and_never_a_highlight() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        mark(&mut rt, "It is to place information where it");
        letter(&mut rt, "s");
        letter(&mut rt, "f");
        rt.click("reader:cue:9:1001");
        settle(&mut rt, 20);
        select(&mut rt, "Consider a notation such");
        assert!(!has(&rt, "reader:selection:toolbar") || rt.selected_text().is_some());
        let state = |rt: &Runtime<ReaderState>| {
            let r = &rt.state.reader;
            (rt.selected_text().is_some(), r.has_glosses(), r.focus.is_some(), r.wear.skim)
        };
        assert_eq!(state(&rt), (true, true, true, true));
        for expected in [(false, true, true, true), (false, false, true, true), (false, false, false, true), (false, false, false, false)] {
            key(&mut rt, Key::Escape);
            settle(&mut rt, 20);
            assert_eq!(state(&rt), expected);
            assert_eq!(rt.state.reader.highlights.items.len(), 1);
        }
        for mods in [rune::Mods { ctrl: true, ..Default::default() }, rune::Mods { alt: true, ..Default::default() }] {
            assert!(!consumes(&mut rt, "f", mods));
        }
    }

    /// A Markdown file of its own that is deleted afterwards.
    struct TempPaper(PathBuf);

    impl TempPaper {
        fn new(name: &str, text: &str) -> Self {
            let path = std::env::temp_dir().join(format!("jenson-{}-{name}.md", std::process::id()));
            std::fs::write(&path, text).unwrap();
            Self(path)
        }
        fn write(&self, text: &str) {
            std::fs::write(&self.0, text).unwrap();
        }
        fn open(&self, width: f32) -> Runtime<ReaderState> {
            let mut rt = render_reader(ReaderShell::from_path(&self.0), (width, 800.0));
            settle(&mut rt, 4);
            rt
        }
    }

    impl Drop for TempPaper {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn swap_text(source: &str, from: &str, to: &str) -> String {
        assert_eq!(source.matches(from).count(), 1, "{from:?}");
        source.replace(from, to)
    }

    fn status(rt: &Runtime<ReaderState>) -> Option<String> {
        topbar_label(rt, "reader:topbar:status")
    }

    #[test]
    fn ui_m5_reload_reanchors_real_edits() {
        let paper = TempPaper::new("reanchor", SAMPLE_PAPER);
        let mut rt = paper.open(1280.0);
        let moved = "That boundary matters because reading is situated.";
        let reworded = "Every unnecessary interface element imposes a small tax on attention.";
        let deleted = "It is to place information where it can be found when needed";
        let kept = "Academic paper is rarely read the way";
        let kept = if SAMPLE_PAPER.contains(kept) { kept } else { "paper is rarely read the wa" };
        for quote in [kept, moved, reworded, deleted] {
            mark(&mut rt, quote);
        }
        assert_eq!(rt.state.reader.highlights.items.len(), 4);
        let edited = swap_text(SAMPLE_PAPER, moved, &format!("A paragraph that was not here before.\n\n{moved}"));
        let edited = swap_text(&edited, "imposes a small tax on attention.", "imposes a very small tax on attention.");
        let without = swap_text(&edited, deleted, "Consider this instead");
        paper.write(&without);
        letter(&mut rt, "r");
        settle(&mut rt, 4);
        assert!(rt.state.reader.blocks.iter().any(|b| b.text == "A paragraph that was not here before."));
        let shown = rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("not here before")));
        assert!(shown, "the new text is on the page");
        assert_eq!(status(&rt).as_deref(), Some("Reloaded · 1 approximate · 1 not found"));
        let found = highlighted(&rt);
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!(found[..2], [kept, moved]);
        assert!(found[2].contains("very small tax"), "{found:?}");
        let states: Vec<_> = rt.state.reader.highlights.items.iter().map(|h| h.parts[0].state).collect();
        assert_eq!(states, [Match::Exact, Match::Exact, Match::Approximate, Match::Missing]);
        assert_projection_matches(&rt, "reloaded");
        assert_eq!(rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("reader:highlight:"))).count(), 3);

        paper.write(&edited);
        letter(&mut rt, "R");
        settle(&mut rt, 4);
        assert_eq!(status(&rt).as_deref(), Some("Reloaded · 1 approximate"));
        assert!(highlighted(&rt).iter().any(|t| t == deleted), "the passage is back");
        // The message leaves by itself.
        for _ in 0..70 {
            rt.frame(0.1);
        }
        assert_eq!(status(&rt), None);
    }

    #[test]
    fn reload_keeps_place_wear_skim_and_manual_folds() {
        let paper = TempPaper::new("keeps", SAMPLE_PAPER);
        for (width, focus) in [(1280.0, false), (760.0, true)] {
            paper.write(SAMPLE_PAPER);
            let mut rt = paper.open(width);
            for tick in 0..70 {
                rt.pointer_move(width - 30.0 + (tick % 2) as f32, 500.0);
                rt.frame(0.1);
            }
            let read = rt.state.reader.pipeline.wear_state().read_ms(1).unwrap();
            assert!(read >= 5_000);
            mark(&mut rt, "It is to place information where it");
            let h2: Vec<_> = rt.state.reader.sections.iter().copied().filter(|s| s.level == 2).collect();
            for s in &h2[1..3] {
                rt.update(|st, tx| st.reader.toggle_section_fold(s.heading_index, tx));
                settle(&mut rt, 16);
            }
            letter(&mut rt, "s");
            settle(&mut rt, 16);
            if focus {
                letter(&mut rt, "f");
            } else {
                bring_up(&mut rt, 10);
            }
            let folds = fold_ranges(&rt);
            let place = rect(&rt, "reader:block:9");
            // One block added above everything, and one near the very end.
            let edited = swap_text(SAMPLE_PAPER, "That boundary matters", "Inserted near the top.\n\nThat boundary matters");
            paper.write(&format!("{edited}\n\nInserted at the end.\n"));
            letter(&mut rt, "r");
            settle(&mut rt, 4);
            let at = block_with(&rt, "Inserted near the top.");
            assert!(at < 9);
            assert_eq!(fold_ranges(&rt).len(), folds.len() + usize::from(focus && fold_ranges(&rt).len() > folds.len()));
            if focus {
                assert!(rt.state.reader.focus.is_some());
                assert_eq!(rt.state.reader.focus.as_ref().unwrap().saved.len(), 2);
                assert!(fold_ranges(&rt).iter().any(|r| (r.0..=r.1).contains(&at)), "the new block is folded");
            } else {
                assert_eq!(fold_ranges(&rt), folds.iter().map(|r| (r.0 + 1, r.1 + 1)).collect::<Vec<_>>());
                let now = rect(&rt, "reader:block:10");
                assert!((now[1] - place[1]).abs() < 1.0, "place moved from {place:?} to {now:?}");
            }
            assert_projection_matches(&rt, "reloaded with folds");
            assert_eq!(rt.state.reader.pipeline.wear_state().read_ms(1), Some(read.max(rt.state.reader.pipeline.wear_state().read_ms(1).unwrap())));
            assert!(rt.state.reader.wear.skim);
            let dims = |i: &usize| rt.state.reader.wear.structural[*i].0 < 10_000 && rt.state.reader.wear.hovered_block != Some(*i);
            let dim: Vec<_> = (1..rt.state.reader.blocks.len()).filter(dims).filter(|&i| has(&rt, &format!("reader:text:{i}"))).collect();
            assert!(!dim.is_empty() || focus);
            assert!(dim.iter().all(|&i| block_ink(&rt, i) < 0.75), "still dimmed, not fading in again");
            if focus {
                key(&mut rt, Key::Escape);
                let headings: Vec<_> = fold_ranges(&rt).iter().map(|r| rt.state.reader.blocks[r.0].text.clone()).collect();
                let wanted: Vec<_> = h2[1..3].iter().map(|s| ReaderShell::bundled().blocks[s.heading_index].text.clone()).collect();
                assert_eq!(headings, wanted);
            }
        }
    }

    #[test]
    fn a_failed_reload_keeps_the_page_and_highlights() {
        let paper = TempPaper::new("fails", SAMPLE_PAPER);
        let mut rt = paper.open(1280.0);
        let quote = "a small tax on attention";
        mark(&mut rt, quote);
        for broken in [Some("  \n"), None] {
            match broken {
                Some(text) => paper.write(text),
                None => std::fs::remove_file(&paper.0).unwrap(),
            }
            letter(&mut rt, "r");
            assert_eq!(status(&rt).as_deref(), Some(reload::RELOAD_FAILED));
            assert!(rt.state.reader.error.is_none() && has(&rt, "reader:block:45"));
            assert_eq!(highlighted(&rt), [quote]);
        }
        // Unchanged text costs nothing.
        paper.write(SAMPLE_PAPER);
        rt.state.reader.perf.reset();
        letter(&mut rt, "r");
        assert_eq!(status(&rt).as_deref(), Some("Reloaded"));
        assert_eq!((rt.state.reader.generation, rt.state.reader.perf.block_builds.get()), (0, 0));
    }

    #[test]
    fn highlights_and_focus_are_fast_bounded_and_linear() {
        // The same limits hold however long the paper is.
        for copies in [1, 4] {
            check_highlight_and_focus_limits(copies);
        }
    }

    fn check_highlight_and_focus_limits(copies: usize) {
        let text = format!("{SAMPLE_PAPER}\n\n").repeat(copies);
        let paper = TempPaper::new(&format!("perf{copies}"), &text);
        let mut rt = paper.open(1280.0);
        println!("M5PERF {} blocks", rt.state.reader.blocks.len());
        // Debug builds re-run some views to verify `live_only`; that is not the app's doing.
        rt.check_live_only(false);
        let idx = block_with(&rt, "It is to place information where it");
        bring_up(&mut rt, idx);
        let (from, to) = (point_at(&rt, idx, 20), point_at(&rt, idx, 60));
        settle(&mut rt, 3);
        let perf = |rt: &Runtime<ReaderState>| {
            let p = &rt.state.reader.perf;
            (p.view_calls.get(), p.block_builds.get(), p.measure_commits.get())
        };
        rt.state.reader.perf.reset();
        rt.pointer_move(from.0, from.1);
        rt.frame(0.016);
        rt.pointer_down(from.0, from.1);
        for step in 1..=30 {
            let f = step as f32 / 30.0;
            rt.pointer_move(from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
            rt.frame(0.016);
        }
        println!("drag (views, block builds, measures): {:?}", perf(&rt));
        assert_eq!(perf(&rt), (0, 0, 0), "dragging runs no view");
        rt.pointer_up(to.0, to.1);
        settle(&mut rt, 4);
        println!("release: {:?}", perf(&rt));
        assert!(perf(&rt).0 <= 3 && perf(&rt).1 == 0);

        rt.state.reader.perf.reset();
        letter(&mut rt, "h");
        println!("highlight: {:?}", perf(&rt));
        assert!(perf(&rt).0 <= 3);
        assert_eq!((perf(&rt).1, perf(&rt).2), (1, 0), "only the highlighted block rebuilds");

        for (name, ticks) in [("focus on", 0), ("focus off", 0)] {
            rt.state.reader.perf.reset();
            letter(&mut rt, "f");
            println!("{name}: {:?}, view {} us", perf(&rt), rt.state.reader.perf.view_ns.get() / 1000);
            assert!(perf(&rt).0 <= 4, "{name}");
            assert_eq!(perf(&rt).2, 0);
            assert_eq!(rt.state.reader.perf.fold_step_ticks.get(), ticks, "{name} is instant");
        }
        settle(&mut rt, 4);
        rt.state.reader.perf.reset();
        settle(&mut rt, 60);
        println!("idle: {:?}", perf(&rt));
        assert_eq!(perf(&rt), (0, 0, 0));
        assert_eq!(rt.state.reader.highlights.resolve_passes, 0, "nothing resolves until a reload");

        paper.write(&format!("{text}One more line.\n"));
        rt.state.reader.perf.reset();
        letter(&mut rt, "r");
        settle(&mut rt, 60);
        let blocks = rt.state.reader.blocks.len() as u32;
        println!("reload: {:?} of {blocks} blocks", perf(&rt));
        assert_eq!(rt.state.reader.highlights.resolve_passes, 1, "anchors resolve once per reload");
        assert!(perf(&rt).0 <= 6 && perf(&rt).1 <= 2 * blocks && perf(&rt).2 == 1, "{:?}", perf(&rt));
    }

    #[test]
    fn reload_holds_the_first_block_when_the_highlighted_one_is_gone() {
        let paper = TempPaper::new("place", SAMPLE_PAPER);
        let mut rt = paper.open(1280.0);
        let quote = "It is to place information where it";
        let idx = mark(&mut rt, quote);
        let first = rt.state.reader.first_on_screen(|_| true).unwrap();
        assert!(first < idx, "another block leads the page");
        let before = rect(&rt, &format!("reader:block:{first}"))[1];
        let whole = SAMPLE_PAPER.lines().find(|l| l.contains(quote)).unwrap();
        let edited = swap_text(SAMPLE_PAPER, &format!("{whole}\n"), "");
        let lead = "A scientific paper is rarely read";
        paper.write(&swap_text(&edited, lead, &format!("Inserted near the top.\n\n{lead}")));
        letter(&mut rt, "r");
        settle(&mut rt, 4);
        assert_eq!(status(&rt).as_deref(), Some("Reloaded · 1 not found"));
        let after = rect(&rt, &format!("reader:block:{}", first + 1))[1];
        assert!((before - after).abs() < 1.0, "{before} -> {after}");
    }

    const GFM_SHOWCASE: &str = include_str!("../../../../assets/gfm_showcase.md");

    fn open_showcase(width: f32) -> Runtime<ReaderState> {
        let mut rt = render_reader(ReaderShell::from_source(GFM_SHOWCASE, "gfm.md"), (width, 800.0));
        settle(&mut rt, 4);
        rt
    }

    fn hover_link(rt: &mut Runtime<ReaderState>, id: &str) {
        let (x, y) = rt.find(id).unwrap_or_else(|| panic!("no link {id}"));
        rt.pointer_move(x, y);
        settle(rt, 2);
    }

    /// Every mounted block is where the pipeline says it is, at the height it was measured at.
    fn assert_pipeline_matches_page(rt: &Runtime<ReaderState>) {
        let shell = &rt.state.reader;
        let layout = shell.pipeline.layout(&shell.gloss_blocks, &shell.current_pipeline_config());
        for el in rt.elements() {
            let Some(idx) = el.key.as_deref().and_then(|k| k.strip_prefix("reader:block:")) else {
                continue;
            };
            let idx: usize = idx.parse().unwrap();
            let top = shell.block_screen_top(&layout, idx) - shell.scroll_y + TOPBAR_H;
            assert!((top - el.rect[1]).abs() < 1.5, "block {idx}: pipeline {top}, page {}", el.rect[1]);
            assert!((shell.gloss_blocks[idx].height.to_f32_px() - el.rect[3]).abs() < 1.0, "block {idx}");
        }
    }

    #[test]
    fn ui_m6a_showcase_fits_every_width() {
        for width in [1280.0, 760.0, 520.0] {
            let rt = open_showcase(width);
            let column = rect(&rt, "reader:column");
            assert_pipeline_matches_page(&rt);
            for el in rt.elements() {
                assert!(!el.text_cut, "{width}: cut text {:?}", el.text);
                let Some(key) = el.key.as_deref() else { continue };
                if ["reader:block:", "reader:table:", "reader:cell:", "reader:hr:", "reader:task:"]
                    .iter()
                    .any(|p| key.starts_with(p))
                {
                    let (left, right) = (el.rect[0], el.rect[0] + el.rect[2]);
                    assert!(left >= column[0] - wear::PATINA_CLEARANCE, "{width}: {key} meets the wear hairline");
                    assert!(right <= column[0] + column[2] + 0.5, "{width}: {key} leaves the measure");
                }
            }
            // Cells of one column share an edge, and rows never overlap.
            let table = block_with(&rt, "Leading");
            for r in 1..=4 {
                for c in 0..4 {
                    let head = rect(&rt, &format!("reader:cell:{table}:0:{c}"));
                    let cell = rect(&rt, &format!("reader:cell:{table}:{r}:{c}"));
                    let above = rect(&rt, &format!("reader:row:{table}:{}", r - 1));
                    assert!((head[0] - cell[0]).abs() < 0.5 && (head[2] - cell[2]).abs() < 0.5);
                    assert!(cell[1] >= above[1] + above[3] - 0.5);
                }
            }
            let rule = rect(&rt, &format!("reader:hr:{}", rt.state.reader.blocks.iter().position(|b| b.kind == BlockKind::Rule).unwrap()));
            assert!((rule[0] + rule[2] / 2.0 - column[0] - column[2] / 2.0).abs() < 1.0, "rule is centered");
        }
    }

    #[test]
    fn ui_m6a_anchor_unfolds_then_glides() {
        let mut rt = open_showcase(1280.0);
        let target = block_with(&rt, "Before printing");
        let other = block_with(&rt, "Measurements");
        for heading in [target, other] {
            rt.update(|st, tx| st.reader.toggle_section_fold(heading, tx));
            settle(&mut rt, 24);
        }
        assert_eq!(rt.state.reader.collapsed_ranges().len(), 2);
        // `Runtime::click` runs to rest, so press by hand to see the way there.
        let (x, y) = rt.find("reader:link:1:1").expect("link");
        rt.pointer_move(x, y);
        settle(&mut rt, 1);
        rt.pointer_down(x, y);
        settle(&mut rt, 1);
        rt.pointer_up(x, y);
        settle(&mut rt, 1);
        assert_eq!(rt.state.reader.collapsed_ranges().len(), 1, "only the target's fold opens");
        settle(&mut rt, 3);
        let gliding = rect(&rt, &format!("reader:block:{target}"))[1];
        settle(&mut rt, 90);
        let landed = rect(&rt, &format!("reader:block:{target}"))[1];
        assert!((landed - TOPBAR_H - BASELINE).abs() < 1.5, "heading lands under the top bar: {landed}");
        assert!(gliding > landed + 4.0, "the page glides instead of jumping: {gliding}");
        assert_pipeline_matches_page(&rt);

        // A link also leads out of what Focus folded away.
        let mut rt = open_showcase(1280.0);
        mark(&mut rt, "Everything below");
        letter(&mut rt, "f");
        settle(&mut rt, 4);
        rt.click("reader:link:1:0");
        settle(&mut rt, 90);
        let landed = rect(&rt, &format!("reader:block:{other}"))[1];
        assert!((TOPBAR_H..400.0).contains(&landed), "{landed}");
    }

    #[test]
    fn ui_m6a_links_preview_open_and_explain_themselves() {
        let mut rt = open_showcase(1280.0);
        assert!(!has(&rt, "reader:link:preview"), "quiet at rest");
        hover_link(&mut rt, "reader:link:1:0");
        let before = block_rects(&rt);
        assert_eq!(topbar_label(&rt, "reader:link:preview").as_deref(), Some("§ Measurements"));
        let builds = rt.state.reader.perf.block_builds.get();
        let table = block_with(&rt, "Leading");
        hover_link(&mut rt, &format!("reader:link:{table}:0"));
        assert_eq!(topbar_label(&rt, "reader:link:preview").as_deref(), Some("https://example.com/type-scale"));
        assert_eq!(rt.state.reader.perf.block_builds.get(), builds, "a preview rebuilds no block");
        assert_eq!(block_rects(&rt), before, "a preview moves nothing");
        let slip = rect(&rt, "reader:link:preview");
        assert!(slip[0] + slip[2] <= 1280.0 - SCROLLBAR_W && slip[1] + slip[3] <= 800.0);
        rt.click(&format!("reader:link:{table}:0"));
        settle(&mut rt, 2);
        assert_eq!(rt.take_url_requests().len(), 1, "a web link is handed to the system");
        rt.pointer_move(1100.0, 400.0);
        settle(&mut rt, 2);
        assert!(!has(&rt, "reader:link:preview"));

        let last = block_with(&rt, "companion notes");
        bring_up(&mut rt, last);
        let scroll = rt.state.reader.scroll_y;
        rt.click(&format!("reader:link:{last}:2"));
        settle(&mut rt, 2);
        assert_eq!(status(&rt).as_deref(), Some("companion.md can't be opened from here yet"));
        assert!(rt.take_url_requests().is_empty());
        assert_eq!(rt.state.reader.scroll_y, scroll);

        let mut rt = render_reader(
            ReaderShell::from_source("[a](#nowhere) [b](javascript:x) [c](#top)\n\n[1] x\n", "x.md"),
            (1280.0, 800.0),
        );
        settle(&mut rt, 4);
        rt.click("reader:link:0:0");
        settle(&mut rt, 2);
        assert_eq!(status(&rt).as_deref(), Some("No section “nowhere”"));
        rt.click("reader:link:0:1");
        settle(&mut rt, 2);
        assert_eq!(status(&rt).as_deref(), Some("This kind of link isn't opened"));
        assert!(rt.take_url_requests().is_empty());
    }

    #[test]
    fn ui_m6a_highlights_pass_over_tables() {
        let paper = TempPaper::new("tables", "Before the table.\n\n| A | B |\n|---|---|\n| one | two |\n\n---\n\nAfter the table.\n");
        let mut rt = paper.open(1280.0);
        let (from, to) = (point_at(&rt, 0, 7), point_at(&rt, 3, 5));
        drag(&mut rt, from, to);
        letter(&mut rt, "h");
        assert_eq!(highlighted(&rt), ["the table.", "After"], "the drag is kept on both sides");
        // A drag inside the table can be copied, marks nothing, and says why.
        let note = Some(highlight::TABLES_NOT_HIGHLIGHTED);
        let mut fresh = paper.open(1280.0);
        let cell = rect(&fresh, "reader:cell:1:1:0");
        let inside = (cell[0] + 40.0, cell[1] + 12.0);
        assert_eq!(status(&fresh), None);
        drag(&mut fresh, (cell[0] + 0.5, cell[1] + 12.0), inside);
        assert_eq!(fresh.selected_text().as_deref(), Some("one"));
        assert_eq!(status(&fresh).as_deref(), note);
        assert!(!has(&fresh, "reader:selection:toolbar"));
        letter(&mut fresh, "h");
        assert!(fresh.state.reader.highlights.items.is_empty());
        // One end in the table: the prose is marked, the cells are not.
        for (prose, kept) in [((0, 7), "the table."), ((3, 5), "After")] {
            for prose_first in [true, false] {
                let mut fresh = paper.open(1280.0);
                let prose = point_at(&fresh, prose.0, prose.1);
                let (from, to) = if prose_first { (prose, inside) } else { (inside, prose) };
                drag(&mut fresh, from, to);
                assert!(has(&fresh, "reader:selection:toolbar"));
                assert_eq!(status(&fresh), None, "the toolbar speaks for itself");
                letter(&mut fresh, "h");
                assert_eq!(highlighted(&fresh), [kept], "prose first: {prose_first}");
                assert_eq!(status(&fresh).as_deref(), note);
            }
        }
        // The marked words now only exist in a cell: they go missing instead of landing there.
        paper.write("Intro.\n\n| A | B |\n|---|---|\n| the table. | After |\n");
        letter(&mut rt, "r");
        settle(&mut rt, 4);
        assert!(highlighted(&rt).is_empty());
        assert_eq!(status(&rt).as_deref(), Some("Reloaded · 1 not found"));
    }

    #[test]
    fn ui_m6a_table_gloss_opens_beneath_the_table() {
        let mut rt = open_showcase(760.0);
        let table = block_with(&rt, "Leading");
        rt.click(&format!("reader:cue:{table}:2"));
        settle(&mut rt, 4);
        assert_pipeline_matches_page(&rt);
        settle(&mut rt, 20);
        let (grid, card) = (rect(&rt, &format!("reader:table:{table}")), rect(&rt, "reader:gloss:interline:2"));
        let next = rect(&rt, &format!("reader:block:{}", table + 1));
        assert!((card[1] - (grid[1] + grid[3]) - TABLE_GLOSS_GAP).abs() < 0.6, "the card clears the rule");
        assert!((next[1] - (card[1] + card[3]) - 14.0).abs() < 0.6, "the rest of the margin follows it");
        assert_pipeline_matches_page(&rt);
        press_escape(&mut rt);
        settle(&mut rt, 24);
        assert!(!has(&rt, "reader:gloss:interline:"));
    }

    #[test]
    fn ui_m6a_quote_hairlines_run_unbroken() {
        let rt = open_showcase(1280.0);
        let shell = &rt.state.reader;
        let quoted: Vec<usize> = (0..shell.blocks.len()).filter(|&i| !shell.blocks[i].quotes.is_empty()).collect();
        assert_eq!(quoted.len(), 5);
        for pair in quoted.windows(2) {
            let (a, b) = (rect(&rt, &format!("reader:block:{}", pair[0])), rect(&rt, &format!("reader:block:{}", pair[1])));
            assert!((a[1] + a[3] - b[1]).abs() < 0.5, "blocks {pair:?} of one quote touch");
        }
    }

    #[test]
    fn nested_content_draws_without_panicking() {
        let deep = format!("{}deep\n\n{}x\n", "> ".repeat(12), (0..12).map(|n| format!("{}- a\n", "  ".repeat(n))).collect::<String>());
        let mixed = "- > quoted in a list\n  >\n  > 1. item\n  >    | a | b |\n  >    |---|---|\n  >    | 1 | 2 |\n- # heading in a list\n- ```\n  code\n  ```\n-\n";
        for source in [deep.as_str(), mixed, "---\n\n***\n\nx", "- [ ]\n- [x] \n"] {
            for width in [1280.0, 520.0] {
                let mut rt = render_reader(ReaderShell::from_source(source, "x.md"), (width, 800.0));
                settle(&mut rt, 4);
                assert!(rt.state.reader.error.is_none(), "{source:?}");
                assert!(!rt.elements().iter().any(|e| e.text_cut), "{source:?}");
                assert_pipeline_matches_page(&rt);
            }
        }
        assert!(ReaderShell::from_source("---\n", "x.md").error.is_some(), "a rule alone is nothing to read");
    }

    fn chord(rt: &mut Runtime<ReaderState>, letter: char) {
        rt.key(KeyEvent {
            key: Key::Command(letter),
            mods: rune::Mods { ctrl: true, cmd: true, ..rune::Mods::default() },
        });
        settle(rt, 3);
    }

    fn enter(rt: &mut Runtime<ReaderState>, shift: bool) {
        rt.key(KeyEvent { key: Key::Enter, mods: rune::Mods { shift, ..rune::Mods::default() } });
        settle(rt, 6);
        // Until the glide has carried the match to rest.
        let mut still = (None, 0);
        for _ in 0..90 {
            let at = element_rect(rt, search::ACTIVE_KEY);
            still = if at == still.0 { (at, still.1 + 1) } else { (at, 0) };
            if still.1 >= 4 {
                break;
            }
            settle(rt, 1);
        }
    }

    fn type_text(rt: &mut Runtime<ReaderState>, text: &str) {
        for c in text.chars() {
            letter(rt, &c.to_string());
        }
    }

    fn count(rt: &Runtime<ReaderState>) -> String {
        rt.state.reader.search.as_ref().expect("search is open").count_text()
    }

    fn query(rt: &Runtime<ReaderState>) -> String {
        rt.state.reader.search.as_ref().expect("search is open").edit.text.clone()
    }

    fn fold(rt: &mut Runtime<ReaderState>, heading: usize) {
        rt.update(|st, tx| st.reader.toggle_section_fold(heading, tx));
        settle(rt, 24);
    }

    /// Asserts the active match is painted, below the top bar, and clear of the slip.
    fn assert_match_in_view(rt: &Runtime<ReaderState>) {
        let at = rect(rt, search::ACTIVE_KEY);
        assert!(at[1] >= TOPBAR_H && at[1] + at[3] <= 800.0, "{at:?}");
        let slip = rect(rt, "reader:search:bar");
        let apart = at[0] + at[2] <= slip[0] || at[1] >= slip[1] + slip[3];
        assert!(apart, "match {at:?} behind the slip {slip:?}");
    }

    #[test]
    fn ui_m6b_typing_in_search_never_reaches_the_reader() {
        for opener in ["/", "ctrl+f"] {
            let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
            settle(&mut rt, 4);
            assert!(!has(&rt, "reader:search:") && !has(&rt, "reader:file:"), "quiet at launch");
            mark(&mut rt, "It is to place information where it");
            let scroll = rt.state.reader.scroll_y;
            let before = block_rects(&rt);
            if opener == "/" { letter(&mut rt, "/") } else { chord(&mut rt, 'f') }
            assert_eq!(query(&rt), "", "the key that opens the slip is not typed into it");
            type_text(&mut rt, "sfhr/jk S");
            assert_eq!(query(&rt), "sfhr/jk S");
            for k in [Key::Down, Key::Up, Key::PageDown, Key::PageUp, Key::Home, Key::End] {
                key(&mut rt, k);
            }
            let shell = &rt.state.reader;
            assert!(!shell.wear.skim && shell.focus.is_none() && shell.status.is_none());
            assert_eq!(shell.highlights.items.len(), 1);
            assert_eq!(shell.scroll_y, scroll, "nothing scrolls the page");
            assert_same_block_rects(&before, &block_rects(&rt));
            assert_eq!(count(&rt), "0 / 0");
            key(&mut rt, Key::Escape);
            settle(&mut rt, 3);
            assert!(!has(&rt, "reader:search:"));
            letter(&mut rt, "s");
            assert!(rt.state.reader.wear.skim, "the page has its keys back");
        }
        // AltGr and other chords are not the shortcut.
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.key(KeyEvent { key: Key::Command('f'), mods: rune::Mods { ctrl: true, cmd: true, alt: true, ..Default::default() } });
        settle(&mut rt, 3);
        assert!(rt.state.reader.search.is_none());
    }

    #[test]
    fn ui_m6b_esc_closes_search_first() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        letter(&mut rt, "s");
        fold(&mut rt, 7);
        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        select(&mut rt, "This essay is about what happens");
        assert!(rt.state.reader.selection_toolbar.is_some());
        for clicked_away in [false, true] {
            chord(&mut rt, 'f');
            type_text(&mut rt, "the");
            assert!(rt.selected_text().is_some_and(|t| t.contains("This essay")), "the selection waits");
            if clicked_away {
                rt.update(|_, tx| tx.blur());
                settle(&mut rt, 2);
            }
            key(&mut rt, Key::Escape);
            settle(&mut rt, 3);
            assert!(rt.state.reader.search.is_none());
            assert!(rt.selected_text().is_some_and(|t| t.contains("This essay")), "only search closed");
        }
        key(&mut rt, Key::Escape);
        settle(&mut rt, 3);
        assert!(rt.state.reader.selection_toolbar.is_none() && rt.state.reader.has_glosses());
        key(&mut rt, Key::Escape);
        settle(&mut rt, 24);
        assert!(!rt.state.reader.has_glosses() && rt.state.reader.has_active_folds());
        key(&mut rt, Key::Escape);
        settle(&mut rt, 24);
        assert!(!rt.state.reader.has_active_folds() && rt.state.reader.wear.skim);
        key(&mut rt, Key::Escape);
        assert!(!rt.state.reader.wear.skim);
    }

    /// Its own test at each width, so that they run side by side.
    fn assert_enter_unfolds_and_reveals(width: f32) {
        let mut rt = render_reader(ReaderShell::bundled(), (width, 800.0));
        settle(&mut rt, 4);
        let target = block_with(&rt, "It is to place information where it");
        fold(&mut rt, 3);
        assert!(!has(&rt, &format!("reader:block:{target}")));
        let scroll = rt.state.reader.scroll_y;
        letter(&mut rt, "/");
        type_text(&mut rt, "INFORMATION WHERE");
        assert_eq!(count(&rt), "1 / 1");
        assert_eq!(rt.state.reader.collapsed_ranges().len(), 1, "typing opens nothing");
        assert_eq!(rt.state.reader.scroll_y, scroll);
        enter(&mut rt, false);
        assert!(rt.state.reader.collapsed_ranges().is_empty());
        assert_eq!(count(&rt), "1 / 1");
        assert_match_in_view(&rt);
        assert_pipeline_matches_page(&rt);
        // Every step lands in view, in both directions, and wraps around.
        chord(&mut rt, 'f');
        type_text(&mut rt, "reader");
        let total = rt.state.reader.search.as_ref().unwrap().matches.len();
        assert!(total > 10);
        let start = rt.state.reader.search.as_ref().unwrap().active.unwrap();
        for shift in [false, true] {
            for _ in 0..total {
                enter(&mut rt, shift);
                assert_match_in_view(&rt);
            }
        }
        let end = rt.state.reader.search.as_ref().unwrap().active.unwrap();
        assert!(end == start || (end + 1) % total == start, "a full lap each way: {start} -> {end}");
    }

    #[test]
    fn ui_m6b_enter_unfolds_and_reveals() {
        assert_enter_unfolds_and_reveals(1280.0);
    }

    #[test]
    fn ui_m6b_enter_unfolds_and_reveals_at_760() {
        assert_enter_unfolds_and_reveals(760.0);
    }

    #[test]
    fn ui_m6b_enter_unfolds_and_reveals_at_520() {
        assert_enter_unfolds_and_reveals(520.0);
    }

    #[test]
    fn ui_m6b_search_reaches_into_focus_cells_and_cues() {
        let mut rt = open_showcase(760.0);
        let table = block_with(&rt, "Leading");
        letter(&mut rt, "/");
        type_text(&mut rt, "leading");
        let in_table = |rt: &Runtime<ReaderState>| {
            rt.state.reader.search.as_ref().unwrap().active_match().unwrap().block == table
        };
        for _ in 0..rt.state.reader.search.as_ref().unwrap().matches.len() {
            if in_table(&rt) {
                break;
            }
            enter(&mut rt, false);
        }
        assert!(in_table(&rt));
        enter(&mut rt, true);
        enter(&mut rt, false);
        assert!(in_table(&rt));
        let (at, grid) = (rect(&rt, search::ACTIVE_KEY), rect(&rt, &format!("reader:table:{table}")));
        assert!(at[0] >= grid[0] && at[1] >= grid[1] && at[1] + at[3] <= grid[1] + grid[3]);

        // A match that is a cue is painted on the cue.
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        letter(&mut rt, "/");
        type_text(&mut rt, "[2]");
        let mut on_cues = 0;
        for _ in 0..rt.state.reader.search.as_ref().unwrap().matches.len() {
            enter(&mut rt, false);
            assert_match_in_view(&rt);
            let block = rt.state.reader.search.as_ref().unwrap().active_match().unwrap().block;
            // The list of references names it in plain text.
            if let Some(cue) = element_rect(&rt, &format!("reader:cue:{block}:2")) {
                let at = rect(&rt, search::ACTIVE_KEY);
                assert!((at[0] - cue[0]).abs() < 3.0 && (at[1] - cue[1]).abs() < 4.0, "{at:?} on {cue:?}");
                on_cues += 1;
            }
        }
        assert!(on_cues >= 2, "{on_cues}");

        // Focus folds everything else away; stepping opens only what hides the match.
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        mark(&mut rt, "It is to place information where it");
        letter(&mut rt, "f");
        settle(&mut rt, 4);
        let folds = rt.state.reader.collapsed_ranges().len();
        letter(&mut rt, "/");
        type_text(&mut rt, "stable anchors");
        enter(&mut rt, false);
        assert_eq!(rt.state.reader.collapsed_ranges().len(), folds - 1);
        assert_match_in_view(&rt);
        assert_pipeline_matches_page(&rt);
    }

    #[test]
    fn ui_m6b_search_rebuilds_only_matching_blocks() {
        for copies in [1, 4] {
            let text = format!("{SAMPLE_PAPER}\n\n").repeat(copies);
            let mut rt = render_reader(ReaderShell::from_source(&text, "x.md"), (1280.0, 800.0));
            settle(&mut rt, 4);
            rt.check_live_only(false);
            let blocks = rt.state.reader.blocks.len();
            let signatures = |rt: &Runtime<ReaderState>| -> Vec<u64> {
                (0..blocks).map(|idx| search::signature(&rt.state.reader, idx)).collect()
            };
            let perf = |rt: &Runtime<ReaderState>| {
                let p = &rt.state.reader.perf;
                (p.view_calls.get(), p.block_builds.get(), p.measure_commits.get(), p.block_layout_cb.get())
            };
            let before = block_rects(&rt);
            rt.state.reader.perf.reset();
            letter(&mut rt, "/");
            println!("M6BPERF {blocks} blocks, open (views, builds, measures, layouts): {:?}", perf(&rt));
            assert_eq!((perf(&rt).1, perf(&rt).2, perf(&rt).3), (0, 0, 0), "opening rebuilds nothing");
            for c in "threshold".chars() {
                let was = signatures(&rt);
                rt.state.reader.perf.reset();
                letter(&mut rt, &c.to_string());
                let changed = was.iter().zip(signatures(&rt)).filter(|(a, b)| **a != *b).count() as u32;
                println!("type {c:?} ({}): {:?}, {changed} blocks changed", count(&rt), perf(&rt));
                assert_eq!(perf(&rt).1, changed, "exactly the changed blocks rebuild");
                assert_eq!((perf(&rt).2, perf(&rt).3), (0, 0), "no block is measured again");
                assert!(perf(&rt).0 <= 4, "{:?}", perf(&rt));
            }
            assert!(has(&rt, search::ACTIVE_KEY) || rt.state.reader.search.as_ref().unwrap().active.is_some());
            for _ in 0..2 {
                rt.state.reader.perf.reset();
                enter(&mut rt, false);
                println!("step: {:?}", perf(&rt));
                assert!(perf(&rt).1 <= 2 && perf(&rt).2 == 0, "a step rebuilds the match it leaves and the one it reaches");
            }
            settle(&mut rt, 4);
            rt.state.reader.perf.reset();
            settle(&mut rt, 60);
            assert_eq!((perf(&rt).1, perf(&rt).2), (0, 0), "idle");
            let matching = signatures(&rt).iter().filter(|s| **s != 0).count() as u32;
            key(&mut rt, Key::Escape);
            settle(&mut rt, 3);
            assert_eq!(perf(&rt).1, matching, "closing clears only the blocks that had matches");
            key(&mut rt, Key::Home);
            assert_same_block_rects(&before, &block_rects(&rt));
        }
    }

    #[test]
    fn ui_m6b_reload_keeps_the_search() {
        let paper = TempPaper::new("find", "one two\n\ntwo\n");
        let mut rt = paper.open(1280.0);
        letter(&mut rt, "/");
        type_text(&mut rt, "two");
        assert_eq!(count(&rt), "1 / 2");
        paper.write("two\n\none two\n\ntwo\n");
        rt.update(|st, tx| {
            st.reader.reload(tx);
        });
        settle(&mut rt, 4);
        assert_eq!(count(&rt), "1 / 3");
    }

    /// The new page as if it had been the first one opened.
    fn assert_fresh(rt: &Runtime<ReaderState>, generation: u64) {
        let shell = &rt.state.reader;
        assert_eq!(shell.generation, generation);
        assert!(shell.highlights.items.is_empty() && shell.focus.is_none() && shell.search.is_none());
        assert!(!shell.has_active_folds() && !shell.has_glosses() && !shell.wear.skim);
        assert!(shell.pipeline.wear_state().styles().iter().all(|s| s.read_wear_bps.0 < 1_000));
        assert_eq!(rt.selected_text(), None);
        assert!(!has(rt, "reader:file:") && !has(rt, "reader:highlight:") && !has(rt, "reader:wear:"));
        assert_pipeline_matches_page(rt);
    }

    /// A page with one of everything that must not survive a change of document.
    fn used_paper(name: &str) -> (TempPaper, Runtime<ReaderState>) {
        let paper = TempPaper::new(name, SAMPLE_PAPER);
        let mut rt = paper.open(1280.0);
        letter(&mut rt, "s");
        rt.click("reader:cue:1:1");
        settle(&mut rt, 24);
        fold(&mut rt, 13);
        bring_up(&mut rt, 9);
        read_actively(&mut rt, 16);
        assert!(rt.state.reader.scroll_y > 0.0);
        (paper, rt)
    }

    #[test]
    fn ui_m6b_dialog_and_drop_open_a_fresh_page() {
        let other = TempPaper::new("other", "# Another paper\n\nIts only paragraph.\n");
        let (paper, mut rt) = used_paper("used");
        letter(&mut rt, "/");
        chord(&mut rt, 'o');
        let (_, options) = rt.file_dialog().expect("Ctrl+O works while typing");
        assert_eq!(options.directory.as_deref(), paper.0.parent());
        assert_eq!(options.filters[0].1, open::MARKDOWN_EXTENSIONS);
        rt.resolve_file_dialog(None).unwrap();
        settle(&mut rt, 3);
        assert_eq!(rt.state.reader.generation, 0, "cancelling changes nothing");
        key(&mut rt, Key::Escape);
        chord(&mut rt, 'o');
        rt.resolve_file_dialog(Some(other.0.clone())).unwrap();
        settle(&mut rt, 4);
        assert_fresh(&rt, 1);
        assert_eq!(rt.state.reader.blocks.len(), 2);
        assert_eq!(rt.state.reader.scroll_y, 0.0);
        assert!(!has(&rt, "reader:block:2"), "nothing of the old page is left");
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Its only paragraph.")));

        // Back to a long paper, from the middle of a long one: it starts at its top.
        let (_paper, mut rt) = used_paper("used2");
        rt.drop_files(vec![paper.0.clone()], Some((400.0, 400.0)));
        settle(&mut rt, 4);
        assert_fresh(&rt, 1);
        assert_eq!((rt.state.reader.scroll_y, topbar_label(&rt, "reader:progress").as_deref()), (0.0, Some("0%")));
        assert!(!has(&rt, "reader:header:title"), "the running title waits for the opening heading");
        let fresh = paper.open(1280.0);
        assert_same_block_rects(&block_rects(&fresh), &block_rects(&rt));
        assert!((fresh.state.reader.h1_bottom_doc - rt.state.reader.h1_bottom_doc).abs() < 0.5);
    }

    #[test]
    fn ui_m6b_a_file_opened_from_the_search_field_gives_the_keys_back() {
        let other = TempPaper::new("typing", "# Another paper\n\nIts only paragraph.\n");
        for dropped in [true, false] {
            let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
            settle(&mut rt, 4);
            letter(&mut rt, "/");
            type_text(&mut rt, "the");
            if dropped {
                rt.drop_files(vec![other.0.clone()], Some((400.0, 400.0)));
            } else {
                chord(&mut rt, 'o');
                rt.resolve_file_dialog(Some(other.0.clone())).unwrap();
            }
            settle(&mut rt, 4);
            assert_eq!(rt.state.reader.generation, 1);
            letter(&mut rt, "s");
            assert!(rt.state.reader.wear.skim, "dropped: {dropped}");
        }
    }

    #[test]
    fn ui_m6b_every_kind_of_block_shows_its_match() {
        let source = "# Title\n\n## alphaword\n\n- betaword\n- [ ] gammaword\n\n> deltaword\n\n```\nepsilonword\n```\n\n| a |\n|---|\n| zetaword |\n\n1. etaword\n\n**thetaword** and [iotaword](#title)\n";
        let mut rt = render_reader(ReaderShell::from_source(source, "x.md"), (1280.0, 800.0));
        settle(&mut rt, 4);
        letter(&mut rt, "/");
        type_text(&mut rt, "word");
        let total = rt.state.reader.search.as_ref().unwrap().matches.len();
        assert_eq!(total, 9);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..total {
            assert_match_in_view(&rt);
            let at = rect(&rt, search::ACTIVE_KEY);
            seen.insert((at[1] as i32, at[0] as i32));
            enter(&mut rt, false);
        }
        assert_eq!(seen.len(), total, "each match is painted in its own place");
    }

    #[test]
    fn ui_m6b_highlights_are_only_given_up_on_purpose() {
        let other = TempPaper::new("confirm", "# Another paper\n\nIts only paragraph.\n");
        let (_paper, mut rt) = used_paper("marked");
        // Skim's toggle has keyboard focus: Enter must still answer the question.
        rt.click("reader:topbar:skim");
        mark(&mut rt, "It is to place information where it");
        rt.click("reader:topbar:skim");
        letter(&mut rt, "/");
        let before = (rt.state.reader.scroll_y, block_rects(&rt));
        let ask = |rt: &mut Runtime<ReaderState>| {
            rt.drop_files(vec![other.0.clone()], Some((400.0, 400.0)));
            settle(rt, 3);
            let name = other.0.file_name().unwrap().to_string_lossy().into_owned();
            let label = topbar_label(rt, "reader:file:confirm").expect("asks first");
            assert!(label.starts_with("Discard 1 highlight and open jenson-"), "{label}");
            assert!(label.ends_with(".md?") && name.ends_with(".md"));
            assert!(!has(rt, "reader:search:"), "one slip at a time");
        };
        for by_key in [true, false] {
            ask(&mut rt);
            if by_key { key(&mut rt, Key::Escape) } else { rt.click("reader:file:cancel") }
            settle(&mut rt, 3);
            assert!(!has(&rt, "reader:file:"));
            assert_eq!(rt.state.reader.generation, 0);
            assert_eq!(highlighted(&rt), ["It is to place information where it"]);
            assert_eq!(rt.state.reader.scroll_y, before.0);
            assert_same_block_rects(&before.1, &block_rects(&rt));
        }
        ask(&mut rt);
        key(&mut rt, Key::Enter);
        settle(&mut rt, 3);
        assert_fresh(&rt, 1);
        assert_eq!(rt.state.reader.title, "Another paper");

        let (_paper, mut rt) = used_paper("marked2");
        mark(&mut rt, "It is to place information where it");
        ask(&mut rt);
        rt.click("reader:file:open");
        settle(&mut rt, 4);
        assert_fresh(&rt, 1);

        // Where there is a margin lane, the question stays in it, whatever the file is called.
        for width in [1120.0, 1280.0, 1600.0] {
            for name in ["b", "a-rather-long-file-name-that-will-not-fit"] {
                let paper = TempPaper::new(&format!("wide{width}"), SAMPLE_PAPER);
                let other = TempPaper::new(&format!("{name}-{width}"), "# Other\n");
                let mut rt = paper.open(width);
                mark(&mut rt, "It is to place information where it");
                rt.drop_files(vec![other.0.clone()], Some((300.0, 400.0)));
                settle(&mut rt, 3);
                let slip = rect(&rt, "reader:file:confirm");
                assert!(slip[0] >= gloss::margin_lane_x(width, COLUMN_W) - 0.5, "{width}: {slip:?}");
                for key in ["reader:file:open", "reader:file:cancel"] {
                    let at = rect(&rt, key);
                    assert!(at[0] >= slip[0] && at[0] + at[2] <= slip[0] + slip[2], "{at:?} in {slip:?}");
                    assert!(at[1] >= slip[1] && at[1] + at[3] <= slip[1] + slip[3], "{at:?} in {slip:?}");
                }
                assert!(!rt.elements().iter().any(|e| e.text_cut));
            }
        }

        // Narrow windows keep the whole question on screen, and a file that has gone costs nothing.
        for width in [760.0, 520.0] {
            let paper = TempPaper::new(&format!("narrow{width}"), SAMPLE_PAPER);
            let gone = TempPaper::new(&format!("a-rather-long-file-name-that-will-not-fit-{width}"), "# Gone\n");
            let mut rt = paper.open(width);
            mark(&mut rt, "It is to place information where it");
            rt.drop_files(vec![gone.0.clone()], Some((300.0, 400.0)));
            settle(&mut rt, 3);
            let slip = rect(&rt, "reader:file:confirm");
            assert!(slip[0] >= 0.0 && slip[0] + slip[2] <= width - SCROLLBAR_W, "{slip:?}");
            let last = rect(&rt, "reader:file:cancel");
            assert!(last[0] + last[2] <= slip[0] + slip[2], "{last:?} in {slip:?}");
            assert!(!rt.elements().iter().any(|e| e.text_cut));
            std::fs::remove_file(&gone.0).unwrap();
            key(&mut rt, Key::Enter);
            settle(&mut rt, 3);
            assert_eq!(highlighted(&rt).len(), 1);
            assert!(status(&rt).unwrap().starts_with("Couldn't find"), "{:?}", status(&rt));
        }
    }

    #[test]
    fn ui_m6b_relative_links_open_at_their_anchor() {
        let filler = "A paragraph that only takes up room on the page.\n\n".repeat(30);
        let far = TempPaper::new("far", &format!("# Far\n\n{filler}## The Place\n\n{filler}"));
        let far_name = far.0.file_name().unwrap().to_string_lossy().into_owned();
        let empty = TempPaper::new("empty", "\n");
        let empty_name = empty.0.file_name().unwrap().to_string_lossy().into_owned();
        let near = TempPaper::new("near", "");
        let near_name = near.0.file_name().unwrap().to_string_lossy().into_owned();
        near.write(&format!(
            "# Near\n\n[a]({far_name}#the-place) [b]({far_name}#nowhere) [c](missing.md#x) [d](picture.png) [e]({empty_name}) [f](//server/x.md) [g](./{near_name}#near)\n"
        ));
        let mut rt = near.open(1280.0);
        let marked = |rt: &mut Runtime<ReaderState>| {
            rt.update(|st, tx| {
                let texts: Vec<String> = st.reader.blocks.iter().map(|b| b.text.clone()).collect();
                let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                st.reader.highlights.add(&texts, &[(0, 0..4)]);
                st.reader.after_highlights_changed(tx);
            });
            settle(rt, 3);
        };
        marked(&mut rt);
        for (n, note) in [
            (2, "Couldn't find missing.md"),
            (3, "picture.png isn't a Markdown file"),
            (4, "is empty"),
            (5, "This kind of link isn't opened"),
        ] {
            rt.click(&format!("reader:link:1:{n}"));
            settle(&mut rt, 3);
            assert!(status(&rt).is_some_and(|s| s.ends_with(note)), "{note}: {:?}", status(&rt));
            assert!(!has(&rt, "reader:file:"), "no question about a file that cannot open");
            assert_eq!((rt.state.reader.generation, highlighted(&rt).len()), (0, 1));
        }
        rt.click("reader:link:1:6");
        settle(&mut rt, 60);
        assert!(!has(&rt, "reader:file:"), "a link to this very file is just an anchor");

        let mut rt = near.open(1280.0);
        rt.click("reader:link:1:0");
        settle(&mut rt, 6);
        assert_eq!(rt.state.reader.title, "Far");
        let place = rt.state.reader.blocks.iter().position(|b| b.text == "The Place").unwrap();
        let at = rect(&rt, &format!("reader:block:{place}"))[1];
        assert!((at - TOPBAR_H - BASELINE).abs() < 1.5, "opened at the anchor: {at}");
        assert_pipeline_matches_page(&rt);

        let mut rt = near.open(1280.0);
        rt.click("reader:link:1:1");
        settle(&mut rt, 6);
        assert_eq!(rt.state.reader.title, "Far");
        assert_eq!(rt.state.reader.scroll_y, 0.0);
        assert_eq!(status(&rt).as_deref(), Some("No section “nowhere”"));
    }

    #[test]
    fn ui_m6b_other_files_are_turned_away_and_the_error_page_leads_on() {
        let mut rt = render_reader(ReaderShell::bundled(), (1280.0, 800.0));
        settle(&mut rt, 4);
        rt.drop_files(vec![PathBuf::from("photo.png")], Some((400.0, 400.0)));
        settle(&mut rt, 3);
        assert_eq!(status(&rt).as_deref(), Some("photo.png isn't a Markdown file"));
        assert_eq!(rt.state.reader.generation, 0);

        let good = TempPaper::new("good", "# Good\n\nText.\n");
        for by_drop in [true, false] {
            let mut rt = render_reader(ReaderShell::from_path(Path::new("no-such.md")), (1280.0, 800.0));
            settle(&mut rt, 2);
            assert!(has(&rt, "reader:error"));
            letter(&mut rt, "/");
            assert!(rt.state.reader.search.is_none(), "nothing to search");
            chord(&mut rt, 'o');
            rt.resolve_file_dialog(Some(PathBuf::from("also-missing.md"))).unwrap();
            settle(&mut rt, 2);
            assert!(rt.state.reader.error.as_ref().unwrap().path.contains("also-missing.md"));
            if by_drop {
                rt.drop_files(vec![good.0.clone()], Some((400.0, 400.0)));
            } else {
                chord(&mut rt, 'o');
                rt.resolve_file_dialog(Some(good.0.clone())).unwrap();
            }
            settle(&mut rt, 4);
            assert!(!has(&rt, "reader:error"));
            assert_fresh(&rt, 1);
        }
    }
}
