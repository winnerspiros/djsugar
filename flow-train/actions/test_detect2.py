"""v3 detector checks on made-up signals: python -m unittest test_detect2 (numpy only)."""
import unittest

import numpy as np

import detect2 as D2


class V3(unittest.TestCase):
    beat = 0.5 * D2.FFPS  # 120 bpm, fine frames

    def test_a_quarter_beat_gate_is_found_at_its_division(self):
        t = np.arange(int(4 * self.beat))
        x = np.where((t % (self.beat / 4)) < self.beat / 8, 0.0, -30.0)
        amp, div = D2.gate_mod(x - x.mean(), self.beat)
        self.assertEqual(div, 4)
        self.assertGreater(amp, 15)

    def test_a_slowdown_into_silence_is_a_brake(self):
        n = 80
        rate = np.concatenate([np.ones(40), np.linspace(0.9, 0.3, 24), np.full(16, -0.6)])
        on = np.arange(n) < 64
        kind, _ = D2.classify_rate(rate, np.full(n, 0.9), np.full(n, 0.5), 20, on)
        self.assertEqual(kind, "brake")

    def test_irregular_cuts_are_cuts_and_not_periodic(self):
        x = np.zeros(int(8 * self.beat))
        for a, b in ((100, 120), (150, 160), (190, 230), (260, 270)):
            x[a:b] = -40
        (ca, cb, n, periodic, depth), = D2.cuts(x, int(self.beat))
        self.assertEqual((ca, n, periodic), (100, 4, False))
        self.assertGreater(depth, 30)

    def test_fine_env_follows_a_burst(self):
        y = np.zeros(22050, np.float32)
        y[11025:12025] = 1.0
        e = D2.fine_env(y)
        self.assertAlmostEqual(float(e[(11025 + 500) // D2.FHOP]), 1.0, places=3)
        self.assertEqual(float(e[10]), 0.0)

    def test_a_moving_comb_has_a_bigger_profile_than_a_still_one(self):
        rng = np.random.default_rng(0)
        E = rng.uniform(0.5, 1.5, (D2.NLF, 1)) * np.ones((D2.NLF, 64))
        f = np.arange(D2.NLF)[:, None]
        moving = E * (1 + 0.9 * np.cos(2 * np.pi * f / 6 + np.arange(64)[None, :] / 5))
        still = E * (1 + 0.9 * np.cos(2 * np.pi * f / 6))
        self.assertGreater(D2.mod_profile(moving, E, 0, 64).mean(), 2 + D2.mod_profile(still, E, 0, 64).mean())


if __name__ == "__main__":
    unittest.main()
