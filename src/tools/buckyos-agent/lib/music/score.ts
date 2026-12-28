// The score a model writes for `llm.compose` and `render.ts` plays: plain numbers, checked here before anything is
// played. Nothing in it is run, fetched or read from a file.
//
// Times are in beats and a beat is a quarter note, whatever the meter: beat b sounds at b * 60 / bpm seconds, which is
// sample round(b * 60 / bpm * RATE). How long the music is comes from whoever asked for it, never from the score.

export const SCORE_VERSION = 1;
export const RATE = 48_000;

/** What can be played: the lowest and highest MIDI key; for drums, what each key is. */
export const DRUMS = { 36: "kick", 37: "rim click", 45: "low tom", 47: "mid tom", 49: "soft cymbal swell, loudest at its time", 70: "shaker" } as const;
export const INSTRUMENTS = {
  piano: { low: 21, high: 108, sounds: "soft piano" },
  guitar: { low: 40, high: 84, sounds: "nylon-string guitar" },
  strings: { low: 36, high: 96, sounds: "string pad, slow attack" },
  bass: { low: 28, high: 60, sounds: "fingered bass" },
  drums: { low: 36, high: 70, sounds: "light percussion" },
} as const;
export type Instrument = keyof typeof INSTRUMENTS;

/** [start in beats, length in beats, MIDI key, velocity 1–127] */
export type Note = [number, number, number, number];
export interface Part {
  instrument: Instrument;
  /** How loud beside the others, 0–1. */
  level: number;
  notes: Note[];
}
export interface Score {
  version: typeof SCORE_VERSION;
  bpm: number;
  meter: { beats: number; unit: number };
  parts: Part[];
  /** [beat, level 0–1]: how loud all of it is, in a straight line from point to point. The ending is written here. */
  dynamics: [number, number][];
}

export const LIMITS = { bytes: 512 * 1024, duration_ms: 300_000, bpm: [40, 220], parts: 8, notes: 6000, points: 200, voices: 48 } as const;

export class ScoreError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ScoreError";
  }
}

const list = (items: unknown, minItems: number, maxItems: number, description: string) => ({ type: "array", items, minItems, maxItems, description });
const object = (properties: Record<string, unknown>) => ({ type: "object", additionalProperties: false, required: Object.keys(properties), properties });

/** The JSON Schema the model answers in (strict: every key is required). */
export const SCORE_SCHEMA = {
  name: "score",
  schema: object({
    version: { type: "integer", enum: [SCORE_VERSION] },
    bpm: { type: "number", description: "quarter notes a minute" },
    meter: object({ beats: { type: "integer" }, unit: { type: "integer", enum: [2, 4, 8, 16] } }),
    parts: list(
      object({
        instrument: { type: "string", enum: Object.keys(INSTRUMENTS) },
        level: { type: "number", description: "0 to 1, beside the other parts" },
        notes: list(list({ type: "number" }, 4, 4, "[start beat, length in beats, MIDI key, velocity 1-127]"), 1, LIMITS.notes, "in the order they start"),
      }),
      1,
      LIMITS.parts,
      "one for each instrument",
    ),
    dynamics: list(list({ type: "number" }, 2, 2, "[beat, level 0 to 1]"), 2, LIMITS.points, "loudness of the whole, a straight line from point to point"),
  }),
};

export const secondsOf = (beat: number, bpm: number): number => beat * 60 / bpm;
export const framesOf = (duration_ms: number): number => Math.round(duration_ms * RATE / 1000);
/** A bar in beats. */
export const barOf = (meter: Score["meter"]): number => meter.beats * 4 / meter.unit;

/** The score in `text`, fit to be played for `duration_ms`; everything wrong is said with the part and the note. */
export function parseScore(text: string, duration_ms: number): Score {
  if (new TextEncoder().encode(text).length > LIMITS.bytes) throw new ScoreError(`the score is larger than ${LIMITS.bytes} bytes`);
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch (e) {
    throw new ScoreError(`the score is no JSON: ${(e as Error).message}`);
  }
  return checkScore(value, duration_ms);
}

