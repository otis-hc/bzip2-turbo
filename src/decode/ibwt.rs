//! The inverse Burrows–Wheeler transform.
//!
//! It follows one chain of dependent loads over megabytes, so its speed is
//! memory latency. To hide that, the chain is cut into pieces at evenly
//! spaced rows, [`LANES`] pieces are followed at once, and joining them
//! puts the block in order. The join walks whatever part of a piece the
//! lanes left, so they may stop anywhere.

use alloc::vec::Vec;

/// Pieces followed at once.
const LANES: usize = 8;
/// Rows between cuts: short enough that little is left once the lanes run
/// out of pieces to start.
const CUT_EVERY: usize = 1024;
/// Set in the entry of a row that starts a piece, whose number is the rest.
/// Other entries are `(next row << 8) | byte`, below 2^28.
const MARK: u32 = 1 << 31;

/// `buf[at..at + len]`, then the bytes from `entry` on, up to a marked
/// entry: the piece that follows.
#[derive(Clone, Copy)]
struct Piece {
    at: usize,
    len: usize,
    entry: u32,
}

impl Piece {
    /// Ends the lane's part of the piece at `buf[end]`, with `entry` next.
    const fn stop(&mut self, end: usize, entry: u32) {
        self.len = end - self.at;
        self.entry = entry;
    }
}

pub(super) struct InverseBwt {
    pieces: Vec<Piece>,
    buf: Vec<u8>,
}

impl InverseBwt {
    pub(super) const fn new() -> Self {
        Self {
            pieces: Vec::new(),
            buf: Vec::new(),
        }
    }

    /// Undoes the BWT of the last column in `tt`, one byte to an entry,
    /// whose row `orig_ptr` is the block, into `out`. Overwrites `tt`.
    ///
    /// A column that isn't the BWT of anything gives the bytes libbzip2
    /// gives: the chain from `orig_ptr`, repeated if it's a shorter cycle.
    pub(super) fn run(&mut self, tt: &mut [u32], orig_ptr: usize, out: &mut Vec<u8>) {
        link(tt);
        self.cut(tt, (tt[orig_ptr] >> 8) as usize);
        self.follow(tt);
        self.join(tt, out);
    }

    /// Cuts the chain at `first`, which starts piece 0, and every
    /// [`CUT_EVERY`] rows.
    #[allow(clippy::cast_possible_truncation)] // pieces < 2^10
    fn cut(&mut self, tt: &mut [u32], first: usize) {
        self.pieces.clear();
        for row in core::iter::once(first).chain((0..tt.len()).step_by(CUT_EVERY)) {
            let entry = tt[row];
            if entry & MARK == 0 {
                tt[row] = MARK | self.pieces.len() as u32;
                let (at, len) = (0, 0);
                self.pieces.push(Piece { at, len, entry });
            }
        }
    }

    /// Follows [`LANES`] pieces at once, each lane into its own part of
    /// `buf`, until a lane finds no piece left to start.
    #[allow(clippy::cast_possible_truncation)] // the low 8 bits are the byte
    fn follow(&mut self, tt: &[u32]) {
        if self.pieces.len() < LANES {
            return;
        }
        let room = tt.len() / LANES;
        self.buf.resize(tt.len(), 0);
        let mut parts = self.buf.chunks_exact_mut(room);
        let mut parts: [&mut [u8]; LANES] =
            core::array::from_fn(|_| parts.next().unwrap_or_default());

        let mut running: [usize; LANES] = core::array::from_fn(|lane| lane);
        let mut entries = running.map(|piece| self.pieces[piece].entry);
        for (lane, piece) in self.pieces[..LANES].iter_mut().enumerate() {
            piece.at = lane * room;
        }
        let mut unstarted = LANES..self.pieces.len();
        let mut done = 0;
        let mut starved = false;
        while done < room && !starved {
            for (entry, part) in entries.iter_mut().zip(&mut parts) {
                part[done] = *entry as u8;
                *entry = tt[(*entry >> 8) as usize];
            }
            done += 1;
            if entries.iter().fold(0, |any, entry| any | entry) & MARK == 0 {
                continue;
            }
            for lane in 0..LANES {
                if entries[lane] & MARK == 0 {
                    continue;
                }
                let Some(next) = unstarted.next() else {
                    starved = true;
                    break;
                };
                let at = lane * room + done;
                self.pieces[running[lane]].stop(at, entries[lane]);
                self.pieces[next].at = at;
                entries[lane] = self.pieces[next].entry;
                running[lane] = next;
            }
        }
        for lane in 0..LANES {
            self.pieces[running[lane]].stop(lane * room + done, entries[lane]);
        }
    }

    /// Puts the pieces in order from piece 0, walking what the lanes left.
    #[allow(clippy::cast_possible_truncation)] // the low 8 bits are the byte
    fn join(&self, tt: &[u32], out: &mut Vec<u8>) {
        out.clear();
        out.reserve(tt.len());
        let mut piece = self.pieces[0];
        loop {
            let len = piece.len.min(tt.len() - out.len());
            out.extend_from_slice(&self.buf[piece.at..piece.at + len]);
            let mut entry = piece.entry;
            while entry & MARK == 0 && out.len() < tt.len() {
                out.push(entry as u8);
                entry = tt[(entry >> 8) as usize];
            }
            if out.len() == tt.len() {
                return;
            }
            piece = self.pieces[(entry & !MARK) as usize];
        }
    }
}

/// Adds to each entry of the last column the row of the rotation one byte
/// further on.
#[allow(clippy::cast_possible_truncation)] // rows < 2^20
fn link(tt: &mut [u32]) {
    let mut counts = [0u32; 256];
    for &entry in tt.iter() {
        counts[entry as usize & 0xFF] += 1;
    }
    let mut next = [0u32; 256];
    let mut sum = 0;
    for (slot, &count) in next.iter_mut().zip(&counts) {
        *slot = sum;
        sum += count;
    }
    for i in 0..tt.len() {
        let row = &mut next[tt[i] as usize & 0xFF];
        tt[*row as usize] |= (i as u32) << 8;
        *row += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;

    /// Any column, whether or not it's the BWT of something, gives the
    /// chain walked one row at a time.
    #[test]
    fn matches_a_plain_walk() {
        let mut rng = rand::rng();
        let mut inverse = InverseBwt::new();
        let mut out = Vec::new();
        for _ in 0..200 {
            let len = rng.random_range(1..40_000usize);
            // A sorted column has only cycles of one row.
            let sorted = rng.random_range(0..=len);
            let alphabet = rng.random_range(1..=256u32);
            let mut tt: Vec<u32> = (0..len).map(|_| rng.random_range(0..alphabet)).collect();
            tt[..sorted].sort_unstable();
            let orig_ptr = rng.random_range(0..len);

            let mut linked = tt.clone();
            link(&mut linked);
            let mut row = orig_ptr;
            let plain: Vec<u8> = (0..len)
                .map(|_| {
                    row = (linked[row] >> 8) as usize;
                    linked[row].to_le_bytes()[0]
                })
                .collect();
            inverse.run(&mut tt, orig_ptr, &mut out);
            assert!(out == plain, "len {len}, orig_ptr {orig_ptr}");
        }
    }
}
