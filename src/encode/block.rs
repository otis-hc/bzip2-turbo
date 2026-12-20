//! One block: BWT, MTF/RLE2, Huffman table selection and the bitstream.

use alloc::vec::Vec;

use super::bitwriter::BitWriter;
use super::bwt::Bwt;
use super::huffman::{canonical_codes, huffman_lengths, tuned_lengths};
use super::mtf::Mtf;
use crate::tables::{BLOCK_MAGIC, GROUP_SIZE, MAX_ALPHA_SIZE, MAX_GROUPS};

/// Rounds of assigning groups to tables and rebuilding the tables.
const ITERATIONS: usize = 4;
/// Initial costs inside and outside a table's share of the alphabet.
const LESSER_COST: u8 = 0;
const GREATER_COST: u8 = 15;

type Lens = [[u8; MAX_ALPHA_SIZE]; MAX_GROUPS];
type Rfreq = [[u32; MAX_ALPHA_SIZE]; MAX_GROUPS];

pub(super) struct BlockEncoder {
    bwt: Bwt,
    last: Vec<u8>,
    mtf: Mtf,
    selectors: Vec<u8>,
}

impl BlockEncoder {
    pub(super) fn new() -> Self {
        Self {
            bwt: Bwt::default(),
            last: Vec::new(),
            mtf: Mtf::new(),
            selectors: Vec::new(),
        }
    }

    /// Writes the non-empty RLE1 `block`, whose original bytes have CRC `crc`.
    pub(super) fn write(&mut self, block: &[u8], crc: u32, w: &mut BitWriter<'_>) {
        let orig_ptr = self.bwt.transform(block, &mut self.last);
        self.mtf.encode(&self.last);
        let alpha = self.mtf.alpha_size;

        let mut lens = [[0u8; MAX_ALPHA_SIZE]; MAX_GROUPS];
        let (mut groups, tuned_data) = self.choose_tables(&mut lens);
        let freq = &self.mtf.freq[..alpha];
        if flat_is_smaller(freq, &mut lens, groups, &self.selectors, tuned_data) {
            groups = 2;
            self.selectors.fill(0);
        }

        w.put48(BLOCK_MAGIC);
        w.put(crc, 32);
        w.put(0, 1); // not randomised
        w.put(orig_ptr, 24);
        write_symbol_map(&self.mtf.in_use, w);

        #[allow(clippy::cast_possible_truncation)] // at most 6 and 18002
        {
            w.put(groups as u32, 3);
            w.put(self.selectors.len() as u32, 15);
        }
        for_each_selector_mtf(&self.selectors, |pos| w.put((1 << (pos + 1)) - 2, pos + 1));

        let mut codes = [[0u32; MAX_ALPHA_SIZE]; MAX_GROUPS];
        for (t_lens, t_codes) in lens.iter().zip(&mut codes).take(groups) {
            write_lengths(&t_lens[..alpha], w);
            canonical_codes(&t_lens[..alpha], &mut t_codes[..alpha]);
        }

        for (group, &sel) in self.mtf.symbols.chunks(GROUP_SIZE).zip(&self.selectors) {
            let (lens, codes) = (&lens[usize::from(sel)], &codes[usize::from(sel)]);
            for &sym in group {
                let sym = usize::from(sym);
                w.put(codes[sym], u32::from(lens[sym]));
            }
        }
    }

