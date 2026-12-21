use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core_units::{BlockId, Bps};

use crate::fuzzy::bounded_edit_ratio_bps;
use crate::{
    AnchorConfig, AnchorResolution, ResolutionTier, SpanAnchor, bounded_banded_levenshtein,
    clamp_char_boundary_ceil, clamp_char_boundary_floor, combine_fuzzy_confidence, create_anchor,
    fnv1a64, normalize_with_map, resolve_anchor, resolve_batch,
};

const LETTER_ALPHABET: &[char] = &[
    'a', 'b', 'c', 'z', 'A', 'B', 'Z', 'é', 'α', 'β', 'θ', '∑', '数', '学', '中', '😀', '\u{0301}',
];

const MULTI_ALPHABET: &[char] = &[
    'a', 'Z', ' ', '\t', '\n', '\r', '-', '\u{00AD}', 'é', 'α', 'θ', '∑', '数', '学', '😀', '中',
    '\u{0301}', '‘', '’', '“', '”', '–', '—', '\u{00A0}',
];

const LEV_ALPHABET: &[char] = &['a', 'b', 'c', 'd', 'é', '😀'];

fn char_boundaries(s: &str) -> Vec<usize> {
    let mut v = Vec::new();
    for (i, _) in s.char_indices() {
        v.push(i);
    }
    v.push(s.len());
    v
}

fn text_from_letters(bytes: &[u8], max_chars: usize) -> String {
    let count = if bytes.is_empty() {
        1
    } else {
        bytes.len().min(max_chars).max(1)
    };
    let mut s = String::new();
    for i in 0..count {
        let v = bytes
            .get(i)
            .copied()
            .unwrap_or((i as u8).wrapping_mul(29).wrapping_add(7));
        let idx = ((v as usize) + i * 5) % LETTER_ALPHABET.len();
        s.push(LETTER_ALPHABET[idx]);
    }
    s
}

fn text_from_multi(bytes: &[u8], max_chars: usize) -> String {
    let count = if bytes.is_empty() {
        4
    } else {
        bytes.len().min(max_chars).max(1)
    };
    let mut s = String::new();
    for i in 0..count {
        let v = bytes
            .get(i)
            .copied()
            .unwrap_or((i as u8).wrapping_mul(41).wrapping_add(13));
        let idx = ((v as usize) + i * 11) % MULTI_ALPHABET.len();
        s.push(MULTI_ALPHABET[idx]);
    }
    s
}

fn ascii_range(bytes: &[u8], min_len: usize, max_len: usize, base: u8, span: u8) -> String {
    let len = if bytes.is_empty() {
        min_len
    } else {
        min_len + (bytes[0] as usize) % (max_len - min_len + 1)
    };
    let mut s = String::new();
    for i in 0..len {
        let b = bytes
            .get(i + 1)
            .copied()
            .unwrap_or((i as u8).wrapping_mul(37).wrapping_add(17));
        s.push((base + (b % span)) as char);
    }
    s
}

fn lev_text(bytes: &[u8], max_len: usize) -> String {
    let mut s = String::new();
    for (i, &byte) in bytes.iter().take(max_len).enumerate() {
        let idx = ((byte as usize) + i) % LEV_ALPHABET.len();
        s.push(LEV_ALPHABET[idx]);
    }
    s
}

fn textbook_levenshtein(a: &str, b: &str) -> u32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let n = b.len();
    let mut prev: Vec<u32> = (0..=n as u32).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![(i + 1) as u32; n + 1];
        for j in 1..=n {
            let sub = prev[j - 1] + if *ca == b[j - 1] { 0 } else { 1 };
            let del = prev[j] + 1;
            let ins = cur[j - 1] + 1;
            cur[j] = sub.min(del).min(ins);
        }
        prev = cur;
    }
    prev[n]
}

fn check_resolution_bounds(doc: &[&str], res: AnchorResolution, cfg: &AnchorConfig) {
    if let AnchorResolution::Resolved {
        span,
        tier,
        confidence,
        ..
    } = res
    {
        let bi = span.block.0 as usize;
        assert!(bi < doc.len());
        let s = span.byte_start as usize;
        let e = span.byte_end as usize;
        assert!(s <= e && e <= doc[bi].len());
        assert!(doc[bi].is_char_boundary(s));
        assert!(doc[bi].is_char_boundary(e));
        assert!(confidence.0 >= cfg.min_confidence_bps.0);
        match tier {
            ResolutionTier::ExactFastPath => assert_eq!(confidence.0, 10_000),
            ResolutionTier::ExactRelocated => {
                assert!(confidence.0 >= 9_000 && confidence.0 <= 9_999)
            }
            ResolutionTier::NormalizedMatch => {
                assert!(confidence.0 >= 7_500 && confidence.0 <= 8_999)
            }
            ResolutionTier::FuzzyContextMatch => assert!(confidence.0 <= 7_499),
        }
    }
}

