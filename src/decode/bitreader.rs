//! MSB-first bit input through a 64-bit buffer.
//!
//! A refill loads 8 bytes at once and keeps only whole bytes' worth of
//! bits (libdeflate's branchless refill, mirrored): the bits below them are
//! the stream's own next bits, which the next refill writes again. Past the
//! end of the input, zero bytes are read and counted, so running out is
//! checked per step rather than per read.
//!
//! The reader is `Copy`: a decoding step that may run out of input saves
//! it first and restores it to retry once more input is in.

#[derive(Clone, Copy)]
pub(super) struct BitReader<'a> {
    data: &'a [u8],
    /// Next byte to load; may pass `data.len()` by the zero bytes read.
    pos: usize,
    /// Valid bits, from the top down.
    bitbuf: u64,
    bitcount: u32,
}

impl<'a> BitReader<'a> {
    pub(super) const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bitbuf: 0,
            bitcount: 0,
        }
    }

    /// A reader of `data` from bit `bit` of its first byte.
    pub(super) fn at(data: &'a [u8], bit: u32) -> Self {
        let mut br = Self::new(data);
        if bit > 0 {
            br.bits(bit);
        }
        br
    }

    /// Ensures at least 56 bits are buffered.
    #[inline]
    pub(super) fn refill(&mut self) {
        if let Some(&bytes) = self.data.get(self.pos..).and_then(|d| d.first_chunk::<8>()) {
            self.bitbuf |= u64::from_be_bytes(bytes) >> self.bitcount;
            self.pos += (63 - self.bitcount as usize) >> 3;
            self.bitcount |= 0x38; // 56 + bitcount % 8
        } else {
            self.refill_slow();
        }
    }

    #[cold]
    fn refill_slow(&mut self) {
        while self.bitcount < 56 {
            let byte = self.data.get(self.pos).copied().unwrap_or(0);
            self.bitbuf |= u64::from(byte) << (56 - self.bitcount);
            self.pos += 1;
            self.bitcount += 8;
        }
    }

    /// The next `n` bits (at most 32), not consumed. Needs `n` bits buffered.
    #[inline]
    pub(super) const fn peek(&self, n: u32) -> u32 {
        debug_assert!(n >= 1 && n <= 32 && n <= self.bitcount);
        #[allow(clippy::cast_possible_truncation)] // the top `n` <= 32 bits
        let bits = (self.bitbuf >> (64 - n)) as u32;
        bits
    }

    /// Drops `n` bits (fewer than 64). Needs `n` bits buffered.
    #[inline]
    pub(super) const fn consume(&mut self, n: u32) {
        debug_assert!(n <= self.bitcount);
        self.bitbuf <<= n;
        self.bitcount -= n;
    }

    /// Reads `n` bits, 1 to 32.
    #[inline]
    pub(super) fn bits(&mut self, n: u32) -> u32 {
        if self.bitcount < n {
            self.refill();
        }
        let bits = self.peek(n);
        self.consume(n);
        bits
    }

    pub(super) fn bit(&mut self) -> bool {
        self.bits(1) == 1
    }

    /// Skips to the next byte boundary.
    pub(super) const fn align(&mut self) {
        // Loads are whole bytes, so the buffered bits past a boundary are
        // exactly the ones before it.
        self.consume(self.bitcount % 8);
    }

    /// Bits consumed so far.
    pub(super) const fn position(&self) -> u64 {
        self.pos as u64 * 8 - self.bitcount as u64
    }

    /// Bits of the input. 64-bit, as 512 MiB has 2^32 of them.
    const fn len(&self) -> u64 {
        self.data.len() as u64 * 8
    }

    /// Bits of the input not yet consumed.
    pub(super) const fn bits_left(&self) -> u64 {
        self.len().saturating_sub(self.position())
    }

    /// Whether more bits were consumed than the input has.
    pub(super) const fn overran(&self) -> bool {
        self.position() > self.len()
    }
}
