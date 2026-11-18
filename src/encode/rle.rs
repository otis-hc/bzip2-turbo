//! The first run-length stage: 4 to 255 equal bytes become 4 of them and a
//! count of the rest.

use alloc::vec::Vec;

/// Appends `input`'s run-length coding to `block` while it stays within
/// `max` bytes, and returns how much of `input` that took. Runs never span
/// blocks, as decoders reset the run state at each one.
///
/// If `open`, more input may follow, so a run that reaches the end of
/// `input` short of 255 bytes is left out: it may go on.
pub(super) fn fill_block(input: &[u8], block: &mut Vec<u8>, max: usize, open: bool) -> usize {
    let mut pos = 0;
    while let Some(&byte) = input.get(pos) {
        let run = input[pos..]
            .iter()
            .take(255)
            .take_while(|&&b| b == byte)
            .count();
        if open && run < 255 && pos + run == input.len() {
            break;
        }
        if run < 4 {
            if block.len() + run > max {
                break;
            }
            block.extend(core::iter::repeat_n(byte, run));
        } else {
            if block.len() + 5 > max {
                break;
            }
            #[allow(clippy::cast_possible_truncation)] // run <= 255
            block.extend_from_slice(&[byte, byte, byte, byte, (run - 4) as u8]);
        }
        pos += run;
    }
    pos
}
