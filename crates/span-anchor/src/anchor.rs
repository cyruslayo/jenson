use alloc::string::String;
use alloc::vec::Vec;
use core_units::{BlockId, Bps};

use crate::fuzzy::{combine_fuzzy_confidence, fuzzy_max_edits, fuzzy_search};
use crate::normalize::{
    clamp_char_boundary_ceil, clamp_char_boundary_floor, fnv1a64, normalize_with_map,
};
use crate::{AnchorConfig, AnchorResolution, ResolutionTier, ResolvedSpan, SpanAnchor};

#[derive(Copy, Clone, Debug)]
struct Candidate {
    block: u32,
    start: u32,
    end: u32,
    confidence: u16,
    pos_bps: u16,
}

fn block_position_bps(index: usize, block_count: usize) -> Bps {
    if block_count <= 1 {
        return Bps(0);
    }
    let den = (block_count - 1) as u64;
    let num = (index as u64).saturating_mul(10_000u64);
    let q = num / den;
    Bps(if q > 10_000 { 10_000 } else { q as u16 })
}

fn proximity_bps(candidate_pos: u16, anchor_pos: u16) -> u16 {
    let diff = candidate_pos.abs_diff(anchor_pos) as u32;
    let prox = 10_000u32.saturating_sub(diff.min(10_000));
    prox as u16
}

fn scalar_count(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] & 0xC0 != 0x80 {
            count += 1;
        }
        i += 1;
    }
    count
}

fn common_scalar_prefix_count(a: &str, b: &str) -> usize {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;
    let mut count = 0usize;
    while i < ab.len() && j < bb.len() {
        if ab[i] != bb[j] {
            break;
        }
        i += 1;
        j += 1;
        if i == ab.len() || (ab[i] & 0xC0) != 0x80 {
            count += 1;
        }
    }
    count
}

fn common_scalar_suffix_count(a: &str, b: &str) -> usize {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut ia = ab.len();
    let mut ib = bb.len();
    while ia > 0 && ib > 0 && ab[ia - 1] == bb[ib - 1] {
        ia -= 1;
        ib -= 1;
    }
    let mut start = ia;
    while start < ab.len() && (ab[start] & 0xC0) == 0x80 {
        start += 1;
    }
    let mut count = 0usize;
    let mut k = start;
    while k < ab.len() {
        if (ab[k] & 0xC0) != 0x80 {
            count += 1;
        }
        k += 1;
    }
    count
}

fn context_overlap_bps(
    prefix: &str,
    suffix: &str,
    before: &str,
    after: &str,
    prefix_chars: usize,
    suffix_chars: usize,
) -> Bps {
    let total = prefix_chars + suffix_chars;
    if total == 0 {
        return Bps(10_000);
    }
    let matched_prefix = common_scalar_suffix_count(prefix, before).min(prefix_chars);
    let matched_suffix = common_scalar_prefix_count(suffix, after).min(suffix_chars);
    let matched = matched_prefix + matched_suffix;
    let bps = ((matched as u64) * 10_000u64) / (total as u64);
    Bps(if bps > 10_000 { 10_000 } else { bps as u16 })
}

fn context_matches_raw(block: &str, start: usize, end: usize, prefix: &str, suffix: &str) -> bool {
    let bytes = block.as_bytes();
    let pre = prefix.as_bytes();
    let suf = suffix.as_bytes();
    if start < pre.len() || end > bytes.len() || suf.len() > bytes.len() - end {
        return false;
    }
    &bytes[start - pre.len()..start] == pre && &bytes[end..end + suf.len()] == suf
}

fn capture_prefix(s: &str, start: usize, context_chars: usize) -> String {
    if context_chars == 0 || start == 0 {
        return String::new();
    }
    let mut prefix_start = start;
    for (count, (idx, _)) in s[..start].char_indices().rev().enumerate() {
        if count >= context_chars {
            break;
        }
        prefix_start = idx;
    }
    String::from(&s[prefix_start..start])
}

fn capture_suffix(s: &str, end: usize, context_chars: usize) -> String {
    if context_chars == 0 || end >= s.len() {
        return String::new();
    }
    let mut suffix_end = end;
    for (count, (idx, ch)) in s[end..].char_indices().enumerate() {
        if count >= context_chars {
            break;
        }
        suffix_end = end + idx + ch.len_utf8();
    }
    String::from(&s[end..suffix_end])
}

