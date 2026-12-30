// Pioneer DDJ-T1 controller mapping for Mixxx
//
// MIDI numbers come from the official Pioneer operating instructions
// (DDJ-T1, DRB1539-A, "List of MIDI Messages", pp. 27-29), verified against
// MIDI captured from real hardware with `mixxx --controllerDebug`.
//
// One correction to the manual, found in that capture: the manual documents
// the jog dial as CC 1 (MSB) / CC 33 (LSB), but the touch platter actually
// streams CC 2 / CC 34. Mappings that follow the manual alone end up with a
// dead jog wheel. Both pairs are bound here.
//
// MIDI channels: Deck A/B/C/D = 0/1/2/3, FX unit 1 = 4, FX unit 2 = 5,
// browser + mixer = 6.
//
// SHIFT and the DECK A/B/C/D buttons emit no MIDI of their own: the hardware
// sends a different note/CC number while SHIFT is held, so every shifted
// control is just another binding in the XML.

var DDJT1 = {};

// ------------------------------------------------------------------ tuning

// Jog: the platter reports a 14-bit relative delta, 2430 pulses per rotation.
DDJT1.JOG_TICKS_PER_REV = 2430;
DDJT1.JOG_RPM = 33 + 1 / 3;
DDJT1.JOG_ALPHA = 1.0 / 8;
DDJT1.JOG_BETA = DDJT1.JOG_ALPHA / 32;

// Turning the wheel without touching the metal top bends the pitch instead.
// The platter is high resolution (2430 ticks/rev) and sends +/-1 per message,
// so this is the bend applied per tick. Raise it if nudging feels weak.
DDJT1.JOG_BEND_SENSITIVITY = 0.2;
// SHIFT + jog: how far one tick seeks, as a fraction of the whole track.
DDJT1.JOG_SEEK_SENSITIVITY = 0.00008;

// Tempo fader travel, cycled by the TEMPO RANGE button. Matches the hardware.
DDJT1.TEMPO_RANGES = [0.06, 0.10, 0.16, 1.00];
DDJT1.TEMPO_RANGE_DEFAULT = 1; // start on +/-10 %

// Flip if the tempo fader ends up backwards for your taste.
DDJT1.TEMPO_INVERTED = false;

// Bounds for the pads in MOVE mode.
DDJT1.BEATJUMP_MIN = 0.25;
DDJT1.BEATJUMP_MAX = 64;
DDJT1.LOOP_MIN = 0.03125;
DDJT1.LOOP_MAX = 64;

// ------------------------------------------------------- LED note numbers

// Deck LEDs live on the deck's own MIDI channel.
DDJT1.LED = {
    play: 0x0B,
    cue: 0x0C,
    loopIn: 0x10,
    loopOut: 0x11,
    loopActive: 0x12,
    keylock: 0x1A,
    move: 0x2B,
    hotcue: 0x2C,
    modeDelete: 0x2D,
    "function": 0x3A,
    filter: 0x45,
    pads: [0x2E, 0x2F, 0x30, 0x31], // pads 1-4
    padsShift: [0x5F, 0x60, 0x61, 0x62], // pads 5-8 (the shifted notes)
};

// Mixer LEDs are all on channel 6; add the deck index to each base note.
DDJT1.MIXER_LED = {
    fxAssign1: 0x4C,
    fxAssign2: 0x50,
    pfl: 0x54,
    sync: 0x58,
    master: 0x5C,
};

// FX unit LEDs, on channel 4 or 5.
DDJT1.FX_LED = {
    advanced: 0x41,
    chained: 0x42,
    effect: 0x43,
};

DDJT1.MIXER_CHANNEL = 6;

// --------------------------------------------------------------- deck state

DDJT1.jogMSB = [0, 0, 0, 0];
DDJT1.tempoMSB = [0, 0, 0, 0];
DDJT1.scratching = [false, false, false, false];
DDJT1.needleEnabled = [true, true, true, true]; // FUNCTION gates the strip
DDJT1.padMoveMode = [false, false, false, false]; // false = HOT CUE, true = MOVE
DDJT1.deleteHeld = [false, false, false, false];
DDJT1.tempoRange = [1, 1, 1, 1];
DDJT1.faderStartArmed = [false, false, false, false];
DDJT1.treeHeld = false;
DDJT1.leaderKey = "sync_leader"; // resolved in init for older Mixxx versions
DDJT1.connections = [];

