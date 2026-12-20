//! Suffix sorting by induced sorting (SA-IS: Nong, Zhang and Chan, "Two
//! Efficient Algorithms for Linear Time Suffix Array Construction", 2011),
//! in the style of Yuta Mori's sais (MIT): no type array, since a suffix's
//! type follows from its neighbour's while inducing; the reduced problem is
//! solved inside the suffix array itself; and induced entries are marked
//! by complementing them (`!j`).
//!
//! Suffixes compare as if the text ended with a sentinel smaller than every
//! symbol, so a suffix sorts before every longer one it's a prefix of.
//!
//! Positions are `i32` so the marks fit; texts must be shorter than 2^31.

use alloc::vec;
use alloc::vec::Vec;

/// Below this length, comparison sorting beats the setup.
const NAIVE_BELOW: usize = 32;

pub(super) trait Symbol: Copy + Ord {
    fn index(self) -> usize;
}

impl Symbol for u8 {
    fn index(self) -> usize {
        usize::from(self)
    }
}

impl Symbol for i32 {
    fn index(self) -> usize {
        index(self)
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // texts < 2^31
pub(super) const fn pos(i: usize) -> i32 {
    i as i32
}

#[allow(clippy::cast_sign_loss)] // positions, counts and names are non-negative
pub(super) const fn index(v: i32) -> usize {
    v as usize
}

/// Position `j`, complemented if `flip`, without a branch: types are
/// unpredictable.
const fn entry(j: usize, flip: bool) -> i32 {
    pos(j) ^ -(flip as i32)
}

/// Sets `sa` to the suffix array of `text`, whose symbols are below
/// `alphabet`. `sa` must be as long as `text`. `lms` is scratch space, left
/// as it was.
pub(super) fn suffix_array<T: Symbol>(
    text: &[T],
    sa: &mut [i32],
    alphabet: usize,
    lms: &mut Vec<i32>,
) {
    let n = text.len();
    debug_assert_eq!(sa.len(), n);
    if n < NAIVE_BELOW {
        for (i, slot) in sa.iter_mut().enumerate() {
            *slot = pos(i);
        }
        sa.sort_unstable_by(|&x, &y| text[index(x)..].cmp(&text[index(y)..]));
        return;
    }

    let mut counts = vec![0i32; alphabet];
    for &sym in text {
        counts[sym.index()] += 1;
    }
    let mut bucket = vec![0i32; alphabet];

    // Stage 1: sort the LMS substrings, from LMS suffixes at bucket ends.
    bucket_ends(&counts, &mut bucket);
    sa.fill(0);
    let base = lms.len();
    push_lms_rev(text, lms);
    let m = lms.len() - base;
    for &at in &lms[base..] {
        let sym = text[index(at)].index();
        bucket[sym] -= 1;
        sa[index(bucket[sym])] = at;
    }
    if m > 0 {
        sort_lms_substrings(text, sa, &counts, &mut bucket);
        let names = name_lms_substrings(text, sa, &lms[base..]);

        // Stage 2: if names repeat, sort the reduced string of names.
        if names < m {
            let mut j = m;
            for i in (m..m + n / 2).rev() {
                if sa[i] != 0 {
                    j -= 1;
                    sa[n - m + j] = sa[i] - 1;
                }
            }
            let (head, reduced) = sa.split_at_mut(n - m);
            suffix_array(reduced, &mut head[..m], names, lms);
            // The reduced string reads the LMS positions left to right.
            let lms = &lms[base..];
            for slot in &mut head[..m] {
                *slot = lms[m - 1 - index(*slot)];
            }
        }
    }
    lms.truncate(base);

    // Stage 3: the sorted LMS suffixes at their bucket ends induce the rest.
    bucket_ends(&counts, &mut bucket);
    let mut j = n;
    let mut i = m;
    while i > 0 {
        let sym = text[index(sa[i - 1])].index();
        let end = index(bucket[sym]);
        while j > end {
            j -= 1;
            sa[j] = 0;
        }
        while i > 0 && text[index(sa[i - 1])].index() == sym {
            i -= 1;
            j -= 1;
            sa[j] = sa[i];
        }
    }
    sa[..j].fill(0);
    induce(text, sa, &counts, &mut bucket);
}

/// Appends the LMS positions (S-type suffixes after L-type ones) to `lms`,
/// right to left.
fn push_lms_rev<T: Symbol>(text: &[T], lms: &mut Vec<i32>) {
    let n = text.len();
    let base = lms.len();
    // LMS positions are at least 2 apart and never 0.
    lms.resize(base + n / 2 + 1, 0);
    let out = &mut lms[base..];
    let mut len = 0;
    // Branch-free: types change unpredictably. The last suffix is L-type,
    // as the sentinel after it is smaller.
    let mut s_type = 0u8;
    for i in (1..n).rev() {
        let (prev, cur) = (text[i - 1], text[i]);
        let prev_s_type = u8::from(prev < cur) | (u8::from(prev == cur) & s_type);
        out[len] = pos(i);
        len += usize::from(s_type & !prev_s_type & 1);
        s_type = prev_s_type;
    }
    lms.truncate(base + len);
}

fn bucket_starts(counts: &[i32], bucket: &mut [i32]) {
    let mut sum = 0;
    for (start, &count) in bucket.iter_mut().zip(counts) {
        *start = sum;
        sum += count;
    }
}

fn bucket_ends(counts: &[i32], bucket: &mut [i32]) {
    let mut sum = 0;
    for (end, &count) in bucket.iter_mut().zip(counts) {
        sum += count;
        *end = sum;
    }
}

/// Stage 1's induction, from LMS suffixes at their bucket ends. Leaves the
/// LMS suffixes, complemented, in the order of their LMS substrings, and
/// zeros elsewhere.
///
/// An entry `j` asks for `j - 1` to be induced in the current scan; `!j`
/// says `j - 1` is of the other type. Each scan clears what it used.
fn sort_lms_substrings<T: Symbol>(text: &[T], sa: &mut [i32], counts: &[i32], bucket: &mut [i32]) {
    let n = text.len();

    // L-type suffixes, left to right, from the start of each bucket.
    bucket_starts(counts, bucket);
    let last = text[n - 1].index();
    sa[index(bucket[last])] = entry(n - 1, text[n - 2] < text[n - 1]);
    bucket[last] += 1;
    for i in 0..n {
        let induced = sa[i];
        if induced > 0 {
            let j = index(induced) - 1;
            let sym = text[j].index();
            sa[index(bucket[sym])] = entry(j, text[j.saturating_sub(1)] < text[j]);
            bucket[sym] += 1;
            sa[i] = 0;
        } else if induced < 0 {
            sa[i] = !induced;
        }
    }

    // S-type suffixes, right to left, from the end of each bucket. LMS
    // suffixes stay complemented.
    bucket_ends(counts, bucket);
    for i in (0..n).rev() {
        let induced = sa[i];
        if induced > 0 {
            let j = index(induced) - 1;
            let sym = text[j].index();
            bucket[sym] -= 1;
            sa[index(bucket[sym])] = entry(j, text[j.saturating_sub(1)] > text[j]);
            sa[i] = 0;
        }
    }
}

/// Moves the sorted LMS suffixes to `sa[..m]` and names their substrings,
/// equal ones alike, from 1 up. LMS positions are at least 2 apart, so the
/// name of the substring at `at` fits at `sa[m + at / 2]`. Returns how many
/// names there are.
fn name_lms_substrings<T: Symbol>(text: &[T], sa: &mut [i32], lms: &[i32]) -> usize {
    let n = text.len();
    let m = lms.len();
    let mut j = 0;
    for i in 0..n {
        let marked = sa[i];
        if marked < 0 {
            sa[i] = 0;
            sa[j] = !marked;
            j += 1;
        }
    }
    debug_assert_eq!(j, m);

    // Each substring's length, through the next LMS character. The last
    // runs into the sentinel, which makes it unique.
    let mut next = n;
    for &at in lms {
        let at = index(at);
        sa[m + at / 2] = pos(next - at + 1);
        next = at;
    }

    let mut names = 0;
    let (mut prev, mut prev_len) = (0, 0);
    for i in 0..m {
        let at = index(sa[i]);
        let len = index(sa[m + at / 2]);
        let same = i > 0
            && len == prev_len
            && at + len <= n
            && prev + len <= n
            && text[at..at + len]
                .iter()
                .zip(&text[prev..prev + len])
                .all(|(a, b)| a == b);
        if !same {
            names += 1;
        }
        (prev, prev_len) = (at, len);
        sa[m + at / 2] = pos(names);
    }
    names
}

/// Stage 3's induction from the sorted LMS suffixes at their bucket ends,
/// with zeros elsewhere.
fn induce<T: Symbol>(text: &[T], sa: &mut [i32], counts: &[i32], bucket: &mut [i32]) {
    let n = text.len();

    // L-type suffixes. Every entry is complemented as it's passed, so only
    // those whose predecessor is S-type end up positive.
    bucket_starts(counts, bucket);
    let last = text[n - 1].index();
    sa[index(bucket[last])] = entry(n - 1, text[n - 2] < text[n - 1]);
    bucket[last] += 1;
    for i in 0..n {
        let induced = sa[i];
        sa[i] = !induced;
        if induced > 0 {
            let j = index(induced) - 1;
            let sym = text[j].index();
            sa[index(bucket[sym])] = entry(j, text[j.saturating_sub(1)] < text[j]);
            bucket[sym] += 1;
        }
    }

    // S-type suffixes; every entry ends up positive.
    bucket_ends(counts, bucket);
    for i in (0..n).rev() {
        let induced = sa[i];
        if induced > 0 {
            let j = index(induced) - 1;
            let sym = text[j].index();
            bucket[sym] -= 1;
            sa[index(bucket[sym])] = entry(j, j == 0 || text[j.saturating_sub(1)] > text[j]);
        } else {
            sa[i] = !induced;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;

    #[test]
    fn sorts_like_comparison() {
        let mut rng = rand::rng();
        for _ in 0..300 {
            let len = rng.random_range(0..3000);
            // Small alphabets give long repeats and deep recursion.
            let alphabet = rng.random_range(1..=256u32);
            let s: Vec<u8> = (0..len)
                .map(|_| u8::try_from(rng.random_range(0..alphabet)).unwrap())
                .collect();
            let mut sa = vec![0; len];
            suffix_array(&s, &mut sa, 256, &mut Vec::new());
            let mut expected: Vec<i32> = (0..len).map(pos).collect();
            expected.sort_by(|&x, &y| s[index(x)..].cmp(&s[index(y)..]));
            assert_eq!(sa, expected);
        }
    }
}
