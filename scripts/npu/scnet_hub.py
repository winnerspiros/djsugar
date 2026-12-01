"""Compiles SCNet's network (all between the app's own STFT and inverse STFT) for Snapdragon NPUs on Qualcomm AI Hub,
checks it against the model on each and keeps it in dist/npu-<hexagon>/scnet.onnx with scnet.bin.

Takes one 11 s piece, the app's: [1][bins][frames][4] normalised spectrogram in, [1][bins][frames][16] out, as the
app's CPU port lays them out. The FFTs along time inside the network become products with fixed DFT matrices,
which the NPU runs and which have the same result.
"""

import math
import os
import sys
import types
import urllib.request

import numpy as np
import qai_hub as hub
import torch
from safetensors.torch import load_file

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from npu_hub_common import every_npu, keep  # noqa: E402

CODE = "https://raw.githubusercontent.com/starrytong/SCNet/main/scnet"
WEIGHTS = "https://github.com/winnerspiros/djsugar/releases/download/npu/scnet-source.safetensors"
BINS, HOP, SEGMENT = 2049, 1024, 11 * 44100

pkg = types.ModuleType("scnet")
pkg.__path__ = []
sys.modules["scnet"] = pkg
for name in ("separation", "SCNet"):
    source = urllib.request.urlopen(f"{CODE}/{name}.py").read().decode()
    module = types.ModuleType(f"scnet.{name}")
    sys.modules[f"scnet.{name}"] = module
    exec(compile(source, name, "exec"), module.__dict__)  # noqa: S102 - the authors' MIT code, pinned by its URL
model = sys.modules["scnet.SCNet"].SCNet()
urllib.request.urlretrieve(WEIGHTS, "scnet.safetensors")
model.load_state_dict(load_file("scnet.safetensors"))
model.eval()


def frames(samples):
    """STFT frames of a piece, as the model pads it."""
    pad = HOP - samples % HOP
    if (samples + pad) // HOP % 2 == 0:
        pad += HOP
    return (samples + pad) // HOP + 1


T = frames(SEGMENT)


class Dft(torch.nn.Module):
    """torch.fft.rfft / irfft along the last axis, orthonormal, of length `n`, as products."""

    def __init__(self, n, inverse):
        super().__init__()
        self.inverse = inverse
        k = torch.arange(n // 2 + 1, dtype=torch.float64)[:, None]
        t = torch.arange(n, dtype=torch.float64)[None]
        angle = 2 * math.pi * k * t / n
        scale = 1 / math.sqrt(n)
        if inverse:
            w = torch.full((n // 2 + 1, 1), 2.0, dtype=torch.float64)
            w[0] = 1
            w[-1] = 1
            self.register_buffer("re", (w * torch.cos(angle) * scale).float())
            self.register_buffer("im", (-w * torch.sin(angle) * scale).float())
        else:
            self.register_buffer("re", (torch.cos(angle) * scale).T.float().contiguous())
            self.register_buffer("im", (-torch.sin(angle) * scale).T.float().contiguous())

    def forward(self, x):
        if self.inverse:
            half = x.shape[1] // 2
            return x[:, :half] @ self.re + x[:, half:] @ self.im
        return torch.cat([x @ self.re, x @ self.im], dim=1)


class Core(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m
        net = m.separation_net
        for i, fc in enumerate(net.feature_conversion):
            net.feature_conversion[i] = Dft(T, fc.inverse)

    def forward(self, spec):
        m = self.m
        x = spec.permute(0, 3, 1, 2)
        skips = []
        for sd in m.encoder:
            x, skip, lengths, original = sd(x)
            skips.append((skip, lengths, original))
        x = m.separation_net(x)
        for fusion, su in m.decoder:
            skip, lengths, original = skips.pop()
            x = su(fusion(x, skip), lengths, original)
        return x.permute(0, 2, 3, 1)


core = Core(model).eval()
x = torch.randn(1, BINS, T, 4)
with torch.no_grad():
    want = core(x).numpy()
    traced = torch.jit.trace(core, x, strict=False)
spec = {"spec": (1, BINS, T, 4)}
devices = [hub.Device(d) for d in sys.argv[1:]] or every_npu()
jobs = [(d, hub.submit_compile_job(traced, device=d, input_specs=spec,
                                   options="--target_runtime precompiled_qnn_onnx", name="scnet")) for d in devices]
for d, c in jobs:
    label = f"scnet on {d.name}"
    try:
        target = c.get_target_model()
        if target is None:
            print(f"{label}: compile failed: {c.get_status().message}")
            continue
        run = hub.submit_inference_job(target, device=d, inputs={"spec": [x.numpy()]}, profile=True,
                                       name=f"profile {label}")
        out = run.download_output_data()
        if out is None:
            raise RuntimeError(f"ran nothing: {run.get_status().message}")
        got = np.asarray(next(iter(out.values()))[0]).reshape(want.shape)
        err = float(np.abs(got - want).max() / (np.abs(want).max() + 1e-9))
        s = run.download_profile()["execution_summary"]
        print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms an 11 s piece, worst error {err:.2e}")
        hexagon = next(a for a in d.attributes if a.startswith("hexagon:"))[8:]
        if err < 0.05 and "os:android" in d.attributes:
            keep(target, "scnet", hexagon)
    except Exception as e:  # noqa: BLE001 - reported, the other devices still tried
        print(f"{label}: failed: {e}")