// ------------------------------------------------------------------ helpers

DDJT1.deckIdx = function(status) {
    return status & 0x0F;
};

DDJT1.group = function(idx) {
    return "[Channel" + (idx + 1) + "]";
};

// Relative encoder: clockwise 1..30, counter-clockwise 127..98.
DDJT1.relative = function(value) {
    return value < 64 ? value : value - 128;
};

DDJT1.toggle = function(group, key, value) {
    if (value > 0) {
        engine.setValue(group, key, engine.getValue(group, key) ? 0 : 1);
    }
};

DDJT1.clamp = function(v, lo, hi) {
    return Math.max(lo, Math.min(hi, v));
};

DDJT1.led = function(channel, note, on) {
    midi.sendShortMsg(0x90 | channel, note, on ? 0x7F : 0x00);
};

// Turn a 14-bit MSB/LSB pair into a signed delta (the jog wraps at 16384).
DDJT1.signed14 = function(msb, lsb) {
    var raw = (msb << 7) | lsb;
    return raw > 8191 ? raw - 16384 : raw;
};

// ------------------------------------------------------------------- init

DDJT1.init = function() {
    var i;

    // "sync_master" became "sync_leader" in Mixxx 2.4.
    if (engine.getValue("[Channel1]", "sync_leader") === undefined) {
        DDJT1.leaderKey = "sync_master";
    }

    for (i = 0; i < 4; i++) {
        var group = DDJT1.group(i);

        // The physical fader will not match Mixxx's rate at startup, so make
        // the user sweep past the current value instead of jumping the pitch.
        engine.softTakeover(group, "rate", true);

        DDJT1.tempoRange[i] = DDJT1.TEMPO_RANGE_DEFAULT;
        engine.setValue(group, "rateRange",
            DDJT1.TEMPO_RANGES[DDJT1.TEMPO_RANGE_DEFAULT]);
    }

    DDJT1.connectLeds();
    DDJT1.refreshModeLeds();
};

DDJT1.shutdown = function() {
    var ch, n;
    for (ch = 0; ch <= 6; ch++) {
        for (n = 0; n < 128; n++) {
            midi.sendShortMsg(0x90 | ch, n, 0x00);
        }
    }
};

// -------------------------------------------------------------- LED wiring

DDJT1.connect = function(group, key, callback) {
    var c = engine.makeConnection(group, key, callback);
    if (c) {
        DDJT1.connections.push(c);
        c.trigger(); // paint the current state immediately
    }
    return c;
};

DDJT1.connectLeds = function() {
    for (var i = 0; i < 4; i++) {
        DDJT1.connectDeckLeds(i);
    }
};

DDJT1.connectDeckLeds = function(i) {
    var group = DDJT1.group(i);
    var mixer = DDJT1.MIXER_CHANNEL;

    DDJT1.connect(group, "play_indicator", function(v) {
        DDJT1.led(i, DDJT1.LED.play, v > 0);
    });
    DDJT1.connect(group, "cue_indicator", function(v) {
        DDJT1.led(i, DDJT1.LED.cue, v > 0);
    });
    DDJT1.connect(group, "keylock", function(v) {
        DDJT1.led(i, DDJT1.LED.keylock, v > 0);
    });
    DDJT1.connect(group, "loop_enabled", function(v) {
        DDJT1.led(i, DDJT1.LED.loopActive, v > 0);
    });

    // Loop point controls report -1 when the point is not set.
    DDJT1.connect(group, "loop_start_position", function(v) {
        DDJT1.led(i, DDJT1.LED.loopIn, v !== -1);
    });
    DDJT1.connect(group, "loop_end_position", function(v) {
        DDJT1.led(i, DDJT1.LED.loopOut, v !== -1);
    });

    // Hot cue pads light when the cue point exists.
    for (var n = 1; n <= 8; n++) {
        (function(padNumber) {
            DDJT1.connect(group, "hotcue_" + padNumber + "_status", function(v) {
                DDJT1.padLed(i, padNumber, v > 0);
            });
        })(n);
    }

    DDJT1.connect("[QuickEffectRack1_" + group + "]", "enabled", function(v) {
        DDJT1.led(i, DDJT1.LED.filter, v > 0);
    });

    // These buttons sit on the mixer, so their LEDs go out on channel 6.
    DDJT1.connect(group, "pfl", function(v) {
        DDJT1.led(mixer, DDJT1.MIXER_LED.pfl + i, v > 0);
    });
    DDJT1.connect(group, "sync_enabled", function(v) {
        DDJT1.led(mixer, DDJT1.MIXER_LED.sync + i, v > 0);
    });
    DDJT1.connect(group, DDJT1.leaderKey, function(v) {
        DDJT1.led(mixer, DDJT1.MIXER_LED.master + i, v > 0);
    });
    DDJT1.connect("[EffectRack1_EffectUnit1]", "group_" + group + "_enable",
        function(v) {
            DDJT1.led(mixer, DDJT1.MIXER_LED.fxAssign1 + i, v > 0);
        });
    DDJT1.connect("[EffectRack1_EffectUnit2]", "group_" + group + "_enable",
        function(v) {
            DDJT1.led(mixer, DDJT1.MIXER_LED.fxAssign2 + i, v > 0);
        });

    // Fader start watches the channel fader leaving / returning to zero.
    DDJT1.connect(group, "volume", function(v) {
        DDJT1.faderStartMoved(i, v);
    });
};

