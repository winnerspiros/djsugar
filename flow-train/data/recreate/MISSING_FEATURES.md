
## Found by the DJ action decoder (flow-train/actions/act.py, TrR1cND pilot)
A1. The flow_sim score has no lane for gate/trans, flanger, phaser, brake, backspin, tape stop, scratch, beat-fx
    roll, sampler/pad triggers or crossfader. The engine has all of them (cmd.Brake, cmd.Scratch, fx.gate,
    fx.flanger, fx.roll, fx.backspin, cmd.Pad, cmd.Crossfader), but a decoded action log cannot be rendered,
    so these actions can't be checked by synthesis. Needed: per-layer curves `gate`, `flanger`, `phaser`, plus
    events `brake{beats}`, `backspin{beats}`, `scratch{curve of song time}`, and `samples[]`.
A2. Echo and reverb lanes take only a send amount. Echo time (beats), feedback and reverb decay are fixed, so the
    decoder cannot fit "1/2-beat echo with long feedback" vs "3/4-beat echo" on the real set. Needed: `echo_time`,
    `echo_feedback` and `reverb_decay` curves mapped to fx.echo Time/Feedback and fx.reverb Decay.
A3. The renderer can't render an effect tail on its own. A deck whose segment ended stops feeding the unit; the
    echo-out decoder keeps the send open for 2 beats before the stop. Needed: an `echo_out` event that runs
    fx.echo_out (send closes, tail rings) the way the app's Echo Out button does.
A4. Stem mute is modelled only as a missing segment on a stem layer. Needed: a `stem_level` curve per layer (cmd.StemLevel)
    so a partial stem dip (-6 dB vocal under a chant) can be replayed. Today it renders as either on or off.
A5. Loop rolls shorter than about 2 s are invisible to the layer decoder (4 s blocks, 2 s hop), so the action
    decoder only sees rolls that the time map already contains. A per-beat time-map refinement pass is needed
    (a decoder gap, not an engine one).
A6. Live scratch and baby scratch have no detector: the score's song-to-mix map is monotonic per segment. The
    unexplained-burst list (residual bursts of 0.15 s to 4 beats per stem) holds the candidates, and none are
    labelled.
A7. Key shift per layer is fixed for the whole layer (`pitch`). Pitch bends and nudges over time (cmd.Nudge,
    cmd.Key moves) need a `pitch` curve.
