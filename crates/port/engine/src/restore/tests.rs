use super::*;

const PIECE: usize = 65_536;

/// A stand-in model: whatever `f` makes of each piece.
struct Fake<F> {
    piece: usize,
    f: F,
}

impl<F: Fn(&[[f32; 2]], &mut [[f32; 2]]) + Send + Sync> Restorer for Fake<F> {
    fn marker(&self) -> &str {
        "stand-in 1"
    }

    fn piece_frames(&self) -> usize {
        self.piece
    }

    fn restore(&self, input: &[[f32; 2]], _cut_hz: f32, out: &mut [[f32; 2]]) -> Result<(), String> {
        (self.f)(input, out);
        Ok(())
    }
}

/// Mirrors the song's spectrum about a quarter of the rate, at `gain`, over the song: a band cut at 16 kHz
/// gets the band under 8 kHz turned upside down above the cut.
fn mirror(gain: f32) -> impl Fn(&[[f32; 2]], &mut [[f32; 2]]) + Send + Sync {
    move |x, out| {
        for (n, (o, i)) in out.iter_mut().zip(x).enumerate() {
            let s = if n % 2 == 0 { gain } else { -gain };
            *o = [i[0] + s * i[0], i[1] + s * i[1]];
        }
    }
}

fn noise(n: usize, seed: u64) -> Vec<f32> {
    let mut rng = fastrand::Rng::with_seed(seed);
    (0..n).map(|_| (rng.f32() * 2.0 - 1.0) * 0.3).collect()
}

fn spectrum(x: &[f32]) -> Vec<Complex32> {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(x.len());
    let mut buf = x.to_vec();
    let mut s = fft.make_output_vec();
    fft.process(&mut buf, &mut s).unwrap();
    s
}

fn low_passed(x: &[f32], rate: u32, hz: f32) -> Vec<f32> {
    let n = x.len();
    let mut s = spectrum(x);
    for (k, v) in s.iter_mut().enumerate() {
        if k as f32 * rate as f32 / n as f32 >= hz {
            *v = Complex32::default();
        }
    }
    let inverse = RealFftPlanner::<f32>::new().plan_fft_inverse(n);
    let mut out = vec![0.0; n];
    inverse.process(&mut s, &mut out).unwrap();
    out.iter().map(|v| v / n as f32).collect()
}

/// Mean power of `x` between `lo` and `hi` Hz.
fn power(x: &[f32], rate: u32, lo: f32, hi: f32) -> f64 {
    let n = x.len() as f32;
    let s = spectrum(x);
    let band: Vec<f64> = s
        .iter()
        .enumerate()
        .filter(|(k, _)| (lo..hi).contains(&(*k as f32 * rate as f32 / n)))
        .map(|(_, v)| f64::from(v.norm_sqr()))
        .collect();
    band.iter().sum::<f64>() / band.len().max(1) as f64
}

fn stereo(l: &[f32], r: &[f32]) -> Vec<[f32; 2]> {
    l.iter().zip(r).map(|(&a, &b)| [a, b]).collect()
}

fn channel(x: &[[f32; 2]], c: usize) -> Vec<f32> {
    x.iter().map(|f| f[c]).collect()
}

fn cut_song(rate: u32, n: usize, hz: f32) -> Arc<Audio> {
    let (l, r) = (low_passed(&noise(n, 1), rate, hz), low_passed(&noise(n, 2), rate, hz));
    Arc::new(Audio::from_frames(rate, stereo(&l, &r)))
}

fn restored(audio: &Audio, restorer: &dyn Restorer) -> Layer {
    let mut worker = Worker::new(audio, restorer, 16_000.0).unwrap();
    let layer = worker.layer();
    worker.fill(&layer, || 0, || Some(()), |_| {}).unwrap();
    assert!(layer.is_complete());
    layer
}