fn unrelated_text(bytes: &[u8]) -> String {
    const OTHER: &[char] = &['α', 'β', 'γ', '数', '😀'];
    let count = 1 + (bytes.len() % 24);
    let mut s = String::new();
    for i in 0..count {
        let v = bytes
            .get(i)
            .copied()
            .unwrap_or((i as u8).wrapping_mul(19).wrapping_add(5));
        let idx = ((v as usize) + i) % OTHER.len();
        s.push(OTHER[idx]);
    }
    s
}

// ---------------------------------------------------------------------------
// Required bolero::check! property tests (SPEC.md section 4)
// ---------------------------------------------------------------------------

#[test]
fn bolero_exact_roundtrip_block_shift_invariance() {
    bolero::check!()
        .with_type::<(Vec<u8>, u8, u8, u8)>()
        .for_each(|(bytes, a, b, pos)| {
            let text = text_from_letters(bytes, 5);
            let bounds = char_boundaries(&text);
            let nb = bounds.len();
            let i = (*a as usize) % (nb - 1);
            let j = i + 1 + ((*b as usize) % (nb - 1 - i));
            let start_b = bounds[i];
            let end_b = bounds[j];
            let quote = &text[start_b..end_b];
            assert!(!quote.is_empty());

            let doc_owned = [String::from("###"), text.clone(), String::from("###")];
            let doc_refs: Vec<&str> = doc_owned.iter().map(|s| s.as_str()).collect();
            let cfg = AnchorConfig::default();
            let anchor = create_anchor(&doc_refs, BlockId(1), start_b, end_b, &cfg)
                .expect("valid non-empty slice must create anchor");
            assert_eq!(anchor.quote.as_str(), quote);

            let new_index = match *pos % 4 {
                0 => 0usize,
                1 => 2usize,
                2 => 3usize,
                _ => 4usize,
            };
            let total = if new_index == 0 { 2 } else { new_index + 1 };
            let mut shifted_owned: Vec<String> = Vec::new();
            for k in 0..total {
                if k == new_index {
                    shifted_owned.push(text.clone());
                } else {
                    shifted_owned.push(String::from("###"));
                }
            }
            let shifted_refs: Vec<&str> = shifted_owned.iter().map(|s| s.as_str()).collect();
            let res = resolve_anchor(&shifted_refs, &anchor, &cfg);
            match res {
                AnchorResolution::Resolved {
                    span,
                    tier,
                    confidence,
                    ambiguous,
                } => {
                    assert_eq!(span.block, BlockId(new_index as u32));
                    assert_eq!(span.byte_start as usize, start_b);
                    assert_eq!(span.byte_end as usize, end_b);
                    assert_eq!(tier, ResolutionTier::ExactRelocated);
                    assert!(confidence.0 >= 9_000 && confidence.0 <= 9_999);
                    assert!(!ambiguous);
                }
                AnchorResolution::Orphaned => panic!("expected relocated resolution"),
            }
        });
}

#[test]
fn bolero_multibyte_utf8_safety() {
    bolero::check!()
        .with_type::<(Vec<u8>, u32, u32)>()
        .for_each(|(bytes, a, b)| {
            let text = text_from_multi(bytes, 24);
            let raw_len = text.len();
            let (norm, map) = normalize_with_map(&text);
            assert_eq!(map.len(), norm.len() + 1);
            assert_eq!(map.last().copied(), Some(raw_len as u32));
            for pair in map.windows(2) {
                assert!(pair[0] <= pair[1]);
            }
            for &off in &map {
                let o = off as usize;
                assert!(o <= raw_len);
                assert!(text.is_char_boundary(o));
            }

            let cfg = AnchorConfig::default();
            let doc = [text.as_str()];
            let start_choice = if *a % 3 == 0 {
                *a as usize
            } else {
                (*a as usize) % (raw_len + 1)
            };
            let end_choice = if *b % 3 == 0 {
                *b as usize
            } else {
                (*b as usize) % (raw_len + 1)
            };
            if let Some(anchor) = create_anchor(&doc, BlockId(0), start_choice, end_choice, &cfg) {
                assert!(!anchor.quote.is_empty());
                assert!(anchor.quote.len() <= cfg.max_quote_bytes);
                let hs = anchor.hint_byte_range.0 as usize;
                let he = anchor.hint_byte_range.1 as usize;
                assert!(hs < he && he <= raw_len);
                assert!(text.is_char_boundary(hs) && text.is_char_boundary(he));
                assert_eq!(anchor.quote.as_str(), &text[hs..he]);
                let res = resolve_anchor(&doc, &anchor, &cfg);
                check_resolution_bounds(&doc, res, &cfg);
            }

            let mut q = String::new();
            if let Some(c) = text.chars().next() {
                q.push(c);
            } else {
                q.push('x');
            }
            let synthetic = SpanAnchor {
                hint_block: BlockId(777),
                hint_byte_range: (0, u32::MAX),
                block_hash: 0,
                quote: q,
                prefix: String::new(),
                suffix: String::new(),
                doc_position_bps: Bps(5_000),
            };
            let res2 = resolve_anchor(&doc, &synthetic, &cfg);
            check_resolution_bounds(&doc, res2, &cfg);
        });
}

