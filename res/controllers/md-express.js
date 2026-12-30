// Numark Mixdeck Express -- Mixxx MIDI controller script
//
// Note numbers below come from real-world testing on the Mixxx forums
// (thread: "Numark Mixdeck Express *UPDATE*") plus fixes made here:
//  - cue/play LEDs now use Mixxx's real cue_indicator/play_indicator outputs
//    (declared in the .midi.xml) instead of hand-toggled state, so they stay
//    correct even if you use the keyboard or the on-screen UI.
//  - reverse LED likewise follows the real "reverse" control via <outputs>.
//  - Search mode now actually scrubs the track instead of doing nothing.
//  - Vinyl (scratch) mode and Search mode now turn each other off, since the
//    hardware can only be in one of those two jog-wheel modes at a time.
//
// The Mixdeck Express's mixer (crossfader, channel faders, EQ, gain,
// headphone cue/mix) is analog-only -- Numark's own manual states "the mixer
// controls do not have any MIDI function" -- so it is not mapped here and
// doesn't need to be: it works over the analog audio path regardless of Mixxx.

var MixdeckExpress = {};

// Per-deck toggle state for hardware "mode" buttons that have no matching
// built-in Mixxx control. Index 1 = deck 1, index 2 = deck 2 (index 0 unused).
MixdeckExpress.vinylMode = [false, false, false];
MixdeckExpress.searchMode = [false, false, false];
MixdeckExpress.brakeArmed = [false, false, false];
MixdeckExpress.scratching = [false, false, false];

// Timestamp of the last time each toggle button fired, keyed by name -- used
// to swallow the extra Note On messages a worn/bouncy switch sends for a
// single physical press (this is what was making Scratch/Search/Reverse
// look "stuck on" -- a bounced double-press cancels itself back out).
MixdeckExpress.lastPress = {};

// Confirmed via a TAP-button LED-cycling diagnostic (cross-checked with
// MIDI Medic captures): the pitch fader's center LED is note 0x3C.
MixdeckExpress.pitchCenterLedNote = 0x3C;
MixdeckExpress.pitchCenterState = [false, false, false];

// LED note numbers for the buttons whose LEDs Mixxx has to drive manually
// (channel 1 = deck 1 on status 0x90, deck 2 on status 0x91).
MixdeckExpress.LED = {
    loopIn: 0x34,
    loopOut: 0x35,
    reloop: 0x36,
    brake: 0x38,
    vinyl: 0x3F,
    search: 0x40
};

// Scratch physics -- adjust to taste.
MixdeckExpress.scratchParams = {
    intervalsPerRev: 512,
    rpm: 33 + 1 / 3,
    alpha: 0.2,
    beta: 0.2 / 32
};

// Jog wheel (non-scratch) pitch-bend feel.
MixdeckExpress.jogGammaInputRange = 10;
MixdeckExpress.jogMaxOutFraction = 0.5;
MixdeckExpress.jogSensitivity = 0.5;
MixdeckExpress.jogOutputRange = 2;

// How fast the jog wheel scrubs the track while Search mode is active
// (fraction of the whole track per jog tick).
MixdeckExpress.searchSpeed = 0.0005;

// Pitch range %, cycled by the RANGE button through the three percentages
// labeled on the hardware (6% / 12% / 25%). "rateRange" is Mixxx's real
// control for this -- 0.06 = 6%, 0.12 = 12%, 0.25 = 25%.
//
// The three 6%/12%/25% indicator LEDs next to the RANGE button are left
// permanently disabled (null) here on purpose: they were confirmed (via two
// full MIDI note sweeps plus inspecting a second unit's exposed PCB) to be
// wired only to the standalone CD/USB player's own internal logic, not to
// the MIDI-facing interface. They light up correctly in standalone CD mode
// but cannot be driven from software in MIDI/PC mode -- a hardware
// limitation, not a mapping gap. The actual rateRange value below is fully
// functional either way.
MixdeckExpress.rangePresets = [0.06, 0.12, 0.25];
MixdeckExpress.rangeLeds = [null, null, null];
MixdeckExpress.rangeIndex = [0, 1, 1]; // index 0 unused; decks 1/2 default to 12%

MixdeckExpress.init = function () {
    for (var deck = 1; deck <= 2; deck++) {
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.loopIn, false);
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.loopOut, false);
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.reloop, false);
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.brake, false);
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.vinyl, false);
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.search, false);
        engine.setValue("[Channel" + deck + "]", "rateRange", MixdeckExpress.rangePresets[MixdeckExpress.rangeIndex[deck]]);
    }
};

MixdeckExpress.shutdown = function () {
    for (var note = 0; note <= 0x7F; note++) {
        midi.sendShortMsg(0x90, note, 0x00);
        midi.sendShortMsg(0x91, note, 0x00);
    }
};

// ---------------------------------------------------------------- helpers --

