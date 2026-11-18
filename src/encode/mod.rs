//! bzip2 encoding.

mod bitwriter;
mod block;
mod bwt;
mod huffman;
mod mtf;
mod rle;
mod sais;
mod stream;

use alloc::vec::Vec;

use crate::Error;
use crate::crc::{Crc, combine};
use crate::tables::{END_MAGIC, STREAM_MAGIC, max_block_len};
use bitwriter::BitWriter;
use block::BlockEncoder;
pub use stream::CompressStream;

/// A compression level: the block size, in units of 100 000 bytes.
///
/// Larger blocks give the BWT more context, so compress better, at the cost
/// of memory (about 13 bytes per byte of block to compress, 9 to
/// decompress) and a little speed.
///
/// # Example
///
/// ```rust
/// use bzip2_turbo_rs::Level;
///
/// assert_eq!(Level::new(9), Some(Level::BEST));
/// assert_eq!(Level::new(10), None);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Level(u8);

impl Level {
    /// 100 kB blocks.
    pub const FASTEST: Self = Self(1);
    /// 900 kB blocks, as the `bzip2` tool's default.
    pub const DEFAULT: Self = Self(9);
    /// 900 kB blocks.
    pub const BEST: Self = Self(9);

    /// The level `level`, or `None` outside 1 to 9.
    #[must_use]
    pub const fn new(level: u8) -> Option<Self> {
        if matches!(level, 1..=9) {
            Some(Self(level))
        } else {
            None
        }
    }

    /// The level as a number from 1 to 9.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

impl Default for Level {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The most bytes compressing `len` bytes can produce, at any level.
///
/// The first run-length stage can grow a block by a quarter before the BWT,
/// and the encoder falls back to flat Huffman codes whenever they're
/// smaller, so this bound holds for every input. Typical output is a
/// fraction of the input.
#[must_use]
pub const fn compress_bound(len: usize) -> usize {
    len + len / 4 + len / 64 + 512
}

/// A reusable bzip2 encoder.
///
/// Holds the block buffers and suffix-sorting workspace (about 13 bytes
/// per byte of block, 12 MB at level 9), so one compressor can be kept and
/// reused instead of allocating per input.
///
/// # Example
///
/// ```rust
/// use bzip2_turbo_rs::{Compressor, Level, decompress};
///
/// let mut compressor = Compressor::new(Level::FASTEST);
/// let compressed = compressor.compress(b"turbo turbo turbo");
/// assert_eq!(decompress(&compressed).unwrap(), b"turbo turbo turbo");
/// ```
pub struct Compressor {
    level: Level,
    rle: Vec<u8>,
    block: BlockEncoder,
    scratch: Vec<u8>,
}

impl core::fmt::Debug for Compressor {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Compressor")
            .field("level", &self.level)
            .finish_non_exhaustive()
    }
}

impl Compressor {
    /// Creates an encoder for `level`.
    #[must_use]
    pub fn new(level: Level) -> Self {
        Self {
            level,
            rle: Vec::new(),
            block: BlockEncoder::new(),
            scratch: Vec::new(),
        }
    }

    /// Compresses `input` as one bzip2 stream into a new `Vec`.
    #[must_use]
    pub fn compress(&mut self, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len() / 4 + 64);
        self.compress_to(input, &mut out);
        out
    }

    /// Compresses `input` as one bzip2 stream into `out`, returning the
    /// number of bytes written. A buffer of
    /// [`compress_bound(input.len())`](compress_bound) bytes always fits.
    ///
    /// # Errors
    ///
    /// [`Error::BufferTooSmall`] if the stream doesn't fit in `out`.
    pub fn compress_into(&mut self, input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let mut stream = core::mem::take(&mut self.scratch);
        stream.clear();
        self.compress_to(input, &mut stream);
        let len = stream.len();
        let fits = out.get_mut(..len).map(|dst| dst.copy_from_slice(&stream));
        self.scratch = stream;
        fits.map(|()| len).ok_or(Error::BufferTooSmall)
    }

    fn compress_to(&mut self, input: &[u8], out: &mut Vec<u8>) {
        self.write_header(out);
        let mut w = BitWriter::new(out);
        let max = self.max_block();
        let mut combined = 0;
        let mut rest = input;
        while !rest.is_empty() {
            self.rle.clear();
            let used = rle::fill_block(rest, &mut self.rle, max, false);
            let mut crc = Crc::new();
            crc.update(&rest[..used]);
            combined = combine(combined, self.write_block(crc, &mut w));
            rest = &rest[used..];
        }
        write_end(w, combined);
    }

    fn write_header(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&STREAM_MAGIC);
        out.push(b'0' + self.level.0);
    }

    /// The most bytes a block may hold after RLE1. libbzip2 leaves this
    /// much room, and some decoders rely on it.
    const fn max_block(&self) -> usize {
        max_block_len(self.level.0) - 19
    }

    /// Writes the block in `self.rle`, whose input had CRC `crc`, and
    /// returns the block's CRC.
    fn write_block(&mut self, crc: Crc, w: &mut BitWriter<'_>) -> u32 {
        let crc = crc.finish();
        self.block.write(&self.rle, crc, w);
        crc
    }
}

/// Ends the stream with its combined CRC.
fn write_end(mut w: BitWriter<'_>, combined: u32) {
    w.put48(END_MAGIC);
    w.put(combined, 32);
    w.finish();
}