// Pads 1-4 use the plain notes, pads 5-8 the shifted ones.
DDJT1.padLed = function(i, padNumber, on) {
    var note = padNumber <= 4
        ? DDJT1.LED.pads[padNumber - 1]
        : DDJT1.LED.padsShift[padNumber - 5];
    DDJT1.led(i, note, on);
};

// Mode LEDs track script state rather than a Mixxx control.
DDJT1.refreshModeLeds = function() {
    for (var i = 0; i < 4; i++) {
        DDJT1.led(i, DDJT1.LED["function"], DDJT1.needleEnabled[i]);
        DDJT1.led(i, DDJT1.LED.move, DDJT1.padMoveMode[i]);
        DDJT1.led(i, DDJT1.LED.hotcue, !DDJT1.padMoveMode[i]);
        DDJT1.led(i, DDJT1.LED.modeDelete, DDJT1.deleteHeld[i]);
    }
};

// ---------------------------------------------------------------- transport

DDJT1.play = function(channel, control, value, status, group) {
    DDJT1.toggle(group, "play", value);
};

// SHIFT + PLAY: momentary reverse ("censor").
DDJT1.reverseRoll = function(channel, control, value, status, group) {
    engine.setValue(group, "reverseroll", value > 0 ? 1 : 0);
};

DDJT1.cue = function(channel, control, value, status, group) {
    engine.setValue(group, "cue_default", value > 0 ? 1 : 0);
};

// SHIFT + CUE: jump to the very start of the track.
DDJT1.gotoStart = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "start", 1);
    }
};

DDJT1.keylock = function(channel, control, value, status, group) {
    DDJT1.toggle(group, "keylock", value);
};

// ------------------------------------------------------------ tempo fader

// The fader is 14-bit: MSB arrives first, then LSB. Act on the LSB.
DDJT1.tempoMSBIn = function(channel, control, value, status) {
    DDJT1.tempoMSB[DDJT1.deckIdx(status)] = value;
};

DDJT1.tempoLSBIn = function(channel, control, value, status, group) {
    var i = DDJT1.deckIdx(status);
    var raw = (DDJT1.tempoMSB[i] << 7) | value; // 0 at "-", 16383 at "+"
    var rate = (raw / 8191.5) - 1.0; // -1.0 .. +1.0
    engine.setValue(group, "rate", DDJT1.TEMPO_INVERTED ? -rate : rate);
};

DDJT1.tempoRangeBtn = function(channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var i = DDJT1.deckIdx(status);
    DDJT1.tempoRange[i] = (DDJT1.tempoRange[i] + 1) % DDJT1.TEMPO_RANGES.length;
    engine.setValue(group, "rateRange", DDJT1.TEMPO_RANGES[DDJT1.tempoRange[i]]);
};

// SHIFT + TEMPO RANGE: pull the pitch back to 0 %.
DDJT1.tempoReset = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "rate", 0);
    }
};

// ------------------------------------------------------------------- jog

