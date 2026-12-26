#!/usr/bin/env python3
"""Interim capability list grepped from the engine source, until CAPABILITIES.md / capabilities.json lands.

usage: caps_grep.py ENGINE_SRC_DIR OUT.json
Every control the decoder may emit gets an id: "control:[ChannelN],volume", "effect:Echo/Time", ...
"""
import json
import re
import sys
from pathlib import Path

src = Path(sys.argv[1])
text = {p.name: p.read_text(errors="ignore") for p in src.rglob("*.rs")}
caps = {}

pair = re.compile(r'"(\[[A-Za-z0-9_\[\]]+\])",\s*"([a-z][a-z0-9_]*)"')
for name, t in text.items():
    for g, item in pair.findall(t):
        g = re.sub(r"Channel\d+", "ChannelN", g)
        g = re.sub(r"Stem\d+", "StemK", g)
        g = re.sub(r"(EffectUnit|EffectRack1_EffectUnit|Sampler|Effect)\d+", r"\1N", g)
        cid = f"control:{g},{item}"
        caps.setdefault(cid, {"id": cid, "kind": "control", "group": g, "item": item, "files": []})
        if name not in caps[cid]["files"]:
            caps[cid]["files"].append(name)

eff = text.get("effects.rs", "")
names = re.search(r"AVAILABLE_EFFECTS: \[&str; \d+\] = \[(.*?)\];", eff, re.S)
effects = re.findall(r'"([^"]+)"', names.group(1)) if names else []
man = re.search(r"const MANIFESTS: \[Manifest; \d+\] = \[(.*?)\n\];", eff, re.S)
params = re.findall(r"names: &\[(.*?)\]", man.group(1), re.S) if man else []
for i, e in enumerate(effects):
    ps = re.findall(r'"([^"]+)"', params[i]) if i < len(params) else []
    cid = f"effect:{e}"
    caps[cid] = {"id": cid, "kind": "effect", "name": e, "index": i, "params": ps, "files": ["effects.rs"]}
    for p in ps:
        caps[f"effect:{e}/{p}"] = {"id": f"effect:{e}/{p}", "kind": "effect_param", "effect": e, "param": p, "range": [0.0, 1.0]}

json.dump({"source": "grep (interim)", "n": len(caps), "capabilities": sorted(caps.values(), key=lambda c: c["id"])},
          open(sys.argv[2], "w"), indent=1)
print(len(caps), "capabilities;", len(effects), "effects")
