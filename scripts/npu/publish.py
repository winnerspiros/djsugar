"""Publishes dist/npu-<hexagon>/ to the `npu` release with the runtime for that generation: ONNX Runtime with its
QNN provider and QNN's HTP libraries, from their Maven packages. Each file is uploaded as `npu-<hexagon>-<name>`,
listed with its size and SHA-256 in `npu-<hexagon>.txt`, which the app reads first.
"""

import glob
import hashlib
import io
import os
import subprocess
import urllib.request
import zipfile

ORT = "https://repo1.maven.org/maven2/com/microsoft/onnxruntime/onnxruntime-android-qnn/1.29.0/onnxruntime-android-qnn-1.29.0.aar"
QNN = "https://repo1.maven.org/maven2/com/qualcomm/qti/qnn-runtime/2.52.0/qnn-runtime-2.52.0.aar"


def libs(url):
    with urllib.request.urlopen(url) as r:
        z = zipfile.ZipFile(io.BytesIO(r.read()))
    return {os.path.basename(n): z.read(n) for n in z.namelist() if n.startswith("jni/arm64-v8a/")}


dirs = sorted(glob.glob("dist/npu-v*"))
if not dirs:
    print("nothing compiled")
    raise SystemExit(0)
runtime = libs(ORT) | libs(QNN)
subprocess.run("gh release view npu >/dev/null 2>&1 || gh release create npu --prerelease --title 'NPU models' "
               "--notes 'The aligner for Snapdragon NPUs, by Hexagon generation'", shell=True, check=True)
for d in dirs:
    hexagon = d.split("-")[-1]
    gen = hexagon.upper()
    for n in ("libonnxruntime.so", "libQnnHtp.so", "libQnnSystem.so", f"libQnnHtp{gen}Stub.so", f"libQnnHtp{gen}Skel.so"):
        with open(os.path.join(d, n), "wb") as f:
            f.write(runtime[n])
    names = sorted(os.listdir(d))
    if not any(n.endswith(".onnx") for n in names):
        print(f"{hexagon}: nothing compiled, skipped")
        continue
    # Parts built by an earlier run (another script) stay listed: their files are still in the release.
    listed = subprocess.run(f"gh release download npu -p npu-{hexagon}.txt -O -", shell=True, capture_output=True,
                            text=True).stdout
    lines = [line for line in listed.splitlines()
             if line.split(" ")[0] not in names and not line.startswith("scnet")]
    for n in names:
        data = open(os.path.join(d, n), "rb").read()
        lines.append(f"{n} {len(data)} {hashlib.sha256(data).hexdigest()}")
        os.rename(os.path.join(d, n), f"dist/npu-{hexagon}-{n}")
    with open(f"dist/npu-{hexagon}.txt", "w") as f:
        f.write("\n".join(lines) + "\n")
    files = [f"dist/npu-{hexagon}-{n}" for n in names] + [f"dist/npu-{hexagon}.txt"]
    subprocess.run(["gh", "release", "upload", "npu", "--clobber", *files], check=True)
    print(f"published {hexagon}: {len(names)} files")
