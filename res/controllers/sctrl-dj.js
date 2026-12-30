"use strict";

// Donner StarryCTRL / M-Vave SMC-Mixer — 2-deck DJ mapping
// Implements the layout drawn by Fiachik in the Mixxx forum thread:
// https://mixxx.discourse.group/t/m-wave-sinco-smc-mixer-radio-broadcast-mapping/30366
//
// The hardware speaks a Mackie-Control-style protocol (same MIDI codes as the
// official MVave-SMC-Mixer mapping by Sam Whited):
//   - 8 faders on pitch bend, status 0xE0..0xE7
//   - 8 encoders on CC 0x10..0x17 (relative: 0x01..0x07 = up, 0x41..0x47 = down)
//   - strip buttons as notes: R row 0x00..0x07, S row 0x08..0x0F,
//     M row 0x10..0x17, square row 0x18..0x1F
//   - bottom row: 0x5B-0x5F transport, 0x2E/0x2F chevrons, 0x60..0x63 arrows
//
// The bottom-left PLAY transport button (0x5E) is used as SHIFT.
// Keep the hardware on its default layer (the top-right SHIFT button switches
// internal layers and will change the MIDI messages the device sends).

// eslint-disable-next-line no-var
var StarryCTRL = {};

// ---------------------------------------------------------------------------
// Tweakables
// ---------------------------------------------------------------------------
StarryCTRL.jogNudge = 2;          // strength of pitch nudge per encoder tick
StarryCTRL.searchStep = 0.005;    // fraction of track per tick (shift + jog)
StarryCTRL.zoomStep = 0.3;        // waveform zoom per tick
StarryCTRL.knobStep = 0.025;      // parameter change per tick for level knobs
StarryCTRL.numFxUnits = 2;        // how many effect units shift+prev/next cycles
StarryCTRL.tempoRanges = [0.08, 0.16, 0.24, 0.5];
StarryCTRL.endWarningSecs = 30;   // seconds before track end to start flashing
StarryCTRL.endWarningFlashMs = 500; // flash interval in milliseconds
StarryCTRL.pollMs = 200;          // how often to sample playposition (5 Hz)

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------
StarryCTRL.shift = false;
StarryCTRL.focusedUnit = 1;
StarryCTRL.connections = [];
StarryCTRL.fxConnections = [];
// Track progress "snake": the M, S and R LEDs of strips 1-3 (deck 1) and
// 6-8 (deck 2) form a 9-segment progress bar that fills left to right and
// top to bottom as the track plays — M1 M2 M3, then S1 S2 S3, then R1 R2 R3.
// Segment k lights once playposition passes k/9; the 9th segment only ever
// appears as part of the end-of-track warning, which flashes all nine
// segments for the last endWarningSecs. The bar is empty while no track is
// loaded and after a track has ended. The bar owns these LEDs outright —
// loop is gone and sync/cue no longer have dedicated indicators here.
StarryCTRL.progressLeds = {
    "[Channel1]": [0x10, 0x11, 0x12, 0x08, 0x09, 0x0A, 0x00, 0x01, 0x02],
    "[Channel2]": [0x15, 0x16, 0x17, 0x0D, 0x0E, 0x0F, 0x05, 0x06, 0x07],
};
StarryCTRL.progressLit = {"[Channel1]": -1, "[Channel2]": -1}; // -1 = force redraw
StarryCTRL.endWarningTimer = {"[Channel1]": 0, "[Channel2]": 0};
StarryCTRL.endWarningFlashState = {"[Channel1]": false, "[Channel2]": false};
// playposition fires every audio buffer, so we poll it on this timer instead of
// connecting to it — a 6-segment bar and a 30s warning need nothing faster.
StarryCTRL.pollTimer = 0;

