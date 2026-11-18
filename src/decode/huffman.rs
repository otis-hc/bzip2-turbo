//! Canonical Huffman decoding: one table lookup for codewords of up to
//! [`FAST_BITS`], a search by length for longer ones.

use super::bitreader::BitReader;
use crate::Error;
use crate::tables::{MAX_ALPHA_SIZE, MAX_CODE_LEN};

const FAST_BITS: u32 = 10;
/// Fast entries hold `len << 9 | symbol`; 0 sends the lookup to the search.
const SYM_BITS: u32 = 9;

pub(super) struct Table {
    fast: [u16; 1 << FAST_BITS],
    /// First codeword and symbol count of each length.
    first: [u32; MAX_CODE_LEN + 1],
    count: [u16; MAX_CODE_LEN + 1],
    /// Where each length's symbols start in `sorted`.
    offset: [u16; MAX_CODE_LEN + 1],
    sorted: [u16; MAX_ALPHA_SIZE],
}

impl Table {
    pub(super) const fn new() -> Self {
        Self {
            fast: [0; 1 << FAST_BITS],
            first: [0; MAX_CODE_LEN + 1],
            count: [0; MAX_CODE_LEN + 1],
            offset: [0; MAX_CODE_LEN + 1],
            sorted: [0; MAX_ALPHA_SIZE],
        }
    }

    /// Builds the table for `lens`, each 1 to 20. Incomplete codes are
    /// accepted, as libbzip2 does; their unused codewords fail to decode.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidTables`] if `lens` oversubscribe the code space.
    #[allow(clippy::cast_possible_truncation)] // symbols < 258, codes < 2^20
    pub(super) fn build(&mut self, lens: &[u8]) -> Result<(), Error> {
        self.count = [0; MAX_CODE_LEN + 1];
        for &len in lens {
            self.count[usize::from(len)] += 1;
        }
        let mut kraft = 0u32;
        let mut code = 0u32;
        let mut offset = 0u16;
        for len in 1..=MAX_CODE_LEN {
            code = (code + u32::from(self.count[len - 1])) << 1;
            self.first[len] = code;
            self.offset[len] = offset;
            offset += self.count[len];
            kraft += u32::from(self.count[len]) << (MAX_CODE_LEN - len);
        }
        if kraft > 1 << MAX_CODE_LEN {
            return Err(Error::InvalidTables);
        }

        let mut next = self.offset;
        for (sym, &len) in lens.iter().enumerate() {
            let slot = &mut next[usize::from(len)];
            self.sorted[usize::from(*slot)] = sym as u16;
            *slot += 1;
        }

        self.fast.fill(0);
        for len in 1..=FAST_BITS as usize {
            let start = usize::from(self.offset[len]);
            let syms = &self.sorted[start..start + usize::from(self.count[len])];
            let span = 1 << (FAST_BITS as usize - len);
            for (i, &sym) in syms.iter().enumerate() {
                let code = self.first[len] as usize + i;
                self.fast[code * span..(code + 1) * span].fill((len as u16) << SYM_BITS | sym);
            }
        }
        Ok(())
    }

    /// Decodes one symbol. Needs 20 bits buffered.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidData`] on a codeword the code doesn't assign.
    #[inline]
    pub(super) fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, Error> {
        let entry = self.fast[br.peek(FAST_BITS) as usize];
        if entry != 0 {
            br.consume(u32::from(entry >> SYM_BITS));
            return Ok(entry & ((1 << SYM_BITS) - 1));
        }
        self.decode_long(br)
    }

    #[cold]
    #[allow(clippy::cast_possible_truncation)] // lengths <= 20
    fn decode_long(&self, br: &mut BitReader<'_>) -> Result<u16, Error> {
        for len in FAST_BITS as usize + 1..=MAX_CODE_LEN {
            let index = br.peek(len as u32).wrapping_sub(self.first[len]);
            if index < u32::from(self.count[len]) {
                br.consume(len as u32);
                return Ok(self.sorted[usize::from(self.offset[len]) + index as usize]);
            }
        }
        Err(Error::InvalidData)
    }
}
