//! Length-limited prefix codes for the encoder.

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
pub(super) fn huffman_lengths(freqs: &[u32], lens: &mut [u8]) {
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

/// States of the length search: lengths 1 to [`MAX_LEN`].
const LENS: usize = MAX_LEN;
/// Bisections of the price from within a factor of 4: 4 get within 9%.
/// Twice as many save under 0.05% of the output at twice the cost.
const PRICE_STEPS: usize = 4;
/// Kraft sum of a complete code, in units of the longest codeword's space.
const FULL: u32 = 1 << MAX_LEN;

/// Sets `lens` to a complete prefix code over all of `freqs`' symbols, of at
/// most [`MAX_LEN`] bits, that keeps the coded data plus its table small.
///
/// bzip2 writes each length as steps of 2 bits from the one before, so the
/// cost is `sum(freq * len) + 2 * sum(|len - prev|)`. Pricing code space at
/// `lambda` bits makes that a shortest path over lengths per symbol; the
/// least price whose path fits Kraft's inequality is found by bisection,
/// and any space left over shortens the codes that gain most from it.
/// Huffman's code is kept instead if it still costs less.
pub(super) fn tuned_lengths(freqs: &[u32], lens: &mut [u8]) {
    let n = freqs.len();
    debug_assert!((2..=MAX_ALPHA_SIZE).contains(&n));
    let used = least_fitting_price(freqs, lens);
    fill_slack(freqs, lens, FULL - used);

    let mut huffman = [0u8; MAX_ALPHA_SIZE];
    let huffman = &mut huffman[..n];
    huffman_lengths(freqs, huffman);
    if bits(freqs, huffman) < bits(freqs, lens) {
        lens.copy_from_slice(huffman);
    }
}

/// Sets `lens` to the cheapest lengths at about the least price of code
/// space that fits, and returns the Kraft sum they use.
fn least_fitting_price(freqs: &[u32], lens: &mut [u8]) -> u32 {
    let n = freqs.len();
    let mut from = [[0u8; LENS]; MAX_ALPHA_SIZE];
    let from = &mut from[..n];
    let mut fit = [0u8; MAX_ALPHA_SIZE];
    let fit = &mut fit[..n];
    let mut used = FULL;
    let mut fits = |lambda: u64, lens: &mut [u8]| {
        let k = kraft(lengths_at(freqs, lambda, from, lens));
        if k <= FULL {
            fit.copy_from_slice(lens);
            used = k;
        }
        k <= FULL
    };

    // Shannon lengths fill the code at a price near `total / ln 2`.
    let guess = u64::from(freqs.iter().sum::<u32>().max(1)) * 3 / 2;
    let (mut lo, mut hi) = (guess / 2, guess * 2);
    while !fits(hi, lens) {
        (lo, hi) = (hi, hi * 4);
    }
    while lo > 0 && fits(lo, lens) {
        (lo, hi) = (lo / 4, lo);
    }
    for _ in 0..PRICE_STEPS {
        let mid = (lo * hi).isqrt();
        if fits(mid, lens) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lens.copy_from_slice(fit);
    used
}

/// Spends `slack` units of code space shortening the codes that save the
/// most bits, until no shortening fits.
fn fill_slack(freqs: &[u32], lens: &mut [u8], mut slack: u32) {
    while let Some(i) = (0..lens.len())
        .filter(|&i| lens[i] > 1 && space(lens[i]) <= slack)
        .max_by_key(|&i| i64::from(freqs[i]) + 2 * table_change(lens, i, -1))
    {
        slack -= space(lens[i]);
        lens[i] -= 1;
    }
}

/// Bits of the data and of the length steps that `lens` take.
fn bits(freqs: &[u32], lens: &[u8]) -> u64 {
    let data: u64 = freqs
        .iter()
        .zip(lens)
        .map(|(&f, &l)| u64::from(f) * u64::from(l))
        .sum();
    let steps: u64 = lens
        .windows(2)
        .map(|w| u64::from(w[0].abs_diff(w[1])))
        .sum();
    data + 2 * steps
}

/// Kraft space of a codeword of `len` bits, in units of [`MAX_LEN`] bits.
const fn space(len: u8) -> u32 {
    1 << (MAX_LEN - len as usize)
}

fn kraft(lens: &[u8]) -> u32 {
    lens.iter().map(|&l| space(l)).sum()
}

/// Steps the table saves if `lens[i]` moves by `by`.
fn table_change(lens: &[u8], i: usize, by: i8) -> i64 {
    let steps = |len: u8| {
        let prev = if i == 0 { len } else { lens[i - 1] };
        let next = lens.get(i + 1).copied().unwrap_or(len);
        i64::from(len.abs_diff(prev)) + i64::from(len.abs_diff(next))
    };
    steps(lens[i]) - steps(lens[i].wrapping_add_signed(by))
}

/// Sets `lens` to the cheapest lengths with code space priced at `lambda`
/// bits per whole code, and returns them.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // states < 17, costs < 2^30
fn lengths_at<'a>(
    freqs: &[u32],
    lambda: u64,
    from: &mut [[u8; LENS]],
    lens: &'a mut [u8],
) -> &'a [u8] {
    let price: [i32; LENS] = core::array::from_fn(|s| (lambda / (2 << s)) as i32);
    let mut best = [0i32; LENS];
    for (i, &freq) in freqs.iter().enumerate() {
        // The cheapest way to each length from the last, at 2 bits a step.
        let mut arg: [u8; LENS] = core::array::from_fn(|s| s as u8);
        for s in 1..LENS {
            if best[s - 1] + 2 < best[s] {
                (best[s], arg[s]) = (best[s - 1] + 2, arg[s - 1]);
            }
        }
        for s in (0..LENS - 1).rev() {
            if best[s + 1] + 2 < best[s] {
                (best[s], arg[s]) = (best[s + 1] + 2, arg[s + 1]);
            }
        }
        from[i] = arg;
        for (s, b) in best.iter_mut().enumerate() {
            *b += freq as i32 * (s as i32 + 1) + price[s];
        }
    }
    let mut s = (0..LENS).fold(0, |m, s| if best[s] < best[m] { s } else { m });
    for i in (0..freqs.len()).rev() {
        lens[i] = s as u8 + 1;
        s = usize::from(from[i][s]);
    }
    lens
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
            for build in [huffman_lengths, tuned_lengths] {
                let mut lens = vec![0u8; syms];
                build(&freqs, &mut lens);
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
}
