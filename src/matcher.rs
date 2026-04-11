use crate::phonetic::{double_metaphone, MetaphoneCode};
use crate::ngram::NgramIndex;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use crate::parser::SdnEntry;
use unicode_normalization::UnicodeNormalization;
use deunicode::deunicode;

const MAX_BUCKET: usize = 500;
const SKIP_BUCKET: usize = 5000;

const FRAGMENT_STOPWORDS: &[&str] = &[
    "BIN", "AL", "ABU", "EL", "UL", "IBN", "OF", "THE", "AND",
];

pub fn normalize_name(s: &str) -> String {
    let nfkc: String = s.nfkc().collect();
    let ascii = deunicode(&nfkc);
    ascii.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase()
}

pub struct SdnIndex {
    pub entries:      Vec<SdnEntry>,
    normalised:       Vec<Vec<String>>,
    normalised_chars: Vec<Vec<Vec<char>>>,
    token_sets:       Vec<Vec<Vec<String>>>,
    bucket:           HashMap<String, Vec<(usize, usize)>>,
    token_idf:        HashMap<String, f64>,
    phonetic_codes:   Vec<Vec<MetaphoneCode>>,
    ngram_index:      NgramIndex,
    phonetic_bucket:  HashMap<String, Vec<(usize, usize)>>,
    fragment_bucket:  HashMap<String, Vec<(usize, usize)>>,
    variant_map:      std::collections::HashMap<String, Vec<String>>,
}

impl SdnIndex {
    pub fn build(entries: Vec<SdnEntry>) -> Self {
        let mut normalised:       Vec<Vec<String>>          = Vec::with_capacity(entries.len());
        let mut normalised_chars: Vec<Vec<Vec<char>>>       = Vec::with_capacity(entries.len());
        let mut token_sets:       Vec<Vec<Vec<String>>>     = Vec::with_capacity(entries.len());
        let mut phonetic_codes:   Vec<Vec<MetaphoneCode>>   = Vec::with_capacity(entries.len());
        let mut bucket:           HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        let mut token_freq:       HashMap<String, usize>    = HashMap::new();
        let mut phonetic_bucket:  HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        let total_names: f64 = entries.iter()
            .map(|e| 1 + e.aliases.len())
            .sum::<usize>() as f64;

        for (entry_idx, entry) in entries.iter().enumerate() {
            let names: Vec<String> = entry.all_names()
                .iter()
                .map(|n| normalize_name(n))
                .collect();

            let chars: Vec<Vec<char>> = names.iter()
                .map(|n| n.chars().collect())
                .collect();

            let sets: Vec<Vec<String>> = names.iter()
                .map(|n| {
                    let mut tokens: Vec<String> = n.split_whitespace()
                        .map(|s| s.to_string())
                        .collect();
                    tokens.sort();
                    tokens
                })
                .collect();

            let codes: Vec<MetaphoneCode> = names.iter()
                .map(|n| double_metaphone(n))
                .collect();

            for name in &names {
                let seen: HashSet<&str> = name.split_whitespace().collect();
                for token in seen {
                    *token_freq.entry(token.to_string()).or_insert(0) += 1;
                }
            }

            for (name_idx, name) in names.iter().enumerate() {
                for token in name.split_whitespace() {
                    bucket.entry(token.to_string())
                        .or_default()
                        .push((entry_idx, name_idx));
                }
            }

            // Index by phonetic code
            for (name_idx, code) in codes.iter().enumerate() {
                if !code.primary.is_empty() {
                    phonetic_bucket
                        .entry(code.primary.clone())
                        .or_default()
                        .push((entry_idx, name_idx));
                }
                if !code.alternate.is_empty() && code.alternate != code.primary {
                    phonetic_bucket
                        .entry(code.alternate.clone())
                        .or_default()
                        .push((entry_idx, name_idx));
                }
            }

            normalised.push(names);
            normalised_chars.push(chars);
            token_sets.push(sets);
            phonetic_codes.push(codes);
        }

        // Fragment sub-span index
        let mut fragment_bucket: HashMap<String, Vec<(usize, usize)>> = HashMap::new();

        for (entry_idx, names) in normalised.iter().enumerate() {
            for (name_idx, name) in names.iter().enumerate() {
                let tokens: Vec<&str> = name.split_whitespace().collect();
                let n = tokens.len();
                for start in 0..n {
                    for end in (start + 1)..=n.min(start + 4) {
                        // Skip single stopword tokens — match too broadly
                        if end - start == 1
                            && FRAGMENT_STOPWORDS.contains(&tokens[start])
                        {
                            continue;
                        }
                        let fragment = tokens[start..end].join(" ");
                        fragment_bucket
                            .entry(fragment)
                            .or_default()
                            .push((entry_idx, name_idx));
                    }
                }
            }
        }

        for ids in fragment_bucket.values_mut() {
            ids.sort_unstable();
            ids.dedup();
        }

        let variant_map = crate::transliterate::build_variant_map();

        let ngram_index = NgramIndex::build(&normalised);

        let token_idf: HashMap<String, f64> = token_freq.iter()
            .map(|(token, &freq)| {
                let idf = 1.0 / (1.0 + (freq as f64 / total_names).ln().abs());
                (token.clone(), idf)
            })
            .collect();

        Self {
            entries,
            normalised,
            normalised_chars,
            token_sets,
            bucket,
            token_idf,
            phonetic_codes,
            ngram_index,
            phonetic_bucket,
            fragment_bucket,
            variant_map,
        }
    }
}

