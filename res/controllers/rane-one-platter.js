// Rane One (MK1) platter core (docs/spec.md §4, docs/plans/2026-10-19-M4-platter-core.md): decoding and wrap
// handling (M4-03), the speed estimator (M4-05), and the platter state machine with the hybrid switch-over decision
// (M4-06; D24 for a takeover after a host-side stall). Pure: it uses no Mixxx global and no loader syntax, so Node
// tests load this file as is (tests/helpers/load-platter.mjs) and tests/platter-pure.test.mjs keeps it that way.
//
// "Capture" below is captures/2026-10-19-quick/platter.jsonl (one deck, analysed in
// docs/research/2026-10-19-quick-capture-analysis.md, decision D19); "census NN" is take NN of
// captures/2026-10-23-census/ (docs/research/2026-10-24-census-analysis.md). Constants in RaneOnePlatter.DEFAULTS:
//   TICKS_PER_REV 3600          census 09 and 13 (ten turns mark to mark): +35,994 ticks on deck 1 after the start
//                               backlog, +35,987 on deck 2, 3584 excluded; census 15 and 21 (motor, both decks): the
//                               per-tick interval's once-per-revolution pattern repeats every 3600.0 ticks, 3598
//                               excluded (tools/analyze-platter --period; deck 1 +-0.2, deck 2 +-0.5).
//   TIMER_HZ 2822400            census 15 (deck 1) and 21 (deck 2), motor phase 4-63 s: 2,822,403 and 2,822,501 timer
//                               counts per host second (tools/analyze-platter); 15 reads about 2,822,497 with the
//                               two intervals its mis-timed -1s lost (D28) put back, so the decks agree within a few
//                               ppm, all within 0.004 % of the value. The quick capture read 2,822,469.
//   TICK_MOD 128                capture, census 07 and 12: CC 6 is a 7-bit running tick counter wrapping 127 -> 0
//                               forward and 0 -> 127 backward on both decks (D19).
//   TIMER_MOD 16384             capture, census 07, 12 and 21: the pitch bend is a 14-bit timestamp on both decks,
//                               rising even when ticks fall (capture 9-15 s; census 15, deck 1 running backward).
//   RPM_33 100/3                the nominal speed. census 15, 19, 20, 23, 25 (deck 1): 33.31-33.32 rpm at pitch
//                               centre; 21, 24, 33, 34 (deck 2): 33.24-33.28. Neither motor runs at exactly 100/3;
//                               a per-deck trim of expectedRatio is M7's call.
//   RPM_45 45                   UNVERIFIED and unused (D26): 45 rpm is a Serato software setting (census 16 and 22
//                               are not data), so no take and no round 2 step can give it; it needs Serato's traffic.
//   TIMER_MARKER_MIN 16382      capture: unsigned deltas 16383 (274x) and 16382 (7x) read as "5.8 ms or more", a
//                               saturating counter. census 07, 12 and 29 (check 2): saturation confirmed, the deltas
//                               just under it (16338-16373) sit beside -1s, -2 acts as a marker too (22 of 23 follow
//                               a -1), and the -1s device time can test read 0.80-0.99 of the limit, except 3.
//   MARKER_GLITCH_FRACTION 0.25 new in M5-07 (D28). census 08 (4.284 s), 15 (5.207, 37.989 s): a -1 ~1 ms after a
//                               timed delta, on a backward pass through CC 0, whose last per-tick interval times its
//                               ticks reads 0.17-0.18 of TIMER_MARKER_MIN: the device mis-timed one message. Every
//                               other -1 after a timed delta in the 23 platter takes reads 0.69 or more (18 at
//                               2.710 s, after a 20 ms host gap). Under this fraction, within half the timestamp's
//                               span of host time, the decoder marks the sample untrusted instead of a marker.
//   PAIR_WINDOW_US 2000         capture: every CC 6 is followed by its pitch bend within 1 ms (29,248 of 29,323 in
//                               the same host millisecond). Every census platter take: at most 279 us (23 at
//                               52.341 s), 178 us or less in the others, start backlog left out.
//   TIMER_GAP_MAX_US 20000      every census platter take: the largest host gap before a valid delta is 15.2 ms
//                               (census 18 at 2.690 s), then 12.0 ms (32 at 3.364 s), 9.4 ms or less elsewhere; the
//                               gap after a start backlog (1.8 s in 15, 2.1 s in 21) is untrusted, as it should be.
//   WRAP_JUMP 1.8               capture: the per-tick device interval never shrinks more than 1.40x from one timed
//                               delta to the next; a wrap behind lost messages shrinks it 2x or more. Every census
//                               platter take: after a host gap of 2.9 ms or more (where the check applies) it shrinks
//                               1.48x at most (32 at 3.387 s; 08 1.29x, 29 1.34x), so the check fired 0 times; faster
//                               scratches shrink it up to 2.63x (29 at 1.359 s) but come under 2.9 ms apart, and so
//                               does the start backlog (17: 21.44x in its first ms). The decoder's stats maxShrink and
//                               maxGapShrink keep these (tools/platter-run-all prints them, M5-08). No take lost a
//                               message, so a real wrap is UNVERIFIED (not a round 2 item: M7 sees how Mixxx delivers).
//   FILTER "one-euro"           D22: the plan's pick rule (smaller scratch lag) on tests/helpers/filter-bench.mjs.
//   EURO_MIN_CUTOFF_HZ 1, EURO_BETA 10, EURO_D_CUTOFF_HZ 20, and the alternative AB_ALPHA 0.5, AB_BETA 0.1:
//                               grid-searched on synthetic data (D22). census 15, 4-63 s: the 1-Euro reads -1.0030 to
//                               -0.9968; 21 follows deck 2's sags (0.9755-1.0032); 18 and 32 peak at -2.154 and -2.346
//                               against -2.156 and -2.349 per message. The scratch lag in 08 and 29 is UNVERIFIED (a
//                               hand take has no true speed to lag behind, so no round 2 step can give it). AB_ALPHA
//                               and AB_BETA are UNVERIFIED: the alpha-beta was not re-run (unused, not a round 2
//                               item). Torque HIGH is UNVERIFIED (round 2 steps 6 and 7).
// The glue passes one config object to all three factories: TIMER_HZ, TIMER_MARKER_MIN and TIMER_GAP_MAX_US (decoder
// and estimator), STALL_MS, TICKS_PER_REV and rpm (estimator and state machine) must agree (M4-08 review #4).
// There is no speed limit for timing: a valid timer delta is timed however slow (D23), because below 0.086 of
// 33 1/3 every delta is a saturation marker anyway (capture, D20).
//   ccStatus 0xB0, cc 6, pbStatus 0xE0 (createDecoder options, not in DEFAULTS): capture, deck 1 on MIDI channel 1.
//                               Deck 2 is 0xB1, cc 6, 0xE1: census 12, 13 and 21, the same pairing and timer on
//                               MIDI channel 2. Shift held (census 11, 30) changes nothing; no touch message (10, 14).
// The estimator and state-machine constants were plan choices over the quick capture (M4); M5-07 checked each against
// the census (docs/plans/2026-10-24-M5-truth.md, Constants to re-check) and none changed. Everything is at torque LOW,
// the only setting captured. D25 (configurable switch-over): RaneOnePlatter.TUNABLE names the keys a user may tune,
// TAKEOVER_TOL, HANDBACK_TOL, TAKEOVER_MS, SETTLE_MS, HELD_RATIO, HELD_EXIT_RATIO, STALL_MS, STOP_MS, SPINUP_MS,
// HELD_START_MS and BACKSPIN_RATIO (M7 exposes them as Mixxx controller settings). An invalid value falls back to its
// default; a hysteresis pair out of order (HANDBACK_TOL not under TAKEOVER_TOL, HELD_EXIT_RATIO not over HELD_RATIO,
// BACKSPIN_RATIO not under BACKSPIN_EXIT_RATIO) falls back to both defaults.
//   HOST_WINDOW_MS 200          census 17 and 31 (held): at most 0.0175 over 200 ms windows; the stopped tails of 19,
//                               20, 33 and 34 at most 0.0150 (0.0200 at the end of 20's spin-down).
//   TAKEOVER_TOL 0.03           D25. census 21: deck 2's sags reach 0.9755, 0.55 % inside it (no takeover in 21; a
//                               setting under about 0.025 would hand deck 2 to the platter in them). census 25: deck 1
//                               dips to 0.9930. census 23, expectedRatio from the fader 35 ms late: 1.65 % held 10 ms.
//   HANDBACK_TOL 0.01           D25. The state machine compares r/e - 1 with e = 1 (no motor trim, D27). census 15:
//                               deck 1's 50 ms windows within -0.30/+0.26 % of 1.0; 21: 45 of deck 2's 1,180 leave
//                               1 % off 1.0, all slow (its slow run, mean 0.99820, and its sags; 20 leave 1 % off the
//                               mean). census 18: the 1.8 % overshoot after a backspin holds handback off 595 ms.
//   TAKEOVER_MS 10              D25. census 23 (expectedRatio from the fader 35 ms late): the largest deviation held
//                               10 ms is 1.65 %, so no takeover; 17, 31 (held), 18 and 32 (backspins): every grab
//                               taken over, no control flip under 20 ms.
//   SETTLE_MS 150               D25. census 21 (motor_at_speed 2.526 s, 150 ms after 0.99), 31 (release: settling
//                               9.275 s, motor_at_speed 9.592 s), 32 (150 ms), 18 (595 ms through the overshoot).
//   SPINUP_MS 1000              D25. census 20, 21, 23, 24, 25, 34: Play to 0.99 in 261-272 ms; 15 (reverse) 491 ms.
//                               Torque LOW only; torque HIGH is UNVERIFIED (round 2 steps 6 and 7).
//   HELD_RATIO 0.1              D25. census 17 (deck 1) and 31 (deck 2), held: at most 0.0175 over 200 ms windows.
//                               Torque HIGH and a hand on the platter edge are UNVERIFIED (round 2 steps 6 and 7).
//   HELD_EXIT_RATIO 0.2         D25. census 17, 31: never approached while held (hysteresis above HELD_RATIO).
//   BACKSPIN_RATIO -0.5         D25. census 18 (peak -2.154) and 32 (-2.346): each caught 4 and 38 ms after -0.4.
//   BACKSPIN_EXIT_RATIO -0.4    census 18 and 32: each backspin ended once; 18's 406 ms drag between -0.5 and -0.4
//                               stayed in backspin.
//   STALL_MS 50                 D25. census 17 and 31: held pairs come 40-48 ms apart at the median, up to 515 ms,
//                               and held stays held (17 2.817-7.811 s, 31 4.017-9.228 s). It also decides which
//                               takeovers count as a host-side stall (D24); a real host stall is UNVERIFIED (M7, not
//                               a round 2 item).
//   HELD_START_MS 150           D25. census 15, 20, 21, 23, 24, 25, 34: Play to 0.1 in 24-49 ms, so a free platter is
//                               not read as held. A record held through Play (T5a, and T6's timeout) is in no take:
//                               every grab came with the motor already running (T7, T10) and is UNVERIFIED (round 2
//                               step 2). Torque HIGH is UNVERIFIED (round 2 steps 6 and 7).
//   STOPPED_RATIO 0.03          census 19, 20, 33, 34: after each stop the platter rolls back up to 13 ticks at
//                               0.0150 or less, then goes silent: motion, not noise (check 3).
//   STOP_MS 250                 D25. census 19 and 20: stopped within the roll-back (8.040 s, 18.786 s).
//   MOVE_RATIO 0.05             census 19, 20, 33, 34: 3.3x above the roll-back; the other deck's stray pairs in 23-25
//                               are start backlogs and 26's lone deck 1 pair (17.257 s) a bump, not creep.
//   BURST_MS 20                 UNVERIFIED, not a round 2 item (M7: how Mixxx hands a stall's backlog to the
//                               script): D24's burst window. A backlog spread at 50 us per message (8 ms for 80 ms)
//                               needs more than 2 ms. No take can show it: M7 measures it in Mixxx.
//   RETARGET_MS 0 (off)         census 23, 24, with expectedRatio following the fader: 50-300 ms remove no takeover
//                               but at one fader delay (25 ms, deck 2 6 -> 5; none at 0, 35, 45, 50 ms), because a
//                               moving fader sends a new value every 6-8 ms (median) and RETARGET_MS keeps only the one
//                               before the last. Stays 0; the lag is FADER_LAG_MS's (M5-06, D27).
//   FADER_LAG_MS 35             census 23, 24: for the glue (M7), how late to read the pitch fader for expectedRatio.
//                               The motor follows the fader 25 ms (deck 1) / 45 ms (deck 2) behind it by device time,
//                               and the estimator 35 / 55 ms. At 35 ms take 23 has no takeover and its largest
//                               deviation held 10 ms is 1.65 % (3.79 % read now, 2.28 % at 25 ms) against
//                               TAKEOVER_TOL 3 %; deck 2's takeovers (5-7 entries to scratching at 0-50 ms; 5
//                               hand-overs to the platter at 35 ms in platter-run-all) are its slow-end sag, which no
//                               delay removes. Slow sweeps only (<= 0.074 of ratio per 100 ms): UNVERIFIED for a fast
//                               move (round 2 step 8).
//   MOTOR_RANGE 0.5             census 23 (deck 1), 24 (deck 2): the fader's ends turn the platter at 0.5x and
//                               1.5x of its centre speed (deck 1 within 0.21 % in all three sweeps; deck 2's top and
//                               centre within 0.5 %, its bottom sags to 0.46x: torque LOW), whatever Range is set to.
//   FADER_DIRECTION 1           census 23, 24: 16383 (CC 9 = 127, CC 41 = 127) is the fast end; which physical end
//                               that is (top or bottom) is UNVERIFIED (round 2 step 8). -1 would make 0 the fast end.

