//! Engine controls, created under their standard names so skins and controller mappings
//! find them: `[Channel1],play`, `[Master],crossfader`, ...

use crate::beats::GridEdit;
use djsugar_control::{Behavior, ConfigKey, ControlHandle, ControlRegistry};

/// Decks in the mixer. An idle deck (nothing loaded or paused) costs a check a block.
pub const NUM_DECKS: usize = 8;
/// The decks with an effect unit and Pad FX of their own (units 1 to 4); the others reach the Beat FX only.
pub const FX_DECKS: usize = 4;
pub const NUM_HOTCUES: usize = 36;
/// The furthest a deck's key shifts either way, in semitones: an octave.
pub const MAX_KEY_SHIFT: f64 = 12.0;
/// A hot cue's colour until it is given one: 1 red, 2 green, 3 blue, 4 yellow, 5 celeste, 6 purple, 7 pink, 8 white,
/// then round again.
pub const HOTCUE_COLORS: [u32; 8] = [0xc50a08, 0x32be44, 0x0044ff, 0xf8d200, 0x42d4f4, 0xaf00cc, 0xfca6d7, 0xf2f2ff];

pub fn hotcue_default_color(h: usize) -> f64 {
    f64::from(HOTCUE_COLORS[h % HOTCUE_COLORS.len()])
}
/// Units 1 to 4 are the decks' effects, 5 the Beat FX (see
/// [`BEAT_FX_UNIT`]), 6 to 9 the decks' pad FX (see [`pad_fx_unit`]) and 10
/// the microphone's (see [`MIC_FX_UNIT`]).
pub const NUM_EFFECT_UNITS: usize = 10;
/// The Beat FX unit, `[EffectRack1_EffectUnit5]`, as on Pioneer mixers: one
/// effect in its first slot, sent to any of the decks.
pub const BEAT_FX_UNIT: usize = 4;
/// The unit a deck's Pad FX pads load their effect into.
/// Only decks below [`FX_DECKS`] have one.
pub const fn pad_fx_unit(deck: usize) -> usize {
    BEAT_FX_UNIT + 1 + deck
}
/// The microphone and auxiliary inputs' own unit, the last one (now `[EffectRack1_EffectUnit10]`),
/// so effects on the voice leave the decks' alone. The other units can't be routed to the inputs,
/// nor this one to the decks. The UI reads its number from `EffectList.mic-unit`.
pub const MIC_FX_UNIT: usize = NUM_EFFECT_UNITS - 1;
pub const EFFECTS_PER_UNIT: usize = 4;

pub fn deck_group(deck: usize) -> String {
    format!("[Channel{}]", deck + 1)
}

/// Where a deck starts on the crossfader: odd decks left, even decks right.
pub fn default_orientation(deck: usize) -> f64 {
    if deck.is_multiple_of(2) { 0.0 } else { 2.0 }
}

pub fn eq_group(deck: usize) -> String {
    format!("[EqualizerRack1_[Channel{}]_Effect1]", deck + 1)
}

/// The EQ's rack, `[EqualizerRack1_[ChannelN]]`.
pub fn eq_rack_group(deck: usize) -> String {
    format!("[EqualizerRack1_[Channel{}]]", deck + 1)
}

pub fn quick_effect_group(deck: usize) -> String {
    format!("[QuickEffectRack1_[Channel{}]]", deck + 1)
}

/// The Model 1-style sculpt filters (see [`crate::dsp::Sculpt`]).
pub fn sculpt_group(deck: usize) -> String {
    format!("[Sculpt_[Channel{}]]", deck + 1)
}

/// Where the sculpt's hpf, freq, gain and lpf knobs rest: flat.
pub(crate) const SCULPT_DEFAULTS: [f64; 4] = [0.0, 0.5, 0.5, 1.0];

pub fn effect_unit_group(unit: usize) -> String {
    format!("[EffectRack1_EffectUnit{}]", unit + 1)
}

pub fn effect_group(unit: usize, effect: usize) -> String {
    format!("[EffectRack1_EffectUnit{}_Effect{}]", unit + 1, effect + 1)
}

/// hotcue_N_type values. The Scratch crossfader curve's cut-in
/// out of the box: a side opens fully within the last 2% of
/// travel, under a millimetre on most controllers.
pub const XFADER_CUT_IN: f64 = 0.02;
pub(crate) const HOTCUE_CUE: f64 = 1.0;
pub(crate) const HOTCUE_LOOP: f64 = 4.0;

pub(crate) struct Hotcue {
    pub(crate) activate: ControlHandle,
    pub(crate) clear: ControlHandle,
    pub(crate) enabled: ControlHandle,
    /// hotcue_N_status: 0 empty, 1 set, 2 active (held).
    pub(crate) status: ControlHandle,
    pub(crate) position: ControlHandle,
    /// A saved loop's end, -1 for a plain cue (hotcue_N_endposition).
    pub(crate) end_position: ControlHandle,
    /// hotcue_N_type: 0 empty, [`HOTCUE_CUE`] or [`HOTCUE_LOOP`].
    pub(crate) kind: ControlHandle,
    /// hotcue_N_color: 0xRRGGBB.
    pub(crate) color: ControlHandle,
    pub(crate) goto_play: ControlHandle,
    pub(crate) goto_stop: ControlHandle,
    /// hotcue_N_set: stores the cue here, over the one there was, without going to it.
    pub(crate) set: ControlHandle,
    /// hotcue_N_goto: there, playing or not as before; hotcue_N_cueloop: a beat loop from the cue.
    pub(crate) goto: ControlHandle,
    pub(crate) cueloop: ControlHandle,
    /// hotcue_N_gotoandloop: there and playing its loop (a beat loop for a plain cue).
    pub(crate) goto_loop: ControlHandle,
    /// Presses of activate, goto_play, goto_stop, clear, set, goto, cueloop and gotoandloop,
    /// so a press shorter than a block still counts.
    pub(crate) edges: [Edge; 8],
}

/// One stem's controls, `[ChannelN_StemM]`.
pub(crate) struct StemControls {
    pub(crate) volume: ControlHandle,
    pub(crate) mute: ControlHandle,
    /// 0xRRGGBB, or -1 with no stem.
    pub(crate) color: ControlHandle,
    /// The stem is sent into the deck's stem effect (`stem_fx`), as
    /// `[QuickEffectRack1_[ChannelN_StemM]],enabled`.
    pub(crate) fx: ControlHandle,
}

pub fn stem_group(deck: usize, stem: usize) -> String {
    format!("[Channel{}_Stem{}]", deck + 1, stem + 1)
}

/// A stem's quick effect group.
pub fn stem_fx_group(deck: usize, stem: usize) -> String {
    format!("[QuickEffectRack1_[Channel{}_Stem{}]]", deck + 1, stem + 1)
}