fn push_candidate(candidates: &mut Vec<Candidate>, cand: Candidate) {
    for existing in candidates.iter_mut() {
        if existing.block == cand.block && existing.start == cand.start && existing.end == cand.end
        {
            if cand.confidence > existing.confidence {
                existing.confidence = cand.confidence;
            }
            return;
        }
    }
    candidates.push(cand);
}

fn select_best(candidates: &[Candidate], anchor_pos: Bps) -> Option<(ResolvedSpan, Bps, bool)> {
    if candidates.is_empty() {
        return None;
    }
    let mut max_conf = 0u16;
    for c in candidates {
        if c.confidence > max_conf {
            max_conf = c.confidence;
        }
    }
    let mut best: Option<&Candidate> = None;
    let mut top_count = 0usize;
    for c in candidates {
        if c.confidence != max_conf {
            continue;
        }
        top_count += 1;
        best = match best {
            None => Some(c),
            Some(b) => {
                let ck = (c.pos_bps.abs_diff(anchor_pos.0), c.block, c.start, c.end);
                let bk = (b.pos_bps.abs_diff(anchor_pos.0), b.block, b.start, b.end);
                if ck < bk { Some(c) } else { Some(b) }
            }
        };
    }
    let b = best?;
    let span = ResolvedSpan {
        block: BlockId(b.block),
        byte_start: b.start,
        byte_end: b.end,
    };
    Some((span, Bps(max_conf), top_count > 1))
}

/// Create a resilient anchor from a valid UTF-8 byte range in one block.
pub fn create_anchor(
    doc: &[&str],
    block: BlockId,
    byte_start: usize,
    byte_end: usize,
    cfg: &AnchorConfig,
) -> Option<SpanAnchor> {
    let idx = block.0 as usize;
    let block_text = *doc.get(idx)?;
    if byte_start >= byte_end {
        return None;
    }
    let start = clamp_char_boundary_floor(block_text, byte_start);
    let end = clamp_char_boundary_ceil(block_text, byte_end);
    if start >= end {
        return None;
    }
    let start_u32 = u32::try_from(start).ok()?;
    let end_u32 = u32::try_from(end).ok()?;
    let quote_full = &block_text[start..end];
    let quote_len = clamp_char_boundary_floor(quote_full, cfg.max_quote_bytes);
    if quote_len == 0 {
        return None;
    }
    let quote = String::from(&quote_full[..quote_len]);
    let prefix = capture_prefix(block_text, start, cfg.context_chars);
    let suffix = capture_suffix(block_text, end, cfg.context_chars);
    Some(SpanAnchor {
        hint_block: block,
        hint_byte_range: (start_u32, end_u32),
        block_hash: fnv1a64(block_text.as_bytes()),
        quote,
        prefix,
        suffix,
        doc_position_bps: block_position_bps(idx, doc.len()),
    })
}

/// Resolve an anchor through the ordered 4-tier cascade.
pub fn resolve_anchor(doc: &[&str], anchor: &SpanAnchor, cfg: &AnchorConfig) -> AnchorResolution {
    if anchor.quote.is_empty() {
        return AnchorResolution::Orphaned;
    }
    if let Some(resolved) = resolve_exact_fast_path(doc, anchor, cfg) {
        return resolved;
    }
    resolve_beyond_exact(doc, anchor, cfg)
}

pub(crate) fn resolve_exact_fast_path(
    doc: &[&str],
    anchor: &SpanAnchor,
    cfg: &AnchorConfig,
) -> Option<AnchorResolution> {
    if anchor.quote.is_empty() {
        return None;
    }
    if let Some(block_text) = doc.get(anchor.hint_block.0 as usize) {
        let start = anchor.hint_byte_range.0 as usize;
        let end = anchor.hint_byte_range.1 as usize;
        let len = block_text.len();
        if start <= end
            && end <= len
            && block_text.is_char_boundary(start)
            && block_text.is_char_boundary(end)
            && &block_text[start..end] == anchor.quote.as_str()
        {
            let hash_ok = fnv1a64(block_text.as_bytes()) == anchor.block_hash;
            let context_ok =
                context_matches_raw(block_text, start, end, &anchor.prefix, &anchor.suffix);
            if (hash_ok || context_ok) && Bps(10_000) >= cfg.min_confidence_bps {
                return Some(AnchorResolution::Resolved {
                    span: ResolvedSpan {
                        block: anchor.hint_block,
                        byte_start: anchor.hint_byte_range.0,
                        byte_end: anchor.hint_byte_range.1,
                    },
                    tier: ResolutionTier::ExactFastPath,
                    confidence: Bps(10_000),
                    ambiguous: false,
                });
            }
        }
    }
    None
}