// EQ kill buttons live on strips 4 (deck 1) and 5 (deck 2): M = high,
// S = mid, R = low. The LED is lit while the band passes and goes dark when
// the band is killed, so the six normally stay on (also marking the middle
// of the unit, where the crossfader is) and a dark LED flags a killed band.
// [EQ effect group, kill control, LED note]
StarryCTRL.eqKillLeds = [
    ["[EqualizerRack1_[Channel1]_Effect1]", "button_parameter3", 0x13],
    ["[EqualizerRack1_[Channel1]_Effect1]", "button_parameter2", 0x0B],
    ["[EqualizerRack1_[Channel1]_Effect1]", "button_parameter1", 0x03],
    ["[EqualizerRack1_[Channel2]_Effect1]", "button_parameter3", 0x14],
    ["[EqualizerRack1_[Channel2]_Effect1]", "button_parameter2", 0x0C],
    ["[EqualizerRack1_[Channel2]_Effect1]", "button_parameter1", 0x04],
];

StarryCTRL.LED = {
    // The cue point is shown on the play LED (lit while playing or parked at
    // the cue point); there is no separate cue/sync/loop indicator anymore —
    // the R row those used to live on is now part of the progress bar.
    play: {"[Channel1]": 0x18, "[Channel2]": 0x1F},
    pfl: {"[Channel1]": 0x1B, "[Channel2]": 0x1C},
    fxOn: 0x5F,
    shift: 0x5E,
    mic: 0x5D,
    // Go-live indicators on otherwise-unmapped □ buttons (the go-live
    // button's own LED, right arrow 0x63, is not controllable — verified
    // dead with a raw note-on while Mixxx was closed):
    // strips 2/3 □ lit while recording, strips 6/7 □ lit while on air.
    recording: [0x19, 0x1A],
    onAir: [0x1D, 0x1E],
};

StarryCTRL.allLeds = [
    0x00, 0x01, 0x02, 0x05, 0x06, 0x07,
    0x18, 0x1F, 0x08, 0x0F, 0x10, 0x14, 0x11, 0x15,
    0x12, 0x16, 0x09, 0x0C, 0x0A, 0x0D, 0x0E, 0x03, 0x04, 0x1B, 0x1C,
    0x13, 0x0B, 0x17, 0x19, 0x1A, 0x1D, 0x1E,
    0x5B, 0x5C, 0x5D, 0x5E, 0x5F, 0x2E, 0x2F, 0x60, 0x61, 0x62,
];

StarryCTRL.sendLed = function(note, on) {
    midi.sendShortMsg(0x90, note, on ? 0x7F : 0x00);
};

// Relative encoder value -> signed tick count (supports acceleration)
StarryCTRL.ticks = function(value) {
    return value < 0x40 ? value : -(value - 0x40);
};

StarryCTRL.isPress = function(value) {
    return value > 0;
};

StarryCTRL.unitGroup = function() {
    return "[EffectRack1_EffectUnit" + StarryCTRL.focusedUnit + "]";
};

StarryCTRL.effectGroup = function() {
    return "[EffectRack1_EffectUnit" + StarryCTRL.focusedUnit + "_Effect1]";
};

// ---------------------------------------------------------------------------
// Track progress bar + end-of-track warning
// ---------------------------------------------------------------------------
StarryCTRL.startEndWarning = function(group) {
    if (StarryCTRL.endWarningTimer[group]) {
        return;
    }
    StarryCTRL.endWarningFlashState[group] = true;
    StarryCTRL.progressLeds[group].forEach(function(note) {
        StarryCTRL.sendLed(note, true);
    });
    StarryCTRL.endWarningTimer[group] = engine.beginTimer(
        StarryCTRL.endWarningFlashMs,
        function() {
            StarryCTRL.endWarningFlashState[group] =
                !StarryCTRL.endWarningFlashState[group];
            StarryCTRL.progressLeds[group].forEach(function(note) {
                StarryCTRL.sendLed(note, StarryCTRL.endWarningFlashState[group]);
            });
        }
    );
};

StarryCTRL.stopEndWarning = function(group) {
    if (!StarryCTRL.endWarningTimer[group]) {
        return; // not active — avoid spamming LED-off on every position update
    }
    engine.stopTimer(StarryCTRL.endWarningTimer[group]);
    StarryCTRL.endWarningTimer[group] = 0;
    StarryCTRL.endWarningFlashState[group] = false;
    // hand the LEDs back to the progress bar
    StarryCTRL.progressLit[group] = -1;
    StarryCTRL.updateProgress(group, engine.getValue(group, "playposition"));
};

