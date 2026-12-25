"""Compiles DJ Sugar's own lyrics aligner (xlsr6fe128b, a CTC model over 28 letters reading 10 s of 16 kHz sound) for
each Snapdragon NPU generation on Qualcomm AI Hub in half floats, checks its answer on a real phone against ONNX Runtime
on this machine (log-chances and the letter each frame picks), and keeps the ones that agree in dist/npu-<hexagon>/ as
`ctc.onnx` + `ctc.bin`.

Usage: ctc_hub.py <aligner_10s.fp32.onnx> <sound file> [devices...]; needs ffmpeg and qai-hub.
"""

import os
import subprocess
import sys

import numpy as np
import onnxruntime as ort
import qai_hub as hub

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from npu_hub_common import every_npu, keep  # noqa: E402

MODEL, SOUND = sys.argv[1:3]
DEVICES = [hub.Device(d) for d in sys.argv[3:]] or [d for d in every_npu() if "os:android" in d.attributes]
if os.environ.get("ONLY"):
    DEVICES = [d for d in DEVICES if f"hexagon:{os.environ['ONLY']}" in d.attributes]
RATE, WINDOW = 16000, 160000
OPTIONS = "--target_runtime precompiled_qnn_onnx --quantize_full_type float16 --qairt_version 2.53"


def windows():
    """Two 10 s windows of SOUND, normalised over the whole of it as the app does."""
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", SOUND, "-f", "f32le", "-ac", "1", "-ar", str(RATE), "-"],
                         capture_output=True, check=True).stdout
    y = np.frombuffer(raw, np.float32)
    y = (y - y.mean()) / (y.std() + 1e-5)
    y = np.pad(y, (0, max(0, 2 * WINDOW - len(y))))
    return [np.ascontiguousarray(y[None, k * WINDOW:(k + 1) * WINDOW]) for k in range(2)]


xs = windows()
cpu = ort.InferenceSession(MODEL)
wants = [cpu.run(None, {"audio": x})[0] for x in xs]
jobs = []
for d in DEVICES:
    try:
        c = hub.submit_compile_job(MODEL, device=d, input_specs={"audio": (1, WINDOW)}, options=OPTIONS,
                                   name="ctc aligner")
        print(f"{d.name}: compile job {c.job_id}", flush=True)
        jobs.append((d, c))
    except Exception as e:  # noqa: BLE001
        print(f"{d.name}: not submitted: {e}", flush=True)
for d, c in jobs:
    hexagon = next(a for a in d.attributes if a.startswith("hexagon:"))[8:]
    target = c.get_target_model()
    if target is None:
        print(f"{d.name} {hexagon}: compile failed: {c.get_status().message}", flush=True)
        continue
    p = hub.submit_profile_job(target, device=d, name="ctc aligner")
    i = hub.submit_inference_job(target, device=d, inputs={"audio": xs}, name="ctc aligner")
    got = i.download_output_data()
    if got is None:
        print(f"{d.name} {hexagon}: inference failed: {i.get_status().message}", flush=True)
        continue
    outs = list(got.values())[0]
    agree = np.mean([np.mean(o.reshape(w.shape).argmax(-1) == w.argmax(-1)) for o, w in zip(outs, wants)])
    worst = max(float(np.max(np.abs(o.reshape(w.shape) - w))) for o, w in zip(outs, wants))
    cos = min(float(np.dot(o.ravel(), w.ravel()) / (np.linalg.norm(o) * np.linalg.norm(w)))
              for o, w in zip(outs, wants))
    prof = p.download_profile()
    ms = prof["execution_summary"]["estimated_inference_time"] / 1000
    print(f"{d.name} {hexagon}: {ms:.1f} ms a window, frames agree {agree:.4f}, worst {worst:.3f}, cosine {cos:.6f}",
          flush=True)
    if agree >= 0.98:
        keep(target, "ctc", hexagon)
        print(f"{hexagon}: kept", flush=True)
