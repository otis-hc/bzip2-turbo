# bzip2-turbo-rs

[![crates.io](https://img.shields.io/crates/v/bzip2-turbo-rs)](https://crates.io/crates/bzip2-turbo-rs)
[![docs.rs](https://img.shields.io/docsrs/bzip2-turbo-rs)](https://docs.rs/bzip2-turbo-rs)
[![MSRV](https://img.shields.io/crates/msrv/bzip2-turbo-rs)](https://crates.io/crates/bzip2-turbo-rs)
[![License](https://img.shields.io/crates/l/bzip2-turbo-rs)](https://crates.io/crates/bzip2-turbo-rs)

**A bzip2 codec in safe Rust that compresses ~25% faster than libbzip2 and decodes 1.5×
faster.**

* **Same output size** as libbzip2. Any bzip2 decoder reads it.
* **Linear-time sorting.** SA-IS sorts any input in linear time, including repetitive data.
  It's 2.8× faster than libbzip2 on XML.
* **Safe.** `#![forbid(unsafe_code)]`, `no_std` with `alloc` (`default-features = false`).
  One dependency: [`crc-turbo-rs`](https://crates.io/crates/crc-turbo-rs) for SIMD CRC-32.
* **Streaming.** Works in pieces of any size, with `Read`/`Write` adapters under `std` (on by default).

## Quick start

```rust
use bzip2_turbo_rs::{compress, decompress, Level};

let data = b"Speed and Safety, Speed and Safety, Speed and Safety";
let compressed = compress(data, Level::DEFAULT); // Vec<u8>
assert_eq!(decompress(&compressed).unwrap(), data);
```

### Many buffers, no allocation

`Compressor` and `Decompressor` keep their block buffers between calls, and the `_into`
methods write into your own buffer, sized by `compress_bound`:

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

With untrusted input, use `decompress_into`. A block of a few dozen bytes can expand to
~46 MB, and the buffer's size limits how much output you accept.

### Streaming

`CompressStream` and `DecompressStream` support block and finish flushes. With `std`,
`io::Encoder` and `io::Decoder` wrap them as `Write` and `Read`.

## Benchmarks

`cargo bench` ([criterion.rs](https://github.com/bheisler/criterion.rs)), one core of an
AWS `c8a.large` (AMD EPYC 9R45, Zen 5), on `dickens`, `ooffice`, `xml` and `x-ray` from the
[Silesia corpus](https://sun.aei.polsl.pl/~sdeor/index.php?page=silesia) (30 MB). MiB/s,
with the compressed size as a share of the input in brackets. Every decoder reads
libbzip2's level-9 stream.

| Library | Lang | `unsafe` | Level 1 | Level 9 | Decode |
| :--- | :---: | :---: | ---: | ---: | ---: |
| **bzip2-turbo-rs** | Rust | none | 23.9 (37.30%) | 25.0 (**33.66%**) | 70.2 |
| [bzip2-turbo](https://crates.io/crates/bzip2-turbo) | Rust | yes | **28.9** (**37.14%**) | **30.1** (**33.66%**) | **70.6** |
| [libbzip2](https://sourceware.org/bzip2/) | C | — | 19.9 (**37.14%**) | 19.5 (33.67%) | 41.1 |
| [libbz2-rs-sys](https://crates.io/crates/libbz2-rs-sys) | Rust | yes | 21.6 (**37.14%**) | 21.0 (33.67%) | 45.1 |
| [bzip2-rs](https://crates.io/crates/bzip2-rs) | Rust | none | — | — | 45.0 |

How much faster than libbzip2 it is depends on the input. Level 9 relative to libbzip2:
`xml` 2.78×, `dickens` 1.29×, `ooffice` 1.05×, `x-ray` 0.95×. The 7-Zip port
`bzip2-turbo` is ~20% faster still, but it uses `unsafe` and is LGPL-licensed.

<details>
<summary>Reproducing</summary>

From a checkout:

```bash
mkdir -p target/silesia
curl -sSfLo target/silesia.zip https://sun.aei.polsl.pl/~sdeor/corpus/silesia.zip
unzip -q target/silesia.zip -d target/silesia

BENCH_TARGET=all taskset -c 1 cargo bench
```

`BENCH_TARGET` takes a comma-separated list of `turbo` (default), `c`, `rs`, `bzip2turbo`,
`bzip2rs`, or `all`. `BENCH_FILES` picks Silesia files and `BENCH_LEVELS` the levels
(default `1,9`). libbzip2 can't reset a stream, so it sets one up per call, as do its
users. This crate reuses its `Compressor` and `Decompressor`.

</details>

## Safety

`#![forbid(unsafe_code)]`: every buffer access is bounds-checked, so a bug means a panic or
wrong output, never memory corruption.

The decoder validates magics, block sizes, symbol maps, Huffman code lengths, the BWT
origin and run lengths, and every block CRC and stream CRC. Malformed input is an `Error`.
Correctness is covered by:

* round trips of random and worst-case inputs at every level, decoded by this crate,
  libbzip2 and `libbz2-rs-sys`;
* the suffix sorter and BWT, checked against plain comparison sorts;
* truncated, bit-flipped and random streams, which fail cleanly with no panic or hang;
* a `cargo-fuzz` target that checks round trips, streamed and whole, and checks that
  everything this crate accepts decodes the same in `libbz2-rs-sys`.

## FAQ

**How is it faster than libbzip2?** By sorting differently. Turning the block to its least
rotation makes rotation order a suffix order, which SA-IS sorts in linear time. Decoding
walks the inverse BWT along two chains at once to hide memory latency.

**Why is `x-ray` slower?** Binary data with few long repeats suits libbzip2's quicksort,
and SA-IS pays for its scattered memory accesses there.

**Memory?** About 13 bytes per block byte to compress (12 MB at level 9), and 9 to
decompress.

**Sync flush?** bzip2 has no byte-aligned one. A block flush leaves up to 7 bits buffered
until the next block.

## Acknowledgements

* **Julian Seward, [bzip2](https://sourceware.org/bzip2/) (bzip2 License).** The format,
  Huffman table selection, randomisation table and decoder semantics.
* **Ge Nong, Sen Zhang and Wai Hong Chan,** "Two Efficient Algorithms for Linear Time
  Suffix Array Construction" (2011), and **Yuta Mori, sais (MIT)**, for the suffix
  sorter's structure.
* **Alistair Moffat and Jyrki Katajainen,** "In-Place Calculation of Minimum-Redundancy
  Codes" (1995), for the Huffman code lengths.
* **[Eric Biggers](https://github.com/ebiggers),
  [libdeflate](https://github.com/ebiggers/libdeflate) (MIT).** The branchless bit-buffer
  refill.

## License

Licensed under either [0BSD](https://opensource.org/license/0bsd) or
[Apache-2.0](https://opensource.org/license/apache-2-0), at your option. Unless you
explicitly state otherwise, any contribution intentionally submitted for inclusion in this
crate shall be licensed as above, without any additional terms or conditions.