pub(crate) struct DeckControls {
    /// Stems in the loaded track (0 without stems).
    pub(crate) stem_count: ControlHandle,
    pub(crate) stems: [StemControls; crate::stems::MAX_STEMS],
    /// The effect sent stems go into: 1 Echo, 2 Reverb (see
    /// [`crate::effects::STEM_FX`]).
    pub(crate) stem_fx: ControlHandle,
    pub(crate) play: ControlHandle,
    /// Gapless playback: the deck (1 to 4) that starts on the very sample
    /// this deck's track ends, or 0. Cleared once it has started.
    pub(crate) play_next: ControlHandle,
    pub(crate) pfl: ControlHandle,
    /// Crossfader assignment: 0 left, 1 thru (not faded), 2 right.
    /// Decks 1 and 3 start on the left, 2 and 4 on the right.
    pub(crate) orientation: ControlHandle,
    pub(crate) cue_default: ControlHandle,
    /// CUP: seeks to the cue point (or sets it when stopped), plays on release.
    pub(crate) cue_play: ControlHandle,
    pub(crate) cue_point: ControlHandle,
    /// What CUE does when stopped, as `cue_mode`: 3 (Numark) only
    /// sets and returns to the cue point; the others also play while CUE is
    /// held at the cue point.
    pub(crate) cue_mode: ControlHandle,
    pub(crate) sync_enabled: ControlHandle,
    pub(crate) rate: ControlHandle,
    pub(crate) rate_range: ControlHandle,
    /// Requested range, applied with its fader adjustment before sync so
    /// the tempo stays where it is. Zero means no pending request.
    pub(crate) rate_range_set: ControlHandle,
    /// `rate_dir`: which way the tempo fader changes the speed. `rate` is where the
    /// fader is (+1 at the top); the speed is `1 + rate * rateRange * rate_dir`. -1, the
    /// app's default, slows the deck down as the fader goes up, as on Pioneer players.
    pub(crate) rate_dir: ControlHandle,
    /// Pitch reset: while on, the tempo glides back to 0% and the control
    /// turns itself off when it gets there.
    pub(crate) rate_reset: ControlHandle,
    /// Puts the tempo at 0% at once (`rate_set_zero`).
    pub(crate) rate_set_zero: ControlHandle,
    pub(crate) playposition: ControlHandle,
    pub(crate) volume: ControlHandle,
    pub(crate) pregain: ControlHandle,
    /// The auto gain applied to the deck's track, as a factor (
    /// ReplayGain control of the same name).
    pub(crate) replaygain: ControlHandle,
    pub(crate) vu: ControlHandle,
    pub(crate) vu_lr: [ControlHandle; 2],
    pub(crate) track_loaded: ControlHandle,
    /// How many tracks the deck has taken up, so one asked for can be told from the one before it.
    pub(crate) loads: ControlHandle,
    pub(crate) bpm: ControlHandle,
    /// The track's own tempo where it plays, whatever the tempo fader says (`file_bpm`).
    pub(crate) file_bpm: ControlHandle,
    pub(crate) duration: ControlHandle,
    pub(crate) beat_active: ControlHandle,
    /// How far into the current beat the deck is, 0 to 1.
    pub(crate) beat_distance: ControlHandle,
    pub(crate) loop_enabled: ControlHandle,
    pub(crate) loop_start: ControlHandle,
    pub(crate) loop_end: ControlHandle,
    /// Lit from loop_in until loop_out closes the loop (or another loop
    /// starts): the loop is being marked out.
    pub(crate) loop_in_pending: ControlHandle,
    pub(crate) beatloop_size: ControlHandle,
    pub(crate) quantize: ControlHandle,
    /// What quantize snaps to, in beats: 1/16 to 4 (a bar), 1 by default.
    pub(crate) quantize_beats: ControlHandle,
    /// 0, or 1 while synced decks follow this deck, or 2 while it is
    /// pinned as their leader (set 2 to pin, 0 to unpin).
    pub(crate) sync_leader: ControlHandle,
    /// beatloop_N_enabled lights, by loop size in beats.
    pub(crate) beatloop_lights: Vec<(f64, ControlHandle)>,
    pub(crate) pushes: Vec<Push>,
    /// Held, these search through the track forward or back.
    pub(crate) search: [ControlHandle; 2],
    /// The loaded track's sample rate and its length in samples, both channels counted, as scripts measure loops.
    pub(crate) size: [ControlHandle; 2],
    /// `[Instrument1],keyboard_pads`: the KEYBOARD pads play the instrument
    /// rather than the deck.
    pub(crate) instrument_pads: ControlHandle,
    /// Each of [`MARKS`]: its place in seconds (-1 unset) and whether it is set.
    pub(crate) marks: [[ControlHandle; 2]; 4],
    /// sync_mode: 0 off, 1 following, 2 leading, 3 leading by choice; read and written as sync_enabled and
    /// sync_leader are.
    pub(crate) sync_mode: ControlHandle,
    /// Plays the track again from its start at its end.
    pub(crate) repeat: ControlHandle,
    /// On in the track's last 30 seconds while it plays.
    pub(crate) end_of_track: ControlHandle,
    /// Where the beat nearest the deck is, and the next one, in samples.
    pub(crate) beat_closest: ControlHandle,
    pub(crate) beat_next: ControlHandle,
    /// The beat at or before the play position, in samples as `beat_next`.
    pub(crate) beat_prev: ControlHandle,
    /// Where a new beat loop is set from: 0 its start here, 1 its end here.
    pub(crate) loop_anchor: ControlHandle,
    /// Shifts the grid so its nearest beat lands on the other deck's beat.
    pub(crate) beats_align: ControlHandle,
    pub(crate) eq: [ControlHandle; 3],
    pub(crate) eq_kill: [ControlHandle; 3],
    /// The EQ's `enabled` and its rack's `mix`: off or at 0 the EQ is flat.
    pub(crate) eq_on: ControlHandle,
    pub(crate) eq_mix: ControlHandle,
    pub(crate) filter: ControlHandle,
    /// The quick effect's `mix`: how far the filter knob reaches from its centre.
    pub(crate) quick_mix: ControlHandle,
    pub(crate) quick_enabled: ControlHandle,
    /// The Color FX the filter knob plays (`loaded_chain_preset`), and the
    /// pushes that step it.
    pub(crate) cfx_preset: ControlHandle,
    pub(crate) cfx_next: ControlHandle,
    pub(crate) cfx_prev: ControlHandle,
    /// Steps the Color FX by the value set (a selector knob's turn).
    pub(crate) cfx_step: ControlHandle,
    /// beatsync_tempo: matches the other deck's tempo once, leaving the beats where they are.
    pub(crate) beatsync_tempo: ControlHandle,
    pub(crate) cfx_edges: [Edge; 2],
    /// `[Sculpt_[ChannelN]]` hpf, freq, gain and lpf.
    pub(crate) sculpt: [ControlHandle; 4],
    pub(crate) hotcues: Vec<Hotcue>,
    /// hotcue_focus: the last hot cue pressed (1-based), -1 for none.
    pub(crate) hotcue_focus: ControlHandle,
    /// Speed while scratch2_enable is on, in multiples of normal speed.
    pub(crate) scratch2: ControlHandle,
    pub(crate) scratch2_enable: ControlHandle,
    /// Timecode vinyl or CD drives the deck (DVS).
    pub(crate) vinylcontrol_enabled: ControlHandle,
    /// 0 absolute (the needle's place is the track's), 1 relative (speed only).
    pub(crate) vinylcontrol_mode: ControlHandle,
    /// The input the turntable is plugged into, 1-based; 0 for none.
    pub(crate) vinylcontrol_input: ControlHandle,
    /// Which record or CD, by its place in `djsugar_timecode::FORMATS`.
    pub(crate) vinylcontrol_format: ControlHandle,
    /// Set by the engine: 0 off or no signal, 1 speed only, 2 place known.
    pub(crate) vinylcontrol_status: ControlHandle,
    /// Holding the scrolling waveform: while `scrub_enable` is on the deck glides
    /// to `scrub_position` (0..1 through the track), playing what it passes.
    pub(crate) scrub_enable: ControlHandle,
    pub(crate) scrub_position: ControlHandle,
    /// Dragging on the small overview: while `seek_hold` is on the deck is
    /// silent and stays where `playposition` puts it; letting go carries on
    /// from there, playing or paused.
    pub(crate) seek_hold: ControlHandle,
    /// Jog wheel movement since the engine last looked; the engine zeroes it.
    pub(crate) jog: ControlHandle,
    /// Jog rim ticks since the engine last looked, 720 to a turn: a pitch
    /// bend that follows how fast the rim turns. The engine zeroes it.
    pub(crate) jog_bend: ControlHandle,
    /// Fast seek speed while non-zero, in multiples of normal speed.
    pub(crate) rate_search: ControlHandle,
    /// rate_temp_up, rate_temp_down, rate_temp_up_small, rate_temp_down_small.
    pub(crate) rate_temp: [ControlHandle; 4],
    pub(crate) reverse: ControlHandle,
    pub(crate) reverseroll: ControlHandle,
    /// Slip mode: while on, a scratch, loop, held hot cue, reverse or pause
    /// keeps a silent playhead running, and the track carries on from it
    /// when the trick ends.
    pub(crate) slip_enabled: ControlHandle,
    /// A deck paused while playing slows to a stop as a record does, instead of stopping dead.
    pub(crate) vinyl_stop: ControlHandle,
    /// Vinyl brake, backspin and soft start (`crate::ramp`): the factor while one runs, 0 when it ends.
    pub(crate) brake: ControlHandle,
    pub(crate) spinback: ControlHandle,
    pub(crate) softstart: ControlHandle,
    /// The speed a backspin starts at, times normal (backwards below 0).
    pub(crate) spinback_rate: ControlHandle,
    /// A deck paused while playing plays on fading out, and fades in when played again (DJ Sugar's own).
    pub(crate) fade_stop: ControlHandle,
    /// Where the silent playhead is while slipping, in seconds; -1 when not
    /// slipping (DJ Sugar's own, for the ghost playhead on the waveforms).
    pub(crate) slip_position: ControlHandle,
    pub(crate) mute: ControlHandle,
    pub(crate) play_indicator: ControlHandle,
    pub(crate) cue_indicator: ControlHandle,
    pub(crate) peak: ControlHandle,
    pub(crate) beatjump_size: ControlHandle,
    /// Set to N to jump N beats; the engine zeroes it.
    pub(crate) beatjump: ControlHandle,
    /// Set to N to multiply the loop length by N; the engine zeroes it.
    pub(crate) loop_scale: ControlHandle,
    /// A running loop's length in beats, any size, for lanes sweeping it (0 leaves the loop alone); with
    /// `loop_follow` on, a rolling loop's start moves to each beat the song would be on.
    pub(crate) loop_length: ControlHandle,
    pub(crate) loop_follow: ControlHandle,
    /// Moves the loop by that many beats (loop_move), or by that many
    /// of its own lengths (as loop_move_loops).
    pub(crate) loop_move: [ControlHandle; 2],
    /// beatloop: set to a size in beats, it loops that many from here.
    pub(crate) beatloop: ControlHandle,
    /// Whether CUE is playing a stopped deck while held, and the speed played at.
    pub(crate) cue_preview: ControlHandle,
    pub(crate) rate_ratio: ControlHandle,
    /// Set to N to move the beat grid N seconds later (negative: earlier),
    /// as a drag of the waveform does; the engine zeroes it.
    pub(crate) grid_move: ControlHandle,
    /// A start timed to another deck: `start_with` (that deck's number, 1-based, the engine zeroes it) starts this
    /// deck at `start_at` seconds of its own track on the very sample the other deck reaches `start_with_at`
    /// seconds of its own, wherever that falls in a buffer and however late the ask came. Written last.
    pub(crate) start_with: ControlHandle,
    pub(crate) start_with_at: ControlHandle,
    pub(crate) start_at: ControlHandle,
    pub(crate) eject: ControlHandle,
    pub(crate) beatsync: ControlHandle,
    /// beatlooproll_N_activate by size, plus beatlooproll_activate as size 0
    /// (meaning beatloop_size). Each loops while held.
    pub(crate) rolls: Vec<(f64, ControlHandle, Edge)>,
    /// SLICER (DJ Sugar's own): while on, the 8 beats from where it was
    /// switched on loop, one beat on each pad.
    pub(crate) slicer_enabled: ControlHandle,
    /// `slicer_N_activate`: plays beat N of the section, in time, while held.
    pub(crate) slicer_pads: [(ControlHandle, Edge); 8],
    /// `slicer_N_status`: beat N of the section is playing (the pad's light).
    pub(crate) slicer_status: [ControlHandle; 8],
    /// `freeze_N_activate` (DJ Sugar's own): repeats the Nth eighth of the
    /// beat playing when the first pad went down, while held (slip).
    pub(crate) freeze_pads: [(ControlHandle, Edge); 8],
    pub(crate) keylock: ControlHandle,
    /// The loaded track's beat grid is locked (`bpmlock`): turning
    /// it on or off locks or unlocks the grid.
    pub(crate) bpmlock: ControlHandle,
    /// Clicks on each beat of the grid, louder on bar 1 (DJ Sugar's own), to
    /// check the grid by ear.
    pub(crate) metronome: ControlHandle,
    /// The deck's grid edit mode (DJ Sugar's own): while on, the scrolling
    /// waveform draws the grid louder and dragging it moves the grid. Turns
    /// off when a new track loads.
    pub(crate) beats_edit: ControlHandle,
    /// A live input played through the deck instead of a track (DJ Sugar's
    /// own): 0 none, else 1 + the input (see [`crate::inputs`]), so 1 the
    /// microphone, 2 the auxiliary input, 3 the instrument.
    pub(crate) live_input: ControlHandle,
    /// Plays the deck's own input (its timecode input, else an auxiliary) live, as `live_input` does.
    pub(crate) passthrough: ControlHandle,
    /// The live input's trim before the channel, in dB (-12 to +24), for
    /// gear that comes in quiet (DJ Sugar's own).
    pub(crate) live_trim: ControlHandle,
    /// The live input's balance, -1 left to 1 right (DJ Sugar's own).
    pub(crate) live_pan: ControlHandle,
    /// Key shift in semitones on top of the file's key (`pitch`;
    /// `pitch_adjust` is the same control here).
    pub(crate) pitch: ControlHandle,
    /// The key being played and the file's key, in the `key` control's numbering.
    pub(crate) key: ControlHandle,
    pub(crate) file_key: ControlHandle,
    pub(crate) sync_key: ControlHandle,
    pub(crate) sync_key_edge: Edge,
}

