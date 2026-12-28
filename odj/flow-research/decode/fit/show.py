import json, sys
for l in open(sys.argv[1]):
    r = json.loads(l)
    print(r['mix'], r['tr'], 'ov', r['overlap'], 'solo', r['solo'], 'echo', r['echo'], 'shift', r['shift_frames'])
    for j in range(len(r['decks']['A'])):
        s = f'{j:3d} res {r["resid"][j]:.2f} '
        for d in 'AB':
            c = r['decks'][d][j]
            s += ' | -- ' if c is None else f' | {d} f{c["fader_db"]:6.1f} L{c["low"]:4.0f} M{c["mid"]:4.0f} H{c["high"]:4.0f} F{c["filter"]:5.1f} c{c["conf"]:.2f} o{c["obs"]:.2f}'
        if len(sys.argv) > 2: s += ' ' + str(r['decks']['A'][j] and r['decks']['A'][j]['dev'])
        print(s)
