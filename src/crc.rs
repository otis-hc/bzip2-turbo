//! CRC-32/BZIP2: the ISO 3309 polynomial, MSB first, as bzip2 checks each
//! block and the stream.

use crc_turbo_rs::Digest;
use crc_turbo_rs::catalogue::CRC_32_BZIP2;

static CRC32: crc_turbo_rs::Crc<u32> = crc_turbo_rs::Crc::new(&CRC_32_BZIP2);

/// A running CRC; starts empty.
#[derive(Clone)]
pub(crate) struct Crc(Digest<'static, u32>);

impl Crc {
    pub(crate) const fn new() -> Self {
        Self(CRC32.digest())
    }

    pub(crate) fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    pub(crate) fn finish(&self) -> u32 {
        self.0.finalize()
    }
}

pub(crate) fn checksum(data: &[u8]) -> u32 {
    CRC32.checksum(data)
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

    #[test]
    fn check_value_and_pieces() {
        // The CRC-32/BZIP2 check value from the CRC catalogue.
        let mut crc = Crc::new();
        crc.update(b"123456789");
        assert_eq!(crc.finish(), 0xFC89_1918);

        let mut rng = rand::rng();
        let mut data = vec![0u8; rng.random_range(0..4096)];
        rng.fill(&mut data[..]);
        let split = rng.random_range(0..=data.len());
        let mut crc = Crc::new();
        crc.update(&data[..split]);
        crc.update(&data[split..]);
        assert_eq!(crc.finish(), checksum(&data));
    }
}
