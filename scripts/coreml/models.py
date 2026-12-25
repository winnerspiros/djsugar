"""Beat This! and DJ Sugar's own CTC aligner for Core ML, beside m8w (m8w.py), with the CPU parts Apple's devices
fall back on (the aligner's letters and rten part, the restorer's rten part). Each network's ONNX is converted in
fp16 as an ML program, checked against ONNX Runtime and compiled; every file goes to the release `apple` as
apple-<path with dots for slashes>, listed as `path size sha256` in apple-models.txt (apple.txt stays m8w's).

Run on a Mac (needs xcrun coremlcompiler): python scripts/coreml/models.py [--publish]
"""
import hashlib, os, shutil, subprocess, sys

import coremltools as ct
import numpy as np
import onnx
import onnx.numpy_helper
import onnxruntime as ort
import torch
from onnx2torch import convert

W = "build-coreml-models"
R = ["-R", os.environ.get("GITHUB_REPOSITORY", "winnerspiros/djsugar")]
os.makedirs(W, exist_ok=True)


def fetch(release, asset, to):
    if not os.path.exists(to):
        subprocess.run(["gh", "release", "download", release, "-p", asset, "-O", to, *R], check=True)
    return to


def fixed(path, shapes):
    """The ONNX with its inputs fixed to `shapes`, for tracing at one size, and each Clip's missing bound given as
    a constant (onnx2torch takes no empty input)."""
    m = onnx.load(path)
    for x, shape in zip(m.graph.input, shapes):
        for d, v in zip(x.type.tensor_type.shape.dim, shape):
            d.ClearField("dim_param")
            d.dim_value = v
    for k, node in enumerate(m.graph.node):
        if node.op_type != "Clip":
            continue
        for i, bound in ((1, -3.4e38), (2, 3.4e38)):
            while len(node.input) <= i:
                node.input.append("")
            if not node.input[i]:
                name = f"clip_bound_{k}_{i}"
                m.graph.initializer.append(onnx.numpy_helper.from_array(np.array(bound, np.float32), name))
                node.input[i] = name
    return m


def to_coreml(name, src, shapes, x, agree):
    """`src` as `name`.mlmodelc in W, its outputs out0.. checked by `agree(want, got)` on every compute unit."""
    want = ort.InferenceSession(src, providers=["CPUExecutionProvider"]).run(None, x)
    net = convert(fixed(src, shapes)).eval()
    args = tuple(torch.from_numpy(v) for v in x.values())
    with torch.no_grad():
        traced = torch.jit.trace(net, args)
        got = traced(*args)
        got = [got] if isinstance(got, torch.Tensor) else list(got)
        print(name, "torch vs onnx:", [float(np.abs(g.numpy() - w).max()) for g, w in zip(got, want)], flush=True)
    ml = ct.convert(
        traced,
        inputs=[ct.TensorType(name=f"in{i}", shape=s, dtype=np.float32) for i, s in enumerate(shapes)],
        outputs=[ct.TensorType(name=f"out{i}", dtype=np.float32) for i in range(len(want))],
        convert_to="mlprogram",
        compute_precision=ct.precision.FLOAT16,
        minimum_deployment_target=ct.target.iOS16,
    )
    pkg = f"{W}/{name}.mlpackage"
    ml.save(pkg)
    feed = {f"in{i}": v for i, v in enumerate(x.values())}
    for units in (ct.ComputeUnit.CPU_ONLY, ct.ComputeUnit.ALL):
        out = ct.models.MLModel(pkg, compute_units=units).predict(feed)
        for i, w in enumerate(want):
            g = out[f"out{i}"].reshape(w.shape)
            why = agree(w, g)
            print(f"{name} {units} out{i}: max abs err {float(np.abs(g - w).max()):.4f}, {why or 'agrees'}")
            if why:
                sys.exit(f"{name} on Core ML is off ONNX Runtime: {why}")
    subprocess.run(["xcrun", "coremlcompiler", "compile", pkg, W], check=True)


