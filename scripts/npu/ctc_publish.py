"""Publishes DJ Sugar's own lyrics aligner to the `npu` release: into every list (`npu-<hexagon>.txt`, `npu-gpu.txt`
and `npu-tensor.txt`) its letters `ctc.json` and its CPU part `ctc.rten` (the int8 ONNX export, which rten reads), and
into each Hexagon generation's list the NPU part compiled by ctc_hub.py (dist/npu-<hexagon>/ctc.onnx + ctc.bin). With
ONSET=<seconds> each part also gets its `<part>.onset.json` (how late the model hears onsets). Each file goes up as
`npu-<list>-<name>` and is listed with its size and SHA-256; other lines of a list, a Hexagon part not rebuilt here
among them, are kept. Every file is then fetched back and checked against its line.

Usage: ctc_publish.py <aligner_10s.int8.onnx> <ctc.json or export.json>; needs gh (GH_REPO set) and dist/ from
ctc_hub.py.
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile

INT8, VOCAB = sys.argv[1:3]
LISTS = ["v69", "v73", "v75", "v79", "v81", "v85", "gpu", "tensor"]
if os.environ.get("ONLY"):  # one list at a time, as ctc_hub.py builds one generation at a time
    LISTS = [v for v in LISTS if v == os.environ["ONLY"]]
ONSET = os.environ.get("ONSET")


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 24):
            h.update(chunk)
    return h.hexdigest()


os.makedirs("dist", exist_ok=True)
vocab = json.load(open(VOCAB))
with open("dist/ctc.json", "w") as f:
    json.dump(vocab.get("vocab", vocab), f, separators=(",", ":"))
if ONSET:
    with open("dist/onset.json", "w") as f:
        json.dump({"*": float(ONSET)}, f)
for v in LISTS:
    listed = subprocess.run(["gh", "release", "download", "npu", "-p", f"npu-{v}.txt", "-O", "-"],
                            capture_output=True, text=True, check=True).stdout
    parts = {"ctc.json": "dist/ctc.json", "ctc.rten": INT8}
    compiled = f"dist/npu-{v}"
    if os.path.exists(f"{compiled}/ctc.onnx"):
        parts |= {"ctc.onnx": f"{compiled}/ctc.onnx", "ctc.bin": f"{compiled}/ctc.bin"}
    if ONSET:
        parts |= {f"{n}.onset.json": "dist/onset.json" for n in ("ctc.rten", "ctc.onnx") if n in parts}
    lines = [line for line in listed.splitlines() if line and line.split(" ")[0] not in parts]
    lines += [f"{n} {os.path.getsize(p)} {sha(p)}" for n, p in parts.items()]
    with open(f"dist/npu-{v}.txt", "w") as f:
        f.write("\n".join(lines) + "\n")
    tmp = tempfile.mkdtemp(dir="dist")
    for n, p in parts.items():
        os.link(os.path.abspath(p), f"{tmp}/npu-{v}-{n}")
    subprocess.run(["gh", "release", "upload", "npu", "--clobber", *[f"{tmp}/npu-{v}-{n}" for n in parts],
                    f"dist/npu-{v}.txt"], check=True)
    shutil.rmtree(tmp)
    # Back from the release: the list, then each of its new files against its line.
    back = tempfile.mkdtemp(dir="dist")
    subprocess.run(["gh", "release", "download", "npu", "-D", back, "-p", f"npu-{v}.txt",
                    *sum([["-p", f"npu-{v}-{n}"] for n in parts], [])], check=True)
    assert open(f"{back}/npu-{v}.txt").read() == open(f"dist/npu-{v}.txt").read(), v
    for line in lines[-len(parts):]:
        n, size, h = line.split(" ")
        got = f"{back}/npu-{v}-{n}"
        assert os.path.getsize(got) == int(size) and sha(got) == h, f"{v} {n}"
        print(f"npu-{v}-{n} {size} {h} verified", flush=True)
    shutil.rmtree(back)
