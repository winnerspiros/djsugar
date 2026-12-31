//! Create's marks: each a few strokes on a grid of 24 by 24 about its middle, so they are sharp at any size, take
//! any colour and cost a handful of shapes.

use sugar_ui::Painter;

/// The marks drawn on buttons, tabs and rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Stop,
    Pause,
    /// Back to the start.
    Start,
    Rec,
    Undo,
    Redo,
    Plus,
    Minus,
    Click,
    More,
    Left,
    Right,
    Up,
    Down,
    Close,
    Search,
    Rack,
    Piano,
    Song,
    Mixer,
    Sound,
    Browse,
    Count,
    Learn,
    Pattern,
    Save,
    Files,
    Export,
    Clone,
    Length,
    Tools,
    Route,
    Snap,
    Chord,
    Key,
    Slide,
    Ghost,
    Select,
    Mute,
    Solo,
    Delete,
    Split,
    Views,
    Wand,
    Next,
    Mark,
    Loop,
    Launch,
    Metre,
    Pencil,
    Brush,
    Eraser,
    Eye,
    Lock,
    Paste,
    Check,
    Volume,
    Filter,
    Link,
    Power,
    Spectrum,
    /// A view given all the room; a window of its own; one lifted out over the others.
    Full,
    Window,
    Lifted,
    Tempo,
    Star,
    Stems,
    Reverse,
    Fit,
    Fade,
    Mic,
    Rotate,
    Dice,
    Steps,
    Drum,
    Bass,
    Keys,
    Pad,
    Pluck,
    Bell,
    Note,
    FadeOut,
    Peak,
    Middle,
    Swap,
    Shrink,
    Prev,
    Before,
    End,
    Duck,
}

