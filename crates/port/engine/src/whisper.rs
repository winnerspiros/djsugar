//! Finds when the known words of a track are sung: OpenAI's Whisper (MIT) on the rten runtime. The sound goes through in
//! half-minute windows; the model is made to write the given words there, and each word's time comes from where it was
//! listening as it wrote it. One pass of each half of the model a window: nothing is written token by token.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use rten::{Model, NodeId, RunOptions, ThreadPool, Value, ValueOrView, ValueView};
use rustfft::{num_complex::Complex32, FftPlanner};

/// What the model listens at, mono.
pub const RATE: usize = 16_000;
const FFT: usize = 400;
const HOP: usize = 160;
const MELS: usize = 80;
const BINS: usize = FFT / 2 + 1;
/// One window of sound, and its frames going in and coming out of the encoder.
const WINDOW: usize = 30 * RATE;
const FRAMES: usize = WINDOW / HOP;
const HEARD: usize = FRAMES / 2;
/// The shorter window a second listener takes: where the words go by too fast for [`WINDOW`]s, they are followed
/// again in these, each word nearer the start of one.
const SHORT: usize = 20 * RATE;
/// Seconds to one frame out of the encoder, and to one step of the time tokens.
const STEP: f64 = 0.02;
/// The most tokens written for one window.
const LONGEST: usize = 224;
/// The heads that follow the sound word by word, as (layer, head), by the model's decoder layers: OpenAI's
/// for tiny (4) and base (6).
fn follow_heads(layers: usize) -> &'static [(usize, usize)] {
    match layers {
        4 => &[(2, 2), (3, 0), (3, 2), (3, 3), (3, 4), (3, 5)],
        _ => &[(3, 1), (4, 2), (4, 3), (4, 7), (5, 1), (5, 2), (5, 4), (5, 6)],
    }
}
/// Below this vocal level (of 255) all along a window, nobody sings in it.
const VOICE: u8 = 40;
/// Placing known words: how long before the first of a window's words the window starts, and how far into it
/// words are taken, seconds.
const LEAD: f64 = 1.0;
const TAKEN: f64 = 26.0;
/// Following words with no times: the last seconds of a window, whose words are looked for again in the next, and
/// how long before the last word kept the next window opens.
const FOLLOW_KEEP: f64 = 4.0;
const FOLLOW_LEAD: f64 = 0.5;
/// This many words found within this many seconds are piled where the model gave up on them, not sung there; and
/// how far on the window is moved when its first words are piled.
const PILE: usize = 4;
const PILE_SPAN: f64 = 0.2;
const PILE_STEP: f64 = 5.0;
/// How many of the last words kept are let go and looked for again when the next are not found.
const BACK: usize = 4;
/// How many windows the encoder has been through are kept, for words looked for in the same place again.
const KEPT: usize = 8;
/// How long after a word starts the model listens hardest for it: measured against words marked by hand.
const LAG: f64 = 0.03;

fn fault(e: impl std::fmt::Display) -> String {
    format!("the listening model failed: {e}")
}

/// The model's tokens: what each writes, and the ones that steer it.
struct Tokens {
    start: i32,
    write: i32,
    languages: Range<usize>,
    /// Has the model write words alone, without the times of their lines.
    untimed: i32,
    /// How text is spelled in tokens: each token's spelling, and the order pairs of spellings are joined in.
    spelled: HashMap<String, i32>,
    joins: HashMap<(String, String), usize>,
    letters: Vec<char>,
}

impl Tokens {
    fn read(path: &Path) -> Result<Self, String> {
        let file = std::fs::read(path).map_err(|e| e.to_string())?;
        let json: serde_json::Value = serde_json::from_slice(&file).map_err(|e| e.to_string())?;
        // Tokens are spelled a letter to a byte; bytes that don't print are moved up past 255.
        let mut letters = Vec::with_capacity(256);
        let mut moved = 0;
        for b in 0..=255u8 {
            let prints = matches!(b, 33..=126 | 161..=172 | 174..=255);
            letters.push(if prints { char::from(b) } else { char::from_u32(256 + moved).unwrap_or(' ') });
            moved += u32::from(!prints);
        }
        let vocab = json["model"]["vocab"].as_object().ok_or("no vocabulary")?;
        let added = json["added_tokens"].as_array().ok_or("no added tokens")?;
        let spelled: HashMap<String, i32> =
            vocab.iter().filter_map(|(word, id)| Some((word.clone(), id.as_u64()? as i32))).collect();
        let joins = json["model"]["merges"].as_array().map(Vec::as_slice).unwrap_or_default();
        let joins = joins
            .iter()
            .enumerate()
            .filter_map(|(rank, pair)| {
                let (a, b) = match pair.as_str() {
                    Some(pair) => pair.split_once(' ')?,
                    None => (pair[0].as_str()?, pair[1].as_str()?),
                };
                Some(((a.to_owned(), b.to_owned()), rank))
            })
            .collect();
        let id = |name: &str| {
            added
                .iter()
                .find(|t| t["content"].as_str() == Some(name))
                .and_then(|t| t["id"].as_u64())
                .map(|id| id as usize)
                .ok_or_else(|| format!("no {name} token"))
        };
        let start = id("<|startoftranscript|>")?;
        let languages = start + 1..id("<|translate|>")?;
        Ok(Self {
            start: start as i32,
            write: id("<|transcribe|>")? as i32,
            untimed: id("<|notimestamps|>")? as i32,
            languages,
            spelled,
            joins,
            letters,
        })
    }

