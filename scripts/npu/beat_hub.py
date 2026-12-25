"""Compiles Beat This!'s small model (`beat-this-small.onnx`) for one 30 s chunk (1500 mel frames) for each Snapdragon
NPU generation on Qualcomm AI Hub, checks its answer on a real phone against ONNX Runtime on this machine (logits and
the beats picked from them), and keeps the ones that agree in dist/npu-<hexagon>/ as `beatthis.onnx` + `beatthis.bin`.

Usage: beat_hub.py <beat-this-small.onnx> <beat-this-mel.onnx> <song> [devices...]; needs ffmpeg and qai-hub.
"""

import os
import subprocess
import sys
import tempfile

import numpy as np
import onnx
import onnxruntime as ort
import qai_hub as hub

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from npu_hub_common import every_npu, keep  # noqa: E402

MODEL, MEL, SONG = sys.argv[1:4]
DEVICES = [hub.Device(d) for d in sys.argv[4:]] or every_npu()
if os.environ.get("ONLY"):
    DEVICES = [d for d in DEVICES if f"hexagon:{os.environ['ONLY']}" in d.attributes]
RATE, FRAMES, MELS = 22050, 1500, 128
# The HTP compiler at its default level 3 runs past AI Hub's time limit on this model; this level finishes.
OPTIONS = "--target_runtime precompiled_qnn_onnx --qnn_options default_graph_htp_optimizations=O=1 --qairt_version 2.53"


def fixed(path):
    """The model with its input fixed to one chunk and every shape computation folded away, as the HTP wants."""
    m = onnx.load(path)
    for x in m.graph.input:
        for d, v in zip(x.type.tensor_type.shape.dim, (1, FRAMES, MELS)):
            d.dim_value = v
    for x in m.graph.output:
        for d, v in zip(x.type.tensor_type.shape.dim, (1, FRAMES)):
            d.dim_value = v
    tmp = tempfile.mkdtemp()
    src, out = os.path.join(tmp, "in.onnx"), os.path.join(tmp, "beatthis.onnx")
    onnx.save(m, src)
    o = ort.SessionOptions()
    o.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_BASIC
    o.optimized_model_filepath = out
    ort.InferenceSession(src, o, providers=["CPUExecutionProvider"])
    return out


def chunks():
    """Three 30 s chunks of SONG's mel spectrum, from 20, 80 and 140 s, as the app's CPU front end makes it."""
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", SONG, "-f", "f32le", "-ac", "1", "-ar", str(RATE), "-"],
                         capture_output=True, check=True).stdout
    pcm = np.frombuffer(raw, np.float32)[None]
    mel = ort.InferenceSession(MEL).run(None, {"audio_pcm": pcm})[0]
    starts = [s * 50 for s in (20, 80, 140) if mel.shape[1] >= s * 50 + FRAMES]
    return [np.ascontiguousarray(mel[:, s:s + FRAMES]) for s in starts]


def peaks(logits):
    """Frames the crate picks as beats: positive, and the largest within 3 frames either side."""
    pad = np.pad(logits, 3, constant_values=-np.inf)
    top = np.max(np.stack([pad[k:k + len(logits)] for k in range(7)]), 0)
    return set(np.flatnonzero((logits > 0) & (logits >= top)))


def near(a, b):
    """Whether every beat of each set has one of the other within a frame."""
    return all(any(abs(x - y) <= 1 for y in b) for x in a) and all(any(abs(x - y) <= 1 for y in a) for x in b)


model = fixed(MODEL)
xs = chunks()
cpu = ort.InferenceSession(model)
wants = [cpu.run(None, {"spectrogram": x}) for x in xs]
jobs = []
for d in DEVICES:
    try:
        c = hub.submit_compile_job(model, device=d, input_specs={"spectrogram": (1, FRAMES, MELS)},
                                   options=OPTIONS, name="beat this small")
        print(f"{d.name}: compile job {c.job_id}", flush=True)
        jobs.append((d, c))
    except Exception as e:  # noqa: BLE001 - reported and the next device tried
        print(f"{d.name}: compile submit failed: {e}")

for d, c in jobs:
    label = f"beats on {d.name}"
    try:
        target = c.get_target_model()
        if target is None:
            print(f"{label}: compile {c.job_id} failed: {c.get_status().message}")
            continue
        hexagon = next(a for a in d.attributes if a.startswith("hexagon:"))[8:]
        system = next(a for a in d.attributes if a.startswith("os:"))[3:]
        run = hub.submit_inference_job(target, device=d, inputs={"spectrogram": xs}, profile=True,
                                       name=f"profile {label}")
        print(f"{label}: inference job {run.job_id}", flush=True)
        out = run.download_output_data()
        if out is None:
            raise RuntimeError(f"ran nothing: {run.get_status().message}")
        # Outputs come back renamed output_<k> in the source's order (beat, downbeat), but the dict is not in k order.
        gots = [out[n] for n in sorted(out, key=lambda n: int(n.rsplit("_", 1)[1]))]
        worst, agree = 1e9, True
        for k, want in enumerate(wants):
            for o in range(2):
                got = np.asarray(gots[o][k], np.float32).reshape(want[o].shape)
                err = np.sum((got - want[o]) ** 2)
                worst = min(worst, 10 * np.log10(np.sum(want[o] ** 2) / max(err, 1e-20)))
                agree &= near(peaks(want[o][0]), peaks(got[0]))
        s = run.download_profile()["execution_summary"]
        print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms a chunk, logits {worst:.1f} dB over the "
              f"error, beats {'agree' if agree else 'DISAGREE'} within a frame", flush=True)
        if worst > 30 and agree and system == "android":
            keep(target, "beatthis", hexagon)
            print(f"kept dist/npu-{hexagon}/beatthis.onnx", flush=True)
    except Exception as e:  # noqa: BLE001
        print(f"{label}: failed: {e}")