impl DeckControls {
    pub(crate) fn create(reg: &ControlRegistry, deck: usize) -> Self {
        let g = deck_group(deck);
        let g = g.as_str();
        let eqg = eq_group(deck);
        let qg = quick_effect_group(deck);
        alias(reg, g, "peak_indicator", g, "PeakIndicator");
        // Other names mappings use for the same controls.
        for (from, to) in
            [("cue_cdj", "cue_default"), ("wheel", "jog"), ("play_latched", "play"), ("slipEnabled", "slip_enabled")]
        {
            alias(reg, g, from, g, to);
        }
        alias(
            reg,
            &format!("[QuickEffectRack1_{g}_Effect1]"),
            "enabled",
            &format!("[QuickEffectRack1_{g}]"),
            "enabled",
        );
        // A deck's meter is one: its left and right are it.
        alias(reg, g, "peak_indicator_left", g, "PeakIndicator");
        alias(reg, g, "peak_indicator_right", g, "PeakIndicator");
        alias(reg, g, "vu_meter", g, "VuMeter");
        alias(reg, g, "vu_meter_left", g, "VuMeterL");
        alias(reg, g, "vu_meter_right", g, "VuMeterR");
        reg.indicator(g, "playposition_seconds", 3600.0);
        // A pad panel a controller's pad mode buttons ask the deck to show (0 hot cues, 1 pad FX
        // 1, 2 beat jump, 3 sampler, 4 stems, 5 beat loop, 6 pad FX 2, 7 keyboard, 8 key shift,
        // 9 loop roll, 10 slicer, 11 freeze); the skin shows it and sets this back to -1.
        reg.create(g, "pad_panel", -1.0, -1.0, 16.0, Behavior::Free);
        // Touching the jog's top scratches (on, as on vinyl) or only bends
        // like the rim (off, CDJ mode). Only controller mappings read it;
        // on by default (as vinyl_mode).
        reg.create(g, "vinyl_mode", 1.0, 0.0, 1.0, Behavior::Toggle);
        // Asks the skin to open pad tab 0-7 by its place (a controller's pad
        // mode buttons: 0-3 plain, 4-7 with Shift), whatever panel it shows;
        // the skin sets this back to -1.
        reg.create(g, "pad_tab", -1.0, -1.0, 7.0, Behavior::Free);
        // The pad panel in each of the eight pad tabs (numbers as for
        // `pad_panel`), in the DDJ-FLX4's pad mode order. The skin changes
        // them; a controller's pads follow them.
        for (tab, panel) in [0.0, 1.0, 2.0, 3.0, 7.0, 6.0, 5.0, 8.0].into_iter().enumerate() {
            reg.create(g, &format!("pad_slot_{}", tab + 1), panel, 0.0, 16.0, Behavior::Free);
        }
        // Which 8 sampler slots the deck's SAMPLER pads play: 0 slots 1-8,
        // 1 slots 9-16.
        reg.create(g, "sampler_page", 0.0, 0.0, 1.0, Behavior::Free);
        alias(reg, g, "pitch_adjust", g, "pitch");
        alias(reg, g, "visual_bpm", g, "bpm");
        // Timecode cueing mode (off, one cue, hot cues): stored for mappings.
        reg.create(g, "vinylcontrol_cueing", 0.0, 0.0, 2.0, Behavior::Free);
        // The EQ's old names, which most older mappings use, and the sync leader's.
        for (n, place) in ["Low", "Mid", "High"].into_iter().enumerate() {
            alias(reg, g, &format!("filter{place}"), &eqg, &format!("parameter{}", n + 1));
            alias(reg, g, &format!("filter{place}Kill"), &eqg, &format!("button_parameter{}", n + 1));
        }
        alias(reg, g, "sync_master", g, "sync_leader");
        // The old name for switching the deck's Quick Effect (its filter) on and off.
        alias(reg, g, "filter", &qg, "enabled");
        // The old name for reloop_toggle, which many mappings still use.
        alias(reg, g, "reloop_exit", g, "reloop_toggle");
        // The chain presets are the Color FX (see `crate::effects::COLOR_FX`):
        // 0 none, 1 Filter, then the others. One is chosen for all decks.
        let n_cfx = crate::effects::COLOR_FX.len() as f64;
        let cfx_preset = reg.create(&qg, "loaded_chain_preset", 1.0, 0.0, n_cfx, Behavior::Free);
        reg.indicator(&qg, "num_chain_presets", 64.0).set(n_cfx + 1.0);
        let cfx_next = reg.push(&qg, "next_chain_preset");
        let cfx_prev = reg.push(&qg, "prev_chain_preset");
        let cfx_step = reg.create(&qg, "chain_preset_selector", 0.0, -64.0, 64.0, Behavior::Free);
        for (from, to) in [
            ("next_chain", "next_chain_preset"),
            ("prev_chain", "prev_chain_preset"),
            ("chain_selector", "chain_preset_selector"),
        ] {
            alias(reg, &qg, from, &qg, to);
        }
        // The EQ slot says how many knobs and kills it has;
        // mappings that build their EQ knobs from these find none otherwise.
        reg.indicator(&eqg, "num_parameters", 3.0).set(3.0);
        reg.indicator(&eqg, "num_button_parameters", 3.0).set(3.0);
        // Stored only: knobs and modes the EQ and quick effect have no use for.
        let eqr = eq_rack_group(deck);
        reg.create(&eqr, "super1", 0.5, 0.0, 1.0, Behavior::Linear);
        reg.create(&eqg, "meta", 0.5, 0.0, 1.0, Behavior::Linear);
        reg.toggle(&qg, "mix_mode");
        let qeg = format!("[QuickEffectRack1_{g}_Effect1]");
        for k in 1..=5 {
            reg.create(&qeg, &format!("parameter{k}"), 0.5, 0.0, 1.0, Behavior::Linear);
        }
        // A stem's quick effect is the deck's stem effect (`stem_fx`), shared by its stems.
        for s in 0..crate::stems::MAX_STEMS {
            let sfg = stem_fx_group(deck, s);
            alias(reg, &sfg, "loaded_chain_preset", g, "stem_fx");
            alias(reg, &sfg, "volume", &stem_group(deck, s), "volume");
            let n = crate::effects::STEM_FX.len() as f64;
            reg.indicator(&sfg, "num_chain_presets", n + 1.0).set(n + 1.0);
            reg.create(&sfg, "super1", 0.5, 0.0, 1.0, Behavior::Linear);
        }
        let hotcues = (1..=NUM_HOTCUES)
            .map(|n| Hotcue {
                activate: reg.push(g, &format!("hotcue_{n}_activate")),
                clear: reg.push(g, &format!("hotcue_{n}_clear")),
                enabled: reg.indicator(g, &format!("hotcue_{n}_enabled"), 1.0),
                status: reg.indicator(g, &format!("hotcue_{n}_status"), 2.0),
                position: reg.indicator(g, &format!("hotcue_{n}_position"), 3600.0),
                end_position: reg.create(
                    g,
                    &format!("hotcue_{n}_endposition"),
                    -1.0,
                    -1.0,
                    3600.0,
                    Behavior::Indicator,
                ),
                kind: reg.indicator(g, &format!("hotcue_{n}_type"), 8.0),
                color: reg.create(
                    g,
                    &format!("hotcue_{n}_color"),
                    hotcue_default_color(n - 1),
                    0.0,
                    f64::from(0xFF_FF_FFu32),
                    Behavior::Free,
                ),
                goto_play: reg.push(g, &format!("hotcue_{n}_gotoandplay")),
                goto_stop: reg.push(g, &format!("hotcue_{n}_gotoandstop")),
                set: reg.push(g, &format!("hotcue_{n}_set")),
                goto: reg.push(g, &format!("hotcue_{n}_goto")),
                cueloop: {
                    // The press names of a cue played as a cue, or as a loop.
                    alias(reg, g, &format!("hotcue_{n}_activatecue"), g, &format!("hotcue_{n}_activate"));
                    alias(reg, g, &format!("hotcue_{n}_activateloop"), g, &format!("hotcue_{n}_cueloop"));
                    reg.push(g, &format!("hotcue_{n}_cueloop"))
                },
                goto_loop: reg.push(g, &format!("hotcue_{n}_gotoandloop")),
                edges: [Edge::default(); 8],
            })
            .collect();
        let mut rolls: Vec<_> = BEATLOOP_SIZES
            .iter()
            .chain(&ODD_SIZES)
            .map(|&size| {
                let key = format!("beatlooproll_{}_activate", size_name(size));
                (size, reg.push(g, &key), Edge::default())
            })
            .collect();
        rolls.push((0.0, reg.push(g, "beatlooproll_activate"), Edge::default()));
        // The STEMS pads' Stems FX layer, where a stem's pad echoes it out
        // instead of muting it; the screen and controllers share it.
        reg.toggle(g, "stem_fx_mode");
        Self {
            stem_count: reg.indicator(g, "stem_count", crate::stems::MAX_STEMS as f64),
            stems: std::array::from_fn(|s| {
                let sg = stem_group(deck, s);
                let color = reg.create(&sg, "color", -1.0, -1.0, 16_777_215.0, Behavior::Indicator);
                StemControls {
                    // Up to +6 dB, so the mixer's stem knobs centre on full volume.
                    volume: reg.create(&sg, "volume", 1.0, 0.0, 2.0, Behavior::CenteredOnDefault),
                    mute: reg.toggle(&sg, "mute"),
                    color,
                    fx: reg.toggle(&stem_fx_group(deck, s), "enabled"),
                }
            }),
            stem_fx: reg.create(g, "stem_fx", 1.0, 1.0, crate::effects::STEM_FX.len() as f64, Behavior::Free),
            play: reg.toggle(g, "play"),
            play_next: reg.create(g, "play_next", 0.0, 0.0, 4.0, Behavior::Free),
            pfl: reg.toggle(g, "pfl"),
            orientation: reg.create(g, "orientation", default_orientation(deck), 0.0, 2.0, Behavior::Free),
            cue_default: reg.push(g, "cue_default"),
            cue_play: reg.push(g, "cue_play"),
            cue_point: reg.indicator(g, "cue_point", 3600.0),
            cue_mode: reg.create(g, "cue_mode", 1.0, 0.0, 5.0, Behavior::Free),
            sync_enabled: reg.toggle(g, "sync_enabled"),
            rate: reg.create(g, "rate", 0.0, -1.0, 1.0, Behavior::Linear),
            rate_range: reg.create(g, "rateRange", 0.08, 0.01, 1.0, Behavior::Linear),
            rate_range_set: reg.create(g, "rate_range_set", 0.0, 0.0, 1.0, Behavior::Free),
            rate_dir: reg.create(g, "rate_dir", 1.0, -1.0, 1.0, Behavior::Free),
            rate_reset: reg.toggle(g, "rate_reset"),
            rate_set_zero: reg.push(g, "rate_set_zero"),
            playposition: reg.create(g, "playposition", 0.0, 0.0, 1.0, Behavior::Linear),
            volume: reg.create(g, "volume", 1.0, 0.0, 1.0, Behavior::Linear),
            pregain: reg.create(g, "pregain", 1.0, 0.0, 4.0, Behavior::CenteredOnDefault),
            replaygain: reg.indicator(g, "replaygain", 16.0),
            vu: reg.indicator(g, "VuMeter", 1.0),
            vu_lr: ["L", "R"].map(|s| reg.indicator(g, &format!("VuMeter{s}"), 1.0)),
            track_loaded: reg.indicator(g, "track_loaded", 1.0),
            loads: reg.indicator(g, "loads", 1e15),
            bpm: reg.indicator(g, "bpm", 300.0),
            file_bpm: reg.indicator(g, "file_bpm", 300.0),
            duration: reg.indicator(g, "duration", 3600.0),
            beat_active: reg.indicator(g, "beat_active", 1.0),
            beat_distance: reg.indicator(g, "beat_distance", 1.0),
            loop_enabled: reg.toggle(g, "loop_enabled"),
            // Mappings expect these in samples; the engine uses seconds.
            loop_start: reg.indicator(g, "loop_start_position", 3600.0),
            loop_end: reg.indicator(g, "loop_end_position", 3600.0),
            loop_in_pending: reg.indicator(g, "loop_in_pending", 1.0),
            beatloop_size: reg.create(g, "beatloop_size", 4.0, SHORTEST_LOOP_BEATS, 512.0, Behavior::Linear),
            quantize: {
                let q = reg.toggle(g, "quantize");
                q.set_bool(true);
                q
            },
            quantize_beats: reg.create(g, "quantize_beats", 1.0, 1.0 / 16.0, 4.0, Behavior::Free),
            sync_leader: reg.create(g, "sync_leader", 0.0, 0.0, 2.0, Behavior::Free),
            beatloop_lights: BEATLOOP_SIZES
                .iter()
                .chain(&ODD_SIZES)
                .map(|&size| (size, reg.indicator(g, &format!("beatloop_{}_enabled", size_name(size)), 1.0)))
                .collect(),
            pushes: deck_pushes(reg, g),
            search: [reg.push(g, "fwd"), reg.push(g, "back")],
            size: [reg.indicator(g, "track_samplerate", 384_000.0), reg.indicator(g, "track_samples", 1e12)],
            instrument_pads: reg.toggle("[Instrument1]", "keyboard_pads"),
            marks: MARKS.map(|m| {
                [
                    reg.create(g, &format!("{m}_position"), -1.0, -1.0, 86_400.0, Behavior::Indicator),
                    reg.indicator(g, &format!("{m}_enabled"), 1.0),
                ]
            }),
            sync_mode: reg.create(g, "sync_mode", 0.0, 0.0, 3.0, Behavior::Free),
            repeat: reg.toggle(g, "repeat"),
            end_of_track: reg.indicator(g, "end_of_track", 1.0),
            beat_closest: reg.indicator(g, "beat_closest", 1e12),
            beat_next: reg.indicator(g, "beat_next", 1e12),
            beat_prev: reg.indicator(g, "beat_prev", 1e12),
            loop_anchor: reg.create(g, "loop_anchor", 0.0, 0.0, 1.0, Behavior::Free),
            beats_align: reg.push(g, "beats_translate_match_alignment"),
            eq: [1, 2, 3]
                .map(|n| reg.create(&eqg, &format!("parameter{n}"), 1.0, 0.0, 4.0, Behavior::CenteredOnDefault)),
            eq_kill: [1, 2, 3].map(|n| reg.toggle(&eqg, &format!("button_parameter{n}"))),
            eq_on: {
                let e = reg.toggle(&eqg, "enabled");
                e.set_bool(true);
                e
            },
            eq_mix: reg.create(&eq_rack_group(deck), "mix", 1.0, 0.0, 1.0, Behavior::Linear),
            filter: reg.create(&qg, "super1", 0.5, 0.0, 1.0, Behavior::Linear),
            quick_mix: reg.create(&qg, "mix", 1.0, 0.0, 1.0, Behavior::Linear),
            sculpt: {
                let sg = sculpt_group(deck);
                let keys = ["hpf", "freq", "gain", "lpf"];
                std::array::from_fn(|i| reg.create(&sg, keys[i], SCULPT_DEFAULTS[i], 0.0, 1.0, Behavior::Linear))
            },
            quick_enabled: {
                let e = reg.toggle(&qg, "enabled");
                e.set_bool(true);
                e
            },
            cfx_preset,
            cfx_next,
            cfx_prev,
            cfx_step,
            beatsync_tempo: reg.push(g, "beatsync_tempo"),
            cfx_edges: [Edge::default(); 2],
            hotcues,
            hotcue_focus: reg.create(g, "hotcue_focus", -1.0, -1.0, NUM_HOTCUES as f64, Behavior::Free),
            scratch2: reg.create(g, "scratch2", 0.0, -100.0, 100.0, Behavior::Free),
            scratch2_enable: reg.toggle(g, "scratch2_enable"),
            vinylcontrol_enabled: reg.toggle(g, "vinylcontrol_enabled"),
            vinylcontrol_mode: reg.create(g, "vinylcontrol_mode", 0.0, 0.0, 1.0, Behavior::Free),
            vinylcontrol_input: reg.create(
                g,
                "vinylcontrol_input",
                0.0,
                0.0,
                crate::inputs::NUM_INPUTS as f64,
                Behavior::Free,
            ),
            vinylcontrol_format: reg.create(
                g,
                "vinylcontrol_format",
                0.0,
                0.0,
                (djsugar_timecode::FORMATS.len() - 1) as f64,
                Behavior::Free,
            ),
            vinylcontrol_status: reg.create(g, "vinylcontrol_status", 0.0, 0.0, 2.0, Behavior::Free),
            scrub_enable: reg.toggle(g, "scrub_enable"),
            scrub_position: reg.create(g, "scrub_position", 0.0, 0.0, 1.0, Behavior::Linear),
            seek_hold: reg.toggle(g, "seek_hold"),
            jog: reg.create(g, "jog", 0.0, -1000.0, 1000.0, Behavior::Free),
            jog_bend: reg.create(g, "jog_bend", 0.0, -1000.0, 1000.0, Behavior::Free),
            rate_search: reg.create(g, "rateSearch", 0.0, -300.0, 300.0, Behavior::Free),
            rate_temp: ["up", "down", "up_small", "down_small"].map(|k| reg.push(g, &format!("rate_temp_{k}"))),
            reverse: reg.toggle(g, "reverse"),
            reverseroll: reg.push(g, "reverseroll"),
            slip_enabled: reg.toggle(g, "slip_enabled"),
            vinyl_stop: reg.toggle(g, "vinyl_stop"),
            brake: reg.create(g, "brake", 0.0, 0.0, 1e6, Behavior::Free),
            spinback: reg.create(g, "spinback", 0.0, 0.0, 1e6, Behavior::Free),
            softstart: reg.create(g, "softstart", 0.0, 0.0, 1e6, Behavior::Free),
            spinback_rate: reg.create(g, "spinback_rate", crate::ramp::SPINBACK_RATE, -100.0, 100.0, Behavior::Free),
            fade_stop: reg.toggle(g, "fade_stop"),
            slip_position: reg.create(g, "slip_position", -1.0, -1.0, f64::MAX, Behavior::Indicator),
            mute: reg.toggle(g, "mute"),
            play_indicator: reg.indicator(g, "play_indicator", 1.0),
            cue_indicator: reg.indicator(g, "cue_indicator", 1.0),
            peak: reg.indicator(g, "PeakIndicator", 1.0),
            beatjump_size: reg.create(g, "beatjump_size", 4.0, 1.0 / 32.0, 512.0, Behavior::Linear),
            beatjump: reg.create(g, "beatjump", 0.0, -512.0, 512.0, Behavior::Free),
            loop_scale: reg.create(g, "loop_scale", 0.0, 0.0, 64.0, Behavior::Free),
            loop_length: reg.create(g, "loop_length", 0.0, 0.0, 64.0, Behavior::Free),
            loop_follow: reg.create(g, "loop_follow", 0.0, 0.0, 1.0, Behavior::Linear),
            loop_move: ["loop_move", "loop_move_loops"].map(|k| reg.create(g, k, 0.0, -512.0, 512.0, Behavior::Free)),
            beatloop: reg.create(g, "beatloop", 0.0, 0.0, 512.0, Behavior::Free),
            cue_preview: reg.indicator(g, "cue_preview", 1.0),
            rate_ratio: reg.indicator(g, "rate_ratio", 4.0),
            grid_move: reg.create(g, "beats_translate_by", 0.0, -60.0, 60.0, Behavior::Free),
            start_with: reg.create(g, "start_with", 0.0, 0.0, 16.0, Behavior::Free),
            start_with_at: reg.create(g, "start_with_at", 0.0, 0.0, 36000.0, Behavior::Free),
            start_at: reg.create(g, "start_at", 0.0, 0.0, 36000.0, Behavior::Free),
            eject: reg.push(g, "eject"),
            beatsync: reg.push(g, "beatsync"),
            rolls,
            slicer_enabled: reg.toggle(g, "slicer_enabled"),
            slicer_pads: std::array::from_fn(|n| (reg.push(g, &format!("slicer_{}_activate", n + 1)), Edge::default())),
            slicer_status: std::array::from_fn(|n| reg.indicator(g, &format!("slicer_{}_status", n + 1), 1.0)),
            freeze_pads: std::array::from_fn(|n| (reg.push(g, &format!("freeze_{}_activate", n + 1)), Edge::default())),
            keylock: reg.toggle(g, "keylock"),
            bpmlock: reg.toggle(g, "bpmlock"),
            metronome: reg.toggle(g, "metronome"),
            beats_edit: reg.toggle(g, "beats_edit"),
            live_input: reg.create(g, "live_input", 0.0, 0.0, crate::inputs::MIXER as f64, Behavior::Free),
            passthrough: reg.toggle(g, "passthrough"),
            live_trim: reg.create(g, "live_trim", 0.0, -12.0, 24.0, Behavior::Linear),
            live_pan: reg.create(g, "live_pan", 0.0, -1.0, 1.0, Behavior::Linear),
            pitch: reg.create(g, "pitch", 0.0, -MAX_KEY_SHIFT, MAX_KEY_SHIFT, Behavior::Linear),
            key: reg.indicator(g, "key", 24.0),
            file_key: reg.indicator(g, "file_key", 24.0),
            sync_key: reg.push(g, "sync_key"),
            sync_key_edge: Edge::default(),
        }
    }
}

