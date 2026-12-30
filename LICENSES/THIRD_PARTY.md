# Third-party code and designs

No third-party source code is copied into this repository's audio effects. Each effect is written here from
published designs; where a design came from someone else's work, it is listed with that work's licence.

| Effect (crates/port/engine/src/effects) | Design after | Licence of the reference |
|---|---|---|
| Reverb (plate) | J. Dattorro, "Effect Design, Part 1", JAES 45(9), 1997 | published paper |
| Hall | Signalsmith Audio, "Let's write a reverb" (FDN with Hadamard mixing) | MIT |
| Drive | Signalsmith Basics, Crunch (oversampled smooth saturator) | MIT |
| Chorus | Signalsmith Basics, Chorus | MIT |
| Filter, Ladder | V. Zavalishin, "The Art of VA Filter Design" (TPT state-variable and ladder) | published book |
| Echo feedback saturation | Parker, Zavalishin, Le Bivic, "Reducing the aliasing of nonlinear waveshaping using continuous-time convolution", DAFx 2016 | published paper |
| Bitcrusher hold | Välimäki, Huovilainen, "Antialiasing oscillators in subtractive synthesis", IEEE SPM 2007 (polyBLEP) | published paper |
