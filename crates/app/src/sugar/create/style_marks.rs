//! The mark each of Create's buttons is known by, wherever it stands: in the transport, a tool row, a list or a sheet.

use super::style::Icon;
use super::{
    Cr,
    browser::Br,
    edit::{Act, Ed, Pick},
    fxui::Fx,
    mixer::Mx,
    pads::Pd,
    pianoroll, playlist, playlist_auto,
    rack::Rk,
    rack_shape,
    record::Rc,
    shell::Sh,
    sound::Sp,
    transport::Tp,
    zones::Zn,
};

/// The mark `t` is known by, and the group of a tool row it stands with: what is chosen or placed, what is done to
/// it, helpers, how the view goes, and what goes out. None for those that show a value or a name instead.
pub(super) fn mark_of(t: Cr) -> Option<(Icon, u8)> {
    Some(match t {
        Cr::Record => (Icon::Rec, 0),
        Cr::Undo => (Icon::Undo, 0),
        Cr::Redo => (Icon::Redo, 0),
        Cr::Click => (Icon::Click, 0),
        Cr::CountIn => (Icon::Count, 0),
        Cr::Learn => (Icon::Learn, 0),
        Cr::Mode => (Icon::Pattern, 0),
        Cr::Save => (Icon::Save, 0),
        Cr::Files => (Icon::Files, 0),
        Cr::Export => (Icon::Export, 0),
        Cr::Pattern(by) => (if by < 0 { Icon::Left } else { Icon::Right }, 0),
        Cr::Section(_) => (Icon::Rack, 0),
        Cr::NewPattern | Cr::NewArrangement => (Icon::Plus, 1),
        Cr::ClonePattern => (Icon::Clone, 1),
        Cr::Route(_) => (Icon::Route, 1),
        Cr::AddChannel => (Icon::Rack, 0),
        Cr::AddClip => (Icon::Song, 0),
        Cr::Browse(Br::Star) => (Icon::Star, 1),
        Cr::Browse(Br::Keep) => (Icon::Save, 1),
        Cr::Browse(Br::Replace) => (Icon::Rotate, 0),
        Cr::Browse(Br::InTime) => (Icon::Tempo, 1),
        Cr::Browse(Br::Beat | Br::SongBeat) => (Icon::Steps, 2),
        Cr::Browse(Br::Hear) => (Icon::Play, 0),
        Cr::Browse(Br::Fits) => (Icon::Key, 0),
        Cr::Browse(Br::Kinds) => (Icon::Filter, 0),
        Cr::Pads(t) => pads(t)?,
        Cr::Zones(t) => zones(t)?,
        Cr::RemoveChannel => (Icon::Delete, 1),
        Cr::Solo => (Icon::Solo, 1),
        Cr::Fill(3 | 4) => (Icon::Rotate, 1),
        Cr::Fill(5) => (Icon::Close, 1),
        Cr::Fill(_) => (Icon::Steps, 1),
        Cr::Beat | Cr::Starter | Cr::AutoArrange => (Icon::Wand, 2),
        Cr::NextSection => (Icon::Next, 2),
        Cr::Mark => (Icon::Mark, 3),
        Cr::Loop => (Icon::Loop, 3),
        Cr::Launch => (Icon::Launch, 3),
        Cr::Metre => (Icon::Metre, 3),
        Cr::Rename(_) => (Icon::Pencil, 1),
        Cr::Roll(t) => roll(t)?,
        Cr::Song(t) => song(t)?,
        Cr::Rack(t) => rack(t)?,
        Cr::Mix(t) => mix(t)?,
        Cr::Fx(t) => fx(t)?,
        Cr::Edit(t) => edit(t)?,
        Cr::Rec(t) => rec(t)?,
        Cr::Sound(t) => sound(t)?,
        Cr::Wave(super::wave::Wt::Page | super::wave::Wt::Take) => (Icon::Bass, 0),
        Cr::Shell(Sh::Tap) => (Icon::Tempo, 0),
        Cr::Shell(Sh::Ask) => (Icon::Eye, 0),
        Cr::Key(_) => (Icon::Search, 0),
        Cr::Transport(Tp::Pause) => (Icon::Pause, 0),
        Cr::Transport(Tp::Start) => (Icon::Start, 0),
        _ => return None,
    })
}

