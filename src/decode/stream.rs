//! Streaming decoding.

use alloc::vec::Vec;

use super::bitreader::BitReader;
use super::{Decompressor, Stop};
use crate::Error;
use crate::stream::{Status, StreamResult};

/// Input taken into the held bytes per call: more than any step of the
/// decoder reads, so a held step always completes if the input allows.
const HOLD_FILL: usize = 256;

/// A bzip2 decoder that takes its input and gives its output in pieces of
/// any size, as libbzip2's `BZ2_bzDecompress` does.
///
/// Each [`decompress`](Self::decompress) call uses as much input and fills
/// as much output as it can. Input it can't finish a step with is held, so
/// it's never asked for twice; [`StreamResult::consumed`] counts it.
///
/// It reads concatenated streams, as [`decompress`](crate::decompress)
/// does: after [`Status::StreamEnd`], a call with more input goes on to the
/// next stream, and anything else is [`Error::TrailingData`].
///
/// Besides the [`Decompressor`]'s arrays, it holds at most a few hundred
/// bytes of input. On untrusted input, bound the total output yourself: a
/// block can expand to ~46 MB.
///
/// # Example
///
/// ```rust
/// use bzip2_turbo_rs::{compress, DecompressStream, Level};
///
/// let data = b"one piece at a time, one piece at a time".repeat(100);
/// let compressed = compress(&data, Level::DEFAULT);
///
/// let mut stream = DecompressStream::new();
/// let mut out = Vec::new();
/// let mut chunk = [0u8; 64];
/// for piece in compressed.chunks(7) {
///     let mut piece = piece;
///     loop {
///         let r = stream.decompress(piece, &mut chunk).unwrap();
///         out.extend_from_slice(&chunk[..r.written]);
///         piece = &piece[r.consumed..];
///         if piece.is_empty() && r.written < chunk.len() {
///             break;
///         }
///     }
/// }
/// assert_eq!(out, data);
/// ```
pub struct DecompressStream {
    decoder: Decompressor,
    /// Input of a step that ran out of it, from the byte it resumes in.
    held: Vec<u8>,
    /// Bits already read of the first byte of `held`, or of the next
    /// input if nothing is held.
    bit: u32,
    /// The error the stream failed with, if it has.
    failed: Option<Error>,
}

impl core::fmt::Debug for DecompressStream {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DecompressStream").finish_non_exhaustive()
    }
}

impl Default for DecompressStream {
    fn default() -> Self {
        Self::new()
    }
}

impl DecompressStream {
    /// Creates a decoder.
    #[must_use]
    pub fn new() -> Self {
        Self {
            decoder: Decompressor::new(),
            held: Vec::new(),
            bit: 0,
            failed: None,
        }
    }

    /// Starts over on a new stream, keeping the allocations.
    pub fn reset(&mut self) {
        self.decoder.reset();
        self.held.clear();
        self.bit = 0;
        self.failed = None;
    }

    /// Decodes from `input` into `output`, as far as either goes.
    ///
    /// Returns [`Status::StreamEnd`] once every stream in the input so far
    /// is complete and written out. Until then, call again with the rest of
    /// the input (the bytes past `consumed`) and more of it, or with more
    /// output room. An input that ends before [`Status::StreamEnd`] is
    /// truncated.
    ///
    /// # Errors
    ///
    /// Any [`Error`] but [`Error::BufferTooSmall`] and
    /// [`Error::UnexpectedEof`], if the stream is invalid. Every call then
    /// returns the same error until a [`reset`](Self::reset).
    pub fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<StreamResult, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let result = self.advance(input, output);
        self.failed = result.err();
        result
    }

    fn advance(&mut self, input: &[u8], output: &mut [u8]) -> Result<StreamResult, Error> {
        let mut consumed = 0;
        let mut written = 0;
        if !self.held.is_empty() {
            // Finish the held step with the start of `input`, then go on
            // from `input` itself.
            let kept = self.held.len();
            let take = input.len().min(HOLD_FILL);
            self.held.extend_from_slice(&input[..take]);
            let mut br = BitReader::at(&self.held, self.bit);
            let stop;
            (written, stop) = self.decoder.run(&mut br, output)?;
            let (byte, bit) = split(br.position());
            self.bit = bit;
            if byte < kept {
                if stop == Stop::NeedInput {
                    self.held.extend_from_slice(&input[take..]);
                    self.held.drain(..byte);
                    return Ok(result(input.len(), written, stop));
                }
                // Give back what was taken; it's past where this stopped.
                self.held.truncate(kept);
                self.held.drain(..byte);
                return Ok(result(0, written, stop));
            }
            self.held.clear();
            consumed = byte - kept;
            if stop == Stop::OutputFull {
                return Ok(result(consumed, written, stop));
            }
        }

        let rest = &input[consumed..];
        let mut br = BitReader::at(rest, self.bit);
        let (n, stop) = self.decoder.run(&mut br, &mut output[written..])?;
        written += n;
        let (byte, bit) = split(br.position());
        self.bit = bit;
        if stop == Stop::NeedInput {
            self.held.extend_from_slice(&rest[byte..]);
            consumed = input.len();
        } else {
            consumed += byte;
        }
        Ok(result(consumed, written, stop))
    }
}

/// A bit position as a byte and a bit within it.
#[allow(clippy::cast_possible_truncation)] // a byte's index in a slice, and < 8
const fn split(position: u64) -> (usize, u32) {
    ((position / 8) as usize, (position % 8) as u32)
}

const fn result(consumed: usize, written: usize, stop: Stop) -> StreamResult {
    StreamResult {
        consumed,
        written,
        status: match stop {
            Stop::StreamEnd => Status::StreamEnd,
            Stop::NeedInput | Stop::OutputFull => Status::Ok,
        },
    }
}
