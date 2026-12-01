"""Compiles the forced aligner's parts for a Snapdragon NPU on Qualcomm AI Hub and times them on a real phone.

Run by .github/workflows/npu.yml; needs QAI_HUB_API_TOKEN. Prints each part's on-device latency.
"""

import sys

import qai_hub as hub
import torch
import transformers

MODEL = "Qwen/Qwen3-ForcedAligner-0.6B-hf"
def every_npu():
    """One device per Hexagon NPU generation, v69 on (v68 takes no floating point) (QNN's HTP): a build for each serves every phone, tablet, laptop
    and board with that generation, so between them they cover every Snapdragon that has one."""
    picked = {}
    for d in hub.get_devices():
        a = d.attributes
        hexagon = next((x for x in a if x.startswith("hexagon:v")), None)
        if hexagon and int(hexagon[9:]) >= 69:
            os_ = next((x for x in a if x.startswith("os:")), "os:?")
            # The systems the app ships on: phones and tablets, and Windows on Snapdragon laptops.
            if os_ not in ("os:android", "os:windows"):
                continue
            picked.setdefault((hexagon, os_), d)
    for (h, o), d in sorted(picked.items()):
        print(f"target {h} {o}: {d.name}")
    return list(picked.values())


DEVICES = [hub.Device(d) for d in sys.argv[1:]] or every_npu()
# A 32 s piece (whole attention windows): 100 mel frames a second; the text side sees the audio's tokens plus the words.
FRAMES, TOKENS = 3200, 768

# Imported directly, so a missing requirement shows itself instead of a lazy-import error.
import transformers.models.qwen3_asr.modeling_qwen3_asr  # noqa: E402,F401

model = transformers.AutoModel.from_pretrained(MODEL, dtype=torch.float32).eval()
print(type(model).__name__)
for name, child in model.named_children():
    print(" ", name, type(child).__name__)
    for n2, c2 in child.named_children():
        print("   ", n2, type(c2).__name__)


def find(kind):
    """The first submodule whose class name holds `kind`."""
    for name, m in model.named_modules():
        if kind in type(m).__name__.lower():
            print(f"{kind}: {name} ({type(m).__name__})")
            return m
    raise SystemExit(f"no {kind} module")


import inspect  # noqa: E402

print("audio forward:", inspect.signature(model.audio_tower.forward))


