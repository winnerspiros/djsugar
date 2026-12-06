/**
 * Fri3d DJ Add-on — Mixxx 2.5 MIDI Mapping Script
 *
 * Controller : Fri3d Badge DJ Addon MIDI 1  (USB MIDI, all CC on ch 1)
 * Companion  : Fri3d-DJ-Addon.midi.xml
 *
 * Scratch encoders
 *   The hardware sends absolute position (0–127, wrapping).
 *   This script tracks the previous position per deck, computes a signed
 *   wrap-aware delta, and feeds it to engine.scratchTick().
 *
 * LED output
 *   XML outputs handle binary on/off state for the 4 functional LEDs per deck.
 *   setLed()    — preset colour palette via CC 0x20–0x27 (values 0x00–0x09)
 *   setLedRGB() — full 24-bit colour via SysEx: F0 13 37 <led> <r>>1> <g>>1> <b>>1> F7
 *                 (MIDI SysEx values are 7-bit; shift each colour channel right by 1)
 */

var FriDJ = {};

// ─── LED colour palette ────────────────────────────────────────────────────
// Maps to the CC values 0x00–0x09 accepted by the hardware.
FriDJ.LedColor = {
    OFF:          0x00,
    ORANGE_RED:   0x01,
    TEAL:         0x02,
    YELLOW_GREEN: 0x03,
    WARM_WHITE:   0x04,
    BLUE:         0x05,
    CYAN:         0x06,
    WHITE:        0x07,
    BRIGHT_WHITE: 0x08,
    GREEN:        0x09
};

// ─── LED helpers ───────────────────────────────────────────────────────────

/** Set LED by index (0–7) using the preset colour palette. */
FriDJ.setLed = function(index, color) {
    midi.sendShortMsg(0xB0, 0x20 + index, color);
};

/**
 * Set LED by index (0–7) using full 24-bit RGB via SysEx.
 * Format: F0 13 37 <led> <r>>1> <g>>1> <b>>1> F7
 * Colour channels are shifted right by 1 to fit 7-bit MIDI SysEx values.
 * Note: the MicroPython driver packs as (g, r, b) — hardware byte order.
 */
FriDJ.setLedRGB = function(index, r, g, b) {
    midi.sendSysexMsg([0x13, 0x37, index, r >> 1, g >> 1, b >> 1], 6);
};

/** Turn all 8 LEDs off. */
FriDJ.allLedsOff = function() {
    for (var i = 0; i < 8; i++) {
        FriDJ.setLed(i, FriDJ.LedColor.OFF);
    }
};

// ─── Encoder state ─────────────────────────────────────────────────────────
// -1 means "not yet received a value"; skip the first tick to avoid a
// spurious large delta on connection.
FriDJ._encLeft  = -1;
FriDJ._encRight = -1;

/**
 * Compute a signed delta for an absolute 0–127 wrapping encoder.
 * Handles the wrap-around: a jump of >64 in either direction is treated
 * as a wrap rather than a large movement (matching the original JS wrapDelta).
 */
FriDJ._wrapDelta = function(current, prev) {
    if (prev === -1) return 0;
    var d = current - prev;
    if (d >  64) d -= 128;
    if (d < -64) d += 128;
    return d;
};

// ─── Init & Shutdown ───────────────────────────────────────────────────────

FriDJ.init = function(id, debugging) {
    FriDJ.allLedsOff();

    // Enable continuous scratch mode for both decks.
    //   intervalsPerRev : 128  — encoder has 128 steps per full revolution
    //   rpm             : 33.333 — standard 33⅓ RPM vinyl
    //   alpha           : 0.125  — standard filter coefficient
    //   beta            : alpha/32 ≈ 0.00390625
    //   ramp            : true   — ramp down to normal speed on release
    engine.scratchEnable(1, 128, 33.333, 0.125, 0.00390625, true);
    engine.scratchEnable(2, 128, 33.333, 0.125, 0.00390625, true);

    print("Fri3d DJ Add-on: initialized");
};

FriDJ.shutdown = function() {
    FriDJ.allLedsOff();
    engine.scratchDisable(1, false);
    engine.scratchDisable(2, false);
    print("Fri3d DJ Add-on: shut down");
};

// ─── Scratch encoders ──────────────────────────────────────────────────────

FriDJ.encoderLeft = function(channel, control, value, status, group) {
    var delta = FriDJ._wrapDelta(value, FriDJ._encLeft);
    FriDJ._encLeft = value;
    if (delta !== 0) engine.scratchTick(1, delta);
};

FriDJ.encoderRight = function(channel, control, value, status, group) {
    var delta = FriDJ._wrapDelta(value, FriDJ._encRight);
    FriDJ._encRight = value;
    if (delta !== 0) engine.scratchTick(2, delta);
};

// ─── Transport — Left Deck ─────────────────────────────────────────────────

/** Knop 1 (CC 0x64): toggle play/pause on press; ignore release. */
FriDJ.playLeft = function(channel, control, value, status, group) {
    if (value === 0x7F) {
        engine.setValue("[Channel1]", "play",
            engine.getValue("[Channel1]", "play") ? 0 : 1);
    }
};

/**
 * Knop 2 (CC 0x66): cue behaviour mirrors the original web app.
 * Press  (0x7F) = activate cue_default (jump to / set cue point).
 * Release (0x00) = deactivate (resume playback if track was playing).
 */
FriDJ.cueLeft = function(channel, control, value, status, group) {
    engine.setValue("[Channel1]", "cue_default", value > 0 ? 1 : 0);
};

/** Knop 3 (CC 0x65): hot cue 1 — activate on press, deactivate on release. */
FriDJ.hotcue1Left = function(channel, control, value, status, group) {
    engine.setValue("[Channel1]", "hotcue_1_activate", value > 0 ? 1 : 0);
};

/** Knop 4 (CC 0x60): hot cue 2. */
FriDJ.hotcue2Left = function(channel, control, value, status, group) {
    engine.setValue("[Channel1]", "hotcue_2_activate", value > 0 ? 1 : 0);
};

// ─── Transport — Right Deck ────────────────────────────────────────────────

/** Knop 5 (CC 0x62): toggle play/pause on press. */
FriDJ.playRight = function(channel, control, value, status, group) {
    if (value === 0x7F) {
        engine.setValue("[Channel2]", "play",
            engine.getValue("[Channel2]", "play") ? 0 : 1);
    }
};

/** Knop 6 (CC 0x61): cue. */
FriDJ.cueRight = function(channel, control, value, status, group) {
    engine.setValue("[Channel2]", "cue_default", value > 0 ? 1 : 0);
};

/** Knop 7 (CC 0x67): hot cue 1. */
FriDJ.hotcue1Right = function(channel, control, value, status, group) {
    engine.setValue("[Channel2]", "hotcue_1_activate", value > 0 ? 1 : 0);
};

/** Knop 8 (CC 0x63): hot cue 2. */
FriDJ.hotcue2Right = function(channel, control, value, status, group) {
    engine.setValue("[Channel2]", "hotcue_2_activate", value > 0 ? 1 : 0);
};