/// Loop sizes with their own pads (`beatloop_N_activate`), from the
/// 1/16-beat loop rolls up.
pub const BEATLOOP_SIZES: [f64; 18] = [
    0.00390625, 0.0078125, 0.015625, 0.03125, 0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0,
    256.0, 512.0,
];
/// Triplet and dotted loop, roll and jump sizes beside the powers of two: 1/12 to 3 beats.
pub const ODD_SIZES: [f64; 10] =
    [1.0 / 12.0, 1.0 / 6.0, 0.1875, 1.0 / 3.0, 0.375, 2.0 / 3.0, 0.75, 4.0 / 3.0, 1.5, 3.0];
/// The shortest loop or roll size in beats, 1/256: a few milliseconds, a pitched buzz (held to 2 ms at most tempos).
pub const SHORTEST_LOOP_BEATS: f64 = BEATLOOP_SIZES[0];
/// The KEYBOARD pads, `keyboard_N_activate`: the hot cue played this many semitones
/// up or down. The top row climbs from the cue's key, the bottom row goes below it;
/// pads 9-16 (a second page) reach on to the key range's ends.
pub const KEYBOARD_SEMITONES: [f64; 16] =
    [0.0, 1.0, 2.0, 3.0, -4.0, -3.0, -2.0, -1.0, 4.0, 5.0, 6.0, 0.0, -6.0, -5.0, -4.0, 0.0];