// Redraw the 6-segment snake; cheap no-op unless the lit count changed.
StarryCTRL.updateProgress = function(group, pos) {
    if (StarryCTRL.endWarningTimer[group]) {
        return; // the warning flash owns these LEDs until it stops
    }
    // Empty bar when nothing is loaded (playposition idles at 0.5 then) and
    // when the track has run out (playposition rests at ~1.0 after the end).
    const duration = engine.getValue(group, "duration");
    const ended = duration > 0 && duration * (1 - pos) < 0.25;
    let lit = 0;
    if (engine.getValue(group, "track_loaded") > 0 && !ended) {
        lit = Math.min(8, Math.max(0, Math.floor(pos * 9)));
    }
    if (lit === StarryCTRL.progressLit[group]) {
        return;
    }
    StarryCTRL.progressLit[group] = lit;
    StarryCTRL.progressLeds[group].forEach(function(note, i) {
        StarryCTRL.sendLed(note, i < lit);
    });
};

StarryCTRL.checkEndWarning = function(group, pos) {
    const duration = engine.getValue(group, "duration");
    const playing = engine.getValue(group, "play") > 0;
    if (duration > 0 && pos > 0 && playing) {
        const remaining = duration * (1 - pos);
        if (remaining <= StarryCTRL.endWarningSecs) {
            StarryCTRL.startEndWarning(group);
            return;
        }
    }
    StarryCTRL.stopEndWarning(group);
};

// Sample both decks' playposition on a timer. Connecting to playposition
// directly would run this work every audio buffer (the dominant CPU cost in
// this mapping); polling at pollMs keeps it at a few hertz.
StarryCTRL.pollPositions = function() {
    ["[Channel1]", "[Channel2]"].forEach(function(group) {
        const pos = engine.getValue(group, "playposition");
        StarryCTRL.checkEndWarning(group, pos);
        StarryCTRL.updateProgress(group, pos);
    });
};

// □ / play LED: Mixxx's own play_indicator blinks while a deck sits at its
// cue point, so it is not used. Instead the LED is solid while playing and
// solid while parked at the cue (the same state that lights the cue LED).
StarryCTRL.updatePlayLed = function(group) {
    const lit = engine.getValue(group, "play") > 0 ||
        engine.getValue(group, "cue_indicator") > 0;
    StarryCTRL.sendLed(StarryCTRL.LED.play[group], lit);
};

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------
StarryCTRL.init = function() {
    ["[Channel1]", "[Channel2]"].forEach(function(group) {
        engine.softTakeover(group, "volume", true);
        engine.softTakeover(group, "rate", true);
    });
    engine.softTakeover("[Master]", "crossfader", true);

    StarryCTRL.allLeds.forEach(function(note) {
        StarryCTRL.sendLed(note, false);
    });

    ["[Channel1]", "[Channel2]"].forEach(function(group) {
        StarryCTRL.connections.push(
            engine.makeConnection(group, "cue_indicator", function() {
                StarryCTRL.updatePlayLed(group);
            }),
            engine.makeConnection(group, "pfl", function(value) {
                StarryCTRL.sendLed(StarryCTRL.LED.pfl[group], value > 0);
            }),
            // load/eject so the bar clears without waiting for a position update
            engine.makeConnection(group, "track_loaded", function() {
                StarryCTRL.updateProgress(group,
                    engine.getValue(group, "playposition"));
            }),
            // playposition stops updating once the deck stops, so pause and
            // track end are caught here to shut the warning off (the bar
            // freezes at the paused position via stopEndWarning's redraw).
            engine.makeConnection(group, "play", function(value) {
                StarryCTRL.updatePlayLed(group);
                if (value > 0) {
                    StarryCTRL.checkEndWarning(group,
                        engine.getValue(group, "playposition"));
                } else {
                    StarryCTRL.stopEndWarning(group);
                }
            })
        );
    });
    // EQ kill LEDs: lit while the band passes, dark while it is killed.
    StarryCTRL.eqKillLeds.forEach(function(band) {
        const note = band[2];
        StarryCTRL.connections.push(
            engine.makeConnection(band[0], band[1], function(value) {
                StarryCTRL.sendLed(note, value <= 0);
            })
        );
    });
    StarryCTRL.connections.push(
        engine.makeConnection("[Microphone]", "talkover", function(value) {
            StarryCTRL.sendLed(StarryCTRL.LED.mic, value > 0);
        }),
        engine.makeConnection("[Recording]", "status", StarryCTRL.updateRecordingLeds),
        engine.makeConnection("[Shoutcast]", "status", StarryCTRL.updateOnAirLeds)
    );
    StarryCTRL.connections.forEach(function(conn) { conn.trigger(); });

    StarryCTRL.connectFx();

    StarryCTRL.pollTimer = engine.beginTimer(StarryCTRL.pollMs,
        StarryCTRL.pollPositions);
};

