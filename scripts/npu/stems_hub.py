"""Compiles the stems student (`student_w64_t129.onnx`: a 3 s piece of the mix's spectrum to 4 stems' masks) for each
Snapdragon NPU generation on Qualcomm AI Hub, checks its answer on a real phone against ONNX Runtime on this machine,
and keeps the ones that agree in dist/npu-<hexagon>/ as `stems.onnx` + `stems.bin`.

Usage: stems_hub.py <student.onnx> <song.wav|mp3> [devices...]; needs ffmpeg and a configured qai-hub.
"""

import os
import subprocess
import sys

import numpy as np
import onnxruntime as ort
import qai_hub as hub

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from npu_hub_common import every_npu, keep  # noqa: E402

MODEL, SONG = sys.argv[1], sys.argv[2]
DEVICES = [hub.Device(d) for d in sys.argv[3:]] or every_npu()
RATE, NFFT, HOP, BINS, FRAMES = 44100, 4096, 1024, 2048, 129


def spectrum(start):
    """The model's input for a 3 s piece of SONG from `start` s: L re, L im, R re, R im, scaled to unit spread."""
    n = HOP * (FRAMES - 1)
    raw = subprocess.run(["ffmpeg", "-v", "error", "-ss", str(start), "-i", SONG, "-f", "f32le", "-ac", "2", "-ar",
                          str(RATE), "-t", str(n / RATE + 1), "-"], capture_output=True, check=True).stdout
    x = np.frombuffer(raw, np.float32).reshape(-1, 2).T[:, :n]
    x = np.pad(x, ((0, 0), (NFFT // 2, NFFT // 2)), mode="reflect")
    win = np.hanning(NFFT + 1)[:-1].astype(np.float32)
    frames = np.stack([x[:, i * HOP:i * HOP + NFFT] * win for i in range(FRAMES)], -1)
    z = np.fft.rfft(frames, axis=1)[:, :BINS]
    cac = np.stack([z[0].real, z[0].imag, z[1].real, z[1].imag])[None].astype(np.float32)
    return cac / max(cac.std(), 1e-5)


x = spectrum(60.0)
want = ort.InferenceSession(MODEL).run(None, {"spec": x})[0]
jobs = []
for d in DEVICES:
    try:
        c = hub.submit_compile_job(MODEL, device=d, input_specs={"spec": x.shape},
                                   options="--target_runtime precompiled_qnn_onnx --qairt_version 2.53", name="stems student")
        jobs.append((d, c))
    except Exception as e:  # noqa: BLE001 - reported and the next device tried
        print(f"{d.name}: compile submit failed: {e}")

for d, c in jobs:
    label = f"stems on {d.name}"
    try:
        target = c.get_target_model()
        if target is None:
            print(f"{label}: compile failed: {c.get_status().message}")
            continue
        hexagon = next(a for a in d.attributes if a.startswith("hexagon:"))[8:]
        system = next(a for a in d.attributes if a.startswith("os:"))[3:]
        run = hub.submit_inference_job(target, device=d, inputs={"spec": [x]}, profile=True, name=f"profile {label}")
        out = run.download_output_data()
        if out is None:
            raise RuntimeError(f"ran nothing: {run.get_status().message}")
        got = np.asarray(next(iter(out.values()))[0]).reshape(want.shape)
        # Masks as heard: how far the NPU's are from the CPU's, in dB under them.
        snr = 10 * np.log10(np.sum(want**2) / max(np.sum((got - want) ** 2), 1e-20))
        s = run.download_profile()["execution_summary"]
        print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms, masks {snr:.1f} dB over the error",
              flush=True)
        if snr > 30 and system == "android":
            keep(target, "stems", hexagon)
    except Exception as e:  # noqa: BLE001
        print(f"{label}: failed: {e}")
