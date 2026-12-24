// Plays a checked score (score.ts) into a WAV: 48 kHz, stereo, 16 bit, exactly as long as asked. Computed here, with no
// program, sample library or network, so that the same score and seed give the same bytes with this version.

import { framesOf, type Instrument, levelAt, type Note, type Part, RATE, type Score, ScoreError, secondsOf } from "./score.ts";

/** Raised when the same score comes out as other sound. */
export const RENDERER_VERSION = 1;

type Stereo = [Float32Array, Float32Array];
type Random = () => number;
const TAU = Math.PI * 2;

/** Loudness of the part while it plays (dB of full scale), the share of the room, and how long a note rings on (s). */
const VOICES: Record<Instrument, { loud: number; room: number; tail: number }> = {
  piano: { loud: -20.5, room: .31, tail: 1.5 },
  guitar: { loud: -26, room: .23, tail: .8 },
  strings: { loud: -28, room: .42, tail: 1.25 },
  bass: { loud: -23, room: .025, tail: .13 },
  drums: { loud: -26, room: .125, tail: .5 },
};

export interface Rendered {
  wav: Uint8Array;
  frames: number;
  duration_ms: number;
  /** Stretches of three seconds and more in which nothing is heard. */
  silences: { from_ms: number; to_ms: number }[];
}

/** Numbers of -1 to 1 that only depend on `seed`. */
function randomOf(seed: number): Random {
  let state = seed >>> 0;
  return () => (state = (Math.imul(state, 1664525) + 1013904223) >>> 0) / 2147483648 - 1;
}

/** The seed a score has when none is given: its own content. */
export function seedOf(score: Score): number {
  let h = 2166136261;
  for (const c of new TextEncoder().encode(JSON.stringify(score))) h = Math.imul(h ^ c, 16777619);
  return h >>> 0;
}

export function render(score: Score, duration_ms: number, seed: number = seedOf(score)): Rendered {
  const frames = framesOf(duration_ms);
  const out: Stereo = [new Float32Array(frames), new Float32Array(frames)];
  score.parts.forEach((part, i) => {
    const sound = play(part, score.bpm, frames, randomOf(seed + 391 * (i + 1)));
    const gain = part.level * 10 ** (VOICES[part.instrument].loud / 20) / (loudness(sound) || 1);
    for (const ch of [0, 1]) for (let n = 0; n < frames; n++) out[ch][n] += sound[ch][n] * gain;
  });
  const beat = score.bpm / 60 / RATE;
  // the last 10 ms are closed whatever the score says, so that the file does not end in a click
  const close = RATE / 100;
  for (let n = 0; n < frames; n++) {
    const level = levelAt(score.dynamics, n * beat) * Math.min(1, (frames - 1 - n) / close);
    out[0][n] = .89 * Math.tanh(1.33 * level * out[0][n]);
    out[1][n] = .89 * Math.tanh(1.33 * level * out[1][n]);
  }
  return { wav: wavOf(out), frames, duration_ms: frames * 1000 / RATE, silences: checkSound(out, score) };
}

/** What came out against what the score asks for: every number finite, nothing clipped, no silence where notes begin. */
function checkSound([l, r]: Stereo, score: Score): Rendered["silences"] {
  const step = RATE / 10;
  const heard: boolean[] = [];
  for (let from = 0; from < l.length; from += step) {
    let peak = 0;
    for (let n = from; n < Math.min(l.length, from + step); n++) peak = Math.max(peak, Math.abs(l[n]), Math.abs(r[n]));
    if (!(peak < 1)) throw new ScoreError(`the music comes out broken at ${from / RATE} s`);
    heard.push(peak > .001);
  }
  if (!heard.includes(true)) throw new ScoreError("nothing would be heard: every level is 0 or every note lies past the end");
  const silences: Rendered["silences"] = [];
  for (let from = 0; from < heard.length;) {
    if (heard[from]) {
      from++;
      continue;
    }
    const next = heard.indexOf(true, from);
    const to = next < 0 ? heard.length : next;
    if (to - from >= 30) silences.push({ from_ms: from * 100, to_ms: Math.round(Math.min(l.length, to * step) * 1000 / RATE) });
    from = to;
  }
  score.parts.forEach((part, i) =>
    part.notes.forEach(([start, , , velocity], k) => {
      const at = secondsOf(start, score.bpm) * 1000;
      const lost = part.level * velocity / 127 * levelAt(score.dynamics, start) > .1 && silences.some((s) => at >= s.from_ms && at < s.to_ms - 1000);
      if (lost) throw new ScoreError(`part ${i + 1} (${part.instrument}), note ${k + 1} is not heard`);
    })
  );
  return silences;
}

