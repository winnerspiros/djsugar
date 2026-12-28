# technique_io.py: the app's DJGM tree tables (flow_technique.trees) scored as trees.rs does (from technique_train.py).
import struct
import numpy as np


def read_multi(path):
    b = open(path, "rb").read(); n = struct.unpack_from("<I", b, 8)[0]; at = 12; tabs = []
    for _ in range(n):
        ln = struct.unpack_from("<I", b, at)[0]; part = b[at + 4:at + 4 + ln]; at += 4 + ln
        _, nf, nt, nn, base = struct.unpack_from("<IIIId", part, 4)
        roots = struct.unpack_from(f"<{nt}I", part, 28); o = 28 + 4 * nt
        nodes = [struct.unpack_from("<IfII", part, o + 16 * i) for i in range(nn)]
        tabs.append((base, roots, nodes))

    def P(X):
        L = np.zeros((len(X), len(tabs)))
        for c, (base, roots, nodes) in enumerate(tabs):
            for j, x in enumerate(X):
                s_ = base
                for r in roots:
                    i = r
                    while nodes[i][0] != 0xFFFFFFFF:
                        f, t, l, rr = nodes[i]; i = l if np.float32(x[f]) <= np.float32(t) else rr
                    s_ += nodes[i][1]
                L[j, c] = s_
        L -= L.max(1, keepdims=True); E = np.exp(L); return E / E.sum(1, keepdims=True)
    return P
