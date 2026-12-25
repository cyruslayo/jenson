//! Opening another file: the system's file dialog, a file dropped on the window, or a relative
//! link. All three meet in `request_open`.
//!
//! The new page is built before the old one goes, so a file that cannot be read costs nothing.
//! Unlike `R`, nothing of the old document is carried over; highlights would be lost, so the
//! reader is asked first.

use std::path::{Component, Path, PathBuf};

use rune::{Color, Cursor, El, FileDialogOptions, Tx, col, row, text};

use super::gloss::{MARGIN_CARD_W, is_margin_mode};
use super::links::{Jump, Landing, elided, percent_decoded, printable};
use super::search::{SLIP_GAP, SLIP_H};
use super::{
    LoadError, LoadErrorKind, ReaderShell, ReaderState, SCROLLBAR_W, TOPBAR_H, accent_ink, card_bg,
    hint_width, ink, peek_bg, secondary_ink, slip_shadow, toolbar_border, top_hint_font,
};

pub const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "txt"];
const NAME_MAX_W: f32 = 160.0;
const CONFIRM_PAD_X: f32 = 12.0;
const CONFIRM_GAP: f32 = 6.0;
const BUTTON_PAD_X: f32 = 6.0;
const CONFIRM_TWO_LINE_H: f32 = 58.0;

/// A file waiting for the reader to let go of the highlights on this page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingOpen {
    path: PathBuf,
    anchor: Option<String>,
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| MARKDOWN_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn short_name(path: &Path, width: f32) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    elided(&printable(&name), width)
}

/// The file a relative link names, and its anchor. `None` for a path that starts at a drive, a
/// server, or the root: a document must not be able to reach out of its own neighborhood like that.
fn relative_target(dest: &str) -> Option<(PathBuf, Option<String>)> {
    let (file, anchor) = match dest.split_once('#') {
        Some((file, anchor)) => (file, Some(anchor.to_string()).filter(|a| !a.is_empty())),
        None => (dest, None),
    };
    let file = percent_decoded(file.split('?').next().unwrap_or(file));
    let path = PathBuf::from(&file);
    let relative = !file.is_empty()
        && !file.starts_with(['/', '\\'])
        && path.components().all(|c| !matches!(c, Component::Prefix(_) | Component::RootDir));
    relative.then_some((path, anchor))
}

