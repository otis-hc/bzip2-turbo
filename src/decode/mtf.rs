//! The move-to-front list of the bytes a block uses.

/// Positions moved within one `u128`; deeper ones go through `memmove`.
const NEAR: usize = 16;

#[derive(Clone)]
pub(super) struct MtfList([u8; 256]);

impl MtfList {
    /// The list of `bytes`, in order.
    pub(super) fn new(bytes: &[u8]) -> Self {
        let mut list = [0; 256];
        list[..bytes.len()].copy_from_slice(bytes);
        Self(list)
    }

    pub(super) const fn front(&self) -> u8 {
        self.0[0]
    }

    /// Moves the byte at `pos` to the front and returns it.
    pub(super) fn take(&mut self, pos: usize) -> u8 {
        let byte = self.0[pos];
        self.move_to_front(pos, byte);
        byte
    }

    fn move_to_front(&mut self, pos: usize, byte: u8) {
        if pos < NEAR {
            let near = &mut self.0.as_chunks_mut::<NEAR>().0[0];
            let old = u128::from_le_bytes(*near);
            let moved = (old << 8) | u128::from(byte);
            let keep = (u128::MAX << (8 * pos)) << 8;
            *near = ((moved & !keep) | (old & keep)).to_le_bytes();
        } else {
            self.0.copy_within(..pos, 1);
            self.0[0] = byte;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;
    use std::vec::Vec;

    #[test]
    fn matches_a_plain_list() {
        let mut rng = rand::rng();
        let mut plain: Vec<u8> = (0..=255).filter(|_| rng.random_bool(0.7)).collect();
        let mut list = MtfList::new(&plain);
        for _ in 0..10_000 {
            let pos = rng.random_range(1..plain.len());
            let byte = plain.remove(pos);
            plain.insert(0, byte);
            assert_eq!(list.take(pos), byte);
            assert_eq!(list.front(), plain[0]);
        }
        assert_eq!(MtfList::new(&plain).0, list.0);
    }
}