    /// The tokens `text` is spelled in.
    fn spell(&self, text: &str) -> Vec<i32> {
        let mut out = Vec::new();
        for word in text.split_whitespace() {
            // A word, with the space before it; marks stand alone, and what follows an apostrophe goes with it.
            let mut parts: Vec<String> = vec![" ".into()];
            for c in word.chars() {
                let last = parts.last().map_or("", |p| p.trim_start());
                let opens = last.is_empty();
                let joins = c.is_alphanumeric() && last.chars().all(|l| l.is_alphanumeric() || l == '\'');
                match parts.last_mut() {
                    Some(part) if joins || (c == '\'' && opens) => part.push(c),
                    _ => parts.push(c.into()),
                }
            }
            for part in parts {
                let mut pieces: Vec<String> = part.bytes().map(|b| self.letters[usize::from(b)].to_string()).collect();
                loop {
                    let rank = |i: usize| self.joins.get(&(pieces[i].clone(), pieces[i + 1].clone())).copied();
                    let Some((i, _)) = (0..pieces.len().saturating_sub(1))
                        .filter_map(|i| Some((i, rank(i)?)))
                        .min_by_key(|(_, rank)| *rank)
                    else {
                        break;
                    };
                    let joined = pieces.remove(i + 1);
                    pieces[i].push_str(&joined);
                }
                out.extend(pieces.iter().filter_map(|p| self.spelled.get(p)));
            }
        }
        out
    }
}

/// The filters that fold a spectrum into [`MELS`] bands: each a first bin and its weights.
fn bands() -> Vec<(usize, Vec<f32>)> {
    let mel = |hz: f64| if hz < 1000.0 { hz * 3.0 / 200.0 } else { 15.0 + (hz / 1000.0).ln() * 27.0 / 6.4f64.ln() };
    let hz = |mel: f64| if mel < 15.0 { mel * 200.0 / 3.0 } else { 1000.0 * ((mel - 15.0) * 6.4f64.ln() / 27.0).exp() };
    let top = mel(RATE as f64 / 2.0);
    let edge: Vec<f64> = (0..MELS + 2).map(|i| hz(top * i as f64 / (MELS + 1) as f64)).collect();
    (0..MELS)
        .map(|m| {
            let (low, mid, high) = (edge[m], edge[m + 1], edge[m + 2]);
            let weights: Vec<f32> = (0..BINS)
                .map(|bin| {
                    let f = bin as f64 * RATE as f64 / FFT as f64;
                    let rise = (f - low) / (mid - low);
                    let fall = (high - f) / (high - mid);
                    (rise.min(fall).max(0.0) * 2.0 / (high - low)) as f32
                })
                .collect();
            let first = weights.iter().position(|w| *w > 0.0).unwrap_or(0);
            let last = weights.iter().rposition(|w| *w > 0.0).map_or(first, |l| l + 1);
            (first, weights[first..last].to_vec())
        })
        .collect()
}

/// One window's loudness by band and frame, band after band, as the model takes it. `sound` is padded with silence.
fn picture(sound: &[f32], bands: &[(usize, Vec<f32>)], window: usize) -> Vec<f32> {
    let frames = window / HOP;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT);
    let bell: Vec<f32> = (0..FFT).map(|n| 0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / FFT as f32).cos()).collect();
    // The sound is mirrored past both ends, so the first frame is centered on its start.
    let at = |i: isize| -> f32 {
        let last = window as isize - 1;
        let i = if i < 0 {
            -i
        } else if i > last {
            2 * last - i
        } else {
            i
        };
        sound.get(i as usize).copied().unwrap_or(0.0)
    };
    let mut out = vec![0.0f32; MELS * frames];
    let mut frame = vec![Complex32::default(); FFT];
    let mut power = [0.0f32; BINS];
    for f in 0..frames {
        let from = (f * HOP) as isize - (FFT / 2) as isize;
        for (n, x) in frame.iter_mut().enumerate() {
            *x = Complex32::new(at(from + n as isize) * bell[n], 0.0);
        }
        fft.process(&mut frame);
        for (p, x) in power.iter_mut().zip(&frame) {
            *p = x.norm_sqr();
        }
        for (m, (first, weights)) in bands.iter().enumerate() {
            let sum: f32 = weights.iter().zip(&power[*first..]).map(|(w, p)| w * p).sum();
            out[m * frames + f] = sum.max(1e-10).log10();
        }
    }
    let floor = out.iter().copied().fold(f32::MIN, f32::max) - 8.0;
    for v in &mut out {
        *v = (v.max(floor) + 4.0) / 4.0;
    }
    out
}