fn roll(t: pianoroll::Pr) -> Option<(Icon, u8)> {
    use super::pianoroll_tools::{Quick, Tool};
    use pianoroll::{Menu, Mode, Pr};
    Some(match t {
        Pr::Menu(Menu::Mode) => (Icon::Pencil, 0),
        Pr::Menu(Menu::Notes) => (Icon::Select, 1),
        Pr::Menu(Menu::Channel) => (Icon::Rack, 0),
        Pr::Menu(Menu::Snap) => (Icon::Snap, 1),
        Pr::Menu(Menu::Key) => (Icon::Key, 1),
        Pr::Menu(Menu::Chord) => (Icon::Chord, 1),
        Pr::Menu(Menu::Tools) => (Icon::Tools, 2),
        Pr::Menu(Menu::Ideas) => (Icon::Wand, 2),
        Pr::Tool(Tool::Chords) => (Icon::Chord, 2),
        Pr::Tool(Tool::Melody) => (Icon::Note, 2),
        Pr::Tool(Tool::Bass) => (Icon::Bass, 2),
        Pr::Tool(Tool::Voices) => (Icon::Piano, 2),
        Pr::WholeTune => (Icon::Wand, 2),
        Pr::FindKey => (Icon::Key, 2),
        Pr::Menu(Menu::View) => (Icon::Eye, 3),
        Pr::Menu(Menu::Phrases) => (Icon::Note, 2),
        Pr::Menu(Menu::Lane) => (Icon::Steps, 3),
        Pr::Quick(Quick::Mute) => (Icon::Mute, 1),
        Pr::Quick(Quick::Carry) => (Icon::Slide, 1),
        Pr::Quick(Quick::Slide) => (Icon::Link, 1),
        Pr::Mode(m) | Pr::Modes(m) => {
            let mark = match m {
                Mode::Draw => Icon::Pencil,
                Mode::Paint => Icon::Brush,
                Mode::Hits => Icon::Drum,
                Mode::Erase => Icon::Eraser,
                Mode::Mute => Icon::Mute,
                Mode::Slice => Icon::Split,
                Mode::Select => Icon::Select,
                Mode::Zoom => Icon::Search,
                Mode::Hear => Icon::Volume,
            };
            (mark, 0)
        }
        Pr::Lock => (Icon::Lock, 1),
        Pr::Progression(_) => (Icon::Wand, 2),
        Pr::Feel(_) => (Icon::Dice, 2),
        Pr::Catch => (Icon::Rec, 2),
        Pr::Ghosts => (Icon::Ghost, 3),
        Pr::Follow => (Icon::Next, 3),
        Pr::Aloud => (Icon::Volume, 3),
        Pr::Typing => (Icon::Piano, 3),
        Pr::Step(super::pianoroll_step::St::On) => (Icon::Steps, 2),
        Pr::Fit => (Icon::Fit, 3),
        Pr::Zoom(n) => {
            let mark = match n {
                0 => Icon::Plus,
                1 => Icon::Minus,
                super::pianoroll_touch::ZOOM_CHOSEN => Icon::Select,
                super::pianoroll_touch::ZOOM_BACK => Icon::Undo,
                _ => Icon::Metre,
            };
            (mark, 3)
        }
        Pr::LoopSpan => (Icon::Loop, 3),
        Pr::FromMarker => (Icon::Play, 3),
        Pr::Copy => (Icon::Clone, 1),
        Pr::Cut => (Icon::Split, 1),
        Pr::Paste => (Icon::Paste, 1),
        Pr::Dup => (Icon::Clone, 1),
        Pr::Delete => (Icon::Delete, 1),
        Pr::All | Pr::Invert => (Icon::Select, 1),
        Pr::Line => (Icon::Fade, 3),
        Pr::Together => (Icon::Link, 3),
        Pr::Second => (Icon::Views, 3),
        Pr::Stretch => (Icon::Length, 1),
        Pr::Listen => (Icon::Mic, 2),
        Pr::Steps => (Icon::Rack, 2),
        Pr::Keep | Pr::KeepMidi => (Icon::Save, 2),
        Pr::Forget => (Icon::Delete, 2),
        Pr::Replace => (Icon::Rec, 3),
        Pr::Space(more) => (if more { Icon::Plus } else { Icon::Minus }, 3),
        Pr::SameColour => (Icon::Select, 1),
        Pr::Done(true) => (Icon::Check, 0),
        Pr::Done(false) => (Icon::Close, 0),
        Pr::Reset => (Icon::Rotate, 0),
        Pr::Another => (Icon::Dice, 0),
        Pr::Quick(Quick::More(m)) if m.chooses() => (Icon::Select, 1),
        Pr::SendTo(_) => (Icon::Route, 1),
        Pr::Copying => (Icon::Clone, 1),
        Pr::Rekey => (Icon::Link, 1),
        Pr::Names => (Icon::Chord, 3),
        Pr::Backdrop => (Icon::Sound, 3),
        Pr::LaneSize => (Icon::Length, 3),
        Pr::MarkHere => (Icon::Mark, 3),
        Pr::KeepKnobs => (Icon::Save, 2),
        _ => return None,
    })
}

