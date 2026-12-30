var MiniLab3 = {};

// ---- Config: timing ----
MiniLab3.doubleClickDelay = 300;  // ms: single vs double click on encoder push
MiniLab3.vuRefreshMs = 70;        // VU frame timer
MiniLab3.displayRefreshMs = 500;  // OLED refresh timer
MiniLab3.displayOverlayMs = 1300; // how long overlay message stays on OLED
MiniLab3.downbeatAccentMs = 140;  // downbeat accent pulse length
MiniLab3.bpmFlashMs = 100;        // bright phase length (reserved for pulse helpers)
MiniLab3.bpmBlinkEveryBeats = 4;  // downbeat every N beats (4 = once per bar in 4/4)

// ---- Config: halves (LEFT/RIGHT workspace, each bound to any deck 1-4) ----
MiniLab3.leftDeck = 1;            // default deck for LEFT half
MiniLab3.rightDeck = 2;           // default deck for RIGHT half
MiniLab3.loadHalf = "L";          // sticky focus: plain encoder push loads the
                                  // selected track into this half's deck, and
                                  // Shift+72 assigns a deck to this half.
                                  // Moved silently via Shift+Loop/Stop/push.
MiniLab3.assignNote = 0x48;       // Shift+72 assigns a deck to the focus half
// Transmit-channel (status nibble, 0-based) -> deck. Set on the device as
// ch 1/5/9/13; read from `status`, never from the `channel` argument.
MiniLab3.assignChannelToDeck = {0: 1, 4: 2, 8: 3, 12: 4};
MiniLab3.focusLoopCc = 0x69;      // Shift+Loop (Pad4) focuses LEFT
MiniLab3.focusStopCc = 0x6A;      // Shift+Stop (Pad5) focuses RIGHT

// ---- Config: key template (same 12-step layout drives both halves) ----
// mode: 'toggle' flips 0/1 on press; 'fire' sets 1 on press;
//       'gate' sets `on` on press and 0 on release.
MiniLab3.keyActions = [
    {key: "loop_move", mode: "gate", on: -1},
    {key: "loop_halve", mode: "fire"},
    {key: "beatloop_activate", mode: "toggle"},
    {key: "loop_double", mode: "fire"},
    {key: "loop_move", mode: "gate", on: 1},
    {key: "beatjump_backward", mode: "gate", on: 1},
    {key: "beatjump_size_halve", mode: "fire"},
    {key: "sync_enabled", mode: "toggle"},
    {key: "play", mode: "toggle"},
    {key: "cue_default", mode: "gate", on: 1},
    {key: "beatjump_size_double", mode: "fire"},
    {key: "beatjump_forward", mode: "gate", on: 1}
];
MiniLab3.leftKeyBase = 0x30;      // notes 48-59 -> LEFT half deck
MiniLab3.rightKeyBase = 0x3C;     // notes 60-71 -> RIGHT half deck

// ---- Config: pads (SysEx, DAW mode) ----
MiniLab3.padLedMode = 0x02; // 0x00 = User mode, 0x02 = DAW mode
MiniLab3.padIds = [0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B];
MiniLab3.leftPadIds = [0x04, 0x05, 0x06, 0x07];   // hotcue 1-4 of LEFT half deck
MiniLab3.rightPadIds = [0x08, 0x09, 0x0A, 0x0B];  // hotcue 1-4 of RIGHT half deck
MiniLab3.leftPadBase = 0x24;      // notes 36-39
MiniLab3.rightPadBase = 0x28;     // notes 40-43
// Unique base color per deck: D1 mint, D2 coral, D3 amber, D4 sky.
MiniLab3.deckBaseColors = [
    [0x1C, 0x46, 0x3C],
    [0x52, 0x31, 0x28],
    [0x56, 0x36, 0x0C],
    [0x10, 0x30, 0x4E]
];
// Loop-active variants: D1 lime, D2 violet, D3 gold, D4 ice.
MiniLab3.deckLoopColors = [
    [0x3A, 0x4A, 0x1E],
    [0x3A, 0x24, 0x4C],
    [0x5E, 0x44, 0x08],
    [0x1E, 0x4C, 0x5E]
];
MiniLab3.deckPulseDimFactor = 0.35;           // dim level, 0.25..0.50 typical
MiniLab3.trackEndPosition = 0.995;            // auto-off when playposition >= this

