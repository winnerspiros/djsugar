# How often Flow puts an effect on a seam (fx_rate.json)

Fit by `flow-train/scripts/fxrate_rows.py` + `fxrate_fit.py` on the v4 decode (pilot labels `plab_final.jsonl`
joined to `events_v4.jsonl.gz`): 4,480 seams of 804 DJs, 271 with an effect (239 filters, 32 thrown tails).
L2 logistic on: genre group, tempo gap (octave folded), key distance, singing over the seam, how far A's level
falls over it (dead outro), how far B lifts it, overlap length, and where in each song it sits.

Held-out by DJ (5 folds), log loss of "effect or not":

| genre  | seams | effects | model  | global rate | per-genre rate |
|--------|------:|--------:|-------:|------------:|---------------:|
| all    | 4480  | 271     | 0.2201 | 0.2286      | 0.2289         |
| house  | 2029  | 125     | 0.2257 | 0.2315      | 0.2323         |
| techno | 1206  | 65      | 0.2030 | 0.2106      | 0.2135         |
| dnb    | 719   | 60      | 0.2776 | 0.2920      | 0.2894         |
| trance | 173   | 6       | 0.1453 | 0.1566      | 0.1561         |
| other  | 159   | 10      | 0.2208 | 0.2350      | 0.2363         |
| disco  | 105   | 1       | 0.0662 | 0.0882      | 0.0593         |
| pop    | 51    | 3       | 0.2163 | 0.2236      | 0.2366         |
| bass   | 38    | 1       | 0.1382 | 0.1359      | 0.1469         |

Ships (beats the global rate overall and in 7 of 8 genres; bass, 38 seams, is a tie). What the data says: longer
overlaps and leaving A earlier carry more effects, a dying A or a quieter B a little more, DnB and house more than
disco or trance; singing slightly fewer. Tempo and key gaps are barely seen in these mixes (DJs pick matching
pairs), so the model leans on Flow's own safety rules there. Loops and washes are not read by the seam decoder:
the app splits the learned effect chance by the move prior's global shares for those.