fn song(t: playlist::Sg) -> Option<(Icon, u8)> {
    use super::playlist_menu::Menu;
    use playlist::{Ct, Mk, Sg, Tool, Tr};
    Some(match t {
        Sg::Tool(tool) => (
            match tool {
                Tool::Draw => Icon::Pencil,
                Tool::Paint => Icon::Brush,
                Tool::Select => Icon::Select,
                Tool::Slice => Icon::Split,
                Tool::Slip => Icon::Length,
                Tool::Mute => Icon::Mute,
                Tool::Erase => Icon::Eraser,
            },
            0,
        ),
        Sg::Menu(Menu::Tool) => (Icon::Pencil, 0),
        Sg::Menu(Menu::Snap) => (Icon::Snap, 0),
        Sg::Menu(Menu::Place) => (Icon::Pattern, 0),
        Sg::Menu(Menu::Clip) => (Icon::Select, 1),
        Sg::Menu(Menu::Fade) => (Icon::Fade, 1),
        Sg::Menu(Menu::Shape | Menu::Ease) => (Icon::Slide, 1),
        Sg::Menu(Menu::Launch) => (Icon::Tempo, 3),
        Sg::Menu(Menu::Time) => (Icon::Length, 3),
        Sg::Menu(Menu::Look) => (Icon::Eye, 3),
        Sg::Menu(Menu::Arrangement) => (Icon::Song, 4),
        Sg::Menu(Menu::Build) => (Icon::Wand, 4),
        Sg::Clip(c) => (
            match c {
                Ct::Cut | Ct::Split | Ct::SplitHere | Ct::SplitBox => Icon::Split,
                Ct::Copy | Ct::Double => Icon::Clone,
                Ct::Paste => Icon::Paste,
                Ct::Delete => Icon::Delete,
                Ct::Mute => Icon::Mute,
                Ct::Reverse => Icon::Reverse,
                Ct::Fit | Ct::Stretch => Icon::Fit,
                Ct::Unique => Icon::Pattern,
                Ct::Open => Icon::Piano,
                Ct::Curve(_) => Icon::Fade,
                Ct::Take(_) | Ct::Parts => Icon::Stems,
                _ => return None,
            },
            1,
        ),
        Sg::Track(_, k) => (
            match k {
                Tr::Rename => Icon::Pencil,
                Tr::Mute => Icon::Mute,
                Tr::Solo => Icon::Solo,
                Tr::Clone => Icon::Clone,
                Tr::Insert => Icon::Plus,
                Tr::Remove => Icon::Delete,
                Tr::Strip(_) => Icon::Route,
                _ => return None,
            },
            1,
        ),
        Sg::Marker(_, k) => (
            match k {
                Mk::Rename => Icon::Pencil,
                Mk::Go => Icon::Next,
                Mk::Loop => Icon::Loop,
                Mk::Double => Icon::Clone,
                Mk::Cut => Icon::Split,
                Mk::Remove => Icon::Delete,
                _ => return None,
            },
            1,
        ),
        Sg::Auto(playlist_auto::Au::Flip) => (Icon::Reverse, 1),
        Sg::Automate => (Icon::Slide, 1),
        Sg::StopAll => (Icon::Stop, 3),
        _ => return None,
    })
}

