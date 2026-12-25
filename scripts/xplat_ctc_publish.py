"""Publishes DJ Sugar's own aligner for desktops and Apple to the `xplat` release: `ctc.rten` (int8, CPU),
`ctc.gpu.onnx` (fp16, ONNX Runtime on a GPU) and their `<part>.onset.json`, listed in xplat.txt as `name size sha256`
(other lines kept), plus the fp32 ONNX `xplat-ctc.fp32.onnx` that scripts/coreml/models.py converts for Core ML
(not listed: no device reads it). The list goes up last; every file is fetched back and checked against its line.

Usage: xplat_ctc_publish.py <int8.onnx> <fp16.onnx> <fp32.onnx> <onset seconds>; needs gh (GH_REPO set).
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile

INT8, FP16, FP32, ONSET = sys.argv[1:5]


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 24):
            h.update(chunk)
    return h.hexdigest()


tmp = tempfile.mkdtemp(dir=".")
with open(f"{tmp}/onset.json", "w") as f:
    json.dump({"*": float(ONSET)}, f)
parts = {"ctc.rten": INT8, "ctc.gpu.onnx": FP16, "ctc.rten.onset.json": f"{tmp}/onset.json",
         "ctc.gpu.onnx.onset.json": f"{tmp}/onset.json"}
listed = subprocess.run(["gh", "release", "download", "xplat", "-p", "xplat.txt", "-O", "-"],
                        capture_output=True, text=True, check=True).stdout
lines = [line for line in listed.splitlines() if line and line.split(" ")[0] not in parts]
new = [f"{n} {os.path.getsize(p)} {sha(p)}" for n, p in parts.items()]
with open(f"{tmp}/xplat.txt", "w") as f:
    f.write("\n".join(lines + new) + "\n")
up = [*parts.items(), ("ctc.fp32.onnx", FP32)]
for n, p in up:
    os.link(os.path.abspath(p), f"{tmp}/xplat-{n}")
for n, _ in up:  # one at a time: several big uploads at once time out
    subprocess.run(["gh", "release", "upload", "xplat", "--clobber", f"{tmp}/xplat-{n}"], check=True)
subprocess.run(["gh", "release", "upload", "xplat", "--clobber", f"{tmp}/xplat.txt"], check=True)
back = tempfile.mkdtemp(dir=tmp)
subprocess.run(["gh", "release", "download", "xplat", "-D", back, "-p", "xplat.txt",
                *sum([["-p", f"xplat-{n}"] for n in parts], [])], check=True)
assert open(f"{back}/xplat.txt").read() == open(f"{tmp}/xplat.txt").read()
for line in new:
    n, size, h = line.split(" ")
    assert os.path.getsize(f"{back}/xplat-{n}") == int(size) and sha(f"{back}/xplat-{n}") == h, n
    print(f"xplat-{n} {size} {h} verified", flush=True)
shutil.rmtree(tmp)
