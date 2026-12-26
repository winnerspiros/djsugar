# Energy features over a whole DJ mix, streamed from ffmpeg at 8 kHz mono.
# usage: python -I energy_arc.py <audio_url> <mix_id> <out.json>
# Per 10 s frame: loudness (dB RMS), low-band share (<150 Hz), onset density, brightness (centroid).
import json, subprocess, sys
import numpy as np

src, mid, out = sys.argv[1:4]
SR, FR = 8000, 10 * 8000
cmd = ['ffmpeg', '-nostdin', '-v', 'error', '-i', src, '-vn', '-ac', '1', '-ar', str(SR), '-f', 's16le', '-']
p = subprocess.Popen(cmd, stdout=subprocess.PIPE)
N = 1024
win = np.hanning(N).astype(np.float32)
f = np.fft.rfftfreq(N, 1 / SR)
lowm = f < 150
rows = []
while True:
    raw = p.stdout.read(FR * 2)
    if len(raw) < FR:  # under half a frame
        break
    x = np.frombuffer(raw, np.int16).astype(np.float32) / 32768
    nf = (len(x) - N) // 512
    idx = np.arange(nf)[:, None] * 512 + np.arange(N)[None]
    S = np.abs(np.fft.rfft(x[idx] * win, axis=1)) ** 2
    tot = S.sum(1) + 1e-9
    rms = np.sqrt(np.mean(x ** 2)) + 1e-6
    lowshare = float(np.mean(S[:, lowm].sum(1) / tot))
    cent = float(np.mean((S * f).sum(1) / tot))
    flux = np.maximum(0, np.diff(np.log(S + 1e-9), axis=0)).mean(1)
    limit = np.median(flux) + 1.5 * flux.std()
    onsets = int(((flux[1:-1] > limit) & (flux[1:-1] >= flux[:-2]) & (flux[1:-1] >= flux[2:])).sum())
    rows.append([round(float(20 * np.log10(rms)), 2), round(lowshare, 4), onsets, round(cent, 1)])
p.wait()
json.dump({'id': mid, 'frame_s': 10, 'cols': ['db', 'low', 'onsets', 'centroid'], 'rows': rows}, open(out, 'w'))
print(mid, len(rows))
