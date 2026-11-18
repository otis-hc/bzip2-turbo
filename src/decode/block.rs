//! One block: tables, Huffman and MTF/RLE2 decoding, and the inverse BWT.
//!
//! Decoding is resumable: [`BlockDecoder::decode`] goes as far as its input
//! does and picks up there on the next call. Each step either checks that
//! its input is all there first or saves the reader and its own state to
//! roll back to, so no step is ever left half done.

use alloc::vec::Vec;

use super::bitreader::BitReader;
use super::huffman::Table;
use crate::Error;
use crate::tables::{
    GROUP_SIZE, MAX_ALPHA_SIZE, MAX_CODE_LEN, MAX_GROUPS, MAX_SELECTORS, MIN_GROUPS, RAND_NUMS,
    RUNA, RUNB,
};

/// RUNA/RUNB digits past this many would describe a run longer than any
/// block.
const MAX_RUN_DIGITS: u32 = 21;
/// The most bits one group of symbols takes.
const GROUP_BITS: usize = GROUP_SIZE * MAX_CODE_LEN;

/// The fields before the selectors.
#[derive(Clone, Copy)]
struct Header {
    randomised: bool,
    orig_ptr: usize,
    /// The bytes the block uses, in order.
    used: [u8; 256],
    in_use: usize,
    groups: usize,
    selectors: usize,
}

/// Where decoding stands within a block.
#[derive(Clone, Copy)]
enum Part {
    Header,
    Selectors {
        order: [u8; MAX_GROUPS],
        read: usize,
    },
    /// `curr` is 0 until the table's starting length is read.
    Lengths {
        table: usize,
        sym: usize,
        curr: u32,
    },
    Symbols,
}

/// Progress through the Huffman-coded symbols, one group at a time.
#[derive(Clone)]
struct Symbols {
    group: usize,
    len: usize,
    run: usize,
    digits: u32,
    order: [u8; 256],
}

pub(super) struct BlockDecoder {
    tables: [Table; MAX_GROUPS],
    selectors: Vec<u8>,
    lens: [u8; MAX_ALPHA_SIZE],
    header: Header,
    part: Part,
    symbols: Symbols,
    /// The last column, then `(next row << 8) | byte` walking forwards.
    tt: Vec<u32>,
    /// `(previous row << 8) | byte`, walking backwards.
    lf: Vec<u32>,
}

impl BlockDecoder {
    pub(super) fn new() -> Self {
        Self {
            tables: core::array::from_fn(|_| Table::new()),
            selectors: Vec::new(),
            lens: [0; MAX_ALPHA_SIZE],
            header: Header {
                randomised: false,
                orig_ptr: 0,
                used: [0; 256],
                in_use: 0,
                groups: 0,
                selectors: 0,
            },
            part: Part::Header,
            symbols: Symbols {
                group: 0,
                len: 0,
                run: 0,
                digits: 0,
                order: [0; 256],
            },
            tt: Vec::new(),
            lf: Vec::new(),
        }
    }

    /// Starts on a block, just after its magic and CRC.
    pub(super) const fn start(&mut self) {
        self.part = Part::Header;
    }

    /// Decodes the block into `out`, the RLE1 stream, of at most `max_len`
    /// bytes. Returns `false` if the input ran out first: `br` is then
    /// where to resume from, with more input.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidTables`] or [`Error::InvalidData`] for a malformed
    /// block.
    pub(super) fn decode(
        &mut self,
        br: &mut BitReader<'_>,
        max_len: usize,
        out: &mut Vec<u8>,
    ) -> Result<bool, Error> {
        loop {
            match self.part {
                Part::Header => {
                    let saved = *br;
                    let header = read_header(br);
                    if br.overran() {
                        *br = saved;
                        return Ok(false);
                    }
                    self.header = header?;
                    self.selectors.clear();
                    self.part = Part::Selectors {
                        order: [0, 1, 2, 3, 4, 5],
                        read: 0,
                    };
                }
                Part::Selectors { order, read } => {
                    if !self.read_selectors(br, order, read)? {
                        return Ok(false);
                    }
                    self.part = Part::Lengths {
                        table: 0,
                        sym: 0,
                        curr: 0,
                    };
                }
                Part::Lengths { table, sym, curr } => {
                    if !self.read_lengths(br, table, sym, curr)? {
                        return Ok(false);
                    }
                    let in_use = self.header.in_use;
                    self.symbols.group = 0;
                    self.symbols.len = 0;
                    (self.symbols.run, self.symbols.digits) = (0, 0);
                    self.symbols.order[..in_use].copy_from_slice(&self.header.used[..in_use]);
                    self.tt.clear();
                    self.tt.resize(max_len, 0);
                    self.part = Part::Symbols;
                }
                Part::Symbols => {
                    if !self.decode_symbols(br)? {
                        return Ok(false);
                    }
                    let (orig_ptr, len) = (self.header.orig_ptr, self.symbols.len);
                    if orig_ptr >= len {
                        return Err(Error::InvalidData);
                    }
                    self.inverse_bwt(orig_ptr, len, out);
                    if self.header.randomised {
                        derandomise(out);
                    }
                    return Ok(true);
                }
            }
        }
    }