fn rack(t: Rk) -> Option<(Icon, u8)> {
    Some(match t {
        Rk::Sheet(super::rack::Page::Show) => (Icon::Filter, 1),
        Rk::Sheet(_) => (Icon::Tools, 0),
        Rk::Many | Rk::Everyone => (Icon::Select, 1),
        Rk::Mute => (Icon::Mute, 1),
        Rk::Solo => (Icon::Solo, 1),
        Rk::InARow | Rk::NameStrip => (Icon::Route, 1),
        Rk::Graph => (Icon::Steps, 0),
        Rk::Tracker => (Icon::Song, 0),
        Rk::Invert => (Icon::Ghost, 1),
        Rk::Mono => (Icon::Note, 1),
        Rk::Random => (Icon::Dice, 1),
        Rk::Length | Rk::Half | Rk::Fit => (Icon::Length, 1),
        Rk::Twice => (Icon::Clone, 1),
        Rk::Cut => (Icon::Split, 1),
        Rk::Copy | Rk::Clone | Rk::CopyLine => (Icon::Clone, 1),
        Rk::Paste | Rk::PasteLine => (Icon::Paste, 1),
        Rk::ToNotes => (Icon::Piano, 2),
        Rk::ToSteps => (Icon::Rack, 2),
        Rk::Replace => (Icon::Sound, 1),
        Rk::Shape(rack_shape::Sh::Copy) => (Icon::Clone, 1),
        Rk::Shape(rack_shape::Sh::Paste) => (Icon::Paste, 1),
        Rk::PatternRemove | Rk::Unused | Rk::Wipe => (Icon::Delete, 1),
        Rk::PatternSplit => (Icon::Split, 1),
        Rk::NewStrip | Rk::EachStrip | Rk::PatternEmpty | Rk::NewLayer => (Icon::Plus, 1),
        _ => return None,
    })
}

fn mix(t: Mx) -> Option<(Icon, u8)> {
    use super::mixer::{Ask, Tool, groups::Gp};
    use super::mixer_slots::Act;
    Some(match t {
        Mx::Auto(_) => (Icon::Wand, 0),
        Mx::Act(a) => (
            match a {
                Act::On => Icon::Power,
                Act::Replace => Icon::Sound,
                Act::Out => Icon::Delete,
                Act::Copy | Act::Double => Icon::Clone,
                Act::Paste => Icon::Paste,
                Act::Up => Icon::Up,
                Act::Down => Icon::Down,
                Act::Move => Icon::Route,
            },
            1,
        ),
        Mx::Add => (Icon::Plus, 0),
        Mx::Routes => (Icon::Route, 0),
        Mx::Link => (Icon::Link, 0),
        Mx::Compare => (Icon::Ghost, 0),
        Mx::Shut => (Icon::Left, 0),
        Mx::Map => (Icon::Eye, 0),
        Mx::Hold => (Icon::Fade, 3),
        Mx::Group(Gp::Make | Gp::Part) => (Icon::Stems, 0),
        Mx::Ask(Ask::Duck) => (Icon::Duck, 1),
        Mx::Ask(Ask::Mixes) => (Icon::Save, 1),
        Mx::Ask(_) => (Icon::Route, 1),
        Mx::Do(Tool::Clone | Tool::Copy) => (Icon::Clone, 1),
        Mx::Do(Tool::Remove) => (Icon::Delete, 1),
        Mx::Do(Tool::Left) => (Icon::Left, 1),
        Mx::Do(Tool::Right) => (Icon::Right, 1),
        Mx::Do(Tool::Paste) => (Icon::Paste, 1),
        Mx::Do(Tool::Bounce) => (Icon::Sound, 1),
        _ => return None,
    })
}