#[test]
fn bolero_duplicate_quote_disambiguation() {
    bolero::check!()
        .with_type::<(Vec<u8>, Vec<u8>, Vec<u8>)>()
        .for_each(|(quote_bytes, ctx_a, ctx_b)| {
            let quote = ascii_range(quote_bytes, 2, 8, b'0', 10);
            let match_pre = ascii_range(ctx_a, 3, 10, b'a', 13);
            let match_suf = ascii_range(ctx_b, 3, 10, b'a', 13);
            let other_pre = ascii_range(ctx_a, 3, 10, b'n', 13);
            let other_suf = ascii_range(ctx_b, 3, 10, b'n', 13);

            let mut matching_block = String::new();
            matching_block.push_str(&match_pre);
            matching_block.push(' ');
            matching_block.push_str(&quote);
            matching_block.push(' ');
            matching_block.push_str(&match_suf);

            let mut other_block = String::new();
            other_block.push_str(&other_pre);
            other_block.push(' ');
            other_block.push_str(&quote);
            other_block.push(' ');
            other_block.push_str(&other_suf);

            let cfg = AnchorConfig::default();
            let orig_doc = [matching_block.as_str()];
            let start = match_pre.len() + 1;
            let end = start + quote.len();
            let anchor = create_anchor(&orig_doc, BlockId(0), start, end, &cfg)
                .expect("matching block must create anchor");

            let new_doc = [other_block.as_str(), matching_block.as_str()];
            let res = resolve_anchor(&new_doc, &anchor, &cfg);
            match res {
                AnchorResolution::Resolved {
                    span,
                    tier,
                    confidence,
                    ambiguous,
                } => {
                    assert_eq!(span.block, BlockId(1));
                    assert_eq!(span.byte_start as usize, start);
                    assert_eq!(span.byte_end as usize, end);
                    assert_eq!(tier, ResolutionTier::ExactRelocated);
                    assert!(confidence.0 >= 9_000);
                    assert!(!ambiguous);
                }
                AnchorResolution::Orphaned => panic!("duplicate quote must disambiguate"),
            }
        });
}