/// Beat jump sizes with their own buttons (`beatjump_N_forward` / `_backward`).
pub const BEATJUMP_SIZES: [f64; 15] =
    [0.03125, 0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0];
/// The intro and outro marks: `intro_start`, `intro_end`, `outro_start`, `outro_end`.
pub const MARKS: [&str; 4] = ["intro_start", "intro_end", "outro_start", "outro_end"];

/// Formats a beat count the way control names do: `0.5`, `1`, `16`, and triplets as fractions, `1/3`, `4/3`.
pub fn size_name(size: f64) -> String {
    if size.fract() == 0.0 {
        format!("{}", size as i64)
    } else if (size * 256.0).fract() == 0.0 {
        format!("{size}")
    } else {
        let n = (size * 48.0).round() as i64;
        let g = (1..=48).rev().find(|g| n % g == 0 && 48 % g == 0).unwrap_or(1);
        format!("{}/{}", n / g, 48 / g)
    }
}

/// What a momentary button does when pressed.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Action {
    BeatLoop(f64),
    BeatLoopToggle,
    LoopHalve,
    LoopDouble,
    LoopIn,
    LoopOut,
    Reloop,
    /// A tap of the deck's tempo: taps in time set the track's BPM.
    BpmTap,
    BeatJump(f64),
    /// Jumps beatjump_size beats in the given direction (+1 or -1).
    BeatJumpSized(f64),
    /// Nudges the tempo by a fraction of normal speed (0.001 = 0.1%).
    RateStep(f64),
    /// Seeks to the start; `Some(play)` also starts or stops playback.
    Start(Option<bool>),
    End,
    /// Seeks to the cue point, then plays or stops (`None`: as it was).
    CueGoto(Option<bool>),
    Stop,
    /// Sets the cue point at the play position, or clears it.
    CueSet,
    CueClear,
    /// Scales the beat jump size.
    JumpSize(f64),
    /// Sends the deck to the crossfader's left (0), middle (1) or right (2).
    Orient(f64),
    ReloopAndStop,
    /// Changes the loaded track's beat grid at the play position.
    Grid(GridEdit),
    /// Shifts the key by this many semitones.
    KeyStep(f64),
    /// Sets the key shift to this many semitones and plays the last hot cue
    /// pressed (else the first one set, else the cue point) from its start.
    Keyboard(f64),
    KeyReset,
    /// Goes to the loop's start (false) or end (true).
    LoopGoto(bool),
    /// Moves the loop this many beats, as loop_move does.
    LoopMove(f64),
    /// An intro or outro mark (see [`MARKS`]): go to it, or set it there, or clear it.
    Mark(usize, MarkOp),
    /// Steps the focused hot cue's colour along the palette.
    CueColor(i8),
    /// Forgets the loop.
    LoopRemove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkOp {
    Go,
    Set,
    Clear,
}