#[test]
fn an_intact_song_passes_bit_exact_whatever_the_model_says() {
    let n = 200_000;
    let audio = Audio::from_frames(MODEL_RATE, stereo(&noise(n, 3), &noise(n, 4)));
    let say = |f: fn(&[[f32; 2]], &mut [[f32; 2]])| Fake { piece: PIECE, f };
    let models: [&dyn Restorer; 4] = [
        &say(|x, o| o.copy_from_slice(x)),
        &say(|x, o| o.iter_mut().zip(x).for_each(|(o, i)| *o = [i[0] * 2.0, i[1] * 2.0])),
        &Fake { piece: PIECE, f: mirror(1.0) },
        &say(|x, o| {
            o[0] = x[0];
            for j in 1..x.len() {
                o[j] = [x[j][0] + 0.1 * x[j - 1][1], x[j][1] + 0.1 * x[j - 1][0]];
            }
        }),
    ];
    for model in models {
        let layer = restored(&audio, model);
        for i in 0..n {
            let (s, a) = (audio.frame(i), layer.frame(i));
            assert_eq!(a, [0.0; 2], "frame {i}");
            assert_eq!((s[0] + a[0]).to_bits(), s[0].to_bits());
        }
    }
}

#[test]
fn a_song_cut_at_16_khz_gets_the_models_top_and_keeps_its_own_below() {
    let n = PIECE;
    let x = stereo(&low_passed(&noise(n, 5), MODEL_RATE, 16_000.0), &low_passed(&noise(n, 6), MODEL_RATE, 16_000.0));
    let mut r = vec![[0.0; 2]; n];
    mirror(0.5)(&x, &mut r);
    let mut added = vec![[0.0; 2]; n];
    Gate::new().added(&x, &r, &mut added);
    let (x0, a0, r0) = (channel(&x, 0), channel(&added, 0), channel(&r, 0));
    let out: Vec<f32> = x0.iter().zip(&a0).map(|(a, b)| a + b).collect();
    // Below the cut what is added lies more than 60 dB under the song.
    let under = power(&a0, MODEL_RATE, 20.0, 15_000.0) / power(&x0, MODEL_RATE, 20.0, 15_000.0);
    assert!(under < 1e-6, "added below the cut at {:.1} dB", 10.0 * under.log10());
    // Above it the song now carries the model's top, within 1 dB.
    let top = power(&out, MODEL_RATE, 17_000.0, 23_000.0) / power(&r0, MODEL_RATE, 17_000.0, 23_000.0);
    assert!((10.0 * top.log10()).abs() < 1.0, "top at {:.2} dB of the model's", 10.0 * top.log10());
}

#[test]
fn pieces_join_without_a_seam() {
    let n = 4 * 49_152 + 1_000;
    let audio = cut_song(MODEL_RATE, n, 12_000.0);
    let model = Fake { piece: PIECE, f: mirror(0.5) };
    let layer = restored(&audio, &model);
    assert!(layer.pieces() >= 4);
    // The model on the whole song at once, gated: what the pieces must add up to.
    let x: Vec<[f32; 2]> = (0..n).map(|i| audio.frame(i)).collect();
    let mut r = vec![[0.0; 2]; n];
    mirror(0.5)(&x, &mut r);
    let mut whole = vec![[0.0; 2]; n];
    Gate::new().added(&x, &r, &mut whole);
    let peak = whole.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.01);
    let err = |i: usize| (0..2).map(|c| (layer.frame(i)[c] - whole[i][c]).abs()).fold(0.0, f32::max);
    let (at, worst) = (0..n).map(|i| (i, err(i))).fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
    assert!(worst <= peak * 2e-4, "worst {worst} at frame {at} of {n} against a peak of {peak}");
}

#[test]
fn the_playhead_piece_comes_first_and_a_song_that_left_stops() {
    let audio = cut_song(MODEL_RATE, 6 * 49_152, 12_000.0);
    let model = Fake { piece: PIECE, f: mirror(0.5) };
    let mut worker = Worker::new(&audio, &model, 16_000.0).unwrap();
    let layer = worker.layer();
    let at = 3 * worker.shape.hop + 10;
    let mut turns = 0;
    let mut first = None;
    let stopped = worker.fill(
        &layer,
        || at,
        || {
            turns += 1;
            (turns <= 2).then_some(())
        },
        |made| {
            if made.ready == 1 {
                first = Some((layer.ready_at(at), layer.ready_at(0)));
            }
        },
    );
    assert_eq!(first, Some((true, false)));
    assert_eq!(stopped, Err(Stop::Left));
    assert_eq!(layer.ready(), 2);
    assert!(layer.ready_at(at + worker.shape.hop), "the next piece ahead is made second");
    assert_eq!(layer.encode(), None, "a layer only part made is not kept");
}

