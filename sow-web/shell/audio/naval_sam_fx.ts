/**
 * Pure-code 48 kHz stereo layered procedural SFX for naval combat & SAM air defense:
 *   - `NavalShot`    (#16): cannon breech clank + recoil chest thump + muzzle concussion + sea roll
 *   - `NavalImpact`  (#17): hull crunch/ring + impact punch + thick water plume + flying shrapnel
 *   - `NavalSink`    (#18): two-stage breach + steel groan/fractures + sea plunge + underwater roll
 *   - `SamIntercept` (#29): proximity crack + altitude punch + fragmentation pings + thunder wash
 *                           (variants: 0 = Atom, 1 = Hydrogen, 2 = MIRV)
 *
 * Zero audio files or base64 PCM. Takes are baked lazily (and prewarmed in idle slices)
 * with multiband mastering (`mastering.ts`) and per-play layer oscillation.
 */
import { clamp, createRng, type VoiceRenderCtx } from "./dsp.ts";
import { finishSteps, master, type MasterSettings, type Steps } from "./mastering.ts";
import {
    createStereoPair,
    oscillateRange,
    playResynthBuffer,
    RESYNTH_SR,
    type Range,
    type StereoLayerPair,
} from "./resynth_kit.ts";

const SR = RESYNTH_SR;
const TAU = Math.PI * 2;

export const NAVAL_SHOT_RANGES = {
    breech: { min: 0.85, max: 1.15 } as Range,
    recoil: { min: 0.9, max: 1.1 } as Range,
    blast: { min: 0.86, max: 1.14 } as Range,
    seaTail: { min: 0.84, max: 1.16 } as Range,
    pitch: { min: 0.95, max: 1.05 } as Range,
};

export const NAVAL_IMPACT_RANGES = {
    hull: { min: 0.84, max: 1.16 } as Range,
    punch: { min: 0.9, max: 1.1 } as Range,
    splash: { min: 0.85, max: 1.15 } as Range,
    shrapnel: { min: 0.78, max: 1.22 } as Range,
    pitch: { min: 0.94, max: 1.06 } as Range,
};

export const NAVAL_SINK_RANGES = {
    breach: { min: 0.9, max: 1.1 } as Range,
    groan: { min: 0.84, max: 1.16 } as Range,
    plunge: { min: 0.86, max: 1.14 } as Range,
    submerge: { min: 0.86, max: 1.14 } as Range,
    pitch: { min: 0.95, max: 1.05 } as Range,
};

export const SAM_INTERCEPT_RANGES = {
    crack: { min: 0.86, max: 1.14 } as Range,
    punch: { min: 0.9, max: 1.1 } as Range,
    shrapnel: { min: 0.78, max: 1.22 } as Range,
    air: { min: 0.84, max: 1.16 } as Range,
    pitch: { min: 0.95, max: 1.05 } as Range,
};

const NAVAL_SHOT_MASTER: MasterSettings = {
    low: [-18, 3.0, 2.5, 90],
    mid: [-22, 2.6, 1.8, 90],
    high: [-32, 3.2, 0.8, 60, -1],
    presenceDb: 1.2,
    softenMs: 3.5,
    warmth: 0.08,
    loudnessDb: -18.5,
    ceilingDb: -8.5,
};

const NAVAL_IMPACT_MASTER: MasterSettings = {
    low: [-18, 3.0, 2.5, 90],
    mid: [-22, 2.6, 1.8, 90],
    high: [-31, 3.2, 0.8, 60, -1],
    presenceDb: 1.4,
    softenMs: 3.0,
    warmth: 0.08,
    loudnessDb: -18.0,
    ceilingDb: -8.5,
};

const NAVAL_SINK_MASTER: MasterSettings = {
    low: [-17, 3.2, 2.5, 110],
    mid: [-21, 2.8, 1.8, 100],
    high: [-32, 3.2, 0.8, 65, -1],
    presenceDb: 1.5,
    softenMs: 4.0,
    warmth: 0.1,
    loudnessDb: -17.0,
    ceilingDb: -8.0,
};

const SAM_ATOM_MASTER: MasterSettings = {
    low: [-17, 3.0, 2.2, 95],
    mid: [-21, 2.6, 1.5, 85],
    high: [-30, 3.2, 0.8, 55, -1],
    presenceDb: 1.6,
    softenMs: 3.0,
    warmth: 0.08,
    loudnessDb: -17.5,
    ceilingDb: -8.0,
};

const SAM_HYDROGEN_MASTER: MasterSettings = {
    low: [-16.5, 3.2, 2.4, 110],
    mid: [-20.5, 2.8, 1.6, 95],
    high: [-30, 3.2, 0.8, 60, -1],
    presenceDb: 1.6,
    softenMs: 3.5,
    warmth: 0.1,
    loudnessDb: -16.8,
    ceilingDb: -7.8,
};