// Touching the metal top engages scratch; releasing hands back to the engine.
DDJT1.jogTouch = function(channel, control, value, status) {
    var i = DDJT1.deckIdx(status);
    if (value > 0) {
        engine.scratchEnable(i + 1, DDJT1.JOG_TICKS_PER_REV, DDJT1.JOG_RPM,
            DDJT1.JOG_ALPHA, DDJT1.JOG_BETA);
        DDJT1.scratching[i] = true;
    } else {
        engine.scratchDisable(i + 1);
        DDJT1.scratching[i] = false;
    }
};

DDJT1.jogMSBIn = function(channel, control, value, status) {
    DDJT1.jogMSB[DDJT1.deckIdx(status)] = value;
};

DDJT1.jogLSBIn = function(channel, control, value, status, group) {
    var i = DDJT1.deckIdx(status);
    var delta = DDJT1.signed14(DDJT1.jogMSB[i], value);
    if (delta === 0) {
        return;
    }
    if (DDJT1.scratching[i]) {
        engine.scratchTick(i + 1, delta);
    } else {
        // Wheel turned without touching the top: nudge the pitch instead.
        engine.setValue(group, "jog", delta * DDJT1.JOG_BEND_SENSITIVITY);
    }
};

// SHIFT + jog: fast-seek through the track.
DDJT1.jogSeekMSBIn = function(channel, control, value, status) {
    DDJT1.jogMSB[DDJT1.deckIdx(status)] = value;
};

DDJT1.jogSeekLSBIn = function(channel, control, value, status, group) {
    var i = DDJT1.deckIdx(status);
    var delta = DDJT1.signed14(DDJT1.jogMSB[i], value);
    if (delta === 0) {
        return;
    }
    var pos = engine.getValue(group, "playposition") +
        delta * DDJT1.JOG_SEEK_SENSITIVITY;
    engine.setValue(group, "playposition", DDJT1.clamp(pos, 0, 1));
};

// ---------------------------------------------------------- needle search

// FUNCTION arms the needle strip, so a stray brush cannot throw the track.
DDJT1.functionBtn = function(channel, control, value, status) {
    if (value === 0) {
        return;
    }
    var i = DDJT1.deckIdx(status);
    DDJT1.needleEnabled[i] = !DDJT1.needleEnabled[i];
    DDJT1.led(i, DDJT1.LED["function"], DDJT1.needleEnabled[i]);
};

DDJT1.needleSearch = function(channel, control, value, status, group) {
    var i = DDJT1.deckIdx(status);
    if (!DDJT1.needleEnabled[i] || value === 0) {
        return; // 0 means the finger left the strip
    }
    engine.setValue(group, "playposition", (value - 1) / 126);
};

// SHIFT + needle strip: live even when FUNCTION has disarmed it.
DDJT1.needleSearchShift = function(channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    engine.setValue(group, "playposition", (value - 1) / 126);
};

// ------------------------------------------------------------------ loops

DDJT1.loopIn = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "loop_in", 1);
    }
};

DDJT1.loopOut = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "loop_out", 1);
    }
};

// SHIFT + IN / OUT: jump to the stored loop points.
DDJT1.loopInAdjust = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "loop_in_goto", 1);
    }
};

DDJT1.loopOutAdjust = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "loop_out_goto", 1);
    }
};

DDJT1.loopActive = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "reloop_toggle", 1);
    }
};

// SHIFT + ACTIVE: leave the loop behind entirely.
DDJT1.loopClear = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "reloop_exit", 1);
    }
};

// AUTO LOOP press: arm a beatloop of the current size, or drop the active one.
DDJT1.autoLoopPress = function(channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    if (engine.getValue(group, "loop_enabled")) {
        engine.setValue(group, "reloop_toggle", 1);
    } else {
        engine.setValue(group, "beatloop_activate", 1);
    }
};

// AUTO LOOP turn: halve/double the beatloop length.
DDJT1.autoLoopTurn = function(channel, control, value, status, group) {
    var d = DDJT1.relative(value);
    if (d === 0) {
        return;
    }
    var size = engine.getValue(group, "beatloop_size");
    size = d > 0 ? size * 2 : size / 2;
    engine.setValue(group, "beatloop_size",
        DDJT1.clamp(size, DDJT1.LOOP_MIN, DDJT1.LOOP_MAX));
};