class Audio(torch.nn.Module):
    """The audio encoder for a fixed 32 s piece, in static ops only: the model's own forward packs sequences with
    nonzero/index_select and splits attention by window at run time, which the NPU cannot hold. Every frame is
    valid here, so the packing is the identity and the windows are a block-diagonal mask made once."""

    def __init__(self, m, proj):
        super().__init__()
        self.m, self.proj = m, proj
        c = m.config
        self.chunk = c.n_window * 2
        chunks = FRAMES // self.chunk
        steps = self.chunk
        for _ in range(3):
            steps = (steps - 1) // 2 + 1
        window = steps * (c.n_window_infer // self.chunk)
        n = chunks * steps
        block = torch.arange(n) // window
        self.register_buffer("mask", torch.where(block[:, None] == block[None, :], 0.0, -1e4))

    def forward(self, mel, keep):
        """`keep` is 1 for each of the piece's real tokens, 0 for the padding after them: never attended to."""
        m, mel = self.m, mel[0]
        mask = self.mask + (1.0 - keep) * -1e4
        b, bins, frames = mel.shape
        chunks = frames // self.chunk
        x = mel.view(b, bins, chunks, self.chunk).permute(0, 2, 1, 3).reshape(chunks, 1, bins, self.chunk)
        x = torch.nn.functional.gelu(m.conv2d1(x))
        x = torch.nn.functional.gelu(m.conv2d2(x))
        x = torch.nn.functional.gelu(m.conv2d3(x))
        n, ch, f, t = x.shape
        # Positions scaled by `keep`'s first entry (always 1): a constant would be folded into the projection as a
        # bias, which neither the NPU nor the quantizer takes.
        x = m.conv_out(x.permute(0, 3, 1, 2).reshape(n * t, ch * f))
        x = x + m.positional_embedding.positional_embedding[:t].repeat(n, 1) * keep[:, :1]
        for layer in m.layers:
            a = layer.self_attn
            h = layer.self_attn_layer_norm(x)
            q, k, v = (p(h).view(-1, a.num_heads, a.head_dim).transpose(0, 1) for p in (a.q_proj, a.k_proj, a.v_proj))
            w = torch.softmax(q @ k.transpose(1, 2) * a.scaling + mask, dim=-1)
            x = x + a.out_proj((w @ v).transpose(0, 1).reshape(x.shape[0], -1))
            h = layer.final_layer_norm(x)
            x = x + layer.fc2(layer.activation_fn(layer.fc1(h)))
        # With the projector, the output is what the text model takes in: the app's encoder ends the same way.
        return self.proj(m.ln_post(x))


class Text(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, embeds):
        # An explicit mask and positions: left to itself the model looks for packed sequences with an op (diff)
        # that has no ONNX form.
        n = embeds.shape[1]
        mask = torch.ones(1, n, dtype=torch.long)
        out = self.m(inputs_embeds=embeds, attention_mask=mask, position_ids=torch.arange(n)[None], use_cache=False)
        return out.last_hidden_state if hasattr(out, "last_hidden_state") else out[0]


audio, text = model.audio_tower, model.language_model
hidden = text.config.hidden_size

parts = [
    ("audio encoder", Audio(audio, model.multi_modal_projector),
     {"mel": (1, 1, 128, FRAMES), "keep": (1, FRAMES // 100 * 13)}),
    ("text decoder", Text(text), {"embeds": (1, TOKENS, hidden)}),
]
import os  # noqa: E402

import numpy as np  # noqa: E402

os.makedirs("dist", exist_ok=True)


def sung(seconds):
    """A voice-like sound: a gliding tone with overtones and a little noise, as calibration the NPU's 8-bit ranges are
    set from (random numbers would set them for sounds no song makes)."""
    t = np.arange(int(16000 * seconds)) / 16000
    f = 220 * 2 ** (np.sin(t * np.random.uniform(0.3, 2)) * np.random.uniform(0.2, 1))
    phase = 2 * np.pi * np.cumsum(f) / 16000
    wave = sum(np.sin(k * phase) / k for k in range(1, 8)) * (0.5 + 0.5 * np.sin(t * 3)) + np.random.randn(len(t)) * 0.02
    return (wave / np.abs(wave).max() * 0.6).astype(np.float32)


features = transformers.AutoProcessor.from_pretrained(MODEL).feature_extractor
encoder = parts[0][1]
embed = text.get_input_embeddings()
audio_tokens = FRAMES // 100 * 13


def calibration(n=8):
    """Pairs of (encoder inputs, text model inputs) as the app gives them: a sung piece, and its rows with words after."""
    mels, keeps, embeds = [], [], []
    for _ in range(n):
        mel = features(sung(FRAMES / 100), sampling_rate=16000, return_tensors="pt").input_features[..., :FRAMES]
        mel = torch.nn.functional.pad(mel, (0, FRAMES - mel.shape[-1]))[None]
        keep = torch.ones(1, audio_tokens)
        with torch.no_grad():
            rows = encoder(mel, keep).reshape(-1, hidden)[:audio_tokens]
            words = embed(torch.randint(0, embed.num_embeddings, (TOKENS - audio_tokens,)))
        mels.append(mel.numpy())
        keeps.append(keep.numpy())
        embeds.append(torch.cat([rows, words])[None].numpy())
    return {"mel": mels, "keep": keeps}, {"embeds": embeds}


calibrate = dict(zip(["audio encoder", "text decoder"], calibration()))
def keep(target, part, hexagon):
    """Into dist/npu-<hexagon>/: the part as `<part>.onnx` with its context binary as `<part>.bin` (both parts come
    as `model.onnx` and `model.bin`, so the reference inside is renamed too)."""
    import tempfile
    import zipfile

    import onnx

    out = f"dist/npu-{hexagon}"
    os.makedirs(out, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        got = target.download(os.path.join(tmp, part))
        with zipfile.ZipFile(got) as z:
            names = [n for n in z.namelist() if not n.endswith("/")]
            [onnx_name] = [n for n in names if n.endswith(".onnx")]
            [binary] = [n for n in names if not n.endswith(".onnx")]
            m = onnx.load_from_string(z.read(onnx_name))
            for node in m.graph.node:
                for a in node.attribute:
                    if a.name == "ep_cache_context":
                        a.s = f"./{part}.bin".encode()
            onnx.save(m, os.path.join(out, f"{part}.onnx"))
            with z.open(binary) as src, open(os.path.join(out, f"{part}.bin"), "wb") as dst:
                while chunk := src.read(1 << 24):
                    dst.write(chunk)


jobs = []
for name, module, specs in parts:
    x = tuple(torch.from_numpy(calibrate[name][k][0]) for k in specs)
    try:
        with torch.no_grad():
            traced = torch.jit.trace(module, x, strict=False)
            want = module(*x).numpy()
        # Full precision: 8-bit weights measured both slower and wrong (95% off) on every generation.
        small = traced
    except Exception as e:  # noqa: BLE001 - reported and the next part tried
        print(f"{name}: export failed: {e}")
        continue
    for DEVICE in DEVICES:
        try:
            c = hub.submit_compile_job(small, device=DEVICE, input_specs=specs,
                                       options="--target_runtime precompiled_qnn_onnx",
                                       name=f"aligner {name}")
            jobs.append((name, c, DEVICE, specs, x, want))
        except Exception as e:  # noqa: BLE001
            print(f"{name} on {DEVICE.name}: compile submit failed: {e}")

for name, c, DEVICE, specs, x, want in jobs:
    # One failure is reported and the rest still timed.
    label = f"{name} on {DEVICE.name}"
    try:
        target = c.get_target_model()
        if target is None:
            print(f"{label}: compile failed: {c.get_status().message}")
            continue
        hexagon = next(a for a in DEVICE.attributes if a.startswith("hexagon:"))[8:]
        system = next(a for a in DEVICE.attributes if a.startswith("os:"))[3:]
        # The NPU's answer to the same input as the model's own, so a build that computes wrong is seen.
        run = hub.submit_inference_job(target, device=DEVICE, inputs={k: [v.numpy()] for k, v in zip(specs, x)},
                                       profile=True, name=f"profile {label}")
        out = run.download_output_data()
        if out is None:
            raise RuntimeError(f"ran nothing: {run.get_status().message}")
        got = np.asarray(next(iter(out.values()))[0]).reshape(want.shape)
        err = float(np.abs(got - want).max() / (np.abs(want).max() + 1e-9))
        s = run.download_profile()["execution_summary"]
        print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms, worst error {err:.2e} of the largest")
        if err < 0.05 and system == "android":
            keep(target, name.split()[0], hexagon)
    except Exception as e:  # noqa: BLE001
        print(f"{label}: failed: {e}")
