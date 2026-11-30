"""Compiles the forced aligner's parts for a Snapdragon NPU on Qualcomm AI Hub and times them on a real phone.

Run by .github/workflows/npu.yml; needs QAI_HUB_API_TOKEN. Prints each part's on-device latency.
"""

import sys

import qai_hub as hub
import torch
import transformers

MODEL = "Qwen/Qwen3-ForcedAligner-0.6B-hf"
def every_npu():
    """One device per Hexagon NPU generation, v68 on (QNN's HTP): a build for each serves every phone, tablet, laptop
    and board with that generation, so between them they cover every Snapdragon that has one."""
    picked = {}
    for d in hub.get_devices():
        a = d.attributes
        hexagon = next((x for x in a if x.startswith("hexagon:v")), None)
        if hexagon and int(hexagon[9:]) >= 68:
            os_ = next((x for x in a if x.startswith("os:")), "os:?")
            # The systems the app ships on: phones and tablets, and Windows on Snapdragon laptops.
            if os_ not in ("os:android", "os:windows"):
                continue
            picked.setdefault((hexagon, os_), d)
    for (h, o), d in sorted(picked.items()):
        print(f"target {h} {o}: {d.name}")
    return list(picked.values())


DEVICES = [hub.Device(d) for d in sys.argv[1:]] or every_npu()
# A 30 s piece: 100 mel frames a second; the text side sees the audio's tokens plus the words.
FRAMES, TOKENS = 3000, 512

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
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, mel):
        out = self.m(mel[0], torch.ones(mel.shape[0], mel.shape[-1], dtype=torch.long))
        return out.last_hidden_state if hasattr(out, "last_hidden_state") else out[0]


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
    ("audio encoder", Audio(audio), (1, 1, 128, FRAMES), "mel"),
    ("text decoder", Text(text), (1, TOKENS, hidden), "embeds"),
]
jobs = []
for name, module, shape, arg in parts:
    x = torch.randn(shape)
    try:
        with torch.no_grad():
            traced = torch.jit.trace(module, x, strict=False)
    except Exception as e:  # noqa: BLE001 - reported and the next part tried
        print(f"{name}: trace failed: {e}")
        continue
    for DEVICE in DEVICES:
        for precision, options in [("qnn", "--target_runtime qnn_context_binary"),
                                   ("onnx-qnn", "--target_runtime precompiled_qnn_onnx")]:
            try:
                c = hub.submit_compile_job(traced, device=DEVICE, input_specs={arg: shape}, options=options,
                                           name=f"aligner {name} {precision}")
                jobs.append((f"{name} {precision} on {DEVICE.name}", c, DEVICE))
            except Exception as e:  # noqa: BLE001
                print(f"{name} {precision} on {DEVICE.name}: compile submit failed: {e}")

for label, c, DEVICE in jobs:
    target = c.get_target_model()
    if target is None:
        print(f"{label}: compile failed: {c.get_status().message}")
        continue
    p = hub.submit_profile_job(target, device=DEVICE, name=f"profile {label}")
    prof = p.download_profile()
    s = prof["execution_summary"]
    print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms, "
          f"peak {s.get('inference_memory_peak_range', ['?'])[-1]} bytes, "
          f"{prof.get('execution_detail', [{}]) and sum(1 for d in prof['execution_detail'] if d.get('compute_unit') == 'NPU')} ops on the NPU")
