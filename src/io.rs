//! [`std::io`] adapters over [`CompressStream`] and [`DecompressStream`].

use std::io::{self, BufRead, Read, Write};
use std::ops::Range;
use std::vec;
use std::vec::Vec;

use crate::{CompressStream, DecompressStream, Error, Flush, Level, Status};

/// Output a call is given before it's written on.
const CHUNK_LEN: usize = 32 * 1024;

impl From<Error> for io::Error {
    fn from(error: Error) -> Self {
        Self::new(io::ErrorKind::InvalidData, error)
    }
}

/// Compresses what's written to it into a writer.
///
/// [`flush`](Write::flush) ends the current block, as [`Flush::Block`].
/// After an error from the writer, a `write` or `flush` can be tried again.
/// The stream must be ended with [`finish`](Self::finish): dropped without
/// it, the output lacks its end.
///
/// # Example
///
/// ```rust
/// use std::io::Write;
/// use bzip2_turbo_rs::{decompress, io::Encoder, Level};
///
/// let mut encoder = Encoder::new(Vec::new(), Level::DEFAULT);
/// encoder.write_all(b"hello, hello, hello").unwrap();
/// let compressed = encoder.finish().unwrap();
/// assert_eq!(decompress(&compressed).unwrap(), b"hello, hello, hello");
/// ```
#[derive(Debug)]
pub struct Encoder<W: Write> {
    writer: W,
    stream: CompressStream,
    chunk: Vec<u8>,
    /// The part of `chunk` not written yet. An error from the writer leaves
    /// it here, so the call can be tried again.
    pending: Range<usize>,
}

impl<W: Write> Encoder<W> {
    /// Creates an encoder at `level` into `writer`.
    pub fn new(writer: W, level: Level) -> Self {
        Self {
            writer,
            stream: CompressStream::new(level),
            chunk: vec![0; CHUNK_LEN],
            pending: 0..0,
        }
    }

    /// The writer compressed data goes to.
    pub const fn get_ref(&self) -> &W {
        &self.writer
    }

    /// The writer compressed data goes to. Writing to it directly corrupts
    /// the stream.
    pub const fn get_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// Ends the stream, writes the rest of it, and returns the writer.
    ///
    /// # Errors
    ///
    /// Any error from the writer.
    pub fn finish(mut self) -> io::Result<W> {
        self.drain(Flush::Finish)?;
        self.writer.flush()?;
        Ok(self.writer)
    }

    /// Writes out what `flush` calls for.
    fn drain(&mut self, flush: Flush) -> io::Result<()> {
        loop {
            self.write_pending()?;
            let r = self.stream.compress(&[], &mut self.chunk, flush);
            self.pending = 0..r.written;
            if r.status == Status::StreamEnd || r.written < self.chunk.len() {
                return self.write_pending();
            }
        }
    }

    fn write_pending(&mut self) -> io::Result<()> {
        while !self.pending.is_empty() {
            match self.writer.write(&self.chunk[self.pending.clone()]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.pending.start += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

impl<W: Write> Write for Encoder<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            self.write_pending()?;
            let r = self.stream.compress(buf, &mut self.chunk, Flush::None);
            self.pending = 0..r.written;
            if r.consumed > 0 {
                return Ok(r.consumed);
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.drain(Flush::Block)?;
        self.writer.flush()
    }
}

/// Decompresses what it reads from a buffered reader, through any
/// concatenated streams to the reader's end. Wrap a plain [`Read`] in a
/// [`BufReader`](std::io::BufReader).
///
/// # Example
///
/// ```rust
/// use std::io::Read;
/// use bzip2_turbo_rs::{compress, io::Decoder, Level};
///
/// let compressed = compress(b"hello, hello, hello", Level::DEFAULT);
/// let mut out = Vec::new();
/// Decoder::new(&compressed[..]).read_to_end(&mut out).unwrap();
/// assert_eq!(out, b"hello, hello, hello");
/// ```
#[derive(Debug)]
pub struct Decoder<R: BufRead> {
    reader: R,
    stream: DecompressStream,
}

impl<R: BufRead> Decoder<R> {
    /// Creates a decoder from `reader`.
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            stream: DecompressStream::new(),
        }
    }

    /// The reader compressed data comes from.
    pub const fn get_ref(&self) -> &R {
        &self.reader
    }

    /// The reader compressed data comes from. Reading from it directly
    /// corrupts the stream.
    pub const fn get_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    /// Returns the reader.
    pub fn into_inner(self) -> R {
        self.reader
    }
}

impl<R: BufRead> Read for Decoder<R> {
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidData`] for an invalid stream,
    /// [`io::ErrorKind::UnexpectedEof`] for a truncated one, or any error
    /// from the reader.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let input = self.reader.fill_buf()?;
            let at_eof = input.is_empty();
            let r = self.stream.decompress(input, buf)?;
            self.reader.consume(r.consumed);
            if r.written > 0 {
                return Ok(r.written);
            }
            if at_eof {
                return match r.status {
                    Status::StreamEnd => Ok(0),
                    Status::Ok => Err(io::ErrorKind::UnexpectedEof.into()),
                };
            }
        }
    }
}