// ---- Config: mixer CC routing (absolute pots, normalized via setParameter) ----
// side: which half; target: 'deck' -> [ChannelN], 'eq' -> EQ rack of [ChannelN].
MiniLab3.ccRoute = {
    0x52: {side: "L", target: "deck", key: "volume"},
    0x0E: {side: "L", target: "deck", key: "volume"},
    0x55: {side: "L", target: "deck", key: "rate"},
    0x1E: {side: "L", target: "deck", key: "rate"},
    0x47: {side: "L", target: "deck", key: "pregain"},
    0x57: {side: "L", target: "deck", key: "pregain"},
    0x12: {side: "L", target: "eq", key: "parameter1"},
    0x6F: {side: "L", target: "eq", key: "parameter1"},
    0x5D: {side: "L", target: "eq", key: "parameter2"},
    0x6E: {side: "L", target: "eq", key: "parameter2"},
    0x4A: {side: "L", target: "eq", key: "parameter3"},
    0x56: {side: "L", target: "eq", key: "parameter3"},
    0x53: {side: "R", target: "deck", key: "volume"},
    0x0F: {side: "R", target: "deck", key: "volume"},
    0x11: {side: "R", target: "deck", key: "rate"},
    0x1F: {side: "R", target: "deck", key: "rate"},
    0x4C: {side: "R", target: "deck", key: "pregain"},
    0x59: {side: "R", target: "deck", key: "pregain"},
    0x13: {side: "R", target: "eq", key: "parameter1"},
    0x74: {side: "R", target: "eq", key: "parameter1"},
    0x10: {side: "R", target: "eq", key: "parameter2"},
    0x75: {side: "R", target: "eq", key: "parameter2"},
    0x4D: {side: "R", target: "eq", key: "parameter3"},
    0x5A: {side: "R", target: "eq", key: "parameter3"}
};

// ---- Config: OLED display ----
MiniLab3.displayEnabled = true;
MiniLab3.displayLine1LeftPad = 3;
MiniLab3.displayRow1Id = 0x01;
MiniLab3.displayRow2Id = 0x02;
// Which device-mode variants to send the display frame to.
// [0x02] = DAW only (less MIDI traffic); [0x02, 0x00, 0x01] = max compatibility.
MiniLab3.displayModes = [0x02, 0x00, 0x01];
MiniLab3.displayInitOnStartOnly = true; // send init sequence only in init()

// ---- Runtime state (do not tune) ----
MiniLab3.vuTimer = null;
MiniLab3.displayTimer = null;
MiniLab3.connections = [];
// Per-deck state, index 0..3 == decks 1..4.
MiniLab3.beatCount = [0, 0, 0, 0];
MiniLab3.loopActive = [false, false, false, false];
MiniLab3.loopStep = [0, 0, 0, 0];
MiniLab3.accent = [false, false, false, false];
MiniLab3.accentTimer = [null, null, null, null];
MiniLab3.overlayLine = [null, null, null, null];
MiniLab3.overlayUntil = [0, 0, 0, 0];
// System overlay (assign/load feedback), wins over deck lines while fresh.
MiniLab3.sysLine1 = null;
MiniLab3.sysLine2 = null;
MiniLab3.sysUntil = 0;
MiniLab3.lastDisplayL1 = null;
MiniLab3.lastDisplayL2 = null;

MiniLab3.btnState = {
    lastPress: 0,
    clickTimer: null
};
MiniLab3.loadCheckTimer = null;

// Shift modifier (CC 0x1B / 27 ch1, confirmed by MIDI dump 2026-09-21).
// Always arrives on ch1 even when keys use another transmit channel.
MiniLab3.shiftHeld = false;
MiniLab3.shiftCc = 0x1B;

// ---- Halves helpers ----
MiniLab3.groupFor = function(deck) {
    return "[Channel" + deck + "]";
};

MiniLab3.eqGroupFor = function(deck) {
    return "[EqualizerRack1_[Channel" + deck + "]_Effect1]";
};

MiniLab3.halfDeck = function(side) {
    return (side === "L") ? MiniLab3.leftDeck : MiniLab3.rightDeck;
};

MiniLab3.halfPadIds = function(side) {
    return (side === "L") ? MiniLab3.leftPadIds : MiniLab3.rightPadIds;
};

// Sides ('L'/'R') currently showing this deck (1-based).
MiniLab3.sidesShowingDeck = function(deck) {
    var sides = [];
    if (MiniLab3.leftDeck === deck) sides.push("L");
    if (MiniLab3.rightDeck === deck) sides.push("R");
    return sides;
};

// Short halves state, LEFT half first; '*' marks the focus half.
MiniLab3.halvesSummary = function() {
    var l = (MiniLab3.loadHalf === "L" ? "*" : "") + "D" + MiniLab3.leftDeck;
    var r = (MiniLab3.loadHalf === "R" ? "*" : "") + "D" + MiniLab3.rightDeck;
    return l + " " + r;
};