MixdeckExpress.groupToDeck = function (group) {
    var matches = group.match(/^\[Channel(\d+)\]$/);
    return matches === null ? -1 : parseInt(matches[1], 10);
};

MixdeckExpress.setLed = function (deck, note, on) {
    var status = (deck === 2) ? 0x91 : 0x90;
    midi.sendShortMsg(status, note, on ? 0x7F : 0x00);
};

// Returns true if this press is too close (in time) to the last one we
// accepted for the same button+deck and should be ignored as switch bounce.
MixdeckExpress.isBounce = function (id) {
    var now = Date.now();
    var last = MixdeckExpress.lastPress[id] || 0;
    if (now - last < 150) {
        return true;
    }
    MixdeckExpress.lastPress[id] = now;
    return false;
};

// ------------------------------------------------------------ browse knob --

MixdeckExpress.browse = function (channel, control, value, status, group) {
    // Same signed-relative-encoder convention as the jog wheel.
    var delta = value > 63 ? value - 128 : value;
    engine.setValue(group, "SelectTrackKnob", delta);
};

// ---------------------------------------------------------- pitch fader --

MixdeckExpress.pitchFader = function (channel, control, value, status, group) {
    var deck = MixdeckExpress.groupToDeck(group);
    // Pitch Bend Change messages deliver the value across two bytes:
    // control = LSB, value = MSB. Combine them into the full 14-bit range.
    var raw14 = (value << 7) | control; // 0..16383
    var normalized = raw14 / 16383; // 0.0..1.0

    // The physical fader's mechanical center doesn't land on exactly the
    // digital midpoint (it was reading ~-0.14% at rest), which kept Mixxx's
    // own "at zero" indicator from ever showing a true 0.00%. Snap anything
    // within this small dead zone to dead-on center.
    var centerDeadZone = 0.01; // +/-1% of fader travel
    var atCenter = Math.abs(normalized - 0.5) < centerDeadZone;
    if (atCenter) {
        normalized = 0.5;
    }

    // Inverted so the physical "up" position slows the track down and
    // "down" speeds it up, per your hardware's convention.
    engine.setParameter(group, "rate", 1 - normalized);

    // Pitch-center LED: mirrors the same at-center detection onto the
    // hardware LED (see pitchCenterLedNote above).
    if (atCenter !== MixdeckExpress.pitchCenterState[deck]) {
        MixdeckExpress.pitchCenterState[deck] = atCenter;
        if (MixdeckExpress.pitchCenterLedNote !== null) {
            MixdeckExpress.setLed(deck, MixdeckExpress.pitchCenterLedNote, atCenter);
        }
    }
};

// ------------------------------------------------------- pitch bend +/- --
// Latched (press-on / press-off) temporary speed adjust, matching the
// physical + (0x3A) and - (0x3B) labels. Pressing one cancels the other.
MixdeckExpress.pitchBendLatch = {
    up: [false, false, false],
    down: [false, false, false]
};

MixdeckExpress.pitchBendUp = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.isBounce("pitchBendUp" + deck)) {
        return;
    }
    MixdeckExpress.pitchBendLatch.up[deck] = !MixdeckExpress.pitchBendLatch.up[deck];
    if (MixdeckExpress.pitchBendLatch.up[deck] && MixdeckExpress.pitchBendLatch.down[deck]) {
        MixdeckExpress.pitchBendLatch.down[deck] = false;
        engine.setValue(group, "rate_temp_down", 0);
    }
    engine.setValue(group, "rate_temp_up", MixdeckExpress.pitchBendLatch.up[deck] ? 1 : 0);
};

MixdeckExpress.pitchBendDown = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.isBounce("pitchBendDown" + deck)) {
        return;
    }
    MixdeckExpress.pitchBendLatch.down[deck] = !MixdeckExpress.pitchBendLatch.down[deck];
    if (MixdeckExpress.pitchBendLatch.down[deck] && MixdeckExpress.pitchBendLatch.up[deck]) {
        MixdeckExpress.pitchBendLatch.up[deck] = false;
        engine.setValue(group, "rate_temp_up", 0);
    }
    engine.setValue(group, "rate_temp_down", MixdeckExpress.pitchBendLatch.down[deck] ? 1 : 0);
};

// ---------------------------------------------------------- pitch range --

MixdeckExpress.rangeButton = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.isBounce("range" + deck)) {
        return;
    }
    MixdeckExpress.rangeIndex[deck] = (MixdeckExpress.rangeIndex[deck] + 1) % MixdeckExpress.rangePresets.length;
    engine.setValue(group, "rateRange", MixdeckExpress.rangePresets[MixdeckExpress.rangeIndex[deck]]);

    for (var i = 0; i < MixdeckExpress.rangeLeds.length; i++) {
        if (MixdeckExpress.rangeLeds[i] !== null) {
            MixdeckExpress.setLed(deck, MixdeckExpress.rangeLeds[i], i === MixdeckExpress.rangeIndex[deck]);
        }
    }
};

