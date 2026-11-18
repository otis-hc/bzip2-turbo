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
        let mut seq = [0u8; 256];
        let mut order = [0u8; 256];
        let mut used = 0;
        for (byte, &in_use) in self.in_use.iter().enumerate() {
            if in_use {
                seq[byte] = used as u8;
                order[used] = used as u8;
                used += 1;
            }
        }
        let eob = used as u16 + 1;
        self.alpha_size = used + 2;

        self.symbols.clear();
        self.freq = [0; MAX_ALPHA_SIZE];
        let mut zeros = 0u32;
        for &byte in bwt {
            let s = seq[usize::from(byte)];
            if order[0] == s {
                zeros += 1;
                continue;
            }
            self.push_run(zeros);
            zeros = 0;
            // Search and shift at once; `s` is in `order`, not at its front.
            let mut carry = order[0];
            let mut pos = 0;
            loop {
                pos += 1;
                let next = core::mem::replace(&mut order[pos], carry);
                if next == s {
                    break;
                }
                carry = next;
            }
            order[0] = s;
            self.push(pos as u16 + 1);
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
