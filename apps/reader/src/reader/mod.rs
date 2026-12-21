//! UI Milestone 1: the paper-quiet Markdown reader shell.
//!
//! When `apps/reader` launches without `--scene`, this module owns the default surface: a warm
//! paper page, a quiet 40 px top bar (title and reading progress), a 660 px reading column, and a
//! proportional right-edge scrollbar. CI scene labs remain untouched and continue to run through
//! `--scene smoke|fold|gloss|pipeline|saliency`.

pub mod markdown;

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use rune::{
    Color, Cx, El, Family, Key, KeyEvent, ScrollPos, ScrollSpec, Span, SpanBox, Spring, TextCase,
    TextStyle, Tx, WheelEvent, col, el, rich, row, text,
};

use crate::scenes::{ReaderState, SceneId};
use markdown::{Block, BlockKind, parse_markdown};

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
pub const WIDE_MIN_WIDTH: f32 = 1060.0;
pub const WIDE_LEFT_FRACTION: f32 = 0.15;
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
pub fn thumb_color() -> Color {
    Color::srgb(0xC8C3B8)
}
pub fn thumb_hover_color() -> Color {
    Color::srgb(0x9E988B)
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

/// Vertical margins `(top, bottom)` in points for a block, before adjacent-margin collapsing.
pub fn block_margins(kind: &BlockKind) -> (f32, f32) {
    match kind {
        BlockKind::Heading(1) => (42.0, 28.0),
        BlockKind::Heading(2) => (49.0, 14.0),
        BlockKind::Heading(_) => (35.0, 10.0),
        BlockKind::Paragraph => (0.0, 14.0),
        BlockKind::Quote => (28.0, 28.0),
        BlockKind::ListItem { .. } => (0.0, 6.0),
        BlockKind::Code => (0.0, 14.0),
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
        let blocks = parse_markdown(source);
        if blocks.is_empty() {
            return Self::with_error(LoadError {
                kind: LoadErrorKind::Empty,
                path: name.to_string(),
                detail: "no readable Markdown blocks were found".to_string(),
            });
        }
        let title = blocks
            .iter()
            .find_map(|block| (block.heading_level() == Some(1)).then(|| block.label.clone()))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| Self::fallback_title(name));
        let leading_h1 = matches!(blocks.first().map(|b| &b.kind), Some(BlockKind::Heading(1)));
        Self {
            blocks,
            title,
            error: None,
            scroll_y: 0.0,
            last_metrics: ScrollMetrics::default(),
            metrics: Rc::new(Cell::new(ScrollMetrics::default())),
            leading_h1,
            h1_bottom_doc: 0.0,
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
        let display = path.display().to_string();
        match std::fs::read_to_string(path) {
            Ok(source) => Self::from_source(&source, &display),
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

    pub fn sync_metrics(&mut self) -> bool {
        let next = self.metrics.get();
        if next != self.last_metrics {
            self.last_metrics = next;
            self.scroll_y = clamp_scroll(next.offset_y, next.max_y);
            true
        } else {
            false
        }
    }

    fn apply_scroll(&mut self, target: f32, tx: &mut Tx) {
        let max = self.metrics.get().max_y.max(0.0);
        let next = clamp_scroll(target, max);
        self.scroll_y = next;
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

pub fn poll(s: &mut ReaderState) -> bool {
    s.reader.sync_metrics()
}

pub fn on_key(s: &mut ReaderState, ev: &KeyEvent, tx: &mut Tx) -> bool {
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

fn inline_element(block: &Block, font: TextStyle, color: Color) -> El {
    let el = if block.spans.is_empty() {
        text(block.text.as_str())
    } else {
        rich(block.text.as_str(), block.spans.clone())
    };
    el.font(font)
        .color(color)
        .wrap()
        .wrap_anywhere()
        .w_full()
}

fn render_block(idx: usize, block: &Block, margin_top: f32, margin_bottom: f32) -> El {
    let key = format!("reader:block:{idx}");
    let base = col()
        .key(key)
        .w_full()
        .mt(margin_top)
        .mb(margin_bottom);
    match &block.kind {
        BlockKind::Heading(1) => base
            .role("heading")
            .label(block.label.clone())
            .child(inline_element(
                block,
                serif_font(30.0, 600.0, 38.0),
                ink(),
            )),
        BlockKind::Heading(2) => base
            .role("heading")
            .label(block.label.clone())
            .child(inline_element(
                block,
                serif_font(22.0, 500.0, 28.0),
                ink(),
            )),
        BlockKind::Heading(_) => base
            .role("heading")
            .label(block.label.clone())
            .child(inline_element(
                block,
                serif_font(18.0, 400.0, 28.0).italic(),
                ink(),
            )),
        BlockKind::Paragraph => base
            .role("paragraph")
            .label(block.label.clone())
            .child(inline_element(
                block,
                serif_font(18.0, 400.0, 28.0),
                ink(),
            )),
        BlockKind::Quote => base
            .pl(26.5)
            .border_sides([0.0, 0.0, 0.0, 1.5], quote_accent())
            .border_layout()
            .role("blockquote")
            .label(block.label.clone())
            .child(inline_element(
                block,
                serif_font(17.0, 400.0, 28.0).italic(),
                quote_ink(),
            )),
        BlockKind::ListItem { marker, .. } => {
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
                .font(serif_font(18.0, 400.0, 28.0))
                .color(ink())
                .wrap()
                .wrap_anywhere()
                .w_full()
                .text_indent(-LIST_MARKER_INDENT)
                .span_box(0..marker_len, marker_box);
            base.role("listitem")
                .label(block.label.clone())
                .child(text_el)
        }
        BlockKind::Code => base
            .padding(14.0)
            .radius(6.0)
            .fill(code_bg())
            .border(1.0, code_border())
            .role("code")
            .label(block.label.clone())
            .child(
                text(block.text.as_str())
                    .font(TextStyle::new(14.5, 400.0).mono().lh(22.0))
                    .color(ink())
                    .wrap()
                    .wrap_anywhere()
                    .w_full(),
            ),
    }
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

pub fn view(s: &ReaderState, cx: &mut Cx<ReaderState>) -> El {
    let shell = &s.reader;
    if let Some(error) = &shell.error {
        return error_view(error);
    }

    let (win_w, win_h) = cx.window_size();
    let scroll_h = (win_h - TOPBAR_H).max(1.0);
    let geom = column_geometry(win_w);
    let metrics = shell.metrics.get();
    let max_scroll = metrics.max_y.max(0.0);
    let viewport_h = if metrics.viewport_h > 0.0 {
        metrics.viewport_h
    } else {
        scroll_h
    };
    let progress_text = format!("{}%", progress_percent(shell.scroll_y, max_scroll));
    let progress_w = 44.0;
    let header_gap = 12.0;
    let title_w = (geom.column_w - header_gap - progress_w).max(80.0);
    let topbar_left = geom.page_pad;
    let topbar_right = (win_w - (geom.page_pad + geom.column_w)).max(0.0);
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
    if show_header_title {
        title_slot = title_slot.child(
            text(shell.title.as_str())
                .key("reader:header:title")
                .font(header_sans_font(500.0, 16.0).tracking(title_tracking))
                .text_case(TextCase::Uppercase)
                .color(secondary_ink())
                .w(title_w)
                .truncate()
                .label(shell.title.clone()),
        );
    }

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
        .child(title_slot)
        .child(
            row()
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
                ),
        );

    let mut column = col()
        .key("reader:column")
        .w(geom.column_w)
        .pt(0.0)
        .pb(BOTTOM_PADDING)
        .gap(0.0);
    let mut prev_bottom = 0.0_f32;
    for (idx, block) in shell.blocks.iter().enumerate() {
        let (top, mut bottom) = block_margins(&block.kind);
        if matches!(&block.kind, BlockKind::ListItem { .. })
            && !matches!(
                shell.blocks.get(idx + 1).map(|next| &next.kind),
                Some(BlockKind::ListItem { .. })
            )
        {
            bottom = 14.0;
        }
        let effective_top = if idx == 0 {
            top.max(TOP_BREATHING)
        } else {
            (top - prev_bottom).max(0.0)
        };
        let mut block_el = render_block(idx, block, effective_top, bottom);
        if idx == 0 && shell.leading_h1 {
            block_el = block_el.on_layout(|st: &mut ReaderState, rect: [f32; 4]| {
                st.reader.record_h1_layout(rect);
            });
        }
        column = column.child(block_el);
        prev_bottom = bottom;
    }
    let content_row = row().w_full().pl(geom.page_pad).child(column);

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

    el().key("reader:root")
        .w_full()
        .h_full()
        .instant_changes()
        .motion(Spring::NONE)
        .fill(paper())
        .on_wheel(|st: &mut ReaderState, ev: WheelEvent, tx: &mut Tx| {
            on_wheel(&mut st.reader, ev, tx)
        })
        .child(col().w_full().h_full().child(topbar).child(viewport))
        .child(scrollbar)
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
                    e.key.is_none()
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
                e.key.is_none()
                    && e.text.as_deref().is_some_and(|t| t.starts_with("let max_scroll"))
            })
            .expect("code text");
        let style = code_text.text_style.clone().expect("code style");
        assert_eq!(style.family.as_deref(), Some(DEFAULT_MONO_FAMILY));
        assert_eq!(style.size, 14.5);
        assert_eq!(style.line_height, 22.0);
        assert!(!code_text.text_cut);
    }
}