const SAM_MIRV_MASTER: MasterSettings = {
    low: [-20, 2.8, 2.0, 80],
    mid: [-23, 2.6, 1.4, 75],
    high: [-31, 3.0, 0.8, 50, -1],
    presenceDb: 1.2,
    softenMs: 3.0,
    warmth: 0.06,
    loudnessDb: -21.0,
    ceilingDb: -9.5,
};

type Rng = () => number;

function panGains(pan: number): [number, number] {
    const p = clamp(pan, -0.95, 0.95);
    const a = ((p + 1) * Math.PI) / 4;
    return [Math.cos(a) * Math.SQRT2, Math.sin(a) * Math.SQRT2];
}

function fastWhite(rng: Rng): Rng {
    let s = (Math.floor(rng() * 0x7fffffff) | 1) || 1337;
    return () => {
        s ^= s << 13;
        s ^= s >>> 17;
        s ^= s << 5;
        return s / 2147483648;
    };
}

/** Phase-locked low-end pitch drop with warm `tanh` saturation and soft attack. */
function addPunchBody(
    out: StereoLayerPair,
    opts: {
        startSec?: number;
        durSec: number;
        hz0: number;
        hz1: number;
        drop: number;
        decay: number;
        amp: number;
        drive?: number;
        attackMs?: number;
        pan?: number;
    },
): void {
    const s0 = Math.max(0, Math.round((opts.startSec ?? 0) * SR));
    const len = Math.min(out.left.length - s0, Math.round(opts.durSec * SR));
    if (len < 8) return;
    const attack = Math.max(1, Math.round((Math.max(2.5, opts.attackMs ?? 3.0) * SR) / 1000));
    const drive = opts.drive ?? 1.9;
    const norm = Math.tanh(drive);
    const [pL, pR] = panGains(opts.pan ?? 0);
    let phase = 0;
    for (let i = 0; i < len; i++) {
        const t = i / SR;
        const f = opts.hz1 + (opts.hz0 - opts.hz1) * Math.exp(-t * opts.drop);
        phase += (TAU * f) / SR;
        const atk = i < attack ? Math.sin(((i / attack) * Math.PI) / 2) : 1;
        const env = atk * Math.exp(-t * opts.decay);
        const s = (Math.tanh(Math.sin(phase) * drive) / norm) * env * opts.amp;
        out.left[s0 + i] += s * pL;
        out.right[s0 + i] += s * pR;
    }
}

/** Damped inharmonic structural partials (steel/hull/oak) with stereo detune. */
function addModalRing(
    out: StereoLayerPair,
    rng: Rng,
    opts: {
        startSec?: number;
        durSec: number;
        modes: readonly (readonly [number, number, number])[];
        amp: number;
        bend?: number;
        detuneHz?: number;
        attackMs?: number;
        pan?: number;
    },
): void {
    const s0 = Math.max(0, Math.round((opts.startSec ?? 0) * SR));
    const len = Math.min(out.left.length - s0, Math.round(opts.durSec * SR));
    if (len < 8) return;
    const attack = Math.max(1, Math.round((Math.max(3.0, opts.attackMs ?? 3.5) * SR) / 1000));
    const bend = opts.bend ?? 0;
    const detune = opts.detuneHz ?? 2.2;
    const [pL, pR] = panGains(opts.pan ?? 0);
    for (const [baseHz, weight, decay] of opts.modes) {
        const ph0L = rng() * TAU;
        const ph0R = ph0L + (rng() - 0.5) * 1.1;
        let phL = ph0L;
        let phR = ph0R;
        const fL0 = baseHz - detune * 0.5;
        const fR0 = baseHz + detune * 0.5;
        for (let i = 0; i < len; i++) {
            const t = i / SR;
            const bendMul = bend !== 0 ? 1 - bend * (1 - Math.exp(-t * 3.8)) : 1;
            phL += (TAU * Math.max(40, fL0 * bendMul)) / SR;
            phR += (TAU * Math.max(40, fR0 * bendMul)) / SR;
            const atk = i < attack ? Math.sin(((i / attack) * Math.PI) / 2) : 1;
            const env = atk * Math.exp(-t * decay) * weight * opts.amp;
            out.left[s0 + i] += Math.sin(phL) * env * pL;
            out.right[s0 + i] += Math.sin(phR) * env * pR;
        }
    }
}

/**
 * L/R decorrelated double-biquad bandpass burst with brown/pink smoothing and frequency sweep.
 * Keeping `doublePass: true` rolls off harsh upper sizzle cleanly.
 */
