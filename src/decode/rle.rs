//! Undoing the first run-length stage, into output of any size.

/// Expands each run of 4 equal bytes by the count byte after it. A run at
/// the very end of a block may lack its count, as libbzip2 allows.
pub(super) struct Rle1Decoder {
    /// Next byte of the block to expand.
    pos: usize,
    /// `block[pos..literal_end]` are literals. If `literal_end` is short of
    /// the block's end, a count byte is there.
    literal_end: usize,
    run_byte: u8,
    run_left: usize,
}

impl Rle1Decoder {
    pub(super) const fn new() -> Self {
        Self {
            pos: 0,
            literal_end: 0,
            run_byte: 0,
            run_left: 0,
        }
    }

    /// Starts on `block`.
    pub(super) const fn start(&mut self, block: &[u8]) {
        self.pos = 0;
        self.literal_end = literal_end(block, 0);
        self.run_left = 0;
    }

    pub(super) const fn is_done(&self, block: &[u8]) -> bool {
        self.run_left == 0 && self.pos == block.len()
    }

    /// Expands as much of the rest of `block` as fits in `out`, returning
    /// how many bytes it wrote.
    pub(super) fn expand(&mut self, block: &[u8], out: &mut [u8]) -> usize {
        let mut n = 0;
        loop {
            let k = self.run_left.min(out.len() - n);
            out[n..n + k].fill(self.run_byte);
            n += k;
            self.run_left -= k;
            if self.run_left > 0 {
                return n;
            }

            let k = (self.literal_end - self.pos).min(out.len() - n);
            out[n..n + k].copy_from_slice(&block[self.pos..self.pos + k]);
            n += k;
            self.pos += k;
            if self.pos < self.literal_end {
                return n;
            }

            let Some(&count) = block.get(self.pos) else {
                return n;
            };
            self.run_byte = block[self.pos - 1];
            self.run_left = usize::from(count);
            self.pos += 1;
            self.literal_end = literal_end(block, self.pos);
        }
    }
}

/// The end of the literals from `pos`: just past the next run of 4, or the
/// end of the block.
const fn literal_end(block: &[u8], mut pos: usize) -> usize {
    while pos + 4 <= block.len() {
        let byte = block[pos];
        if block[pos + 1] != byte {
            pos += 1;
        } else if block[pos + 2] != byte {
            pos += 2;
        } else if block[pos + 3] != byte {
            pos += 3;
        } else {
            return pos + 4;
        }
    }
    block.len()
}
