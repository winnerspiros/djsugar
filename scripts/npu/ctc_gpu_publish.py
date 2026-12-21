"""Publishes DJ Sugar's own aligner for LiteRT's GPU delegate (`ctc.tflite`, the float16 export of the CTC network
rewritten for the GPU: every tensor 4-D at most, Linear as 1x1 convolutions, attention per head in batches that fit
Adreno's 16384-wide textures) to the `npu` release: uploaded as `npu-<list>-ctc.tflite` and listed as
`ctc.tflite <size> <sha256>` in every list (`npu-<hexagon>.txt` and `npu-gpu.txt`), so phones whose NPU will not take
the aligner run it on their GPU before the CPU. Other lines of a list are kept. Each list and file is fetched back and
checked against its line.

Usage: ctc_gpu_publish.py <ctc.tflite>; needs gh (GH_REPO set).
"""

import hashlib
import os
import shutil
import subprocess
import sys
import tempfile

TFLITE = sys.argv[1]
LISTS = ["v69", "v73", "v75", "v79", "v81", "v85", "gpu"]
NAME = "ctc.tflite"


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 24):
            h.update(chunk)
    return h.hexdigest()


os.makedirs("dist", exist_ok=True)
line = f"{NAME} {os.path.getsize(TFLITE)} {sha(TFLITE)}"
for v in LISTS:
    listed = subprocess.run(["gh", "release", "download", "npu", "-p", f"npu-{v}.txt", "-O", "-"],
                            capture_output=True, text=True, check=True).stdout
    lines = [ln for ln in listed.splitlines() if ln and ln.split(" ")[0] != NAME]
    # After the aligner's other parts, so it comes with them.
    last = max((i for i, ln in enumerate(lines) if ln.startswith("ctc.")), default=len(lines) - 1)
    lines.insert(last + 1, line)
    with open(f"dist/npu-{v}.txt", "w") as f:
        f.write("\n".join(lines) + "\n")
    tmp = tempfile.mkdtemp(dir="dist")
    os.link(os.path.abspath(TFLITE), f"{tmp}/npu-{v}-{NAME}")
    subprocess.run(["gh", "release", "upload", "npu", "--clobber", f"{tmp}/npu-{v}-{NAME}", f"dist/npu-{v}.txt"],
                   check=True)
    shutil.rmtree(tmp)
    back = tempfile.mkdtemp(dir="dist")
    subprocess.run(["gh", "release", "download", "npu", "-D", back, "-p", f"npu-{v}.txt", "-p", f"npu-{v}-{NAME}"],
                   check=True)
    assert open(f"{back}/npu-{v}.txt").read() == open(f"dist/npu-{v}.txt").read(), v
    _, size, h = line.split(" ")
    got = f"{back}/npu-{v}-{NAME}"
    assert os.path.getsize(got) == int(size) and sha(got) == h, v
    print(f"npu-{v}-{NAME} {size} {h} verified", flush=True)
    shutil.rmtree(back)