/// One stroke or shape of a mark.
enum Part {
    Line(i8, i8, i8, i8),
    /// Strokes from each point to the next.
    Path(&'static [(i8, i8)]),
    /// A box by its left, top, width, height and corner, as an outline or filled.
    Box(i8, i8, i8, i8, i8),
    Fill(i8, i8, i8, i8, i8),
    /// A ring or part of one: middle, radius, then where it starts and how far it runs, in 24ths of a turn from noon.
    Arc(i8, i8, i8, i8, i8),
    Dot(i8, i8, i8),
    Tri([(i8, i8); 3]),
}

use Part::{Arc, Box, Dot, Fill, Line, Path, Tri};

fn parts(mark: Icon) -> &'static [Part] {
    match mark {
        Icon::Play => &[Tri([(-7, -10), (-7, 10), (10, 0)])],
        Icon::Stop => &[Fill(-8, -8, 16, 16, 3)],
        Icon::Pause => &[Fill(-8, -9, 6, 18, 2), Fill(2, -9, 6, 18, 2)],
        Icon::Start => &[Tri([(9, -9), (9, 9), (-6, 0)]), Fill(-10, -9, 4, 18, 1)],
        Icon::Rec => &[Dot(0, 0, 9)],
        Icon::Undo => {
            &[Path(&[(-4, -10), (-9, -5), (-4, 0)]), Line(-9, -5, 3, -5), Arc(3, 2, 8, 0, 12), Line(3, 9, -3, 9)]
        }
        Icon::Redo => {
            &[Path(&[(4, -10), (9, -5), (4, 0)]), Line(9, -5, -3, -5), Arc(-3, 2, 8, 12, 12), Line(-3, 9, 3, 9)]
        }
        Icon::Plus => &[Line(-8, 0, 8, 0), Line(0, -8, 0, 8)],
        Icon::Minus => &[Line(-8, 0, 8, 0)],
        Icon::Click => &[Path(&[(-4, -10), (4, -10), (8, 10), (-8, 10), (-4, -10)]), Line(-1, 5, 9, -8)],
        Icon::More => &[Dot(-8, 0, 2), Dot(0, 0, 2), Dot(8, 0, 2)],
        Icon::Left => &[Path(&[(3, -7), (-4, 0), (3, 7)])],
        Icon::Right => &[Path(&[(-3, -7), (4, 0), (-3, 7)])],
        Icon::Close => &[Line(-6, -6, 6, 6), Line(-6, 6, 6, -6)],
        Icon::Search => &[Arc(-2, -2, 8, 0, 24), Line(5, 5, 10, 10)],
        Icon::Rack => &[
            Fill(-10, -9, 5, 5, 1),
            Fill(-3, -9, 5, 5, 1),
            Box(4, -9, 6, 5, 1),
            Fill(-10, -2, 5, 5, 1),
            Box(-3, -2, 6, 5, 1),
            Fill(4, -2, 5, 5, 1),
            Box(-10, 5, 6, 5, 1),
            Fill(-3, 5, 5, 5, 1),
            Fill(4, 5, 5, 5, 1),
        ],
        Icon::Piano => &[
            Box(-10, -9, 20, 18, 3),
            Line(-3, 1, -3, 8),
            Line(3, 1, 3, 8),
            Fill(-5, -8, 4, 9, 1),
            Fill(1, -8, 4, 9, 1),
        ],
        Icon::Song => &[Fill(-10, -9, 11, 5, 2), Fill(-3, -2, 13, 5, 2), Fill(-10, 5, 8, 5, 2), Fill(3, 5, 7, 5, 2)],
        Icon::Mixer => &[
            Line(-7, -10, -7, 10),
            Line(0, -10, 0, 10),
            Line(7, -10, 7, 10),
            Fill(-10, 1, 6, 5, 2),
            Fill(-3, -7, 6, 5, 2),
            Fill(4, -2, 6, 5, 2),
        ],
        Icon::Sound => {
            &[Line(-10, -2, -10, 2), Line(-5, -6, -5, 6), Line(0, -10, 0, 10), Line(5, -5, 5, 5), Line(10, -2, 10, 2)]
        }
        Icon::Browse => {
            &[Line(-10, -8, 10, -8), Line(-10, 0, -2, 0), Line(-10, 8, -4, 8), Arc(4, 3, 6, 0, 24), Line(8, 7, 11, 10)]
        }
        Icon::Count => &[Arc(0, 1, 10, 3, 21), Line(0, 1, 0, -5), Line(0, 1, 4, 3), Line(-3, -11, 3, -11)],
        Icon::Learn => {
            &[Arc(0, 0, 11, 0, 24), Dot(-6, 1, 2), Dot(-4, -4, 2), Dot(0, -6, 2), Dot(4, -4, 2), Dot(6, 1, 2)]
        }
        Icon::Pattern => &[Fill(-9, -9, 8, 8, 2), Box(1, -9, 8, 8, 2), Box(-9, 1, 8, 8, 2), Fill(1, 1, 8, 8, 2)],
        Icon::Save => {
            &[Path(&[(-10, 3), (-10, 9), (10, 9), (10, 3)]), Line(0, -10, 0, 3), Path(&[(-5, -2), (0, 3), (5, -2)])]
        }
        Icon::Export => {
            &[Path(&[(-10, 3), (-10, 9), (10, 9), (10, 3)]), Line(0, 4, 0, -9), Path(&[(-5, -4), (0, -9), (5, -4)])]
        }
        Icon::Files => &[Path(&[(-10, 9), (-10, -8), (-3, -8), (0, -4), (10, -4), (10, 9), (-10, 9)])],
        Icon::Clone => &[Box(-10, -10, 13, 13, 3), Path(&[(8, -4), (10, -4), (10, 10), (-4, 10), (-4, 8)])],
        Icon::Up => &[Line(0, -8, 0, 8), Path(&[(-6, -2), (0, -8), (6, -2)])],
        Icon::Down => &[Line(0, -8, 0, 8), Path(&[(-6, 2), (0, 8), (6, 2)])],
        Icon::Length => &[
            Line(-10, -8, -10, 8),
            Line(10, -8, 10, 8),
            Line(-6, 0, 6, 0),
            Path(&[(-3, -4), (-7, 0), (-3, 4)]),
            Path(&[(3, -4), (7, 0), (3, 4)]),
        ],
        Icon::Tools => &[Line(-10, -6, 10, -6), Line(-10, 6, 10, 6), Dot(-3, -6, 4), Dot(4, 6, 4)],
        Icon::Route => &[
            Dot(-8, -6, 3),
            Dot(-8, 6, 3),
            Path(&[(-8, -6), (0, 0), (9, 0)]),
            Line(-8, 6, 0, 0),
            Path(&[(5, -4), (9, 0), (5, 4)]),
        ],
        Icon::Snap => {
            &[Line(-8, -9, -8, 1), Line(8, -9, 8, 1), Arc(0, 1, 9, 6, 12), Line(-11, -5, -5, -5), Line(5, -5, 11, -5)]
        }
        Icon::Chord => &[Fill(-10, -9, 14, 5, 2), Fill(-10, -2, 14, 5, 2), Fill(-10, 5, 14, 5, 2), Line(9, -9, 9, 9)],
        Icon::Key => &[Dot(-4, 6, 4), Line(-1, 6, -1, -10), Line(-1, -10, 7, -7)],
        Icon::Slide => &[Dot(-8, 7, 2), Dot(8, -7, 2), Path(&[(-8, 7), (-2, 5), (2, -5), (8, -7)])],
        Icon::Ghost => &[Box(-10, -10, 12, 12, 3), Fill(-2, -2, 12, 12, 3)],
        Icon::Select => &[
            Path(&[(-10, -5), (-10, -10), (-5, -10)]),
            Path(&[(5, -10), (10, -10), (10, -5)]),
            Path(&[(10, 5), (10, 10), (5, 10)]),
            Path(&[(-5, 10), (-10, 10), (-10, 5)]),
            Fill(-4, -4, 8, 8, 2),
        ],
        Icon::Mute => &[
            Path(&[(-10, -4), (-6, -4), (-1, -9), (-1, 9), (-6, 4), (-10, 4), (-10, -4)]),
            Line(4, -4, 11, 4),
            Line(4, 4, 11, -4),
        ],
        Icon::Solo => &[Arc(0, 1, 10, 18, 12), Fill(-11, 0, 6, 9, 2), Fill(5, 0, 6, 9, 2)],
        Icon::Delete => &[
            Line(-9, -6, 9, -6),
            Line(-3, -10, 3, -10),
            Path(&[(-7, -6), (-6, 10), (6, 10), (7, -6)]),
            Line(-2, -1, -2, 5),
            Line(2, -1, 2, 5),
        ],
        Icon::Views => &[Box(-10, -9, 20, 18, 3), Line(-9, 1, 9, 1), Fill(-10, 1, 20, 8, 3)],
        Icon::Split => &[
            Line(0, -10, 0, -5),
            Line(0, -2, 0, 2),
            Line(0, 5, 0, 10),
            Path(&[(-4, -6), (-10, -6), (-10, 6), (-4, 6)]),
            Path(&[(4, -6), (10, -6), (10, 6), (4, 6)]),
        ],
        Icon::Wand => &[
            Line(-9, 9, 3, -3),
            Line(7, -11, 7, -5),
            Line(4, -8, 10, -8),
            Line(9, 1, 9, 5),
            Line(7, 3, 11, 3),
            Line(-5, -9, -5, -5),
            Line(-7, -7, -3, -7),
        ],
        Icon::Next => &[Box(-10, -6, 9, 12, 2), Line(4, 0, 11, 0), Path(&[(7, -4), (11, 0), (7, 4)])],
        Icon::Mark => &[Line(-7, -10, -7, 10), Path(&[(-7, -9), (8, -9), (4, -4), (8, 1), (-7, 1)])],
        Icon::Loop => &[
            Path(&[(-10, 0), (-10, -5), (9, -5)]),
            Path(&[(5, -9), (9, -5), (5, -1)]),
            Path(&[(10, 0), (10, 5), (-9, 5)]),
            Path(&[(-5, 1), (-9, 5), (-5, 9)]),
        ],
        Icon::Launch => &[Box(-10, -10, 20, 20, 4), Tri([(-3, -5), (-3, 5), (6, 0)])],
        Icon::Pencil => &[Path(&[(-10, 10), (-9, 5), (5, -9), (9, -5), (-5, 9), (-10, 10)]), Line(2, -6, 6, -2)],
        Icon::Brush => {
            &[Line(10, -10, -1, 1), Path(&[(-1, 1), (-5, 3), (-6, 7), (-10, 10), (-3, 10), (1, 6), (-1, 1)])]
        }
        Icon::Eraser => {
            &[Path(&[(-10, 3), (2, -9), (9, -2), (-2, 9), (-5, 9), (-10, 3)]), Line(-4, -3, 3, 4), Line(-2, 9, 10, 9)]
        }
        Icon::Eye => &[Path(&[(-11, 0), (-5, -6), (5, -6), (11, 0), (5, 6), (-5, 6), (-11, 0)]), Dot(0, 0, 3)],
        Icon::Lock => &[Fill(-8, -1, 16, 11, 3), Arc(0, -3, 5, 18, 12), Line(-5, -3, -5, 0), Line(5, -3, 5, 0)],
        Icon::Paste => &[Box(-9, -8, 18, 19, 3), Fill(-5, -11, 10, 6, 2), Line(-4, 2, 4, 2), Line(-4, 6, 2, 6)],
        Icon::Check => &[Path(&[(-9, 1), (-3, 7), (9, -7)])],
        Icon::Volume => &[
            Path(&[(-10, -4), (-6, -4), (-1, -9), (-1, 9), (-6, 4), (-10, 4), (-10, -4)]),
            Arc(-1, 0, 6, 2, 8),
            Arc(-1, 0, 11, 2, 8),
        ],
        Icon::Filter => &[Path(&[(-10, -9), (10, -9), (3, 0), (3, 8), (-3, 10), (-3, 0), (-10, -9)])],
        Icon::Link => &[Box(-11, -5, 12, 10, 5), Box(-1, -5, 12, 10, 5)],
        Icon::Power => &[Arc(0, 1, 9, 3, 18), Line(0, -10, 0, -1)],
        Icon::Full => &[
            Path(&[(3, -9), (9, -9), (9, -3)]),
            Path(&[(-3, 9), (-9, 9), (-9, 3)]),
            Line(9, -9, 2, -2),
            Line(-9, 9, -2, 2),
        ],
        Icon::Window => &[
            Path(&[(0, -8), (-9, -8), (-9, 9), (8, 9), (8, 0)]),
            Path(&[(3, -10), (10, -10), (10, -3)]),
            Line(10, -10, 1, -1),
        ],
        Icon::Lifted => &[Path(&[(-3, 4), (-10, 4), (-10, -9), (4, -9), (4, -5)]), Box(-3, -4, 13, 13, 2)],
        Icon::Spectrum => &[
            Line(-10, 10, -10, 0),
            Line(-6, 10, -6, -8),
            Line(-2, 10, -2, -4),
            Line(2, 10, 2, 2),
            Line(6, 10, 6, -2),
            Line(10, 10, 10, 6),
        ],
        Icon::Star => &[Path(&[
            (0, -10),
            (3, -3),
            (10, -3),
            (4, 2),
            (6, 9),
            (0, 5),
            (-6, 9),
            (-4, 2),
            (-10, -3),
            (-3, -3),
            (0, -10),
        ])],
        Icon::Tempo => &[Arc(0, 3, 11, 16, 16), Line(0, 3, 5, -4), Dot(0, 3, 2)],
        Icon::Metre => &[Line(-8, 8, 8, -8), Line(-8, -9, -8, -2), Line(8, 2, 8, 9)],
        Icon::Stems => &[
            Path(&[(0, -10), (10, -5), (0, 0), (-10, -5), (0, -10)]),
            Path(&[(-10, 0), (0, 5), (10, 0)]),
            Path(&[(-10, 5), (0, 10), (10, 5)]),
        ],
        Icon::Reverse => &[Path(&[(-1, -7), (-9, 0), (-1, 7)]), Path(&[(8, -7), (0, 0), (8, 7)])],
        Icon::Fit => &[Line(-10, -9, -10, 9), Line(10, -9, 10, 9), Fill(-6, -4, 12, 8, 2)],
        Icon::Fade => &[Path(&[(-10, 8), (-3, 6), (3, -5), (10, -8)]), Line(-10, 8, 10, 8)],
        Icon::Mic => &[Fill(-4, -11, 8, 13, 4), Arc(0, -1, 9, 6, 12), Line(0, 8, 0, 11), Line(-4, 11, 4, 11)],
        Icon::Rotate => &[Arc(0, 0, 9, 3, 19), Path(&[(1, -9), (6, -7), (4, -2)])],
        Icon::Dice => &[Box(-10, -10, 20, 20, 5), Dot(-4, -4, 2), Dot(4, 4, 2), Dot(4, -4, 2), Dot(-4, 4, 2)],
        Icon::Steps => &[Fill(-10, 2, 4, 8, 1), Fill(-4, -3, 4, 13, 1), Fill(2, -9, 4, 19, 1), Fill(8, -1, 4, 11, 1)],
        Icon::Drum => &[Arc(0, 3, 9, 0, 24), Dot(0, 3, 3), Line(3, -4, 10, -10)],
        Icon::Bass => &[Path(&[(-10, 0), (-7, -8), (-3, -8), (0, 0), (3, 8), (7, 8), (10, 0)])],
        Icon::Keys => &[
            Line(-9, -9, -9, 9),
            Line(-3, 0, -3, 9),
            Line(3, 0, 3, 9),
            Line(9, -9, 9, 9),
            Fill(-6, -9, 5, 9, 1),
            Fill(1, -9, 5, 9, 1),
        ],
        Icon::Pad => &[
            Path(&[(-11, 4), (-6, -2), (-1, 1), (4, -5), (11, -1)]),
            Path(&[(-11, 9), (-6, 4), (-1, 7), (4, 1), (11, 5)]),
        ],
        Icon::Pluck => &[Path(&[(-10, 8), (-7, -9), (-3, 2), (2, 6), (10, 8)])],
        Icon::Bell => {
            &[Path(&[(-9, 6), (-6, 2), (-6, -3), (-3, -8), (3, -8), (6, -3), (6, 2), (9, 6), (-9, 6)]), Dot(0, 9, 2)]
        }
        Icon::Duck => &[Path(&[(-11, -6), (-6, -6), (-4, 7), (2, 0), (7, -5), (11, -6)]), Line(-11, 10, 11, 10)],
        Icon::Note => &[Dot(-5, 7, 4), Dot(6, 5, 4), Line(-2, 7, -2, -8), Line(9, 5, 9, -10), Line(-2, -8, 9, -10)],
        Icon::FadeOut => &[Path(&[(-10, -8), (-3, -5), (3, 6), (10, 8)]), Line(-10, 8, 10, 8)],
        Icon::Peak => &[Line(-10, -9, 10, -9), Line(-6, 10, -6, -1), Line(0, 10, 0, -5), Line(6, 10, 6, 3)],
        Icon::Middle => &[
            Line(-11, 0, 11, 0),
            Line(0, -11, 0, -4),
            Path(&[(-4, -8), (0, -4), (4, -8)]),
            Line(0, 11, 0, 4),
            Path(&[(-4, 8), (0, 4), (4, 8)]),
        ],
        Icon::Swap => &[
            Line(-9, -5, 9, -5),
            Path(&[(5, -9), (9, -5), (5, -1)]),
            Line(9, 5, -9, 5),
            Path(&[(-5, 1), (-9, 5), (-5, 9)]),
        ],
        Icon::Shrink => &[
            Line(-11, 0, -3, 0),
            Path(&[(-7, -5), (-3, 0), (-7, 5)]),
            Line(11, 0, 3, 0),
            Path(&[(7, -5), (3, 0), (7, 5)]),
        ],
        Icon::Prev => &[Box(1, -6, 9, 12, 2), Line(-4, 0, -11, 0), Path(&[(-7, -4), (-11, 0), (-7, 4)])],
        Icon::Before => &[Line(-10, -8, -10, 8), Line(-5, 0, 10, 0), Path(&[(-1, -5), (-6, 0), (-1, 5)])],
        Icon::End => &[Line(10, -8, 10, 8), Line(5, 0, -10, 0), Path(&[(1, -5), (6, 0), (1, 5)])],
    }
}

