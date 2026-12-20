//! Move-to-front over the bytes a block uses, with runs of the front byte
//! written as RUNA/RUNB digits (bijective base 2, least significant first).

use alloc::vec::Vec;

use crate::tables::{MAX_ALPHA_SIZE, RUNA, RUNB};

pub(super) struct Mtf {
    pub(super) symbols: Vec<u16>,
    pub(super) freq: [u32; MAX_ALPHA_SIZE],
    pub(super) in_use: [bool; 256],
    /// Run symbols, MTF positions 1 to `in_use - 1`, and end-of-block.
    pub(super) alpha_size: usize,
}

impl Mtf {
    pub(super) const fn new() -> Self {
        Self {
            symbols: Vec::new(),
            freq: [0; MAX_ALPHA_SIZE],
            in_use: [false; 256],
            alpha_size: 0,
        }
    }

    #[allow(clippy::cast_possible_truncation)] // positions < 256
    pub(super) fn encode(&mut self, bwt: &[u8]) {
        self.in_use = [false; 256];
        for &byte in bwt {
            self.in_use[usize::from(byte)] = true;
        }
        // Each byte's place in the move-to-front list. Unused bytes sit at
        // 255, past any position a used byte can move from.
        let mut rank = [u8::MAX; 256];
        let mut count = 0;
        for (r, &in_use) in rank.iter_mut().zip(&self.in_use) {
            if in_use {
                *r = count as u8;
                count += 1;
            }
        }
        let eob = count as u16 + 1;
        self.alpha_size = count + 2;

        self.symbols.clear();
        self.freq = [0; MAX_ALPHA_SIZE];
        let mut zeros = 0u32;
        for &byte in bwt {
            let pos = rank[usize::from(byte)];
            if pos == 0 {
                zeros += 1;
                continue;
            }
            self.push_run(zeros);
            zeros = 0;
            // Everything in front moves back one: no search, no branch.
            // `r + (r < pos)` as unsigned min/max, which SSE2 has.
            for r in &mut rank {
                *r = (*r).max(r.wrapping_add(1).min(pos));
            }
            rank[usize::from(byte)] = 0;
            self.push(u16::from(pos) + 1);
        }
        self.push_run(zeros);
        self.push(eob);
    }

    fn push_run(&mut self, mut zeros: u32) {
        while zeros > 0 {
            zeros -= 1;
            self.push(if zeros & 1 == 0 { RUNA } else { RUNB });
            zeros >>= 1;
        }
    }

    fn push(&mut self, sym: u16) {
        self.symbols.push(sym);
        self.freq[usize::from(sym)] += 1;
    }
}
