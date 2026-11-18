#![no_main]

use std::io::Read;

use bzip2_turbo_rs::{
    CompressStream, Compressor, DecompressStream, Decompressor, Flush, Level, Status,
    compress_bound,
};
use libfuzzer_sys::fuzz_target;

/// Caps decoded output, so a crafted stream can't exhaust memory.
const MAX_OUT: usize = 1 << 20;

fuzz_target!(|data: &[u8]| {
    let [mode, piece, data @ ..] = data else {
        return;
    };
    let level = Level::new(mode % 9 + 1).unwrap();
    let piece = usize::from(*piece) + 1;
    let mut decompressor = Decompressor::new();

    let compressed = Compressor::new(level).compress(data);
    assert!(compressed.len() <= compress_bound(data.len()));
    assert_eq!(decompressor.decompress(&compressed).unwrap(), data);
    assert_eq!(reference_decompress(&compressed).unwrap(), data);

    assert_eq!(compress_in_pieces(data, level, piece), compressed);
    assert_eq!(
        decompress_in_pieces(&compressed, piece).as_deref(),
        Some(data)
    );

    // Arbitrary bytes: no panic or hang, the streaming decoder accepts
    // exactly what the whole-buffer one does, and whatever we accept
    // libbzip2's Rust port decodes alike.
    let mut out = vec![0; MAX_OUT];
    let whole = decompressor
        .decompress_into(data, &mut out)
        .ok()
        .map(|n| out[..n].to_vec());
    if let Some(whole) = &whole {
        assert_eq!(reference_decompress(data).as_ref(), Some(whole));
    }
    let streamed = decompress_in_pieces(data, piece);
    if streamed.as_ref().is_none_or(|s| s.len() <= MAX_OUT) {
        assert_eq!(streamed, whole);
    }
});

fn compress_in_pieces(data: &[u8], level: Level, piece: usize) -> Vec<u8> {
    let mut stream = CompressStream::new(level);
    let (mut input, mut out, mut chunk) = (data, Vec::new(), vec![0; piece]);
    loop {
        let flush = if input.len() <= piece {
            Flush::Finish
        } else {
            Flush::None
        };
        let r = stream.compress(&input[..piece.min(input.len())], &mut chunk, flush);
        out.extend_from_slice(&chunk[..r.written]);
        input = &input[r.consumed..];
        if r.status == Status::StreamEnd {
            return out;
        }
    }
}

/// `None` if the stream is invalid or truncated, or its output passes
/// `MAX_OUT` by a piece.
fn decompress_in_pieces(data: &[u8], piece: usize) -> Option<Vec<u8>> {
    let mut stream = DecompressStream::new();
    let (mut input, mut out, mut chunk) = (data, Vec::new(), vec![0; piece]);
    loop {
        let fed = &input[..piece.min(input.len())];
        let r = stream.decompress(fed, &mut chunk).ok()?;
        out.extend_from_slice(&chunk[..r.written]);
        input = &input[r.consumed..];
        if r.status == Status::StreamEnd && input.is_empty() {
            return Some(out);
        }
        if (fed.is_empty() && r.written == 0) || out.len() > MAX_OUT {
            return None;
        }
    }
}

fn reference_decompress(stream: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    bzip2::read::MultiBzDecoder::new(stream)
        .take(MAX_OUT as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}
