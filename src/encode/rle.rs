//! The first run-length stage: 4 to 255 equal bytes become 4 of them and a
//! count of the rest.

use alloc::vec::Vec;

use crate::runs::first_run;

/// Appends `input`'s run-length coding to `block` while it stays within
/// `max` bytes, and returns how much of `input` that took. Runs never span
/// blocks, as decoders reset the run state at each one.
///
/// If `open`, more input may follow, so a run that reaches the end of
/// `input` short of 255 bytes is left out: it may go on.
pub(super) fn fill_block(input: &[u8], block: &mut Vec<u8>, max: usize, open: bool) -> usize {
    let mut pos = 0;
    loop {
        // Literals, up to the next run of 4. They're cut only between
        // groups of equal bytes, and an open input's last group may go on.
        let room = max - block.len();
        // Three extra bytes cover a run starting in the last free slot.
        let rest = &input[pos..];
        let mut end = pos + first_run(&rest[..rest.len().min(room + 3)]);
        let full = end - pos > room;
        if full {
            end = pos + room;
            while end > pos && input[end - 1] == input[end] {
                end -= 1;
            }
        }
        let tail = open && end == input.len();
        if tail && !full {
            while end > pos && input[end - 1] == input[input.len() - 1] {
                end -= 1;
            }
        }
        block.extend_from_slice(&input[pos..end]);
        pos = end;
        let Some(&byte) = input.get(pos) else {
            return pos;
        };
        if full || tail || block.len() + 5 > max {
            return pos;
        }
        let run = input[pos..]
            .iter()
            .take(255)
            .take_while(|&&b| b == byte)
            .count();
        if open && run < 255 && pos + run == input.len() {
            return pos;
        }
        #[allow(clippy::cast_possible_truncation)] // run <= 255
        block.extend_from_slice(&[byte, byte, byte, byte, (run - 4) as u8]);
        pos += run;
    }
}
