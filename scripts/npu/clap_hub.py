"""Flow's song embedding for every Snapdragon NPU: LAION-CLAP's audio encoder (HTSAT-base, the music checkpoint,
CC0) with its mel front in the graph, so it takes 10 s of 48 kHz mono and gives the 512 numbers of the song's sound.
Compiled on Qualcomm AI Hub (~/.qai_hub/client.ini) for each Hexagon generation, checked on the device against the
CPU, kept as dist/npu-<hexagon>/clap_audio.onnx for publish.py; dist/embed/clap_audio.onnx is the CPU's part
(convert with rten-convert to clap_audio.rten). Needs: pip install laion_clap qai_hub onnx onnxruntime torch.
"""

import os
import subprocess
import sys
import urllib.request

# CI's NPU job installs only what the other parts need.
subprocess.run([sys.executable, "-m", "pip", "install", "-q", "laion_clap", "onnxruntime", "numpy"], check=False)

import numpy as np
import onnxruntime as ort
import qai_hub as hub
import torch

from npu_hub_common import every_npu, keep

WEIGHTS = "https://huggingface.co/lukewys/laion_clap/resolve/main/music_audioset_epoch_15_esc_90.14.pt"
RATE, SECONDS = 48_000, 10
SAMPLES = RATE * SECONDS
OPTIONS = "--target_runtime qnn_context_binary --compute_unit npu"


class Audio(torch.nn.Module):
    """The audio branch and its projection, unit length out, as the app's [`perceive`] expects."""

    def __init__(self, clap):
        super().__init__()
        self.clap = clap

    def forward(self, wave):
        return self.clap.get_audio_embedding([{"waveform": wave[0]}])


def model():
    import laion_clap

    os.makedirs("dist/embed", exist_ok=True)
    ckpt = "dist/embed/clap_music.pt"
    if not os.path.exists(ckpt):
        urllib.request.urlretrieve(WEIGHTS, ckpt)
    clap = laion_clap.CLAP_Module(enable_fusion=False, amodel="HTSAT-base")
    clap.load_ckpt(ckpt)
    clap.eval()
    path = "dist/embed/clap_audio.onnx"
    wave = torch.zeros(1, SAMPLES)
    torch.onnx.export(Audio(clap.model), (wave,), path, input_names=["wave"], output_names=["embedding"],
                      opset_version=17, dynamo=False)
    return path


def windows():
    """A few seconds of noise and tones: the device's answers are compared with the CPU's on them."""
    t = np.arange(SAMPLES, dtype=np.float32) / RATE
    rng = np.random.default_rng(0)
    return [np.sin(2 * np.pi * 220 * t)[None].astype(np.float32) * 0.3,
            rng.standard_normal((1, SAMPLES)).astype(np.float32) * 0.1]


path = model()
xs = windows()
cpu = ort.InferenceSession(path)
wants = [cpu.run(None, {"wave": x})[0] for x in xs]
jobs = []
for d in every_npu():
    try:
        c = hub.submit_compile_job(path, device=d, input_specs={"wave": (1, SAMPLES)}, options=OPTIONS,
                                   name="clap audio")
        print(f"{d.name}: compile job {c.job_id}", flush=True)
        jobs.append((d, c))
    except Exception as e:  # noqa: BLE001 - reported and the next device tried
        print(f"{d.name}: compile submit failed: {e}")

for d, c in jobs:
    label = f"clap on {d.name}"
    try:
        target = c.get_target_model()
        if target is None:
            print(f"{label}: compile {c.job_id} failed: {c.get_status().message}")
            continue
        hexagon = next(a for a in d.attributes if a.startswith("hexagon:"))[8:]
        system = next(a for a in d.attributes if a.startswith("os:"))[3:]
        run = hub.submit_inference_job(target, device=d, inputs={"wave": xs}, profile=True, name=f"profile {label}")
        out = run.download_output_data()
        if out is None:
            raise RuntimeError(f"ran nothing: {run.get_status().message}")
        got = next(iter(out.values()))
        cos = min(float(np.dot(np.ravel(g), np.ravel(w)) / (np.linalg.norm(g) * np.linalg.norm(w) + 1e-9))
                  for g, w in zip(got, wants))
        s = run.download_profile()["execution_summary"]
        print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms a window, cosine {cos:.4f}", flush=True)
        if cos > 0.98 and system == "android":
            keep(target, "clap_audio", hexagon)
            print(f"kept dist/npu-{hexagon}/clap_audio.onnx", flush=True)
    except Exception as e:  # noqa: BLE001
        print(f"{label}: failed: {e}")
