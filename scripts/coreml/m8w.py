"""m8w for Core ML: the desktop's ONNX in fp16 as an ML program, checked against ONNX Runtime, compiled, published.

Run on a Mac (needs xcrun coremlcompiler): python scripts/coreml/m8w.py [--publish]. The release `apple` gets each
file of m8w.mlmodelc as apple-<path with dots for slashes> and apple.txt lists `path size sha256`.
"""
import hashlib, os, subprocess, sys

import coremltools as ct
import numpy as np
import onnx
import onnxruntime as ort
import torch
from onnx2torch import convert

W = "build-coreml"
SHAPE = (1, 345, 4100)
R = ["-R", os.environ.get("GITHUB_REPOSITORY", "winnerspiros/djsugar")]
os.makedirs(W, exist_ok=True)
src = f"{W}/m8w.onnx"
if not os.path.exists(src):
    subprocess.run(["gh", "release", "download", "xplat", "-p", "xplat-m8w.onnx", "-O", src, *R], check=True)

x = np.random.default_rng(0).standard_normal(SHAPE).astype(np.float32)
want = ort.InferenceSession(src, providers=["CPUExecutionProvider"]).run(None, {"x": x})[0]
net = convert(onnx.load(src)).eval()
with torch.no_grad():
    traced = torch.jit.trace(net, torch.from_numpy(x))
    print("torch vs onnx:", float(np.abs(traced(torch.from_numpy(x)).numpy() - want).max()), flush=True)
ml = ct.convert(
    traced,
    inputs=[ct.TensorType(name="in0", shape=SHAPE, dtype=np.float32)],
    outputs=[ct.TensorType(name="out0", dtype=np.float32)],
    convert_to="mlprogram",
    compute_precision=ct.precision.FLOAT16,
    minimum_deployment_target=ct.target.iOS16,
)
pkg = f"{W}/m8w.mlpackage"
ml.save(pkg)
worst = 0.0
for units in (ct.ComputeUnit.CPU_ONLY, ct.ComputeUnit.ALL):
    got = ct.models.MLModel(pkg, compute_units=units).predict({"in0": x})["out0"]
    err = float(np.abs(got - want).max())
    print(f"{units}: shape {got.shape} vs {want.shape}, max abs err {err:.4f}, mean {float(np.abs(got - want).mean()):.5f}")
    if units == ct.ComputeUnit.ALL:
        worst = err
if worst > 0.05:
    sys.exit(f"Core ML on every unit, as the app runs it, is {worst} off ONNX Runtime")
subprocess.run(["xcrun", "coremlcompiler", "compile", pkg, W], check=True)
mlc = f"{W}/m8w.mlmodelc"
lines, files = [], []
for root, _, names in os.walk(mlc):
    for n in sorted(names):
        f = os.path.join(root, n)
        rel = os.path.relpath(f, W)
        lines.append(f"{rel} {os.path.getsize(f)} {hashlib.sha256(open(f, 'rb').read()).hexdigest()}")
        asset = f"{W}/apple-{rel.replace('/', '.')}"
        subprocess.run(["cp", f, asset], check=True)
        files.append(asset)
open(f"{W}/apple.txt", "w").write("\n".join(sorted(lines)) + "\n")
print(open(f"{W}/apple.txt").read())
if "--publish" in sys.argv:
    if subprocess.run(["gh", "release", "view", "apple", *R], capture_output=True).returncode:
        subprocess.run(["gh", "release", "create", "apple", "--title", "Apple models", "--notes",
                        "Core ML parts for macOS and iOS: apple.txt lists them.", "--latest=false", *R], check=True)
    subprocess.run(["gh", "release", "upload", "apple", *files, f"{W}/apple.txt", "--clobber", *R], check=True)
