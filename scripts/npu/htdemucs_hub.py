"""Exports HTDemucs (MIT, facebookresearch/demucs) without its STFT and compiles it for each Snapdragon NPU on AI Hub,
8-bit weights and 16-bit activations, calibrated on pieces of the songs given. A phone's answer is checked against
PyTorch's here; those that agree go to dist/npu-<hexagon>/ as `htdemucs.onnx` + `htdemucs.bin`.

Usage: htdemucs_hub.py <out dir> <song>... ; needs ffmpeg, demucs and a configured qai-hub.
"""

import math
import os
import subprocess
import sys

import numpy as np
import qai_hub as hub
import torch
from demucs.pretrained import get_model
from demucs.spec import spectro

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from npu_hub_common import every_npu, keep  # noqa: E402

OUT, SONGS = sys.argv[1], sys.argv[2:]
SEG = int(os.environ.get("SEG", 114688))  # 2.6 s: whole model fits the NPU (7.8 s does not)
RATE = 44100


class Core(torch.nn.Module):
    """HTDemucs from its normalised mix and spectrum to the stems' spectra and waveforms, scale restored."""

    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, mix, mag):
        m = self.m
        # The model's own forward, entered past its STFT: the code below is demucs 4.0 htdemucs.forward.
        B, C, Fq, T = mag.shape
        mean = mag.mean(dim=(1, 2, 3), keepdim=True)
        std = mag.std(dim=(1, 2, 3), keepdim=True)
        x = (mag - mean) / (1e-5 + std)
        meant = mix.mean(dim=(1, 2), keepdim=True)
        stdt = mix.std(dim=(1, 2), keepdim=True)
        xt = (mix - meant) / (1e-5 + stdt)
        saved, saved_t, lengths, lengths_t = [], [], [], []
        for idx, encode in enumerate(m.encoder):
            lengths.append(x.shape[-1])
            inject = None
            if idx < len(m.tencoder):
                lengths_t.append(xt.shape[-1])
                tenc = m.tencoder[idx]
                xt = tenc(xt)
                if not tenc.empty:
                    saved_t.append(xt)
                else:
                    inject = xt
            x = encode(x, inject)
            if idx == 0 and m.freq_emb is not None:
                frs = torch.arange(x.shape[-2], device=x.device)
                emb = m.freq_emb(frs).t()[None, :, :, None].expand_as(x)
                x = x + m.freq_emb_scale * emb
            saved.append(x)
        if m.crosstransformer:
            b, c, f, t = x.shape
            x = m.channel_upsampler(x.reshape(b, c, f * t)).reshape(b, -1, f, t)
            xt = m.channel_upsampler_t(xt)
            x, xt = m.crosstransformer(x, xt)
            x = m.channel_downsampler(x.reshape(b, -1, f * t)).reshape(b, c, f, t)
            xt = m.channel_downsampler_t(xt)
        for idx, decode in enumerate(m.decoder):
            skip = saved.pop(-1)
            x, pre = decode(x, skip, lengths.pop(-1))
            offset = m.depth - len(m.tdecoder)
            if idx >= offset:
                tdec = m.tdecoder[idx - offset]
                length_t = lengths_t.pop(-1)
                if tdec.empty:
                    xt, _ = tdec(pre[:, :, 0], None, length_t)
                else:
                    xt, _ = tdec(xt, saved_t.pop(-1), length_t)
        S = len(m.sources)
        x = x.view(B, S * C, Fq, T) * std + mean
        xt = xt.view(B, S * 2, -1) * stdt + meant
        return x, xt


class OneGroupNorm(torch.nn.Module):
    """GroupNorm(1, C) from plain means: the HTP's own GroupNorm over the frequency branch's 512-row batch came out
    as noise (S24, fp16: 4.8 dB at enc0), and one LayerNorm over the item flattened was a third of the time."""

    def __init__(self, g):
        super().__init__()
        self.g = g

    def forward(self, x):
        # Means taken axis by axis (each row alike, so the same), not over one long row the HTP walks serially.
        v = x.reshape(x.shape[0], x.shape[1], -1)
        # Sums, not means: means get fused back to a LayerNorm over two axes, which the HTP refuses.
        # Each axis scaled before it is summed, so half floats never overflow on the way.
        mean = lambda v: (v * (1.0 / v.shape[2])).sum(2, keepdim=True).mul(1.0 / v.shape[1]).sum(1, keepdim=True)
        d = v - mean(v)
        y = (d / torch.sqrt(mean(d * d) + self.g.eps)).reshape(x.shape)
        sh = [1, -1] + [1] * (x.dim() - 2)
        return y * self.g.weight.view(sh) + self.g.bias.view(sh)


