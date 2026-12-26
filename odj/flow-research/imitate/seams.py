"""Seam table from djmix/transitions (64,748 real transitions): offline only, numpy + pyarrow.

Per transition it keeps what the metadata can tell without the mix audio:
  ov    audible overlap in bars, from the cue points (A's last matched beat minus B's first), not the DTW span
        (`overlap_beats`), which runs ~15 bars long because the warp keeps matching A's tail under B.
  lead  bars of B heard before A's cue-out minus overlap, i.e. B's intro beats played before A starts to go
  a_out A's cue-out as a share of A (where in A the DJ leaves)
  b_in  B's cue-in as a share of B (where in B the DJ enters; 0 is the top, more is a mid-song or hook entry)
  key   key change in semitones (signed, -6..5)
  rate  B's warp rate over the overlap (mix beats a track beat), tempo nudge
  stall share of B's warp in the overlap where the track stalls while the mix runs (a loop or roll)
  back  share where the warp runs backwards (a scratch or a rewind)
Usage: python -I seams.py OUT.tsv PARQUET...
"""
import sys

import numpy as np
import pyarrow.parquet as pq

COLS = [
    "tran_id", "overlap_beats", "mix_cue_in_beat_next", "mix_cue_out_beat_prev", "track_cue_out_beat_prev",
    "track_cue_in_beat_next", "total_wpt_prev", "total_wpt_next", "key_change_next", "match_rate_prev",
    "match_rate_next", "wp_raw_next",
]


def warp(wp, lo, hi):
    """Rate, stall and backward shares of a raw warp path (mix, track) pairs in half beats, inside mix [lo, hi]."""
    if not wp:
        return 1.0, 0.0, 0.0
    a = np.asarray(wp, dtype=np.int64)[::-1]
    m = (a[:, 1] >= lo) & (a[:, 1] <= hi)
    a = a[m]
    if len(a) < 4:
        return 1.0, 0.0, 0.0
    dm = np.diff(a[:, 1])
    dt = np.diff(a[:, 0])
    run = dm > 0
    n = max(1, int(run.sum()))
    stall = float(((dt == 0) & run).sum()) / n
    back = float(((dt < 0) & run).sum()) / n
    span_m = a[-1, 1] - a[0, 1]
    span_t = a[-1, 0] - a[0, 0]
    rate = float(span_m / span_t) if span_t > 0 else 1.0
    return rate, stall, back


def main():
    out = open(sys.argv[1], "w")
    out.write("id\tov\tdtw\tlead\ta_out\tb_in\tkey\trate\tstall\tback\n")
    kept = seen = 0
    for path in sys.argv[2:]:
        f = pq.ParquetFile(path)
        for g in range(f.num_row_groups):
            t = f.read_row_group(g, columns=COLS).to_pydict()
            for i in range(len(t["tran_id"])):
                seen += 1
                if min(t["match_rate_prev"][i], t["match_rate_next"][i]) < 0.5:
                    continue
                ov = (t["mix_cue_out_beat_prev"][i] - t["mix_cue_in_beat_next"][i]) / 4.0
                if not -4.0 <= ov <= 64.0:
                    continue
                na = max(1, t["total_wpt_prev"][i] // 2)
                nb = max(1, t["total_wpt_next"][i] // 2)
                lo = 2 * t["mix_cue_in_beat_next"][i]
                hi = 2 * t["mix_cue_out_beat_prev"][i]
                rate, stall, back = warp(t["wp_raw_next"][i], lo, max(hi, lo + 8))
                k = t["key_change_next"][i]
                k = ((k + 6) % 12) - 6
                row = [
                    t["tran_id"][i], ov, t["overlap_beats"][i] / 4.0, 0.0,
                    t["track_cue_out_beat_prev"][i] / na, t["track_cue_in_beat_next"][i] / nb, k, rate, stall, back,
                ]
                out.write("\t".join(f"{v:.3f}" if isinstance(v, float) else str(v) for v in row) + "\n")
                kept += 1
    print(f"kept {kept} of {seen}", file=sys.stderr)


if __name__ == "__main__":
    main()