impl ReaderShell {
    /// `Ctrl+O`.
    pub fn show_open_dialog(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Open".into(),
            directory: self.source_path.as_deref().and_then(Path::parent).map(Path::to_path_buf),
            ..Default::default()
        }
        .filter("Markdown", MARKDOWN_EXTENSIONS);
        tx.open_file(options, |st: &mut ReaderState, answer, tx| match answer {
            Ok(Some(path)) => st.reader.request_open(&path, None, tx),
            Ok(None) => {}
            Err(_) => st.reader.say("Couldn't show the file dialog".to_string(), tx),
        });
    }

    fn say(&mut self, note: String, tx: &mut Tx) {
        self.set_status(note, tx);
        tx.instant();
    }

    /// Opens `path` in place of this document, asking first when highlights would be lost.
    pub fn request_open(&mut self, path: &Path, anchor: Option<String>, tx: &mut Tx) {
        let Some(next) = self.load_other(path, tx) else {
            return;
        };
        if self.highlights.items.is_empty() {
            self.pending_open = None;
            self.replace_document(next, anchor, tx);
            return;
        }
        self.close_search(tx);
        self.clear_selection(tx);
        self.pending_open = Some(PendingOpen {
            path: next.source_path.unwrap_or_else(|| path.to_path_buf()),
            anchor,
        });
        // Enter and Esc now belong to the question, not to a control clicked earlier.
        tx.blur();
        tx.instant();
    }

    /// `Open` in the confirmation slip. Reads the file again: it may have changed since.
    pub fn confirm_open(&mut self, tx: &mut Tx) {
        let Some(pending) = self.pending_open.take() else {
            return;
        };
        if let Some(next) = self.load_other(&pending.path, tx) {
            self.replace_document(next, pending.anchor, tx);
        }
    }

    /// Returns false when nothing was being asked.
    pub fn cancel_open(&mut self, tx: &mut Tx) -> bool {
        let asked = self.pending_open.take().is_some();
        if asked {
            tx.instant();
        }
        asked
    }

    /// Reads another document, or says why it cannot be shown and leaves this one alone.
    fn load_other(&mut self, path: &Path, tx: &mut Tx) -> Option<Self> {
        let next = if is_markdown(path) {
            Self::from_path(path)
        } else {
            Self::with_error(LoadError {
                kind: LoadErrorKind::Unreadable,
                path: path.display().to_string(),
                detail: "it isn't a Markdown file".to_string(),
            })
        };
        let Some(error) = &next.error else {
            return Some(next);
        };
        if self.error.is_some() {
            // No page to protect, and the error page has room to explain.
            self.error = next.error;
            tx.instant();
            return None;
        }
        let name = short_name(path, NAME_MAX_W);
        let note = match error.kind {
            _ if !is_markdown(path) => format!("{name} isn't a Markdown file"),
            LoadErrorKind::NotFound => format!("Couldn't find {name}"),
            LoadErrorKind::Unreadable => format!("Couldn't read {name}"),
            LoadErrorKind::Empty => format!("{name} is empty"),
        };
        self.say(note, tx);
        None
    }

    /// Puts `next` on screen from its top. Only what belongs to the window stays.
    fn replace_document(&mut self, mut next: Self, anchor: Option<String>, tx: &mut Tx) {
        self.clear_selection(tx);
        let mut metrics = self.metrics.get();
        metrics.offset_y = 0.0;
        self.metrics.set(metrics);
        next.metrics = self.metrics.clone();
        next.last_metrics = metrics;
        next.generation = self.generation.wrapping_add(1);
        next.view_width = self.view_width.clone();
        next.gloss_last_t_sec = self.gloss_last_t_sec;
        next.perf = std::mem::take(&mut self.perf);
        next.pending_anchor = anchor;
        *self = next;
        tx.scroll_to_instant("reader:viewport", 0.0, 0.0);
        tx.instant();
    }

    /// Goes to the anchor the file was opened at, once its blocks have been measured.
    pub fn finish_open(&mut self, tx: &mut Tx) {
        let Some(anchor) = self.pending_anchor.take() else {
            return;
        };
        match self.anchor_target(&anchor) {
            Some(target) => self.start_jump(Jump::new(target, Landing::HeadingAtOnce), tx),
            None if anchor == "top" => {}
            None => self.say_no_section(&anchor, tx),
        }
    }

    pub fn say_no_section(&mut self, anchor: &str, tx: &mut Tx) {
        self.say(format!("No section “{}”", elided(&printable(anchor), 120.0)), tx);
    }

    /// A link to another file. `from` is the block that holds it.
    pub fn follow_file_link(&mut self, dest: &str, from: Option<usize>, tx: &mut Tx) {
        let Some((file, anchor)) = relative_target(dest) else {
            return self.say("This kind of link isn't opened".to_string(), tx);
        };
        let Some(here) = self.source_path.clone() else {
            // The bundled paper lies in no folder.
            let name = short_name(&file, 120.0);
            return self.say(format!("{name} can't be opened from here yet"), tx);
        };
        let path = here.parent().unwrap_or(Path::new("")).join(file);
        let same = path.canonicalize().is_ok_and(|p| here.canonicalize().is_ok_and(|h| p == h));
        if same {
            // A long way of writing `#anchor`: nothing to discard.
            self.go_to_anchor(anchor.as_deref().unwrap_or("top"), from, tx);
        } else {
            self.request_open(&path, anchor, tx);
        }
    }
}

/// Lets `root` take Markdown files dropped anywhere on the window.
pub fn accept_drops(root: El) -> El {
    root.on_drop_files(|st: &mut ReaderState, files: &[PathBuf], tx: &mut Tx| {
        if let Some(file) = files.first() {
            st.reader.request_open(file, None, tx);
        }
    })
    .accepts_extensions(MARKDOWN_EXTENSIONS)
    .on_drop_rejected(|st: &mut ReaderState, files: &[PathBuf], tx: &mut Tx| {
        if let Some(file) = files.first() {
            st.reader.load_other(file, tx);
        }
    })
}