#[test]
fn a_kept_layer_comes_back_the_same() {
    let audio = cut_song(MODEL_RATE, 3 * 49_152, 12_000.0);
    let layer = restored(&audio, &Fake { piece: PIECE, f: mirror(0.5) });
    let bytes = layer.encode().unwrap();
    let back = Layer::decode(&bytes).unwrap();
    assert_eq!(back.marker(), "stand-in 1");
    assert!(back.is_complete());
    assert!((0..audio.len()).all(|i| back.frame(i) == layer.frame(i)));
    assert!(Layer::decode(&bytes[..bytes.len() - 1]).is_none());
    assert!(Layer::decode(b"DJSLAY01").is_none());
}

#[test]
fn where_the_top_ends_is_found_from_the_spectrum() {
    for rate in [44_100, MODEL_RATE] {
        let cut = top_end(&cut_song(rate, 200_000, 16_000.0)).unwrap();
        assert!((15_500.0..16_300.0).contains(&cut), "{rate} Hz: cut found at {cut}");
        let whole = Audio::from_frames(rate, stereo(&noise(200_000, 7), &noise(200_000, 8)));
        assert!(top_end(&whole).unwrap() >= WHOLE_TOP_HZ);
    }
    assert_eq!(top_end(&Audio::from_frames(MODEL_RATE, vec![[0.0; 2]; 50_000])), None);
}

#[test]
fn a_song_at_44_1_khz_is_restored_at_its_own_rate() {
    let rate = 44_100;
    // The resampler's round trip, measured: a tone low and one high, through 48 kHz and back.
    let n = 44_100;
    let tone: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / rate as f32;
            0.4 * (std::f32::consts::TAU * 1_000.0 * t).sin() + 0.2 * (std::f32::consts::TAU * 10_000.0 * t).sin()
        })
        .collect();
    let up = Resampler::new(rate, MODEL_RATE).run(&tone);
    let back = Resampler::new(MODEL_RATE, rate).run(&up);
    let worst = (100..n - 100).map(|i| (back[i] - tone[i]).abs()).fold(0.0, f32::max);
    eprintln!("44.1 kHz round trip through 48 kHz: worst error {worst:.2e} of a 0.6 peak");
    assert!(worst < 5e-3, "round trip error {worst}");

    let audio = cut_song(rate, 200_000, 16_000.0);
    let layer = restored(&audio, &Fake { piece: PIECE, f: mirror(0.5) });
    let song = channel(&(0..audio.len()).map(|i| audio.frame(i)).collect::<Vec<_>>(), 0);
    let added: Vec<f32> = (0..audio.len()).map(|i| layer.frame(i)[0]).collect();
    let under = power(&added, rate, 20.0, 15_000.0) / power(&song, rate, 20.0, 15_000.0);
    assert!(under < 1e-5, "added below the cut at {:.1} dB", 10.0 * under.log10());
    let over = power(&added, rate, 17_000.0, 21_000.0) / power(&song, rate, 17_000.0, 21_000.0);
    assert!(over > 100.0, "the top came up only {:.1} dB", 10.0 * over.log10());
}

#[test]
fn the_layer_fades_in_over_50_ms() {
    let rate = 48_000.0;
    assert_eq!(cover_step(0.0, true, 1_200, rate), 0.5);
    assert_eq!(cover_step(0.5, true, 2_400, rate), 1.0);
    assert_eq!(cover_step(1.0, false, 600, rate), 0.75);
    assert_eq!(cover_step(0.1, false, 2_400, rate), 0.0);
}

#[test]
fn a_whole_song_is_left_alone_and_a_cut_one_is_restored() {
    let model = Fake { piece: PIECE, f: mirror(0.5) };
    let near = || 0;
    let whole = Arc::new(Audio::from_frames(MODEL_RATE, stereo(&noise(150_000, 9), &noise(150_000, 10))));
    restore_song(&Song { deck: 0, audio: &whole, key: None, kept: None, near: &near }, &model, || Some(()));
    assert!(whole.layer().is_none());
    let cut = cut_song(MODEL_RATE, 150_000, 16_000.0);
    restore_song(&Song { deck: 1, audio: &cut, key: None, kept: None, near: &near }, &model, || Some(()));
    assert!(cut.layer().is_some_and(|l| l.is_complete()));
}

