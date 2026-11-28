//! Streaming encoding.

use alloc::vec::Vec;

use super::bitwriter::BitWriter;
use super::{Compressor, Level, rle, write_end};
use crate::crc::{Crc, combine};
use crate::stream::{Flush, Status, StreamResult};

/// A bzip2 encoder that takes its input and gives its output in pieces of
/// any size, as libbzip2's `BZ2_bzCompress` does.
///
/// Input is buffered until a whole block's worth is in, so the stream
/// comes out as [`Compressor`] would make it, unless a [`Flush`] asks for
/// it sooner. Besides the [`Compressor`]'s workspace, it keeps one block of
/// input (after RLE1) and one of output.
///
/// # Example
///
/// ```rust
/// use bzip2_turbo_rs::{decompress, CompressStream, Flush, Level, Status};
///
/// let data = b"one piece at a time, one piece at a time".repeat(100);
/// let mut stream = CompressStream::new(Level::DEFAULT);
/// let mut compressed = Vec::new();
/// let mut chunk = [0u8; 64];
/// for piece in data.chunks(1000) {
///     let mut piece = piece;
///     while !piece.is_empty() {
///         let r = stream.compress(piece, &mut chunk, Flush::None);
///         compressed.extend_from_slice(&chunk[..r.written]);
///         piece = &piece[r.consumed..];
///     }
/// }
/// loop {
///     let r = stream.compress(&[], &mut chunk, Flush::Finish);
///     compressed.extend_from_slice(&chunk[..r.written]);
///     if r.status == Status::StreamEnd {
///         break;
///     }
/// }
/// assert_eq!(decompress(&compressed).unwrap(), data);
/// ```
pub struct CompressStream {
    compressor: Compressor,
    /// A run at the end of the input so far, not in the block yet: it may
    /// go on.
    run_byte: u8,
    run_len: usize,
    /// The CRC of the input in the block.
    crc: Crc,
    combined: u32,
    /// `out[out_pos..]` is compressed but not yet handed out.
    out: Vec<u8>,
    out_pos: usize,
    /// The bits after the last whole byte written.
    bits: (u64, u32),
    finished: bool,
}

impl core::fmt::Debug for CompressStream {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CompressStream")
            .field("level", &self.compressor.level)
            .finish_non_exhaustive()
    }
}

impl CompressStream {
    /// Creates an encoder at `level`.
    #[must_use]
    pub fn new(level: Level) -> Self {
        let mut stream = Self {
            compressor: Compressor::new(level),
            run_byte: 0,
            run_len: 0,
            crc: Crc::new(),
            combined: 0,
            out: Vec::new(),
            out_pos: 0,
            bits: (0, 0),
            finished: false,
        };
        stream.reset();
        stream
    }

    /// The level this encoder compresses at.
    #[must_use]
    pub const fn level(&self) -> Level {
        self.compressor.level
    }

    /// Starts over on a new stream, keeping the allocations.
    pub fn reset(&mut self) {
        self.compressor.rle.clear();
        self.run_len = 0;
        self.crc = Crc::new();
        self.combined = 0;
        self.out.clear();
        self.out_pos = 0;
        self.compressor.write_header(&mut self.out);
        self.bits = (0, 0);
        self.finished = false;
    }

    /// Compresses from `input` into `output`, as far as either goes.
    ///
    /// With [`Flush::None`], it may take input without writing anything.
    /// With any other `flush`, call again (with the rest of the input, or
    /// none) until it returns with room to spare in `output`: then all the
    /// input passed is put out. [`Flush::Finish`] ends the stream; it
    /// returns [`Status::StreamEnd`] once all of it is written, and takes
    /// no more input until [`reset`](Self::reset).
    pub fn compress(&mut self, input: &[u8], output: &mut [u8], flush: Flush) -> StreamResult {
        let mut consumed = 0;
        let mut written = 0;
        let status = loop {
            let n = (self.out.len() - self.out_pos).min(output.len() - written);
            output[written..written + n].copy_from_slice(&self.out[self.out_pos..self.out_pos + n]);
            self.out_pos += n;
            written += n;
            if self.out_pos < self.out.len() {
                break Status::Ok;
            }
            self.out.clear();
            self.out_pos = 0;
            if self.finished {
                break Status::StreamEnd;
            }

            let (n, full) = self.take(&input[consumed..]);
            consumed += n;
            if full {
                self.write_block();
                continue;
            }
            match flush {
                Flush::None => break Status::Ok,
                Flush::Block if self.run_len == 0 && self.compressor.rle.is_empty() => {
                    break Status::Ok;
                }
                Flush::Block => self.flush(),
                Flush::Finish => {
                    self.flush();
                    write_end(BitWriter::resume(&mut self.out, self.bits), self.combined);
                    self.finished = true;
                }
            }
        };
        StreamResult {
            consumed,
            written,
            status,
        }
    }

    /// Adds `input` to the block until it's full. Returns how much of
    /// `input` it took, and whether the block is full.
    fn take(&mut self, input: &[u8]) -> (usize, bool) {
        let mut pos = 0;
        if self.run_len > 0 {
            pos = input
                .iter()
                .take(255 - self.run_len)
                .take_while(|&&b| b == self.run_byte)
                .count();
            self.run_len += pos;
            if pos == input.len() && self.run_len < 255 {
                return (pos, false);
            }
            if !self.commit_run() {
                return (pos, true);
            }
        }

        let rest = &input[pos..];
        let max = self.compressor.max_block();
        let used = rle::fill_block(rest, &mut self.compressor.rle, max, true);
        self.crc.update(&rest[..used]);
        // A short run at the end is left out whether or not it would fit:
        // if it doesn't, committing it later ends the block just the same.
        let left = &rest[used..];
        match left.first() {
            None => (input.len(), false),
            Some(&byte) if left.len() < 255 && left.iter().all(|&b| b == byte) => {
                (self.run_byte, self.run_len) = (byte, left.len());
                (input.len(), false)
            }
            Some(_) => (pos + used, true),
        }
    }

    /// Moves the pending run into the block, unless it's full.
    fn commit_run(&mut self) -> bool {
        let run = [self.run_byte; 255];
        let run = &run[..self.run_len];
        let max = self.compressor.max_block();
        if rle::fill_block(run, &mut self.compressor.rle, max, false) < run.len() {
            return false;
        }
        self.crc.update(run);
        self.run_len = 0;
        true
    }

    /// Writes out all the input so far.
    fn flush(&mut self) {
        if self.run_len > 0 && !self.commit_run() {
            self.write_block();
            let committed = self.commit_run();
            debug_assert!(committed, "a run fits an empty block");
        }
        if !self.compressor.rle.is_empty() {
            self.write_block();
        }
    }

    fn write_block(&mut self) {
        let mut w = BitWriter::resume(&mut self.out, self.bits);
        let crc = self.crc.finish();
        self.crc = Crc::new();
        self.compressor.write_block(crc, &mut w);
        self.combined = combine(self.combined, crc);
        self.bits = w.suspend();
        self.compressor.rle.clear();
    }
}