    /// libbzip2's table selection: split the alphabet into one share per
    /// table by frequency, then repeatedly code each group with its
    /// cheapest table and rebuild every table from the groups it got.
    /// Returns the number of tables and the bits the data takes with them;
    /// `self.selectors` holds each group's table.
    #[allow(clippy::cast_possible_truncation)] // tables < 6
    fn choose_tables(&mut self, lens: &mut Lens) -> (usize, u64) {
        let symbols = &self.mtf.symbols;
        let freq = &self.mtf.freq;
        let alpha = self.mtf.alpha_size;
        let groups = match symbols.len() {
            ..200 => 2,
            200..600 => 3,
            600..1200 => 4,
            1200..2400 => 5,
            _ => 6,
        };

        #[allow(clippy::cast_possible_truncation)] // symbols < 2^21
        let mut remaining = symbols.len() as u32;
        let mut start = 0;
        for part in (1..=groups).rev() {
            let target = remaining / part as u32;
            let (mut end, mut sum) = (start, 0);
            while sum < target && end < alpha {
                sum += freq[end];
                end += 1;
            }
            if end > start + 1 && part != groups && part != 1 && (groups - part) % 2 == 1 {
                end -= 1;
                sum -= freq[end];
            }
            for (v, len) in lens[part - 1][..alpha].iter_mut().enumerate() {
                *len = if (start..end).contains(&v) {
                    LESSER_COST
                } else {
                    GREATER_COST
                };
            }
            start = end;
            remaining -= sum;
        }

        let mut rfreq = [[0u32; MAX_ALPHA_SIZE]; MAX_GROUPS];
        for iteration in 1..=ITERATIONS {
            self.assign_groups(lens, groups, &mut rfreq);
            // Selection settles on Huffman codes; the tables sent also
            // weigh what their lengths cost to send.
            let build = if iteration == ITERATIONS {
                tuned_lengths
            } else {
                huffman_lengths
            };
            for (t_lens, t_freq) in lens.iter_mut().zip(&rfreq).take(groups) {
                build(&t_freq[..alpha], &mut t_lens[..alpha]);
            }
        }
        // The final tables may suit some groups better than their own.
        self.assign_groups(lens, groups, &mut rfreq);
        let bits = lens
            .iter()
            .zip(&rfreq)
            .take(groups)
            .map(|(l, f)| data_bits(&f[..alpha], &l[..alpha]))
            .sum();
        (groups, bits)
    }

    /// Codes each group with the table that takes the fewest bits for it
    /// and its selector, and counts each table's symbols into `rfreq`.
    #[allow(clippy::cast_possible_truncation)] // tables < 6
    fn assign_groups(&mut self, lens: &Lens, groups: usize, rfreq: &mut Rfreq) {
        let alpha = self.mtf.alpha_size;
        // Every table's length for a symbol, side by side, so a group's
        // costs add up as one vector.
        let mut costs = [[0u16; 8]; MAX_ALPHA_SIZE];
        for (v, cost) in costs[..alpha].iter_mut().enumerate() {
            for t in 0..groups {
                cost[t] = u16::from(lens[t][v]);
            }
        }
        *rfreq = [[0u32; MAX_ALPHA_SIZE]; MAX_GROUPS];
        self.selectors.clear();
        let mut order: [u8; MAX_GROUPS] = [0, 1, 2, 3, 4, 5];
        for group in self.mtf.symbols.chunks(GROUP_SIZE) {
            let mut total = [0u16; 8];
            for &sym in group {
                for (sum, &c) in total.iter_mut().zip(&costs[usize::from(sym)]) {
                    *sum += c;
                }
            }
            // A selector costs its place in the move-to-front order, in bits.
            for (pos, &t) in order.iter().enumerate().take(groups) {
                total[usize::from(t)] += pos as u16;
            }
            let best = (0..groups).fold(0, |best, t| if total[t] < total[best] { t } else { best });
            let pos = order
                .iter()
                .position(|&t| usize::from(t) == best)
                .unwrap_or(0);
            order[..=pos].rotate_right(1);
            self.selectors.push(best as u8);
            for &sym in group {
                rfreq[best][usize::from(sym)] += 1;
            }
        }
    }
}

