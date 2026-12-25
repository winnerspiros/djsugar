"""Mixed int8/int16 restorer for the NPU, from Qualcomm AI Hub's w8a8 and w8a16 QDQ exports of the same restorer
(quantize jobs calibrated on real song pieces): tensors matching the kept patterns keep 16-bit activations, the
rest take the 8-bit ones. Pure w8a8 lost much of the restoring on v73 and pure w8a16 was too slow there.

Usage: restorer_mix.py <w8a8 model.onnx> <w8a16 model.onnx> <out dir> [A|B|C|T|E|F]; then QDQ=<out dir> restorer_hub.py.
"""

import os
import re
import sys

import onnx

NORM = r"/n\d+/(Mul|Mul_1|ReduceSum|Add|Sqrt|Div)_output_0$"
ATT = r"/blocks\.\d+/(MatMul(_\d+)?|Mul_\d+|Softmax(_\d+)?)_output_0$"
TAIL = r"^(spec|out_updated|/net/head/Conv_output_0|/(Add|Add_1|Mul|Mul_1|Sub|Slice)_output_0)$"
# E and F also keep the full-resolution edge: the stem, head and outer encoder/decoder blocks (E), or all of it (F).
EDGE = r"^/net/(stem|head|enc1/enc1\.0|dec1/dec1\.1)/"
FULL = r"^/net/(stem|head|enc1|dec1|up1)/"
VARIANTS = {"A": [NORM], "B": [NORM, ATT], "C": [NORM, ATT, TAIL], "T": [TAIL], "E": [TAIL, EDGE], "F": [TAIL, FULL]}

A8, A16, OUT = sys.argv[1:4]
keep16 = [re.compile(p) for p in VARIANTS[sys.argv[4] if len(sys.argv) > 4 else "A"]]
# The w8a16 export is the base: its opset (21) is the one that takes 16-bit zero points.
m = onnx.load(A16)
eight = {i.name: i for i in onnx.load(A8, load_external_data=False).graph.initializer}
at = {i.name: k for k, i in enumerate(m.graph.initializer)}
moved = set()
for n in m.graph.node:
    if n.op_type != "QuantizeLinear" or n.input[0] in at or any(p.search(n.input[0]) for p in keep16):
        continue
    for name in n.input[1:3]:
        m.graph.initializer[at[name]].CopyFrom(eight[name])
    moved.add(n.input[0])
# Shape notes for the moved ones still give their quantized type as 16-bit; drop them.
stale = [v for v in m.graph.value_info if any(v.name.startswith(t + "_q") for t in moved)]
for v in stale:
    m.graph.value_info.remove(v)
os.makedirs(OUT, exist_ok=True)
onnx.save(m, os.path.join(OUT, "model.onnx"), save_as_external_data=True, location="model.data")
print(f"{len(moved)} activations to 8 bits")