function addBandBurst(
    out: StereoLayerPair,
    rng: Rng,
    opts: {
        startSec?: number;
        durSec: number;
        hz0: number;
        hz1: number;
        q?: number;
        brown?: number;
        corr?: number;
        amp: number;
        attackFrac?: number;
        decay?: number;
        panStart?: number;
        panEnd?: number;
        doublePass?: boolean;
        lfoHz?: number;
        lfoDepth?: number;
    },
): void {
    const s0 = Math.max(0, Math.round((opts.startSec ?? 0) * SR));
    const len = Math.min(out.left.length - s0, Math.round(opts.durSec * SR));
    if (len < 12) return;
    const q = Math.max(0.45, opts.q ?? 1.0);
    const brown = clamp(opts.brown ?? 0.65, 0, 0.96);
    const corr = clamp(opts.corr ?? 0.25, -0.95, 0.95);
    const indep = Math.sqrt(Math.max(0, 1 - corr * corr));
    const attackFrac = clamp(opts.attackFrac ?? 0.08, 0.015, 0.75);
    const decay = opts.decay ?? 3.8;
    const pStart = opts.panStart ?? 0;
    const pEnd = opts.panEnd ?? pStart;
    const doublePass = opts.doublePass ?? true;
    const lfoHz = opts.lfoHz ?? 0;
    const lfoDepth = opts.lfoDepth ?? 0;
    const lfoPhase = rng() * TAU;

    const wM = fastWhite(rng);
    const wS = fastWhite(rng);
    let brL = 0, brR = 0;
    let x1L = 0, x2L = 0, y1L = 0, y2L = 0, z1L = 0, z2L = 0;
    let x1R = 0, x2R = 0, y1R = 0, y2R = 0, z1R = 0, z2R = 0;
    let g = 0, pc = 0, rc = 0;

    for (let i = 0; i < len; i++) {
        const u = i / Math.max(1, len - 1);
        if ((i & 31) === 0) {
            const hz = clamp(opts.hz0 * Math.pow(Math.max(40, opts.hz1) / Math.max(40, opts.hz0), u), 40, 3800);
            const w = (TAU * hz) / SR;
            const al = Math.sin(w) / (2 * q);
            g = al / (1 + al);
            pc = (2 * Math.cos(w)) / (1 + al);
            rc = (al - 1) / (al + 1);
        }
        const nM = wM();
        const nS = wS();
        const rawL = nM;
        const rawR = corr * nM + indep * nS;
        brL = brL * brown + rawL * (1 - brown * 0.62);
        brR = brR * brown + rawR * (1 - brown * 0.62);

        const bL = g * (brL - x2L) + pc * y1L + rc * y2L;
        x2L = x1L; x1L = brL; y2L = y1L; y1L = bL;
        const bR = g * (brR - x2R) + pc * y1R + rc * y2R;
        x2R = x1R; x1R = brR; y2R = y1R; y1R = bR;

        let sL = bL;
        let sR = bR;
        if (doublePass) {
            const dL = g * (bL - y2L) + pc * z1L + rc * z2L;
            z2L = z1L; z1L = dL;
            const dR = g * (bR - y2R) + pc * z1R + rc * z2R;
            z2R = z1R; z1R = dR;
            sL = dL;
            sR = dR;
        }

        const baseEnv =
            u < attackFrac
                ? Math.sin(((u / attackFrac) * Math.PI) / 2)
                : Math.exp((-(u - attackFrac) / Math.max(0.02, 1 - attackFrac)) * decay);
        const mod = lfoHz > 0 ? 1 - lfoDepth + lfoDepth * (0.5 + 0.5 * Math.sin((TAU * lfoHz * i) / SR + lfoPhase)) : 1;
        const [gL, gR] = panGains(pStart + (pEnd - pStart) * u);
        const env = baseEnv * mod * opts.amp;
        out.left[s0 + i] += sL * env * gL;
        out.right[s0 + i] += sR * env * gR;
    }
}

/** Scattered stereo damped micro-impacts (splinters, shrapnel, casing pings). */
function addDebrisKnocks(
    out: StereoLayerPair,
    rng: Rng,
    opts: {
        count: number;
        startMin: number;
        startMax: number;
        hzMin: number;
        hzMax: number;
        decayMin: number;
        decayMax: number;
        amp: number;
        noiseMix: number;
        panSpan?: number;
    },
): void {
    const span = opts.panSpan ?? 0.68;
    for (let k = 0; k < opts.count; k++) {
        const at = opts.startMin + rng() * (opts.startMax - opts.startMin);
        const s0 = Math.round(at * SR);
        const decaySec = opts.decayMin + rng() * (opts.decayMax - opts.decayMin);
        const len = Math.min(out.left.length - s0, Math.round(decaySec * 6.5 * SR));
        if (s0 < 0 || len < 16) continue;
        const hz = opts.hzMin + rng() * (opts.hzMax - opts.hzMin);
        const hz2 = hz * (1.58 + rng() * 0.42);
        const pan = (k % 2 ? 1 : -1) * (0.18 + rng() * span * 0.8);
        const [gL, gR] = panGains(pan);
        const gain = opts.amp * (0.62 + rng() * 0.65);
        const ph0 = rng() * TAU;
        const ph1 = rng() * TAU;
        const att = Math.max(8, Math.round(0.0022 * SR));
        let grit = 0;
        for (let i = 0; i < len; i++) {
            grit += (rng() * 2 - 1 - grit) * 0.42;
            const ring = Math.sin((TAU * hz * i) / SR + ph0) * 0.72 + Math.sin((TAU * hz2 * i) / SR + ph1) * 0.28;
            const env = (i < att ? i / att : 1) * Math.exp(-i / (decaySec * SR)) * gain;
            const v = (ring * (1 - opts.noiseMix) + grit * opts.noiseMix * 1.45) * env;
            out.left[s0 + i] += v * gL;
            out.right[s0 + i] += v * gR;
        }
    }
}