/// Replaces `lens` with two copies of a flat code if that's smaller than
/// the tuned tables' `tuned_data` bits and their overhead. Long flat
/// codewords go to rare symbols, so at most 1 symbol in 64 takes 9 bits:
/// this bounds every block at about a byte per symbol.
#[allow(clippy::cast_possible_truncation)] // alphabet <= 258
fn flat_is_smaller(
    freq: &[u32],
    lens: &mut Lens,
    groups: usize,
    selectors: &[u8],
    tuned_data: u64,
) -> bool {
    let alpha = freq.len();
    let tuned = tuned_data
        + selector_bits(selectors)
        + lens
            .iter()
            .take(groups)
            .map(|l| length_bits(&l[..alpha]))
            .sum::<u64>();

    let mut by_freq: [u16; MAX_ALPHA_SIZE] = core::array::from_fn(|i| i as u16);
    let by_freq = &mut by_freq[..alpha];
    by_freq.sort_unstable_by_key(|&v| core::cmp::Reverse(freq[usize::from(v)]));
    let bits = usize::BITS - (alpha - 1).leading_zeros();
    let short = (1 << bits) - alpha;
    let mut flat = [0u8; MAX_ALPHA_SIZE];
    for (rank, &v) in by_freq.iter().enumerate() {
        flat[usize::from(v)] = (bits - u32::from(rank < short)) as u8;
    }
    let flat_bits =
        2 * length_bits(&flat[..alpha]) + selectors.len() as u64 + data_bits(freq, &flat[..alpha]);
    if flat_bits >= tuned {
        return false;
    }
    lens[0] = flat;
    lens[1] = flat;
    true
}

fn data_bits(freq: &[u32], lens: &[u8]) -> u64 {
    freq.iter()
        .zip(lens)
        .map(|(&f, &l)| u64::from(f) * u64::from(l))
        .sum()
}

/// Bits of the unary-coded MTF positions of `selectors`.
fn selector_bits(selectors: &[u8]) -> u64 {
    let mut bits = 0;
    for_each_selector_mtf(selectors, |pos| bits += u64::from(pos) + 1);
    bits
}

/// Calls `f` with each selector's position in a move-to-front list.
fn for_each_selector_mtf(selectors: &[u8], mut f: impl FnMut(u32)) {
    let mut order: [u8; MAX_GROUPS] = [0, 1, 2, 3, 4, 5];
    for &sel in selectors {
        let pos = order.iter().position(|&t| t == sel).unwrap_or(0);
        order[..=pos].rotate_right(1);
        #[allow(clippy::cast_possible_truncation)] // < 6
        f(pos as u32);
    }
}

/// Bits [`write_lengths`] takes for `lens`.
fn length_bits(lens: &[u8]) -> u64 {
    let mut curr = lens[0];
    let mut bits = 5;
    for &len in lens {
        bits += 2 * u64::from(curr.abs_diff(len)) + 1;
        curr = len;
    }
    bits
}

/// A starting length, then each symbol's as steps of +1 (`10`) and -1
/// (`11`) from the previous one, ended by `0`.
fn write_lengths(lens: &[u8], w: &mut BitWriter<'_>) {
    let mut curr = lens[0];
    w.put(u32::from(curr), 5);
    for &len in lens {
        while curr < len {
            w.put(0b10, 2);
            curr += 1;
        }
        while curr > len {
            w.put(0b11, 2);
            curr -= 1;
        }
        w.put(0, 1);
    }
}

/// Which of the 16 ranges of 16 bytes are used, then which bytes of each.
fn write_symbol_map(in_use: &[bool; 256], w: &mut BitWriter<'_>) {
    let ranges = in_use.as_chunks::<16>().0;
    let bits = |flags: &mut dyn Iterator<Item = bool>| {
        flags.fold(0u32, |acc, used| (acc << 1) | u32::from(used))
    };
    w.put(bits(&mut ranges.iter().map(|r| r.contains(&true))), 16);
    for range in ranges.iter().filter(|r| r.contains(&true)) {
        w.put(bits(&mut range.iter().copied()), 16);
    }
}
