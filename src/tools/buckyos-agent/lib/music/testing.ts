// Scores for tests, written for them and free to use. Two arrangements of any length.

import type { Note, Part, Score } from "./score.ts";

const CHORDS = [[50, 57, 61, 66], [43, 55, 59, 62], [45, 57, 61, 64], [47, 54, 57, 62]];

/** Four bars that go round until the music is over, with a last chord that dies away. */
export function sampleScore(duration_ms: number, kind: "band" | "strings" = "band"): Score {
  const bpm = kind === "band" ? 96 : 60;
  const end = duration_ms / 60_000 * bpm;
  const beats = (step: number, from = 0) => Array.from({ length: Math.ceil((end - from) / step) }, (_, i) => from + i * step);
  const bar = (b: number) => CHORDS[Math.floor(b / 4) % CHORDS.length];
  const long = (b: number, length: number) => Math.min(length, end - b);
  const chords: Note[] = beats(4).flatMap((b) => bar(b).map((key): Note => [b, long(b, 4), key, 70]));
  const parts: Part[] = kind === "strings" ? [{ instrument: "strings", level: .9, notes: chords }, { instrument: "bass", level: .6, notes: beats(4).map((b) => [b, long(b, 3), bar(b)[0] - 12 < 28 ? bar(b)[0] : bar(b)[0] - 12, 70]) }] : [
    { instrument: "piano", level: .9, notes: chords },
    { instrument: "guitar", level: .6, notes: beats(1, .5).map((b, i) => [b, .5, bar(b)[i % 4] + 12, 60]) },
    { instrument: "drums", level: .5, notes: beats(1).map((b, i) => [b, .25, [36, 70, 37, 70][i % 4], 80]) },
  ];
  return { version: 1, bpm, meter: { beats: 4, unit: 4 }, parts, dynamics: [[0, .7], [end * .5, 1], [end * .85, .9], [end, 0]] };
}
