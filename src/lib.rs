//! # bzip2 Turbo
//!
//! A bzip2 codec in safe Rust, built for throughput on whole buffers, with
//! a streaming API on top.
//!
//! The crate is `#![forbid(unsafe_code)]` and `no_std` (it needs `alloc`;
//! the default `std` feature adds the [`io`] adapters). Its one dependency is
//! [`crc-turbo-rs`](https://docs.rs/crc-turbo-rs), for SIMD CRC-32.
//!
//! Its output is a standard bzip2 stream that any bzip2 decoder reads, and it
//! reads any bzip2 stream, including concatenated streams and the obsolete
//! randomised blocks.
//!
//! ## Usage
//!
//! ```rust
//! use bzip2_turbo_rs::{compress, decompress, Level};
//!
//! let data = b"Speed and Safety, Speed and Safety, Speed and Safety";
//! let compressed = compress(data, Level::DEFAULT);
//! assert_eq!(decompress(&compressed).unwrap(), data);
//! ```
//!
//! To compress or decompress many buffers, keep a [`Compressor`] or
//! [`Decompressor`]: they hold the block buffers a call would otherwise
//! allocate. The `_into` methods write into your own buffer:
//!
//! ```rust
//! use bzip2_turbo_rs::{compress_bound, Compressor, Decompressor, Level};
//!
//! let data = [42u8; 4096];
//! let mut compressor = Compressor::new(Level::FASTEST);
//! let mut compressed = vec![0; compress_bound(data.len())];
//! let len = compressor.compress_into(&data, &mut compressed).unwrap();
//!
//! let mut out = [0u8; 4096];
//! let n = Decompressor::new().decompress_into(&compressed[..len], &mut out).unwrap();
//! assert_eq!(&out[..n], &data);
//! ```
//!
//! ## Streaming
//!
//! [`CompressStream`] and [`DecompressStream`] take input and give output in
//! pieces of any size, as libbzip2's streams do, with [`Flush`] modes for
//! compressing. With the `std` feature, the [`io`] module wraps them as
//! [`std::io::Write`] and [`std::io::Read`]:
//!
//! ```rust
//! # #[cfg(feature = "std")] {
//! use std::io::{Read, Write};
//! use bzip2_turbo_rs::{io::{Decoder, Encoder}, Level};
//!
//! let mut encoder = Encoder::new(Vec::new(), Level::DEFAULT);
//! encoder.write_all(b"streamed, streamed, streamed").unwrap();
//! let compressed = encoder.finish().unwrap();
//!
//! let mut out = String::new();
//! Decoder::new(&compressed[..]).read_to_string(&mut out).unwrap();
//! assert_eq!(out, "streamed, streamed, streamed");
//! # }
//! ```
//!
//! ## Untrusted input
//!
//! Decoding validates the stream structure, every table and both CRCs,
//! and rejects malformed streams with an [`Error`]; it never panics.
//! [`decompress`] grows its output as needed, and a block of a few dozen
//! bytes can expand to ~46 MB: with untrusted input, use
//! [`Decompressor::decompress_into`] with a buffer of the most you're
//! willing to accept.

#![no_std]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![forbid(elided_lifetimes_in_paths, unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

extern crate alloc;
#[cfg(any(test, feature = "std"))]
extern crate std;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod crc;
mod decode;
mod encode;
mod error;
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub mod io;
mod runs;
mod stream;
mod tables;

use alloc::vec::Vec;

pub use decode::{DecompressStream, Decompressor};
pub use encode::{CompressStream, Compressor, Level, compress_bound};
pub use error::Error;
pub use stream::{Flush, Status, StreamResult};

/// Compresses `input` as one bzip2 stream at `level`.
///
/// Builds a [`Compressor`] each call; keep one to compress many inputs.
#[must_use]
pub fn compress(input: &[u8], level: Level) -> Vec<u8> {
    Compressor::new(level).compress(input)
}

/// Decompresses one or more concatenated bzip2 streams.
///
/// # Errors
///
/// Any [`Error`] except [`Error::BufferTooSmall`] if `input` isn't a
/// sequence of valid streams with nothing after them.
pub fn decompress(input: &[u8]) -> Result<Vec<u8>, Error> {
    Decompressor::new().decompress(input)
}
