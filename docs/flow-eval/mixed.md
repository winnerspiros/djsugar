# Flow set scorecard: mixed

7 songs heard, 6 transitions, 1 pass. Pass: hard cuts land B within 30 ms of A's grid beat, beat error < 20 ms where beat-matched, song played ≥ 60%, no loudness hole/bump > 3 dB, no clipping, no vocal clash > 2 s.

| # | A -> B | technique | bars | A mix at / out | B in | A played | tempo Δ% | key Δ | overlap s | beat ms (z) | cut ms | hole/bump dB | clip | clash s | judge | verdict |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | h01 house disclosure latch -> r01 hiphop kendrick humble | Fade | 4 | 0.92 / 0.94 | 0.01 | 0.94 | 22.6 | 4 | 4 | – (0.0) | – | 5.3/0.3 | 0 | 1.4 | 0.00 | FAIL: loudness hole 5.3 dB |
| 2 | r01 hiphop kendrick humble -> p01 pop weeknd blinding | Fade | 4 | 0.91 / 0.92 | 0.01 | 0.91 | 13.8 | 4 | 1 | – (–) | 99 | 7.0/1.7 | 0 | 0.0 | 0.00 | FAIL: hard cut lands B 99 ms off A's beat grid; loudness hole 7.0 dB |
| 3 | p01 pop weeknd blinding -> h02 house fisher losing it | Fade | 8 | 0.91 / 0.97 | 0.01 | 0.96 | 26.7 | 1 | 4 | – (–) | – | 5.3/-3.1 | 0 | 0.0 | 0.00 | FAIL: loudness hole 5.3 dB |
| 4 | h02 house fisher losing it -> r02 hiphop drake gods plan | Fade | 2 | 0.97 / 0.98 | 0.00 | 0.96 | 23.3 | 4 | 0 | – (–) | 106 | 2.3/0.0 | 0 | 0.0 | 0.99 | FAIL: hard cut lands B 106 ms off A's beat grid |
| 5 | r02 hiphop drake gods plan -> p02 pop dua levitating | Fade | 4 | 0.87 / 0.91 | 0.01 | 0.91 | 33.3 | 2 | 3 | – (–) | – | -1.3/1.1 | 0 | 0.0 | 0.00 | PASS |
| 6 | p02 pop dua levitating -> h03 house purple disco machine hypnotized | EchoOut | 8 | 0.87 / 0.91 | 0.04 | 0.90 | 5.1 | 1 | 3 | – (–) | – | 32.6/-5.4 | 0 | 0.1 | 1.00 | FAIL: loudness hole 32.6 dB |

Plans as Flow described them:

1. smooth fade 4b + reverbdown A@2+8
2. smooth fade 4b
3. smooth fade 8b
4. smooth fade 2b
5. smooth fade 4b + bridgeloop pads A@2+8 + Spiral A@1+12 + Hall A@1+12 + tempo bend A@2+8
6. echo out 8b + Shimmer A@4+16 + bassline pads A@0+16
