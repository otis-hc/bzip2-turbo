//! Throughput of `bzip2-turbo-rs` against the C libbzip2 (through `bzip2`
//! 0.5), its Rust port `libbz2-rs-sys` (through `bzip2` 0.6), the 7-Zip
//! port `bzip2-turbo` and, for decompression, `bzip2-rs`, on files of the
//! Silesia corpus.
//!
//! `bzip2-turbo-rs` compresses and decompresses through its reusable state
//! into caller-owned buffers. libbzip2 has no way to reset a stream, so
//! both of its builds set one up per call, as every user of them does.
//! `bzip2-turbo` also sets up an encoder per call, on one thread, and
//! decodes through its `Read` adapter as `bzip2-rs` does. Every decoder decodes the
//! same stream, libbzip2's at level 9, so they all do the same work.
//!
//! The corpus is read from `BENCH_CORPUS` (default `target/silesia`); see the
//! README for fetching it. `BENCH_FILES` picks files and `BENCH_LEVELS`
//! levels, both comma-separated.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    missing_docs,
    clippy::too_many_lines,
    clippy::cast_precision_loss // ratios of corpus file sizes
)]

use criterion::{
    BenchmarkId, Criterion, SamplingMode, Throughput, criterion_group, criterion_main,
};
use std::env;
use std::hint::black_box;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use bzip2_turbo_rs::{Compressor, Decompressor, Level, compress_bound};

/// Whether `BENCH_TARGET` (comma-separated, default `turbo`) selects `target`.
/// Targets: `turbo`, `c` (libbzip2), `rs` (libbz2-rs-sys), `bzip2turbo`,
/// `bzip2rs`, `all`.
fn should_run(target: &str) -> bool {
    let targets = env::var("BENCH_TARGET").unwrap_or_else(|_| "turbo".to_string());
    targets
        .split(',')
        .map(str::trim)
        .any(|t| t.eq_ignore_ascii_case(target) || t.eq_ignore_ascii_case("all"))
}