function addInto(dst: StereoLayerPair, src: StereoLayerPair, gain: number): void {
    const n = Math.min(dst.left.length, src.left.length);
    for (let i = 0; i < n; i++) {
        dst.left[i] += src.left[i] * gain;
        dst.right[i] += src.right[i] * gain;
    }
}

function normalizePairRms(pair: StereoLayerPair, targetDb: number): void {
    const n = pair.left.length;
    let sq = 0;
    for (let i = 0; i < n; i++) sq += (pair.left[i] * pair.left[i] + pair.right[i] * pair.right[i]) * 0.5;
    const rms = Math.sqrt(sq / Math.max(1, n));
    if (rms < 1e-7) return;
    const scale = Math.pow(10, targetDb / 20) / rms;
    for (let i = 0; i < n; i++) {
        pair.left[i] *= scale;
        pair.right[i] *= scale;
    }
}

// ── Cue 16: NavalShot (~0.48 s) ──────────────────────────────────────

function* renderNavalShotSteps(rng: Rng): Steps<StereoLayerPair> {
    const len = Math.round(0.48 * SR);
    const hzMul = oscillateRange(rng, NAVAL_SHOT_RANGES.pitch);
    const breechG = oscillateRange(rng, NAVAL_SHOT_RANGES.breech);
    const recoilG = oscillateRange(rng, NAVAL_SHOT_RANGES.recoil);
    const blastG = oscillateRange(rng, NAVAL_SHOT_RANGES.blast);
    const seaG = oscillateRange(rng, NAVAL_SHOT_RANGES.seaTail);

    const mix = createStereoPair(len);
    const breech = createStereoPair(len);
    addModalRing(breech, rng, {
        durSec: 0.22,
        modes: [
            [320 * hzMul, 0.48, 22],
            [590 * hzMul, 0.34, 28],
            [940 * hzMul, 0.2, 34],
        ],
        amp: 0.28,
        detuneHz: 3.0,
        attackMs: 3.5,
        pan: -0.06,
    });
    addDebrisKnocks(breech, rng, {
        count: 2,
        startMin: 0.004,
        startMax: 0.032,
        hzMin: 520 * hzMul,
        hzMax: 920 * hzMul,
        decayMin: 0.012,
        decayMax: 0.024,
        amp: 0.14,
        noiseMix: 0.48,
        panSpan: 0.28,
    });
    yield;

    const recoil = createStereoPair(len);
    addPunchBody(recoil, {
        durSec: 0.34,
        hz0: 122 * hzMul,
        hz1: 42 * hzMul,
        drop: 18,
        decay: 8.6,
        amp: 0.85,
        drive: 2.0,
        attackMs: 3.0,
    });
    yield;

    const blast = createStereoPair(len);
    addBandBurst(blast, rng, {
        durSec: 0.28,
        hz0: 660 * hzMul,
        hz1: 185 * hzMul,
        q: 0.85,
        brown: 0.58,
        corr: 0.18,
        amp: 1.5,
        attackFrac: 0.06,
        decay: 4.5,
        panStart: -0.18,
        panEnd: 0.16,
    });
    addBandBurst(blast, rng, {
        durSec: 0.22,
        hz0: 1480 * hzMul,
        hz1: 460 * hzMul,
        q: 1.05,
        brown: 0.45,
        corr: 0.12,
        amp: 0.62,
        attackFrac: 0.05,
        decay: 5.2,
        panStart: 0.16,
        panEnd: -0.14,
    });
    yield;

    const seaTail = createStereoPair(len);
    addBandBurst(seaTail, rng, {
        startSec: 0.055,
        durSec: 0.4,
        hz0: 360 * hzMul,
        hz1: 118 * hzMul,
        q: 0.78,
        brown: 0.78,
        corr: 0.14,
        amp: 1.2,
        attackFrac: 0.18,
        decay: 3.2,
        panStart: -0.34,
        panEnd: 0.34,
        lfoHz: 4.2,
        lfoDepth: 0.18,
    });
    yield;

    addInto(mix, breech, breechG);
    addInto(mix, recoil, recoilG);
    addInto(mix, blast, blastG);
    addInto(mix, seaTail, seaG);
    normalizePairRms(mix, -19.0);
    return yield* master(mix, NAVAL_SHOT_MASTER);
}