StarryCTRL.shutdown = function() {
    if (StarryCTRL.pollTimer) {
        engine.stopTimer(StarryCTRL.pollTimer);
        StarryCTRL.pollTimer = 0;
    }
    ["[Channel1]", "[Channel2]"].forEach(function(group) {
        StarryCTRL.stopEndWarning(group);
    });
    StarryCTRL.connections.forEach(function(conn) { conn.disconnect(); });
    StarryCTRL.fxConnections.forEach(function(conn) { conn.disconnect(); });
    StarryCTRL.allLeds.forEach(function(note) {
        StarryCTRL.sendLed(note, false);
    });
};

// The FX-on LED follows the focused effect unit, so it is reconnected when
// the focused unit changes.
StarryCTRL.connectFx = function() {
    StarryCTRL.fxConnections.forEach(function(conn) { conn.disconnect(); });
    StarryCTRL.fxConnections = [];
    StarryCTRL.fxConnections.push(
        engine.makeConnection(StarryCTRL.effectGroup(), "enabled", function(value) {
            StarryCTRL.sendLed(StarryCTRL.LED.fxOn, value > 0);
        })
    );
    StarryCTRL.fxConnections.forEach(function(conn) { conn.trigger(); });
};

// ---------------------------------------------------------------------------
// Shift (bottom-left PLAY transport button)
// ---------------------------------------------------------------------------
StarryCTRL.shiftButton = function(channel, control, value, status, group) {
    StarryCTRL.shift = StarryCTRL.isPress(value);
    StarryCTRL.sendLed(StarryCTRL.LED.shift, StarryCTRL.shift);
};

// ---------------------------------------------------------------------------
// Faders (pitch bend; control = LSB, value = MSB)
// ---------------------------------------------------------------------------
StarryCTRL.faderValue = function(control, value) {
    return ((value << 7) | control) / 16383;
};

StarryCTRL.volumeFader = function(channel, control, value, status, group) {
    engine.setParameter(group, "volume", StarryCTRL.faderValue(control, value));
};

StarryCTRL.crossfaderFader = function(channel, control, value, status, group) {
    engine.setParameter("[Master]", "crossfader", StarryCTRL.faderValue(control, value));
};

// Fader up = faster. Swap the sign here if you prefer DJ-style (down = faster).
StarryCTRL.rateFader = function(channel, control, value, status, group) {
    engine.setParameter(group, "rate", StarryCTRL.faderValue(control, value));
};

// ---------------------------------------------------------------------------
// Encoders
// ---------------------------------------------------------------------------

// Jog turn / shift: jog search. While loop in/out is held, adjusts that point.
StarryCTRL.jogKnob = function(channel, control, value, status, group) {
    const ticks = StarryCTRL.ticks(value);
    if (StarryCTRL.shift) {
        let pos = engine.getParameter(group, "playposition") +
            ticks * StarryCTRL.searchStep;
        pos = Math.max(0, Math.min(1, pos));
        engine.setParameter(group, "playposition", pos);
    } else {
        engine.setValue(group, "jog", ticks * StarryCTRL.jogNudge);
    }
};

StarryCTRL.headGainKnob = function(channel, control, value, status, group) {
    const ticks = StarryCTRL.ticks(value);
    engine.setParameter("[Master]", "headGain",
        engine.getParameter("[Master]", "headGain") + ticks * StarryCTRL.knobStep);
};