/** The mean loudness of the parts of it that sound at all: a part with few notes is not raised for its rests. */
function loudness([l, r]: Stereo): number {
  const step = RATE / 20;
  const power: number[] = [];
  for (let from = 0; from < l.length; from += step) {
    const to = Math.min(l.length, from + step);
    let sum = 0;
    for (let n = from; n < to; n++) sum += l[n] * l[n] + r[n] * r[n];
    power.push(sum / (2 * (to - from)));
  }
  const floor = power.reduce((most, p) => Math.max(most, p), 0) / 1000;
  const sounding = power.filter((p) => p > floor);
  return Math.sqrt(sounding.reduce((sum, p) => sum + p, 0) / (sounding.length || 1));
}

function play(part: Part, bpm: number, frames: number, random: Random): Stereo {
  const out: Stereo = [new Float32Array(frames), new Float32Array(frames)];
  if (part.instrument === "drums") drums(out, part.notes, bpm, random);
  else for (const note of part.notes) sounded(out, part.instrument, note, bpm, random);
  const quarter = 60 / bpm;
  if (part.instrument === "guitar") echo(out, .75 * quarter, .2);
  if (part.instrument === "piano") echo(out, 1.5 * quarter, .075);
  room(out, VOICES[part.instrument].room);
  return out;
}

function lay([l, r]: Stereo, mono: Float32Array, start: number, amount: number, pan: number): void {
  const [left, right] = [amount * Math.sqrt(1 - pan), amount * Math.sqrt(1 + pan)];
  for (let i = Math.max(0, -start); i < mono.length && start + i < l.length; i++) {
    l[start + i] += mono[i] * left;
    r[start + i] += mono[i] * right;
  }
}

function sounded(out: Stereo, instrument: Exclude<Instrument, "drums">, [beat, length, key, velocity]: Note, bpm: number, random: Random): void {
  const start = Math.round(Math.max(0, secondsOf(beat, bpm) + .004 * random()) * RATE);
  const held = secondsOf(length, bpm);
  const mono = new Float32Array(Math.max(0, Math.min(out[0].length - start, Math.round(RATE * (held + VOICES[instrument].tail)))));
  if (mono.length === 0) return;
  const v = velocity / 127;
  const hz = 440 * 2 ** ((key - 69) / 12);
  const amount = v * (1 + .033 * random());
  const pan = instrument === "piano" ? .009 * (key - 65) - .105 + .03 * random() : instrument === "strings" ? .44 * random() : instrument === "guitar" ? .3 + .055 * random() : 0;
  if (instrument === "strings") bow(mono, hz, held, random);
  else strike(mono, instrument, hz, held, v, random);
  lay(out, mono, start, amount, Math.max(-.9, Math.min(.9, pan)));
}

/** A decaying sine, turned step by step: one complex multiplication does both. */
function partial(out: Float32Array, hz: number, amount: number, phase: number, decay: number): void {
  const w = TAU * hz / RATE, m = Math.exp(-decay / RATE);
  const c = Math.cos(w) * m, s = Math.sin(w) * m;
  let x = Math.cos(phase) * amount, y = Math.sin(phase) * amount;
  for (let i = 0, end = Math.min(out.length, Math.ceil(RATE * 8 / decay)); i < end; i++) {
    out[i] += y;
    [x, y] = [c * x - s * y, s * x + c * y];
  }
}

