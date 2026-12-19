"""What the NPU scripts share: the devices to build for and where each build is kept."""

import os

import qai_hub as hub


def every_npu():
    """One device per Hexagon NPU generation, v69 on (v68 takes no floating point) (QNN's HTP): a build for each serves every phone, tablet, laptop
    and board with that generation, so between them they cover every Snapdragon that has one."""
    picked = {}
    for d in hub.get_devices():
        a = d.attributes
        hexagon = next((x for x in a if x.startswith("hexagon:v")), None)
        if hexagon and int(hexagon[9:]) >= 69:
            os_ = next((x for x in a if x.startswith("os:")), "os:?")
            # The systems the app ships on: phones and tablets, and Windows on Snapdragon laptops.
            if os_ not in ("os:android", "os:windows"):
                continue
            picked.setdefault((hexagon, os_), d)
    for (h, o), d in sorted(picked.items()):
        print(f"target {h} {o}: {d.name}")
    return list(picked.values())


def keep(target, part, hexagon):
    """Into dist/npu-<hexagon>/: the part as `<part>.onnx` with its context binary as `<part>.bin` (both parts come
    as `model.onnx` and `model.bin`, so the reference inside is renamed too)."""
    import tempfile
    import zipfile

    import onnx

    out = f"dist/npu-{hexagon}"
    os.makedirs(out, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        got = target.download(os.path.join(tmp, part))
        with zipfile.ZipFile(got) as z:
            names = [n for n in z.namelist() if not n.endswith("/")]
            [onnx_name] = [n for n in names if n.endswith(".onnx")]
            [binary] = [n for n in names if not n.endswith(".onnx")]
            m = onnx.load_from_string(z.read(onnx_name))
            for node in m.graph.node:
                for a in node.attribute:
                    if a.name == "ep_cache_context":
                        a.s = f"./{part}.bin".encode()
            # A part whose outputs come renamed output_<k> lists them in k order: an app reading by place gets them right.
            outs = list(m.graph.output)
            if all(o.name.rsplit("_", 1)[-1].isdigit() for o in outs):
                outs.sort(key=lambda o: int(o.name.rsplit("_", 1)[1]))
                del m.graph.output[:]
                m.graph.output.extend(outs)
            onnx.save(m, os.path.join(out, f"{part}.onnx"))
            with z.open(binary) as src, open(os.path.join(out, f"{part}.bin"), "wb") as dst:
                while chunk := src.read(1 << 24):
                    dst.write(chunk)