/// The decoder and the names of what goes in and out of it.
struct Writer {
    model: Model,
    ids: NodeId,
    heard: NodeId,
    logits: NodeId,
    /// The heads that follow the sound.
    follow: &'static [(usize, usize)],
    /// The attention on the sound, for each layer [`follow_heads`] names.
    looks: Vec<(usize, NodeId)>,
}

thread_local! {
    static PACE: std::cell::RefCell<Option<crate::background::Pace>> = const { std::cell::RefCell::new(None) };
}
/// A pause between runs this long starts another piece of work, paced afresh.
const NEXT_JOB: std::time::Duration = std::time::Duration::from_secs(30);

/// The threads the model runs on, its own and never more pressing than the sound or the screen: half the cores,
/// four at most; a single one while a deck plays or the device runs hot, when the words can wait.
fn threads() -> RunOptions {
    crate::background::pause_while_away("whisper");
    // Each run is a piece the heat budget paces; the words of the song heard are waited for, so only slowed.
    let moved = PACE.with(|pace| {
        let mut pace = pace.borrow_mut();
        if pace.as_ref().is_none_or(|p| p.idle() > NEXT_JOB) {
            *pace = Some(crate::background::Pace::new("whisper"));
        }
        pace.as_mut().is_some_and(|p| {
            p.between(crate::background::playing(), || true);
            p.moved()
        })
    });
    static POOLS: [OnceLock<Arc<ThreadPool>>; 2] = [OnceLock::new(), OnceLock::new()];
    let gentle = crate::background::playing() || crate::background::heat() >= crate::background::HOT;
    let pool = POOLS[usize::from(gentle)].get_or_init(|| {
        let most = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4);
        let pool = ThreadPool::with_num_threads(if gentle { 1 } else { most });
        pool.run(|| drop(rayon::broadcast(|_| crate::background::lower_priority())));
        Arc::new(pool)
    });
    if moved && cfg!(target_os = "android") {
        let level = crate::background::heat();
        pool.run(|| drop(rayon::broadcast(|_| crate::background::keep_to_heat_cores(level))));
    }
    RunOptions::default().with_thread_pool(Some(pool.clone()))
}

impl Writer {
    fn load(path: &Path) -> Result<Self, String> {
        let model = Model::load(crate::packed::read(path)?).map_err(fault)?;
        let id = |name: &str| model.node_id(name).map_err(fault);
        let mut layers = 0;
        while model.find_node(&format!("cross_attentions.{layers}")).is_some() {
            layers += 1;
        }
        let mut looks = Vec::new();
        for layer in 0..layers {
            if follow_heads(layers).iter().any(|(l, _)| *l == layer) {
                looks.push((layer, id(&format!("cross_attentions.{layer}"))?));
            }
        }
        if looks.is_empty() {
            return Err("the listening model doesn't say where it listens".into());
        }
        Ok(Self {
            follow: follow_heads(layers),
            ids: id("input_ids")?,
            heard: id("encoder_hidden_states")?,
            logits: id("logits")?,
            looks,
            model,
        })
    }

    /// Runs the model over `ids`, read whole, against `sound`, for the outputs `wanted`.
    fn run(&self, ids: &[i32], sound: &Value, wanted: &[NodeId]) -> Result<Vec<Value>, String> {
        let inputs: Vec<(NodeId, ValueOrView)> = vec![
            (self.ids, ValueView::from_shape([1, ids.len()], ids).map_err(fault)?.into()),
            (self.heard, sound.into()),
        ];
        self.model.run(inputs, wanted, Some(threads())).map_err(fault)
    }

    /// The scores for the token that follows `ids`.
    fn next(&self, ids: &[i32], sound: &Value) -> Result<Vec<f32>, String> {
        let out = self.run(ids, sound, &[self.logits])?;
        let (shape, scores): ([usize; 3], Vec<f32>) =
            out.into_iter().next().ok_or("no scores")?.into_shape_vec().map_err(fault)?;
        Ok(scores[scores.len() - shape[2]..].to_vec())
    }