#[test]
fn bolero_normalization_resilience() {
    bolero::check!()
        .with_type::<(Vec<u8>, Vec<u8>)>()
        .for_each(|(bytes_a, bytes_b)| {
            let w1 = ascii_range(bytes_a, 4, 8, b'a', 26);
            let w2 = ascii_range(bytes_b, 4, 8, b'a', 26);
            let w1u: String = w1.chars().map(|c| c.to_ascii_uppercase()).collect();
            let w2u: String = w2.chars().map(|c| c.to_ascii_uppercase()).collect();

            let mut canonical = String::new();
            canonical.push_str(&w1);
            canonical.push_str(" it's \"");
            canonical.push_str(&w2);
            canonical.push_str("\" ");
            canonical.push_str(&w1);
            canonical.push('-');
            canonical.push_str(&w2);
            canonical.push(' ');
            canonical.push_str(&w1);
            canonical.push_str(&w2);

            let mut perturbed = String::new();
            perturbed.push_str(&w1u);
            perturbed.push_str("   ");
            perturbed.push_str("it");
            perturbed.push('\u{2019}');
            perturbed.push('s');
            perturbed.push_str("  ");
            perturbed.push('\u{201C}');
            perturbed.push_str(&w2u);
            perturbed.push('\u{201D}');
            perturbed.push_str("\t\n ");
            for (i, ch) in w1.chars().enumerate() {
                if i == 2 {
                    perturbed.push('\u{00AD}');
                }
                perturbed.push(ch);
            }
            perturbed.push('\u{2014}');
            perturbed.push_str(&w2);
            perturbed.push(' ');
            perturbed.push_str(&w1);
            perturbed.push_str("-\r\n");
            perturbed.push_str(&w2);

            let mut orig_block = String::from("pre ");
            orig_block.push_str(&canonical);
            orig_block.push_str(" post");
            let mut perturbed_block = String::from("pre ");
            perturbed_block.push_str(&perturbed);
            perturbed_block.push_str(" post");

            let cfg = AnchorConfig::default();
            let orig_doc = [orig_block.as_str()];
            let start = 4;
            let end = start + canonical.len();
            let anchor = create_anchor(&orig_doc, BlockId(0), start, end, &cfg)
                .expect("canonical quote must create anchor");
            assert_eq!(anchor.quote.as_str(), canonical.as_str());
            assert!(!perturbed_block.contains(canonical.as_str()));

            let perturbed_doc = [perturbed_block.as_str()];
            let res = resolve_anchor(&perturbed_doc, &anchor, &cfg);
            match res {
                AnchorResolution::Resolved {
                    span,
                    tier,
                    confidence,
                    ambiguous,
                } => {
                    assert_eq!(span.block, BlockId(0));
                    assert_eq!(span.byte_start as usize, start);
                    assert_eq!(span.byte_end as usize, start + perturbed.len());
                    assert_eq!(tier, ResolutionTier::NormalizedMatch);
                    assert!(confidence.0 >= 7_500 && confidence.0 <= 8_999);
                    assert!(!ambiguous);
                }
                AnchorResolution::Orphaned => panic!("normalized equivalence must resolve"),
            }
        });
}

#[test]
fn bolero_random_edit_perturbation() {
    bolero::check!()
        .with_type::<(Vec<u8>, u32)>()
        .for_each(|(bytes, seed)| {
            let qlen = 8 + ((*seed as usize) % 17);
            let mut quote = String::new();
            for i in 0..qlen {
                let b = bytes
                    .get(i)
                    .copied()
                    .unwrap_or((*seed as u8).wrapping_add((i as u8).wrapping_mul(13)));
                quote.push((b'a' + (b % 26)) as char);
            }
            let max_edits = qlen / 5;
            let edits = 1 + ((bytes.first().copied().unwrap_or(*seed as u8) as usize) % max_edits);
            let mut mutated = quote.clone();
            for k in 0..edits {
                let b1 = bytes
                    .get(4 + k * 3)
                    .copied()
                    .unwrap_or((*seed as u8).wrapping_add((k as u8).wrapping_mul(17)));
                let b2 = bytes
                    .get(5 + k * 3)
                    .copied()
                    .unwrap_or((*seed as u8).wrapping_add((k as u8).wrapping_mul(29)));
                let b3 = bytes
                    .get(6 + k * 3)
                    .copied()
                    .unwrap_or((*seed as u8).wrapping_add((k as u8).wrapping_mul(43)));
                let len_chars = mutated.len();
                if len_chars == 0 {
                    break;
                }
                let kind = (b1 as usize) % 3;
                let pos = (b2 as usize) % len_chars;
                let letter = (b'a' + (b3 % 26)) as char;
                match kind {
                    0 => {
                        let mut chars: Vec<char> = mutated.chars().collect();
                        let orig = chars[pos];
                        let repl = if letter == orig {
                            if orig == 'z' {
                                'a'
                            } else {
                                ((orig as u8) + 1) as char
                            }
                        } else {
                            letter
                        };
                        chars[pos] = repl;
                        mutated = chars.into_iter().collect();
                    }
                    1 => {
                        if len_chars > 1 {
                            let insert_pos = 1 + ((b2 as usize) % (len_chars - 1));
                            mutated.insert(insert_pos, letter);
                        }
                    }
                    _ => {
                        if len_chars > 1 {
                            let _ = mutated.remove(pos);
                        }
                    }
                }
            }
            if mutated.is_empty() || mutated == quote || mutated.contains(quote.as_str()) {
                return;
            }

            let mut orig_block = String::from("pre ");
            orig_block.push_str(&quote);
            orig_block.push_str(" post");
            let mut mut_block = String::from("pre ");
            mut_block.push_str(&mutated);
            mut_block.push_str(" post");

            let cfg = AnchorConfig::default();
            let orig_doc = [orig_block.as_str()];
            let start = 4;
            let end = start + quote.len();
            let anchor = create_anchor(&orig_doc, BlockId(0), start, end, &cfg)
                .expect("quote must create anchor");
            let mut_doc = [mut_block.as_str()];
            let res = resolve_anchor(&mut_doc, &anchor, &cfg);
            match res {
                AnchorResolution::Resolved {
                    span,
                    tier,
                    confidence,
                    ambiguous,
                } => {
                    assert_eq!(tier, ResolutionTier::FuzzyContextMatch);
                    assert!(confidence.0 >= cfg.min_confidence_bps.0);
                    assert_eq!(span.block, BlockId(0));
                    assert_eq!(span.byte_start as usize, start);
                    assert_eq!(span.byte_end as usize, start + mutated.len());
                    assert!(!ambiguous);
                }
                AnchorResolution::Orphaned => {
                    panic!("edited quote with intact context must resolve fuzzy")
                }
            }
        });
}