const STRUCK = {
  piano: { harmonics: [1, .55, .285, .076, .122, .05, .059, .028, .016, .021, .01, .01], phase: .15, attack: .0038, damp: .205, noise: .11, spread: .087 },
  bass: { harmonics: [1, .56, .26, .2, .12, .075, .061, .05, .027, .02], phase: .5, attack: .0027, damp: .018, noise: .16, spread: .068 },
  guitar: { harmonics: [1, .79, .58, .37, .18, .15, .19, .13, .09, .06, .04, .05, .047, .04, .037, .03], phase: 1.3, attack: .0013, damp: .102, noise: .345, spread: .068 },
};

/** A hammered or plucked string: its partials, the body it stands on, and the noise of the touch. */
function strike(out: Float32Array, voice: keyof typeof STRUCK, hz: number, held: number, v: number, random: Random): void {
  const of = STRUCK[voice];
  const rate = voice === "piano" ? .46 + hz * .00105 : voice === "bass" ? .88 : 1.36 + hz * .00087;
  const stiff = voice === "piano" ? .000047 + .00000021 * hz : voice === "bass" ? .00007 : .00003;
  const plucked = .186 + .028 * random();
  for (let h = 1; h <= of.harmonics.length; h++) {
    const f = hz * h * Math.sqrt(1 + stiff * (h * h - 1));
    if (f > 12_500) break;
    const decay = rate * (1 + .06 * (h - 1)) + of.spread * (h - 1) ** 2;
    let a = of.harmonics[h - 1] * (h === 1 ? 1 : .65 + v * .57) * (1 + random() * .05);
    if (voice === "guitar") a *= Math.sin(Math.PI * plucked * h) / .88;
    const phase = of.phase + random() * .21;
    if (voice === "piano") {
      const drift = .00085 + .0002 * random();
      partial(out, f * (1 - drift), a * .43, phase, decay * .86);
      partial(out, f * (1 + drift), a * .57, phase + .11, decay * 1.16);
      partial(out, f * 1.00235, a * .27, phase - .38, decay * 3.7);
    } else {
      partial(out, f, a, phase, decay);
    }
  }
  if (voice !== "bass") {
    partial(out, voice === "piano" ? 181 : 106, .095, .2, 31);
    partial(out, voice === "piano" ? 248 : 212, .073, .5, 38);
    partial(out, voice === "piano" ? 603 : 389, .058, 1.1, 49);
  }
  const attack = Math.exp(-1 / (RATE * of.attack)), damp = Math.exp(-1 / (RATE * of.damp));
  const release = Math.floor(RATE * held), touch = Math.round(.13 * RATE);
  let slow = 0, fast = 0, hit = 1, tail = 1;
  for (let i = 0; i < out.length; i++) {
    if (i < touch) {
      const noise = random();
      slow += .037 * (noise - slow);
      fast += of.noise * (noise - fast);
      out[i] += (fast - slow) * .29 * Math.exp(-92 * i / RATE);
    }
    if (i >= release) tail *= damp;
    out[i] *= (1 - hit) * tail;
    hit *= attack;
  }
}

