# tech_prior_export.py: the technique class prior as the app's DJGM tables (res/models/flow_technique.trees).
# Each class is a DJGB v1 table with no trees, base = ln P(class), so trees.rs's softmax returns the prior for any
# row. Counts are the 872 pilot changes of c_eval.py (q >= 0.3), add-one smoothed as c_eval's class prior.
# On DJ-held-out CV that prior scores log loss 1.142 / acc 0.500; the shrunk GBM 1.108 / 0.499 is not clearly
# better (and its probability-space shrink is not expressible as trees); the old trees scored 1.599.
# usage: python3 -I tech_prior_export.py OUT.trees
import struct, sys, math

TECH = ['cut', 'fade', 'eq_blend', 'filter', 'echo']
COUNTS = {'cut': 117, 'fade': 436, 'eq_blend': 273, 'filter': 46, 'echo': 0}
NF = 9


def prior():
    n = sum(COUNTS.values())
    return [(COUNTS[t] + 1) / (n + len(TECH)) for t in TECH]


def table(base):
    return b'DJGB' + struct.pack('<IIIId', 1, NF, 0, 0, base)


if __name__ == '__main__':
    parts = [table(math.log(p)) for p in prior()]
    out = b'DJGM' + struct.pack('<II', 1, len(parts)) + b''.join(struct.pack('<I', len(t)) + t for t in parts)
    open(sys.argv[1], 'wb').write(out)
    print(' '.join(f'{t}={p:.4f}' for t, p in zip(TECH, prior())), len(out), 'bytes')