// Load the library-selected track into a half's deck.
MiniLab3.loadSelectedToHalf = function(side) {
    var deck = MiniLab3.halfDeck(side);
    var group = MiniLab3.groupFor(deck);
    var wasLoaded = engine.getValue(group, "track_loaded") > 0;
    engine.setValue(group, "LoadSelectedTrack", 1);
    MiniLab3.showSysOverlay("LOAD>D" + deck, MiniLab3.halvesSummary(), 1500);
    print("[Load] selected track -> Deck " + deck + " (" + side + " half)");
    // If the deck was empty and still is, nothing was selected to load.
    if (!wasLoaded) {
        if (MiniLab3.loadCheckTimer !== null) {
            engine.stopTimer(MiniLab3.loadCheckTimer);
            MiniLab3.loadCheckTimer = null;
        }
        MiniLab3.loadCheckTimer = engine.beginTimer(400, function() {
            MiniLab3.loadCheckTimer = null;
            if (engine.getValue(group, "track_loaded") <= 0) {
                MiniLab3.showSysOverlay("NO TRACK SEL", "PICK A TRACK 1ST", 1500);
            }
        }, true);
    }
};

// Flip the sticky library-load focus between halves (silent: the '*'
// OLED marker follows, no popup).
MiniLab3.toggleLoadHalf = function() {
    MiniLab3.loadHalf = (MiniLab3.loadHalf === "L") ? "R" : "L";
    MiniLab3.updateDisplay();
    print("[Load] focus -> " + MiniLab3.loadHalf + " half");
};

// ---- Focus / assign (Shift+Loop/Stop moves focus, Shift+72 assigns deck) ----
// Shift+Loop (Pad4) / Shift+Stop (Pad5): move the focus half.
// Silent: no popup, only the '*' OLED marker moves.
MiniLab3.setLoadHalf = function(channel, control, value, status, group) {
    if (value <= 0 || !MiniLab3.shiftHeld) return;
    var half = (control === MiniLab3.focusLoopCc) ? "L" : "R";
    if (MiniLab3.loadHalf !== half) {
        MiniLab3.loadHalf = half;
        MiniLab3.updateDisplay();
    }
    print("[Load] focus -> " + half + " half (Shift+pad)");
};

MiniLab3.assignHalfDeck = function(channel, control, value, status, group) {
    if (value <= 0 || !MiniLab3.shiftHeld) return; // Shift+72 only
    // Deck comes from the transmit channel; the half is the focus half.
    var chNibble = status & 0x0F; // 0-based transmit channel, unambiguous
    var deck = MiniLab3.assignChannelToDeck[chNibble];
    if (!deck) {
        MiniLab3.showSysOverlay("BAD CH " + (chNibble + 1), "USE CH 1/5/9/13", 1500);
        return;
    }
    var name = (MiniLab3.loadHalf === "L") ? "LEFT" : "RIGHT";
    if (MiniLab3.loadHalf === "L") {
        MiniLab3.leftDeck = deck;
    } else {
        MiniLab3.rightDeck = deck;
    }
    MiniLab3.showSysOverlay(name + " = D" + deck, "BACK TO CH1!", 2500);
    MiniLab3.setHalvesBaseGlow();
    print("[Half] " + name + " assigned to Deck " + deck);
};

// ---- Dispatcher: keys 48-59 (LEFT) / 60-71 (RIGHT) ----
MiniLab3.halfKey = function(channel, control, value, status, group) {
    // Shift-guard: channel-select keys (53-68) may leak notes; only
    // Shift+72 has meaning and it is handled by assignHalfDeck.
    if (MiniLab3.shiftHeld) return;
    var offset = control - MiniLab3.leftKeyBase; // 0..23
    if (offset < 0 || offset > 23) return;
    var side = (offset < 12) ? "L" : "R";
    var a = MiniLab3.keyActions[offset % 12];
    var g = MiniLab3.groupFor(MiniLab3.halfDeck(side));
    var pressed = value > 0;
    if (a.mode === "toggle") {
        if (!pressed) return;
        engine.setValue(g, a.key, engine.getValue(g, a.key) > 0 ? 0 : 1);
    } else if (a.mode === "fire") {
        if (!pressed) return;
        engine.setValue(g, a.key, 1);
    } else { // gate
        engine.setValue(g, a.key, pressed ? (a.on || 1) : 0);
    }
};

// ---- Dispatcher: pads 36-39 (LEFT hotcue) / 40-43 (RIGHT hotcue) ----
// Plain pad taps only fire hotcues; the load focus moves via Shift only.
MiniLab3.padHotcue = function(channel, control, value, status, group) {
    if (MiniLab3.shiftHeld) return; // Shift+Pad row sends CCs, handled separately
    var deck;
    var idx;
    if (control >= MiniLab3.leftPadBase && control <= MiniLab3.leftPadBase + 3) {
        deck = MiniLab3.leftDeck;
        idx = control - MiniLab3.leftPadBase;
    } else if (control >= MiniLab3.rightPadBase && control <= MiniLab3.rightPadBase + 3) {
        deck = MiniLab3.rightDeck;
        idx = control - MiniLab3.rightPadBase;
    } else {
        return;
    }
    engine.setValue(MiniLab3.groupFor(deck), "hotcue_" + (idx + 1) + "_activate", value > 0 ? 1 : 0);
};