/** Three bowed strings a little apart, swelling in. */
function bow(out: Float32Array, hz: number, held: number, random: Random): void {
  const vibrato = (4.54 + .52 * random()) * TAU / RATE;
  const begin = random() * Math.PI;
  const rise = (.34 + .12 * random()) * 2.25;
  for (let j = 0; j < 3; j++) {
    let phase = random() * TAU;
    const w = TAU * hz * (1 + (j - 1) * .0036 + random() * .0013) / RATE;
    const turn = begin + j * 1.891;
    for (let i = 0; i < out.length; i++) {
      const y = Math.sin(phase), c = Math.cos(phase);
      const s2 = 2 * y * c, s3 = y * (4 * c * c - 1), s4 = 2 * s2 * (2 * c * c - 1);
      out[i] += y + .327 * s2 + .224 * s3 + .096 * s4 + .071 * (2 * c * s4 - s3);
      phase += w * (1 + .0024 * Math.sin(vibrato * i + turn));
    }
  }
  for (let i = 0; i < out.length; i++) {
    const t = i / RATE, x = Math.min(1, t / rise);
    out[i] *= x * x * (3 - 2 * x) * (.88 + .12 * Math.sin(t * 4.3 + begin)) * Math.exp(-Math.max(0, t - held) * 4.45);
  }
}

/** A band of noise around `hz`. */
function band(hz: number, q: number): (x: number) => number {
  const w = TAU * Math.min(.42, hz / RATE), a = Math.sin(w) / (2 * q);
  const b = a / (1 + a), c = 2 * Math.cos(w) / (1 + a), d = (1 - a) / (1 + a);
  let x1 = 0, x2 = 0, y1 = 0, y2 = 0;
  return (x) => {
    const y = b * (x - x2) + c * y1 - d * y2;
    [x2, x1, y2, y1] = [x1, x, y1, y];
    return y;
  };
}

function drums(out: Stereo, notes: readonly Note[], bpm: number, random: Random): void {
  for (const [beat, , key, velocity] of notes) {
    const at = secondsOf(beat, bpm);
    const hit = (lag: number, seconds: number, pan: number, sample: (t: number) => number) => {
      const mono = new Float32Array(Math.round(seconds * RATE));
      const end = RATE * .012;
      for (let i = 0; i < mono.length; i++) mono[i] = sample(i / RATE) * Math.min(1, (mono.length - i) / end);
      lay(out, mono, Math.round((at + lag) * RATE), velocity / 127, pan);
    };
    const skin = (hz: number, pan: number) => {
      const stick = band(hz * 14, .8), f = hz * (1 + .015 * random()), drop = .42 + .28 * velocity / 127;
      hit(.004 * random() + .004, .48, pan, (t) => {
        const phase = TAU * f * (t + drop * .023 * (1 - Math.exp(-t / .023)));
        const head = Math.sin(phase) * Math.exp(-t / .082) + .38 * Math.sin(phase * 1.63) * Math.exp(-t / .049) + .25 * Math.sin(phase * 2.16) * Math.exp(-t / .026);
        return (1 - Math.exp(-900 * t)) * (head + .67 * stick(random()) * Math.exp(-t / .013));
      });
    };
    if (key === 36) skin(59, 0);
    else if (key === 45) skin(116, .18);
    else if (key === 47) skin(164, -.27);
    else if (key === 37) {
      const f = TAU * (1 + random() * .026), shell = band(1050, 1.3), wire = band(3490, .88);
      hit(.012 + .006 * random(), .31, -.18 + .03 * random(), (t) => {
        const wood = .34 * Math.sin(t * f * 216) * Math.exp(-24 * t) + .32 * Math.sin(t * f * 465) * Math.exp(-43 * t) + .39 * Math.sin(t * f * 907) * Math.exp(-64 * t) + .25 * Math.sin(t * f * 1532) * Math.exp(-110 * t);
        return (1 - Math.exp(-2700 * t)) * (wood + .76 * (shell(random()) * Math.exp(-40 * t) + wire(random()) * Math.exp(-21 * t)));
      });
    } else if (key === 70) {
      // the way out and the way back sound apart: a shake on the beat goes out
      const out = Number.isInteger(beat);
      const grains = band((out ? 3450 : 4750) + 280 * random(), 1.2), casing = band(1800, 1.8), length = out ? .013 : .016;
      hit((out ? -.012 : .011) + .006 * random(), .15, .27 + .06 * random(), (t) => {
        const x = random() < -.12 ? random() : 0;
        return (grains(x) + .52 * casing(x)) * (t / length) * Math.exp(1 - t / length);
      });
    } else {
      const mid = band(1350, 1), high = band(3100, .95);
      hit(-.21, .44, -.36, (t) => (mid(random()) + .62 * high(random())) * Math.exp(-(((t - .21) / .089) ** 2)));
    }
  }
}