export function checkScore(value: unknown, duration_ms: number): Score {
  if (!Number.isInteger(duration_ms) || duration_ms <= 0 || duration_ms > LIMITS.duration_ms) {
    throw new ScoreError(`music of ${duration_ms} ms cannot be played here: up to ${LIMITS.duration_ms} ms`);
  }
  const problems: string[] = [];
  const keys = (at: string, v: unknown, names: string[]): Record<string, unknown> => {
    if (!v || typeof v !== "object" || Array.isArray(v)) throw new ScoreError(`${at}: an object is expected`);
    const extra = Object.keys(v).filter((k) => !names.includes(k));
    const absent = names.filter((k) => !(k in v));
    if (extra.length || absent.length) throw new ScoreError(`${at}: ${[...extra.map((k) => `“${k.slice(0, 40)}” does not belong here`), ...absent.map((k) => `“${k}” is missing`)].join(", ")}`);
    return v as Record<string, unknown>;
  };
  const inside = (v: unknown, low: number, high: number): v is number => typeof v === "number" && Number.isFinite(v) && v >= low && v <= high;
  const items = (at: string, v: unknown, low: number, high: number): unknown[] => {
    if (!Array.isArray(v) || v.length < low || v.length > high) throw new ScoreError(`${at}: ${low} to ${high} are expected, there are ${Array.isArray(v) ? v.length : "none"}`);
    return v;
  };

  const s = keys("score", value, ["version", "bpm", "meter", "parts", "dynamics"]);
  if (s.version !== SCORE_VERSION) throw new ScoreError(`version ${String(s.version).slice(0, 20)} is not played here, only ${SCORE_VERSION}`);
  if (!inside(s.bpm, LIMITS.bpm[0], LIMITS.bpm[1])) throw new ScoreError(`bpm: ${LIMITS.bpm.join(" to ")} is expected`);
  const meter = keys("meter", s.meter, ["beats", "unit"]) as Score["meter"];
  if (!Number.isInteger(meter.beats) || !inside(meter.beats, 1, 16) || ![2, 4, 8, 16].includes(meter.unit)) throw new ScoreError("meter: 1 to 16 beats of a 2, 4, 8 or 16");
  const bpm = s.bpm;
  const end = duration_ms / 60_000 * bpm;
  let notes = 0;
  const parts = items("parts", s.parts, 1, LIMITS.parts).map((p, i) => {
    const part = keys(`part ${i + 1}`, p, ["instrument", "level", "notes"]);
    const range = typeof part.instrument === "string" && Object.hasOwn(INSTRUMENTS, part.instrument) ? INSTRUMENTS[part.instrument as Instrument] : null;
    if (!range) throw new ScoreError(`part ${i + 1}: “${String(part.instrument).slice(0, 40)}” is none of ${Object.keys(INSTRUMENTS).join(", ")}`);
    const at = `part ${i + 1} (${part.instrument})`;
    if (!inside(part.level, 0, 1)) problems.push(`${at}: level is 0 to 1`);
    const list = items(`${at}, notes`, part.notes, 1, LIMITS.notes) as Note[];
    if ((notes += list.length) > LIMITS.notes) throw new ScoreError(`the score has more than ${LIMITS.notes} notes`);
    list.forEach((n, k) => {
      const say = (what: string) => problems.push(`${at}, note ${k + 1}: ${what}`);
      if (!Array.isArray(n) || n.length !== 4 || !n.every((x) => typeof x === "number" && Number.isFinite(x))) return say("four numbers are expected");
      const [start, length, key, velocity] = n;
      if (start < 0) say(`it starts at beat ${start}, before the music`);
      // a little past the end is only not heard; further than a bar, it was written for another length
      if (start >= end + barOf(meter)) say(`it starts at beat ${start}, and the music ends at beat ${Number(end.toFixed(2))}`);
      if (!(length > 0) || length > end + barOf(meter)) say(`a length of ${length} beats`);
      if (!Number.isInteger(key) || key < range.low || key > range.high) say(`key ${key} is outside ${range.low} to ${range.high}`);
      else if (part.instrument === "drums" && !Object.hasOwn(DRUMS, key)) say(`there is no drum on key ${key}: ${Object.keys(DRUMS).join(", ")}`);
      if (!inside(velocity, 1, 127)) say(`velocity ${velocity} is not 1 to 127`);
    });
    return { instrument: part.instrument as Instrument, level: part.level as number, notes: list };
  });
  const dynamics = items("dynamics", s.dynamics, 1, LIMITS.points) as Score["dynamics"];
  dynamics.forEach((p, i) => {
    if (!Array.isArray(p) || p.length !== 2 || !inside(p[0], 0, 1e6) || !inside(p[1], 0, 1)) problems.push(`dynamics, point ${i + 1}: a beat and a level of 0 to 1 are expected`);
    else if (i > 0 && p[0] < dynamics[i - 1]?.[0]) problems.push(`dynamics, point ${i + 1}: it comes before point ${i}`);
  });
  if (problems.length === 0) {
    const most = polyphony(parts);
    if (most.count > LIMITS.voices) problems.push(`${most.count} notes sound at once at beat ${most.beat}; ${LIMITS.voices} can`);
  }
  if (problems.length) throw new ScoreError([...problems.slice(0, 8), ...(problems.length > 8 ? [`and ${problems.length - 8} more`] : [])].join("; "));
  return { version: SCORE_VERSION, bpm, meter: { beats: meter.beats, unit: meter.unit }, parts, dynamics };
}

function polyphony(parts: readonly Part[]): { count: number; beat: number } {
  const steps = parts.flatMap((p) => p.notes.flatMap(([start, length]) => [[start, 1], [start + length, -1]])).sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  let now = 0;
  let most = { count: 0, beat: 0 };
  for (const [beat, by] of steps) if ((now += by) > most.count) most = { count: now, beat };
  return most;
}

/** The loudness of the whole at `beat`. */
export function levelAt(dynamics: Score["dynamics"], beat: number): number {
  const next = dynamics.findIndex(([b]) => b > beat);
  if (next === 0) return dynamics[0][1];
  const [from, level] = dynamics[(next < 0 ? dynamics.length : next) - 1];
  if (next < 0) return level;
  const [to, target] = dynamics[next];
  return level + (target - level) * (beat - from) / (to - from);
}