// ---- Dispatcher: mixer/EQ CCs follow halves (absolute pots) ----
MiniLab3.mixerCc = function(channel, control, value, status, group) {
    var r = MiniLab3.ccRoute[control];
    if (!r) return;
    var deck = MiniLab3.halfDeck(r.side);
    var g = (r.target === "eq") ? MiniLab3.eqGroupFor(deck) : MiniLab3.groupFor(deck);
    engine.setParameter(g, r.key, value / 127);
};

MiniLab3.init = function() {
    MiniLab3.leftDeck = 1;
    MiniLab3.rightDeck = 2;
    MiniLab3.loadHalf = "L";
    MiniLab3.beatCount = [0, 0, 0, 0];
    MiniLab3.loopActive = [false, false, false, false];
    MiniLab3.loopStep = [0, 0, 0, 0];
    MiniLab3.accent = [false, false, false, false];
    MiniLab3.accentTimer = [null, null, null, null];
    MiniLab3.overlayLine = [null, null, null, null];
    MiniLab3.overlayUntil = [0, 0, 0, 0];
    MiniLab3.clearSysOverlay();
    MiniLab3.lastDisplayL1 = null;
    MiniLab3.lastDisplayL2 = null;
    MiniLab3.sendDisplayInit();
    MiniLab3.setHalvesBaseGlow();
    MiniLab3.showDisplayText("MiniLab3", MiniLab3.halvesSummary() + " Ready");
    MiniLab3.setupBeatConnections();
    MiniLab3.startVuTimer();
    MiniLab3.startDisplayTimer();
    print("MiniLab3 Techno script initialized");
};

MiniLab3.shutdown = function() {
    if (MiniLab3.btnState.clickTimer) {
        engine.stopTimer(MiniLab3.btnState.clickTimer);
        MiniLab3.btnState.clickTimer = null;
    }
    if (MiniLab3.loadCheckTimer !== null) {
        engine.stopTimer(MiniLab3.loadCheckTimer);
        MiniLab3.loadCheckTimer = null;
    }
    MiniLab3.stopDeckTimers();
    MiniLab3.stopVuTimer();
    MiniLab3.stopDisplayTimer();
    MiniLab3.disconnectBeatConnections();
    MiniLab3.setPadsColorRgb(0x00, 0x00, 0x00);
    print("MiniLab3 Techno script shutdown");
};

MiniLab3.startVuTimer = function() {
    if (MiniLab3.vuTimer !== null) return;
    MiniLab3.vuTimer = engine.beginTimer(MiniLab3.vuRefreshMs, MiniLab3.renderVuFrame, false);
};

MiniLab3.stopVuTimer = function() {
    if (MiniLab3.vuTimer !== null) {
        engine.stopTimer(MiniLab3.vuTimer);
        MiniLab3.vuTimer = null;
    }
};

MiniLab3.startDisplayTimer = function() {
    if (!MiniLab3.displayEnabled || MiniLab3.displayTimer !== null) return;
    MiniLab3.displayTimer = engine.beginTimer(MiniLab3.displayRefreshMs, MiniLab3.updateDisplay, false);
};

MiniLab3.stopDisplayTimer = function() {
    if (MiniLab3.displayTimer !== null) {
        engine.stopTimer(MiniLab3.displayTimer);
        MiniLab3.displayTimer = null;
    }
};

MiniLab3.setupBeatConnections = function() {
    MiniLab3.connections = [];
    for (var deck = 1; deck <= 4; deck++) {
        MiniLab3.connectDeck(deck);
    }
    for (var i = 0; i < 4; i++) {
        MiniLab3.loopActive[i] = engine.getValue(MiniLab3.groupFor(i + 1), "loop_enabled") > 0;
    }
    MiniLab3.setHalvesBaseGlow();
};