fn jaro(a: &[char], b: &[char]) -> f64 {
    if a == b { return 1.0; }
    let a_len = a.len();
    let b_len = b.len();
    if a_len == 0 || b_len == 0 { return 0.0; }

    let match_dist = (a_len.max(b_len) / 2).saturating_sub(1);
    let mut a_matches = vec![false; a_len];
    let mut b_matches = vec![false; b_len];
    let mut matches = 0usize;
    let mut transpositions = 0usize;

    for i in 0..a_len {
        let start = i.saturating_sub(match_dist);
        let end = (i + match_dist + 1).min(b_len);
        for j in start..end {
            if b_matches[j] || a[i] != b[j] { continue; }
            a_matches[i] = true;
            b_matches[j] = true;
            matches += 1;
            break;
        }
    }

    if matches == 0 { return 0.0; }

    let mut k = 0;
    for i in 0..a_len {
        if !a_matches[i] { continue; }
        while !b_matches[k] { k += 1; }
        if a[i] != b[k] { transpositions += 1; }
        k += 1;
    }

    let m = matches as f64;
    let t = (transpositions / 2) as f64;
    (m / a_len as f64 + m / b_len as f64 + (m - t) / m) / 3.0
}

fn jaro_winkler_chars(a: &[char], b: &[char]) -> f64 {
    let j = jaro(a, b);
    let prefix = a.iter().zip(b.iter()).take(4)
        .take_while(|(x, y)| x == y)
        .count();
    j + (prefix as f64 * 0.1 * (1.0 - j))
}

fn token_overlap_idf(
    a_tokens: &[&str],
    b_tokens: &[String],
    idf: &HashMap<String, f64>,
) -> f64 {
    if a_tokens.is_empty() || b_tokens.is_empty() { return 0.0; }

    let b_set: HashSet<&str> = b_tokens.iter().map(|s| s.as_str()).collect();

    let mut matched_weight = 0.0f64;
    let mut total_weight   = 0.0f64;

    for token in a_tokens {
        let w = idf.get(*token).copied().unwrap_or(1.0);
        total_weight += w;
        if b_set.contains(*token) {
            matched_weight += w;
        }
    }

    for token in b_tokens {
        if !a_tokens.contains(&token.as_str()) {
            let w = idf.get(token.as_str()).copied().unwrap_or(1.0);
            total_weight += w;
        }
    }

    if total_weight == 0.0 { return 0.0; }
    matched_weight / total_weight
}

