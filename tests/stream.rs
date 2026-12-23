//! The streaming encoder and decoder, fed in random pieces.
#![allow(clippy::unwrap_used, missing_docs)]

use bzip2_turbo_rs::{
    CompressStream, Compressor, DecompressStream, Error, Flush, Level, Status, compress,
};
use rand::RngExt;

mod common;
use common::{compressible, random_bytes};

/// A random piece length: often tiny, to stop mid-step and mid-run.
fn piece_len(max: usize) -> usize {
    let mut rng = rand::rng();
    let limit = if rng.random_bool(0.3) { 8 } else { 20_000 };
    rng.random_range(0..=max.min(limit))
}

/// Several blocks at level 1, with long runs that cross piece boundaries.
fn sample() -> Vec<u8> {
    [
        compressible(250_000),
        random_bytes(70_000),
        vec![0; 300_000],
        compressible(100_000),
    ]
    .concat()
}

/// Compresses `input` in random pieces into random-sized output.
fn compress_in_pieces(stream: &mut CompressStream, mut input: &[u8], flush: Flush) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = vec![0; 50_000];
    loop {
        let piece = piece_len(input.len());
        let room = 1 + piece_len(buf.len() - 1);
        let r = stream.compress(&input[..piece], &mut buf[..room], flush);
        out.extend_from_slice(&buf[..r.written]);
        input = &input[r.consumed..];
        let done = match flush {
            Flush::Finish => r.status == Status::StreamEnd,
            _ => input.is_empty() && r.written < room,
        };
        if done {
            return out;
        }
    }
}

/// Decompresses all of `input` in random pieces, until the input runs out
/// and the decoder has nothing more to write.
fn decompress_in_pieces(
    stream: &mut DecompressStream,
    mut input: &[u8],
    out: &mut Vec<u8>,
) -> Result<Status, Error> {
    let mut buf = vec![0; 50_000];
    loop {
        let piece = piece_len(input.len());
        let room = 1 + piece_len(buf.len() - 1);
        let r = stream.decompress(&input[..piece], &mut buf[..room])?;
        out.extend_from_slice(&buf[..r.written]);
        input = &input[r.consumed..];
        if input.is_empty() && r.written < room {
            return Ok(r.status);
        }
    }
}

#[test]
fn unflushed_stream_matches_whole_buffer() {
    let data = sample();
    let level = Level::new(rand::rng().random_range(1..=3)).unwrap();
    let mut stream = CompressStream::new(level);
    let mut streamed = compress_in_pieces(&mut stream, &data, Flush::None);
    streamed.extend(compress_in_pieces(&mut stream, &[], Flush::Finish));
    assert_eq!(streamed, Compressor::new(level).compress(&data));
}

#[test]
fn block_flushes_roundtrip() {
    let mut rng = rand::rng();
    let data = sample();
    let mut encoder = CompressStream::new(Level::FASTEST);
    let mut compressed = Vec::new();
    let mut sent = 0;
    while sent < data.len() {
        let end = (sent + rng.random_range(0..200_000)).min(data.len());
        compressed.extend(compress_in_pieces(
            &mut encoder,
            &data[sent..end],
            Flush::Block,
        ));
        sent = end;
    }
    compressed.extend(compress_in_pieces(&mut encoder, &[], Flush::Finish));

    let mut out = Vec::new();
    let mut decoder = DecompressStream::new();
    assert_eq!(
        decompress_in_pieces(&mut decoder, &compressed, &mut out),
        Ok(Status::StreamEnd)
    );
    assert_eq!(out, data);
}

#[test]
fn decoder_reads_concatenated_streams_and_stops_at_their_end() {
    let (a, b) = (sample(), random_bytes(5000));
    let mut streams = compress(&a, Level::FASTEST);
    streams.extend(compress(&b, Level::BEST));
    let mut stream = DecompressStream::new();
    let mut out = Vec::new();

    let (head, last) = streams.split_at(streams.len() - 1);
    assert_eq!(
        decompress_in_pieces(&mut stream, head, &mut out),
        Ok(Status::Ok)
    );
    let r = stream.decompress(last, &mut [0; 1]).unwrap();
    assert_eq!((r.consumed, r.status), (1, Status::StreamEnd));
    assert_eq!(out, [a, b].concat());
    assert_eq!(
        stream.decompress(b"junk", &mut [0; 16]),
        Err(Error::TrailingData)
    );
}

#[test]
fn decoder_stays_failed_until_reset() {
    let data = compressible(5000);
    let good = compress(&data, Level::FASTEST);
    let mut bad = good.clone();
    bad[10] ^= 1; // the block's CRC
    let mut stream = DecompressStream::new();
    let mut out = vec![0; data.len() + 1];
    for input in [&bad[..], &good, &[]] {
        assert_eq!(
            stream.decompress(input, &mut out),
            Err(Error::ChecksumMismatch)
        );
    }
    stream.reset();
    let r = stream.decompress(&good, &mut out).unwrap();
    assert_eq!((r.written, r.status), (data.len(), Status::StreamEnd));
    assert_eq!(out[..r.written], data);
}

/// A writer that takes a few bytes at a time and is often not ready.
#[cfg(feature = "std")]
struct Reluctant(Vec<u8>);

#[cfg(feature = "std")]
impl std::io::Write for Reluctant {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut rng = rand::rng();
        if rng.random_bool(0.3) {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        let n = buf.len().min(rng.random_range(1..5000));
        self.0.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(feature = "std")]
#[test]
fn io_encoder_retries_after_writer_errors() {
    use std::io::Write;

    let data = random_bytes(300_000);
    let mut encoder = bzip2_turbo_rs::io::Encoder::new(Reluctant(Vec::new()), Level::FASTEST);
    let mut rest = &data[..];
    while !rest.is_empty() {
        if let Ok(n) = encoder.write(&rest[..rest.len().min(70_000)]) {
            rest = &rest[n..];
        }
    }
    while encoder.flush().is_err() {}

    // `finish` can't be retried, so the stream is checked up to its end.
    let mut out = Vec::new();
    let status = decompress_in_pieces(&mut DecompressStream::new(), &encoder.get_ref().0, &mut out);
    assert_eq!(status, Ok(Status::Ok));
    assert!(data.starts_with(&out) && out.len() > data.len() / 2);
}

#[cfg(feature = "std")]
#[test]
fn io_adapters_roundtrip() {
    use std::io::{BufReader, ErrorKind, Read, Write};

    let mut rng = rand::rng();
    let data = compressible(400_000);
    let mut encoder = bzip2_turbo_rs::io::Encoder::new(Vec::new(), Level::FASTEST);
    for piece in data.chunks(rng.random_range(1..70_000)) {
        encoder.write_all(piece).unwrap();
    }
    encoder.flush().unwrap();
    let compressed = encoder.finish().unwrap();

    let reader = BufReader::with_capacity(rng.random_range(1..5000), &compressed[..]);
    let mut decoded = Vec::new();
    bzip2_turbo_rs::io::Decoder::new(reader)
        .read_to_end(&mut decoded)
        .unwrap();
    assert_eq!(decoded, data);

    let truncated = &compressed[..compressed.len() - 1];
    let error = bzip2_turbo_rs::io::Decoder::new(truncated)
        .read_to_end(&mut Vec::new())
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
}
