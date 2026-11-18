# bzip2-turbo-rs

[![docs.rs](https://img.shields.io/docsrs/bzip2-turbo-rs)](https://docs.rs/bzip2-turbo-rs)
[![MSRV](https://img.shields.io/crates/msrv/bzip2-turbo-rs)](https://crates.io/crates/bzip2-turbo-rs)
[![License](https://img.shields.io/crates/l/bzip2-turbo-rs)](https://crates.io/crates/bzip2-turbo-rs)

A bzip2 codec in safe Rust, built for throughput, on whole buffers or streamed. Its output is the same
size as libbzip2's. It compresses about 25% faster than libbzip2 and 15% faster than its Rust
port `libbz2-rs-sys`, and decodes 1.5× faster than both of them and `bzip2-rs`. The 7-Zip
port [`bzip2-turbo`](https://crates.io/crates/bzip2-turbo) compresses about 20% faster still
and decodes as fast, with some `unsafe` and an LGPL license (see [Benchmarks](#benchmarks)).
`#![forbid(unsafe_code)]`, `no_std` with `alloc`, no runtime dependencies.

The speed varies by input. On text and markup the suffix sorter is much faster than
libbzip2's (2.8× on `xml`). On binary data such as `x-ray` it is about 6% slower.

## Quick Start

```rust
use bzip2_turbo_rs::{compress, decompress, Level};

let data = b"Speed and Safety, Speed and Safety, Speed and Safety";
let compressed = compress(data, Level::DEFAULT); // Vec<u8>
assert_eq!(decompress(&compressed).unwrap(), data);
```

### Many buffers, no allocation

A `Compressor` or `Decompressor` keeps its block buffers between calls, and the `_into`
methods write into your own buffer. `compress_bound` sizes it for any input:

```rust
use bzip2_turbo_rs::{compress_bound, Compressor, Decompressor, Level};

let data = [42u8; 4096];
let mut compressor = Compressor::new(Level::FASTEST);
let mut compressed = vec![0; compress_bound(data.len())];
let len = compressor.compress_into(&data, &mut compressed).unwrap();

let mut out = [0u8; 4096];
let n = Decompressor::new().decompress_into(&compressed[..len], &mut out).unwrap();
assert_eq!(&out[..n], &data);
```

With untrusted input, prefer `decompress_into`. A block of a few dozen bytes can expand to
~46 MB, and the buffer's size caps how much you'll accept.

### Streaming

`CompressStream` and `DecompressStream` take input and give output in pieces of any size,
with block and finish flushes. With the `std` feature, `io::Encoder` and `io::Decoder` wrap
them as `Write` and `Read`.

## Benchmarks

Numbers come from `cargo bench` ([criterion.rs](https://github.com/bheisler/criterion.rs),
2 s warm-up, 8 s measurement), single-threaded and pinned to one core of an AWS `c8a.large`
(AMD EPYC 9R45, Zen 5), on Ubuntu 26.04 with rustc 1.100.0. They cover the
`dickens`, `ooffice`, `xml` and `x-ray` files of the
[Silesia corpus](https://sun.aei.polsl.pl/~sdeor/index.php?page=silesia), 30 MB in all.
Each cell is the whole set's throughput in MiB/s. In brackets is the compressed size as a
share of the input; lower is better. Every decoder decodes the same stream, libbzip2's at
level 9.

| Library | Lang | `unsafe` | Level 1 | Level 9 | Decode |
| :--- | :---: | :---: | ---: | ---: | ---: |
| **bzip2-turbo-rs** | Rust | none | 23.8 (37.30%) | 24.8 (**33.66%**) | 68.1 |
| [bzip2-turbo](https://crates.io/crates/bzip2-turbo) 0.2 | Rust | yes | **29.3** (**37.14%**) | **30.4** (**33.66%**) | **69.3** |
| [libbzip2](https://sourceware.org/bzip2/) (via `bzip2` 0.5) | C | — | 19.9 (**37.14%**) | 19.6 (33.67%) | 40.9 |
| [libbz2-rs-sys](https://crates.io/crates/libbz2-rs-sys) (via `bzip2` 0.6) | Rust | yes | 21.6 (**37.14%**) | 21.2 (33.67%) | 44.3 |
| [bzip2-rs](https://crates.io/crates/bzip2-rs) | Rust | none | — | — | 44.8 |

Per file, compression speed at level 9 relative to libbzip2:

| File | Kind | bzip2-turbo-rs | bzip2-turbo | libbzip2 | Ratio |
| :--- | :--- | ---: | ---: | ---: | ---: |
| `dickens` | English text | 24.6 | 31.2 | 19.4 | 1.27× |
| `ooffice` | x86 executable | 21.2 | 25.9 | 20.6 | 1.03× |
| `xml` | XML | 42.0 | 51.7 | 15.1 | 2.78× |
| `x-ray` | medical image | 22.0 | 26.2 | 23.4 | 0.94× |

Ratio is `bzip2-turbo-rs` over libbzip2.

<details>
<summary>Reproducing</summary>

From a checkout of the source:

```bash
mkdir -p target/silesia
curl -sSfLo target/silesia.zip https://sun.aei.polsl.pl/~sdeor/corpus/silesia.zip
unzip -q target/silesia.zip -d target/silesia

BENCH_TARGET=all taskset -c 1 cargo bench
```

`BENCH_TARGET` takes a comma-separated list of `turbo` (the default), `c` (libbzip2),
`rs` (`libbz2-rs-sys`), `bzip2turbo`, `bzip2rs`, or just `all`. `BENCH_FILES` picks Silesia files
(default `dickens,ooffice,xml,x-ray`) and `BENCH_LEVELS` picks levels (default `1,9`).
Before timing, the bench prints each library's compressed sizes and checks every decoder's
output.

libbzip2 has no way to reset a stream, so both of its builds set one up per call, as their
users do, and so does `bzip2-turbo`, on one thread. `bzip2-turbo-rs` reuses its `Compressor`
and `Decompressor`.

</details>

## Safety & Verification

The crate is `#![forbid(unsafe_code)]`. Every buffer access is bounds-checked, so a bug
means a panic or wrong output, never memory corruption.

Decoding validates the stream structure:

* magics and block sizes;
* symbol maps, table and selector counts;
* Huffman code lengths, rejecting oversubscribed codes;
* the BWT origin pointer and run lengths;
* every block's CRC and the stream's combined CRC.

Malformed input is reported as an `Error`.

Correctness is covered by tests and fuzzing:

* Random compressible and incompressible inputs round-trip at every level, decoded by
  this crate, the C libbzip2 and `libbz2-rs-sys`. Sizes sit around the block and RLE
  limits; inputs include periodic data and RLE's worst case. libbzip2's own streams are
  decoded too.
* The suffix sorter and the BWT are checked against plain comparison sorts.
* Randomised blocks, which modern encoders no longer write, decode as libbzip2 decodes
  them.
* Concatenated streams decode, and anything else after a stream is `TrailingData`.
  Truncated, bit-flipped and random streams fail cleanly with an error, never a panic or a
  hang.
* Writing into a buffer one byte short reports `BufferTooSmall`.
* The streaming encoder and decoder, fed random pieces into random-sized output, match the
  whole-buffer ones, through block flushes and across concatenated streams.
* A `cargo-fuzz` target (`fuzz/`) checks:
  * round trips at every level;
  * the `compress_bound` guarantee;
  * that the streaming encoder and decoder, fed in pieces, match the whole-buffer ones;
  * that whatever this crate accepts, `libbz2-rs-sys` decodes the same way.

## FAQ

**Is the output standard?** Yes. Any bzip2 decoder reads it. This decoder reads any bzip2
stream, including concatenated streams and the randomised blocks of bzip2 0.9.0.

**How is it faster than libbzip2?** By sorting the block differently. libbzip2 sorts with
radix and quicksort passes, and falls back to a slower sort on repetitive data. This crate
turns the block to its least rotation. That makes the rotation order a suffix order, which
SA-IS sorts in linear time on any input. Within SA-IS, LMS positions are found in one
branch-free pass, and bucket counters are updated without branches. Decoding walks the
inverse BWT along two chains at once, which hides memory latency.

**Why is `x-ray` slower?** Binary data with few long repeats suits libbzip2's quicksort.
SA-IS pays for its scattered memory accesses there, and safe Rust can't prefetch them.

**Memory?** About 13 bytes per byte of block to compress (12 MB at level 9) and 9 to
decompress, held by the `Compressor` and `Decompressor` for reuse.

**Streaming?** Yes: `CompressStream` and `DecompressStream`, or `io::Encoder` and
`io::Decoder` with the `std` feature. Without a flush, the stream encoder's output is
byte-identical to `Compressor`'s. bzip2 has no byte-aligned sync flush: a block flush
leaves up to 7 bits buffered until the next block or the end of the stream.

## Acknowledgements

* **Julian Seward, [bzip2](https://sourceware.org/bzip2/) (bzip2 License).** The format
  and its reference implementation. The Huffman table selection, the randomisation table
  and the decoder's semantics follow libbzip2.
* **Ge Nong, Sen Zhang and Wai Hong Chan,** "Two Efficient Algorithms for Linear Time
  Suffix Array Construction" (2011). **Yuta Mori, sais (MIT).** The suffix sorter's
  structure: no type array, the reduced problem solved inside the suffix array, and
  complemented entries as marks.
* **Alistair Moffat and Jyrki Katajainen,** "In-Place Calculation of Minimum-Redundancy
  Codes" (1995), for the Huffman code lengths.
* **[Eric Biggers](https://github.com/ebiggers),
  [libdeflate](https://github.com/ebiggers/libdeflate) (MIT).** The branchless bit-buffer
  refill.

## License

Licensed under either [0BSD](https://opensource.org/license/0bsd) or
[Apache-2.0](https://opensource.org/license/apache-2-0), at your option. Unless
you explicitly state otherwise, any contribution intentionally submitted for
inclusion in this crate shall be licensed as above, without any additional
terms or conditions.