pub(crate) fn resolve_beyond_exact(
    doc: &[&str],
    anchor: &SpanAnchor,
    cfg: &AnchorConfig,
) -> AnchorResolution {
    if anchor.quote.is_empty() {
        return AnchorResolution::Orphaned;
    }

    // Tier 2: ExactRelocated
    let prefix_chars = scalar_count(&anchor.prefix);
    let suffix_chars = scalar_count(&anchor.suffix);

    // Tier 2: ExactRelocated
    let mut tier2: Vec<Candidate> = Vec::new();
    for (bi, &block_text) in doc.iter().enumerate() {
        if anchor.quote.len() > block_text.len() {
            continue;
        }
        let Ok(block_u32) = u32::try_from(bi) else {
            continue;
        };
        let pos = block_position_bps(bi, doc.len());
        let prox = proximity_bps(pos.0, anchor.doc_position_bps.0);
        for (idx, _) in block_text.char_indices() {
            if !block_text[idx..].starts_with(anchor.quote.as_str()) {
                continue;
            }
            let end = idx + anchor.quote.len();
            if end > block_text.len() || !block_text.is_char_boundary(end) {
                continue;
            }
            let (Ok(start_u32), Ok(end_u32)) = (u32::try_from(idx), u32::try_from(end)) else {
                continue;
            };
            let ctx = context_overlap_bps(
                &anchor.prefix,
                &anchor.suffix,
                &block_text[..idx],
                &block_text[end..],
                prefix_chars,
                suffix_chars,
            );
            let conf = 9_000u32 + (ctx.0 as u32 * 8u32 + prox as u32 * 2u32) / 100u32;
            let conf = if conf > 9_999 { 9_999 } else { conf };
            push_candidate(
                &mut tier2,
                Candidate {
                    block: block_u32,
                    start: start_u32,
                    end: end_u32,
                    confidence: conf as u16,
                    pos_bps: pos.0,
                },
            );
        }
    }
    if let Some((span, confidence, ambiguous)) = select_best(&tier2, anchor.doc_position_bps)
        && confidence.0 >= cfg.min_confidence_bps.0
    {
        return AnchorResolution::Resolved {
            span,
            tier: ResolutionTier::ExactRelocated,
            confidence,
            ambiguous,
        };
    }

    let (norm_quote, _) = normalize_with_map(anchor.quote.as_str());
    if norm_quote.is_empty() {
        return AnchorResolution::Orphaned;
    }
    let (norm_prefix, _) = normalize_with_map(anchor.prefix.as_str());
    let (norm_suffix, _) = normalize_with_map(anchor.suffix.as_str());

    let mut normalized_blocks: Vec<(String, Vec<u32>)> = Vec::with_capacity(doc.len());
    for &block_text in doc {
        normalized_blocks.push(normalize_with_map(block_text));
    }

    // Tier 3: NormalizedMatch
    let mut tier3: Vec<Candidate> = Vec::new();
    for (bi, (norm_block, map)) in normalized_blocks.iter().enumerate() {
        if norm_quote.len() > norm_block.len() {
            continue;
        }
        let Ok(block_u32) = u32::try_from(bi) else {
            continue;
        };
        let pos = block_position_bps(bi, doc.len());
        let prox = proximity_bps(pos.0, anchor.doc_position_bps.0);
        for (norm_start, _) in norm_block.char_indices() {
            if !norm_block[norm_start..].starts_with(norm_quote.as_str()) {
                continue;
            }
            let norm_end = norm_start + norm_quote.len();
            if norm_end > norm_block.len() || !norm_block.is_char_boundary(norm_end) {
                continue;
            }
            let (Some(&raw_start), Some(&raw_end)) = (map.get(norm_start), map.get(norm_end))
            else {
                continue;
            };
            if raw_start >= raw_end {
                continue;
            }
            let block_text = doc[bi];
            let rs = raw_start as usize;
            let re = raw_end as usize;
            if re > block_text.len()
                || !block_text.is_char_boundary(rs)
                || !block_text.is_char_boundary(re)
            {
                continue;
            }
            let ctx = context_overlap_bps(
                &norm_prefix,
                &norm_suffix,
                &norm_block[..norm_start],
                &norm_block[norm_end..],
                prefix_chars,
                suffix_chars,
            );
            let conf = 7_500u32 + (ctx.0 as u32 * 12u32 + prox as u32 * 3u32) / 100u32;
            let conf = if conf > 8_999 { 8_999 } else { conf };
            push_candidate(
                &mut tier3,
                Candidate {
                    block: block_u32,
                    start: raw_start,
                    end: raw_end,
                    confidence: conf as u16,
                    pos_bps: pos.0,
                },
            );
        }
    }
    if let Some((span, confidence, ambiguous)) = select_best(&tier3, anchor.doc_position_bps)
        && confidence.0 >= cfg.min_confidence_bps.0
    {
        return AnchorResolution::Resolved {
            span,
            tier: ResolutionTier::NormalizedMatch,
            confidence,
            ambiguous,
        };
    }

    // Tier 4: FuzzyContextMatch
    let quote_chars = norm_quote.chars().count();
    if quote_chars == 0 {
        return AnchorResolution::Orphaned;
    }
    let max_edits = fuzzy_max_edits(quote_chars, cfg.max_fuzzy_edit_ratio_bps.0);
    if max_edits == 0 {
        return AnchorResolution::Orphaned;
    }
    let mut tier4: Vec<Candidate> = Vec::new();
    for (bi, (norm_block, map)) in normalized_blocks.iter().enumerate() {
        let Ok(block_u32) = u32::try_from(bi) else {
            continue;
        };
        let block_text = doc[bi];
        let pos = block_position_bps(bi, doc.len());
        let matches = fuzzy_search(&norm_quote, norm_block, max_edits);
        for m in matches {
            let (Some(&raw_start), Some(&raw_end)) =
                (map.get(m.norm_start_byte), map.get(m.norm_end_byte))
            else {
                continue;
            };
            if raw_start >= raw_end {
                continue;
            }
            let rs = raw_start as usize;
            let re = raw_end as usize;
            if re > block_text.len()
                || !block_text.is_char_boundary(rs)
                || !block_text.is_char_boundary(re)
            {
                continue;
            }
            let ctx = context_overlap_bps(
                &norm_prefix,
                &norm_suffix,
                &norm_block[..m.norm_start_byte],
                &norm_block[m.norm_end_byte..],
                prefix_chars,
                suffix_chars,
            );
            let Some(confidence) = combine_fuzzy_confidence(
                m.edit_dist,
                quote_chars as u32,
                ctx,
                cfg.max_fuzzy_edit_ratio_bps,
                cfg.min_confidence_bps,
            ) else {
                continue;
            };
            push_candidate(
                &mut tier4,
                Candidate {
                    block: block_u32,
                    start: raw_start,
                    end: raw_end,
                    confidence: confidence.0,
                    pos_bps: pos.0,
                },
            );
        }
    }
    if let Some((span, confidence, ambiguous)) = select_best(&tier4, anchor.doc_position_bps) {
        return AnchorResolution::Resolved {
            span,
            tier: ResolutionTier::FuzzyContextMatch,
            confidence,
            ambiguous,
        };
    }

    AnchorResolution::Orphaned
}

/// Resolve a batch of anchors in order.
pub fn resolve_batch(
    doc: &[&str],
    anchors: &[SpanAnchor],
    cfg: &AnchorConfig,
) -> Vec<AnchorResolution> {
    let mut out: Vec<AnchorResolution> = Vec::with_capacity(anchors.len());
    for anchor in anchors {
        out.push(resolve_anchor(doc, anchor, cfg));
    }
    out
}