#[test]
fn bolero_normalizer_offset_map_invariants() {
    bolero::check!().with_type::<String>().for_each(|text| {
        let raw_text = text.as_str();
        let raw_len = raw_text.len();
        let (norm, map) = normalize_with_map(raw_text);
        assert_eq!(map.len(), norm.len() + 1);
        assert_eq!(map.last().copied(), Some(raw_len as u32));
        for pair in map.windows(2) {
            assert!(pair[0] <= pair[1]);
        }
        for &off in map.iter() {
            let o = off as usize;
            assert!(o <= raw_len);
            assert!(raw_text.is_char_boundary(o));
        }
    });
}

#[test]
fn bolero_differential_levenshtein_oracle() {
    bolero::check!()
        .with_type::<(Vec<u8>, Vec<u8>, u8)>()
        .for_each(|(a_bytes, b_bytes, k_raw)| {
            let a = lev_text(a_bytes, 8);
            let b = lev_text(b_bytes, 8);
            let d = textbook_levenshtein(&a, &b);
            let k = (*k_raw as u32) % 6;
            let got = bounded_banded_levenshtein(&a, &b, k);
            if d <= k {
                assert_eq!(got, Some(d));
            } else {
                assert_eq!(got, None);
            }
            assert_eq!(bounded_banded_levenshtein(&a, &b, d), Some(d));
            if d > 0 {
                assert_eq!(bounded_banded_levenshtein(&a, &b, d - 1), None);
            }
        });
}

#[test]
fn bolero_anti_hijacking_orphan_guarantee() {
    bolero::check!()
        .with_type::<(Vec<u8>, Vec<u8>)>()
        .for_each(|(quote_bytes, other_bytes)| {
            let quote = ascii_range(quote_bytes, 4, 20, b'a', 26);
            let pre = ascii_range(other_bytes, 2, 8, b'a', 26);
            let suf = ascii_range(other_bytes, 2, 8, b'a', 26);
            let mut orig_block = String::new();
            orig_block.push_str(&pre);
            orig_block.push(' ');
            orig_block.push_str(&quote);
            orig_block.push(' ');
            orig_block.push_str(&suf);

            let cfg = AnchorConfig::default();
            let orig_doc = [orig_block.as_str()];
            let start = pre.len() + 1;
            let end = start + quote.len();
            let anchor =
                create_anchor(&orig_doc, BlockId(0), start, end, &cfg).expect("anchor creation");

            let unrelated_a = unrelated_text(other_bytes);
            let unrelated_b = unrelated_text(quote_bytes);
            let unrelated_doc = [unrelated_a.as_str(), unrelated_b.as_str()];
            let res = resolve_anchor(&unrelated_doc, &anchor, &cfg);
            assert_eq!(res, AnchorResolution::Orphaned);
            let batch = resolve_batch(&unrelated_doc, &[anchor], &cfg);
            assert_eq!(batch.len(), 1);
            assert_eq!(batch[0], AnchorResolution::Orphaned);
        });
}