pub(crate) struct Push {
    pub(crate) control: ControlHandle,
    pub(crate) edge: Edge,
    pub(crate) action: Action,
}

pub(crate) fn deck_pushes(reg: &ControlRegistry, g: &str) -> Vec<Push> {
    let mut v = vec![
        ("beatloop_activate".to_string(), Action::BeatLoopToggle),
        ("loop_halve".into(), Action::LoopHalve),
        ("loop_double".into(), Action::LoopDouble),
        ("loop_in".into(), Action::LoopIn),
        ("loop_out".into(), Action::LoopOut),
        ("reloop_toggle".into(), Action::Reloop),
        ("bpm_tap".into(), Action::BpmTap),
        ("rate_perm_up_small".into(), Action::RateStep(0.001)),
        ("rate_perm_down_small".into(), Action::RateStep(-0.001)),
        // The default coarse permanent rate step is 0.5%.
        ("rate_perm_up".into(), Action::RateStep(0.005)),
        ("rate_perm_down".into(), Action::RateStep(-0.005)),
        ("beatjump_forward".into(), Action::BeatJumpSized(1.0)),
        ("beatjump_backward".into(), Action::BeatJumpSized(-1.0)),
        ("start".into(), Action::Start(None)),
        ("start_play".into(), Action::Start(Some(true))),
        ("start_stop".into(), Action::Start(Some(false))),
        ("end".into(), Action::End),
        ("cue_gotoandplay".into(), Action::CueGoto(Some(true))),
        ("cue_gotoandstop".into(), Action::CueGoto(Some(false))),
        ("cue_goto".into(), Action::CueGoto(None)),
        ("play_stutter".into(), Action::CueGoto(Some(true))),
        ("stop".into(), Action::Stop),
        ("cue_set".into(), Action::CueSet),
        ("cue_clear".into(), Action::CueClear),
        ("beatjump_size_double".into(), Action::JumpSize(2.0)),
        ("beatjump_size_halve".into(), Action::JumpSize(0.5)),
        ("orientation_left".into(), Action::Orient(0.0)),
        ("orientation_center".into(), Action::Orient(1.0)),
        ("orientation_right".into(), Action::Orient(2.0)),
        ("reloop_andstop".into(), Action::ReloopAndStop),
        ("beats_translate_curpos".into(), Action::Grid(GridEdit::BeatHere)),
        ("beats_translate_earlier".into(), Action::Grid(GridEdit::Shift(-0.005))),
        ("beats_translate_later".into(), Action::Grid(GridEdit::Shift(0.005))),
        ("beats_adjust_faster".into(), Action::Grid(GridEdit::Tempo(0.01))),
        ("beats_adjust_slower".into(), Action::Grid(GridEdit::Tempo(-0.01))),
        ("beats_undo_adjustment".into(), Action::Grid(GridEdit::Undo)),
        // bar 1 on the beat here, and back to the grid
        // analysis found.
        ("beats_downbeat_here".into(), Action::Grid(GridEdit::BarHere)),
        ("beats_reset".into(), Action::Grid(GridEdit::Reset)),
        // tempo sections and halving or doubling.
        ("beats_section_add".into(), Action::Grid(GridEdit::AddSection)),
        ("beats_section_remove".into(), Action::Grid(GridEdit::RemoveSection)),
        ("beats_scale_half".into(), Action::Grid(GridEdit::Scale(0.5))),
        ("beats_scale_double".into(), Action::Grid(GridEdit::Scale(2.0))),
        ("pitch_up".into(), Action::KeyStep(1.0)),
        ("pitch_down".into(), Action::KeyStep(-1.0)),
        ("pitch_up_small".into(), Action::KeyStep(0.1)),
        ("pitch_down_small".into(), Action::KeyStep(-0.1)),
        ("reset_key".into(), Action::KeyReset),
        ("loop_in_goto".into(), Action::LoopGoto(false)),
        ("loop_remove".into(), Action::LoopRemove),
        ("loop_out_goto".into(), Action::LoopGoto(true)),
        ("hotcue_focus_color_next".into(), Action::CueColor(1)),
        ("hotcue_focus_color_prev".into(), Action::CueColor(-1)),
    ];
    for (i, m) in MARKS.iter().enumerate() {
        for (op, k) in [(MarkOp::Go, "activate"), (MarkOp::Set, "set"), (MarkOp::Clear, "clear")] {
            v.push((format!("{m}_{k}"), Action::Mark(i, op)));
        }
    }
    for size in BEATLOOP_SIZES.into_iter().chain(ODD_SIZES) {
        // _activate here already turns off a loop of the same size, as _toggle does.
        for suffix in ["activate", "toggle"] {
            v.push((format!("beatloop_{}_{suffix}", size_name(size)), Action::BeatLoop(size)));
        }
        // The old name of the same.
        v.push((format!("beatloop_{}", size_name(size)), Action::BeatLoop(size)));
    }
    for (n, semitones) in KEYBOARD_SEMITONES.iter().enumerate() {
        v.push((format!("keyboard_{}_activate", n + 1), Action::Keyboard(*semitones)));
    }
    for size in BEATJUMP_SIZES.into_iter().chain(ODD_SIZES) {
        v.push((format!("beatjump_{}_forward", size_name(size)), Action::BeatJump(size)));
        v.push((format!("beatjump_{}_backward", size_name(size)), Action::BeatJump(-size)));
        v.push((format!("loop_move_{}_forward", size_name(size)), Action::LoopMove(size)));
        v.push((format!("loop_move_{}_backward", size_name(size)), Action::LoopMove(-size)));
    }
    v.into_iter().map(|(key, action)| Push { control: reg.push(g, &key), edge: Edge::default(), action }).collect()
}