fn fx(t: Fx) -> Option<(Icon, u8)> {
    Some(match t {
        Fx::Close | Fx::Shut => (Icon::Left, 0),
        Fx::Pick => (Icon::More, 0),
        Fx::On => (Icon::Power, 0),
        Fx::Keep | Fx::KeepChain => (Icon::Save, 1),
        Fx::Presets | Fx::Chains => (Icon::Browse, 1),
        Fx::Keys => (Icon::Duck, 1),
        Fx::Rooms => (Icon::Browse, 1),
        Fx::Knobs => (Icon::Tools, 1),
        Fx::Step(by) => (if by < 0 { Icon::Left } else { Icon::Right }, 1),
        Fx::Page => (Icon::Next, 1),
        Fx::Fm(t) => (super::fxui_fm::mark(t)?, 1),
        _ => return None,
    })
}

fn edit(t: Ed) -> Option<(Icon, u8)> {
    Some(match t {
        Ed::Channel | Ed::Clip => (Icon::Sound, 1),
        Ed::Done => (Icon::Check, 4),
        Ed::Play => (Icon::Play, 0),
        Ed::Loop => (Icon::Loop, 0),
        Ed::Rec => (Icon::Rec, 0),
        Ed::Spectrum => (Icon::Spectrum, 3),
        Ed::Snap => (Icon::Snap, 1),
        Ed::Zoom => (Icon::Search, 3),
        Ed::All => (Icon::Select, 1),
        Ed::History => (Icon::Undo, 3),
        Ed::Cut => (Icon::Split, 1),
        Ed::Copy => (Icon::Clone, 1),
        Ed::Paste | Ed::Over => (Icon::Paste, 1),
        Ed::PasteMix => (Icon::Stems, 1),
        Ed::Repeat => (Icon::Rotate, 1),
        Ed::Blank => (Icon::Plus, 1),
        Ed::Delete => (Icon::Delete, 1),
        Ed::Crop => (Icon::Fit, 1),
        Ed::Smooth => (Icon::Slide, 1),
        Ed::Mark => (Icon::Mark, 2),
        Ed::Again => (Icon::Rotate, 2),
        Ed::Pick(p) => (
            match p {
                Pick::Half => Icon::Shrink,
                Pick::Double => Icon::Length,
                Pick::Along(by) => {
                    if by < 0 {
                        Icon::Left
                    } else {
                        Icon::Right
                    }
                }
                Pick::Part(by) => {
                    if by < 0 {
                        Icon::Prev
                    } else {
                        Icon::Next
                    }
                }
                Pick::Step => Icon::Select,
                Pick::Rest => Icon::End,
                Pick::Before => Icon::Before,
            },
            4,
        ),
        Ed::Side => (Icon::Solo, 1),
        Ed::Curve => (Icon::Slide, 5),
        Ed::Draw(_) => (Icon::Pencil, 6),
        Ed::Try(_) | Ed::Rest(_) => (Icon::Volume, 2),
        Ed::First => (Icon::Play, 1),
        Ed::Learn => (Icon::Mic, 1),
        Ed::Like => (Icon::Star, 5),
        Ed::Beats | Ed::Hits | Ed::Grid => (Icon::Steps, 2),
        Ed::Notes => (Icon::Note, 2),
        Ed::Unmark => (Icon::Close, 2),
        Ed::Each => (Icon::Stems, 3),
        Ed::Pads => (Icon::Rack, 4),
        Ed::Keys => (Icon::Piano, 4),
        Ed::Channels | Ed::NewChannel => (Icon::Rack, 4),
        Ed::SetLoop => (Icon::Loop, 5),
        Ed::ToSong | Ed::Clips => (Icon::Song, 4),
        Ed::ToFile | Ed::Keep => (Icon::Save, 4),
        Ed::Do(a) => work(a),
        Ed::Flags => (Icon::Mark, 2),
        Ed::Region => (Icon::Select, 2),
        Ed::Tune => (Icon::Piano, 1),
        Ed::InKey => (Icon::Key, 2),
        Ed::InTune => (Icon::Fit, 2),
        Ed::Vowels => (Icon::Mic, 3),
        Ed::Files => (Icon::Save, 4),
        Ed::Picked => (Icon::Sound, 1),
        Ed::Brush(on) => (if on { Icon::Brush } else { Icon::Select }, 1),
        Ed::Unpaint => (Icon::Close, 1),
        Ed::Overtones => (Icon::Stems, 1),
        Ed::Changing => (Icon::Rotate, 1),
        Ed::Pauses => (Icon::Mute, 2),
        Ed::Even => (Icon::Metre, 2),
        Ed::Pull => (Icon::Length, 1),
        _ => return None,
    })
}