// SHIFT + AUTO LOOP turn ("MOVE GRID"): slide the beatgrid under the track.
DDJT1.moveGrid = function(channel, control, value, status, group) {
    var d = DDJT1.relative(value);
    if (d === 0) {
        return;
    }
    engine.setValue(group,
        d > 0 ? "beats_translate_later" : "beats_translate_earlier", 1);
};

// ------------------------------------------------------------------- pads

DDJT1.padModeBtn = function(channel, control, value, status) {
    if (value === 0) {
        return;
    }
    var i = DDJT1.deckIdx(status);
    DDJT1.padMoveMode[i] = !DDJT1.padMoveMode[i];
    DDJT1.led(i, DDJT1.LED.move, DDJT1.padMoveMode[i]);
    DDJT1.led(i, DDJT1.LED.hotcue, !DDJT1.padMoveMode[i]);
};

DDJT1.deleteBtn = function(channel, control, value, status) {
    var i = DDJT1.deckIdx(status);
    DDJT1.deleteHeld[i] = value > 0;
    DDJT1.led(i, DDJT1.LED.modeDelete, DDJT1.deleteHeld[i]);
};

DDJT1.pad = function(padNumber, value, status, group) {
    if (value === 0) {
        return;
    }
    var i = DDJT1.deckIdx(status);

    if (DDJT1.padMoveMode[i]) {
        DDJT1.padMove(padNumber, group);
    } else if (DDJT1.deleteHeld[i]) {
        engine.setValue(group, "hotcue_" + padNumber + "_clear", 1);
    } else {
        engine.setValue(group, "hotcue_" + padNumber + "_activate", 1);
    }
};

// MOVE mode: pads 1-4 drive beatjump, pads 5-8 resize and slide the loop.
DDJT1.padMove = function(padNumber, group) {
    var jump = engine.getValue(group, "beatjump_size");
    var loop = engine.getValue(group, "beatloop_size");

    switch (padNumber) {
    case 1:
        engine.setValue(group, "beatjump_size",
            DDJT1.clamp(jump / 2, DDJT1.BEATJUMP_MIN, DDJT1.BEATJUMP_MAX));
        break;
    case 2:
        engine.setValue(group, "beatjump_size",
            DDJT1.clamp(jump * 2, DDJT1.BEATJUMP_MIN, DDJT1.BEATJUMP_MAX));
        break;
    case 3:
        engine.setValue(group, "beatjump_backward", 1);
        break;
    case 4:
        engine.setValue(group, "beatjump_forward", 1);
        break;
    case 5:
        engine.setValue(group, "beatloop_size",
            DDJT1.clamp(loop / 2, DDJT1.LOOP_MIN, DDJT1.LOOP_MAX));
        break;
    case 6:
        engine.setValue(group, "beatloop_size",
            DDJT1.clamp(loop * 2, DDJT1.LOOP_MIN, DDJT1.LOOP_MAX));
        break;
    case 7:
        engine.setValue(group, "loop_move", -loop);
        break;
    case 8:
        engine.setValue(group, "loop_move", loop);
        break;
    }
};

DDJT1.pad1 = function(c, ctl, v, s, g) { DDJT1.pad(1, v, s, g); };
DDJT1.pad2 = function(c, ctl, v, s, g) { DDJT1.pad(2, v, s, g); };
DDJT1.pad3 = function(c, ctl, v, s, g) { DDJT1.pad(3, v, s, g); };
DDJT1.pad4 = function(c, ctl, v, s, g) { DDJT1.pad(4, v, s, g); };
DDJT1.pad5 = function(c, ctl, v, s, g) { DDJT1.pad(5, v, s, g); };
DDJT1.pad6 = function(c, ctl, v, s, g) { DDJT1.pad(6, v, s, g); };
DDJT1.pad7 = function(c, ctl, v, s, g) { DDJT1.pad(7, v, s, g); };
DDJT1.pad8 = function(c, ctl, v, s, g) { DDJT1.pad(8, v, s, g); };

// ------------------------------------------------------------------ filter

DDJT1.filterBtn = function(channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    DDJT1.toggle("[QuickEffectRack1_" + group + "]", "enabled", 1);
};

// SHIFT + FILTER: recentre the filter knob's effect without moving the knob.
DDJT1.filterReset = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue("[QuickEffectRack1_" + group + "]", "super1", 0.5);
    }
};

