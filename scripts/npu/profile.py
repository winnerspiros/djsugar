"""Compiles the forced aligner's parts for a Snapdragon NPU on Qualcomm AI Hub and times them on a real phone.

Run by .github/workflows/npu.yml; needs QAI_HUB_API_TOKEN. Prints each part's on-device latency.
"""

import sys

import qai_hub as hub
import torch
import transformers

MODEL = "Qwen/Qwen3-ForcedAligner-0.6B-hf"
DEVICE = hub.Device(sys.argv[1] if len(sys.argv) > 1 else "Samsung Galaxy S23 Ultra")
# A 30 s piece: 100 mel frames a second; the text side sees the audio's tokens plus the words.
FRAMES, TOKENS = 3000, 512

model = transformers.AutoModel.from_pretrained(MODEL, torch_dtype=torch.float32).eval()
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


class Audio(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, mel):
        out = self.m(mel[0], feature_lens=torch.tensor([FRAMES]))
        return out.last_hidden_state if hasattr(out, "last_hidden_state") else out[0]


class Text(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, embeds):
        out = self.m(inputs_embeds=embeds, use_cache=False)
        return out.last_hidden_state if hasattr(out, "last_hidden_state") else out[0]


audio = find("audioencoder") if any("audioencoder" in type(m).__name__.lower() for m in model.modules()) else find("audio")
text = find("textmodel") if any("textmodel" in type(m).__name__.lower() for m in model.modules()) else find("model")
hidden = text.config.hidden_size if hasattr(text, "config") else 1024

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
    for precision, options in [("fp16", "--target_runtime qnn_context_binary"),
                               ("w8a16", "--target_runtime qnn_context_binary --quantize_full_type w8a16")]:
        try:
            c = hub.submit_compile_job(traced, device=DEVICE, input_specs={arg: shape}, options=options,
                                       name=f"aligner {name} {precision}")
            jobs.append((f"{name} {precision}", c))
        except Exception as e:  # noqa: BLE001
            print(f"{name} {precision}: compile submit failed: {e}")

for label, c in jobs:
    target = c.get_target_model()
    if target is None:
        print(f"{label}: compile failed: {c.get_status().message}")
        continue
    p = hub.submit_profile_job(target, device=DEVICE, name=f"profile {label}")
    prof = p.download_profile()
    s = prof["execution_summary"]
    print(f"RESULT {label}: {s['estimated_inference_time'] / 1000:.1f} ms on {DEVICE.name}, "
          f"peak {s.get('inference_memory_peak_range', ['?'])[-1]} bytes, "
          f"{prof.get('execution_detail', [{}]) and sum(1 for d in prof['execution_detail'] if d.get('compute_unit') == 'NPU')} ops on the NPU")