function echo([l, r]: Stereo, seconds: number, amount: number): void {
  const delay = Math.floor(seconds * RATE);
  let a = 0, b = 0;
  for (let i = delay; i < l.length; i++) {
    a += .24 * (r[i - delay] - a);
    b += .24 * (l[i - delay] - b);
    l[i] += a * amount;
    r[i] += b * amount;
  }
}

/** Four delays of unrelated lengths, each fed by all: a small room. */
function room([l, r]: Stereo, amount: number): void {
  const lines = [1747, 2053, 2477, 3011].map((n) => new Float32Array(n));
  const at = [0, 0, 0, 0], low = [0, 0, 0, 0];
  const soft = [.38, .37, .35, .39], back = [.811, .782, .754, .722];
  for (let i = 0; i < l.length; i++) {
    let sum = 0;
    for (let k = 0; k < 4; k++) sum += low[k] += soft[k] * (lines[k][at[k]] - low[k]);
    const [x, y, z, w] = low;
    const into = [l[i] * .57, r[i] * .57, -r[i] * .51, l[i] * .53];
    for (let k = 0; k < 4; k++) {
      lines[k][at[k]] = into[k] + back[k] * (sum * .5 - low[k]);
      if (++at[k] === lines[k].length) at[k] = 0;
    }
    l[i] += amount * (x + z - w) * .57;
    r[i] += amount * (y - z - w) * .57;
  }
}

function wavOf([l, r]: Stereo): Uint8Array {
  const size = l.length * 4;
  const view = new DataView(new ArrayBuffer(44 + size));
  const word = (at: number, text: string) => [...text].forEach((c, i) => view.setUint8(at + i, c.charCodeAt(0)));
  word(0, "RIFF");
  view.setUint32(4, 36 + size, true);
  word(8, "WAVEfmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 2, true);
  view.setUint32(24, RATE, true);
  view.setUint32(28, RATE * 4, true);
  view.setUint16(32, 4, true);
  view.setUint16(34, 16, true);
  word(36, "data");
  view.setUint32(40, size, true);
  for (let i = 0; i < l.length; i++) {
    view.setInt16(44 + 4 * i, Math.round(32767 * l[i]), true);
    view.setInt16(46 + 4 * i, Math.round(32767 * r[i]), true);
  }
  return new Uint8Array(view.buffer);
}

/** A WAV read back in full: what a player finds in the file, not what the renderer meant to write. */
export function readWav(bytes: Uint8Array): { rate: number; channels: number; frames: number; peak: number; samples: Int16Array } {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const word = (at: number) => String.fromCharCode(...bytes.subarray(at, at + 4));
  if (bytes.length < 44 || word(0) !== "RIFF" || word(8) !== "WAVE" || word(36) !== "data" || view.getUint16(20, true) !== 1 || view.getUint16(34, true) !== 16) throw new Error("not a 16-bit PCM WAV");
  const channels = view.getUint16(22, true), size = view.getUint32(40, true);
  if (44 + size !== bytes.length || view.getUint32(4, true) !== bytes.length - 8 || size % (2 * channels)) throw new Error("the WAV is cut short");
  const samples = new Int16Array(size / 2);
  let peak = 0;
  for (let i = 0; i < samples.length; i++) peak = Math.max(peak, Math.abs(samples[i] = view.getInt16(44 + 2 * i, true)));
  return { rate: view.getUint32(24, true), channels, frames: samples.length / channels, peak, samples };
}
