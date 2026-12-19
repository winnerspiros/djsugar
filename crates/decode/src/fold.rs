//! Folding a file of more than two channels down to the stereo the engine plays, by ITU-R BS.775: centre and
//! surrounds at -3 dB into their side, the LFE left out, and the whole scaled so a full-scale sum cannot clip.

use symphonia::core::audio::{Channels, Position};

/// -3 dB, the weight BS.775 gives the centre and each surround in the stereo fold-down.
const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Left and right weights for each channel of a frame, in the order the channels come interleaved.
#[derive(Clone, Debug, PartialEq)]
pub struct Fold(Vec<[f32; 2]>);

/// Where a channel of known position goes in the stereo pair.
fn place(p: Position) -> [f32; 2] {
    let left = Position::FRONT_LEFT | Position::FRONT_LEFT_CENTER | Position::FRONT_LEFT_WIDE;
    let right = Position::FRONT_RIGHT | Position::FRONT_RIGHT_CENTER | Position::FRONT_RIGHT_WIDE;
    let back_left = Position::REAR_LEFT
        | Position::SIDE_LEFT
        | Position::TOP_FRONT_LEFT
        | Position::TOP_REAR_LEFT
        | Position::TOP_SIDE_LEFT
        | Position::BOTTOM_FRONT_LEFT;
    let back_right = Position::REAR_RIGHT
        | Position::SIDE_RIGHT
        | Position::TOP_FRONT_RIGHT
        | Position::TOP_REAR_RIGHT
        | Position::TOP_SIDE_RIGHT
        | Position::BOTTOM_FRONT_RIGHT;
    if left.contains(p) {
        [1.0, 0.0]
    } else if right.contains(p) {
        [0.0, 1.0]
    } else if back_left.contains(p) {
        [HALF_POWER, 0.0]
    } else if back_right.contains(p) {
        [0.0, HALF_POWER]
    } else if p.intersects(Position::LFE1 | Position::LFE2) {
        // Bass meant for a separate speaker: summed in it booms and can clip, and the mains carry the music.
        [0.0, 0.0]
    } else {
        // Centres of every height: half power into each side.
        [HALF_POWER, HALF_POWER]
    }
}

impl Fold {
    /// The weights for a stream's channels. `count` is how many come interleaved, should the layout be unknown.
    pub fn new(channels: Option<&Channels>, count: usize) -> Self {
        let weights: Vec<[f32; 2]> = match channels {
            // Whatever a lone channel is labelled, it is heard on both sides.
            _ if count == 1 => vec![[1.0, 1.0]],
            Some(Channels::Positioned(set)) if set.bits().count_ones() as usize == count => {
                set.iter().map(place).collect()
            }
            Some(Channels::Ambisonic(_)) => Self::ambisonic(count),
            _ => Self::wave_order(count),
        };
        Self::level(weights)
    }

    /// A stream that says only how many channels it has: the order WAV, FLAC and the phone's decoders share
    /// (front left, front right, centre, LFE, back left, back right, side left, side right).
    fn wave_order(count: usize) -> Vec<[f32; 2]> {
        let order = [
            Position::FRONT_LEFT,
            Position::FRONT_RIGHT,
            Position::FRONT_CENTER,
            Position::LFE1,
            Position::REAR_LEFT,
            Position::REAR_RIGHT,
            Position::SIDE_LEFT,
            Position::SIDE_RIGHT,
        ];
        // A plain 2.1 or 4.0 file is not told apart from the first channels of 5.1; the order holds for each.
        (0..count).map(|i| order.get(i).map_or([0.0, 0.0], |&p| place(p))).collect()
    }

    /// First order and up, ACN and SN3D: an omni (W) in both ears and the left-right figure of eight (Y) as the
    /// difference, which is a pair of cardioids facing left and right. Higher orders are left out.
    fn ambisonic(count: usize) -> Vec<[f32; 2]> {
        (0..count)
            .map(|k| match k {
                0 => [0.5, 0.5],
                1 => [0.5, -0.5],
                _ => [0.0, 0.0],
            })
            .collect()
    }