fn button(key: &'static str, label: &'static str, color: Color, press: fn(&mut ReaderShell, &mut Tx)) -> El {
    row()
        .key(key)
        .w(hint_width(label) + 2.0 * BUTTON_PAD_X)
        .h(22.0)
        .items_center()
        .justify_center()
        .radius(3.0)
        .cursor(Cursor::Pointer)
        .hover_fill(card_bg())
        .role("button")
        .label(label)
        .on_press(move |st: &mut ReaderState, tx: &mut Tx| press(&mut st.reader, tx))
        .child(text(label).font(top_hint_font()).color(color))
}

/// `Discard 2 highlights and open notes.md?  Open · Cancel`, on two lines where there is a margin
/// lane, so that the slip stays off the prose.
pub fn render_confirm(shell: &ReaderShell, pending: &PendingOpen, window_w: f32, right: f32) -> El {
    let right = right.max(SCROLLBAR_W + SLIP_GAP);
    let in_margin = is_margin_mode(window_w);
    let count = shell.highlights.items.len();
    let lead = format!("Discard {count} highlight{} and open ", if count == 1 { "" } else { "s" });
    let buttons_w =
        hint_width("Open") + hint_width("·") + hint_width("Cancel") + 4.0 * BUTTON_PAD_X + 2.0 * CONFIRM_GAP;
    let (room, beside) = if in_margin {
        (MARGIN_CARD_W, 0.0)
    } else {
        (window_w - right - SLIP_GAP, CONFIRM_GAP + buttons_w)
    };
    let fixed = hint_width(&lead) + hint_width("?") + beside + 2.0 * CONFIRM_PAD_X;
    let name = short_name(&pending.path, (room - fixed).clamp(24.0, NAME_MAX_W));
    let question = format!("{lead}{name}?");
    let question_w = hint_width(&question);
    let buttons = row()
        .gap(CONFIRM_GAP)
        .items_center()
        .child(button("reader:file:open", "Open", accent_ink(), |shell, tx| shell.confirm_open(tx)))
        .child(text("·").font(top_hint_font()).color(secondary_ink()))
        .child(button("reader:file:cancel", "Cancel", secondary_ink(), |shell, tx| {
            shell.cancel_open(tx);
        }));
    let slip = if in_margin {
        // The last button's own padding hangs into the slip's, so its label ends with the question.
        col()
            .h(CONFIRM_TWO_LINE_H)
            .justify_center()
            .gap(2.0)
            .child(row().w(question_w).justify_end().child(text(question.clone()).font(top_hint_font()).color(ink())))
            .child(row().w(question_w + BUTTON_PAD_X).justify_end().child(buttons))
    } else {
        row()
            .h(SLIP_H)
            .gap(CONFIRM_GAP)
            .items_center()
            .child(text(question.clone()).font(top_hint_font()).color(ink()).w(question_w))
            .child(buttons)
    };
    slip.key("reader:file:confirm")
        .pin(None, Some(TOPBAR_H + SLIP_GAP), Some(right), None)
        .w(question_w + beside + 2.0 * CONFIRM_PAD_X)
        .px(CONFIRM_PAD_X)
        .fill(peek_bg())
        .border(1.0, toolbar_border())
        .box_shadow(slip_shadow())
        .radius(4.0)
        .role("dialog")
        .label(question)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_links_split_and_stay_relative() {
        let target = |dest| relative_target(dest).map(|(p, a)| (p.to_string_lossy().into_owned(), a));
        assert_eq!(target("b.md"), Some(("b.md".into(), None)));
        assert_eq!(target("../n/a%20b.md?raw=1#Part%20two"), Some(("../n/a b.md".into(), Some("Part%20two".into()))));
        assert_eq!(target("b.md#"), Some(("b.md".into(), None)));
        // A `#` that belongs to the name is written `%23`.
        assert_eq!(target("c%23.md"), Some(("c#.md".into(), None)));
        for dest in ["/etc/notes.md", "\\\\server\\share\\a.md", "//server/a.md", "%5C%5Cserver%5Ca.md", "?x", "#y"] {
            assert_eq!(target(dest), None, "{dest}");
        }
    }

    #[test]
    fn only_markdown_extensions_open() {
        for name in ["a.md", "A.MD", "b.markdown", "c.txt"] {
            assert!(is_markdown(Path::new(name)), "{name}");
        }
        for name in ["a", "a.pdf", "md", "a.md.exe"] {
            assert!(!is_markdown(Path::new(name)), "{name}");
        }
    }
}
