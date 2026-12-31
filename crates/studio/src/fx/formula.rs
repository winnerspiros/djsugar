//! A formula that moves a knob: `0.5 + 0.5 * sin(beat / 4)` and the like, written by hand.
//!
//! The text is made into a short list of steps off the audio thread; working it out then takes no memory.

/// What a formula can read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    /// Beats and seconds from the song's start.
    pub beat: f64,
    pub seconds: f64,
    pub bpm: f32,
    /// How loud the followed strip is, 0 to 1.
    pub level: f32,
    /// Three knobs of its own.
    pub a: f32,
    pub b: f32,
    pub c: f32,
}

/// The names a formula knows, for the panel to show.
pub const FORMULA_NAMES: [&str; 8] = ["beat", "seconds", "bpm", "level", "a", "b", "c", "pi"];
/// Its functions, each with how many values it takes. The waves count their phase in turns.
pub const FORMULA_FUNCTIONS: [(&str, usize); 17] = [
    ("sin", 1),
    ("cos", 1),
    ("tri", 1),
    ("saw", 1),
    ("square", 1),
    ("abs", 1),
    ("sqrt", 1),
    ("exp", 1),
    ("floor", 1),
    ("fract", 1),
    ("random", 1),
    ("min", 2),
    ("max", 2),
    ("mod", 2),
    ("step", 2),
    ("mix", 3),
    ("clamp", 3),
];

/// The most values waiting at once, and the most steps.
const DEEP: usize = 24;
const LONGEST: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Number(f64),
    /// By place in [`FORMULA_NAMES`].
    Name(u8),
    /// By place in [`FORMULA_FUNCTIONS`].
    Call(u8),
    Turn,
    Two(char),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    steps: Vec<Step>,
}

impl Formula {
    /// Reads `text`; what is wrong with it, in plain words, when it is no formula.
    pub fn new(text: &str) -> Result<Self, String> {
        let mut r = Reader { text, at: 0, steps: Vec::new(), waiting: 0, inside: 0 };
        r.compare()?;
        r.space();
        match r.text[r.at..].chars().next() {
            Some(c) => Err(format!("\"{c}\" is not expected here")),
            None => Ok(Self { steps: r.steps }),
        }
    }

    /// Its value now; 0 where it has none (a division by nothing).
    pub fn value(&self, x: &Inputs) -> f32 {
        let mut stack = [0.0f64; DEEP];
        let mut n = 0;
        for s in &self.steps {
            match *s {
                Step::Number(v) => {
                    stack[n] = v;
                    n += 1;
                }
                Step::Name(i) => {
                    stack[n] = match i {
                        0 => x.beat,
                        1 => x.seconds,
                        2 => f64::from(x.bpm),
                        3 => f64::from(x.level),
                        4 => f64::from(x.a),
                        5 => f64::from(x.b),
                        6 => f64::from(x.c),
                        _ => std::f64::consts::PI,
                    };
                    n += 1;
                }
                Step::Turn => stack[n - 1] = -stack[n - 1],
                Step::Two(op) => {
                    let (a, b) = (stack[n - 2], stack[n - 1]);
                    n -= 1;
                    stack[n - 1] = match op {
                        '+' => a + b,
                        '-' => a - b,
                        '*' => a * b,
                        '/' => a / b,
                        '^' => a.powf(b),
                        '<' => f64::from(u8::from(a < b)),
                        _ => f64::from(u8::from(a > b)),
                    };
                }
                Step::Call(i) => {
                    let (name, takes) = FORMULA_FUNCTIONS[usize::from(i)];
                    n -= takes - 1;
                    let v = &stack[n - 1..n - 1 + takes];
                    stack[n - 1] = call(name, v);
                }
            }
        }
        let v = stack[0] as f32;
        if v.is_finite() { v } else { 0.0 }
    }
}