    /// How likely the model finds each of `ids` after those before it, from `from` on: the log of its chance.
    fn chances_of(&self, ids: &[i32], sound: &Value, from: usize) -> Result<Vec<f32>, String> {
        let out = self.run(ids, sound, &[self.logits])?;
        let (shape, scores): ([usize; 3], Vec<f32>) =
            out.into_iter().next().ok_or("no scores")?.into_shape_vec().map_err(fault)?;
        let vocab = shape[2];
        Ok((from.max(1)..ids.len())
            .map(|i| {
                let mut row = scores[(i - 1) * vocab..i * vocab].to_vec();
                chances(&mut row);
                row[ids[i] as usize]
            })
            .collect())
    }

    /// Where [`follow_heads`]'s heads listened after each of the last `rows` of `ids`: `heard` weights a head.
    fn look(&self, ids: &[i32], sound: &Value, rows: usize, heard: usize) -> Result<Vec<Vec<f32>>, String> {
        let wanted: Vec<NodeId> = self.looks.iter().map(|(_, id)| *id).collect();
        let out = self.run(ids, sound, &wanted)?;
        let mut looked = vec![Vec::with_capacity(self.follow.len() * heard); rows];
        for ((layer, _), value) in self.looks.iter().zip(out) {
            let (shape, weights): ([usize; 4], Vec<f32>) = value.into_shape_vec().map_err(fault)?;
            let [_, heads, said, frames] = shape;
            if frames != heard {
                return Err("the listening model hears another length".into());
            }
            if said < rows {
                return Err("the listening model lost its place".into());
            }
            for (_, head) in self.follow.iter().filter(|(l, h)| l == layer && *h < heads) {
                for (r, looked) in looked.iter_mut().enumerate() {
                    let row = (head * said + said - rows + r) * frames;
                    looked.extend_from_slice(&weights[row..row + frames]);
                }
            }
        }
        Ok(looked)
    }
}

/// Turns scores into the log of each token's chance.
fn chances(scores: &mut [f32]) {
    let top = scores.iter().copied().fold(f32::MIN, f32::max);
    let sum: f32 = scores.iter().map(|s| (s - top).exp()).sum();
    let shift = top + sum.ln();
    for s in scores {
        *s -= shift;
    }
}

/// The middle of each seven neighbors, along a row.
fn smooth(row: &mut [f32]) {
    let n = row.len() as isize;
    let from = row.to_vec();
    let at = |i: isize| {
        from[(if i < 0 {
            -i
        } else if i >= n {
            2 * n - 2 - i
        } else {
            i
        })
        .clamp(0, n - 1) as usize]
    };
    for (i, v) in row.iter_mut().enumerate() {
        let mut near: [f32; 7] = std::array::from_fn(|k| at(i as isize + k as isize - 3));
        near.sort_unstable_by(f32::total_cmp);
        *v = near[3];
    }
}

/// What it costs to say a token was written while a frame sounded, a row of `frames` to a token: the less the
/// heads listened there for it, against how they listen there for all tokens, the more.
fn costs(looked: &[Vec<f32>], frames: usize, heard: usize) -> Vec<f32> {
    let tokens = looked.len();
    let heads = looked.first().map_or(0, |l| l.len() / heard);
    let mut cost = vec![0.0f32; tokens * frames];
    if heads == 0 {
        return cost;
    }
    let mut row = vec![0.0f32; frames];
    for h in 0..heads {
        let of = |t: usize, f: usize| looked[t][h * heard + f];
        let mut mean = vec![0.0f32; frames];
        let mut spread = vec![0.0f32; frames];
        for f in 0..frames {
            mean[f] = (0..tokens).map(|t| of(t, f)).sum::<f32>() / tokens as f32;
            let var = (0..tokens).map(|t| (of(t, f) - mean[f]).powi(2)).sum::<f32>() / tokens as f32;
            spread[f] = var.sqrt().max(1e-9);
        }
        for t in 0..tokens {
            for f in 0..frames {
                row[f] = (of(t, f) - mean[f]) / spread[f];
            }
            smooth(&mut row);
            for f in 0..frames {
                cost[t * frames + f] -= row[f] / heads as f32;
            }
        }
    }
    cost
}