// ------------------------------------------------------------------- mixer

DDJT1.pfl = function(channel, control, value, status, group) {
    DDJT1.toggle(group, "pfl", value);
};

DDJT1.sync = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "beatsync", 1);
    }
};

// SHIFT + SYNC: latch tempo sync on instead of a one-shot match.
DDJT1.syncToggle = function(channel, control, value, status, group) {
    DDJT1.toggle(group, "sync_enabled", value);
};

DDJT1.syncLeader = function(channel, control, value, status, group) {
    DDJT1.toggle(group, DDJT1.leaderKey, value);
};

// CH FADER START is a latching switch. Mixxx has no fader-start control of
// its own, so arm it here and let the fader callback do the work.
DDJT1.faderStart = function(channel, control, value, status) {
    var i = control - 0x60;
    if (i >= 0 && i < 4) {
        DDJT1.faderStartArmed[i] = value > 0;
    }
};

// Fader up from silence starts the deck; back to silence stops and rewinds.
DDJT1.faderStartMoved = function(i, volume) {
    if (!DDJT1.faderStartArmed[i]) {
        return;
    }
    var group = DDJT1.group(i);
    if (volume > 0 && !engine.getValue(group, "play")) {
        engine.setValue(group, "play", 1);
    } else if (volume === 0 && engine.getValue(group, "play")) {
        engine.setValue(group, "play", 0);
        engine.setValue(group, "cue_goto", 1);
    }
};

// FX assign buttons route a channel into effect unit 1 or 2.
DDJT1.fxAssignTo = function(unit, deckIdx, value) {
    if (value === 0 || deckIdx < 0 || deckIdx > 3) {
        return;
    }
    DDJT1.toggle("[EffectRack1_EffectUnit" + unit + "]",
        "group_" + DDJT1.group(deckIdx) + "_enable", 1);
};

DDJT1.fxAssign1 = function(channel, control, value) {
    DDJT1.fxAssignTo(1, control - DDJT1.MIXER_LED.fxAssign1, value);
};

DDJT1.fxAssign2 = function(channel, control, value) {
    DDJT1.fxAssignTo(2, control - DDJT1.MIXER_LED.fxAssign2, value);
};

// ----------------------------------------------------------------- browser

DDJT1.tree = function(channel, control, value) {
    DDJT1.treeHeld = value > 0;
};

DDJT1.browse = function(channel, control, value) {
    var d = DDJT1.relative(value);
    if (d === 0) {
        return;
    }
    // Holding TREE turns the same encoder into a sidebar navigator.
    engine.setValue("[Library]",
        DDJT1.treeHeld ? "MoveHorizontal" : "MoveVertical", d);
};

DDJT1.browsePress = function(channel, control, value) {
    if (value > 0) {
        engine.setValue("[Library]", "GoToItem", 1);
    }
};

DDJT1.favorites = function(channel, control, value) {
    if (value > 0) {
        engine.setValue("[Library]", "MoveFocusForward", 1);
    }
};

DDJT1.load = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "LoadSelectedTrack", 1);
    }
};

// SHIFT + LOAD: eject, so a mis-loaded deck clears without reaching for a mouse.
DDJT1.eject = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "eject", 1);
    }
};

// ----------------------------------------------------------------- effects

// The three SELECT/BACK buttons step through the effect list for each slot.
DDJT1.fxSelect = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "effect_selector", 1);
    }
};

DDJT1.fxSelectBack = function(channel, control, value, status, group) {
    if (value > 0) {
        engine.setValue(group, "effect_selector", -1);
    }
};

DDJT1.fxEnable = function(channel, control, value, status, group) {
    DDJT1.toggle(group, "enabled", value);
};

DDJT1.fxUnitEnable = function(channel, control, value, status, group) {
    DDJT1.toggle(group, "enabled", value);
};

// ADVANCED/CHAINED swaps between per-slot parameters and the chained view.
DDJT1.fxChainMode = function(channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    DDJT1.toggle(group, "show_parameters", 1);
    var on = engine.getValue(group, "show_parameters") > 0;
    DDJT1.led(channel, DDJT1.FX_LED.advanced, on);
    DDJT1.led(channel, DDJT1.FX_LED.chained, !on);
};