#[test]
fn bolero_bit_for_bit_determinism() {
    bolero::check!()
        .with_type::<(Vec<u8>, u8, u8)>()
        .for_each(|(bytes, a, b)| {
            let text = text_from_letters(bytes, 8);
            let bounds = char_boundaries(&text);
            let nb = bounds.len();
            let i = (*a as usize) % (nb - 1);
            let j = i + 1 + ((*b as usize) % (nb - 1 - i));
            let start = bounds[i];
            let end = bounds[j];

            let doc_owned = [text.clone(), String::from("###"), String::from("###")];
            let doc_refs: Vec<&str> = doc_owned.iter().map(|s| s.as_str()).collect();
            let cfg = AnchorConfig::default();
            let anchor =
                create_anchor(&doc_refs, BlockId(0), start, end, &cfg).expect("anchor creation");
            let r1 = resolve_anchor(&doc_refs, &anchor, &cfg);
            let r2 = resolve_anchor(&doc_refs, &anchor, &cfg);
            let r3 = resolve_anchor(&doc_refs, &anchor, &cfg);
            assert_eq!(r1, r2);
            assert_eq!(r2, r3);
            let batch = resolve_batch(
                &doc_refs,
                &[anchor.clone(), anchor.clone(), anchor.clone()],
                &cfg,
            );
            assert_eq!(batch, vec![r1, r1, r1]);

            let shuffled_owned = [String::from("###"), text.clone(), String::from("###")];
            let shuffled_refs: Vec<&str> = shuffled_owned.iter().map(|s| s.as_str()).collect();
            let s1 = resolve_anchor(&shuffled_refs, &anchor, &cfg);
            let s2 = resolve_anchor(&shuffled_refs, &anchor, &cfg);
            assert_eq!(s1, s2);
            let batch2 = resolve_batch(&shuffled_refs, &[anchor], &cfg);
            assert_eq!(batch2, vec![s1]);
        });
}

#[test]
fn bolero_combiner_matches_u128_oracle() {
    bolero::check!()
        .with_type::<(u32, u16, u16, u16, u16)>()
        .for_each(|(edit_dist, quote_len_raw, ctx_raw, max_raw, floor_raw)| {
            let edit = *edit_dist;
            let qlen = (*quote_len_raw as u32) % 300;
            let ratio_expected = if qlen == 0 {
                10_000u32
            } else {
                let raw = ((edit as u128) * 10_000u128) / (qlen as u128);
                raw.min(10_000) as u32
            };
            assert_eq!(bounded_edit_ratio_bps(edit, qlen), ratio_expected);

            let res =
                combine_fuzzy_confidence(edit, qlen, Bps(*ctx_raw), Bps(*max_raw), Bps(*floor_raw));
            let expected = if qlen == 0 {
                None
            } else {
                let exceeds = ((edit as u128) * 10_000u128) > ((*max_raw as u128) * (qlen as u128));
                if exceeds {
                    None
                } else {
                    let sim = 10_000u32 - ratio_expected;
                    let ctx = (*ctx_raw).min(10_000) as u32;
                    let raw_conf = (sim * 7 + ctx * 3) / 10;
                    let scaled = ((raw_conf * 4) / 5).min(7_499);
                    if scaled >= *floor_raw as u32 {
                        Some(Bps(scaled as u16))
                    } else {
                        None
                    }
                }
            };
            assert_eq!(res, expected);
        });
}

// ---------------------------------------------------------------------------
// Targeted edge unit tests
// ---------------------------------------------------------------------------

#[test]
fn edge_empty_quote_and_out_of_bounds_guards() {
    let cfg = AnchorConfig::default();
    let doc = ["alpha beta", "", "gamma"];
    assert!(create_anchor(&doc, BlockId(0), 5, 5, &cfg).is_none());
    assert!(create_anchor(&doc, BlockId(1), 0, 0, &cfg).is_none());
    assert!(create_anchor(&doc, BlockId(3), 0, 1, &cfg).is_none());
    assert!(create_anchor(&doc, BlockId(0), 10, 4, &cfg).is_none());
    let doc2 = ["aé"];
    assert!(create_anchor(&doc2, BlockId(0), 2, 2, &cfg).is_none());

    let empty_anchor = SpanAnchor {
        hint_block: BlockId(0),
        hint_byte_range: (0, 5),
        block_hash: fnv1a64(b"alpha"),
        quote: String::new(),
        prefix: String::new(),
        suffix: String::new(),
        doc_position_bps: Bps(0),
    };
    assert_eq!(
        resolve_anchor(&doc, &empty_anchor, &cfg),
        AnchorResolution::Orphaned
    );
    let batch = resolve_batch(&doc, &[empty_anchor.clone(), empty_anchor], &cfg);
    assert_eq!(batch.len(), 2);
    assert!(batch.iter().all(|r| *r == AnchorResolution::Orphaned));

    let anchor = create_anchor(&doc, BlockId(0), 6, 10, &cfg).expect("beta anchor");
    let mut oob = anchor.clone();
    oob.hint_block = BlockId(999);
    match resolve_anchor(&doc, &oob, &cfg) {
        AnchorResolution::Resolved { span, tier, .. } => {
            assert_eq!(span.block, BlockId(0));
            assert_eq!((span.byte_start, span.byte_end), (6, 10));
            assert_eq!(tier, ResolutionTier::ExactRelocated);
        }
        AnchorResolution::Orphaned => panic!("out-of-bounds hint must relocate"),
    }
}

