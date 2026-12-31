//! The mark each of Create's buttons is known by, wherever it stands: in the transport, a tool row, a list or a sheet.

use super::style::Icon;
use super::{
    Cr,
    browser::Br,
    edit::{Act, Ed},
    fxui::Fx,
    mixer::Mx,
    pads::Pd,
    pianoroll, playlist, playlist_auto,
    rack::Rk,
    record::Rc,
    shell::Sh,
    sound::Sp,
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
        Cr::Browse(Br::Beat) => (Icon::Steps, 2),
        Cr::Pads(t) => pads(t)?,
        Cr::Browse(Br::Hear) => (Icon::Play, 0),
        Cr::Browse(Br::Fits) => (Icon::Key, 0),
        Cr::Browse(Br::Kinds) => (Icon::Filter, 0),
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
        Cr::Shell(Sh::Tap) => (Icon::Tempo, 0),
        _ => return None,
    })
}

fn roll(t: pianoroll::Pr) -> Option<(Icon, u8)> {
    use pianoroll::{Menu, Mode, Pr};
    Some(match t {
        Pr::Menu(Menu::Mode) => (Icon::Pencil, 0),
        Pr::Menu(Menu::Notes) => (Icon::Select, 1),
        Pr::Menu(Menu::Channel) => (Icon::Rack, 0),
        Pr::Menu(Menu::Snap) => (Icon::Snap, 1),
        Pr::Menu(Menu::Key) => (Icon::Key, 1),
        Pr::Menu(Menu::Chord) => (Icon::Chord, 1),
        Pr::Menu(Menu::Tools) => (Icon::Tools, 2),
        Pr::Menu(Menu::View) => (Icon::Eye, 3),
        Pr::Menu(Menu::Phrases) => (Icon::Note, 2),
        Pr::Menu(Menu::Lane) => (Icon::Steps, 3),
        Pr::Quick(super::pianoroll_tools::Quick::Mute) => (Icon::Mute, 1),
        Pr::Quick(super::pianoroll_tools::Quick::Slide) => (Icon::Slide, 1),
        Pr::Mode(m) => {
            let mark = match m {
                Mode::Draw => Icon::Pencil,
                Mode::Paint => Icon::Brush,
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
        Pr::Fit => (Icon::Fit, 3),
        Pr::Copy => (Icon::Clone, 1),
        Pr::Cut => (Icon::Split, 1),
        Pr::Paste => (Icon::Paste, 1),
        Pr::Dup => (Icon::Clone, 1),
        Pr::Delete => (Icon::Delete, 1),
        Pr::All | Pr::Invert => (Icon::Select, 1),
        Pr::Line => (Icon::Fade, 3),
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
        _ => return None,
    })
}

fn pads(t: Pd) -> Option<(Icon, u8)> {
    Some(match t {
        Pd::Reverse => (Icon::Reverse, 1),
        Pd::Held => (Icon::Length, 1),
        Pd::Mute => (Icon::Mute, 1),
        Pd::Solo => (Icon::Solo, 1),
        Pd::Swap => (Icon::Rotate, 1),
        Pd::Copy => (Icon::Clone, 1),
        Pd::Clear | Pd::RemoveLayer => (Icon::Delete, 1),
        Pd::Order | Pd::Layer(_) => (Icon::Stems, 1),
        Pd::AddPicked => (Icon::Plus, 0),
        Pd::AddDrum => (Icon::Drum, 0),
        Pd::NextDrum => (Icon::Next, 0),
        Pd::Chop | Pd::ChopOpen | Pd::CutHere => (Icon::Split, 2),
        Pd::Hits => (Icon::Steps, 2),
        Pd::Equal => (Icon::Rack, 2),
        Pd::Join => (Icon::Link, 2),
        Pd::Fit => (Icon::Fit, 2),
        Pd::ToNotes => (Icon::Piano, 2),
        Pd::Rename => (Icon::Pencil, 1),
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
                Ct::Cut | Ct::Split | Ct::SplitHere => Icon::Split,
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
        Rk::Sheet(_) => (Icon::Tools, 0),
        Rk::Graph => (Icon::Steps, 0),
        Rk::Tracker => (Icon::Song, 0),
        Rk::Filter => (Icon::Filter, 1),
        Rk::Invert => (Icon::Ghost, 1),
        Rk::Mono => (Icon::Note, 1),
        Rk::Random => (Icon::Dice, 1),
        Rk::Cut => (Icon::Split, 1),
        Rk::Copy | Rk::Clone => (Icon::Clone, 1),
        Rk::Paste => (Icon::Paste, 1),
        Rk::ToNotes => (Icon::Piano, 2),
        Rk::ToSteps => (Icon::Rack, 2),
        Rk::Replace => (Icon::Sound, 1),
        Rk::PatternRemove | Rk::Unused | Rk::Wipe => (Icon::Delete, 1),
        Rk::PatternSplit => (Icon::Split, 1),
        Rk::NewStrip | Rk::PatternEmpty => (Icon::Plus, 1),
        _ => return None,
    })
}

fn mix(t: Mx) -> Option<(Icon, u8)> {
    use super::mixer::Tool;
    Some(match t {
        Mx::Add => (Icon::Plus, 0),
        Mx::Routes => (Icon::Route, 0),
        Mx::Link => (Icon::Link, 0),
        Mx::Compare => (Icon::Ghost, 0),
        Mx::Shut => (Icon::Left, 0),
        Mx::Ask(_) => (Icon::Route, 1),
        Mx::Do(Tool::Clone | Tool::Copy) => (Icon::Clone, 1),
        Mx::Do(Tool::Remove) => (Icon::Delete, 1),
        Mx::Do(Tool::Left) => (Icon::Left, 1),
        Mx::Do(Tool::Right) => (Icon::Right, 1),
        Mx::Do(Tool::Paste) => (Icon::Paste, 1),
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
        Fx::Keys => (Icon::Route, 1),
        Fx::Knobs => (Icon::Tools, 1),
        Fx::Step(by) => (if by < 0 { Icon::Left } else { Icon::Right }, 1),
        Fx::Page => (Icon::Next, 1),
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
        Ed::Paste | Ed::PasteMix => (Icon::Paste, 1),
        Ed::Delete => (Icon::Delete, 1),
        Ed::Crop => (Icon::Fit, 1),
        Ed::Mark => (Icon::Mark, 1),
        Ed::Try(_) => (Icon::Volume, 2),
        Ed::Learn => (Icon::Mic, 2),
        Ed::Beats | Ed::Hits => (Icon::Steps, 2),
        Ed::NewChannel => (Icon::Rack, 2),
        Ed::ToSong => (Icon::Song, 2),
        Ed::ToFile | Ed::Keep => (Icon::Save, 2),
        Ed::Do(a) => (
            match a {
                Act::Gain | Act::Normalize | Act::Loudness => Icon::Volume,
                Act::FadeIn | Act::FadeOut | Act::Width => Icon::Fade,
                Act::Reverse | Act::Swap | Act::Invert => Icon::Reverse,
                Act::Mono | Act::Centre => Icon::Link,
                Act::Silence => Icon::Mute,
                Act::Stretch | Act::Speed => Icon::Length,
                Act::FitTempo => Icon::Tempo,
                Act::FitKey => Icon::Key,
                Act::Denoise | Act::Declick | Act::Declip | Act::Dehum => Icon::Wand,
                Act::Gate => Icon::Filter,
                Act::TrimEnds => Icon::Fit,
                Act::Erase => Icon::Eraser,
                Act::Isolate => Icon::Select,
                Act::BoxGain => Icon::Volume,
                Act::Effect | Act::Drawn | Act::Match => Icon::Check,
                Act::Round => Icon::Loop,
                Act::Voice => Icon::Mic,
                Act::NoVoice => Icon::Stems,
            },
            2,
        ),
        Ed::Draw(_) => (Icon::Pencil, 1),
        Ed::Curve => (Icon::Slide, 1),
        Ed::Notes => (Icon::Note, 2),
        Ed::Grid => (Icon::Metre, 2),
        Ed::Unmark => (Icon::Close, 1),
        Ed::Each => (Icon::Views, 1),
        Ed::Again => (Icon::Rotate, 1),
        Ed::SetLoop => (Icon::Loop, 1),
        Ed::Like => (Icon::Eye, 2),
        Ed::Keys => (Icon::Keys, 2),
        Ed::Channels => (Icon::Rack, 2),
        Ed::Picked => (Icon::Sound, 1),
        _ => return None,
    })
}

fn rec(t: Rc) -> Option<(Icon, u8)> {
    Some(match t {
        Rc::Open => (Icon::Mic, 1),
        Rc::Take => (Icon::Rec, 0),
        Rc::Inputs => (Icon::Mic, 0),
        Rc::Hear => (Icon::Volume, 0),
        Rc::Loop => (Icon::Loop, 0),
        Rc::PunchIn => (Icon::Right, 1),
        Rc::PunchOut => (Icon::Left, 1),
        Rc::Channels => (Icon::Route, 1),
        Rc::Measure => (Icon::Count, 2),
        Rc::Catch => (Icon::Undo, 2),
        Rc::Bounce => (Icon::Sound, 2),
        Rc::Takes => (Icon::Stems, 2),
        Rc::KeepPlayed => (Icon::Check, 2),
        Rc::LanePage => (Icon::Next, 2),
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
        Sp::Reset => (Icon::Rotate, 2),
        Sp::Stems => (Icon::Stems, 0),
        _ => return None,
    })
}