/// The cheapest way through `cost`, moving on a token, a frame, or both at each step: the frame each token starts at.
fn path(cost: &[f32], tokens: usize, frames: usize) -> Vec<usize> {
    if tokens == 0 || frames == 0 {
        return vec![0; tokens];
    }
    let wide = frames + 1;
    let mut total = vec![f32::INFINITY; (tokens + 1) * wide];
    let mut came = vec![0u8; (tokens + 1) * wide];
    total[0] = 0.0;
    for t in 1..=tokens {
        for f in 1..=frames {
            let both = total[(t - 1) * wide + f - 1];
            let token = total[(t - 1) * wide + f];
            let frame = total[t * wide + f - 1];
            let (least, way) = if both <= token && both <= frame {
                (both, 0)
            } else if token <= frame {
                (token, 1)
            } else {
                (frame, 2)
            };
            total[t * wide + f] = cost[(t - 1) * frames + f - 1] + least;
            came[t * wide + f] = way;
        }
    }
    let mut out = vec![0; tokens];
    let (mut t, mut f) = (tokens, frames);
    while t > 0 && f > 0 {
        out[t - 1] = f - 1;
        match came[t * wide + f] {
            0 => (t, f) = (t - 1, f - 1),
            1 => t -= 1,
            _ => f -= 1,
        }
    }
    out
}

/// The model, loaded and ready to listen.
pub struct Ear {
    parts: Arc<Parts>,
    /// The language of what was last heard.
    language: std::cell::Cell<Option<usize>>,
    /// Windows the encoder has been through, by the sample each starts at.
    sounds: RefCell<Vec<(usize, Rc<Value>)>>,
    /// The track's vocal levels and their rate, when known: stretches with no voice in them are not listened to.
    voice: RefCell<Option<(Vec<u8>, f64)>>,
    /// How many samples a window holds: [`WINDOW`], or [`SHORT`] while words lost are followed again.
    window: std::cell::Cell<usize>,
}

/// What an [`Ear`] is made of that is the same for every track, opened once and kept for the next song.
struct Parts {
    t: Tokens,
    listener: Model,
    /// The listener for [`SHORT`] windows, if its file was given.
    short: Option<Model>,
    writer: Writer,
    bands: Vec<(usize, Vec<f32>)>,
    _loaded: crate::held::Loaded,
}

/// The listener's parts by the encoder they were read from, once read.
static KEPT_PARTS: std::sync::Mutex<Option<(std::path::PathBuf, Arc<Parts>)>> = std::sync::Mutex::new(None);

/// Lets go of the kept listener, made again when next asked for; a user holding it keeps it until done.
pub(crate) fn let_go() -> bool {
    KEPT_PARTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().is_some()
}

/// The last ear of a song lets the listener go: hundreds of megabytes, read again in about a second for the next.
impl Drop for Ear {
    fn drop(&mut self) {
        let mut kept = KEPT_PARTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if kept.as_ref().is_some_and(|(_, p)| Arc::ptr_eq(p, &self.parts) && Arc::strong_count(p) == 2) {
            *kept = None;
        }
    }
}

impl Ear {
    /// `short` is the listener for 20 s windows: without it, words lost are not followed again.
    pub fn open(encoder: &Path, decoder: &Path, tokens: &Path, short: Option<&Path>) -> Result<Self, String> {
        let mut kept = KEPT_PARTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let parts = match kept.as_ref() {
            Some((from, parts)) if from == encoder && (short.is_none() || parts.short.is_some()) => parts.clone(),
            _ => {
                let parts = Arc::new(Parts {
                    t: Tokens::read(tokens)?,
                    listener: Model::load(crate::packed::read(encoder)?).map_err(fault)?,
                    short: short.map(|s| Model::load(crate::packed::read(s)?).map_err(fault)).transpose()?,
                    writer: Writer::load(decoder)?,
                    bands: bands(),
                    _loaded: crate::held::Loaded::new(
                        "Whisper",
                        "the CPU",
                        crate::held::file_bytes([encoder, decoder].into_iter().chain(short)),
                    ),
                });
                *kept = Some((encoder.to_owned(), parts.clone()));
                parts
            }
        };
        Ok(Self {
            parts,
            language: std::cell::Cell::new(None),
            sounds: RefCell::default(),
            voice: RefCell::default(),
            window: std::cell::Cell::new(WINDOW),
        })
    }

    /// Tells the ear where the track has a voice: `levels`, `rate` a second.
    pub fn voiced(&self, levels: Vec<u8>, rate: f64) {
        *self.voice.borrow_mut() = Some((levels, rate));
    }

    /// Whether the voice is known to be absent from the window of samples at `from`.
    fn mute(&self, from: usize) -> bool {
        let voice = self.voice.borrow();
        let Some((levels, rate)) = voice.as_ref() else { return false };
        let at = |s: usize| ((s as f64 / RATE as f64 * rate) as usize).min(levels.len());
        let part = &levels[at(from)..at(from + self.window.get())];
        !part.is_empty() && part.iter().all(|&v| v < VOICE)
    }