#[test]
fn edge_duplicate_tie_breaks_deterministically_and_marks_ambiguous() {
    let cfg = AnchorConfig::default();
    let doc = ["x foo y", "middle", "x foo y"];
    let make = |pos: u16| SpanAnchor {
        hint_block: BlockId(99),
        hint_byte_range: (0, 0),
        block_hash: 0,
        quote: String::from("foo"),
        prefix: String::from("x "),
        suffix: String::from(" y"),
        doc_position_bps: Bps(pos),
    };
    match resolve_anchor(&doc, &make(5_000), &cfg) {
        AnchorResolution::Resolved {
            span,
            tier,
            confidence,
            ambiguous,
        } => {
            assert_eq!(span.block, BlockId(0));
            assert_eq!((span.byte_start, span.byte_end), (2, 5));
            assert_eq!(tier, ResolutionTier::ExactRelocated);
            assert_eq!(confidence, Bps(9_900));
            assert!(ambiguous);
        }
        AnchorResolution::Orphaned => panic!("tie must resolve deterministically"),
    }
    match resolve_anchor(&doc, &make(6_000), &cfg) {
        AnchorResolution::Resolved {
            span,
            confidence,
            ambiguous,
            ..
        } => {
            assert_eq!(span.block, BlockId(2));
            assert_eq!(confidence, Bps(9_920));
            assert!(!ambiguous);
        }
        AnchorResolution::Orphaned => panic!("nearer candidate must win"),
    }
}

#[test]
fn edge_clamp_char_boundaries() {
    let s = "aé€😀z";
    let boundaries = [0usize, 1, 3, 6, 10, 11];
    for idx in 0..=s.len() {
        let f = clamp_char_boundary_floor(s, idx);
        let c = clamp_char_boundary_ceil(s, idx);
        assert!(boundaries.contains(&f));
        assert!(boundaries.contains(&c));
        assert!(f <= idx && idx <= c);
        assert!(f <= c);
    }
    assert_eq!(clamp_char_boundary_floor(s, 2), 1);
    assert_eq!(clamp_char_boundary_ceil(s, 2), 3);
    assert_eq!(clamp_char_boundary_floor(s, 4), 3);
    assert_eq!(clamp_char_boundary_ceil(s, 4), 6);
    assert_eq!(clamp_char_boundary_floor(s, 7), 6);
    assert_eq!(clamp_char_boundary_ceil(s, 7), 10);
    assert_eq!(clamp_char_boundary_floor(s, s.len()), s.len());
    assert_eq!(clamp_char_boundary_ceil(s, s.len()), s.len());
    assert_eq!(clamp_char_boundary_floor(s, usize::MAX), s.len());
    assert_eq!(clamp_char_boundary_ceil(s, usize::MAX), s.len());
}

#[test]
fn edge_normalizer_offsets_and_folding() {
    let cases = [
        ("  Hello\t\nWORLD ", " hello world "),
        ("co\u{00AD}operate", "cooperate"),
        ("inter-\nnational", "international"),
        ("inter-\r\nnational", "international"),
        ("x-\r y", "x- y"),
        ("‘don’t’ “hi” – —", "'don't' \"hi\" - -"),
    ];
    for (raw, want) in cases {
        let (norm, map) = normalize_with_map(raw);
        assert_eq!(norm.as_str(), want);
        assert_eq!(map.len(), norm.len() + 1);
        assert_eq!(map.last().copied(), Some(raw.len() as u32));
        for pair in map.windows(2) {
            assert!(pair[0] <= pair[1]);
        }
        for &off in &map {
            let o = off as usize;
            assert!(o <= raw.len());
            assert!(raw.is_char_boundary(o));
        }
    }

    let raw = "aé€😀";
    let (norm, map) = normalize_with_map(raw);
    assert_eq!(norm.as_str(), raw);
    assert_eq!(map, vec![0, 1, 1, 3, 3, 3, 6, 6, 6, 6, 10]);
}