/// The mark of the audio editor's work on a sound.
fn work(a: Act) -> (Icon, u8) {
    match a {
        Act::Silence => (Icon::Mute, 2),
        Act::Reverse => (Icon::Reverse, 2),
        Act::TrimEnds => (Icon::Fit, 3),
        Act::Gain => (Icon::Volume, 2),
        Act::Normalize => (Icon::Peak, 2),
        Act::Loudness => (Icon::Tempo, 2),
        Act::FadeIn => (Icon::Fade, 5),
        Act::FadeOut => (Icon::FadeOut, 5),
        Act::Centre => (Icon::Middle, 7),
        Act::Even => (Icon::Mixer, 7),
        Act::Swap => (Icon::Swap, 7),
        Act::Mono => (Icon::Link, 7),
        Act::Invert => (Icon::Bass, 7),
        Act::Width | Act::Stretch => (Icon::Length, 7),
        Act::Speed => (Icon::Tempo, 7),
        Act::FitTempo | Act::FitBeats => (Icon::Fit, 7),
        Act::FitKey => (Icon::Key, 7),
        Act::Denoise => (Icon::Wand, 1),
        Act::Declick | Act::Decrackle | Act::Depop | Act::Deess => (Icon::Eraser, 2),
        Act::Deroom => (Icon::Shrink, 2),
        Act::Redraw | Act::Blend => (Icon::Pencil, 4),
        Act::Close => (Icon::Shrink, 3),
        Act::Tighten => (Icon::Snap, 2),
        Act::Shuffle => (Icon::Rotate, 2),
        Act::Declip => (Icon::Peak, 2),
        Act::Dehum | Act::Gate => (Icon::Filter, 2),
        Act::Erase => (Icon::Eraser, 4),
        Act::Isolate => (Icon::Select, 4),
        Act::BoxGain => (Icon::Volume, 4),
        Act::Effect | Act::Drawn | Act::Tune => (Icon::Check, 2),
        Act::Match => (Icon::Link, 5),
        Act::Round => (Icon::Slide, 5),
        Act::Voice => (Icon::Mic, 3),
        Act::NoVoice => (Icon::Mute, 3),
    }
}

fn rec(t: Rc) -> Option<(Icon, u8)> {
    Some(match t {
        Rc::Open => (Icon::Mic, 1),
        Rc::Takes => (Icon::Stems, 1),
        Rc::Take => (Icon::Rec, 0),
        Rc::Inputs => (Icon::Mic, 0),
        Rc::Hear => (Icon::Volume, 0),
        Rc::Loop => (Icon::Loop, 0),
        Rc::PunchIn => (Icon::Right, 1),
        Rc::PunchOut => (Icon::Left, 1),
        Rc::Channels => (Icon::Route, 1),
        Rc::Throughs => (Icon::Mixer, 1),
        Rc::Measure => (Icon::Count, 2),
        Rc::Catch => (Icon::Undo, 2),
        Rc::Bounce => (Icon::Sound, 2),
        Rc::Way => (Icon::Route, 1),
        Rc::Lost => (Icon::Undo, 0),
        Rc::Wait => (Icon::Count, 1),
        _ => return None,
    })
}

