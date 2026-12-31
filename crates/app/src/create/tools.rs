//! The rack's step tools: fills and rotations of one channel's steps.

/// The rack's step tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Every(u8),
    Left,
    Right,
    Clear,
}

pub const FILLS: [(&str, Fill); 6] = [
    ("FILL 2", Fill::Every(2)),
    ("FILL 4", Fill::Every(4)),
    ("FILL 8", Fill::Every(8)),
    ("< ROTATE", Fill::Left),
    ("ROTATE >", Fill::Right),
    ("CLEAR", Fill::Clear),
];

/// Runs a step tool on one channel's steps.
pub fn fill(steps: &mut [u8], f: Fill) {
    match f {
        Fill::Every(n) => {
            for (k, v) in steps.iter_mut().enumerate() {
                *v = if k % usize::from(n.max(1)) == 0 { 100 } else { 0 };
            }
        }
        Fill::Left if !steps.is_empty() => steps.rotate_left(1),
        Fill::Right if !steps.is_empty() => steps.rotate_right(1),
        Fill::Clear => steps.fill(0),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_and_rotations() {
        let mut s = [0u8; 8];
        fill(&mut s, Fill::Every(4));
        assert_eq!(s, [100, 0, 0, 0, 100, 0, 0, 0]);
        fill(&mut s, Fill::Right);
        assert_eq!(s[1], 100);
        fill(&mut s, Fill::Clear);
        assert!(s.iter().all(|&v| v == 0));
    }
}