/// The Rust side's cost per piece around the network: `cargo test --profile ci -p djsugar-engine --lib --
/// --ignored restore_cost --nocapture`.
#[test]
#[ignore]
fn restore_cost() {
    for (rate, piece) in [(MODEL_RATE, 131_072), (44_100, 131_072), (MODEL_RATE, 65_536)] {
        let audio = cut_song(rate, 1_200_000, 16_000.0);
        let model = Fake { piece, f: mirror(0.5) };
        let mut worker = Worker::new(&audio, &model, 16_000.0).unwrap();
        let layer = worker.layer();
        let started = Instant::now();
        worker.fill(&layer, || 0, || Some(()), |_| {}).unwrap();
        let all = started.elapsed();
        let s = worker.gate_spent();
        let per = |d: Duration| d.as_secs_f64() * 1e3 / layer.pieces() as f64;
        eprintln!(
            "{rate} Hz, pieces of {piece} frames ({:.2} s kept each): per piece resample {:.1} ms, stand-in model \
             {:.1} ms, STFT {:.1} ms, gate {:.1} ms, iSTFT {:.1} ms, all {:.1} ms; {:.0} times real time",
            worker.shape.hop as f64 / f64::from(rate),
            per(s.resample),
            per(s.model),
            per(s.stft),
            per(s.gate),
            per(s.istft),
            per(all),
            audio.duration() / all.as_secs_f64()
        );
    }
}

/// The plain top is fooled by a codec's noise fill above its cut (an mp3 cut at 16 kHz, then opus); the shelf is not.
#[test]
fn a_cut_under_noise_fill_is_found_at_its_shelf() {
    let n = 200_000;
    let rate = MODEL_RATE;
    let fill = |seed| {
        let x = noise(n, seed);
        let (hi, lo) = (low_passed(&x, rate, 19_000.0), low_passed(&x, rate, 16_000.0));
        // The fill 60 dB under the music up to 19 kHz, over a floor 100 dB under it as a decoder leaves.
        let floor = noise(n, seed + 10);
        hi.iter().zip(&lo).zip(&floor).map(|((h, l), f)| (h - l) * 0.001 + f * 1e-5).collect::<Vec<f32>>()
    };
    let l: Vec<f32> = low_passed(&noise(n, 1), rate, 16_000.0).iter().zip(fill(3)).map(|(a, b)| a + b).collect();
    let r: Vec<f32> = low_passed(&noise(n, 2), rate, 16_000.0).iter().zip(fill(4)).map(|(a, b)| a + b).collect();
    let song = stereo(&l, &r);
    let band = band(|i| f64::from((song[i][0] + song[i][1]) / 2.0), n, rate as f32).unwrap();
    assert!(band.top_hz >= 18_900.0, "the top reads {} with the fill", band.top_hz);
    let cut = top_end(&Audio::from_frames(rate, song)).unwrap();
    assert!((15_500.0..16_300.0).contains(&cut), "cut found at {cut}");
}

/// Under the pass frequency nothing is added, whatever the model makes there.
#[test]
fn nothing_under_the_pass_frequency_is_touched() {
    let n = PIECE;
    let song = stereo(&low_passed(&noise(n, 1), MODEL_RATE, 4_000.0), &low_passed(&noise(n, 2), MODEL_RATE, 4_000.0));
    let louder: Vec<[f32; 2]> = song.iter().map(|f| [f[0] * 10.0, f[1] * 10.0]).collect();
    let mut added = vec![[0.0; 2]; n];
    Gate::new().added(&song, &louder, &mut added);
    // The piece's ends are thrown away by the worker; the middle is what plays.
    let (a, s) = (channel(&added[n / 4..3 * n / 4], 0), channel(&song[n / 4..3 * n / 4], 0));
    let (a, s) = (power(&a, MODEL_RATE, 100.0, 3_900.0), power(&s, MODEL_RATE, 100.0, 3_900.0));
    assert!(a < s * 1e-8, "added {:.1} dB against the song under 4 kHz", 10.0 * (a / s).log10());
}

