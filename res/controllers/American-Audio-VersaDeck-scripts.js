var VersaDeck = {};

VersaDeck.init = function (id, debugging) {

    // Medidor izquierdo: Deck 1
    engine.makeConnection(
        "[Channel1]",
        "vu_meter",
        function (value) {
            VersaDeck.sendMeter(0xB0, 0x01, value);
        }
    );

    // Medidor derecho: Deck 2
    engine.makeConnection(
        "[Channel2]",
        "vu_meter",
        function (value) {
            VersaDeck.sendMeter(0xB2, 0x01, value);
        }
    );
};

VersaDeck.sendMeter = function (status, control, value) {

    // Conversión provisional a MIDI: 0–127
    var midiValue = Math.round(
        Math.max(0, Math.min(1, value)) * 127
    );

    midi.sendShortMsg(status, control, midiValue);
};

VersaDeck.shutdown = function () {
    // Apagar los medidores al cerrar el mapping
    midi.sendShortMsg(0xB0, 0x01, 0x00);
    midi.sendShortMsg(0xB2, 0x01, 0x00);
};