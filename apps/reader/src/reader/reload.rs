//! `R`: re-reads the open file and carries the reader's place, wear, folds, and highlights over.
//!
//! The new shell is built completely before it replaces the page, so a file that cannot be read
//! never costs the reader what is on screen. Folds and scroll need the new block heights, so they
//! are restored in a second step once Rune has laid the new text out.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::time::Duration;

use reader_pipeline::BlockId;
use rune::{Tx, WakeKey};
use span_anchor::{AnchorResolution, create_anchor, resolve_anchor};

use super::focus::FocusState;
use super::highlight::{MatchCounts, anchor_config};
use super::ReaderShell;

pub const STATUS_SECS: f64 = 6.0;
const STATUS_WAKE: WakeKey = WakeKey::new(0x4D35);
pub const RELOAD_FAILED: &str = "Couldn't reload";

/// Short-lived top-bar message. The first poll that sees it starts its clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub text: String,
    until: Option<f64>,
}

/// What to restore once the reloaded document has been measured.
#[derive(Clone, Debug, Default)]
pub struct PendingReload {
    folds: Vec<(usize, usize)>,
    focus: bool,
    /// The block that was first on screen, and how far below the viewport top it sat.
    place: Option<(usize, f32)>,
}

pub fn status_text(counts: MatchCounts) -> String {
    let mut text = "Reloaded".to_string();
    if counts.approximate > 0 {
        text.push_str(&format!(" · {} approximate", counts.approximate));
    }
    if counts.missing > 0 {
        text.push_str(&format!(" · {} not found", counts.missing));
    }
    text
}

/// For each new item, the old index holding the same value, pairing repeats in order.
pub fn match_in_order<K: Hash + Eq>(
    old: impl IntoIterator<Item = K>,
    new: impl IntoIterator<Item = K>,
) -> Vec<Option<usize>> {
    let mut places: HashMap<K, VecDeque<usize>> = HashMap::new();
    for (idx, key) in old.into_iter().enumerate() {
        places.entry(key).or_default().push_back(idx);
    }
    new.into_iter()
        .map(|key| places.get_mut(&key).and_then(VecDeque::pop_front))
        .collect()
}

impl ReaderShell {
    pub fn set_status(&mut self, text: String, tx: &mut Tx) {
        self.status = Some(Status { text, until: None });
        tx.wake_after(Duration::ZERO);
    }

    /// Starts or ends the status message's time. Returns true when it should disappear.
    pub fn poll_status(&mut self, t_sec: f64, tx: &mut Tx) -> bool {
        let Some(status) = &mut self.status else {
            return false;
        };
        let until = *status.until.get_or_insert(t_sec + STATUS_SECS);
        if t_sec >= until {
            self.status = None;
            return true;
        }
        tx.wake_after_key(STATUS_WAKE, Duration::from_secs_f64(until - t_sec));
        false
    }

    /// `R`. Returns false when there is no file behind the page.
    pub fn reload(&mut self, tx: &mut Tx) -> bool {
        let Some(path) = self.source_path.clone() else {
            return false;
        };
        if self.error.is_some() {
            return false;
        }
        let next = match std::fs::read_to_string(&path) {
            Ok(source) if source == self.source_text => {
                self.set_status(status_text(self.highlights.counts()), tx);
                return true;
            }
            Ok(source) => Self::from_source(&source, &path.display().to_string()),
            Err(_) => {
                self.set_status(RELOAD_FAILED.to_string(), tx);
                return true;
            }
        };
        if next.error.is_some() {
            self.set_status(RELOAD_FAILED.to_string(), tx);
            return true;
        }
        self.clear_selection(tx);
        self.adopt(next, tx);
        true
    }