StarryCTRL.headMixKnob = function(channel, control, value, status, group) {
    const ticks = StarryCTRL.ticks(value);
    engine.setParameter("[Master]", "headMix",
        engine.getParameter("[Master]", "headMix") + ticks * StarryCTRL.knobStep);
};

// Superknob / filter (QuickEffect)
StarryCTRL.filterKnob = function(channel, control, value, status, group) {
    const ticks = StarryCTRL.ticks(value);
    engine.setParameter(group, "super1",
        engine.getParameter(group, "super1") + ticks * StarryCTRL.knobStep);
};

// Library scroll / shift: waveform zoom (both decks)
StarryCTRL.browseKnob = function(channel, control, value, status, group) {
    const ticks = StarryCTRL.ticks(value);
    if (StarryCTRL.shift) {
        ["[Channel1]", "[Channel2]"].forEach(function(deck) {
            let zoom = engine.getValue(deck, "waveform_zoom") +
                ticks * StarryCTRL.zoomStep;
            zoom = Math.max(1, Math.min(10, zoom));
            engine.setValue(deck, "waveform_zoom", zoom);
        });
    } else {
        engine.setValue("[Library]", "MoveVertical", ticks);
    }
};

// FX level depth (unit dry/wet) / shift: metaknob (unit super knob)
StarryCTRL.fxLevelKnob = function(channel, control, value, status, group) {
    const ticks = StarryCTRL.ticks(value);
    const unit = StarryCTRL.unitGroup();
    const key = StarryCTRL.shift ? "super1" : "mix";
    engine.setParameter(unit, key,
        engine.getParameter(unit, key) + ticks * StarryCTRL.knobStep);
};

// ---------------------------------------------------------------------------
// Deck buttons
// ---------------------------------------------------------------------------

// CUE / shift: jump to track start and stop
StarryCTRL.cueButton = function(channel, control, value, status, group) {
    if (StarryCTRL.shift) {
        if (StarryCTRL.isPress(value)) {
            engine.setValue(group, "start_stop", 1);
        }
    } else {
        engine.setValue(group, "cue_default", StarryCTRL.isPress(value) ? 1 : 0);
    }
};

// Play / shift: reverse
StarryCTRL.playButton = function(channel, control, value, status, group) {
    if (!StarryCTRL.isPress(value)) {
        return;
    }
    if (StarryCTRL.shift) {
        engine.setValue(group, "reverse", !engine.getValue(group, "reverse"));
    } else {
        engine.setValue(group, "play", !engine.getValue(group, "play"));
    }
};

// Sync / shift: cycle tempo (rate) range
StarryCTRL.syncButton = function(channel, control, value, status, group) {
    if (!StarryCTRL.isPress(value)) {
        return;
    }
    if (StarryCTRL.shift) {
        const current = engine.getValue(group, "rateRange");
        const ranges = StarryCTRL.tempoRanges;
        let next = 0;
        for (let i = 0; i < ranges.length; i++) {
            if (Math.abs(ranges[i] - current) < 0.001) {
                next = (i + 1) % ranges.length;
                break;
            }
        }
        engine.setValue(group, "rateRange", ranges[next]);
    } else {
        engine.setValue(group, "sync_enabled",
            !engine.getValue(group, "sync_enabled"));
    }
};

// EQ kill buttons (strips 4/5 M/S/R = high/mid/low). The XML passes the deck's
// EQ effect group, so each press just toggles the matching kill control.
StarryCTRL.toggleKill = function(group, param, value) {
    if (StarryCTRL.isPress(value)) {
        engine.setValue(group, param, !engine.getValue(group, param));
    }
};

StarryCTRL.eqKillHigh = function(channel, control, value, status, group) {
    StarryCTRL.toggleKill(group, "button_parameter3", value);
};

StarryCTRL.eqKillMid = function(channel, control, value, status, group) {
    StarryCTRL.toggleKill(group, "button_parameter2", value);
};

StarryCTRL.eqKillLow = function(channel, control, value, status, group) {
    StarryCTRL.toggleKill(group, "button_parameter1", value);
};

// CUE1/CUE2: headphone cue (pfl)
StarryCTRL.pflButton = function(channel, control, value, status, group) {
    if (StarryCTRL.isPress(value)) {
        engine.setValue(group, "pfl", !engine.getValue(group, "pfl"));
    }
};