#[test]
fn edge_combiner_boundaries_and_fuzzy_floor() {
    assert_eq!(
        combine_fuzzy_confidence(0, 0, Bps(10_000), Bps(2_500), Bps(0)),
        None
    );
    assert_eq!(
        combine_fuzzy_confidence(2, 10, Bps(10_000), Bps(2_500), Bps(6_500)),
        Some(Bps(6_880))
    );
    assert_eq!(
        combine_fuzzy_confidence(2, 10, Bps(10_000), Bps(2_500), Bps(6_881)),
        None
    );
    assert_eq!(
        combine_fuzzy_confidence(3, 10, Bps(10_000), Bps(2_000), Bps(0)),
        None
    );
    assert_eq!(
        combine_fuzzy_confidence(2, 10, Bps(10_000), Bps(2_000), Bps(0)),
        Some(Bps(6_880))
    );
    assert_eq!(
        combine_fuzzy_confidence(0, 10, Bps(10_000), Bps(2_500), Bps(0)),
        Some(Bps(7_499))
    );
    assert_eq!(
        combine_fuzzy_confidence(0, 10, Bps(20_000), Bps(2_500), Bps(0)),
        Some(Bps(7_499))
    );
    assert_eq!(
        combine_fuzzy_confidence(0, 10, Bps(10_000), Bps(2_500), Bps(7_500)),
        None
    );
    assert_eq!(bounded_edit_ratio_bps(0, 0), 10_000);
    assert_eq!(bounded_edit_ratio_bps(0, 10), 0);
    assert_eq!(bounded_edit_ratio_bps(2, 10), 2_000);
    assert_eq!(bounded_edit_ratio_bps(3, 10), 3_000);
    assert_eq!(bounded_edit_ratio_bps(u32::MAX, 1), 10_000);
    assert_eq!(bounded_edit_ratio_bps(1, u32::MAX), 0);
}

#[test]
fn edge_bounded_levenshtein() {
    assert_eq!(bounded_banded_levenshtein("", "", 0), Some(0));
    assert_eq!(bounded_banded_levenshtein("abc", "", 2), None);
    assert_eq!(bounded_banded_levenshtein("abc", "", 3), Some(3));
    assert_eq!(bounded_banded_levenshtein("é", "😀", 1), Some(1));
    assert_eq!(bounded_banded_levenshtein("kitten", "sitting", 2), None);
    assert_eq!(bounded_banded_levenshtein("kitten", "sitting", 3), Some(3));
    assert_eq!(bounded_banded_levenshtein("abc", "axc", 0), None);
    assert_eq!(bounded_banded_levenshtein("abc", "axc", 1), Some(1));
}

#[test]
fn edge_create_anchor_fields_and_clamping() {
    let doc = ["zero", "αβγ", "prefix😀end"];
    let cfg = AnchorConfig {
        max_quote_bytes: 256,
        context_chars: 2,
        min_confidence_bps: Bps(6_500),
        max_fuzzy_edit_ratio_bps: Bps(2_500),
    };
    let a = create_anchor(&doc, BlockId(1), 2, 6, &cfg).expect("block1 anchor");
    assert_eq!(a.hint_block, BlockId(1));
    assert_eq!(a.hint_byte_range, (2, 6));
    assert_eq!(a.quote.as_str(), "βγ");
    assert_eq!(a.prefix.as_str(), "α");
    assert_eq!(a.suffix.as_str(), "");
    assert_eq!(a.block_hash, fnv1a64("αβγ".as_bytes()));
    assert_eq!(a.doc_position_bps, Bps(5_000));

    let b = create_anchor(&doc, BlockId(2), 6, 10, &cfg).expect("block2 anchor");
    assert_eq!(b.quote.as_str(), "😀");
    assert_eq!(b.prefix.as_str(), "ix");
    assert_eq!(b.suffix.as_str(), "en");
    assert_eq!(b.doc_position_bps, Bps(10_000));

    let c = create_anchor(&doc, BlockId(2), 7, 9, &cfg).expect("clamped emoji anchor");
    assert_eq!(c.hint_byte_range, (6, 10));
    assert_eq!(c.quote.as_str(), "😀");

    let cfg5 = AnchorConfig {
        max_quote_bytes: 5,
        ..cfg
    };
    let d = create_anchor(&doc, BlockId(2), 6, 12, &cfg5).expect("truncated quote anchor");
    assert_eq!(d.quote.as_str(), "😀e");

    let cfg3 = AnchorConfig {
        max_quote_bytes: 3,
        ..cfg
    };
    assert!(create_anchor(&doc, BlockId(2), 6, 12, &cfg3).is_none());
    assert!(create_anchor(&doc, BlockId(3), 0, 1, &cfg).is_none());

    let single = ["solo"];
    let e = create_anchor(&single, BlockId(0), 0, 4, &AnchorConfig::default())
        .expect("single doc anchor");
    assert_eq!(e.doc_position_bps, Bps(0));
}

#[test]
fn edge_fnv1a64_vectors() {
    assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
}