    /// Replaces the document with `next`, keeping everything that still applies.
    fn adopt(&mut self, mut next: Self, tx: &mut Tx) {
        let place = self.reading_place(&next);
        let folds = self.matching_sections(&next);
        let whole_texts = |shell: &Self| -> Vec<String> {
            shell.blocks.iter().map(|b| b.text.clone()).collect()
        };
        let same_text = match_in_order(whole_texts(self), whole_texts(&next));

        next.source_path = self.source_path.take();
        next.generation = self.generation.wrapping_add(1);
        next.metrics = self.metrics.clone();
        next.last_metrics = self.last_metrics;
        next.scroll_y = self.scroll_y;
        next.view_width = self.view_width.clone();
        next.gloss_refresh_width = self.gloss_refresh_width;
        next.gloss_last_t_sec = self.gloss_last_t_sec;
        next.perf = std::mem::take(&mut self.perf);
        next.highlights = std::mem::take(&mut self.highlights);
        let mut highlights = std::mem::take(&mut next.highlights);
        highlights.resolve_all(&next.block_texts());
        next.highlights = highlights;
        next.search = self.search.take().map(|search| search.moved_to(&next.blocks));
        next.carry_wear_from(self, &same_text);
        next.pending_reload = Some(PendingReload {
            folds,
            focus: self.focus.is_some(),
            place,
        });
        *self = next;
        self.set_status(status_text(self.highlights.counts()), tx);
        tx.instant();
    }

    /// Where the first block on screen went, judged by its whole text.
    fn reading_place(&self, next: &Self) -> Option<(usize, f32)> {
        if self.gloss_blocks.len() != self.blocks.len() || self.scroll_y <= 0.0 {
            return None;
        }
        let idx = self.first_on_screen(|idx| !self.blocks[idx].anchor_text().trim().is_empty()).ok()?;
        let layout = self
            .pipeline
            .layout(&self.gloss_blocks, &self.current_pipeline_config());
        let on_screen = self.block_screen_top(&layout, idx) - self.scroll_y;
        let len = self.blocks[idx].text.len();
        let anchor = create_anchor(
            &self.block_texts(),
            BlockId(idx as u32),
            0,
            len,
            &anchor_config(),
        )?;
        match resolve_anchor(&next.block_texts(), &anchor, &anchor_config()) {
            AnchorResolution::Resolved { span, .. } => Some((span.block.0 as usize, on_screen)),
            AnchorResolution::Orphaned => None,
        }
    }

    /// The reader's own folds, as ranges in `next`. Sections match by heading level and text.
    fn matching_sections(&self, next: &Self) -> Vec<(usize, usize)> {
        let folds = match &self.focus {
            Some(focus) => focus.saved.clone(),
            None => self.collapsed_ranges(),
        };
        let headings = |shell: &Self| -> Vec<(u8, String)> {
            shell
                .sections
                .iter()
                .map(|s| (s.level, shell.blocks[s.heading_index].text.clone()))
                .collect()
        };
        match_in_order(headings(self), headings(next))
            .into_iter()
            .zip(&next.sections)
            .filter_map(|(old, section)| {
                let start = self.sections[old?].heading_index;
                folds
                    .iter()
                    .any(|fold| fold.0 == start)
                    .then(|| (section.heading_index, section.fold_end_inclusive()))
            })
            .collect()
    }

    /// Second step, once every new block has been measured.
    pub fn finish_reload(&mut self, pending: PendingReload, tx: &mut Tx) {
        if pending.focus && self.highlights.has_live() {
            self.focus = Some(FocusState {
                saved: pending.folds,
            });
            self.fold_all_except(self.focus_targets());
        } else if !pending.folds.is_empty() {
            self.replace_folds(&pending.folds);
        }
        match pending.place {
            Some((idx, on_screen)) => self.scroll_to_block(idx, on_screen, tx),
            None => self.scroll_within_content(self.scroll_y, tx),
        }
        self.sync_pipeline_live_values();
        self.note_fold_structure();
        tx.instant();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_items_pair_up_in_order() {
        assert_eq!(match_in_order("abca".chars(), "xaaba".chars()), [None, Some(0), Some(3), Some(1), None]);
    }

    #[test]
    fn status_counts_only_what_needs_saying() {
        let text = |approximate, missing| status_text(MatchCounts { approximate, missing });
        assert_eq!(text(0, 0), "Reloaded");
        assert_eq!(text(1, 0), "Reloaded · 1 approximate");
        assert_eq!(text(2, 3), "Reloaded · 2 approximate · 3 not found");
    }
}