// -------------------------------------------------------------- jog wheel --

MixdeckExpress.touch = function (channel, control, value, status, group) {
    var deck = MixdeckExpress.groupToDeck(group);
    if (value > 0 && MixdeckExpress.vinylMode[deck]) {
        var p = MixdeckExpress.scratchParams;
        engine.scratchEnable(deck, p.intervalsPerRev, p.rpm, p.alpha, p.beta);
        MixdeckExpress.scratching[deck] = true;
    }
};

MixdeckExpress.untouch = function (channel, control, value, status, group) {
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.scratching[deck]) {
        engine.scratchDisable(deck);
        MixdeckExpress.scratching[deck] = false;
    }
};

MixdeckExpress.jogWheel = function (channel, control, value, status, group) {
    var deck = MixdeckExpress.groupToDeck(group);
    var jogValue = value > 63 ? value - 128 : value; // signed relative encoder

    if (MixdeckExpress.scratching[deck]) {
        engine.scratchTick(deck, jogValue);
        return;
    }

    if (MixdeckExpress.searchMode[deck]) {
        var pos = engine.getValue(group, "playposition") + jogValue * MixdeckExpress.searchSpeed;
        engine.setValue(group, "playposition", Math.max(0, Math.min(1, pos)));
        return;
    }

    var posNeg = jogValue < 0 ? -1 : 1;
    var magnitude = Math.abs(jogValue);
    var scaled;
    if (engine.getValue(group, "play")) {
        scaled = posNeg * MixdeckExpress.jogOutputRange *
            Math.pow(magnitude / (MixdeckExpress.jogGammaInputRange * MixdeckExpress.jogMaxOutFraction), MixdeckExpress.jogSensitivity);
    } else {
        scaled = MixdeckExpress.jogOutputRange * jogValue / (MixdeckExpress.jogGammaInputRange * MixdeckExpress.jogMaxOutFraction);
    }
    engine.setValue(group, "jog", scaled);
};

// -------------------------------------------------------------- transport --

MixdeckExpress.play = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.brakeArmed[deck]) {
        if (engine.getValue(group, "play")) {
            // Let the brake ramp itself bring the track to a stop -- setting
            // "play" to 0 here was cutting playback instantly before the
            // ramp had a chance to run, which is why it sounded abrupt.
            engine.brake(deck, true);
        } else {
            // Power back up like a motor spinning up, instead of snapping
            // straight to full speed.
            engine.setValue(group, "play", 1);
            engine.softStart(deck, true);
        }
    } else {
        script.toggleControl(group, "play");
    }
};

// ------------------------------------------------------------------ loops --

MixdeckExpress.loop_in = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    engine.setValue(group, "loop_in", 1);
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.loopIn, true);
};

MixdeckExpress.loop_out = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    engine.setValue(group, "loop_out", 1);
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.loopOut, true);
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.reloop, true);
};

MixdeckExpress.reloop_exit = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    engine.setValue(group, "reloop_exit", 1);
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.loopIn, false);
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.loopOut, false);
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.reloop, false);
};

// --------------------------------------------------------------- reverse --

MixdeckExpress.reverse = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.isBounce("reverse" + deck)) {
        return;
    }
    // LED is handled declaratively by the <outputs> section in the .midi.xml.
    script.toggleControl(group, "reverse");
};

// ----------------------------------------------------------------- brake --

MixdeckExpress.brake_button = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.isBounce("brake" + deck)) {
        return;
    }
    MixdeckExpress.brakeArmed[deck] = !MixdeckExpress.brakeArmed[deck];
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.brake, MixdeckExpress.brakeArmed[deck]);
};

// ------------------------------------------------------- vinyl / scratch --

MixdeckExpress.scratch = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.isBounce("scratch" + deck)) {
        return;
    }
    MixdeckExpress.vinylMode[deck] = !MixdeckExpress.vinylMode[deck];
    if (MixdeckExpress.vinylMode[deck]) {
        MixdeckExpress.searchMode[deck] = false;
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.search, false);
    }
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.vinyl, MixdeckExpress.vinylMode[deck]);
};

// ------------------------------------------------------- search / scrub --

MixdeckExpress.search = function (channel, control, value, status, group) {
    if (value === 0) {
        return;
    }
    var deck = MixdeckExpress.groupToDeck(group);
    if (MixdeckExpress.isBounce("search" + deck)) {
        return;
    }
    MixdeckExpress.searchMode[deck] = !MixdeckExpress.searchMode[deck];
    if (MixdeckExpress.searchMode[deck]) {
        MixdeckExpress.vinylMode[deck] = false;
        MixdeckExpress.setLed(deck, MixdeckExpress.LED.vinyl, false);
    }
    MixdeckExpress.setLed(deck, MixdeckExpress.LED.search, MixdeckExpress.searchMode[deck]);
};
