//! The keys down in a mono synth, so that letting one go falls back to the one held before it.

/// Keys remembered at once.
const MOST: usize = 16;

#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    keys: [u8; MOST],
    count: usize,
}

impl Held {
    /// `key` goes down, the newest of them all.
    pub fn press(&mut self, key: u8) {
        self.lift(key);
        if self.count == MOST {
            self.keys.copy_within(1.., 0);
            self.count -= 1;
        }
        self.keys[self.count] = key;
        self.count += 1;
    }

    /// `key` comes up; the newest still down, if any.
    pub fn lift(&mut self, key: u8) -> Option<u8> {
        if let Some(i) = self.keys[..self.count].iter().position(|k| *k == key) {
            self.keys.copy_within(i + 1..self.count, i);
            self.count -= 1;
        }
        self.keys[..self.count].last().copied()
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letting_go_falls_back_to_the_newest_key_still_down() {
        let mut h = Held::default();
        [60, 64, 67, 64].into_iter().for_each(|k| h.press(k));
        assert_eq!(h.lift(64), Some(67));
        assert_eq!(h.lift(60), Some(67));
        assert_eq!(h.lift(67), None);
        (0..40).for_each(|k| h.press(k));
        assert_eq!(h.lift(39), Some(38), "more keys than it keeps forget the oldest");
        h.clear();
        assert_eq!(h.lift(38), None);
    }
}