// ── Cue 17: NavalImpact (~0.56 s) ────────────────────────────────────

function* renderNavalImpactSteps(rng: Rng): Steps<StereoLayerPair> {
    const len = Math.round(0.56 * SR);
    const hzMul = oscillateRange(rng, NAVAL_IMPACT_RANGES.pitch);
    const hullG = oscillateRange(rng, NAVAL_IMPACT_RANGES.hull);
    const punchG = oscillateRange(rng, NAVAL_IMPACT_RANGES.punch);
    const splashG = oscillateRange(rng, NAVAL_IMPACT_RANGES.splash);
    const shrapnelG = oscillateRange(rng, NAVAL_IMPACT_RANGES.shrapnel);

    const mix = createStereoPair(len);
    const hull = createStereoPair(len);
    addModalRing(hull, rng, {
        durSec: 0.32,
        modes: [
            [210 * hzMul, 0.48, 13],
            [395 * hzMul, 0.36, 17],
            [720 * hzMul, 0.24, 24],
            [1120 * hzMul, 0.12, 32],
        ],
        amp: 0.34,
        bend: 0.045,
        detuneHz: 3.6,
        attackMs: 3.2,
    });
    yield;

    const punch = createStereoPair(len);
    addPunchBody(punch, {
        durSec: 0.34,
        hz0: 106 * hzMul,
        hz1: 38 * hzMul,
        drop: 16,
        decay: 8.2,
        amp: 0.82,
        drive: 2.1,
        attackMs: 3.0,
    });
    yield;

    const splash = createStereoPair(len);
    addBandBurst(splash, rng, {
        startSec: 0.025,
        durSec: 0.46,
        hz0: 1950 * hzMul,
        hz1: 320 * hzMul,
        q: 0.82,
        brown: 0.56,
        corr: 0.16,
        amp: 1.4,
        attackFrac: 0.12,
        decay: 3.8,
        panStart: -0.28,
        panEnd: 0.28,
        lfoHz: 7.5,
        lfoDepth: 0.22,
    });
    addBandBurst(splash, rng, {
        startSec: 0.04,
        durSec: 0.42,
        hz0: 540 * hzMul,
        hz1: 185 * hzMul,
        q: 0.9,
        brown: 0.74,
        corr: 0.2,
        amp: 1.15,
        attackFrac: 0.16,
        decay: 3.4,
        panStart: 0.24,
        panEnd: -0.24,
    });
    yield;

    const shrapnel = createStereoPair(len);
    addDebrisKnocks(shrapnel, rng, {
        count: rng() < 0.5 ? 4 : 5,
        startMin: 0.018,
        startMax: 0.28,
        hzMin: 760 * hzMul,
        hzMax: 1980 * hzMul,
        decayMin: 0.01,
        decayMax: 0.032,
        amp: 0.22,
        noiseMix: 0.42,
        panSpan: 0.7,
    });
    yield;

    addInto(mix, hull, hullG);
    addInto(mix, punch, punchG);
    addInto(mix, splash, splashG);
    addInto(mix, shrapnel, shrapnelG);
    normalizePairRms(mix, -18.5);
    return yield* master(mix, NAVAL_IMPACT_MASTER);
}

// ── Cue 18: NavalSink (~1.24 s) ──────────────────────────────────────

