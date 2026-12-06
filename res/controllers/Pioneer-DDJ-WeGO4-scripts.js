function PioneerWeGO4() {}

/*
START PLAY:
    90 0B 7F
    9B 02 7F
PROGRESS PLAY:
    B6 28 (chan1) 
    B6 29 (chan1)
    exact sequence unknown as of yet
PAUSE PLAY:
    90 0B 00
    9B 02 00
PROGRESS PAUSE:
    B6 28 4C - 00 (fade out, presumably)

DECK 1
    cue 1 led on: 90 2E 7F
    cue 2 led on: 90 2F 7F
    cue 3 led on: 90 30 7F
    cue 4 led on: 90 31 7F
    sync LED on: 90 58 7F
    headphone LED on: 96 54 7F
    headphone LED off: 96 54 00

DECK 2
    cue 1 led on: 91 2E 7F
    cue 2 led on: 91 2F 7F
    cue 3 led on: 91 30 7F
    cue 4 led on: 91 31 7F
    sync LED on: 91 58 7F
    headphone LED on: 96 55 7F
*/

PioneerWeGO4.browseEncoder = new components.Encoder({
    previewSeekEnabled: false,
    onKnobEvent: function(rotateValue) {
        if (rotateValue !== 0) {
            if (this.previewSeekEnabled  && engine.getValue("[PreviewDeck1]", "play")) {
                var oldPos = engine.getValue("[PreviewDeck1]", "playposition");
                var newPos = Math.max(0, oldPos + (0.05 * rotateValue));
                engine.setValue("[PreviewDeck1]", "playposition", newPos);
            } else if (!this.previewSeekEnabled) {
                engine.setValue("[Playlist]", "SelectTrackKnob", rotateValue);
            }
        }
    },
    onButtonEvent: function() {
        if (engine.getValue("[PreviewDeck1]", "play")) {
            script.triggerControl("[PreviewDeck1]", "stop");
            this.previewSeekEnabled = false;
        } else {
            engine.setValue("[PreviewDeck1]", "LoadSelectedTrackAndPlay", 1);
            this.previewSeekEnabled = true;
        }
    },
    input: function(channel, control, value, status, _group) {
        switch (status) {
        case 0xB6:
            var rotateValue = value < 64 ? value : value - 128;
            //var rotateValue = (value === 127) ? -1 : ((value === 1) ? 1 : 0);
            this.onKnobEvent(rotateValue);
            break;
        case 0x96:
            this.onButtonEvent();
        }
    }
});

PioneerWeGO4.resetAllIndicators = function() {
    const MIDI_ZEROS = [
        [0x90, 0x0B],
        [0x91, 0x0B],
        [0x90, 0x50],
        [0x90, 0x51],
        [0x90, 0x14],
        [0x91, 0x14],
        [0x90, 0x0C],
        [0x91, 0x0C],
        [0x90, 0x58],
        [0x91, 0x58],
        [0x90, 0x2E],
        [0x90, 0x2F],
        [0x90, 0x30],
        [0x90, 0x31],
        [0x9B, 0x02],
        [0x9B, 0x03],
        [0x9B, 0x04],
        [0x9B, 0x05],
        [0x91, 0x2E],
        [0x91, 0x2F],
        [0x91, 0x30],
        [0x91, 0x31],
        [0x91, 0x50],
        [0x91, 0x51],
        [0x9B, 0x06],
        [0x9B, 0x07],
        [0x9B, 0x08],
        [0x9B, 0x09],
        [0x9B, 0x0C],
        [0x9B, 0x0D],
        [0xB6, 0x28],
        [0xB6, 0x29],
        [0x9B, 0x10],
        [0x9B, 0x11],
        [0x96, 0x54],
        [0x96, 0x55],
        [0x96, 0x5B],
        [0x94, 0x43],
        [0x94, 0x44],
        [0x94, 0x45],
    ]
    for (var i=0; i < MIDI_ZEROS.length; i++) {
        midi.sendShortMsg(MIDI_ZEROS[i][0], MIDI_ZEROS[i][1], 0x00)
    }
}

PioneerWeGO4.init = function(id) {
    PioneerWeGO4.resetAllIndicators()

    engine.makeConnection('[Channel1]', 'track_loaded', function (value, group, control) {
        midi.sendShortMsg(0x9B, 0x0C, 0x7E)
    })
    engine.makeConnection('[Channel2]', 'track_loaded', function (value, group, control) {
        midi.sendShortMsg(0x9B, 0x0D, 0x7E)
    })
    engine.makeConnection('[Channel1]', 'play_indicator', function (value, group, control) {
        midi.sendShortMsg(0x90, 0x0B, value === 1 ? 0x7F : 0x00)
        midi.sendShortMsg(0x9B, 0x02, value === 1 ? 0x7F : 0x00)
    })
    engine.makeConnection('[Channel2]', 'play_indicator', function (value, group, control) {
        midi.sendShortMsg(0x91, 0x0B, value === 1 ? 0x7F : 0x00)
        midi.sendShortMsg(0x9B, 0x03, value === 1 ? 0x7F : 0x00)
    })
    engine.makeConnection('[Channel1]', 'sync_enabled', function (value, group, control) {
        midi.sendShortMsg(0x90, 0x58, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel2]', 'sync_mode', function (value, group, control) {
        midi.sendShortMsg(0x91, 0x58, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel1]', 'pfl', function (value, group, control) {
        midi.sendShortMsg(0x96, 0x54, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel2]', 'pfl', function (value, group, control) {
        midi.sendShortMsg(0x96, 0x55, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel1]', 'hotcue_1_enabled', function (value, group, control) {
        midi.sendShortMsg(0x90, 0x2E, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel1]', 'hotcue_2_enabled', function (value, group, control) {
        midi.sendShortMsg(0x90, 0x2F, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel1]', 'hotcue_3_enabled', function (value, group, control) {
        midi.sendShortMsg(0x90, 0x30, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel1]', 'hotcue_4_enabled', function (value, group, control) {
        midi.sendShortMsg(0x90, 0x31, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel2]', 'hotcue_1_enabled', function (value, group, control) {
        midi.sendShortMsg(0x91, 0x2E, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel2]', 'hotcue_2_enabled', function (value, group, control) {
        midi.sendShortMsg(0x91, 0x2F, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel2]', 'hotcue_3_enabled', function (value, group, control) {
        midi.sendShortMsg(0x91, 0x30, value === 0 ? 0x00 : 0x7F)
    })
    engine.makeConnection('[Channel2]', 'hotcue_4_enabled', function (value, group, control) {
        midi.sendShortMsg(0x91, 0x31, value === 0 ? 0x00 : 0x7F)
    })
}
PioneerWeGO4.shutdown = function(id) {   // called when the MIDI device is closed
    PioneerWeGO4.resetAllIndicators()
}
// The button that enables/disables scratching
PioneerWeGO4.wheelTouch = function (channel, control, value, status, group) {
    var deckNumber = script.deckFromGroup(group);
    if (value === 0x7F) {
        var alpha = 1.0/8;
        var beta = alpha/32;
        engine.scratchEnable(deckNumber, 700, 33+1/3, alpha, beta);
    } else {    // If button up
        engine.scratchDisable(deckNumber);
    }
}

// The wheel that actually controls the scratching
PioneerWeGO4.wheelTurn = function (channel, control, value, status, group) {
    var newValue = value - 64;
    
    var deckNumber = script.deckFromGroup(group);
    if (engine.isScratching(deckNumber)) {
        engine.scratchTick(deckNumber, newValue); // Scratch!
    } else {
        engine.setValue(group, 'jog', newValue); // Pitch bend
    }
}
