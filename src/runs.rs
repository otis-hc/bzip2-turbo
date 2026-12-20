//! Runs of 4, which the first run-length stage codes with a count.

/// Where the first run of 4 equal bytes in `s` starts, or `s.len()`.
///
/// A run starting in `i..i + 4` holds `s[i + 3]`, and one starting before
/// `i + 3` also holds `s[i + 2]`, so the scan mostly steps 3 bytes.
pub(crate) fn first_run(s: &[u8]) -> usize {
    let mut i = 0;
    while let Some(&[a, b, c, d]) = s.get(i..i + 4).and_then(|w| w.first_chunk()) {
        if c != d {
            i += 3;
        } else if b != c {
            i += 2;
        } else if a != b {
            i += 1;
        } else {
            return i;
        }
    }
    s.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;
    use std::vec::Vec;

    #[test]
    fn finds_the_first_run_of_4() {
        let mut rng = rand::rng();
        for _ in 0..2000 {
            let s: Vec<u8> = (0..rng.random_range(0..64))
                .map(|_| rng.random_range(0..2))
                .collect();
            let naive = s
                .windows(4)
                .position(|w| w.iter().all(|&b| b == w[0]))
                .unwrap_or(s.len());
            assert_eq!(first_run(&s), naive, "{s:?}");
        }
    }
}
