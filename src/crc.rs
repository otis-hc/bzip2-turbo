//! CRC-32/BZIP2: the ISO 3309 polynomial, MSB first, as bzip2 checks each
//! block and the stream.

const POLY: u32 = 0x04C1_1DB7;

/// Slicing-by-16 tables: `TABLES[k][i]` is the CRC register after byte `i`
/// followed by `k` zero bytes.
static TABLES: [[u32; 256]; 16] = {
    let mut tables = [[0u32; 256]; 16];
    let mut i = 0;
    while i < 256 {
        #[allow(clippy::cast_possible_truncation)] // `i < 256`
        let mut crc = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000_0000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ POLY
            };
            bit += 1;
        }
        tables[0][i] = crc;
        i += 1;
    }
    let mut k = 1;
    while k < 16 {
        let mut i = 0;
        while i < 256 {
            let prev = tables[k - 1][i];
            tables[k][i] = (prev << 8) ^ tables[0][(prev >> 24) as usize];
            i += 1;
        }
        k += 1;
    }
    tables
};

/// A running CRC; starts empty.
#[derive(Clone, Copy)]
pub(crate) struct Crc(u32);

impl Crc {
    pub(crate) const fn new() -> Self {
        Self(u32::MAX)
    }

    pub(crate) fn update(&mut self, data: &[u8]) {
        let mut crc = self.0;
        let (chunks, tail) = data.as_chunks::<16>();
        for chunk in chunks {
            let head = crc ^ u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let mut next = 0;
            for (k, &byte) in head.to_be_bytes().iter().chain(&chunk[4..]).enumerate() {
                next ^= TABLES[15 - k][usize::from(byte)];
            }
            crc = next;
        }
        for &byte in tail {
            crc = (crc << 8) ^ TABLES[0][((crc >> 24) as u8 ^ byte) as usize];
        }
        self.0 = crc;
    }

    pub(crate) const fn finish(self) -> u32 {
        !self.0
    }
}

/// Folds a block's CRC into the stream's.
pub(crate) const fn combine(stream: u32, block: u32) -> u32 {
    stream.rotate_left(1) ^ block
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;
    use std::vec;

    fn bitwise(data: &[u8]) -> u32 {
        let mut crc = u32::MAX;
        for &byte in data {
            crc ^= u32::from(byte) << 24;
            for _ in 0..8 {
                crc = if crc & 0x8000_0000 == 0 {
                    crc << 1
                } else {
                    (crc << 1) ^ POLY
                };
            }
        }
        !crc
    }

    #[test]
    fn matches_bitwise_definition() {
        // The CRC-32/BZIP2 check value from the CRC catalogue.
        let mut crc = Crc::new();
        crc.update(b"123456789");
        assert_eq!(crc.finish(), 0xFC89_1918);

        let mut rng = rand::rng();
        for _ in 0..50 {
            let mut data = vec![0u8; rng.random_range(0..300)];
            rng.fill(&mut data[..]);
            let split = rng.random_range(0..=data.len());
            let mut crc = Crc::new();
            crc.update(&data[..split]);
            crc.update(&data[split..]);
            assert_eq!(crc.finish(), bitwise(&data));
        }
    }
}