    /// Reads the MTF-coded selectors, keeping the first [`MAX_SELECTORS`]
    /// as libbzip2 does. Each takes at most [`MAX_GROUPS`] bits, and tables
    /// always follow, so it waits for that many.
    fn read_selectors(
        &mut self,
        br: &mut BitReader<'_>,
        mut order: [u8; MAX_GROUPS],
        mut read: usize,
    ) -> Result<bool, Error> {
        let groups = self.header.groups;
        while read < self.header.selectors {
            if br.bits_left() < MAX_GROUPS {
                self.part = Part::Selectors { order, read };
                return Ok(false);
            }
            let mut pos = 0;
            while br.bit() {
                pos += 1;
                if pos >= groups {
                    return Err(Error::InvalidTables);
                }
            }
            if read < MAX_SELECTORS {
                order[..=pos].rotate_right(1);
                self.selectors.push(order[0]);
            }
            read += 1;
        }
        Ok(true)
    }

    /// Reads each table's delta-coded lengths, which must stay within 1 to
    /// 20 throughout, and builds it. A length can take any number of
    /// steps, so this resumes between any two of them.
    #[allow(clippy::cast_possible_truncation)] // lengths 1..=20
    fn read_lengths(
        &mut self,
        br: &mut BitReader<'_>,
        mut table: usize,
        mut sym: usize,
        mut curr: u32,
    ) -> Result<bool, Error> {
        let alpha = self.header.in_use + 2;
        while table < self.header.groups {
            if curr == 0 {
                if br.bits_left() < 5 {
                    self.part = Part::Lengths { table, sym, curr };
                    return Ok(false);
                }
                curr = br.bits(5);
            }
            while sym < alpha {
                if !(1..=MAX_CODE_LEN as u32).contains(&curr) {
                    return Err(Error::InvalidTables);
                }
                if br.bits_left() < 2 {
                    self.part = Part::Lengths { table, sym, curr };
                    return Ok(false);
                }
                if !br.bit() {
                    self.lens[sym] = curr as u8;
                    sym += 1;
                } else if br.bit() {
                    curr -= 1;
                } else {
                    curr += 1;
                }
            }
            self.tables[table].build(&self.lens[..alpha])?;
            (table, sym, curr) = (table + 1, 0, 0);
        }
        Ok(true)
    }

    /// Huffman-decodes the MTF/RLE2 symbols into `self.tt`, a group at a
    /// time. A group near the end of the input may not be all there, so
    /// it's tried from a saved state.
    fn decode_symbols(&mut self, br: &mut BitReader<'_>) -> Result<bool, Error> {
        #[allow(clippy::cast_possible_truncation)] // < 258
        let eob = self.header.in_use as u16 + 1;
        // Kept local through the hot loop, and stored back on the way out.
        let mut symbols = self.symbols.clone();
        while let Some(&sel) = self.selectors.get(symbols.group) {
            let table = &self.tables[usize::from(sel)];
            let saved = (br.bits_left() < GROUP_BITS).then(|| (*br, symbols.clone()));
            let done = symbols.decode_group(br, table, &mut self.tt, eob);
            if let Some((br_saved, symbols_saved)) = saved
                && br.overran()
            {
                *br = br_saved;
                self.symbols = symbols_saved;
                return Ok(false);
            }
            if done? {
                self.symbols = symbols;
                return Ok(true);
            }
        }
        // The selectors ran out before end-of-block.
        Err(Error::InvalidData)
    }