    /// Scales the weights so that every channel at full scale and in phase reaches no more than full scale on
    /// either side. Plain stereo and mono are left at unity.
    fn level(mut weights: Vec<[f32; 2]>) -> Self {
        let most = (0..2).map(|side| weights.iter().map(|w| w[side].abs()).sum::<f32>()).fold(0.0, f32::max);
        if most > 1.0 {
            for w in &mut weights {
                *w = [w[0] / most, w[1] / most];
            }
        }
        Self(weights)
    }

    /// Folds interleaved samples onto `frames`; a trailing partial frame is dropped.
    pub fn extend(&self, samples: &[f32], frames: &mut Vec<[f32; 2]>) {
        let n = self.0.len().max(1);
        frames.extend(
            samples
                .chunks_exact(n)
                .map(|c| c.iter().zip(&self.0).fold([0.0f32; 2], |[l, r], (s, w)| [l + s * w[0], r + s * w[1]])),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn five_one() -> Channels {
        Channels::Positioned(
            Position::FRONT_LEFT
                | Position::FRONT_RIGHT
                | Position::FRONT_CENTER
                | Position::LFE1
                | Position::SIDE_LEFT
                | Position::SIDE_RIGHT,
        )
    }

    fn fold(f: &Fold, frame: &[f32]) -> [f32; 2] {
        let mut out = Vec::new();
        f.extend(frame, &mut out);
        out[0]
    }

    #[test]
    fn five_one_keeps_the_centre_and_surrounds_at_bs775_weights() {
        let f = Fold::new(Some(&five_one()), 6);
        // Unscaled the left takes 1 + 0.707 + 0.707; scaled so that sum is one.
        let k = 1.0 / (1.0 + 2.0 * HALF_POWER);
        let centre = fold(&f, &[0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        assert!((centre[0] - HALF_POWER * k).abs() < 1e-6 && (centre[1] - HALF_POWER * k).abs() < 1e-6);
        let surround = fold(&f, &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        assert!((surround[0] - HALF_POWER * k).abs() < 1e-6 && surround[1] == 0.0);
        let front = fold(&f, &[0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(front[0] == 0.0 && (front[1] - k).abs() < 1e-6);
    }

    #[test]
    fn the_lfe_is_left_out() {
        let f = Fold::new(Some(&five_one()), 6);
        assert_eq!(fold(&f, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]), [0.0, 0.0]);
    }

    #[test]
    fn every_channel_at_full_scale_does_not_clip() {
        for count in [3, 4, 6, 8] {
            let f = Fold::new(None, count);
            for sign in [1.0, -1.0] {
                let out = fold(&f, &vec![sign; count]);
                assert!(out[0].abs() <= 1.0 + 1e-6 && out[1].abs() <= 1.0 + 1e-6, "{count}: {out:?}");
            }
        }
    }

    #[test]
    fn stereo_and_mono_are_untouched() {
        let stereo = Fold::new(Some(&Channels::Positioned(Position::FRONT_LEFT | Position::FRONT_RIGHT)), 2);
        assert_eq!(fold(&stereo, &[0.25, -0.5]), [0.25, -0.5]);
        assert_eq!(fold(&Fold::new(None, 1), &[0.5]), [0.5, 0.5]);
    }

    #[test]
    fn an_unlabelled_six_channel_stream_is_read_in_wave_order() {
        assert_eq!(Fold::new(None, 6), Fold::new(Some(&five_one()), 6));
    }

    #[test]
    fn first_order_ambisonics_puts_a_left_source_on_the_left() {
        let f = Fold::new(Some(&Channels::Ambisonic(1)), 4);
        // A source hard left in SN3D: W = 1, Y = 1, Z = X = 0.
        assert_eq!(fold(&f, &[1.0, 1.0, 0.0, 0.0]), [1.0, 0.0]);
    }
}