MiniLab3.connectDeck = function(deck) {
    var g = MiniLab3.groupFor(deck);
    var eq = MiniLab3.eqGroupFor(deck);
    MiniLab3.connections.push(
        engine.makeConnection(g, "beat_active", function(v) { MiniLab3.onDeckBeat(deck, v); }),
        engine.makeConnection(g, "play", function(v) { MiniLab3.onDeckPlayChanged(deck, v); }),
        engine.makeConnection(g, "loop_enabled", function(v) { MiniLab3.onDeckLoopChanged(deck, v); }),
        engine.makeConnection(g, "volume", function(v) { MiniLab3.showDeckOverlayFromNormalized(deck, "VOL", v, "%"); }),
        engine.makeConnection(g, "pregain", function(v) { MiniLab3.showDeckOverlayScaled(deck, "GAIN", v, 200, "%"); }),
        engine.makeConnection(eq, "parameter1", function(v) { MiniLab3.showDeckOverlayScaled(deck, "EQ L", v, 200, "%"); }),
        engine.makeConnection(eq, "parameter2", function(v) { MiniLab3.showDeckOverlayScaled(deck, "EQ M", v, 200, "%"); }),
        engine.makeConnection(eq, "parameter3", function(v) { MiniLab3.showDeckOverlayScaled(deck, "EQ H", v, 200, "%"); }),
        engine.makeConnection(g, "rate", function(v) { MiniLab3.showRateOverlay(deck, v); }),
        engine.makeConnection(g, "sync_enabled", function(v) { MiniLab3.showDeckOverlay(deck, "SYNC", v > 0 ? "ON" : "OFF"); }),
        engine.makeConnection(g, "cue_default", function(v) { if (v > 0) MiniLab3.showDeckOverlay(deck, "CUE", "TRIG"); })
    );
};

MiniLab3.disconnectBeatConnections = function() {
    for (var i = 0; i < MiniLab3.connections.length; i++) {
        MiniLab3.connections[i].disconnect();
    }
    MiniLab3.connections = [];
};

// Unified play handler: dims pads + shows PLAY overlay.
MiniLab3.onDeckPlayChanged = function(deck, value) {
    var idx = deck - 1;
    if (value <= 0) MiniLab3.beatCount[idx] = 0;
    MiniLab3.applyDeckToHalves(deck);
    MiniLab3.showDeckOverlay(deck, "PLAY", value > 0 ? "ON" : "OFF");
};

// Unified loop handler: tracks loop state + shows LOOP overlay.
MiniLab3.onDeckLoopChanged = function(deck, value) {
    var idx = deck - 1;
    MiniLab3.loopActive[idx] = value > 0;
    if (!MiniLab3.loopActive[idx]) MiniLab3.loopStep[idx] = 0;
    MiniLab3.applyDeckToHalves(deck);
    MiniLab3.showDeckOverlay(deck, "LOOP", value > 0 ? "ON" : "OFF");
};

// Stops per-deck accent timers. Kept under the old name as alias below.
MiniLab3.stopDeckTimers = function() {
    for (var i = 0; i < 4; i++) {
        if (MiniLab3.accentTimer[i] !== null) {
            engine.stopTimer(MiniLab3.accentTimer[i]);
            MiniLab3.accentTimer[i] = null;
        }
        MiniLab3.accent[i] = false;
    }
};
// Backward-compatible alias (old name).
MiniLab3.stopBpmBlinkTimer = MiniLab3.stopDeckTimers;

// Unified beat handler for all decks; renders onto halves showing this deck.
MiniLab3.onDeckBeat = function(deck, value) {
    var group = MiniLab3.groupFor(deck);
    if (value <= 0 || engine.getValue(group, "play") <= 0) return;
    var sides = MiniLab3.sidesShowingDeck(deck);
    if (sides.length === 0) return;
    var idx = deck - 1;
    if (!MiniLab3.isDeckActiveForLights(group)) {
        for (var s = 0; s < sides.length; s++) {
            MiniLab3.setPadsGroupColor(MiniLab3.halfPadIds(sides[s]), 0x00, 0x00, 0x00);
        }
        return;
    }
    if (MiniLab3.loopActive[idx]) {
        MiniLab3.advanceLoopRunner(deck);
        return;
    }
    var count = MiniLab3.beatCount[idx] + 1;
    MiniLab3.beatCount[idx] = count;
    var every = Math.max(1, MiniLab3.bpmBlinkEveryBeats);
    if (count % every === 1) {
        MiniLab3.triggerDownbeatAccent(deck);
    }
};

MiniLab3.advanceLoopRunner = function(deck) {
    var idx = deck - 1;
    var sides = MiniLab3.sidesShowingDeck(deck);
    if (sides.length === 0) return;
    // Step once per beat even if both halves show the same deck.
    MiniLab3.loopStep[idx] = (MiniLab3.loopStep[idx] + 1) % MiniLab3.leftPadIds.length;
    for (var s = 0; s < sides.length; s++) {
        MiniLab3.renderLoopRunner(idx, MiniLab3.halfPadIds(sides[s]));
    }
};