#[derive(Debug)]
pub struct ScoreBreakdown {
    pub jw:       f64,
    pub token:    f64,
    pub len:      f64,
    pub phonetic: f64,
}

#[derive(Debug)]
pub struct ScreenResult {
    pub uid:          Option<u32>,
    pub matched_name: String,
    pub score:        f64,
    pub breakdown:    ScoreBreakdown,
    pub sdn_type:     String,
    pub programs:     Vec<String>,
    pub source_list:  String,
}

pub fn screen(
    input: &str,
    index: &SdnIndex,
    threshold: f64,
    top_k: usize,
) -> Vec<ScreenResult> {
    let input_norm      = normalize_name(input);
    let input_chars:    Vec<char> = input_norm.chars().collect();
    let input_tokens:   Vec<&str> = input_norm.split_whitespace().collect();
    let input_len       = input_norm.len();
    let input_metaphone = double_metaphone(&input_norm);

    // Expand each input token into its transliteration variants.
    // We collect ALL variant tokens, then use them for retrieval.
    // Scoring always runs on the original input — no distortion.
    let expanded_tokens: Vec<Vec<String>> = input_tokens.iter().map(|token| {
        crate::transliterate::expand_token(token, &index.variant_map)
    }).collect();

    // Flat set of all variant tokens for bucket lookups
    let all_variant_tokens: Vec<&str> = expanded_tokens.iter()
        .flat_map(|variants| variants.iter().map(|s| s.as_str()))
        .collect();

    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut candidates: Vec<(usize, usize)> = Vec::new();

    // N-gram retrieval on original input
    let ngram_candidates = index.ngram_index.candidates(&input_norm, 2, 1000);
    for (e, n, score) in ngram_candidates {
        if score >= 0.15 {
            let pair = (e, n);
            if seen.insert(pair) { candidates.push(pair); }
        }
    }

    // Phonetic bucket — original input
    if !input_metaphone.primary.is_empty() {
        if let Some(bucket) = index.phonetic_bucket.get(&input_metaphone.primary) {
            for &pair in bucket {
                if seen.insert(pair) { candidates.push(pair); }
            }
        }
    }
    if !input_metaphone.alternate.is_empty() {
        if let Some(bucket) = index.phonetic_bucket.get(&input_metaphone.alternate) {
            for &pair in bucket {
                if seen.insert(pair) { candidates.push(pair); }
            }
        }
    }

    // Token bucket + phonetic bucket for ALL variant tokens
    for variant_token in &all_variant_tokens {
        // Token bucket lookup
        if let Some(b) = index.bucket.get(*variant_token) {
            if b.len() <= SKIP_BUCKET {
                for &pair in b.iter().take(MAX_BUCKET) {
                    if seen.insert(pair) { candidates.push(pair); }
                }
            }
        }
        // Phonetic bucket for variant token
        let vm = double_metaphone(variant_token);
        if !vm.primary.is_empty() {
            if let Some(bucket) = index.phonetic_bucket.get(&vm.primary) {
                for &pair in bucket {
                    if seen.insert(pair) { candidates.push(pair); }
                }
            }
        }
    }

    // Fragment sub-span candidates using variant tokens
    for start in 0..input_tokens.len() {
        // Build fragment variants: expand each token in the span
        // Try original fragment first
        for end in (start + 1)..=input_tokens.len().min(start + 4) {
            if end - start == 1
                && FRAGMENT_STOPWORDS.contains(&input_tokens[start])
            {
                continue;
            }
            let fragment = input_tokens[start..end].join(" ");
            if let Some(bucket) = index.fragment_bucket.get(&fragment) {
                for &pair in bucket {
                    if seen.insert(pair) { candidates.push(pair); }
                }
            }
        }

        // Then try variant fragments (single token variants only to avoid explosion)
        if start < expanded_tokens.len() {
            for variant_tok in expanded_tokens[start].iter().skip(1) {
                // Skip if stopword
                if FRAGMENT_STOPWORDS.contains(&variant_tok.as_str()) { continue; }
                if let Some(bucket) = index.fragment_bucket.get(variant_tok.as_str()) {
                    for &pair in bucket {
                        if seen.insert(pair) { candidates.push(pair); }
                    }
                }
                // Also try two-token fragments with variant first token
                if start + 1 < input_tokens.len() {
                    let two_tok = format!("{} {}", variant_tok, input_tokens[start + 1]);
                    if let Some(bucket) = index.fragment_bucket.get(&two_tok) {
                        for &pair in bucket {
                            if seen.insert(pair) { candidates.push(pair); }
                        }
                    }
                }
            }
        }
    }
    // Fallback to token bucket
    if candidates.is_empty() {
        for token in &input_tokens {
            if let Some(b) = index.bucket.get(*token) {
                if b.len() > SKIP_BUCKET { continue; }
                for &pair in b.iter().take(MAX_BUCKET) {
                    if seen.insert(pair) { candidates.push(pair); }
                }
            }
        }
        // Final fallback
        if candidates.is_empty() {
            for entry_idx in 0..index.normalised.len().min(2000) {
                for name_idx in 0..index.normalised[entry_idx].len() {
                    candidates.push((entry_idx, name_idx));
                }
            }
        }
    }

    let mut results: Vec<ScreenResult> = candidates
        .par_iter()
        .filter_map(|(entry_idx, name_idx)| {
            let candidate      = &index.normalised[*entry_idx][*name_idx];
            let cand_chars     = &index.normalised_chars[*entry_idx][*name_idx];
            let cand_tokens    = &index.token_sets[*entry_idx][*name_idx];
            let cand_metaphone = &index.phonetic_codes[*entry_idx][*name_idx];
            let cand_len       = candidate.len();

            let min_len = input_len.min(cand_len) as f64;
            let max_len = input_len.max(cand_len) as f64;
            let lr = min_len / max_len;
            if lr < 0.5 || lr > 2.0 { return None; }

            let jw_raw = jaro_winkler_chars(&input_chars, cand_chars);

            let sorted_input: Vec<char> = {
                let mut toks: Vec<&str> = input_tokens.clone();
                toks.sort();
                toks.join("").chars().collect()
            };
            let sorted_cand: Vec<char> = {
                let mut toks: Vec<String> = cand_tokens.iter().cloned().collect();
                toks.sort();
                toks.join("").chars().collect()
            };
            let jw_sorted = jaro_winkler_chars(&sorted_input, &sorted_cand);
            let jw = jw_raw.max(jw_sorted);

            let token = token_overlap_idf(&input_tokens, cand_tokens, &index.token_idf);

            let phonetic_bonus = if input_metaphone.primary == cand_metaphone.primary
                || input_metaphone.primary == cand_metaphone.alternate
                || input_metaphone.alternate == cand_metaphone.primary
                || input_metaphone.alternate == cand_metaphone.alternate
            { 0.05 } else { 0.0 };

            let score = jw * 0.55 + token * 0.3 + lr * 0.1 + phonetic_bonus;

            if score >= threshold {
                let entry = &index.entries[*entry_idx];
                Some(ScreenResult {
                    uid:          entry.uid,
                    matched_name: candidate.clone(),
                    score,
                    breakdown:    ScoreBreakdown { jw, token, len: lr, phonetic: phonetic_bonus },
                    sdn_type:     entry.sdn_type.clone(),
                    programs:     entry.programs.clone(),
                    source_list:  entry.source_list.clone(),
                })
            } else {
                None
            }
        })
        .collect();

    results.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    results.truncate(top_k);
    results
}
