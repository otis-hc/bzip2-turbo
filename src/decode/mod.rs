//! bzip2 decoding.
//!
//! One resumable state machine, [`Decompressor::run`], decodes from
//! whatever input it has into whatever output room it has. The
//! whole-buffer methods run it once over all the input; [`DecompressStream`]
//! runs it over input in pieces.

mod bitreader;
mod block;
mod huffman;
mod ibwt;
mod mtf;
mod rle;
mod stream;

use alloc::vec::Vec;

use crate::Error;
use crate::crc::{Crc, combine};
use crate::tables::{BLOCK_MAGIC, END_MAGIC, STREAM_MAGIC, max_block_len};
use bitreader::BitReader;
use block::BlockDecoder;
use rle::Rle1Decoder;
pub use stream::DecompressStream;

/// The least and most output [`Decompressor::decompress`] makes room for by
/// the size of its input, which may not be a valid stream.
const MIN_GROWTH: usize = 1 << 16;
const MAX_GUESS: usize = 1 << 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// `next` is set for a stream after the first, where anything but a
    /// stream header is [`Error::TrailingData`].
    StreamHeader {
        next: bool,
    },
    BlockHeader,
    Block,
    Output,
    End,
}

/// Why [`Decompressor::run`] returned.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    NeedInput,
    OutputFull,
    /// Every stream in the input is complete and written out.
    StreamEnd,
}

/// A reusable bzip2 decoder.
///
/// Holds the Huffman tables and the inverse BWT's arrays (about 6 bytes
/// per byte of block), so one decoder can be kept and reused instead of
/// allocating per stream.
///
/// # Example
///
/// ```rust
/// use bzip2_turbo_rs::{Decompressor, Level, compress};
///
/// let compressed = compress(b"turbo turbo turbo", Level::DEFAULT);
/// let mut decompressor = Decompressor::new();
/// assert_eq!(decompressor.decompress(&compressed).unwrap(), b"turbo turbo turbo");
/// ```
pub struct Decompressor {
    block: BlockDecoder,
    /// The decoded block, before RLE1 is undone.
    rle: Vec<u8>,
    expander: Rle1Decoder,
    stage: Stage,
    max_len: usize,
    /// The CRC the current block's header gives, and that of its output.
    block_crc: u32,
    crc: Crc,
    combined: u32,
}

impl core::fmt::Debug for Decompressor {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Decompressor").finish_non_exhaustive()
    }
}

impl Default for Decompressor {
    fn default() -> Self {
        Self::new()
    }
}

impl Decompressor {
    /// Creates a decoder.
    #[must_use]
    pub fn new() -> Self {
        Self {
            block: BlockDecoder::new(),
            rle: Vec::new(),
            expander: Rle1Decoder::new(),
            stage: Stage::StreamHeader { next: false },
            max_len: 0,
            block_crc: 0,
            crc: Crc::new(),
            combined: 0,
        }
    }

    /// Decompresses one or more concatenated bzip2 streams into a new `Vec`.
    ///
    /// The output grows as needed, and a block can expand up to ~46 MB
    /// whatever its compressed size. Use
    /// [`decompress_into`](Self::decompress_into) to cap it.
    ///
    /// # Errors
    ///
    /// Any [`Error`] except [`Error::BufferTooSmall`] if `input` isn't a
    /// sequence of valid streams with nothing after them.
    pub fn decompress(&mut self, input: &[u8]) -> Result<Vec<u8>, Error> {
        self.reset();
        let mut br = BitReader::new(input);
        let guess = input.len().saturating_mul(4).clamp(MIN_GROWTH, MAX_GUESS);
        let mut out = Vec::new();
        let mut len = 0;
        loop {
            // The first pass has no room, so nothing is allocated for the
            // output until a block has decoded.
            let (written, stop) = self.run(&mut br, &mut out[len..])?;
            len += written;
            match stop {
                Stop::StreamEnd => {
                    out.truncate(len);
                    return Ok(out);
                }
                Stop::NeedInput => return Err(Error::UnexpectedEof),
                Stop::OutputFull => out.resize(len.saturating_add(len.max(guess)), 0),
            }
        }
    }

    /// Decompresses one or more concatenated bzip2 streams into `out`,
    /// returning the number of bytes written. Bytes of `out` past that are
    /// unspecified.
    ///
    /// # Errors
    ///
    /// [`Error::BufferTooSmall`] if the output doesn't fit in `out`, or any
    /// other [`Error`] as for [`decompress`](Self::decompress).
    pub fn decompress_into(&mut self, input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        self.reset();
        match self.run(&mut BitReader::new(input), out)? {
            (written, Stop::StreamEnd) => Ok(written),
            (_, Stop::NeedInput) => Err(Error::UnexpectedEof),
            (_, Stop::OutputFull) => Err(Error::BufferTooSmall),
        }
    }

    const fn reset(&mut self) {
        self.stage = Stage::StreamHeader { next: false };
    }