// ---------------------------------------------------------------------------
// Bottom row
// ---------------------------------------------------------------------------

// Record button: toggle first effect of the focused unit on/off
StarryCTRL.fxOnButton = function(channel, control, value, status, group) {
    if (!StarryCTRL.isPress(value)) {
        return;
    }
    const effect = StarryCTRL.effectGroup();
    engine.setValue(effect, "enabled", !engine.getValue(effect, "enabled"));
};

// Prev/next effect; shift: prev/next effect unit
StarryCTRL.effectSelect = function(value, direction) {
    if (!StarryCTRL.isPress(value)) {
        return;
    }
    if (StarryCTRL.shift) {
        let unit = StarryCTRL.focusedUnit + direction;
        if (unit < 1) {
            unit = StarryCTRL.numFxUnits;
        } else if (unit > StarryCTRL.numFxUnits) {
            unit = 1;
        }
        StarryCTRL.focusedUnit = unit;
        StarryCTRL.connectFx();
    } else {
        engine.setValue(StarryCTRL.effectGroup(), "effect_selector", direction);
    }
};

StarryCTRL.prevEffectButton = function(channel, control, value, status, group) {
    StarryCTRL.effectSelect(value, -1);
};

StarryCTRL.nextEffectButton = function(channel, control, value, status, group) {
    StarryCTRL.effectSelect(value, 1);
};

StarryCTRL.loadButton = function(channel, control, value, status, group) {
    if (StarryCTRL.isPress(value)) {
        engine.setValue(group, "LoadSelectedTrack", 1);
    }
};

// Pause transport button: toggle mic 1 (talkover)
StarryCTRL.micButton = function(channel, control, value, status, group) {
    if (StarryCTRL.isPress(value)) {
        engine.setValue(group, "talkover", !engine.getValue(group, "talkover"));
    }
};

// Right arrow, shift: go live — start/stop recording and broadcasting
// together. If the two states ever diverge (e.g. broadcast dropped but
// recording kept going), one press brings both back down. Shift-gated so
// an accidental unshifted press does nothing.
StarryCTRL.liveButton = function(channel, control, value, status, group) {
    if (!StarryCTRL.isPress(value) || !StarryCTRL.shift) {
        return;
    }
    const recording = engine.getValue("[Recording]", "status") > 0;
    const broadcasting = engine.getValue("[Shoutcast]", "enabled") > 0;
    const goLive = !(recording || broadcasting);
    if (recording !== goLive) {
        engine.setValue("[Recording]", "toggle_recording", 1);
        engine.setValue("[Recording]", "toggle_recording", 0);
    }
    engine.setValue("[Shoutcast]", "enabled", goLive ? 1 : 0);
};

// Recording LEDs (strips 2/3 □): lit while a recording is running.
// [Recording],status: 0 off, 1 ready, 2 on, 3 split continue.
StarryCTRL.updateRecordingLeds = function() {
    const on = engine.getValue("[Recording]", "status") > 0;
    StarryCTRL.LED.recording.forEach(function(note) {
        StarryCTRL.sendLed(note, on);
    });
};

// On-air LEDs (strips 6/7 □): a broadcast-connection watchdog. Lit only
// while actually on air; they go dark the moment the stream drops
// (failure or reconnecting).
// [Shoutcast],status: 0 unconnected, 1 connecting, 2 on air, 3 all failed,
// 4 partial (some connections up — still on air).
StarryCTRL.updateOnAirLeds = function() {
    const bcStatus = engine.getValue("[Shoutcast]", "status");
    const on = bcStatus === 2 || bcStatus === 4;
    StarryCTRL.LED.onAir.forEach(function(note) {
        StarryCTRL.sendLed(note, on);
    });
};

// Up arrow: move library focus back / shift: open-activate selected item
StarryCTRL.backButton = function(channel, control, value, status, group) {
    if (!StarryCTRL.isPress(value)) {
        return;
    }
    if (StarryCTRL.shift) {
        engine.setValue("[Library]", "GoToItem", 1);
    } else {
        engine.setValue("[Library]", "MoveFocusBackward", 1);
    }
};
