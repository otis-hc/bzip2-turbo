# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/)
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Pre-1.0, a minor bump (`0.x`) is where breaking changes land; patch releases stay
compatible.

## [Unreleased]

## [0.2.1] - 2026-12-20

### Changed

* Smaller output: the last round of table selection builds each table's
  lengths to minimise the data plus the cost of sending the lengths, selectors
  are priced by their move-to-front position, and groups are reassigned to
  the final tables. On the benchmark corpus, output is now
  smaller than libbzip2's at every level.
* Faster compression: the encoder's move-to-front keeps each byte's rank and
  updates all 256 at once, with no search or branch; SA-IS computes suffix
  types without branches; the least rotation is found 16 bytes at a time
  and gives the Lyndon period in the same pass; the first run-length stage
  scans up to three bytes at a time for runs of four.
* Faster decompression: the move-to-front list moves its first 16 positions
  within one `u128`, and the first run-length stage finds runs as the
  encoder does.

## [0.2.0] - 2026-11-28

### Changed

* **Breaking:** `std` is now a default feature. `no_std` users need
  `default-features = false`.
* CRC-32/BZIP2 comes from
  [`crc-turbo-rs`](https://crates.io/crates/crc-turbo-rs), SIMD-folded where
  the CPU supports it, in place of slicing-by-16 tables. The CRC was about 2%
  of decode time, so decoding gains about that much.
* The MSRV is 1.93, as `crc-turbo-rs` requires.
* The published crate includes the integration tests.

## [0.1.1] - 2026-11-26

### Changed

* The `repository` field links to
  [tee-git.com/hacer-bark/bzip2-turbo](https://tee-git.com/hacer-bark/bzip2-turbo).
* A shorter README.

## [0.1.0] - 2026-11-18

### Added

* bzip2 encoder and decoder behind `compress` / `decompress` and the reusable
  `Compressor` and `Decompressor`.
* `compress_into` and `decompress_into` write to caller-owned buffers;
  `compress_bound` sizes the output for any input.
* Levels 1–9 (block sizes of 100 000 to 900 000 bytes). The BWT sorts the
  block's least rotation with SA-IS, so it runs in linear time on any input,
  repetitive or not. Huffman tables are chosen as libbzip2 chooses them, and
  output is within 0.5% of its size.
* The decoder reads concatenated streams and the obsolete randomised blocks,
  and checks every block's CRC and the stream's.
* Streaming: `CompressStream` and `DecompressStream` take input and give
  output in pieces of any size, with `Flush::Block` and `Flush::Finish`.
  Unflushed, the stream encoder's output is byte-identical to `Compressor`'s.
  The stream decoder stops at a stream's end and reads on into a concatenated
  one if more input follows.
* `std` feature: `io::Encoder` and `io::Decoder`, `Write` and `Read` adapters
  over the streams.
* `no_std` with `alloc`, `#![forbid(unsafe_code)]`, no runtime dependencies.
* Round-trip tests against the C libbzip2 and `libbz2-rs-sys`, a `cargo-fuzz`
  target that also feeds the streams in pieces, and a Criterion comparison
  against libbzip2, `libbz2-rs-sys`, `bzip2-turbo` and `bzip2-rs` on the
  Silesia corpus.
* Published as `bzip2-turbo-rs` (crate `bzip2_turbo_rs`), since `bzip2-turbo`
  is taken by an unrelated 7-Zip port.