MiniLab3.triggerDownbeatAccent = function(deck) {
    var idx = deck - 1;
    MiniLab3.accent[idx] = true;
    if (MiniLab3.accentTimer[idx] !== null) {
        engine.stopTimer(MiniLab3.accentTimer[idx]);
    }
    MiniLab3.accentTimer[idx] = engine.beginTimer(MiniLab3.downbeatAccentMs, function() {
        MiniLab3.accent[idx] = false;
        MiniLab3.accentTimer[idx] = null;
    }, true);
};

MiniLab3.setHalvesBaseGlow = function() {
    MiniLab3.applyHalfDim("L");
    MiniLab3.applyHalfDim("R");
};

// Repaint every half currently showing this deck.
MiniLab3.applyDeckToHalves = function(deck) {
    var sides = MiniLab3.sidesShowingDeck(deck);
    for (var s = 0; s < sides.length; s++) {
        MiniLab3.applyHalfDim(sides[s]);
    }
};

MiniLab3.applyHalfDim = function(side) {
    var color = MiniLab3.getDeckColor(MiniLab3.halfDeck(side));
    var dim = MiniLab3.scaleColor(color, MiniLab3.deckPulseDimFactor);
    MiniLab3.setPadsGroupColor(MiniLab3.halfPadIds(side), dim[0], dim[1], dim[2]);
};

MiniLab3.getDeckColor = function(deck) {
    var idx = deck - 1;
    return MiniLab3.loopActive[idx] ? MiniLab3.deckLoopColors[idx] : MiniLab3.deckBaseColors[idx];
};

MiniLab3.renderLoopRunner = function(idx, padIds) {
    var color = MiniLab3.loopActive[idx] ? MiniLab3.deckLoopColors[idx] : MiniLab3.deckBaseColors[idx];
    var dim = MiniLab3.scaleColor(color, MiniLab3.deckPulseDimFactor);
    var step = MiniLab3.loopStep[idx] % padIds.length;

    for (var i = 0; i < padIds.length; i++) {
        var c = (i === step) ? color : dim;
        MiniLab3.setPadsGroupColor([padIds[i]], c[0], c[1], c[2]);
    }
};

MiniLab3.renderVuFrame = function() {
    for (var deck = 1; deck <= 4; deck++) {
        if (MiniLab3.loopActive[deck - 1]) continue;
        var sides = MiniLab3.sidesShowingDeck(deck);
        for (var s = 0; s < sides.length; s++) {
            MiniLab3.renderDeckVu(deck - 1, MiniLab3.halfPadIds(sides[s]));
        }
    }
};

MiniLab3.renderDeckVu = function(idx, padIds) {
    var deck = idx + 1;
    var group = MiniLab3.groupFor(deck);
    if (!MiniLab3.isDeckActiveForLights(group)) {
        MiniLab3.setPadsGroupColor(padIds, 0x00, 0x00, 0x00);
        return;
    }
    if (engine.getValue(group, "play") <= 0) {
        var dimOnly = MiniLab3.scaleColor(MiniLab3.getDeckColor(deck), MiniLab3.deckPulseDimFactor);
        MiniLab3.setPadsGroupColor(padIds, dimOnly[0], dimOnly[1], dimOnly[2]);
        return;
    }

    var level = engine.getValue(group, "VuMeter");
    if (isNaN(level)) level = 0;
    level = Math.max(0, Math.min(1, level));

    var color = MiniLab3.getDeckColor(deck);
    var dim = MiniLab3.scaleColor(color, MiniLab3.deckPulseDimFactor);
    var active = MiniLab3.scaleColor(color, MiniLab3.accent[idx] ? 1.15 : 0.85);
    var activeCount = Math.max(1, Math.round(level * padIds.length));

    for (var i = 0; i < padIds.length; i++) {
        var c = (i < activeCount) ? active : dim;
        MiniLab3.setPadsGroupColor([padIds[i]], c[0], c[1], c[2]);
    }
};

MiniLab3.isDeckActiveForLights = function(group) {
    var loaded = engine.getValue(group, "track_loaded") > 0;
    if (!loaded) return false;
    var pos = engine.getValue(group, "playposition");
    if (isNaN(pos)) return true;
    return pos < MiniLab3.trackEndPosition;
};

MiniLab3.scaleColor = function(color, factor) {
    return [
        Math.max(1, Math.min(0x7F, Math.floor(color[0] * factor))),
        Math.max(1, Math.min(0x7F, Math.floor(color[1] * factor))),
        Math.max(1, Math.min(0x7F, Math.floor(color[2] * factor)))
    ];
};

