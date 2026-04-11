use std::collections::{HashMap, HashSet};
use std::cmp::Ordering;

type Trigram = [u8; 3];

/// Extract deduplicated character trigrams as fixed [u8;3] keys
pub fn trigrams(s: &str) -> HashSet<Trigram> {
    let padded = format!("  {}  ", s);
    let bytes = padded.as_bytes();
    let mut grams = HashSet::new();
    for i in 0..bytes.len().saturating_sub(2) {
        grams.insert([bytes[i], bytes[i + 1], bytes[i + 2]]);
    }
    grams
}

/// Dice coefficient trigram similarity
pub fn trigram_similarity(a: &str, b: &str) -> f64 {
    if a == b { return 1.0; }
    if a.len() < 3 || b.len() < 3 { return 0.0; }

    let a_grams = trigrams(a);
    let b_grams = trigrams(b);

    let intersection = a_grams.intersection(&b_grams).count();
    2.0 * intersection as f64 / (a_grams.len() + b_grams.len()) as f64
}

pub struct NgramIndex {
    index: HashMap<Trigram, Vec<(usize, usize)>>,
}

impl NgramIndex {
    pub fn build(normalised: &[Vec<String>]) -> Self {
        let mut index: HashMap<Trigram, Vec<(usize, usize)>> = HashMap::new();

        for (entry_idx, names) in normalised.iter().enumerate() {
            for (name_idx, name) in names.iter().enumerate() {
                for gram in trigrams(name) {
                    index.entry(gram)
                        .or_default()
                        .push((entry_idx, name_idx));
                }
            }
        }

        Self { index }
    }

    /// Return candidates with normalised trigram score
    pub fn candidates(
        &self,
        input: &str,
        min_overlap: usize,
        cap: usize,
    ) -> Vec<(usize, usize, f64)> {
        let input_grams = trigrams(input);
        let input_len   = input_grams.len().max(1);
        let mut counts: HashMap<(usize, usize), usize> = HashMap::new();

        for gram in &input_grams {
            if let Some(entries) = self.index.get(gram) {
                for &pair in entries {
                    *counts.entry(pair).or_insert(0) += 1;
                }
            }
        }

        let mut results: Vec<(usize, usize, f64)> = counts
            .into_iter()
            .filter(|(_, count)| *count >= min_overlap)
            .map(|((e, n), count)| {
                let score = count as f64 / input_len as f64;
                (e, n, score)
            })
            .collect();

        results.sort_by(|a, b| {
            b.2.partial_cmp(&a.2).unwrap_or(Ordering::Equal)
        });

        results.truncate(cap);
        results
    }
}