var RaneOnePlatter = (function() {
    "use strict";

    const DEFAULTS = Object.freeze({
        TICKS_PER_REV: 3600,
        TIMER_HZ: 2822400,
        TICK_MOD: 128,
        TIMER_MOD: 16384,
        RPM_33: 100 / 3,
        RPM_45: 45,
        TIMER_MARKER_MIN: 16382,
        MARKER_GLITCH_FRACTION: 0.25,
        PAIR_WINDOW_US: 2000,
        TIMER_GAP_MAX_US: 20000,
        WRAP_JUMP: 1.8,
        HOST_WINDOW_MS: 200,
        TAKEOVER_TOL: 0.03,
        HANDBACK_TOL: 0.01,
        TAKEOVER_MS: 10,
        SETTLE_MS: 150,
        SPINUP_MS: 1000,
        HELD_RATIO: 0.1,
        HELD_EXIT_RATIO: 0.2,
        BACKSPIN_RATIO: -0.5,
        BACKSPIN_EXIT_RATIO: -0.4,
        STALL_MS: 50,
        HELD_START_MS: 150,
        STOPPED_RATIO: 0.03,
        STOP_MS: 250,
        MOVE_RATIO: 0.05,
        RETARGET_MS: 0,
        BURST_MS: 20,
        FADER_LAG_MS: 35,
        MOTOR_RANGE: 0.5,
        FADER_DIRECTION: 1,
        FILTER: "one-euro",
        EURO_MIN_CUTOFF_HZ: 1,
        EURO_BETA: 10,
        EURO_D_CUTOFF_HZ: 20,
        AB_ALPHA: 0.5,
        AB_BETA: 0.1,
    });

    const isInt = function(x, min, max) {
        return typeof x === "number" && Number.isInteger(x) && x >= min && x <= max;
    };
    const isPositiveInt = function(x) {
        return isInt(x, 1, Number.MAX_SAFE_INTEGER);
    };
    const isPositive = function(x) {
        return typeof x === "number" && Number.isFinite(x) && x > 0;
    };
    const isNonNegative = function(x) {
        return typeof x === "number" && Number.isFinite(x) && x >= 0;
    };
    const isNegative = function(x) {
        return typeof x === "number" && Number.isFinite(x) && x < 0;
    };
    const isNonPositive = function(x) {
        return typeof x === "number" && Number.isFinite(x) && x <= 0;
    };

    // config[key] if it passes `valid`, otherwise the fallback. A bad or missing config means all defaults.
    const option = function(config, key, valid, fallback) {
        try {
            if (config === null || typeof config !== "object" || Array.isArray(config)) {
                return fallback;
            }
            const value = config[key];
            return valid(value) ? value : fallback;
        } catch (ignored) {
            return fallback;
        }
    };

    // Decoder (plan: Decoder). feed() takes one message's bytes and the host time in µs and returns null or one
    // sample {ticks, timer, hostTimeUs}: ticks unwrapped from CC 6, timer the device clock unwrapped from the
    // pitch bend (null when the CC had none), hostTimeUs the CC's host time. A CC is held until its pitch bend
    // arrives within PAIR_WINDOW_US; the next CC, a late pitch bend or flush() releases it with timer null.
    const createDecoder = function(config) {
        const ccStatus = option(config, "ccStatus", function(x) { return isInt(x, 0x80, 0xff); }, 0xb0);
        const ccNumber = option(config, "cc", function(x) { return isInt(x, 0, 127); }, 6);
        const pbStatus = option(config, "pbStatus", function(x) { return isInt(x, 0x80, 0xff); }, 0xe0);
        const tickMod = option(config, "TICK_MOD", isPositiveInt, DEFAULTS.TICK_MOD);
        const timerMod = option(config, "TIMER_MOD", isPositiveInt, DEFAULTS.TIMER_MOD);
        const markerMin = option(config, "TIMER_MARKER_MIN", isPositiveInt, DEFAULTS.TIMER_MARKER_MIN);
        const pairWindowUs = option(config, "PAIR_WINDOW_US", isNonNegative, DEFAULTS.PAIR_WINDOW_US);
        const gapMaxUs = option(config, "TIMER_GAP_MAX_US", isNonNegative, DEFAULTS.TIMER_GAP_MAX_US);
        const wrapJump = option(config, "WRAP_JUMP", isPositive, DEFAULTS.WRAP_JUMP);
        const glitchFraction = option(config, "MARKER_GLITCH_FRACTION", function(x) {
            return isNonNegative(x) && x < 1;
        }, DEFAULTS.MARKER_GLITCH_FRACTION);
        // Half the time the timestamp spans (2.9 ms): a host gap this long may hide a wrap behind lost messages.
        const wrapGapUs = 1e6 * timerMod / option(config, "TIMER_HZ", isPositive, DEFAULTS.TIMER_HZ) / 2;

        const stats = {
            samples: 0,
            orphanPitchBends: 0,
            nullTimers: 0,
            markers: 0,
            timerErrors: 0,
            untrustedTimers: 0,
            malformed: 0,
            clockSteps: 0,
            glitchMarkers: 0,
            // The largest shrink of the per-tick device interval from one timed delta to the next, and the
            // largest after a host gap of wrapGapUs or more (the ones the WRAP_JUMP check judges), with the
            // host time of each (M5-08).
            maxShrink: 0,
            maxShrinkUs: null,
            maxGapShrink: 0,
            maxGapShrinkUs: null,
        };
        let lastHostUs = -Infinity;
        let hostOffsetUs = 0; // absorbs host clocks stepping backwards (D21)
        let lastCc = null;
        let ticks = 0;
        let lastPb = null;
        let lastPbHostUs = 0;
        let lastPbTicks = 0;
        let lastPerTick = null; // device counts per tick of the last timed delta, null after any other
        let timer = 0;
        // A dropped pitch bend's delta was untimed, so the next sample must be too: null, "marker" or "untrusted".
        let tainted = null;
        let untrusted = false; // the last pitch bend's timer has no device time behind it (not a marker)
        let pendingCc = null; // {ticks, hostTimeUs} of a CC waiting for its pitch bend

        const malformed = function() {
            stats.malformed++;
            return null;
        };

        // `untrusted: true` marks a sample whose timer is -1 for want of device time (a host gap or an unwrap
        // error), so the estimator can tell it from a saturation marker, which does say something (D23).
        const emit = function(cc, sampleTimer) {
            pendingCc = null;
            stats.samples++;
            if (sampleTimer === null) {
                stats.nullTimers++;
                return {ticks: cc.ticks, timer: null, hostTimeUs: cc.hostTimeUs};
            }
            if (untrusted) {
                return {ticks: cc.ticks, timer: sampleTimer, hostTimeUs: cc.hostTimeUs, untrusted: true};
            }
            return {ticks: cc.ticks, timer: sampleTimer, hostTimeUs: cc.hostTimeUs};
        };

        // Every pitch bend, paired or not, moves the device clock on, so the cumulative timer is never re-based
        // and the next delta is always taken from the last pitch bend seen. A delta that can't be trusted for
        // timing adds -1, the same as a saturation marker. When that happens on a dropped pitch bend, the next
        // paired one adds -1 too: otherwise the sample after it would look cleanly timed over an untimed span.
        const advanceTimer = function(value, hostTimeUs, paired) {
            let status = null; // null (the first pitch bend), "timed", "marker" or "untrusted"
            let perTick = null;
            if (lastPb !== null) {
                const u = ((value - lastPb) % timerMod + timerMod) % timerMod;
                // A marker soon after a timed delta whose per-tick interval puts this message far under the
                // limit is the device mis-timing one message, not saturation (census 08 and 15, on a backward
                // pass through CC 0): no real interval grows 4x in one message (3.53x at most in the census), and
                // a real one takes 5.8 ms, not under 2.9 ms of host time. Untrusted, so the ratio stands.
                const glitch = u >= markerMin && lastPerTick !== null && hostTimeUs - lastPbHostUs < wrapGapUs &&
                    lastPerTick * Math.max(1, Math.abs(ticks - lastPbTicks)) < glitchFraction * markerMin;
                if (glitch) {
                    stats.glitchMarkers++;
                    timer -= 1;
                    status = "untrusted";
                } else if (u >= markerMin) {
                    stats.markers++;
                    timer += u - timerMod;
                    status = "marker";
                } else if (hostTimeUs - lastPbHostUs > gapMaxUs) {
                    stats.untrustedTimers++;
                    timer -= 1;
                    status = "untrusted";
                } else if (u === 0) {
                    stats.timerErrors++;
                    timer -= 1;
                    status = "untrusted";
                } else if (paired && tainted !== null) {
                    timer -= 1;
                    status = tainted;
                } else {
                    // A run of lost messages longer than the timestamp's span wraps the delta even under
                    // TIMER_GAP_MAX_US. A wrap shrinks the per-tick interval 2x or more; the capture's never
                    // shrinks more than 1.40x from one timed delta to the next (M4-08 review #1).
                    const dTicks = Math.abs(ticks - lastPbTicks);
                    perTick = dTicks > 0 ? u / dTicks : null;
                    const gapped = hostTimeUs - lastPbHostUs >= wrapGapUs;
                    const shrink = perTick !== null && lastPerTick !== null ? lastPerTick / perTick : null;
                    if (shrink !== null && shrink > stats.maxShrink) {
                        stats.maxShrink = shrink;
                        stats.maxShrinkUs = hostTimeUs;
                    }
                    if (shrink !== null && gapped && shrink > stats.maxGapShrink) {
                        stats.maxGapShrink = shrink;
                        stats.maxGapShrinkUs = hostTimeUs;
                    }
                    if (shrink !== null && gapped && lastPerTick >= wrapJump * perTick) {
                        stats.untrustedTimers++;
                        timer -= 1;
                        status = "untrusted";
                        perTick = null;
                    } else {
                        timer += u;
                        status = "timed";
                    }
                }
            }
            lastPerTick = perTick;
            lastPbTicks = ticks;
            untrusted = status === "untrusted";
            if (paired) {
                tainted = null;
            } else if (status === "marker" || status === "untrusted") {
                tainted = tainted === "untrusted" ? tainted : status;
            }
            lastPb = value;
            lastPbHostUs = hostTimeUs;
        };

        // The host time in µs on a clock that never runs backwards, or null if it isn't a finite number. A
        // backward step (Date.now() is a wall clock) is absorbed into an offset, so time carries on from the
        // last value instead of every later message being rejected (D21).
        const hostTime = function(hostTimeUs) {
            if (typeof hostTimeUs !== "number" || !Number.isFinite(hostTimeUs)) {
                return null;
            }
            let t = hostTimeUs + hostOffsetUs;
            if (t < lastHostUs) {
                stats.clockSteps++;
                hostOffsetUs += lastHostUs - t;
                t = lastHostUs;
            }
            lastHostUs = t;
            return t;
        };

        const feedUnguarded = function(status, d1, d2, rawHostTimeUs) {
            if (!isInt(status, 0, 0xff) || !isInt(d1, 0, 127) || !isInt(d2, 0, 127)) {
                return malformed();
            }
            const isCc = status === ccStatus && d1 === ccNumber;
            if (!isCc && status !== pbStatus) {
                return malformed();
            }
            const hostTimeUs = hostTime(rawHostTimeUs);
            if (hostTimeUs === null) {
                return malformed();
            }
            if (isCc) {
                const released = pendingCc === null ? null : emit(pendingCc, null);
                if (lastCc !== null) {
                    let delta = ((d2 - lastCc) % tickMod + tickMod) % tickMod;
                    if (delta >= tickMod / 2) {
                        delta -= tickMod;
                    }
                    ticks += delta;
                }
                lastCc = d2;
                pendingCc = {ticks: ticks, hostTimeUs: hostTimeUs};
                return released;
            }
            const paired = pendingCc !== null && hostTimeUs - pendingCc.hostTimeUs <= pairWindowUs;
            advanceTimer(d1 | (d2 << 7), hostTimeUs, paired);
            if (paired) {
                return emit(pendingCc, timer);
            }
            stats.orphanPitchBends++;
            return pendingCc === null ? null : emit(pendingCc, null);
        };

        const flushUnguarded = function(rawHostTimeUs) {
            const hostTimeUs = hostTime(rawHostTimeUs);
            if (hostTimeUs === null) {
                return malformed();
            }
            if (pendingCc !== null && hostTimeUs - pendingCc.hostTimeUs > pairWindowUs) {
                return emit(pendingCc, null);
            }
            return null;
        };

        return {
            feed: function(status, d1, d2, hostTimeUs) {
                try {
                    return feedUnguarded(status, d1, d2, hostTimeUs);
                } catch (ignored) {
                    return malformed();
                }
            },
            // Releases a CC held longer than PAIR_WINDOW_US (timer null); otherwise null.
            flush: function(hostTimeUs) {
                try {
                    return flushUnguarded(hostTimeUs);
                } catch (ignored) {
                    return malformed();
                }
            },
            // The host time on the decoder's clock (a backward step absorbed, D21), or null if it isn't a finite
            // number. The glue times its heartbeats with it, so they share the samples' clock (M4-08 review #2).
            now: function(hostTimeUs) {
                try {
                    return hostTime(hostTimeUs);
                } catch (ignored) {
                    return null;
                }
            },
            // True while a CC waits for its pitch bend; callers skip a heartbeat then (plan: Decoder, Pairing).
            pending: function() {
                return pendingCc !== null;
            },
            stats: function() {
                return Object.assign({}, stats);
            },
        };
    };

    // α-β filter on position against device time (plan: Speed estimator, Candidate filters). x and v are the
    // platter's position in ticks and its speed in ticks/s; update() takes the new ticks and the device seconds
    // since the last update and returns v.
    const createAlphaBeta = function(alpha, beta) {
        let x = 0;
        let v = 0;
        return {
            seed: function(ticks, ticksPerS) {
                x = ticks;
                v = ticksPerS;
            },
            rebase: function(ticks) {
                x = ticks;
            },
            update: function(ticks, dt) {
                x += v * dt;
                const residual = ticks - x;
                x += alpha * residual;
                v += beta * residual / dt;
                return v;
            },
        };
    };

    // 1-Euro filter (Casiez et al. 2012) on the instantaneous speed: a low-pass whose cutoff rises with the
    // filtered rate of change. Speeds are in ratio units here so the cutoffs don't depend on rpm.
    const createOneEuro = function(minCutoffHz, beta, dCutoffHz, nominal) {
        const smoothing = function(cutoffHz, dt) {
            return 1 / (1 + 1 / (2 * Math.PI * cutoffHz * dt));
        };
        let x = 0;
        let dx = 0;
        return {
            seed: function(ticks, ticksPerS) {
                x = ticksPerS / nominal;
                dx = 0;
            },
            rebase: function() {},
            update: function(ticks, dt, ticksPerS) {
                const raw = ticksPerS / nominal;
                dx += smoothing(dCutoffHz, dt) * ((raw - x) / dt - dx);
                x += smoothing(minCutoffHz + beta * Math.abs(dx), dt) * (raw - x);
                return x * nominal;
            },
        };
    };

    // Speed estimator (plan: Speed estimator; the filter is D22). push() takes a decoder sample or a heartbeat
    // ({ticks: the last ticks, timer: null, hostTimeUs: now}) and returns {ratio, timed}: the platter's signed
    // speed relative to NOMINAL_TICKS_PER_S at config.rpm, and whether it comes from the device timestamps
    // (true) or from host time over HOST_WINDOW_MS (false).
    const createSpeedEstimator = function(config) {
        const ticksPerRev = option(config, "TICKS_PER_REV", isPositive, DEFAULTS.TICKS_PER_REV);
        const timerHz = option(config, "TIMER_HZ", isPositive, DEFAULTS.TIMER_HZ);
        const rpm = option(config, "rpm", isPositive, DEFAULTS.RPM_33);
        const markerMin = option(config, "TIMER_MARKER_MIN", isPositive, DEFAULTS.TIMER_MARKER_MIN);
        const windowUs = 1000 * option(config, "HOST_WINDOW_MS", isPositive, DEFAULTS.HOST_WINDOW_MS);
        const stallUs = 1000 * option(config, "STALL_MS", isNonNegative, DEFAULTS.STALL_MS);
        const gapMaxUs = option(config, "TIMER_GAP_MAX_US", isNonNegative, DEFAULTS.TIMER_GAP_MAX_US);
        const filterName = option(config, "FILTER", function(x) {
            return x === "alpha-beta" || x === "one-euro";
        }, DEFAULTS.FILTER);
        const nominal = ticksPerRev * rpm / 60; // NOMINAL_TICKS_PER_S
        const timerPerTick = timerHz / nominal;
        const filter = filterName === "one-euro"
            ? createOneEuro(
                option(config, "EURO_MIN_CUTOFF_HZ", isPositive, DEFAULTS.EURO_MIN_CUTOFF_HZ),
                option(config, "EURO_BETA", isNonNegative, DEFAULTS.EURO_BETA),
                option(config, "EURO_D_CUTOFF_HZ", isPositive, DEFAULTS.EURO_D_CUTOFF_HZ),
                nominal)
            : createAlphaBeta(
                option(config, "AB_ALPHA", isPositive, DEFAULTS.AB_ALPHA),
                option(config, "AB_BETA", isPositive, DEFAULTS.AB_BETA));

        const stats = {
            pushed: 0,
            timed: 0,
            untimed: 0,
            reseeds: 0,
            repeats: 0,
            clampedTimes: 0,
            heldOverStall: 0,
            malformed: 0,
        };
        let result = {ratio: 0, timed: false};
        let previous = null; // the last well-formed sample as pushed, for repeats
        let lastHostUs = -Infinity;
        let lastRealUs = -Infinity; // host time of the last sample that wasn't a heartbeat
        let lastTimedUs = -Infinity; // host time of the last sample with a valid timer delta
        let lastTicks = null;
        let ref = null; // {ticks, timer, hostUs} of the last sample with a timer: timed deltas start there
        let timedMode = false; // the filter is seeded and has followed every sample since
        // (host time, ticks) of recent pushes, oldest first from ringHead, for the host-time path.
        const ringUs = [];
        const ringTicks = [];
        let ringHead = 0;

        const answer = function(ratio, timed) {
            result = {ratio: ratio, timed: timed};
            if (timed) {
                stats.timed++;
            } else {
                stats.untimed++;
            }
            return {ratio: ratio, timed: timed};
        };

        // Ticks moved over the last HOST_WINDOW_MS of host time (fewer while the ring holds less), as a ratio.
        // The position at the window's start is interpolated between the two pushes around it.
        // Adds a push to the ring and drops what the window no longer needs, on every push, so a long timed run
        // can't grow it.
        const record = function(t, ticks) {
            ringUs.push(t);
            ringTicks.push(ticks);
            const from = t - windowUs;
            while (ringHead + 1 < ringUs.length && ringUs[ringHead + 1] <= from) {
                ringHead++;
            }
            if (ringHead > 512) { // compact now and then rather than shifting the arrays on every push
                ringUs.splice(0, ringHead);
                ringTicks.splice(0, ringHead);
                ringHead = 0;
            }
        };
        const hostRatio = function(t) {
            const from = t - windowUs;
            let baseTicks = ringTicks[ringHead];
            let window = t - ringUs[ringHead];
            if (ringUs[ringHead] <= from && ringHead + 1 < ringUs.length) {
                const t0 = ringUs[ringHead];
                const t1 = ringUs[ringHead + 1];
                baseTicks += (ringTicks[ringHead + 1] - baseTicks) * (from - t0) / (t1 - t0);
                window = windowUs;
            }
            if (!(window > 0)) {
                return 0;
            }
            return (ringTicks[ringTicks.length - 1] - baseTicks) / (window / 1e6) / nominal;
        };

        // The host-time path, for samples the device didn't time. Its window is 200 ms, so after fast motion it
        // lags; a saturation marker narrows it to [lo, hi], what the device's own clock allows.
        const untimed = function(t, lo, hi) {
            timedMode = false;
            return answer(Math.min(Math.max(hostRatio(t), lo), hi), false);
        };
        const hold = function() {
            stats.heldOverStall++;
            return Object.assign({}, result);
        };

        const pushUnguarded = function(sample) {
            const ticks = sample.ticks;
            const timer = sample.timer;
            const hostTimeUs = sample.hostTimeUs;
            const timerOk = timer === null || (typeof timer === "number" && Number.isFinite(timer));
            if (!Number.isSafeInteger(ticks) || !timerOk || typeof hostTimeUs !== "number" ||
                !Number.isFinite(hostTimeUs)) {
                stats.malformed++;
                return Object.assign({}, result);
            }
            if (previous !== null && previous.ticks === ticks && previous.timer === timer &&
                previous.hostTimeUs === hostTimeUs) {
                stats.repeats++;
                return Object.assign({}, result);
            }
            previous = {ticks: ticks, timer: timer, hostTimeUs: hostTimeUs};
            let t = hostTimeUs;
            if (t < lastHostUs) {
                stats.clampedTimes++;
                t = lastHostUs;
            }
            lastHostUs = t;
            record(t, ticks);

            if (timer === null && ticks === lastTicks) {
                // A heartbeat. Within STALL_MS of the last real sample it may be a host-side MIDI stall, not a
                // still platter (a held record keeps sending), so it changes nothing yet. After that, no tick in
                // the silence caps the speed at one tick in it, whatever the 200 ms window still holds.
                if (t - lastRealUs < stallUs) {
                    return hold();
                }
                const cap = 1e6 / (t - lastRealUs) / nominal;
                return untimed(t, -cap, cap);
            }
            lastRealUs = t;
            lastTicks = ticks;
            if (timer === null) {
                // A lost pitch bend. The next timed delta starts at ref and covers this sample's ticks too, so
                // shortly after a timed sample the filter's ratio stands.
                return timedMode && t - lastTimedUs <= gapMaxUs ? hold() : untimed(t, -Infinity, Infinity);
            }
            if (ref === null) {
                ref = {ticks: ticks, timer: timer, hostUs: t};
                return untimed(t, -Infinity, Infinity);
            }
            const dTicks = ticks - ref.ticks;
            const dTimer = timer - ref.timer;
            const refHostUs = ref.hostUs;
            ref = {ticks: ticks, timer: timer, hostUs: t};
            if (!(dTimer > 0)) {
                filter.rebase(ticks);
                if (sample.untrusted === true) {
                    // No device time (the decoder saw a host gap over TIMER_GAP_MAX_US or an unwrap error). Soon
                    // after a timed sample it is most likely the first of a host-side burst, whose ticks are
                    // older than its host time, so the ratio stands, as it does for heartbeats.
                    return timedMode && t - lastTimedUs < stallUs ? hold() : untimed(t, -Infinity, Infinity);
                }
                // A saturation marker: the device saw at least TIMER_MARKER_MIN counts since its last tick
                // (the capture's 16382/16383; saturation confirmed on census 07, 12 and 29, D23), so the speed over
                // the span lies between 0 and dTicks ticks in that time, and in no more than the host time since
                // `ref`. Without the cap a scratch reversal or a creep after fast motion would read the 200 ms
                // window (D23).
                const spanUs = t - refHostUs;
                let bound = dTicks * timerPerTick / markerMin;
                if (spanUs > 0) {
                    bound = dTicks < 0 ? Math.max(bound, dTicks * 1e6 / spanUs / nominal)
                        : Math.min(bound, dTicks * 1e6 / spanUs / nominal);
                }
                return untimed(t, Math.min(0, bound), Math.max(0, bound));
            }
            // A valid delta is timed at any speed (D23): the device only sends one below 5.8 ms per tick.
            const dt = dTimer / timerHz;
            const instant = dTicks / dt;
            lastTimedUs = t;
            if (!timedMode) {
                filter.seed(ticks, instant);
                timedMode = true;
                stats.reseeds++;
                return answer(instant / nominal, true);
            }
            const ratio = filter.update(ticks, dt, instant) / nominal;
            if (!Number.isFinite(ratio)) {
                return untimed(t, -Infinity, Infinity);
            }
            return answer(ratio, true);
        };

        return {
            push: function(sample) {
                stats.pushed++;
                try {
                    return pushUnguarded(sample);
                } catch (ignored) {
                    stats.malformed++;
                    return Object.assign({}, result);
                }
            },
            // ringSize: the pushes the host-time window holds now.
            stats: function() {
                return Object.assign({ringSize: ringUs.length - ringHead}, stats);
            },
        };
    };

    const isNumber = function(x) {
        return typeof x === "number" && Number.isFinite(x);
    };
    const CLOCK_STATES = Object.freeze({stopped: true, motor_at_speed: true});

    // Platter state machine and hybrid switch-over (plan: State machine, Switch-over). update() takes
    // {ratio, hostTimeUs, expectedRatio, ticks, playRatio, untrusted}: the estimator's ratio, the host time in µs,
    // the speed the untouched platter should turn at (0 with the motor off, negative with it reversed: D29, which
    // mirrors every rule), the decoder's cumulative ticks, the rate Mixxx's clock plays at (optional, defaults to
    // expectedRatio) and the decoder sample's `untrusted` flag (optional; only `true` counts, D24). It returns
    // {state, control, position}:
    // control is "clock" in stopped and motor_at_speed and "platter" otherwise, and position is the track
    // position in platter ticks, continuous across every change of control.
    const createStateMachine = function(config) {
        const get = function(key, valid) {
            return option(config, key, valid, DEFAULTS[key]);
        };
        const nominal = get("TICKS_PER_REV", isPositive) * option(config, "rpm", isPositive, DEFAULTS.RPM_33) / 60;
        // D25: a hysteresis pair whose order is broken falls back to both defaults, so a bad user setting can't make
        // control flip on every update.
        const pair = function(lowKey, lowValid, highKey, highValid) {
            const low = get(lowKey, lowValid);
            const high = get(highKey, highValid);
            return low < high ? [low, high] : [DEFAULTS[lowKey], DEFAULTS[highKey]];
        };
        const tols = pair("HANDBACK_TOL", isPositive, "TAKEOVER_TOL", isPositive);
        const handbackTol = tols[0];
        const takeoverTol = tols[1];
        const takeoverUs = 1000 * get("TAKEOVER_MS", isNonNegative);
        const settleUs = 1000 * get("SETTLE_MS", isNonNegative);
        const spinupUs = 1000 * get("SPINUP_MS", isNonNegative);
        const held = pair("HELD_RATIO", isPositive, "HELD_EXIT_RATIO", isPositive);
        const heldRatio = held[0];
        const heldExitRatio = held[1];
        const backspin = pair("BACKSPIN_RATIO", isNegative, "BACKSPIN_EXIT_RATIO", isNonPositive);
        const backspinRatio = backspin[0];
        const backspinExitRatio = backspin[1];
        const heldStartUs = 1000 * get("HELD_START_MS", isNonNegative);
        const stoppedRatio = get("STOPPED_RATIO", isPositive);
        const stopUs = 1000 * get("STOP_MS", isNonNegative);
        const moveRatio = get("MOVE_RATIO", isPositive);
        const retargetUs = 1000 * get("RETARGET_MS", isNonNegative);
        const stallUs = 1000 * get("STALL_MS", isNonNegative);
        const burstUs = 1000 * get("BURST_MS", isNonNegative); // D24: how long a stall's backlog takes to arrive

        const stats = {updates: 0, transitions: {}, malformed: 0};
        let result = {state: "stopped", control: "clock", position: 0};
        let state = "stopped";
        let enteredUs = -Infinity; // host time of the update that entered `state`
        let lastUs = null;
        let lastE = 0;
        let lastPlay = 0;
        let eRoseUs = -Infinity; // the last update where expectedRatio went from 0 to non-zero
        let oldE = 0; // expectedRatio before its last change, and when that was, for RETARGET_MS
        let eChangedUs = -Infinity;
        let clockPosition = 0;
        let takeoverPosition = 0;
        let takeoverTicks = 0;
        let lastTicks = null;
        let tickUs = -Infinity; // the last update whose ticks changed, and the clock's position then
        let tickClock = 0;
        let armed = 0; // D24: the clock's advance at a silent takeover, until the first tick change decides
        let absorb = 0; // D24: forward ticks after a stall-made takeover that the clock has already played
        let dir = 1; // D29: the clock's direction at the takeover (-1 reversed); D24's "forward" is along it
        let peak = 0; // the furthest forward (along dir) the platter has moved since the takeover
        let burstEndUs = -Infinity; // D24: absorbing stops after this host time
        // Host time each condition began to hold without a break, or null while it doesn't hold.
        const since = {band: null, out: null, still: null, move: null, low: null};

        const track = function(name, holds, t) {
            if (!holds) {
                since[name] = null;
            } else if (since[name] === null) {
                since[name] = t;
            }
        };
        // The condition has held on every update for the last `us`, counted from no earlier than entering the
        // state (the plan's T13: the settle timer starts on entering settling).
        const heldFor = function(name, t, us) {
            const s = since[name];
            return s !== null && t - Math.max(s, enteredUs) >= us;
        };
        const heldOrScratching = function(r) {
            return Math.abs(r) <= heldRatio ? "held" : "scratching";
        };

        // The plan's transition table, in its order; the first that matches wins. D29: with the motor reversed
        // (e < 0) everything is mirrored, so a backspin is a push against the motor's direction: `d * r`.
        const next = function(r, e, dev, t) {
            const on = e !== 0;
            const d = e < 0 ? -1 : 1;
            const inBand = on && Math.abs(dev) <= handbackTol;
            if (on && d * r < backspinRatio && state !== "stopped" && state !== "backspin") {
                return "backspin"; // T1
            }
            switch (state) {
            case "backspin":
                if (e === 0 && heldFor("still", t, stopUs)) {
                    return "stopped"; // T2
                }
                return on && d * r >= backspinExitRatio ? "scratching" : state; // T3
            case "stopped":
                if (heldFor("band", t, settleUs)) {
                    return "motor_at_speed"; // T4
                }
                if (heldFor("move", t, takeoverUs)) {
                    return "scratching"; // T5
                }
                // "low" needs e !== 0, so its run never starts before e rose: T5a counts from the rise at the
                // earliest.
                if (heldFor("low", t, heldStartUs)) {
                    return "held"; // T5a
                }
                if (on && t - eRoseUs > spinupUs && !inBand) {
                    return heldOrScratching(r); // T6
                }
                return state;
            case "motor_at_speed":
                if (heldFor("out", t, takeoverUs)) {
                    return heldOrScratching(r); // T7
                }
                return e === 0 ? "scratching" : state; // T8
            case "held":
            case "scratching":
                if (state === "held" && Math.abs(r) > heldExitRatio) {
                    return "scratching"; // T9
                }
                if (state === "scratching" && heldFor("low", t, takeoverUs)) {
                    return "held"; // T10
                }
                if (inBand) {
                    return "settling"; // T11
                }
                return heldFor("still", t, stopUs) ? "stopped" : state; // T12
            case "settling":
                if (e === 0) {
                    return "scratching"; // T8
                }
                if (heldFor("band", t, settleUs)) {
                    return "motor_at_speed"; // T13
                }
                return Math.abs(dev) > takeoverTol ? heldOrScratching(r) : state; // T14
            }
            return state;
        };

        const updateUnguarded = function(input) {
            if (input === null || typeof input !== "object") {
                return null;
            }
            // Each field is read once, so a getter can't answer differently between the check and the use.
            const r = input.ratio;
            const t = input.hostTimeUs;
            const e = input.expectedRatio;
            const ticks = input.ticks;
            let play = input.playRatio;
            const untrusted = input.untrusted === true;
            if (play === undefined) {
                play = e;
            }
            if (!isNumber(r) || !isNumber(t) || !isNumber(e) || !isNumber(ticks) || !isNumber(play) ||
                (lastUs !== null && t < lastUs)) {
                return null;
            }
            stats.updates++;
            if (e !== 0 && lastE === 0) {
                eRoseUs = t;
            }
            if (e !== lastE) {
                oldE = lastE;
                eChangedUs = t;
            }
            const dev = e !== 0 ? r / e - 1 : NaN;
            // RETARGET_MS: right after an expectedRatio change the at-speed band also covers the old value.
            let devAtSpeed = Math.abs(dev);
            if (retargetUs > 0 && e !== 0 && oldE !== 0 && t - eChangedUs < retargetUs) {
                devAtSpeed = Math.min(devAtSpeed, Math.abs(r / oldE - 1));
            }
            track("band", e !== 0 && Math.abs(dev) <= handbackTol, t);
            track("out", e !== 0 && devAtSpeed > takeoverTol, t);
            track("still", e === 0 && Math.abs(r) <= stoppedRatio, t);
            track("move", e === 0 && Math.abs(r) > moveRatio, t);
            track("low", e !== 0 && Math.abs(r) <= heldRatio, t);

            const from = state;
            const to = next(r, e, dev, t);
            const wasClock = CLOCK_STATES[state] === true;
            const isClock = CLOCK_STATES[to] === true;
            if (to !== state) {
                const key = state + ">" + to;
                stats.transitions[key] = (stats.transitions[key] || 0) + 1;
                state = to;
                enteredUs = t;
            }
            // The switch is keyed to control, not to a transition: takeover snapshots the clock's position and
            // the ticks, handback resumes the clock from the integrated platter position (the handback invariant).
            // D24: a takeover from motor_at_speed after STALL_MS without a tick may be a host-side MIDI stall,
            // whose burst then reports motion the clock has already played. The first tick change after it
            // decides: if that sample is the decoder's `untrusted` one (a host gap while the device was still
            // timing ticks under 5.8 ms apart), it was a stall, and the first forward ticks, up to the clock's
            // advance since the last tick, are absorbed instead of moving the track twice. A dead hand stop
            // ends with a saturation marker instead (the device saw no tick), and absorbs nothing, as does every
            // other takeover. When T7 fires on that untrusted sample itself, the ticks it carries already count.
            // Only the burst is absorbed: BURST_MS after the untrusted sample, what has been absorbed so far is
            // final, so motion the stall hid (a hand slowing the record) still moves the track after it.
            let position;
            if (wasClock) {
                clockPosition += lastPlay * nominal * (lastUs === null ? 0 : (t - lastUs) / 1e6);
                const d = lastPlay < 0 ? -1 : 1; // D29: the clock's direction
                const advance = Math.max(0, d * (clockPosition - tickClock)); // the clock's play since the last tick
                const silent = from === "motor_at_speed" && t - tickUs >= stallUs;
                if (ticks !== lastTicks) {
                    tickUs = t;
                    tickClock = clockPosition;
                }
                position = clockPosition;
                if (!isClock) {
                    takeoverPosition = position;
                    takeoverTicks = ticks;
                    dir = d;
                    peak = 0;
                    absorb = 0;
                    armed = 0;
                    if (silent && ticks === lastTicks) {
                        armed = advance;
                    } else if (silent && untrusted) {
                        absorb = Math.max(0, advance - d * (ticks - lastTicks));
                        burstEndUs = t + burstUs;
                    }
                }
            } else {
                if (armed > 0 && ticks !== lastTicks) {
                    absorb = untrusted ? armed : 0;
                    burstEndUs = t + burstUs;
                    armed = 0;
                }
                const moved = ticks - takeoverTicks;
                if (absorb > 0 && t > burstEndUs) {
                    absorb = Math.min(absorb, Math.max(0, peak));
                }
                peak = Math.max(peak, dir * moved);
                position = takeoverPosition + moved - dir * Math.min(absorb, peak);
                if (isClock) {
                    clockPosition = position;
                    tickUs = t;
                    tickClock = position;
                }
            }
            lastTicks = ticks;
            lastUs = t;
            lastE = e;
            lastPlay = play;
            result = {state: state, control: isClock ? "clock" : "platter", position: position};
            return result;
        };

        const previous = function() {
            stats.malformed++;
            return Object.assign({}, result);
        };

        return {
            update: function(input) {
                try {
                    const r = updateUnguarded(input);
                    return r === null ? previous() : Object.assign({}, r);
                } catch (ignored) {
                    return previous();
                }
            },
            stats: function() {
                return {
                    updates: stats.updates,
                    transitions: Object.assign({}, stats.transitions),
                    malformed: stats.malformed,
                };
            },
        };
    };

    // The speed ratio an untouched platter turns at for a 14-bit pitch fader value (CC 9 MSB, CC 41 LSB; census 23,
    // 24): 1 at the centre 8192, 1 - MOTOR_RANGE at the slow end and 1 + MOTOR_RANGE at the fast end, linear on
    // each side (8192 steps below the centre, 8191 above). FADER_DIRECTION +1 makes 16383 the fast end. A value that
    // is not an integer in 0-16383 gives null. The motor's own trim (deck 2 turns 0.2 % slow at the centre) is not
    // in it.
    const motorRatioFromFader = function(value14, config) {
        if (!isInt(value14, 0, 16383)) {
            return null;
        }
        const range = option(config, "MOTOR_RANGE", function(x) {
            return isPositive(x) && x < 1;
        }, DEFAULTS.MOTOR_RANGE);
        const direction = option(config, "FADER_DIRECTION", function(x) {
            return x === 1 || x === -1;
        }, DEFAULTS.FADER_DIRECTION);
        const x = value14 >= 8192 ? (value14 - 8192) / 8191 : (value14 - 8192) / 8192;
        return 1 + direction * range * x;
    };

    // D25: the switch-over keys a user may tune (M7 exposes them as Mixxx controller settings).
    const TUNABLE = Object.freeze(["TAKEOVER_TOL", "HANDBACK_TOL", "TAKEOVER_MS", "SETTLE_MS", "HELD_RATIO",
        "HELD_EXIT_RATIO", "STALL_MS", "STOP_MS", "SPINUP_MS", "HELD_START_MS", "BACKSPIN_RATIO"]);

    return Object.freeze({
        DEFAULTS: DEFAULTS,
        TUNABLE: TUNABLE,
        motorRatioFromFader: motorRatioFromFader,
        createDecoder: createDecoder,
        createSpeedEstimator: createSpeedEstimator,
        createStateMachine: createStateMachine,
    });
})();