MiniLab3.getLiveHalfLine = function(side) {
    var deck = MiniLab3.halfDeck(side);
    var group = MiniLab3.groupFor(deck);
    // No L:/R: prefix: line 1 is LEFT, line 2 is RIGHT by position.
    // '*' marks the focus half.
    var label = (side === MiniLab3.loadHalf ? "*" : "") + "D" + deck;
    return MiniLab3.getDeckDisplayState(group, label);
};

MiniLab3.halfLine = function(side, now) {
    var deck = MiniLab3.halfDeck(side);
    var idx = deck - 1;
    if (MiniLab3.overlayLine[idx] !== null && now < MiniLab3.overlayUntil[idx]) {
        return MiniLab3.overlayLine[idx];
    }
    return MiniLab3.getLiveHalfLine(side);
};

MiniLab3.updateDisplay = function() {
    if (!MiniLab3.displayEnabled) return;
    var now = Date.now();
    var sys = (MiniLab3.sysLine1 !== null && now < MiniLab3.sysUntil);
    var l1 = sys ? MiniLab3.sysLine1 : MiniLab3.halfLine("L", now);
    var l2 = sys ? MiniLab3.sysLine2 : MiniLab3.halfLine("R", now);
    MiniLab3.showDisplayText(l1, l2);
};

// System overlay (assign/load feedback). ms <= 0 keeps it until cleared.
MiniLab3.showSysOverlay = function(line1, line2, ms) {
    if (!MiniLab3.displayEnabled) return;
    MiniLab3.sysLine1 = line1;
    MiniLab3.sysLine2 = line2;
    MiniLab3.sysUntil = (ms && ms > 0) ? Date.now() + ms : Number.MAX_VALUE;
    MiniLab3.showDisplayText(line1, line2);
};

MiniLab3.clearSysOverlay = function() {
    MiniLab3.sysLine1 = null;
    MiniLab3.sysLine2 = null;
    MiniLab3.sysUntil = 0;
};

MiniLab3.showDeckOverlayFromNormalized = function(deck, label, value, unit) {
    var percent = Math.max(0, Math.min(100, Math.round(value * 100)));
    MiniLab3.showDeckOverlay(deck, label, percent + unit);
};

MiniLab3.showDeckOverlayScaled = function(deck, label, value, maxPercent, unit) {
    var percent = Math.max(0, Math.min(maxPercent, Math.round(value * 100)));
    MiniLab3.showDeckOverlay(deck, label, percent + unit);
};

MiniLab3.showRateOverlay = function(deck, rateValue) {
    var group = MiniLab3.groupFor(deck);
    var bpm = engine.getValue(group, "bpm");
    var bpmText = (bpm > 0) ? bpm.toFixed(1) : "--.-";
    var pctText = (rateValue >= 0 ? "+" : "") + (rateValue * 100).toFixed(1) + "%";
    MiniLab3.showDeckOverlay(deck, "RATE", bpmText + " " + pctText);
};

MiniLab3.showDeckOverlay = function(deck, label, valueText) {
    if (!MiniLab3.displayEnabled) return;
    var now = Date.now();
    var idx = deck - 1;
    var line = "D" + deck + " " + label + " " + valueText;
    MiniLab3.overlayLine[idx] = line;
    MiniLab3.overlayUntil[idx] = now + MiniLab3.displayOverlayMs;
    // Do not clobber an active system (assign/load) overlay; the 500 ms
    // timer repaints deck overlays once it clears.
    if (MiniLab3.sysLine1 !== null && now < MiniLab3.sysUntil) return;
    MiniLab3.showDisplayText(MiniLab3.halfLine("L", now), MiniLab3.halfLine("R", now));
};

MiniLab3.getDeckDisplayState = function(group, label) {
    var loaded = engine.getValue(group, "track_loaded") > 0;
    if (!loaded) {
        return label + " -- EMPTY --";
    }

    var playing = engine.getValue(group, "play") > 0;
    var bpm = engine.getValue(group, "bpm");
    var loopOn = engine.getValue(group, "loop_enabled") > 0;
    var pos = engine.getValue(group, "playposition");
    if (isNaN(pos)) pos = 0;
    var remainPct = Math.max(0, Math.min(100, Math.round((1 - pos) * 100)));
    var bpmText = (bpm > 0) ? bpm.toFixed(1) : "--.-";
    return label + " " + (playing ? ">" : "||") + " " + bpmText + " " + (loopOn ? "L" : "-") + " " + remainPct + "%";
};

MiniLab3.setPadsGroupColor = function(padIds, r, g, b) {
    // LED gate: while Shift is held our SysEx stays silent so the native
    // Arturia pad colors show through; release repaints via shiftButton.
    if (MiniLab3.shiftHeld) return;
    for (var i = 0; i < padIds.length; i++) {
        var msg = [
            0xF0, 0x00, 0x20, 0x6B, 0x7F, 0x42,
            0x02, MiniLab3.padLedMode, 0x16,
            padIds[i], r, g, b,
            0xF7
        ];
        midi.sendSysexMsg(msg, msg.length);
    }
};