    /// Decodes from `br` into `out` until the input runs out, `out` is full
    /// with more to write, or every stream in the input is complete.
    /// Returns how many bytes it wrote. On [`Stop::NeedInput`], `br` is
    /// where to resume from once there's more input.
    fn run(&mut self, br: &mut BitReader<'_>, out: &mut [u8]) -> Result<(usize, Stop), Error> {
        let mut written = 0;
        loop {
            match self.stage {
                Stage::StreamHeader { next } => {
                    let saved = *br;
                    let Some(level) = read_stream_header(br, next)? else {
                        *br = saved;
                        return Ok((written, Stop::NeedInput));
                    };
                    self.max_len = max_block_len(level);
                    self.combined = 0;
                    self.stage = Stage::BlockHeader;
                }
                Stage::BlockHeader => {
                    if br.bits_left() < 80 {
                        return Ok((written, Stop::NeedInput));
                    }
                    let magic = (u64::from(br.bits(24)) << 24) | u64::from(br.bits(24));
                    let crc = br.bits(32);
                    match magic {
                        BLOCK_MAGIC => {
                            self.block_crc = crc;
                            self.block.start();
                            self.stage = Stage::Block;
                        }
                        END_MAGIC if crc == self.combined => {
                            br.align();
                            self.stage = Stage::End;
                        }
                        END_MAGIC => return Err(Error::ChecksumMismatch),
                        _ => return Err(Error::InvalidMagic),
                    }
                }
                Stage::Block => {
                    if !self.block.decode(br, self.max_len, &mut self.rle)? {
                        return Ok((written, Stop::NeedInput));
                    }
                    self.expander.start(&self.rle);
                    self.crc = Crc::new();
                    self.stage = Stage::Output;
                }
                Stage::Output => {
                    let dst = &mut out[written..];
                    let n = self.expander.expand(&self.rle, dst);
                    self.crc.update(&dst[..n]);
                    written += n;
                    if !self.expander.is_done(&self.rle) {
                        return Ok((written, Stop::OutputFull));
                    }
                    if self.crc.finish() != self.block_crc {
                        return Err(Error::ChecksumMismatch);
                    }
                    self.combined = combine(self.combined, self.block_crc);
                    self.stage = Stage::BlockHeader;
                }
                Stage::End => {
                    if br.bits_left() == 0 {
                        return Ok((written, Stop::StreamEnd));
                    }
                    self.stage = Stage::StreamHeader { next: true };
                }
            }
        }
    }
}

/// Reads a `BZh1`..`BZh9` header and returns its level, or `None` if the
/// input ends first. Bytes that can't start a header fail at once.
fn read_stream_header(br: &mut BitReader<'_>, next: bool) -> Result<Option<u8>, Error> {
    let wrong_magic = if next {
        Error::TrailingData
    } else {
        Error::InvalidHeader
    };
    for &expected in &STREAM_MAGIC {
        if br.bits_left() < 8 {
            return Ok(None);
        }
        if br.bits(8) != u32::from(expected) {
            return Err(wrong_magic);
        }
    }
    if br.bits_left() < 8 {
        return Ok(None);
    }
    match u8::try_from(br.bits(8)) {
        Ok(digit @ b'1'..=b'9') => Ok(Some(digit - b'0')),
        _ => Err(Error::InvalidHeader),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crc::checksum;
    use crate::{Level, compress};
    use rand::RngExt;
    use std::io::Read;
    use std::vec;

    fn bits(stream: &[u8], at: usize, n: usize) -> u64 {
        (at..at + n).fold(0, |acc, i| {
            (acc << 1) | u64::from(stream[i / 8] >> (7 - i % 8) & 1)
        })
    }

    fn set_bits(stream: &mut [u8], at: usize, n: usize, value: u64) {
        for i in 0..n {
            let bit = 7 - (at + i) % 8;
            let byte = &mut stream[(at + i) / 8];
            *byte = (*byte & !(1 << bit)) | (u8::from(value >> (n - 1 - i) & 1 == 1) << bit);
        }
    }

    /// Our own block with its randomised flag set and its CRCs fixed decodes
    /// as libbzip2 decodes it.
    #[test]
    fn derandomises_like_libbzip2() {
        let no_runs = |d: &[u8]| !d.windows(4).any(|w| w.iter().all(|&b| b == w[0]));
        let mut rng = rand::rng();
        let (data, expected) = loop {
            let mut data = vec![0u8; rng.random_range(1000..20_000)];
            rng.fill(&mut data[..]);
            let mut expected = data.clone();
            block::derandomise(&mut expected);
            if no_runs(&data) && no_runs(&expected) {
                break (data, expected);
            }
        };
        assert_ne!(data, expected);
        let crc = u64::from(checksum(&expected));

        let mut stream = compress(&data, Level::DEFAULT);
        set_bits(&mut stream, 32 + 48, 32, crc);
        set_bits(&mut stream, 32 + 80, 1, 1);
        let end = stream.len() * 8;
        let eos = (end - 87..=end - 80)
            .find(|&at| bits(&stream, at, 48) == END_MAGIC)
            .unwrap();
        set_bits(&mut stream, eos + 48, 32, crc);

        assert_eq!(Decompressor::new().decompress(&stream).unwrap(), expected);
        let mut reference = Vec::new();
        bzip2_c::read::BzDecoder::new(&stream[..])
            .read_to_end(&mut reference)
            .unwrap();
        assert_eq!(reference, expected);
    }
}
