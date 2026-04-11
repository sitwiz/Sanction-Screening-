use wide::u64x4;

/// FNV-1a hash — fast, good distribution for short strings
#[inline]
pub fn token_hash(s: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in s.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// SIMD-accelerated search in a sorted u64 slice
/// Early exits on range check, then checks 4 at a time
#[inline]
pub fn simd_contains(haystack: &[u64], needle: u64) -> bool {
    if haystack.is_empty()
        || needle < haystack[0]
        || needle > *haystack.last().unwrap()
    {
        return false;
    }

    let needle_vec = u64x4::splat(needle);
    let chunks     = haystack.chunks_exact(4);
    let remainder  = chunks.remainder();

    for chunk in chunks {
        // Sorted: if last element >= needle, it must be here or nowhere
        if chunk[3] >= needle {
            let hay = u64x4::from([chunk[0], chunk[1], chunk[2], chunk[3]]);
            return hay.cmp_eq(needle_vec).any();
        }
    }

    remainder.iter().any(|&h| h == needle)
}

/// IDF-weighted token overlap using two-pointer merge — O(N + M)
/// Both slices must be sorted by hash
pub fn simd_token_overlap(
    input_hashes: &[(u64, f64)],  // (hash, idf_weight) — sorted by hash
    cand_hashes:  &[(u64, f64)],  // (hash, idf_weight) — sorted by hash
) -> f64 {
    if input_hashes.is_empty() || cand_hashes.is_empty() {
        return 0.0;
    }

    let mut matched_weight = 0.0f64;
    let mut total_weight   = 0.0f64;

    let mut i = 0;
    let mut j = 0;

    while i < input_hashes.len() && j < cand_hashes.len() {
        let (ih, iw) = input_hashes[i];
        let (ch, cw) = cand_hashes[j];

        total_weight += iw;

        match ih.cmp(&ch) {
            std::cmp::Ordering::Equal => {
                matched_weight += iw;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => {
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                total_weight += cw;
                j += 1;
            }
        }
    }

    // Remaining input tokens
    while i < input_hashes.len() {
        total_weight += input_hashes[i].1;
        i += 1;
    }

    // Remaining candidate tokens
    while j < cand_hashes.len() {
        total_weight += cand_hashes[j].1;
        j += 1;
    }

    if total_weight == 0.0 { return 0.0; }
    matched_weight / total_weight
}
