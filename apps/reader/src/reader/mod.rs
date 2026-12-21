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
    Color, Cx, El, Key, KeyEvent, ScrollPos, ScrollSpec, Spring, TextStyle, Tx, WheelEvent,
    col, el, rich, row, text,
};

use crate::scenes::{ReaderState, SceneId};
use markdown::{Block, BlockKind, parse_markdown};

/// Bundled default document. Kept at the repository root so it is shared with tooling and docs.
pub const SAMPLE_PAPER: &str = include_str!("../../../../assets/sample_paper.md");

pub const TOPBAR_H: f32 = 40.0;
pub const TOPBAR_PAD_X: f32 = 20.0;
pub const COLUMN_W: f32 = 660.0;
pub const RIGHT_LANE_W: f32 = 300.0;
pub const GUTTER_W: f32 = 32.0;
pub const WIDE_MIN_WIDTH: f32 = 1060.0;
pub const WIDE_LEFT_MIN: f32 = 48.0;
pub const NARROW_PAD_X: f32 = 32.0;
pub const SCROLLBAR_W: f32 = 12.0;
pub const SCROLL_THUMB_W: f32 = 8.0;
pub const SCROLL_STEP_PX: f32 = 48.0;
pub const PAGE_FRACTION: f32 = 0.85;
pub const MIN_THUMB_H: f32 = 28.0;
pub const TOP_PADDING: f32 = 48.0;
pub const BOTTOM_PADDING: f32 = 96.0;

