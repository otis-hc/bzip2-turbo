//! The public API, checked against the C libbzip2 and its Rust port.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::io::Read;

use bzip2_turbo_rs::{Compressor, Decompressor, Error, Level, compress_bound};
use rand::RngExt;

mod common;
use common::{compressible, random_bytes};

/// Sizes around the edges: empty, tiny, RLE1 run limits, a level-1 block
/// (99 981 bytes after RLE1) and a few multi-block inputs at level 1.
fn inputs() -> Vec<Vec<u8>> {
    let mut rng = rand::rng();
    let mut sizes = vec![0, 1, 2, 3, 4, 5, 255, 256, 1000, 99_981, 99_982, 250_000];
    sizes.extend((0..6).map(|_| rng.random_range(0..5000)));
    let periodic = b"abc".repeat(70_000);
    // Four equal bytes grow by a count byte each: RLE1's worst case.
    let quads: Vec<u8> = random_bytes(60_000).iter().flat_map(|&b| [b; 4]).collect();
    sizes
        .into_iter()
        .flat_map(|len| [compressible(len), random_bytes(len)])
        .chain([vec![0; 300_000], vec![0xAB; 3], periodic, quads])
        .collect()
}

fn c_compress(input: &[u8], level: u32) -> Vec<u8> {
    let mut out = Vec::new();
    bzip2_c::read::BzEncoder::new(input, bzip2_c::Compression::new(level))
        .read_to_end(&mut out)
        .unwrap();
    out
}

fn c_decompress(stream: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    bzip2_c::read::MultiBzDecoder::new(stream).read_to_end(&mut out)?;
    Ok(out)
}

fn rust_port_decompress(stream: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    bzip2::read::MultiBzDecoder::new(stream)
        .read_to_end(&mut out)
        .unwrap();
    out
}

#[test]
fn roundtrip_through_reference() {
    let mut rng = rand::rng();
    let mut decompressor = Decompressor::new();
    for input in inputs() {
        for level in [1, rng.random_range(2..=8), 9] {
            let ctx = format!("level {level}, len {}", input.len());
            let compressed = Compressor::new(Level::new(level).unwrap()).compress(&input);
            assert!(
                compressed.len() <= compress_bound(input.len()),
                "bound: {ctx}"
            );
            assert!(
                c_decompress(&compressed).unwrap() == input,
                "libbzip2: {ctx}"
            );
            assert!(
                rust_port_decompress(&compressed) == input,
                "libbz2-rs: {ctx}"
            );
            assert!(
                decompressor.decompress(&compressed).unwrap() == input,
                "{ctx}"
            );

            let mut out = vec![0; input.len()];
            let n = decompressor.decompress_into(&compressed, &mut out).unwrap();
            assert!(n == input.len() && out == input, "decompress_into: {ctx}");
            if !input.is_empty() {
                let short = decompressor.decompress_into(&compressed, &mut out[..n - 1]);
                assert_eq!(short, Err(Error::BufferTooSmall), "{ctx}");
            }
        }
    }
}

#[test]
fn decodes_reference_streams() {
    let mut decompressor = Decompressor::new();
    for input in inputs() {
        for level in [1, 9] {
            let compressed = c_compress(&input, level);
            assert!(
                decompressor.decompress(&compressed).unwrap() == input,
                "level {level}, len {}",
                input.len()
            );
        }
    }
}

#[test]
fn compress_into_respects_the_buffer() {
    let input = random_bytes(200_000);
    let mut compressor = Compressor::new(Level::FASTEST);
    let expected = compressor.compress(&input);
    let mut out = vec![0; compress_bound(input.len())];
    let n = compressor.compress_into(&input, &mut out).unwrap();
    assert_eq!(out[..n], expected);
    assert_eq!(
        compressor.compress_into(&input, &mut out[..n - 1]),
        Err(Error::BufferTooSmall)
    );
}

#[test]
fn streams_concatenate() {
    let (a, b) = (compressible(150_000), random_bytes(777));
    let mut stream = bzip2_turbo_rs::compress(&a, Level::FASTEST);
    stream.extend(c_compress(&b, 9));
    assert_eq!(
        bzip2_turbo_rs::decompress(&stream).unwrap(),
        [a, b].concat()
    );
}

#[test]
fn rejects_damaged_streams() {
    let mut rng = rand::rng();
    let mut decompressor = Decompressor::new();
    let input = compressible(150_000);
    let compressed = bzip2_turbo_rs::compress(&input, Level::FASTEST);

    let mut trailing = compressed.clone();
    trailing.push(0);
    assert_eq!(decompressor.decompress(&trailing), Err(Error::TrailingData));
    for len in [0, 1, 4, 20, compressed.len() / 2, compressed.len() - 1] {
        assert!(
            decompressor.decompress(&compressed[..len]).is_err(),
            "truncated to {len}"
        );
    }

    // Damage must surface as an error, never as a panic or a hang. Only
    // the final padding bits may flip unnoticed.
    for _ in 0..1000 {
        let mut damaged = compressed.clone();
        for _ in 0..rng.random_range(1..4) {
            let i = rng.random_range(0..damaged.len());
            damaged[i] ^= 1 << rng.random_range(0..8);
        }
        let result = decompressor.decompress(&damaged);
        assert!(result.is_err() || result.unwrap() == input);
    }
    for _ in 0..2000 {
        let mut garbage = random_bytes(rng.random_range(0..2000));
        if rng.random_bool(0.5) && garbage.len() >= 4 {
            garbage[..4].copy_from_slice(b"BZh9");
        }
        let mut out = vec![0; 4096];
        let _ = decompressor.decompress_into(&garbage, &mut out);
    }
}