fn call(name: &str, v: &[f64]) -> f64 {
    let turn = v[0] - v[0].floor();
    match name {
        "sin" => (std::f64::consts::TAU * turn).sin(),
        "cos" => (std::f64::consts::TAU * turn).cos(),
        "tri" => 1.0 - (2.0 * turn - 1.0).abs(),
        "saw" | "fract" => turn,
        "square" => f64::from(u8::from(turn < 0.5)),
        "abs" => v[0].abs(),
        "sqrt" => v[0].max(0.0).sqrt(),
        "exp" => v[0].exp(),
        "floor" => v[0].floor(),
        "random" => {
            // The same for the same whole number, so a song plays the same every time.
            let mut h = (v[0].floor() as i64 as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
            h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((h ^ (h >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        }
        "min" => v[0].min(v[1]),
        "max" => v[0].max(v[1]),
        "mod" => v[0] - v[1] * (v[0] / v[1]).floor(),
        "step" => f64::from(u8::from(v[1] >= v[0])),
        "mix" => v[0] + (v[1] - v[0]) * v[2],
        _ => v[0].max(v[1]).min(v[2]),
    }
}

/// Reads a formula left to right, the loosest signs first.
struct Reader<'a> {
    text: &'a str,
    at: usize,
    steps: Vec<Step>,
    /// Values waiting on the stack once these steps have run.
    waiting: usize,
    /// Brackets, signs and powers the place read is inside of.
    inside: usize,
}

type Read = Result<(), String>;

impl Reader<'_> {
    fn space(&mut self) {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start().len();
    }

    /// Goes past the next sign when it is one of `signs`.
    fn sign(&mut self, signs: &str) -> Option<char> {
        self.space();
        let c = self.text[self.at..].chars().next().filter(|c| signs.contains(*c))?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn put(&mut self, s: Step) -> Read {
        self.waiting = match s {
            Step::Number(_) | Step::Name(_) => self.waiting + 1,
            Step::Turn => self.waiting,
            Step::Two(_) => self.waiting - 1,
            Step::Call(i) => self.waiting + 1 - FORMULA_FUNCTIONS[usize::from(i)].1,
        };
        if self.waiting > DEEP || self.steps.len() >= LONGEST {
            return Err("the formula is too long".into());
        }
        self.steps.push(s);
        Ok(())
    }

    fn chain(&mut self, signs: &str, next: fn(&mut Self) -> Read) -> Read {
        next(self)?;
        while let Some(op) = self.sign(signs) {
            next(self)?;
            self.put(Step::Two(op))?;
        }
        Ok(())
    }

    fn compare(&mut self) -> Read {
        self.chain("<>", Self::sum)
    }

    fn sum(&mut self) -> Read {
        self.chain("+-", Self::product)
    }

    fn product(&mut self) -> Read {
        self.chain("*/", Self::signed)
    }

    /// One step deeper; text can only nest so far before the reader itself would run out of room.
    fn deeper(&mut self, next: fn(&mut Self) -> Read) -> Read {
        self.inside += 1;
        if self.inside > 64 {
            return Err("the formula is too long".into());
        }
        let done = next(self);
        self.inside -= 1;
        done
    }

    fn signed(&mut self) -> Read {
        if self.sign("-").is_some() {
            self.deeper(Self::signed)?;
            return self.put(Step::Turn);
        }
        self.one()?;
        if self.sign("^").is_some() {
            self.deeper(Self::signed)?;
            self.put(Step::Two('^'))?;
        }
        Ok(())
    }

    /// A number, a name, a function or something in brackets.
    fn one(&mut self) -> Read {
        if self.sign("(").is_some() {
            self.deeper(Self::compare)?;
            return self.close();
        }
        self.space();
        let rest = &self.text[self.at..];
        let long = |f: fn(char) -> bool| rest.find(|c| !f(c)).unwrap_or(rest.len());
        let digits = long(|c| c.is_ascii_digit() || c == '.');
        if digits > 0 {
            let number = &rest[..digits];
            self.at += digits;
            let v = number.parse().map_err(|_| format!("\"{number}\" is not a number"))?;
            return self.put(Step::Number(v));
        }
        let word = &rest[..long(|c| c.is_ascii_alphabetic())];
        if word.is_empty() {
            return Err(rest.chars().next().map_or_else(
                || "something is missing at the end".into(),
                |c| format!("\"{c}\" is not expected here"),
            ));
        }
        self.at += word.len();
        let word = word.to_ascii_lowercase();
        if let Some(i) = FORMULA_NAMES.iter().position(|n| *n == word) {
            return self.put(Step::Name(i as u8));
        }
        let Some(i) = FORMULA_FUNCTIONS.iter().position(|f| f.0 == word) else {
            return Err(format!("\"{word}\" is not known"));
        };
        let takes = FORMULA_FUNCTIONS[i].1;
        if self.sign("(").is_none() {
            return Err(format!("{word} needs brackets"));
        }
        for k in 0..takes {
            if k > 0 && self.sign(",").is_none() {
                return Err(format!("{word} takes {takes} values"));
            }
            self.deeper(Self::compare)?;
        }
        if self.sign(",").is_some() {
            return Err(format!("{word} takes {takes} {}", if takes == 1 { "value" } else { "values" }));
        }
        self.close()?;
        self.put(Step::Call(i as u8))
    }

    fn close(&mut self) -> Read {
        if self.sign(")").is_some() { Ok(()) } else { Err("a closing bracket is missing".into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    fn at(text: &str, x: &Inputs) -> f32 {
        let f = Formula::new(text).unwrap();
        assert_no_alloc(|| f.value(x))
    }

    #[test]
    fn formulas_count_as_written() {
        let x = Inputs { beat: 1.0, seconds: 2.5, bpm: 120.0, level: 0.25, a: 0.5, b: 2.0, c: 3.0 };
        for (text, want) in [
            ("1 + 2 * 3", 7.0),
            ("(1+2)*3", 9.0),
            ("2 ^ 3 ^ 2", 512.0),
            ("-2 ^ 2", -4.0),
            ("2 ^ -1", 0.5),
            ("10 - 4 - 3", 3.0),
            ("0.5 + 0.5 * sin(beat / 4)", 1.0),
            ("mix(a, b, 0.5) * C", 3.75),
            ("max(level, 0.1) > 0.2", 1.0),
            ("mod(-1, 4)", 3.0),
            ("step(3, seconds)", 0.0),
            ("clamp(bpm, 0, 1)", 1.0),
            ("tri(0.25) + saw(1.75) + square(0.6)", 1.25),
            ("1 / 0", 0.0),
        ] {
            assert!((at(text, &x) - want).abs() < 1e-5, "{text}: {}", at(text, &x));
        }
        let (r, again) = (at("random(beat * 4)", &x), at("random(4.7)", &x));
        assert!(r == again && (0.0..1.0).contains(&r) && r != at("random(5)", &x));
    }

    #[test]
    fn mistakes_are_told_in_plain_words() {
        for (text, want) in [
            ("", "something is missing at the end"),
            ("1 +", "something is missing at the end"),
            ("(1", "a closing bracket is missing"),
            ("wobble(1)", "\"wobble\" is not known"),
            ("sin 1", "sin needs brackets"),
            ("mix(1, 2)", "mix takes 3 values"),
            ("sin(1, 2)", "sin takes 1 value"),
            ("1.2.3", "\"1.2.3\" is not a number"),
            ("2 $ 3", "\"$\" is not expected here"),
        ] {
            assert_eq!(Formula::new(text).unwrap_err(), want, "{text}");
        }
        for text in ["(".repeat(5000), "-".repeat(5000) + "1", "1+".repeat(5000) + "1", "1+(".repeat(60)] {
            assert!(Formula::new(&text).is_err());
        }
    }
}