/// `mark` about `c`, `u` from its middle to its edge, stroked in `ink`.
pub fn icon(p: &mut Painter, (x, y): (f32, f32), u: f32, mark: Icon, ink: u32) {
    let k = u / 12.0;
    let w = (u * 0.17).max(1.3);
    let at = |(a, b): (i8, i8)| (x + f32::from(a) * k, y + f32::from(b) * k);
    let len = |v: i8| f32::from(v) * k;
    for part in parts(mark) {
        match *part {
            Line(a, b, c, d) => p.line(at((a, b)), at((c, d)), w, ink),
            Path(points) => points.windows(2).for_each(|q| p.line(at(q[0]), at(q[1]), w, ink)),
            Box(a, b, c, d, r) => {
                let (l, t) = at((a, b));
                p.outlined(l, t, len(c), len(d), len(r), 0, w, ink);
            }
            Fill(a, b, c, d, r) => {
                let (l, t) = at((a, b));
                p.rect(l, t, len(c), len(d), len(r), ink);
            }
            Arc(a, b, r, from, sweep) => {
                let (cx, cy) = at((a, b));
                p.arc(cx, cy, len(r) + w * 0.5, w, f32::from(from) / 24.0, f32::from(sweep) / 24.0, ink);
            }
            Dot(a, b, r) => {
                let ((cx, cy), r) = (at((a, b)), len(r));
                p.rect(cx - r, cy - r, r * 2.0, r * 2.0, r, ink);
            }
            Tri(c) => p.tri(c.map(at), u * 0.12, ink),
        }
    }
}
