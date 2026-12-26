# Flow set scorecard: mixed

7 songs heard, 6 transitions, 1 pass. Pass: hard cuts land B within 30 ms of A's grid beat, beat error < 20 ms where beat-matched, song played ≥ 60%, no loudness hole/bump > 3 dB, no clipping, no vocal clash > 2 s.

| # | A -> B | technique | bars | A mix at / out | B in | A played | tempo Δ% | key Δ | overlap s | beat ms (z) | cut ms | hole/bump dB | clip | clash s | judge | verdict |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | h01 house disclosure latch -> r01 hiphop kendrick humble | Fade | 6 | 0.92 / 0.96 | 0.02 | 0.96 | 22.6 | 4 | 3 | – (–) | – | 8.5/-0.1 | 0 | 0.4 | 0.00 | FAIL: loudness hole 8.5 dB |
| 2 | r01 hiphop kendrick humble -> p01 pop weeknd blinding | Fade | 4 | 0.91 / 0.92 | 0.01 | 0.90 | 13.8 | 4 | 1 | – (–) | 50 | -0.8/1.7 | 0 | 0.0 | 0.06 | FAIL: hard cut lands B 50 ms off A's beat grid |
| 3 | p01 pop weeknd blinding -> h02 house fisher losing it | Fade | 8 | 0.91 / 0.96 | 0.02 | 0.96 | 26.7 | 1 | 2 | – (–) | – | 0.1/-4.2 | 0 | 0.0 | 0.14 | PASS |
| 4 | h02 house fisher losing it -> r02 hiphop drake gods plan | Fade | 5 | 0.93 / 0.96 | 0.01 | 0.94 | 23.3 | 4 | 0 | – (–) | 209 | 4.0/0.4 | 0 | 0.0 | 1.00 | FAIL: hard cut lands B 209 ms off A's beat grid; loudness hole 4.0 dB |
| 5 | r02 hiphop drake gods plan -> p02 pop dua levitating | Fade | 4 | 0.87 / 0.91 | 0.06 | 0.90 | 33.3 | 2 | 2 | – (–) | 192 | -1.1/8.1 | 0 | 0.0 | 0.00 | FAIL: hard cut lands B 192 ms off A's beat grid; loudness bump +8.1 dB |
| 6 | p02 pop dua levitating -> h03 house purple disco machine hypnotized | EchoOut | 1 | 0.93 / 0.91 | 0.01 | 0.85 | 5.1 | 1 | 0 | – (–) | 182 | 64.4/-64.9 | 0 | 0.0 | 1.00 | FAIL: hard cut lands B 182 ms off A's beat grid; loudness hole 64.4 dB |

Plans as Flow described them:

1. smooth fade 6b + reverbdown A@5+8
2. smooth fade 4b + riser pads A@0+2 + Drive A@3+4
3. smooth fade 8b
4. smooth fade 5b
5. smooth fade 4b + lpfecho A@2+8 + Reverb A@1+12
6. echo out 1b + Bitcrusher A@0+4 + riser pads A@0+4
