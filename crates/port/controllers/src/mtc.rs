//! MIDI Time Code: hours, minutes, seconds and frames carried as eight quarter-frame messages over two frames, or
//! whole in one SysEx when the position jumps. Read from gear that leads, and sent to gear that follows.

/// The frame rates time code knows; `Drop30` is 29.97 frames a second with frame numbers skipped to keep step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rate {
    Fps24,
    Fps25,
    Drop30,
    Fps30,
}

impl Rate {
    fn code(self) -> u8 {
        self as u8
    }

    fn from_code(code: u8) -> Self {
        [Rate::Fps24, Rate::Fps25, Rate::Drop30, Rate::Fps30][usize::from(code & 3)]
    }

    pub fn fps(self) -> f64 {
        match self {
            Rate::Fps24 => 24.0,
            Rate::Fps25 => 25.0,
            Rate::Drop30 => 30000.0 / 1001.0,
            Rate::Fps30 => 30.0,
        }
    }

    fn nominal(self) -> u32 {
        match self {
            Rate::Fps24 => 24,
            Rate::Fps25 => 25,
            _ => 30,
        }
    }

    /// Seconds between two quarter-frame messages.
    pub fn quarter_gap(self) -> f64 {
        1.0 / (self.fps() * 4.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
}

impl Time {
    pub fn from_seconds(at: f64, rate: Rate) -> Self {
        let mut n = (at.max(0.0) * rate.fps() + 1e-6) as u32;
        if rate == Rate::Drop30 {
            let (tens, rest) = (n / 17982, n % 17982);
            n += 18 * tens + if rest > 1 { 2 * ((rest - 2) / 1798) } else { 0 };
        }
        let fps = rate.nominal();
        let secs = n / fps;
        Time {
            hours: (secs / 3600 % 24) as u8,
            minutes: (secs / 60 % 60) as u8,
            seconds: (secs % 60) as u8,
            frames: (n % fps) as u8,
        }
    }

    pub fn seconds(self, rate: Rate) -> f64 {
        let whole = u32::from(self.hours) * 3600 + u32::from(self.minutes) * 60 + u32::from(self.seconds);
        let mut n = whole * rate.nominal() + u32::from(self.frames);
        if rate == Rate::Drop30 {
            let minutes = u32::from(self.hours) * 60 + u32::from(self.minutes);
            n -= 2 * (minutes - minutes / 10);
        }
        f64::from(n) / rate.fps()
    }
}

/// Quarter-frame message `piece` (0 to 7) of `time`.
pub fn quarter(time: Time, rate: Rate, piece: u8) -> [u8; 2] {
    let nibble = match piece & 7 {
        0 => time.frames & 0xF,
        1 => time.frames >> 4,
        2 => time.seconds & 0xF,
        3 => time.seconds >> 4,
        4 => time.minutes & 0xF,
        5 => time.minutes >> 4,
        6 => time.hours & 0xF,
        _ => rate.code() << 1 | (time.hours >> 4) & 1,
    };
    [0xF1, (piece & 7) << 4 | nibble]
}

/// The full-frame SysEx that places followers at `time` at once.
pub fn full(time: Time, rate: Rate) -> [u8; 10] {
    [0xF0, 0x7F, 0x7F, 0x01, 0x01, rate.code() << 5 | time.hours, time.minutes, time.seconds, time.frames, 0xF7]
}

/// Puts together the time code arriving from a leader.
#[derive(Default)]
pub struct Reader {
    nibbles: [u8; 8],
    next: u8,
}

impl Reader {
    /// The position and rate a message completes; quarter frames give one every two frames.
    pub fn message(&mut self, m: &[u8]) -> Option<(f64, Rate)> {
        match m {
            [0xF0, 0x7F, _, 0x01, 0x01, hr, mn, sc, fr, 0xF7] => {
                self.next = 0;
                let rate = Rate::from_code(hr >> 5);
                let t = Time { hours: hr & 0x1F, minutes: *mn, seconds: *sc, frames: *fr };
                Some((t.seconds(rate), rate))
            }
            [0xF1, d] => {
                let piece = d >> 4;
                if piece != self.next {
                    self.next = 0;
                    return None;
                }
                self.nibbles[usize::from(piece)] = d & 0xF;
                self.next = (piece + 1) % 8;
                (piece == 7).then(|| {
                    let n = &self.nibbles;
                    let rate = Rate::from_code(n[7] >> 1);
                    let t = Time {
                        frames: n[0] | n[1] << 4,
                        seconds: n[2] | n[3] << 4,
                        minutes: n[4] | n[5] << 4,
                        hours: n[6] | (n[7] & 1) << 4,
                    };
                    (t.seconds(rate) + 2.0 / rate.fps(), rate)
                })
            }
            _ => None,
        }
    }
}

/// Sends time code: call `next` every [`Rate::quarter_gap`] with the position heard then.
#[derive(Default)]
pub struct Sender {
    piece: u8,
    time: Time,
}

impl Sender {
    pub fn next(&mut self, at: f64, rate: Rate) -> [u8; 2] {
        if self.piece == 0 {
            self.time = Time::from_seconds(at, rate);
        }
        let m = quarter(self.time, rate, self.piece);
        self.piece = (self.piece + 1) % 8;
        m
    }

    /// Starts over at piece 0, as after a jump announced with [`full`].
    pub fn restart(&mut self) {
        self.piece = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_frame_skips_two_numbers_each_minute_but_the_tenth() {
        let t = Time::from_seconds(1800.0 / Rate::Drop30.fps(), Rate::Drop30);
        assert_eq!((t.minutes, t.seconds, t.frames), (1, 0, 2));
        let ten = Time::from_seconds(600.0, Rate::Drop30);
        assert_eq!((ten.minutes, ten.seconds, ten.frames), (10, 0, 0));
        for at in [0.0, 59.9, 61.3, 3599.0, 7000.5] {
            let back = Time::from_seconds(at, Rate::Drop30).seconds(Rate::Drop30);
            assert!((back - at).abs() < 1.0 / 29.0, "{at} came back {back}");
        }
    }

    #[test]
    fn quarter_frames_sent_are_read_back() {
        for rate in [Rate::Fps24, Rate::Fps25, Rate::Drop30, Rate::Fps30] {
            let (mut tx, mut rx) = (Sender::default(), Reader::default());
            let start = 3723.5;
            let mut got = None;
            for k in 0..8 {
                got = rx.message(&tx.next(start + f64::from(k) * rate.quarter_gap(), rate)).or(got);
            }
            let (at, r) = got.expect("eight pieces give a time");
            assert_eq!(r, rate);
            let want = Time::from_seconds(start, rate).seconds(rate) + 2.0 / rate.fps();
            assert!((at - want).abs() < 1e-9);
        }
    }

    #[test]
    fn full_frame_places_at_once_and_a_gap_starts_over() {
        let t = Time { hours: 1, minutes: 2, seconds: 3, frames: 4 };
        let mut rx = Reader::default();
        let (at, rate) = rx.message(&full(t, Rate::Fps25)).unwrap();
        assert_eq!(rate, Rate::Fps25);
        assert!((at - (3723.0 + 4.0 / 25.0)).abs() < 1e-9);
        assert_eq!(rx.message(&quarter(t, Rate::Fps25, 3)), None);
        assert_eq!(rx.next, 0);
    }
}
