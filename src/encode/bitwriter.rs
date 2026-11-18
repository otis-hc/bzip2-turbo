//! MSB-first bit output.

use alloc::vec::Vec;

pub(super) struct BitWriter<'a> {
    out: &'a mut Vec<u8>,
    /// Queued bits, from the top down.
    bitbuf: u64,
    bitcount: u32,
}

impl<'a> BitWriter<'a> {
    pub(super) const fn new(out: &'a mut Vec<u8>) -> Self {
        Self::resume(out, (0, 0))
    }

    /// Goes on after the bits [`suspend`](Self::suspend) returned.
    pub(super) const fn resume(out: &'a mut Vec<u8>, (bitbuf, bitcount): (u64, u32)) -> Self {
        Self {
            out,
            bitbuf,
            bitcount,
        }
    }

    /// Writes the low `n` bits of `bits` (at most 32), which has no bits above them.
    #[inline]
    pub(super) fn put(&mut self, bits: u32, n: u32) {
        debug_assert!(n <= 32 && u64::from(bits) >> n == 0);
        if n == 0 {
            return;
        }
        self.bitbuf |= u64::from(bits) << (64 - self.bitcount - n);
        self.bitcount += n;
        if self.bitcount >= 32 {
            #[allow(clippy::cast_possible_truncation)] // the top half
            self.out
                .extend_from_slice(&((self.bitbuf >> 32) as u32).to_be_bytes());
            self.bitbuf <<= 32;
            self.bitcount -= 32;
        }
    }

    /// Writes the low 48 bits of `bits`.
    #[allow(clippy::cast_possible_truncation)] // split into 16 and 32 bits
    pub(super) fn put48(&mut self, bits: u64) {
        self.put((bits >> 32) as u32 & 0xFFFF, 16);
        self.put(bits as u32, 32);
    }

    /// Writes the whole bytes queued and returns the bits after them.
    pub(super) fn suspend(self) -> (u64, u32) {
        let bytes = self.bitcount / 8;
        self.out
            .extend_from_slice(&self.bitbuf.to_be_bytes()[..bytes as usize]);
        (self.bitbuf << (bytes * 8), self.bitcount % 8)
    }

    /// Pads with zero bits to a byte boundary and writes what's queued.
    pub(super) fn finish(self) {
        let bytes = self.bitcount.div_ceil(8) as usize;
        self.out
            .extend_from_slice(&self.bitbuf.to_be_bytes()[..bytes]);
    }
}