class TiledConv1d(torch.nn.Module):
    """A Conv1d run on pieces of its output, each from exactly the input it reads: same numbers, but no one op so
    long it needs more than the HTP's 8 MB of TCM (tencoder.0 at 3.9 s asked 10.5 MB)."""

    def __init__(self, c, tile):
        super().__init__()
        self.c, self.tile = c, tile

    def forward(self, x):
        c = self.c
        (p,), (s,), (d,), (k,) = c.padding, c.stride, c.dilation, c.kernel_size
        x = torch.nn.functional.pad(x, (p, p))
        n = (x.shape[-1] - d * (k - 1) - 1) // s + 1
        if n <= self.tile:
            return torch.nn.functional.conv1d(x, c.weight, c.bias, s, 0, d, c.groups)
        outs = []
        for a in range(0, n, self.tile):
            b = min(n, a + self.tile)
            piece = x[..., a * s:(b - 1) * s + d * (k - 1) + 1]
            outs.append(torch.nn.functional.conv1d(piece, c.weight, c.bias, s, 0, d, c.groups))
        return torch.cat(outs, -1)


def tile_convs(mod, tile):
    for k, c in mod.named_children():
        if type(c) is torch.nn.Conv1d and isinstance(c.padding, tuple):
            setattr(mod, k, TiledConv1d(c, tile))
        else:
            tile_convs(c, tile)


def swap_group_norms(mod):
    for k, c in mod.named_children():
        if type(c) is torch.nn.GroupNorm and c.num_groups == 1:
            setattr(mod, k, OneGroupNorm(c))
        else:
            swap_group_norms(c)


def spec(m, mix):
    """HTDemucs's `_spec` then `_magnitude`: the network's spectrum input for `mix` [1, 2, SEG]."""
    hl = m.hop_length
    le = int(math.ceil(mix.shape[-1] / hl))
    pad = hl // 2 * 3
    x = torch.nn.functional.pad(mix, (pad, pad + le * hl - mix.shape[-1]), mode="reflect")
    z = spectro(x, m.nfft, hl)[..., :-1, :][..., 2:2 + le]
    return torch.view_as_real(z).permute(0, 1, 4, 2, 3).reshape(1, 4, z.shape[-2], le)


def pieces(song, n):
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", song, "-f", "f32le", "-ac", "2", "-ar", str(RATE), "-"],
                         capture_output=True, check=True).stdout
    x = np.frombuffer(raw, np.float32).reshape(-1, 2).T
    starts = np.linspace(RATE * 10, x.shape[1] - SEG - RATE * 10, n).astype(int)
    return [torch.from_numpy(np.ascontiguousarray(x[:, s:s + SEG]))[None] for s in starts]


model = get_model("htdemucs").models[0].eval()
model.use_train_segment = False  # 2.6 s as is, not padded to the 7.8 s it trained on
swap_group_norms(model)
# Only the time branch's convs run over the whole piece; 16384 output samples each at most.
tile_convs(model.tencoder, int(os.environ.get("TILE", 16384)))
tile_convs(model.tdecoder, int(os.environ.get("TILE", 16384)))
core = Core(model).eval()
mixes = [p for s in SONGS for p in pieces(s, 8)]
inputs = [(mx, spec(model, mx)) for mx in mixes]
with torch.no_grad():
    full = model(mixes[0])
    x, xt = core(*inputs[0])
    z = torch.view_as_complex(x.view(1, 4, 2, 2, *x.shape[-2:]).permute(0, 1, 2, 4, 5, 3).contiguous())
    again = model._ispec(z, SEG) + xt.view(1, 4, 2, SEG)