/// The same song loaded on a second deck in the same run takes the layer the first is making, not a second one.
#[test]
fn a_song_on_two_decks_has_one_layer() {
    let model = Fake { piece: PIECE, f: mirror(0.5) };
    let near = || 0;
    let key = Path::new("/nowhere/twice.flac");
    let first = cut_song(MODEL_RATE, 150_000, 16_000.0);
    let second = Arc::new(Audio::from_frames(MODEL_RATE, (0..first.len()).map(|i| first.frame(i)).collect()));
    let mut turns = 0;
    let song = Song { deck: 0, audio: &first, key: Some(key), kept: None, near: &near };
    restore_song(&song, &model, || (turns < 1).then(|| turns += 1));
    let made = first.layer().unwrap().clone();
    assert_eq!(made.ready(), 1);
    restore_song(&Song { deck: 1, audio: &second, key: Some(key), kept: None, near: &near }, &model, || Some(()));
    assert!(Arc::ptr_eq(second.layer().unwrap(), &made));
    assert!(made.is_complete());
}

/// The job reads where the deck plays before each piece, so a jump re-aims it; a piece the deck already stands
/// on when the job gets to it is counted as behind.
#[test]
fn the_job_follows_the_playhead_and_counts_where_it_fell_behind() {
    let audio = cut_song(MODEL_RATE, 600_000, 16_000.0);
    let model = Fake { piece: PIECE, f: mirror(0.5) };
    let mut worker = Worker::new(&audio, &model, 16_000.0).unwrap();
    let layer = worker.layer();
    let far = audio.len() - 1;
    set_playhead(7, &audio, 0);
    let near = || playhead(7, &audio).unwrap();
    let (mut turns, mut pace) = (0, Pace::default());
    let stop = worker.fill(
        &layer,
        near,
        || (turns < 2).then(|| turns += 1),
        |made| {
            pace.add(made);
            set_playhead(7, &audio, far);
        },
    );
    assert_eq!(stop, Err(Stop::Left));
    assert!(layer.ready_at(0) && layer.ready_at(far) && !layer.ready_at(layer.hop + 1));
    assert_eq!((pace.pieces, pace.behind), (2, 1));
    assert_eq!(playhead(7, &cut_song(MODEL_RATE, 50_000, 16_000.0)), None);
}

#[test]
fn the_layer_follows_the_stems_that_carry_a_top() {
    let info = crate::stems::default_info();
    assert_eq!(top_share(&[1.0; 4], &info), 1.0);
    assert_eq!(top_share(&[1.0, 0.0, 1.0, 1.0], &info), 1.0, "muting the bass leaves the top whole");
    assert_eq!(top_share(&[1.0, 1.0, 1.0, 0.25], &info), 0.25, "the vocals at a quarter take the layer down");
    assert_eq!(top_share(&[0.0, 1.0, 0.0, 0.0], &info), 0.0, "solo bass has no layer");
}

/// A deck playing into a piece not made (the job fell behind, or the model refused it) hears the song alone
/// there, the layer faded out before it with no step bigger than the fade's; it fades back in after.
#[test]
fn a_piece_not_made_fades_the_layer_out_and_in_without_a_click() {
    let (rate, hop, buffer) = (48_000.0, 24_000, 256);
    let layer = Layer::new("t", 48_000, 5 * hop, hop, hop / 5);
    for k in [0, 1, 3, 4] {
        layer.fill(k, Piece::new(&vec![[0.5; 2]; layer.piece_len()]));
    }
    let (mut cover, mut last, mut steepest) = (0.0f32, 0.0f32, 0.0f32);
    for start in (0..layer.len() - buffer).step_by(buffer) {
        let to = cover_step(cover, layer.covers(start, reach(buffer, rate, 1.0)), buffer, rate);
        for j in 0..buffer {
            let i = start + j;
            let out = layer.frame(i)[0] * (cover + (to - cover) * j as f32 / buffer as f32);
            if (2 * hop..3 * hop).contains(&i) {
                assert_eq!(out, 0.0, "the layer plays at {i}, in the piece not made");
            }
            steepest = steepest.max((out - last).abs());
            last = out;
        }
        cover = to;
    }
    assert!(cover > 0.99, "the layer is back after the gap");
    assert!(steepest <= 0.5 / (LAYER_FADE_SECONDS * rate) as f32 * 1.01, "a step of {steepest}");
}
