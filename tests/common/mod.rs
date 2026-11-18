//! Test data shared by the integration tests.

use rand::RngExt;

/// Random data with repeated structure: literal runs from a random-sized
/// alphabet, copies of earlier data, and runs of one byte around the RLE1
/// limits (4 and 255).
pub(crate) fn compressible(len: usize) -> Vec<u8> {
    let mut rng = rand::rng();
    let alphabet = rng.random_range(1..=256u32);
    let mut data = Vec::with_capacity(len);
    while data.len() < len {
        let left = len - data.len();
        match rng.random_range(0..8) {
            0 => {
                let byte: u8 = rng.random();
                let run = *[3, 4, 5, 254, 255, 256, 259, 1000]
                    .get(rng.random_range(0..8))
                    .unwrap();
                data.extend(std::iter::repeat_n(byte, run.min(left)));
            }
            1..4 if !data.is_empty() => {
                let dist = rng.random_range(1..=data.len().min(40_000));
                for _ in 0..rng.random_range(1..300).min(left) {
                    data.push(data[data.len() - dist]);
                }
            }
            _ => {
                for _ in 0..rng.random_range(1..30).min(left) {
                    data.push(u8::try_from(rng.random_range(0..alphabet)).unwrap());
                }
            }
        }
    }
    data
}

pub(crate) fn random_bytes(len: usize) -> Vec<u8> {
    let mut data = vec![0; len];
    rand::rng().fill(&mut data[..]);
    data
}