function* renderNavalSinkSteps(rng: Rng): Steps<StereoLayerPair> {
    const len = Math.round(1.24 * SR);
    const hzMul = oscillateRange(rng, NAVAL_SINK_RANGES.pitch);
    const breachG = oscillateRange(rng, NAVAL_SINK_RANGES.breach);
    const groanG = oscillateRange(rng, NAVAL_SINK_RANGES.groan);
    const plungeG = oscillateRange(rng, NAVAL_SINK_RANGES.plunge);
    const submergeG = oscillateRange(rng, NAVAL_SINK_RANGES.submerge);

    const mix = createStereoPair(len);
    const breach = createStereoPair(len);
    addPunchBody(breach, {
        durSec: 0.48,
        hz0: 98 * hzMul,
        hz1: 30 * hzMul,
        drop: 11,
        decay: 5.2,
        amp: 0.85,
        drive: 2.2,
        attackMs: 3.2,
        pan: -0.06,
    });
    addPunchBody(breach, {
        startSec: 0.15,
        durSec: 0.62,
        hz0: 76 * hzMul,
        hz1: 26 * hzMul,
        drop: 7.5,
        decay: 3.8,
        amp: 0.78,
        drive: 2.0,
        attackMs: 5.5,
        pan: 0.08,
    });
    yield;

    const groan = createStereoPair(len);
    addModalRing(groan, rng, {
        startSec: 0.02,
        durSec: 0.72,
        modes: [
            [128 * hzMul, 0.5, 4.2],
            [196 * hzMul, 0.36, 5.4],
            [318 * hzMul, 0.26, 7.6],
        ],
        amp: 0.36,
        bend: 0.14,
        detuneHz: 2.8,
        attackMs: 12,
    });
    addDebrisKnocks(groan, rng, {
        count: 6 + Math.floor(rng() * 3),
        startMin: 0.02,
        startMax: 0.56,
        hzMin: 340 * hzMul,
        hzMax: 1320 * hzMul,
        decayMin: 0.014,
        decayMax: 0.048,
        amp: 0.24,
        noiseMix: 0.5,
        panSpan: 0.75,
    });
    yield;

    const plunge = createStereoPair(len);
    addBandBurst(plunge, rng, {
        startSec: 0.05,
        durSec: 0.94,
        hz0: 1680 * hzMul,
        hz1: 220 * hzMul,
        q: 0.78,
        brown: 0.62,
        corr: 0.12,
        amp: 1.55,
        attackFrac: 0.14,
        decay: 2.9,
        panStart: -0.36,
        panEnd: 0.36,
        lfoHz: 5.8,
        lfoDepth: 0.24,
    });
    addBandBurst(plunge, rng, {
        startSec: 0.09,
        durSec: 0.88,
        hz0: 680 * hzMul,
        hz1: 110 * hzMul,
        q: 0.85,
        brown: 0.76,
        corr: 0.18,
        amp: 1.35,
        attackFrac: 0.18,
        decay: 2.6,
        panStart: 0.3,
        panEnd: -0.3,
    });
    yield;

    const submerge = createStereoPair(len);
    addBandBurst(submerge, rng, {
        startSec: 0.3,
        durSec: 0.88,
        hz0: 210 * hzMul,
        hz1: 58 * hzMul,
        q: 0.95,
        brown: 0.86,
        corr: 0.28,
        amp: 1.45,
        attackFrac: 0.22,
        decay: 2.8,
        panStart: -0.22,
        panEnd: 0.22,
        lfoHz: 3.1,
        lfoDepth: 0.26,
    });
    yield;

    addInto(mix, breach, breachG);
    addInto(mix, groan, groanG);
    addInto(mix, plunge, plungeG);
    addInto(mix, submerge, submergeG);
    normalizePairRms(mix, -17.5);
    return yield* master(mix, NAVAL_SINK_MASTER);
}

// ── Cue 29: SamIntercept (0 = Atom, 1 = Hydrogen, 2 = MIRV) ─────────