pub(crate) struct MasterControls {
    pub(crate) crossfader: ControlHandle,
    pub(crate) gain: ControlHandle,
    pub(crate) head_gain: ControlHandle,
    pub(crate) head_mix: ControlHandle,
    /// Booth output level, on channels 5/6 of the main device.
    pub(crate) booth_gain: ControlHandle,
    /// Headphones hear the cue on the left and the main mix on the right,
    /// both in mono.
    pub(crate) head_split: ControlHandle,
    /// The crossfader's curve: 0 smooth (constant power), 1 linear, 2 a
    /// sharp cut at the ends for scratching.
    pub(crate) xfader_shape: ControlHandle,
    /// DJ Sugar: on the Scratch curve, how far from its end a side opens
    /// fully, as a share of the crossfader's travel (0.02 is 2%).
    pub(crate) xfader_cut_in: ControlHandle,
    pub(crate) xfader_reverse: ControlHandle,
    /// `[Mixer Profile] channelFaderCurve`: the channel faders' curve, 0 linear up to 1 a sharp cut that opens fully
    /// in the first 5% of travel, for cuts and transforms on the upfader.
    pub(crate) fader_curve: ControlHandle,
    /// The mapping crossfader settings, as mappings set them: a curve's steepness and additive (0) or constant power (1).
    /// A change sets xFaderShape and xFaderCutIn to the nearest of ours.
    pub(crate) xfader_curve: ControlHandle,
    pub(crate) xfader_mode: ControlHandle,
    /// `[App],indicator_250ms` and `_500ms`: on and off in turn, for lights that blink together.
    pub(crate) blink: [ControlHandle; 2],
    /// `[Mixer] crossfader_enabled`: off, every deck plays as if set to
    /// thru and the crossfader does nothing, unless Automix is mixing.
    pub(crate) xfader_enabled: ControlHandle,
    /// `[AutoDJ] enabled`, which keeps the crossfader working for Automix.
    pub(crate) autodj_enabled: ControlHandle,
    pub(crate) balance: ControlHandle,
    pub(crate) vu: ControlHandle,
    pub(crate) vu_l: ControlHandle,
    pub(crate) vu_r: ControlHandle,
    /// PeakIndicator, PeakIndicatorL and PeakIndicatorR.
    pub(crate) peak: [ControlHandle; 3],
    /// Auto gain: levels every track to `auto_gain_target` LUFS.
    pub(crate) auto_gain: ControlHandle,
    pub(crate) auto_gain_target: ControlHandle,
    /// How many semitones, at most, a track loaded while another deck plays
    /// is shifted so its key mixes with that deck's: 0 leaves it alone.
    pub(crate) key_match_on_load: ControlHandle,
    /// What loading a track puts back to normal on its deck: `[Controls]` auto_reset_fx
    /// (effects off), auto_reset_eq (EQ, kills, filter and sculpt), auto_reset_gain (the
    /// gain knob) and auto_reset_tempo (the tempo fader back to 0%). All on to start.
    pub(crate) auto_reset: [ControlHandle; 4],
    /// `[Controls] pfl_on_load`: loading a track cues its deck in the
    /// headphones and takes the other decks out of the cue. On to start;
    /// automix loads leave the cue alone.
    pub(crate) pfl_on_load: ControlHandle,
    /// `[App],output_latency_ms`: one audio buffer's length, in ms.
    pub(crate) output_latency: ControlHandle,
    /// `[Master] test_tone`: beeps for checking the outputs, 1 in the
    /// master mix, 2 in the headphones, 0 off. The guided tour plays it.
    pub(crate) test_tone: ControlHandle,
    /// `[Master] air_ceiling`: the limiter's ceiling in dBTP while recording
    /// or on air (-1 or -2).
    pub(crate) air_ceiling: ControlHandle,
    /// `[Master] eq_*`: the listener's equalizer on the main output.
    pub(crate) eq: crate::master_eq::EqControls,
    /// `[Master] deck_tap`: what the deck and sampler outputs carry, 0
    /// Clean, 1 Pre-fader (to start), 2 Post-fader (see
    /// [`crate::engine::DeckTap`]).
    pub(crate) deck_tap: ControlHandle,
    /// `[Master] external_mixer`: a hardware mixer does the mixing. Each
    /// deck goes out Pre-fader at full level, with DJ Sugar's EQ, filter,
    /// faders, crossfader, cue, master effects and limiter left out.
    pub(crate) external_mixer: ControlHandle,
    /// `[Master] record_source`: what recording, going on air and the
    /// loudness meter take: 0 the main mix, 1 to 8 Auxiliary input 1 to 8
    /// as it comes in (a hardware mixer's record out).
    pub(crate) record_source: ControlHandle,
    /// `[Master] latency_measure`: set to an input (as in `[ChannelN],vinylcontrol_input`)
    /// to play a short noise burst out of the main output and time it coming back
    /// in; the engine sets it back to 0 when the burst starts.
    pub(crate) latency_measure: ControlHandle,
    /// `[Master] input_latency`: seconds the last measurement found from the
    /// main output back into the input, or -1 if the input never heard it.
    pub(crate) input_latency: ControlHandle,
}

/// Pads of Pad FX and the Beat FX selector, as controller mappings play them: `[PadFx_ChannelN],padK` held plays
/// pad K's effect on deck N, `[BeatFx]` picks the Beat FX by `effect` and `beats`. The app does what they say.
pub const PAD_FX_PADS: usize = 16;

pub(crate) fn create_controller_fx_controls(reg: &ControlRegistry) {
    for d in 1..=NUM_DECKS {
        for k in 1..=PAD_FX_PADS {
            reg.push(&format!("[PadFx_Channel{d}]"), &format!("pad{k}"));
        }
    }
    reg.create("[BeatFx]", "effect", 0.0, 0.0, 64.0, Behavior::Free);
    reg.create("[BeatFx]", "beats", 1.0, 1.0 / 16.0, 16.0, Behavior::Free);
    reg.push("[BeatFx]", "load");
}