fn env_list(name: &str, default: &str) -> Vec<String> {
    env::var(name)
        .unwrap_or_else(|_| default.to_string())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn corpus() -> Vec<(String, Vec<u8>)> {
    let dir =
        PathBuf::from(env::var("BENCH_CORPUS").unwrap_or_else(|_| "target/silesia".to_string()));
    env_list("BENCH_FILES", "dickens,ooffice,xml,x-ray")
        .into_iter()
        .map(|name| {
            let path = dir.join(&name);
            let data = std::fs::read(&path)
                .map_err(|e| format!("{}: {e} (see README, Benchmarks)", path.display()))
                .unwrap();
            (name, data)
        })
        .collect()
}

fn levels() -> Vec<u8> {
    env_list("BENCH_LEVELS", "1,9")
        .iter()
        .map(|l| l.parse().expect("BENCH_LEVELS"))
        .collect()
}

fn c_compress(input: &[u8], out: &mut [u8], level: u8) -> usize {
    let mut c = bzip2_c::Compress::new(bzip2_c::Compression::new(level.into()), 30);
    let status = c.compress(input, out, bzip2_c::Action::Finish).unwrap();
    assert_eq!(status, bzip2_c::Status::StreamEnd);
    usize::try_from(c.total_out()).unwrap()
}

fn c_decompress(input: &[u8], out: &mut [u8]) -> usize {
    let mut d = bzip2_c::Decompress::new(false);
    let status = d.decompress(input, out).unwrap();
    assert_eq!(status, bzip2_c::Status::StreamEnd);
    usize::try_from(d.total_out()).unwrap()
}

fn rs_compress(input: &[u8], out: &mut [u8], level: u8) -> usize {
    let mut c = bzip2::Compress::new(bzip2::Compression::new(level.into()), 30);
    let status = c.compress(input, out, bzip2::Action::Finish).unwrap();
    assert_eq!(status, bzip2::Status::StreamEnd);
    usize::try_from(c.total_out()).unwrap()
}

fn rs_decompress(input: &[u8], out: &mut [u8]) -> usize {
    let mut d = bzip2::Decompress::new(false);
    let status = d.decompress(input, out).unwrap();
    assert_eq!(status, bzip2::Status::StreamEnd);
    usize::try_from(d.total_out()).unwrap()
}

fn bzip2turbo_compress(input: &[u8], out: &mut [u8], level: u8) -> usize {
    let options = bzip2_turbo::EncoderOptions {
        level: level.into(),
        threads: 1,
        block_size: Some(u32::from(level) * 100_000),
        passes: None,
    };
    let capacity = out.len();
    let mut encoder = bzip2_turbo::Encoder::new(out, options);
    encoder.write_all(input).unwrap();
    capacity - encoder.finish().unwrap().len()
}

fn bzip2turbo_decompress(input: &[u8], out: &mut [u8]) -> usize {
    bzip2_turbo::Decoder::new(input).read_exact(out).unwrap();
    out.len()
}

fn bzip2rs_decompress(input: &[u8], out: &mut [u8]) -> usize {
    let mut reader = bzip2_rs::DecoderReader::new(input);
    reader.read_exact(out).unwrap();
    out.len()
}

/// Prints every candidate's compressed size per file and level, and checks
/// each decoder against the input once.
fn report_ratios(files: &[(String, Vec<u8>)], levels: &[u8], reference: &[Vec<u8>]) {
    println!("\nCompressed size, % of input (lower is better):");
    println!(
        "{:<10} {:>5} {:>9} {:>9} {:>9} {:>11}",
        "file", "level", "turbo-rs", "libbzip2", "libbz2-rs", "bzip2-turbo"
    );
    for (name, data) in files {
        let mut out = vec![0; compress_bound(data.len())];
        for &level in levels {
            let turbo = Compressor::new(Level::new(level).unwrap())
                .compress_into(data, &mut out)
                .unwrap();
            let mut decoded = vec![0; data.len()];
            assert_eq!(c_decompress(&out[..turbo], &mut decoded), data.len());
            assert!(decoded == *data, "turbo output doesn't round-trip");

            let bzip2turbo = bzip2turbo_compress(data, &mut out, level);
            assert_eq!(c_decompress(&out[..bzip2turbo], &mut decoded), data.len());
            assert!(decoded == *data, "bzip2-turbo output doesn't round-trip");

            let c = c_compress(data, &mut out, level);
            let rs = rs_compress(data, &mut out, level);
            let pct = |n: usize| format!("{:.2}%", 100.0 * n as f64 / data.len() as f64);
            println!(
                "{name:<10} {level:>5} {:>9} {:>9} {:>9} {:>11}",
                pct(turbo),
                pct(c),
                pct(rs),
                pct(bzip2turbo)
            );
        }
    }
    println!();

    for ((_, data), stream) in files.iter().zip(reference) {
        let mut out = vec![0; data.len()];
        assert_eq!(&Decompressor::new().decompress(stream).unwrap(), data);
        assert_eq!(rs_decompress(stream, &mut out), data.len());
        assert!(out == *data, "libbz2-rs output differs");
        assert_eq!(bzip2turbo_decompress(stream, &mut out), data.len());
        assert!(out == *data, "bzip2-turbo output differs");
        assert_eq!(bzip2rs_decompress(stream, &mut out), data.len());
        assert!(out == *data, "bzip2-rs output differs");
    }
}

fn bench_comparison(c: &mut Criterion) {
    let files = corpus();
    let levels = levels();

    let reference: Vec<Vec<u8>> = files
        .iter()
        .map(|(_, data)| {
            let mut out = vec![0; compress_bound(data.len())];
            let n = c_compress(data, &mut out, 9);
            out.truncate(n);
            out
        })
        .collect();
    report_ratios(&files, &levels, &reference);

    let mut group = c.benchmark_group("Bzip2_Performances");
    group.warm_up_time(Duration::from_secs(2));
    group.measurement_time(Duration::from_secs(8));
    group.sample_size(10);
    group.sampling_mode(SamplingMode::Flat);
    group.noise_threshold(0.05);

    for ((name, data), stream) in files.iter().zip(&reference) {
        // Throughput counts uncompressed bytes for both directions.
        group.throughput(Throughput::Bytes(data.len() as u64));
        let mut out = vec![0; compress_bound(data.len())];

        for &level in &levels {
            if should_run("turbo") {
                let mut compressor = Compressor::new(Level::new(level).unwrap());
                group.bench_with_input(
                    BenchmarkId::new(format!("Compress/Turbo/L{level}"), name),
                    data,
                    |b, d| b.iter(|| compressor.compress_into(black_box(d), black_box(&mut out))),
                );
            }
            if should_run("c") {
                group.bench_with_input(
                    BenchmarkId::new(format!("Compress/Libbzip2/L{level}"), name),
                    data,
                    |b, d| b.iter(|| c_compress(black_box(d), black_box(&mut out), level)),
                );
            }
            if should_run("rs") {
                group.bench_with_input(
                    BenchmarkId::new(format!("Compress/Libbz2Rs/L{level}"), name),
                    data,
                    |b, d| b.iter(|| rs_compress(black_box(d), black_box(&mut out), level)),
                );
            }
            if should_run("bzip2turbo") {
                group.bench_with_input(
                    BenchmarkId::new(format!("Compress/Bzip2Turbo/L{level}"), name),
                    data,
                    |b, d| b.iter(|| bzip2turbo_compress(black_box(d), black_box(&mut out), level)),
                );
            }
        }

        let mut decoded = vec![0; data.len()];
        if should_run("turbo") {
            let mut decompressor = Decompressor::new();
            group.bench_with_input(
                BenchmarkId::new("Decompress/Turbo", name),
                stream,
                |b, s| {
                    b.iter(|| decompressor.decompress_into(black_box(s), black_box(&mut decoded)));
                },
            );
        }
        if should_run("c") {
            group.bench_with_input(
                BenchmarkId::new("Decompress/Libbzip2", name),
                stream,
                |b, s| b.iter(|| c_decompress(black_box(s), black_box(&mut decoded))),
            );
        }
        if should_run("rs") {
            group.bench_with_input(
                BenchmarkId::new("Decompress/Libbz2Rs", name),
                stream,
                |b, s| b.iter(|| rs_decompress(black_box(s), black_box(&mut decoded))),
            );
        }
        if should_run("bzip2turbo") {
            group.bench_with_input(
                BenchmarkId::new("Decompress/Bzip2Turbo", name),
                stream,
                |b, s| b.iter(|| bzip2turbo_decompress(black_box(s), black_box(&mut decoded))),
            );
        }
        if should_run("bzip2rs") {
            group.bench_with_input(
                BenchmarkId::new("Decompress/Bzip2Rs", name),
                stream,
                |b, s| b.iter(|| bzip2rs_decompress(black_box(s), black_box(&mut decoded))),
            );
        }
    }

    group.finish();
}

criterion_group!(benches, bench_comparison);
criterion_main!(benches);