function* renderSamInterceptSteps(bombRaw: number, rng: Rng): Steps<StereoLayerPair> {
    const bomb = clamp(Math.round(bombRaw), 0, 2);
    const hzMul = oscillateRange(rng, SAM_INTERCEPT_RANGES.pitch);
    const crackG = oscillateRange(rng, SAM_INTERCEPT_RANGES.crack);
    const punchG = oscillateRange(rng, SAM_INTERCEPT_RANGES.punch);
    const shrapnelG = oscillateRange(rng, SAM_INTERCEPT_RANGES.shrapnel);
    const airG = oscillateRange(rng, SAM_INTERCEPT_RANGES.air);

    const durSec = bomb === 2 ? 0.38 : bomb === 1 ? 1.12 : 0.68;
    const len = Math.round(durSec * SR);
    const mix = createStereoPair(len);

    const crack = createStereoPair(len);
    const punch = createStereoPair(len);
    const shrapnel = createStereoPair(len);
    const air = createStereoPair(len);

    if (bomb === 2) {
        // MIRV warhead: tight proximity-fuze snap + compact fragmentation.
        addBandBurst(crack, rng, {
            durSec: 0.16,
            hz0: 2150 * hzMul,
            hz1: 680 * hzMul,
            q: 1.0,
            brown: 0.42,
            corr: 0.15,
            amp: 1.25,
            attackFrac: 0.06,
            decay: 5.5,
            panStart: -0.22,
            panEnd: 0.22,
        });
        yield;
        addPunchBody(punch, {
            durSec: 0.22,
            hz0: 150 * hzMul,
            hz1: 54 * hzMul,
            drop: 22,
            decay: 12.5,
            amp: 0.72,
            drive: 1.85,
            attackMs: 2.8,
        });
        yield;
        addDebrisKnocks(shrapnel, rng, {
            count: 4,
            startMin: 0.012,
            startMax: 0.17,
            hzMin: 980 * hzMul,
            hzMax: 2550 * hzMul,
            decayMin: 0.008,
            decayMax: 0.022,
            amp: 0.24,
            noiseMix: 0.34,
            panSpan: 0.62,
        });
        yield;
        addBandBurst(air, rng, {
            startSec: 0.025,
            durSec: 0.33,
            hz0: 860 * hzMul,
            hz1: 290 * hzMul,
            q: 0.85,
            brown: 0.7,
            corr: 0.2,
            amp: 0.95,
            attackFrac: 0.12,
            decay: 4.0,
            panStart: 0.18,
            panEnd: -0.18,
        });
    } else if (bomb === 1) {
        // Hydrogen: primary proximity snap + secondary warhead breakup + wide thunder tail.
        addBandBurst(crack, rng, {
            durSec: 0.28,
            hz0: 2350 * hzMul,
            hz1: 580 * hzMul,
            q: 0.92,
            brown: 0.44,
            corr: 0.14,
            amp: 1.35,
            attackFrac: 0.05,
            decay: 4.6,
            panStart: -0.26,
            panEnd: 0.24,
        });
        addBandBurst(crack, rng, {
            startSec: 0.11,
            durSec: 0.32,
            hz0: 1850 * hzMul,
            hz1: 420 * hzMul,
            q: 0.88,
            brown: 0.5,
            corr: 0.12,
            amp: 1.15,
            attackFrac: 0.07,
            decay: 4.1,
            panStart: 0.26,
            panEnd: -0.24,
        });
        yield;
        addPunchBody(punch, {
            durSec: 0.42,
            hz0: 126 * hzMul,
            hz1: 44 * hzMul,
            drop: 15,
            decay: 7.0,
            amp: 0.78,
            drive: 2.0,
            attackMs: 3.0,
            pan: -0.06,
        });
        addPunchBody(punch, {
            startSec: 0.115,
            durSec: 0.62,
            hz0: 104 * hzMul,
            hz1: 32 * hzMul,
            drop: 9.5,
            decay: 4.4,
            amp: 0.86,
            drive: 2.2,
            attackMs: 4.2,
            pan: 0.06,
        });
        yield;
        addDebrisKnocks(shrapnel, rng, {
            count: 8 + Math.floor(rng() * 2),
            startMin: 0.015,
            startMax: 0.58,
            hzMin: 900 * hzMul,
            hzMax: 2780 * hzMul,
            decayMin: 0.01,
            decayMax: 0.036,
            amp: 0.24,
            noiseMix: 0.32,
            panSpan: 0.78,
        });
        yield;
        addBandBurst(air, rng, {
            startSec: 0.06,
            durSec: 1.0,
            hz0: 560 * hzMul,
            hz1: 118 * hzMul,
            q: 0.72,
            brown: 0.8,
            corr: 0.12,
            amp: 1.55,
            attackFrac: 0.18,
            decay: 2.7,
            panStart: -0.4,
            panEnd: 0.4,
            lfoHz: 3.6,
            lfoDepth: 0.2,
        });
    } else {
        // Atom: crisp mid-air crack + solid shock punch + fragmentation + pressure wash.
        addBandBurst(crack, rng, {
            durSec: 0.24,
            hz0: 2250 * hzMul,
            hz1: 540 * hzMul,
            q: 0.94,
            brown: 0.46,
            corr: 0.14,
            amp: 1.35,
            attackFrac: 0.055,
            decay: 4.8,
            panStart: -0.24,
            panEnd: 0.24,
        });
        yield;
        addPunchBody(punch, {
            durSec: 0.38,
            hz0: 132 * hzMul,
            hz1: 42 * hzMul,
            drop: 16,
            decay: 7.4,
            amp: 0.84,
            drive: 2.05,
            attackMs: 3.0,
        });
        yield;
        addDebrisKnocks(shrapnel, rng, {
            count: 5 + Math.floor(rng() * 2),
            startMin: 0.014,
            startMax: 0.32,
            hzMin: 920 * hzMul,
            hzMax: 2680 * hzMul,
            decayMin: 0.01,
            decayMax: 0.03,
            amp: 0.24,
            noiseMix: 0.34,
            panSpan: 0.72,
        });
        yield;
        addBandBurst(air, rng, {
            startSec: 0.04,
            durSec: 0.58,
            hz0: 620 * hzMul,
            hz1: 145 * hzMul,
            q: 0.78,
            brown: 0.78,
            corr: 0.16,
            amp: 1.35,
            attackFrac: 0.16,
            decay: 3.2,
            panStart: 0.32,
            panEnd: -0.32,
            lfoHz: 4.5,
            lfoDepth: 0.18,
        });
    }
    yield;

    addInto(mix, crack, crackG);
    addInto(mix, punch, punchG);
    addInto(mix, shrapnel, shrapnelG);
    addInto(mix, air, airG);
    normalizePairRms(mix, bomb === 2 ? -21.5 : bomb === 1 ? -17.0 : -18.0);
    const settings = bomb === 2 ? SAM_MIRV_MASTER : bomb === 1 ? SAM_HYDROGEN_MASTER : SAM_ATOM_MASTER;
    return yield* master(mix, settings);
}

// ── Public PCM renderers (for tests & objective measurement) ─────────

export function renderNavalShotPcm(rng: Rng = createRng(0x4e534854)): StereoLayerPair {
    return finishSteps(renderNavalShotSteps(rng));
}

export function renderNavalImpactPcm(rng: Rng = createRng(0x4e494d50)): StereoLayerPair {
    return finishSteps(renderNavalImpactSteps(rng));
}