    /// What the encoder makes of the window of `samples` from `seek`, kept for the next that asks.
    fn sound(&self, samples: &[f32], seek: usize) -> Result<Rc<Value>, String> {
        if let Some((_, sound)) = self.sounds.borrow().iter().find(|(at, _)| *at == seek) {
            return Ok(sound.clone());
        }
        let window = self.window.get();
        let listener = if window == WINDOW {
            &self.parts.listener
        } else {
            self.parts.short.as_ref().ok_or("no short listener")?
        };
        let picture =
            picture(&samples[seek.min(samples.len())..samples.len().min(seek + window)], &self.parts.bands, window);
        let input = ValueView::from_shape([1, MELS, window / HOP], &picture[..]).map_err(fault)?;
        let sound = Rc::new(listener.run_one(input.into(), Some(threads())).map_err(fault)?);
        let mut sounds = self.sounds.borrow_mut();
        if sounds.len() == KEPT {
            sounds.remove(0);
        }
        sounds.push((seek, sound.clone()));
        Ok(sound)
    }

    /// The second each known word starts at in `samples`. Each comes with about when it is sung; the model, made
    /// to write just those words, listens hardest for each where it is.
    pub fn place(
        &self,
        samples: &[f32],
        known: &[(&str, f64)],
        progress: &dyn Fn(i32) -> bool,
    ) -> Result<Vec<f64>, String> {
        let (t, writer) = (&self.parts.t, &self.parts.writer);
        let mut out: Vec<f64> = Vec::with_capacity(known.len());
        while out.len() < known.len() {
            if !progress((out.len() * 100 / known.len()) as i32) {
                return Err("stopped".into());
            }
            let first = out.len();
            let opens = (known[first].1 - LEAD).max(0.0);
            let seek = (opens * RATE as f64) as usize;
            let real = &samples[seek.min(samples.len())..samples.len().min(seek + WINDOW)];
            if real.len() < RATE / 2 {
                out.extend(known[first..].iter().map(|k| k.1));
                break;
            }
            let sound = self.sound(samples, seek)?;
            let spoken = self.spoken(&sound)?;
            // The tokens of each word taken, and the token each word opens with.
            let mut ids = vec![t.start, spoken as i32, t.write, t.untimed];
            let lead = ids.len();
            let mut first_of = Vec::new();
            for (word, near) in &known[first..] {
                let spelled = t.spell(word);
                let fits = ids.len() + spelled.len() <= LONGEST && *near < opens + TAKEN;
                if !first_of.is_empty() && !fits {
                    break;
                }
                first_of.push(ids.len() - lead);
                ids.extend(spelled);
            }
            let tokens = ids.len() - lead + 1;
            let looked = writer.look(&ids, &sound, tokens, HEARD)?;
            let frames = real.len().div_ceil(HOP * 2).clamp(1, HEARD);
            let cost = costs(&looked, frames, HEARD);
            let at = path(&cost, tokens, frames);
            for (w, token) in first_of.iter().enumerate() {
                let until = first_of.get(w + 1).map_or(frames, |next| at[*next].max(at[*token] + 1)).min(frames);
                let row = &cost[token * frames..][at[*token]..until.max(at[*token] + 1).min(frames)];
                let peak = row.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |m| m.0) + at[*token];
                out.push((opens + peak as f64 * STEP - LAG).max(0.0));
            }
        }
        progress(100);
        Ok(out)
    }

    /// How well `known` words fit what is sung where they are said to be: the mean log of the chance the model gives
    /// each of their tokens, written there, over the windows they fall in. Near 0 when they are what is sung; far
    /// below when they are another song's.
    pub fn fit(&self, samples: &[f32], known: &[(&str, f64)]) -> Result<f32, String> {
        let t = &self.parts.t;
        let (mut sum, mut count) = (0.0f32, 0usize);
        let mut first = 0;
        while first < known.len() {
            let opens = (known[first].1 - LEAD).max(0.0);
            let seek = (opens * RATE as f64) as usize;
            if samples.len().saturating_sub(seek) < RATE / 2 {
                break;
            }
            let sound = self.sound(samples, seek)?;
            let spoken = self.spoken(&sound)?;
            let mut ids = vec![t.start, spoken as i32, t.write, t.untimed];
            let lead = ids.len();
            let mut taken = 0;
            for (word, near) in &known[first..] {
                let spelled = t.spell(word);
                if taken > 0 && (ids.len() + spelled.len() > LONGEST || *near >= opens + TAKEN) {
                    break;
                }
                ids.extend(spelled);
                taken += 1;
            }
            let each = self.parts.writer.chances_of(&ids, &sound, lead)?;
            sum += each.iter().sum::<f32>();
            count += each.len();
            first += taken;
        }
        Ok(if count == 0 { 0.0 } else { sum / count as f32 })
    }

    /// The language sung in the window `sound`, found once and kept.
    fn spoken(&self, sound: &Value) -> Result<usize, String> {
        if let Some(spoken) = self.language.get() {
            return Ok(spoken);
        }
        let t = &self.parts.t;
        let mut scores = self.parts.writer.next(&[t.start], sound)?;
        chances(&mut scores);
        let spoken = t.languages.clone().max_by(|a, b| scores[*a].total_cmp(&scores[*b]));
        self.language.set(spoken);
        Ok(spoken.unwrap_or(t.languages.start))
    }

    /// The second each of `words` starts at in `samples`, followed in order a window at a time from `from`: words
    /// placed before a window's last seconds are kept, the rest looked for again in the next. One pass of each half
    /// of the model a window. `progress` hears the words placed so far, and stops it by answering false.
    pub fn follow(
        &self,
        samples: &[f32],
        words: &[&str],
        from: f64,
        progress: &dyn Fn(&[f64]) -> bool,
    ) -> Result<Vec<f64>, String> {
        let (mut out, lost) = self.follow_in(samples, words, from, progress)?;
        let Some(lost) = lost.filter(|_| self.parts.short.is_some()) else { return Ok(out) };
        // Lost where the words go by fast, and the last window's worth kept were likely crowded already: those
        // from a long window before the loss on are followed again, in shorter windows.
        let again = out[..lost].last().map_or(from, |last| (last - WINDOW as f64 / RATE as f64).max(from));
        let kept = out[..lost].partition_point(|&t| t < again);
        self.window.set(SHORT);
        self.sounds.borrow_mut().clear();
        let rest = self.follow_in(samples, &words[kept..], again, &|so_far| {
            let mut all = out[..kept].to_vec();
            all.extend_from_slice(so_far);
            progress(&all)
        });
        self.window.set(WINDOW);
        self.sounds.borrow_mut().clear();
        out.truncate(kept);
        out.extend(rest?.0);
        Ok(out)
    }

    /// [`Self::follow`] in windows of the size set, with how many words were kept if the words were lost.
    fn follow_in(
        &self,
        samples: &[f32],
        words: &[&str],
        from: f64,
        progress: &dyn Fn(&[f64]) -> bool,
    ) -> Result<(Vec<f64>, Option<usize>), String> {
        let window = self.window.get();
        let mut lost = None;
        let (t, writer) = (&self.parts.t, &self.parts.writer);
        let mut out: Vec<f64> = Vec::with_capacity(words.len());
        let mut opens = from.max(0.0);
        let (mut heard_ms, mut read_ms, mut windows) = (0u128, 0u128, 0);
        let (mut backs, mut misses) = (0, 0);
        // How many words were kept when the follower last backed up: it backs up once from each place.
        let mut backed = 0;
        // Misses in a row step on twice as far each: words not sung cost a few windows, not one every few seconds.
        let mut missed = 0u32;
        let most = samples.len().div_ceil(window) * 2 + 2;
        while out.len() < words.len() {
            if windows >= most {
                let last = out.last().copied().unwrap_or(from);
                crate::note(&format!("whisper follow: lost the words after {} of {}", out.len(), words.len()));
                lost = Some(out.len());
                out.resize(words.len(), last);
                break;
            }
            if !progress(&out) {
                return Err("stopped".into());
            }
            let mut seek = (opens * RATE as f64) as usize;
            // Nobody sings in a whole window: on to where somebody does.
            while self.mute(seek) && seek + window < samples.len() {
                seek += window - (FOLLOW_KEEP * RATE as f64) as usize;
            }
            let real = &samples[seek.min(samples.len())..samples.len().min(seek + window)];
            let at_start = seek as f64 / RATE as f64;
            if real.len() < RATE / 2 {
                let last = out.last().copied().unwrap_or(at_start);
                out.resize(words.len(), last);
                break;
            }
            let clock = std::time::Instant::now();
            let sound = self.sound(samples, seek)?;
            let spoken = self.spoken(&sound)?;
            heard_ms += clock.elapsed().as_millis();
            windows += 1;
            // The last word kept opens the window again: it holds the start of the window to where it is sung.
            let anchor = usize::from(!out.is_empty());
            let next = out.len();
            let mut ids = vec![t.start, spoken as i32, t.write, t.untimed];
            let lead = ids.len();
            let mut first_of = Vec::new();
            for word in &words[next - anchor..] {
                let spelled = t.spell(word);
                if !first_of.is_empty() && ids.len() + spelled.len() > LONGEST {
                    break;
                }
                first_of.push(ids.len() - lead);
                ids.extend(spelled);
            }
            let tokens = ids.len() - lead + 1;
            let clock = std::time::Instant::now();
            let heard = window / HOP / 2;
            let looked = writer.look(&ids, &sound, tokens, heard)?;
            let frames = real.len().div_ceil(HOP * 2).clamp(1, heard);
            let cost = costs(&looked, frames, heard);
            let at = path(&cost, tokens, frames);
            read_ms += clock.elapsed().as_millis();
            let last_window = seek + window >= samples.len();
            let all_given = next + first_of.len() - anchor == words.len();
            // Words placed this near the window's end may be those that did not fit, crowded there.
            let limit = if last_window && all_given { f64::INFINITY } else { frames as f64 * STEP - FOLLOW_KEEP };
            let floor = out.last().copied().unwrap_or(0.0);
            let found: Vec<f64> = first_of
                .iter()
                .enumerate()
                .skip(anchor)
                .map(|(w, token)| {
                    let until = first_of.get(w + 1).map_or(frames, |n| at[*n].max(at[*token] + 1)).min(frames);
                    let row = &cost[token * frames..][at[*token]..until.max(at[*token] + 1).min(frames)];
                    let peak = row.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |m| m.0) + at[*token];
                    peak as f64 * STEP
                })
                .collect();
            // Words the window does not hold are piled where the model gave up on them, several on one spot that
            // nobody could sing them in: those from the first pile on are looked for again further on.
            let piled = found.windows(PILE).position(|w| w[PILE - 1] - w[0] < PILE_SPAN).unwrap_or(found.len());
            let mut kept = 0;
            for &found in &found[..piled] {
                if found >= limit {
                    break;
                }
                out.push((at_start + found - LAG).max(floor));
                kept += 1;
            }
            if kept == 0 && piled < found.len() && !last_window {
                // Piled at once: the last words kept may be late, the next already sung; they are looked for again
                // from before them, once, so a step on does not pass the words to where a line comes again.
                if out.len() > BACK && out.len() > backed {
                    backed = out.len();
                    backs += 1;
                    out.truncate(out.len() - BACK);
                    opens = (out[out.len() - 1] - FOLLOW_LEAD).max(0.0);
                    continue;
                }
                opens = at_start + PILE_STEP * f64::from(1u32 << missed.min(3));
                missed += 1;
                misses += 1;
                continue;
            }
            missed = 0;
            if last_window && kept == 0 {
                // The track ends here: what is left is placed where it was, crowded or not.
                let last = out.last().copied().unwrap_or(at_start);
                out.resize(words.len(), last);
                break;
            }
            opens = match out.last() {
                Some(&last) if kept > 0 => (last - FOLLOW_LEAD).max(at_start + STEP),
                // No new word in this window: nobody sings in most of it.
                _ => at_start + frames as f64 * STEP - FOLLOW_KEEP,
            };
        }
        progress(&out);
        crate::note(&format!("whisper follow: {windows} windows ({backs} backed up, {misses} missed), heard in {heard_ms} ms, words read in {read_ms} ms"));
        Ok((out, lost))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_the_spectrum_in_order() {
        let bands = bands();
        assert_eq!(bands.len(), MELS);
        assert!(bands.windows(2).all(|w| w[0].0 <= w[1].0));
        assert!(bands.iter().all(|(first, w)| !w.is_empty() && first + w.len() <= BINS));
    }

    #[test]
    fn a_tone_lights_its_band() {
        let tone: Vec<f32> =
            (0..WINDOW).map(|n| (std::f32::consts::TAU * 1000.0 * n as f32 / RATE as f32).sin()).collect();
        let picture = picture(&tone, &bands(), WINDOW);
        let level = |m: usize| picture[m * FRAMES + FRAMES / 2];
        let loudest = (0..MELS).max_by(|a, b| level(*a).total_cmp(&level(*b))).unwrap();
        // 1 kHz is 15 of the 2840 Hz scale's mels, which run to about 45.2 at 8 kHz.
        assert!((25..=28).contains(&loudest), "{loudest}");
        assert!(picture.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn tokens_follow_the_frames_they_were_heard_in() {
        // Three tokens, each listened for in its own third of 30 frames, by one head.
        let looked: Vec<Vec<f32>> =
            (0..3).map(|t| (0..HEARD).map(|f| if f / 10 == t { 1.0 } else { 0.0 }).collect()).collect();
        assert_eq!(path(&costs(&looked, 30, HEARD), 3, 30), vec![0, 10, 20]);
    }
}