    /// Undoes the BWT of the `len`-byte last column in `self.tt`, whose
    /// first row is `orig_ptr`, into `out`.
    ///
    /// The walk is a chain of dependent loads over megabytes, so it runs
    /// two at once: forwards from the start of the block, and backwards
    /// (by the LF mapping) from its end.
    #[allow(clippy::cast_possible_truncation)] // rows < 2^24, bytes in the low 8 bits
    fn inverse_bwt(&mut self, orig_ptr: usize, len: usize, out: &mut Vec<u8>) {
        let tt = &mut self.tt[..len];
        let mut counts = [0u32; 256];
        for &entry in tt.iter() {
            counts[entry as usize & 0xFF] += 1;
        }
        let mut next = [0u32; 256];
        let mut sum = 0;
        for (slot, &count) in next.iter_mut().zip(&counts) {
            *slot = sum;
            sum += count;
        }

        self.lf.clear();
        self.lf.resize(len, 0);
        let lf = &mut self.lf[..];
        for i in 0..len {
            let byte = tt[i] & 0xFF;
            let row = next[byte as usize];
            next[byte as usize] += 1;
            tt[row as usize] |= (i as u32) << 8;
            lf[i] = (row << 8) | byte;
        }

        out.clear();
        out.resize(len, 0);
        let half = len / 2;
        let (front, back) = out.split_at_mut(half);
        let mut fwd = tt[orig_ptr] >> 8;
        let mut bwd = orig_ptr as u32;
        let mut back = back.iter_mut().rev();
        for (f, b) in front.iter_mut().zip(back.by_ref()) {
            let e = tt[fwd as usize];
            *f = e as u8;
            fwd = e >> 8;
            let e = lf[bwd as usize];
            *b = e as u8;
            bwd = e >> 8;
        }
        // An odd length leaves one byte for the backward walk.
        for b in back {
            *b = lf[bwd as usize] as u8;
        }
    }
}

impl Symbols {
    /// Decodes the next group of symbols into `tt`. Returns whether it
    /// ended the block. Needs 20 bits buffered per symbol, so it reads
    /// zeros past the end of the input; the caller checks for that.
    #[inline]
    #[allow(clippy::cast_possible_truncation)] // MTF positions < 256
    fn decode_group(
        &mut self,
        br: &mut BitReader<'_>,
        table: &Table,
        tt: &mut [u32],
        eob: u16,
    ) -> Result<bool, Error> {
        let (mut len, mut run, mut digits) = (self.len, self.run, self.digits);
        let mut done = false;
        for _ in 0..GROUP_SIZE {
            br.refill();
            let sym = table.decode(br)?;
            if sym <= RUNB {
                if digits >= MAX_RUN_DIGITS {
                    return Err(Error::InvalidData);
                }
                run += usize::from(sym - RUNA + 1) << digits;
                digits += 1;
                continue;
            }
            if run > 0 {
                let byte = self.order[0];
                let dst = tt.get_mut(len..len + run).ok_or(Error::InvalidData)?;
                dst.fill(u32::from(byte));
                len += run;
                (run, digits) = (0, 0);
            }
            if sym == eob {
                done = true;
                break;
            }
            // `sym < eob`, so the position is a used one.
            let pos = usize::from(sym - 1);
            let byte = self.order[pos];
            self.order.copy_within(0..pos, 1);
            self.order[0] = byte;
            *tt.get_mut(len).ok_or(Error::InvalidData)? = u32::from(byte);
            len += 1;
        }
        (self.len, self.run, self.digits) = (len, run, digits);
        self.group += 1;
        Ok(done)
    }
}

/// Reads the fields before the selectors.
#[allow(clippy::cast_possible_truncation)] // 1..=6
fn read_header(br: &mut BitReader<'_>) -> Result<Header, Error> {
    let randomised = br.bit();
    let orig_ptr = br.bits(24) as usize;
    let mut used = [0u8; 256];
    let in_use = read_symbol_map(br, &mut used)?;
    let groups = br.bits(3) as usize;
    if !(MIN_GROUPS..=MAX_GROUPS).contains(&groups) {
        return Err(Error::InvalidTables);
    }
    let selectors = br.bits(15) as usize;
    if selectors == 0 {
        return Err(Error::InvalidTables);
    }
    Ok(Header {
        randomised,
        orig_ptr,
        used,
        in_use,
        groups,
        selectors,
    })
}

/// Reads the 16-bit map of used ranges, then each used range's map, into
/// `used`, the used bytes in order. Returns how many there are.
fn read_symbol_map(br: &mut BitReader<'_>, used: &mut [u8; 256]) -> Result<usize, Error> {
    let ranges = br.bits(16);
    let mut count = 0;
    for range in 0..16u8 {
        if ranges & (0x8000 >> range) == 0 {
            continue;
        }
        let bytes = br.bits(16);
        for j in 0..16u8 {
            if bytes & (0x8000 >> j) != 0 {
                used[count] = range * 16 + j;
                count += 1;
            }
        }
    }
    if count == 0 {
        return Err(Error::InvalidTables);
    }
    Ok(count)
}

/// Undoes bzip2 0.9.0's randomisation: flips the low bit of bytes spaced
/// by [`RAND_NUMS`].
pub(super) fn derandomise(block: &mut [u8]) {
    let mut pos = 0;
    for &gap in RAND_NUMS.iter().cycle() {
        // libbzip2 counts down from each gap and flips the byte at which
        // the count reaches 1, one before the next gap starts.
        pos += usize::from(gap);
        match block.get_mut(pos - 2) {
            Some(byte) => *byte ^= 1,
            None => break,
        }
    }
}