pub fn paper() -> Color {
    Color::srgb(0xFAF9F6)
}
pub fn ink() -> Color {
    Color::srgb(0x1C1B18)
}
pub fn secondary_ink() -> Color {
    Color::srgb(0x6B675E)
}
pub fn hairline() -> Color {
    Color::srgb(0xE6E2D8)
}
pub fn code_bg() -> Color {
    Color::srgb(0xF2F0EA)
}
pub fn quote_ink() -> Color {
    Color::srgb(0x4A4740)
}
pub fn quote_accent() -> Color {
    Color::srgb(0xD5CFC2)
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
/// Wide (`>= 1060 px`): a fixed 660 px column, left-of-center with at least 48 px left padding and
/// a reserved 32 px gutter + 300 px right lane (plus the 12 px scrollbar rail). Narrow: the
/// available width minus 32 px on each side, capped at 660 px and centered.
pub fn column_geometry(win_w: f32) -> ColumnGeometry {
    let w = if win_w.is_finite() { win_w.max(0.0) } else { 0.0 };
    if is_wide_width(w) {
        let leftover = w - COLUMN_W - GUTTER_W - RIGHT_LANE_W - SCROLLBAR_W;
        let page_pad = (leftover * 0.5).max(WIDE_LEFT_MIN);
        ColumnGeometry {
            wide: true,
            page_pad,
            column_w: COLUMN_W,
        }
    } else {
        let available = (w - 2.0 * NARROW_PAD_X).max(0.0);
        let column_w = available.min(COLUMN_W);
        let page_pad = ((w - column_w) * 0.5).max(0.0);
        ColumnGeometry {
            wide: false,
            page_pad,
            column_w,
        }
    }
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
        Self {
            blocks,
            title,
            error: None,
            scroll_y: 0.0,
            last_metrics: ScrollMetrics::default(),
            metrics: Rc::new(Cell::new(ScrollMetrics::default())),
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

fn render_block(idx: usize, block: &Block) -> El {
    let key = format!("reader:block:{idx}");
    match block.kind {
        BlockKind::Heading(1) => col()
            .key(key)
            .w_full()
            .mb(24.0)
            .role("heading")
            .label(block.label.clone())
            .child(inline_element(
                block,
                TextStyle::new(28.0, 700.0).lh(35.0),
                ink(),
            )),
        BlockKind::Heading(2) => col()
            .key(key)
            .w_full()
            .mt(32.0)
            .mb(12.0)
            .role("heading")
            .label(block.label.clone())
            .child(inline_element(
                block,
                TextStyle::new(21.0, 600.0).lh(28.35),
                ink(),
            )),
        BlockKind::Heading(_) => col()
            .key(key)
            .w_full()
            .mt(24.0)
            .mb(8.0)
            .role("heading")
            .label(block.label.clone())
            .child(inline_element(
                block,
                TextStyle::new(17.5, 600.0).lh(24.5),
                ink(),
            )),
        BlockKind::Paragraph => col()
            .key(key)
            .w_full()
            .mb(16.0)
            .role("paragraph")
            .label(block.label.clone())
            .child(inline_element(
                block,
                TextStyle::new(17.0, 400.0).lh(28.05),
                ink(),
            )),
        BlockKind::Quote => col()
            .key(key)
            .w_full()
            .mb(16.0)
            .pl(16.0)
            .border_sides([0.0, 0.0, 0.0, 3.0], quote_accent())
            .border_layout()
            .role("blockquote")
            .label(block.label.clone())
            .child(inline_element(
                block,
                TextStyle::new(16.5, 400.0).lh(26.4),
                quote_ink(),
            )),
        BlockKind::ListItem { .. } => col()
            .key(key)
            .w_full()
            .mb(6.0)
            .pl(20.0)
            .role("listitem")
            .label(block.label.clone())
            .child(
                inline_element(block, TextStyle::new(17.0, 400.0).lh(27.2), ink())
                    .hanging_indent(20.0),
            ),
        BlockKind::Code => col()
            .key(key)
            .w_full()
            .mb(16.0)
            .padding(14.0)
            .radius(6.0)
            .fill(code_bg())
            .role("code")
            .label(block.label.clone())
            .child(
                text(block.text.as_str())
                    .font(TextStyle::new(14.5, 400.0).mono().lh(21.75))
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
                        .gap(10.0)
                        .role("alert")
                        .label(message.clone())
                        .child(
                            text(heading)
                                .font(TextStyle::new(20.0, 600.0).lh(28.0))
                                .color(ink())
                                .wrap()
                                .wrap_anywhere()
                                .w_full(),
                        )
                        .child(
                            text(message.as_str())
                                .font(TextStyle::new(15.0, 400.0).lh(24.0))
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
    let title_w = (win_w - 2.0 * TOPBAR_PAD_X - 44.0 - 16.0).max(80.0);

    let topbar = row()
        .key("reader:topbar")
        .w_full()
        .h(TOPBAR_H)
        .px(TOPBAR_PAD_X)
        .gap(16.0)
        .center_y()
        .justify_between()
        .fill(paper())
        .border_sides([0.0, 0.0, 1.0, 0.0], hairline())
        .child(
            text(shell.title.as_str())
                .key("reader:title")
                .font(TextStyle::new(13.0, 600.0).lh(18.0))
                .color(ink())
                .w(title_w)
                .truncate()
                .label(shell.title.clone()),
        )
        .child(
            row()
                .key("reader:progress")
                .w(44.0)
                .justify_end()
                .role("status")
                .label(progress_text.clone())
                .child(
                    text(progress_text.as_str())
                        .font(TextStyle::new(12.0, 500.0).lh(16.0))
                        .color(secondary_ink()),
                ),
        );

    let mut column = col()
        .key("reader:column")
        .w(geom.column_w)
        .pt(TOP_PADDING)
        .pb(BOTTOM_PADDING)
        .gap(0.0);
    for (idx, block) in shell.blocks.iter().enumerate() {
        column = column.child(render_block(idx, block));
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

    fn render_reader(shell: ReaderShell, size: (f32, f32)) -> Runtime<ReaderState> {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(reader_state(shell), scenes::view, size, env);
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
        assert!(wide.page_pad >= 48.0);
        let wide_min = column_geometry(1060.0);
        assert!(wide_min.wide);
        assert!(wide_min.page_pad >= 48.0);

        let narrow = column_geometry(760.0);
        assert!(!narrow.wide);
        assert!(narrow.column_w <= 660.0);
        assert!((narrow.column_w - 660.0).abs() < 0.01);
        assert!((narrow.page_pad - 50.0).abs() < 0.01);
        let narrower = column_geometry(700.0);
        assert_eq!(narrower.column_w, 636.0);
        assert_eq!(narrower.page_pad, 32.0);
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
        let tag = format!("jenson-ui-m1-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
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
        let progress = els.iter().find(|e| e.key.as_deref() == Some("reader:progress")).expect("progress");
        assert_eq!(progress.label.as_deref(), Some("0%"));
        let title = els.iter().find(|e| e.key.as_deref() == Some("reader:title")).expect("title");
        assert!(title.label.as_deref().unwrap_or("").contains("Margin as a Medium"));
        assert!(!els.iter().any(|e| e.text_cut), "default shell must not cut text");
        let block_count = els
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("reader:block:")))
            .count();
        assert!(block_count >= 20, "expected the full sample essay, got {block_count} blocks");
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
}
