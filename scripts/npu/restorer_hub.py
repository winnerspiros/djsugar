"""Compiles Better sound's restoring model (the `restorer.rten` ONNX export: spec [1,4,512,512], keep [1,1,512,1])
for each Snapdragon NPU generation on Qualcomm AI Hub in float16, checks its answer on a real phone against ONNX
Runtime on this machine for pieces of a real song, and keeps the ones that agree in dist/npu-<hexagon>/ as
`restorer.onnx` + `restorer.bin`. With QDQ=<dir of a quantized QDQ export of it> that is compiled instead, as is
(float16 ran 325 ms a piece on v73, over the live budget; see restorer_mix.py for the mixed int8/int16 one).

Usage: restorer_hub.py <restorer.onnx> <song> [devices...]; needs ffmpeg and qai-hub.
"""

import os
import subprocess
import sys

import numpy as np
import onnxruntime as ort
import qai_hub as hub

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from npu_hub_common import every_npu, keep  # noqa: E402

MODEL, SONG = sys.argv[1:3]
DEVICES = [hub.Device(d) for d in sys.argv[3:]] or every_npu()
if os.environ.get("ONLY"):
    DEVICES = [d for d in DEVICES if f"hexagon:{os.environ['ONLY']}" in d.attributes]
RATE, FFT, HOP, FRAMES, BINS = 48000, 1024, 256, 512, 512
QDQ = os.environ.get("QDQ")
OPTIONS = "--target_runtime precompiled_qnn_onnx --qairt_version 2.53" + ("" if QDQ else " --quantize_full_type float16")
# The quantized one strays further from the float answer: its floor is the one it was scored at on real songs.
FLOOR = float(os.environ.get("FLOOR", 30))


def pieces():
    """Three pieces of SONG cut at 16 kHz, made as the app makes them (restore/net.rs): brought to 0.1 RMS, mid/side,
    centred transform, magnitudes raised to 1/3; the keep mask falls over 600 Hz to 0 at the cut. A quantized part
    is calibrated on that range, so raw spectra would clip it."""
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", SONG, "-af", "lowpass=f=16000", "-f", "f32le", "-ac", "2",
                          "-ar", str(RATE), "-"], capture_output=True, check=True).stdout
    x = np.frombuffer(raw, np.float32).reshape(-1, 2)
    win = np.hanning(FFT + 1)[:-1]
    f = np.arange(BINS) * RATE / FFT
    keep_ = (0.5 - 0.5 * np.cos(np.pi * np.clip((16000 - f) / 600, 0, 1))).astype(np.float32).reshape(1, 1, BINS, 1)
    n = (FRAMES - 1) * HOP
    out = []
    for s in (30, 90, 150):
        a = s * RATE
        if x.shape[0] < a + n:
            continue
        p = x[a:a + n].astype(np.float64)
        p = p * (0.1 / (np.sqrt(np.mean(p ** 2)) + 1e-5))
        chans = []
        for w in ((p[:, 0] + p[:, 1]) * 0.7071068, (p[:, 0] - p[:, 1]) * 0.7071068):
            w = np.pad(w, FFT // 2, mode="reflect")
            fr = np.stack([w[t * HOP:t * HOP + FFT] * win for t in range(FRAMES)], -1)
            z = np.fft.rfft(fr, axis=0)[:BINS]
            z = z * (np.abs(z) + 1e-7) ** (-2 / 3)
            chans += [z.real, z.imag]
        out.append((np.stack(chans)[None].astype(np.float32), keep_))
    return out


xs = pieces()
cpu = ort.InferenceSession(MODEL)
wants = [cpu.run(None, {"spec": s, "keep": k})[0] for s, k in xs]
jobs = []
for d in DEVICES:
    try:
        c = hub.submit_compile_job(QDQ or MODEL, device=d,
                                   input_specs=None if QDQ else {"spec": (1, 4, BINS, FRAMES), "keep": (1, 1, BINS, 1)},
                                   options=OPTIONS, name="restorer")
        print(f"{d.name}: compile job {c.job_id}", flush=True)
        jobs.append((d, c))
    except Exception as e:  # noqa: BLE001 - reported and the next device tried
        print(f"{d.name}: compile submit failed: {e}")

for d, c in jobs:
    label = f"restorer on {d.name}"
    try:
        target = c.get_target_model()
        if target is None:
            print(f"{label}: compile {c.job_id} failed: {c.get_status().message}")
            continue
        hexagon = next(a for a in d.attributes if a.startswith("hexagon:"))[8:]
        system = next(a for a in d.attributes if a.startswith("os:"))[3:]
        run = hub.submit_inference_job(target, device=d, inputs={"spec": [s for s, _ in xs], "keep": [k for _, k in xs]},
                                       profile=True, name=f"profile {label}")
        print(f"{label}: inference job {run.job_id}", flush=True)
        out = run.download_output_data()
        if out is None:
            raise RuntimeError(f"ran nothing: {run.get_status().message}")
        gots = out[next(iter(out))]
        worst = 1e9
        for want, got in zip(wants, gots):
            got = np.asarray(got, np.float32).reshape(want.shape)
            err = np.sum((got - want) ** 2)
            worst = min(worst, 10 * np.log10(np.sum(want ** 2) / max(err, 1e-20)))
        s = run.download_profile()["execution_summary"]
        print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms a piece, {worst:.1f} dB over the error",
              flush=True)
        if worst > FLOOR and system == "android":
            keep(target, "restorer", hexagon)
            print(f"kept dist/npu-{hexagon}/restorer.onnx", flush=True)
    except Exception as e:  # noqa: BLE001
        print(f"{label}: failed: {e}")