export function renderNavalSinkPcm(rng: Rng = createRng(0x4e534e4b)): StereoLayerPair {
    return finishSteps(renderNavalSinkSteps(rng));
}

export function renderSamInterceptPcm(bomb: number, rng: Rng = createRng(0x53414d49 + clamp(Math.round(bomb), 0, 2))): StereoLayerPair {
    return finishSteps(renderSamInterceptSteps(bomb, rng));
}

// ── Runtime cache, idle prewarm, and players ─────────────────────────

const DESKTOP_VARIANTS = 3;
const bufferCache = new WeakMap<AudioContext, Map<string, AudioBuffer>>();
const variantCountCache = new WeakMap<AudioContext, number>();

type Job = { key: string; seed: number; steps: () => Steps<StereoLayerPair> };

const PREWARM_JOBS: readonly { keyPrefix: string; seedBase: number; build: (rng: Rng) => Steps<StereoLayerPair> }[] = [
    { keyPrefix: "shot", seedBase: 0x4e534854, build: (rng) => renderNavalShotSteps(rng) },
    { keyPrefix: "impact", seedBase: 0x4e494d50, build: (rng) => renderNavalImpactSteps(rng) },
    { keyPrefix: "sink", seedBase: 0x4e534e4b, build: (rng) => renderNavalSinkSteps(rng) },
    { keyPrefix: "sam:0", seedBase: 0x53414d00, build: (rng) => renderSamInterceptSteps(0, rng) },
    { keyPrefix: "sam:1", seedBase: 0x53414d11, build: (rng) => renderSamInterceptSteps(1, rng) },
    { keyPrefix: "sam:2", seedBase: 0x53414d22, build: (rng) => renderSamInterceptSteps(2, rng) },
];

function getMap(ctx: AudioContext): Map<string, AudioBuffer> {
    let map = bufferCache.get(ctx);
    if (!map) {
        map = new Map();
        bufferCache.set(ctx, map);
    }
    return map;
}

function toBuffer(ctx: AudioContext, pair: StereoLayerPair): AudioBuffer {
    const buffer = ctx.createBuffer(2, pair.left.length, SR);
    buffer.getChannelData(0).set(pair.left);
    buffer.getChannelData(1).set(pair.right);
    return buffer;
}

/** Incrementally bakes NavalShot / NavalImpact / NavalSink / SamIntercept (0,1,2) in idle slices. */
export function* prewarmNavalSamSteps(ctx: AudioContext, isMobile: boolean): Generator<void, void, void> {
    const count = isMobile ? 2 : DESKTOP_VARIANTS;
    variantCountCache.set(ctx, count);
    const map = getMap(ctx);
    const jobs: Job[] = [];
    for (const def of PREWARM_JOBS) {
        for (let slot = 0; slot < count; slot++) {
            const key = `${def.keyPrefix}:${slot}`;
            if (!map.has(key)) {
                const seed = (def.seedBase + Math.imul(slot + 1, 0x9e3779b1)) >>> 0;
                jobs.push({ key, seed, steps: () => def.build(createRng(seed)) });
            }
        }
    }
    for (const job of jobs) {
        const pair = yield* job.steps();
        map.set(job.key, toBuffer(ctx, pair));
        yield;
    }
}

function playCached(
    v: VoiceRenderCtx,
    keyPrefix: string,
    gain: number,
    build: (rng: Rng) => Steps<StereoLayerPair>,
    lpHz = 4800,
): void {
    const map = getMap(v.ctx);
    const count = variantCountCache.get(v.ctx) ?? DESKTOP_VARIANTS;
    const slot = Math.floor(v.rng() * count);
    const key = `${keyPrefix}:${slot}`;
    let buffer = map.get(key);
    if (!buffer) {
        buffer = toBuffer(v.ctx, finishSteps(build(v.rng)));
        map.set(key, buffer);
    }
    const rate = 0.95 + v.rng() * 0.1;
    playResynthBuffer(v, buffer, gain, rate, lpHz);
}

export const playNavalShotFx = (v: VoiceRenderCtx): void =>
    playCached(v, "shot", 0.85, (rng) => renderNavalShotSteps(rng), 4200);

export const playNavalImpactFx = (v: VoiceRenderCtx): void =>
    playCached(v, "impact", 0.85, (rng) => renderNavalImpactSteps(rng), 4400);

export const playNavalSinkFx = (v: VoiceRenderCtx): void =>
    playCached(v, "sink", 0.9, (rng) => renderNavalSinkSteps(rng), 4200);

export const playSamInterceptFx = (v: VoiceRenderCtx, bomb: number): void => {
    const tier = clamp(Math.round(bomb), 0, 2);
    playCached(v, `sam:${tier}`, 0.9, (rng) => renderSamInterceptSteps(tier, rng), tier === 2 ? 5200 : 4400);
};
