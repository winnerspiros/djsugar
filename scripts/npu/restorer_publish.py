"""Publishes Better sound's restoring model to the `npu` release: its CPU part `restorer.rten` (the ONNX export, which
rten reads) into every list (`npu-<hexagon>.txt`, `npu-gpu.txt`), as `npu-<list>-restorer.rten`, listed with its size
and SHA-256; other lines of a list are kept. Each file is then fetched back and checked against its line.

Usage: restorer_publish.py <core.onnx>; needs gh (GH_REPO set).
"""

import hashlib
import os
import subprocess
import sys
import tempfile

MODEL = sys.argv[1]
LISTS = ["v69", "v73", "v75", "v79", "v81", "v85", "gpu"]
NAME = "restorer.rten"


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 24):
            h.update(chunk)
    return h.hexdigest()


line = f"{NAME} {os.path.getsize(MODEL)} {sha(MODEL)}"
with tempfile.TemporaryDirectory() as tmp:
    for v in LISTS:
        listed = subprocess.run(["gh", "release", "download", "npu", "-p", f"npu-{v}.txt", "-O", "-"],
                                capture_output=True, text=True, check=True).stdout
        lines = [l for l in listed.splitlines() if l and not l.startswith(NAME + " ")]
        # Before the aligner's parts: the list is fetched in order, and those are the largest.
        at = next((i for i, l in enumerate(lines) if l.startswith("ctc.")), len(lines))
        lines.insert(at, line)
        asset = os.path.join(tmp, f"npu-{v}-{NAME}")
        os.link(MODEL, asset) if os.stat(MODEL).st_dev == os.stat(tmp).st_dev else subprocess.run(["cp", MODEL, asset], check=True)
        subprocess.run(["gh", "release", "upload", "npu", asset, "--clobber"], check=True)
        back = os.path.join(tmp, "back")
        subprocess.run(["gh", "release", "download", "npu", "-p", f"npu-{v}-{NAME}", "-O", back, "--clobber"], check=True)
        assert sha(back) == line.split()[2], f"{v}: {NAME} came back different"
        os.remove(back)
        os.remove(asset)
        lst = os.path.join(tmp, f"npu-{v}.txt")
        open(lst, "w").write("\n".join(lines) + "\n")
        subprocess.run(["gh", "release", "upload", "npu", lst, "--clobber"], check=True)
        print(v, "listed:", line)
