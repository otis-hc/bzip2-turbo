//! The Burrows–Wheeler transform over a block's cyclic rotations.
//!
//! bzip2 sorts rotations, not suffixes. They agree on a Lyndon word: each
//! of its proper suffixes is greater than the word and isn't a prefix of
//! it, so comparing two rotations decides within the shorter suffix, as
//! comparing the suffixes does. The block is therefore turned to its least
//! rotation, which is `u^m` for a Lyndon word `u`; the `m` copies of each
//! rotation of `u` sort together, so sorting `u`'s suffixes is enough.

use alloc::vec::Vec;

use super::sais::{index, pos, suffix_array};

#[derive(Default)]
pub(super) struct Bwt {
    rotated: Vec<u8>,
    sa: Vec<i32>,
    lms: Vec<i32>,
}

impl Bwt {
    /// Writes the last column of `block`'s sorted rotations to `out` and
    /// returns the row holding `block` itself. `block` must be non-empty and
    /// shorter than 2^31.
    #[allow(clippy::cast_possible_truncation)] // rows < block.len() < 2^31
    pub(super) fn transform(&mut self, block: &[u8], out: &mut Vec<u8>) -> u32 {
        let n = block.len();
        self.rotated.clear();
        self.rotated.extend_from_slice(block);
        self.rotated.extend_from_slice(block);
        let (start, period) = least_rotation(&self.rotated);
        let rotated = &self.rotated[start..start + n];
        debug_assert_eq!(n % period, 0);
        let copies = n / period;
        let root = &rotated[..period];
        self.sa.resize(period, 0);
        suffix_array(root, &mut self.sa, 256, &mut self.lms);

        let prev = |&at: &i32| root[if at == 0 { period } else { index(at) } - 1];
        out.clear();
        if copies == 1 {
            out.extend(self.sa.iter().map(prev));
        } else {
            for at in &self.sa {
                out.extend(core::iter::repeat_n(prev(at), copies));
            }
        }

        let origin = pos((n - start) % n % period);
        let row = self.sa.iter().position(|&at| at == origin).unwrap_or(0);
        (row * copies) as u32
    }
}

/// Start of the lexicographically least rotation of the block `doubled`
/// holds twice, and the length of the Lyndon word it's a power of
/// (Duval's Lyndon factorization).
fn least_rotation(doubled: &[u8]) -> (usize, usize) {
    let n = doubled.len() / 2;
    let (mut i, mut least, mut period) = (0, 0, n);
    while i < n {
        least = i;
        let (mut j, mut k) = (i + 1, i);
        while j < 2 * n {
            if k == i {
                // Nothing matched yet: bytes above the factor's first go by.
                j += first_at_most(&doubled[j..2 * n], doubled[i]);
                if j == 2 * n {
                    break;
                }
            }
            let (matched, next) = (doubled[k], doubled[j]);
            if matched > next {
                break;
            }
            k = if matched < next { i } else { k + 1 };
            j += 1;
        }
        // The factor from `least` runs to the end, its period the root's.
        period = j - k;
        while i <= k {
            i += j - k;
        }
    }
    (least, period)
}

/// Index of the first byte of `s` at most `max`, or `s.len()`: 16 bytes
/// to a step, without a branch per byte.
fn first_at_most(s: &[u8], max: u8) -> usize {
    let mut skipped = 0;
    for chunk in s.as_chunks::<16>().0 {
        if chunk.iter().fold(u8::MAX, |least, &b| least.min(b)) <= max {
            break;
        }
        skipped += 16;
    }
    let rest = &s[skipped..];
    skipped + rest.iter().position(|&b| b <= max).unwrap_or(rest.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;
    use std::vec;

    #[test]
    fn matches_sorted_rotations() {
        let mut rng = rand::rng();
        let mut bwt = Bwt::default();
        let mut out = Vec::new();
        for _ in 0..500 {
            let len = rng.random_range(1..400);
            let alphabet = rng.random_range(1..=4u8);
            let mut block: Vec<u8> = (0..len).map(|_| rng.random_range(0..alphabet)).collect();
            if rng.random_bool(0.3) {
                // Periodic blocks: a short root repeated.
                let root = block[..rng.random_range(1..=len.min(5))].to_vec();
                block = root.repeat(rng.random_range(1..20));
            }
            let n = block.len();
            let row = bwt.transform(&block, &mut out) as usize;

            let mut rows: Vec<usize> = (0..n).collect();
            let rotation = |r: usize| [&block[r..], &block[..r]].concat();
            rows.sort_by_key(|&r| rotation(r));
            let expected: Vec<u8> = rows.iter().map(|&r| block[(r + n - 1) % n]).collect();
            assert_eq!(out, expected, "{block:?}");
            assert_eq!(rotation(rows[row]), block);
        }
        // Equal rotations are interchangeable, so a uniform block works too.
        assert_eq!(bwt.transform(&[7; 9], &mut out), 0);
        assert_eq!(out, vec![7; 9]);
    }
}