def corr(w, g):
    c = float(np.corrcoef(w.ravel(), g.ravel())[0, 1])
    return None if c > 0.995 else f"correlation {c:.4f}"


def same_letters(w, g):
    share = float((w.argmax(-1) == g.argmax(-1)).mean())
    return None if share > 0.97 else f"only {share:.3f} of the frames pick the same letter"


rng = np.random.default_rng(0)
beat = fetch("stem-models", "beat-this-small.onnx", f"{W}/beat-this-small.onnx")
mel = rng.standard_normal((1, 1500, 128)).astype(np.float32)
to_coreml("beatthis", beat, [(1, 1500, 128)], {ort.InferenceSession(beat).get_inputs()[0].name: mel}, corr)

ctc = fetch("xplat", "xplat-ctc.fp32.onnx", f"{W}/ctc.fp32.onnx")
# Something like singing: a few tones that move, under a little noise, at the level the app scales to.
t = np.arange(160000) / 16000
sound = sum(np.sin(2 * np.pi * f * (1 + 0.1 * np.sin(t)) * t) for f in (220, 330, 440)) * 0.1
sound = (sound + rng.standard_normal(160000) * 0.01).astype(np.float32)[None]
to_coreml("ctc", ctc, [(1, 160000)], {ort.InferenceSession(ctc).get_inputs()[0].name: sound}, same_letters)

fetch("xplat", "xplat-ctc.json", f"{W}/ctc.json")
fetch("xplat", "xplat-ctc.rten", f"{W}/ctc.rten")
# How late the aligner hears onsets, for its Core ML and CPU parts alike (both are xplat-ctc.fp32.onnx's model).
for part in ("ctc.mlmodelc", "ctc.rten"):
    fetch("xplat", "xplat-ctc.rten.onset.json", f"{W}/{part}.onset.json")
fetch("npu", "npu-v73-restorer.rten", f"{W}/restorer.rten")


def sha(f):
    h = hashlib.sha256()
    with open(f, "rb") as r:
        while chunk := r.read(1 << 24):
            h.update(chunk)
    return h.hexdigest()


lines, files = [], []
listed = [f"{W}/beatthis.mlmodelc", f"{W}/ctc.mlmodelc", f"{W}/ctc.json", f"{W}/ctc.rten",
          f"{W}/ctc.mlmodelc.onset.json", f"{W}/ctc.rten.onset.json", f"{W}/restorer.rten"]
for top in listed:
    walk = [(top, n) for n in [""]] if os.path.isfile(top) else [(r, n) for r, _, ns in os.walk(top) for n in ns]
    for root, n in sorted(walk):
        f = os.path.join(root, n) if n else root
        rel = os.path.relpath(f, W)
        lines.append(f"{rel} {os.path.getsize(f)} {sha(f)}")
        asset = f"{W}/upload/apple-{rel.replace('/', '.')}"
        os.makedirs(os.path.dirname(asset), exist_ok=True)
        shutil.copyfile(f, asset)
        files.append(asset)
open(f"{W}/upload/apple-models.txt", "w").write("\n".join(sorted(lines)) + "\n")
print(open(f"{W}/upload/apple-models.txt").read())
if "--publish" in sys.argv:
    if subprocess.run(["gh", "release", "view", "apple", *R], capture_output=True).returncode:
        subprocess.run(["gh", "release", "create", "apple", "--title", "Apple models", "--notes",
                        "Core ML parts for macOS and iOS: apple.txt and apple-models.txt list them.",
                        "--latest=false", *R])
    # The parts first, their list last, so a device never reads a list whose files are not up yet.
    subprocess.run(["gh", "release", "upload", "apple", *files, "--clobber", *R], check=True)
    subprocess.run(["gh", "release", "upload", "apple", f"{W}/upload/apple-models.txt", "--clobber", *R], check=True)