fn zones(t: Zn) -> Option<(Icon, u8)> {
    Some(match t {
        Zn::Add => (Icon::Browse, 0),
        Zn::Spread => (Icon::Fit, 1),
        Zn::Remove => (Icon::Delete, 1),
        Zn::Loop => (Icon::Loop, 0),
        Zn::Find => (Icon::Search, 1),
        Zn::Reverse => (Icon::Reverse, 0),
        Zn::Fixed => (Icon::Lock, 0),
        Zn::Turns => (Icon::Stems, 1),
        // The rest stand in a place too narrow for a mark beside their words, or show the keys themselves.
        _ => return None,
    })
}

fn pads(t: Pd) -> Option<(Icon, u8)> {
    use super::pads::Menu;
    Some(match t {
        Pd::Mute => (Icon::Mute, 0),
        Pd::Solo => (Icon::Solo, 0),
        Pd::Reverse | Pd::Turned => (Icon::Reverse, 0),
        Pd::Held => (Icon::Length, 0),
        Pd::Scope => (Icon::Select, 1),
        Pd::Levels => (Icon::Steps, 1),
        Pd::Part(0) => (Icon::Fade, 0),
        Pd::Part(1) => (Icon::Spectrum, 0),
        Pd::Part(_) => (Icon::Slide, 0),
        Pd::Order => (Icon::Stems, 1),
        Pd::AddPicked => (Icon::Browse, 0),
        Pd::RemoveLayer => (Icon::Delete, 1),
        Pd::Chop => (Icon::Split, 2),
        Pd::CutHere => (Icon::Plus, 1),
        Pd::Join => (Icon::Link, 1),
        Pd::Fit => (Icon::Fit, 2),
        Pd::Zoom => (Icon::Search, 1),
        Pd::StepPage => (Icon::Next, 1),
        Pd::KeepKit => (Icon::Save, 0),
        Pd::EmptyKit => (Icon::Plus, 0),
        Pd::Menu(m) => (
            match m {
                Menu::Edit => Icon::More,
                Menu::Choke => Icon::Close,
                Menu::Strip => Icon::Route,
                Menu::Key => Icon::Key,
                Menu::Colour => Icon::Brush,
                Menu::Add | Menu::Change => Icon::Drum,
                Menu::Filter => Icon::Filter,
                Menu::Hits => Icon::Mic,
                Menu::Slice => Icon::Split,
                Menu::Tempo => Icon::Tempo,
                Menu::Notes => Icon::Piano,
                Menu::Fill => Icon::Pencil,
                Menu::Beat => Icon::Wand,
                Menu::Roll => Icon::Loop,
            },
            1,
        ),
        _ => return None,
    })
}

fn sound(t: Sp) -> Option<(Icon, u8)> {
    Some(match t {
        Sp::Hear => (Icon::Play, 0),
        Sp::Record => (Icon::Mic, 0),
        Sp::Step(by) => (if by < 0 { Icon::Left } else { Icon::Right }, 0),
        Sp::Reverse => (Icon::Reverse, 1),
        Sp::Normalize => (Icon::Steps, 1),
        Sp::FitTempo => (Icon::Fit, 1),
        Sp::FitKey => (Icon::Key, 1),
        Sp::Slicing => (Icon::Split, 1),
        Sp::ToPattern => (Icon::Pattern, 2),
        Sp::Tune => (Icon::Key, 1),
        Sp::ToNotes => (Icon::Note, 2),
        Sp::ToKeys => (Icon::Keys, 2),
        Sp::Table => (Icon::Sound, 2),
        Sp::Partials => (Icon::Spectrum, 2),
        Sp::Grains => (Icon::Steps, 2),
        Sp::Reset => (Icon::Rotate, 2),
        Sp::Stems => (Icon::Stems, 0),
        Sp::InKey => (Icon::Key, 1),
        Sp::ToAudio => (Icon::Sound, 2),
        Sp::More => (Icon::More, 2),
        Sp::TrimSilence => (Icon::Shrink, 1),
        Sp::Mono => (Icon::Middle, 1),
        Sp::SwapSides => (Icon::Swap, 1),
        Sp::Invert => (Icon::Rotate, 1),
        Sp::Level => (Icon::Minus, 1),
        _ => return None,
    })
}
