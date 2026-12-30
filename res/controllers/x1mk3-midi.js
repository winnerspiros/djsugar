// eslint-disable-next-line no-var
var TraktorX1MK3MIDI = {};

TraktorX1MK3MIDI.init = function (id, debugging) {
    console.log(id, debugging);
    console.log("INIT Traktor X1 MK3 MIDI MODE");
    // turn on all LEDs
    for (let i = 0; i <= 40; i++) {
        midi.sendShortMsg(0x90, i, 0x46);
    }
    for (let i = 0; i <= 40; i++) {
        midi.sendShortMsg(0x91, i, 0x46);
    }
}

TraktorX1MK3MIDI.Hotcue1 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 1);
}

TraktorX1MK3MIDI.Hotcue2 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 2);
}

TraktorX1MK3MIDI.Hotcue3 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 3);
}

TraktorX1MK3MIDI.Hotcue4 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 4);
}

TraktorX1MK3MIDI.Hotcue5 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 5);
}

TraktorX1MK3MIDI.Hotcue6 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 6);
}

TraktorX1MK3MIDI.Hotcue7 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 7);
}

TraktorX1MK3MIDI.Hotcue8 = function (channel, control, value, status, group) {
    TraktorX1MK3MIDI.Hotcue(group, 8);
}

TraktorX1MK3MIDI.AssignLeft = function (channel, control, value, status, group) {
    console.log(channel, control, value, status, group);
    TraktorX1MK3MIDI.ChainpresetSelector(group, -1);
}

TraktorX1MK3MIDI.AssignRight = function (channel, control, value, status, group) {
    console.log(channel, control, value, status, group);
    TraktorX1MK3MIDI.ChainpresetSelector(group, +1);
}

TraktorX1MK3MIDI.Hotcue = function (group, hotcue) {
    // get play cursor position
    let play_position = engine.getValue(group, "duration") * engine.getValue(group,"playposition");
    // get hotcue_X position
    let hotcue_pos = engine.getValue(group, `hotcue_${hotcue}_position`) / (engine.getValue(group,"track_samplerate") * 2);
    // is track playing
    let is_playing = engine.getValue(group, "play_indicator")
    // get hotcue type
    let hotcue_type = engine.getValue(group, `hotcue_${hotcue}_type`);
    // Hotcue set
    if (hotcue_type === 1){
        if (is_playing === 1) {
            engine.setValue(group, `hotcue_${hotcue}_gotoandplay`, 1);
        } else {
            engine.setValue(group, `hotcue_${hotcue}_gotoandstop`, 1);
        }
    // Saved Loop set
    } else if (hotcue_type === 4){
        if (play_position > hotcue_pos){
            engine.setValue(group,`hotcue_${hotcue}_activate`, 1);
        } else if (is_playing === 1) {
            engine.setValue(group,`hotcue_${hotcue}_gotoandloop`, 1);
        } else {
            engine.setValue(group,`hotcue_${hotcue}_gotoandstop`, 1);
        }
    // Invalid/Not Set
    } else {
        engine.setValue(group, `hotcue_${hotcue}_set`, 1);
    }
}

TraktorX1MK3MIDI.ChainpresetSelector = function (rack, value) {
    console.log(rack, value);
    engine.setValue(rack, `chain_preset_selector`, value);
}

TraktorX1MK3MIDI.LoopSize = function (channel, control, value, status, group){
    console.log(channel, control, value, status, group);
    if (value === 0x3F) {
        engine.setValue(group, `loop_halve`, 1);
    }
    else if (value === 0x41){
        engine.setValue(group, `loop_double`, 1);
    }
}

TraktorX1MK3MIDI.shutdown = function() {
    console.log("Shutdown Traktor X1 MK3 MIDI MODE");
//    turn off all LEDs
    for (let i = 0; i <= 40; i++) {
        midi.sendShortMsg(0x90, i, 0x00);
    }
    for (let i = 0; i <= 40; i++) {
        midi.sendShortMsg(0x91, i, 0x00);
    }
}