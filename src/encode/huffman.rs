//! Length-limited Huffman codes for the encoder.

use crate::tables::MAX_ALPHA_SIZE;

/// Longest codeword the encoder makes, as libbzip2's: some decoders reject
/// more than 17 bits.
pub(super) const MAX_LEN: usize = 17;

/// Sets `lens` to a complete prefix code over all of `freqs`' symbols with
/// codewords of at most [`MAX_LEN`] bits. bzip2 codes every symbol of the
/// alphabet, so unused ones get the longest codewords that keep the code
/// complete.
///
/// Lengths come from Moffat and Katajainen's in-place minimum-redundancy
/// algorithm ("In-Place Calculation of Minimum-Redundancy Codes", 1995); if
/// any exceed the limit, they are shortened as miniz does, then handed out
/// again by frequency.
#[allow(clippy::cast_possible_truncation)] // symbols < 2^9, lengths <= 17
pub(super) fn build_lengths(freqs: &[u32], lens: &mut [u8]) {
    let n = freqs.len();
    debug_assert!((2..=MAX_ALPHA_SIZE).contains(&n));

    // (weight, symbol) in one key, sorted by weight. Unused symbols weigh
    // 1/256 of a used one.
    let mut keys = [0u64; MAX_ALPHA_SIZE];
    for (sym, (key, &freq)) in keys.iter_mut().zip(freqs).enumerate() {
        let weight = if freq == 0 { 1 } else { u64::from(freq) << 8 };
        *key = (weight << 16) | sym as u64;
    }
    let keys = &mut keys[..n];
    keys.sort_unstable();

    let mut a = [0u64; MAX_ALPHA_SIZE];
    let a = &mut a[..n];
    for (slot, key) in a.iter_mut().zip(keys.iter()) {
        *slot = key >> 16;
    }
    minimum_redundancy(a);

    // `a` now holds lengths, non-increasing as weight rises.
    let mut count = [0u32; MAX_LEN + 1];
    for &len in a.iter() {
        count[(len as usize).min(MAX_LEN)] += 1;
    }
    let mut kraft: u32 = (1..=MAX_LEN).map(|len| count[len] << (MAX_LEN - len)).sum();
    while kraft > 1 << MAX_LEN {
        count[MAX_LEN] -= 1;
        if let Some(len) = (1..MAX_LEN).rev().find(|&len| count[len] != 0) {
            count[len] -= 1;
            count[len + 1] += 2;
        }
        kraft -= 1;
    }

    // Longest codewords go to the lightest symbols.
    let mut keys = keys.iter();
    for len in (1..=MAX_LEN).rev() {
        for key in keys.by_ref().take(count[len] as usize) {
            lens[(key & 0xFFFF) as usize] = len as u8;
        }
    }
}

/// Moffat–Katajainen: turns weights sorted ascending into codeword
/// lengths, in place, in linear time.
#[allow(clippy::cast_possible_truncation)] // indices < 258
fn minimum_redundancy(a: &mut [u64]) {
    let n = a.len();
    // Phase 1: build the tree, leaving parent pointers in `a`.
    a[0] += a[1];
    let (mut root, mut leaf) = (0, 2);
    for next in 1..n - 1 {
        if leaf >= n || a[root] < a[leaf] {
            a[next] = a[root];
            a[root] = next as u64;
            root += 1;
        } else {
            a[next] = a[leaf];
            leaf += 1;
        }
        if leaf >= n || (root < next && a[root] < a[leaf]) {
            a[next] += a[root];
            a[root] = next as u64;
            root += 1;
        } else {
            a[next] += a[leaf];
            leaf += 1;
        }
    }
    // Phase 2: internal node depths.
    a[n - 2] = 0;
    for next in (0..n - 2).rev() {
        a[next] = a[a[next] as usize] + 1;
    }
    // Phase 3: leaf depths. `root` and `next` are one past the slot they name.
    let (mut avail, mut used, mut depth) = (1u64, 0u64, 0u64);
    let (mut root, mut next) = (n - 1, n);
    while avail > 0 {
        while root > 0 && a[root - 1] == depth {
            used += 1;
            root -= 1;
        }
        while avail > used {
            a[next - 1] = depth;
            next -= 1;
            avail -= 1;
        }
        avail = 2 * used;
        depth += 1;
        used = 0;
    }
}

/// Canonical MSB-first codewords for `lens`: by length, then by symbol.
pub(super) fn canonical_codes(lens: &[u8], codes: &mut [u32]) {
    let mut count = [0u32; MAX_LEN + 2];
    for &len in lens {
        count[usize::from(len)] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; MAX_LEN + 2];
    for len in 1..=MAX_LEN {
        next[len] = (next[len - 1] + count[len - 1]) << 1;
    }
    for (code, &len) in codes.iter_mut().zip(lens) {
        let len = usize::from(len);
        *code = next[len];
        next[len] += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;
    use std::vec;
    use std::vec::Vec;

    #[test]
    fn lengths_form_complete_limited_codes() {
        let mut rng = rand::rng();
        for _ in 0..500 {
            let syms = rng.random_range(3..=MAX_ALPHA_SIZE);
            // Exponential frequencies force lengths past the limit.
            let freqs: Vec<u32> = (0..syms)
                .map(|_| {
                    if rng.random_bool(0.3) {
                        0
                    } else {
                        1 << rng.random_range(0..20)
                    }
                })
                .collect();
            let mut lens = vec![0u8; syms];
            build_lengths(&freqs, &mut lens);

            let kraft: u64 = lens
                .iter()
                .map(|&l| 1u64 << (MAX_LEN - usize::from(l)))
                .sum();
            assert_eq!(
                kraft,
                1 << MAX_LEN,
                "incomplete or oversubscribed: {lens:?}"
            );
            assert!(
                lens.iter()
                    .all(|&l| (1..=MAX_LEN).contains(&usize::from(l)))
            );
        }
    }
}