err = (again - full).abs().max().item()
print("core shapes", inputs[0][1].shape, x.shape, xt.shape, "rebuilt vs the model's own", err, flush=True)
assert err < 1e-3
if os.environ.get("ONLY_CHECK"):
    sys.exit()
os.makedirs(OUT, exist_ok=True)
path = f"{OUT}/htdemucs_core.onnx"
torch.onnx.export(core, inputs[0], path, opset_version=17, input_names=["mix", "mag"], output_names=["spec", "wave"],
                  dynamo=False)
np.save(f"{OUT}/check_in_mix.npy", inputs[0][0].numpy())
np.save(f"{OUT}/check_full.npy", full.numpy())

specs = {"mix": tuple(inputs[0][0].shape), "mag": tuple(inputs[0][1].shape)}
calib = {"mix": [i[0].numpy() for i in inputs], "mag": [i[1].numpy() for i in inputs]}
if os.environ.get("REUSE"):  # compile jobs already done: "<job id> ..." checked and kept again
    jobs = [(hub.get_job(j).device, hub.get_job(j)) for j in os.environ["REUSE"].split()]
    jobs = [(next(d for d in hub.get_devices(d.name)), c) for d, c in jobs]
else:
    jobs = None
onnx_model = None if jobs else hub.upload_model(path)
FP16 = bool(os.environ.get("FP16"))  # 8-bit weights miss on every chip alike; half floats on the NPU instead
q = None if jobs or FP16 else hub.submit_quantize_job(onnx_model, calibration_data=calib, weights_dtype=hub.QuantizeDtype.INT8,
                            activations_dtype=hub.QuantizeDtype.INT16, name="htdemucs w8a16")
qm = q.get_target_model() if q else None
if q and qm is None:
    sys.exit(f"quantize failed: {q.get_status().message}")
check = {"mix": [inputs[1][0].numpy()], "mag": [inputs[1][1].numpy()]}
with torch.no_grad():
    want = [t.numpy() for t in core(*inputs[1])]
if jobs is None:
    jobs = []
for d in [] if jobs else [d for d in every_npu() if os.environ.get("ONLY", "") in d.name]:
    try:
        opts = "--target_runtime precompiled_qnn_onnx" + (" --quantize_full_type float16" if FP16 else "")
        jobs.append((d, hub.submit_compile_job(qm or onnx_model, device=d, input_specs=specs,
                                               name="htdemucs fp16" if FP16 else "htdemucs w8a16", options=opts)))
    except Exception as e:  # noqa: BLE001 - reported, next device tried
        print(f"{d.name}: compile submit failed: {e}")
for d, c in jobs:
    label = f"htdemucs on {d.name}"
    try:
        target = c.get_target_model()
        if target is None:
            print(f"{label}: compile failed: {c.get_status().message}")
            continue
        hexagon = next(a for a in d.attributes if a.startswith("hexagon:"))[8:]
        system = next(a for a in d.attributes if a.startswith("os:"))[3:]
        run = hub.submit_inference_job(target, device=d, inputs=check, name=f"profile {label}")
        out = run.download_output_data()
        if out is None:
            raise RuntimeError(f"ran nothing: {run.get_status().message}")
        snrs = []
        for got, w in zip(out.values(), want):  # compiled outputs are renamed output_0, output_1
            g = np.asarray(got[0]).reshape(w.shape)
            snrs.append(10 * np.log10(np.sum(w**2) / max(np.sum((g - w) ** 2), 1e-20)))
        prof = hub.submit_profile_job(target, device=d, name=f"time {label}").download_profile()
        ms = prof["execution_summary"]["estimated_inference_time"] / 1000
        print(f"RESULT {label}: {ms:.1f} ms per {SEG / 44100:.1f} s, spec {snrs[0]:.1f} dB wave {snrs[1]:.1f} dB over the error",
              flush=True)
        if min(snrs) > 30 and system == "android":
            keep(target, "htdemucs" if SEG == 114688 else "htdemucs-short", hexagon)
    except Exception as e:  # noqa: BLE001
        print(f"{label}: failed: {e}")