MiniLab3.sendDisplayInit = function() {
    var initMsg = [
        0xF0, 0x00, 0x20, 0x6B, 0x7F, 0x42,
        0x02, 0x02, 0x40, 0x6A, 0x21,
        0xF7
    ];
    midi.sendSysexMsg(initMsg, initMsg.length);
};

MiniLab3.showDisplayText = function(line1, line2) {
    if (!MiniLab3.displayEnabled) return;
    // Throttle: skip duplicate frames (periodic timer + overlay calls).
    if (line1 === MiniLab3.lastDisplayL1 && line2 === MiniLab3.lastDisplayL2) return;
    MiniLab3.lastDisplayL1 = line1;
    MiniLab3.lastDisplayL2 = line2;

    if (!MiniLab3.displayInitOnStartOnly) {
        MiniLab3.sendDisplayInit();
    }

    var line1Pad = new Array((MiniLab3.displayLine1LeftPad || 0) + 1).join(" ");
    var l1 = MiniLab3.asciiBytes(line1Pad + (line1 || ""));
    var l2 = MiniLab3.asciiBytes(line2 || "");
    var modes = (MiniLab3.displayModes && MiniLab3.displayModes.length > 0)
        ? MiniLab3.displayModes
        : [0x02];
    for (var i = 0; i < modes.length; i++) {
        var msg = [
            0xF0, 0x00, 0x20, 0x6B, 0x7F, 0x42,
            0x04, modes[i], 0x60,
            MiniLab3.displayRow1Id
        ].concat(l1).concat([
            0x00,
            MiniLab3.displayRow2Id
        ]).concat(l2).concat([
            0x00,
            0xF7
        ]);
        midi.sendSysexMsg(msg, msg.length);
    }
};

MiniLab3.asciiBytes = function(text) {
    var bytes = [];
    for (var i = 0; i < text.length; i++) {
        var code = text.charCodeAt(i);
        if (code < 0x20 || code > 0x7E) {
            code = 0x20;
        }
        bytes.push(code);
    }
    return bytes;
};

// Shift button: tracks hold state; release repaints our pad colors
// (they were gated while held so native Arturia colors showed through).
// value 127 = held, 0 = released.
MiniLab3.shiftButton = function(channel, control, value, status, group) {
    var held = value > 0;
    if (held === MiniLab3.shiftHeld) return;
    MiniLab3.shiftHeld = held;
    if (!held) {
        MiniLab3.setHalvesBaseGlow();
    }
    print("[Shift] " + (held ? "held" : "released"));
};

// Encoder: scroll library
MiniLab3.libraryEncoder = function(channel, control, value, status, group) {
    // 64 = neutral/center, ignore return
    if (value === 64) return;

    // [Library]MoveVertical expects relative values:
    //  > 64 = down (next track/folder)
    //  < 64 = up (previous track/folder)
    var direction = (value > 64) ? 1 : -1;
    engine.setValue("[Library]", "MoveVertical", direction);
};

// Encoder button: single loads selected track into the load-focus half,
// double click switches library focus (Sidebar <-> Tracks).
// Shift+push flips the load focus instead of loading.
MiniLab3.libraryEncoderPush = function(channel, control, value, status, group) {
    if (value > 0) { // press
        if (MiniLab3.shiftHeld) {
            // Shift+push: flip load focus, never load, cancel pending click.
            if (MiniLab3.btnState.clickTimer !== null) {
                engine.stopTimer(MiniLab3.btnState.clickTimer);
                MiniLab3.btnState.clickTimer = null;
            }
            MiniLab3.toggleLoadHalf();
            return;
        }
        // If timer still alive -> double click
        if (MiniLab3.btnState.clickTimer !== null) {
            engine.stopTimer(MiniLab3.btnState.clickTimer);
            MiniLab3.btnState.clickTimer = null;
            MiniLab3.btnState.lastPress = 0;

            print("[Encoder] Double Click -> Switch Focus (Sidebar <-> Tracks)");
            engine.setValue("[Library]", "MoveFocusForward", 1);
        } else {
            // First click: start waiting timer
            MiniLab3.btnState.lastPress = Date.now();
            MiniLab3.btnState.clickTimer = engine.beginTimer(MiniLab3.doubleClickDelay, function() {
                print("[Encoder] Single Click -> Load selected into load-focus half");
                MiniLab3.loadSelectedToHalf(MiniLab3.loadHalf);
                MiniLab3.btnState.clickTimer = null;
            }, true); // oneShot = true
        }
    }
    // Release (value == 0) needs no handling, timer fires by itself
};