pub(crate) fn create_global_controls(reg: &ControlRegistry) -> MasterControls {
    create_controller_fx_controls(reg);
    // What the screen shows, which mappings switch: the app follows the ones it has.
    for (g, k) in [
        ("[Master]", "maximize_library"),
        ("[Skin]", "show_maximized_library"),
        ("[Samplers]", "show_samplers"),
        ("[EffectRack1]", "show"),
        ("[Controls]", "ShowDurationRemaining"),
        ("[Controls]", "touch_shift"),
    ] {
        reg.toggle(g, k);
    }
    reg.create("[Mixer Profile]", "xFaderCalibration", 1.0, 0.5, 1.0, Behavior::Free);
    for d in 0..NUM_DECKS {
        let g = deck_group(d);
        reg.create(&g, "waveform_zoom", 3.0, 1.0, 10.0, Behavior::Free);
        reg.push(&g, "waveform_zoom_up");
        reg.push(&g, "waveform_zoom_down");
    }
    for g in ["[Master]", "[App]"] {
        reg.indicator(g, "num_decks", 4.0).set(NUM_DECKS as f64);
        reg.indicator(g, "num_samplers", 64.0);
    }
    for g in ["[Master]", "[Main]"] {
        for (new, old) in [
            ("peak_indicator", "PeakIndicator"),
            ("peak_indicator_left", "PeakIndicatorL"),
            ("peak_indicator_right", "PeakIndicatorR"),
            ("vu_meter", "VuMeter"),
            ("vu_meter_left", "VuMeterL"),
            ("vu_meter_right", "VuMeterR"),
        ] {
            alias(reg, g, new, "[Master]", old);
        }
    }
    // The main and headphone levels' old names.
    alias(reg, "[Master]", "volume", "[Main]", "gain");
    alias(reg, "[Master]", "headVolume", "[Master]", "headGain");
    // What the four knobs down each side of the mixer control: 0 EQ and
    // filter, 1 stem volumes, 2 sculpt. Controllers' EQ knobs follow it.
    reg.create("[Mixer]", "knob_mode", 0.0, 0.0, 2.0, Behavior::Free);
    // Off: a track can't be loaded onto a deck that is playing.
    reg.create("[Controls]", "AllowTrackLoadToPlayingDeck", 0.0, 0.0, 1.0, Behavior::Free);
    // No broadcasting here: always disconnected.
    reg.indicator("[Shoutcast]", "status", 2.0);
    // Library tab switches; the library is always one view, so nothing to do.
    for k in ["library", "overview"] {
        reg.push("[Tab]", k);
    }
    // The internal clock is the pad studio's tempo.
    alias(reg, "[InternalClock]", "bpm", crate::pad_seq::GROUP, "bpm");
    // One microphone: a second's controls are the first's, and the old ducking name.
    for (from, to) in [("talkover", "talkover"), ("vu_meter", "VuMeter")] {
        alias(reg, "[Microphone2]", from, "[Microphone]", to);
    }
    alias(reg, "[Master]", "talkoverDucking", "[Master]", "talkover_ducking");
    MasterControls {
        balance: reg.create("[Master]", "balance", 0.0, -1.0, 1.0, Behavior::Linear),
        vu: reg.indicator("[Master]", "VuMeter", 1.0),
        peak: ["", "L", "R"].map(|s| reg.indicator("[Master]", &format!("PeakIndicator{s}"), 1.0)),
        crossfader: reg.create("[Master]", "crossfader", 0.0, -1.0, 1.0, Behavior::Linear),
        gain: reg.create("[Master]", "gain", 1.0, 0.0, 1.0, Behavior::Linear),
        head_gain: reg.create("[Master]", "headGain", 0.25, 0.0, 1.0, Behavior::Linear),
        head_mix: {
            let m = reg.create("[Master]", "headMix", -1.0, -1.0, 1.0, Behavior::Linear);
            alias(reg, "[Master]", "head_mix", "[Master]", "headMix");
            m
        },
        booth_gain: reg.create("[Master]", "booth_gain", 1.0, 0.0, 1.0, Behavior::Linear),
        head_split: reg.toggle("[Master]", "headSplit"),
        xfader_shape: reg.create("[Mixer Profile]", "xFaderShape", 0.0, 0.0, 2.0, Behavior::Free),
        xfader_cut_in: reg.create("[Mixer Profile]", "xFaderCutIn", XFADER_CUT_IN, 0.001, 0.5, Behavior::Free),
        xfader_reverse: reg.toggle("[Mixer Profile]", "xFaderReverse"),
        fader_curve: reg.create("[Mixer Profile]", "channelFaderCurve", 0.0, 0.0, 1.0, Behavior::Linear),
        xfader_curve: reg.create("[Mixer Profile]", "xFaderCurve", 3.0, 0.5, 1000.0, Behavior::Free),
        xfader_mode: reg.create("[Mixer Profile]", "xFaderMode", 1.0, 0.0, 1.0, Behavior::Free),
        blink: ["indicator_250ms", "indicator_500ms"].map(|k| reg.indicator("[App]", k, 1.0)),
        xfader_enabled: reg.create("[Mixer]", "crossfader_enabled", 1.0, 0.0, 1.0, Behavior::Toggle),
        autodj_enabled: reg.toggle("[AutoDJ]", "enabled"),
        test_tone: reg.create("[Master]", "test_tone", 0.0, 0.0, 2.0, Behavior::Free),
        air_ceiling: reg.create(
            "[Master]",
            "air_ceiling",
            crate::engine::DEFAULT_AIR_CEILING_DB,
            -6.0,
            0.0,
            Behavior::Free,
        ),
        eq: crate::master_eq::EqControls::new(reg),
        deck_tap: reg.create("[Master]", "deck_tap", 1.0, 0.0, 2.0, Behavior::Free),
        external_mixer: reg.toggle("[Master]", "external_mixer"),
        record_source: reg.create(
            "[Master]",
            "record_source",
            0.0,
            0.0,
            crate::inputs::NUM_AUXILIARIES as f64,
            Behavior::Free,
        ),
        latency_measure: reg.create(
            "[Master]",
            "latency_measure",
            0.0,
            0.0,
            crate::inputs::NUM_INPUTS as f64,
            Behavior::Free,
        ),
        input_latency: reg.create("[Master]", "input_latency", 0.0, -1.0, 10.0, Behavior::Free),
        vu_l: reg.indicator("[Master]", "VuMeterL", 1.0),
        vu_r: reg.indicator("[Master]", "VuMeterR", 1.0),
        // The ReplayGain switch lives in the [ReplayGain] group too.
        auto_gain: reg.create("[ReplayGain]", "ReplayGainEnabled", 1.0, 0.0, 1.0, Behavior::Toggle),
        auto_gain_target: reg.create(
            "[ReplayGain]",
            "target_lufs",
            DEFAULT_AUTO_GAIN_TARGET,
            -30.0,
            0.0,
            Behavior::Free,
        ),
        key_match_on_load: reg.create("[Controls]", "key_match_on_load", 0.0, 0.0, 2.0, Behavior::Free),
        auto_reset: ["fx", "eq", "gain", "tempo"].map(|k| {
            let c = reg.toggle("[Controls]", &format!("auto_reset_{k}"));
            c.set_bool(true);
            c
        }),
        pfl_on_load: {
            let c = reg.toggle("[Controls]", "pfl_on_load");
            c.set_bool(true);
            c
        },
        output_latency: reg.indicator("[App]", "output_latency_ms", 1000.0),
    }
}

/// The loudness auto gain levels tracks to by default, in LUFS: where
/// streaming services level music, about 6 dB below a typical club master.
pub const DEFAULT_AUTO_GAIN_TARGET: f64 = -14.0;

/// Newer mappings name the meters differently (`VuMeter` is now `vu_meter`, ...); mappings
/// use both names.
pub(crate) fn alias(reg: &ControlRegistry, group: &str, key: &str, target_group: &str, target: &str) {
    reg.insert_alias(ConfigKey::new(group, key), ConfigKey::new(target_group, target));
}

/// Detects presses of a momentary control. Also catches a press and release that
/// both happened between two ticks, which a plain "was it down" check would miss.
#[derive(Default, Clone, Copy)]
pub(crate) struct Edge {
    down: bool,
    version: u32,
}

impl Edge {
    pub(crate) fn pressed(&mut self, c: &ControlHandle) -> bool {
        let (down, version) = (c.get_bool(), c.version());
        let changes = version.wrapping_sub(self.version);
        // A lane's writes press only on their rising edge, never as a quick tap.
        let tap = !down && changes >= 2 && !c.lane_written();
        let pressed = (down && !self.down) || tap;
        self.down = down;
        self.version = version;
        pressed
    }
}
