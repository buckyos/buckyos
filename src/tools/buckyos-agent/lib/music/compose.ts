// What a model is told to write a score, and nothing more: the length, the mood in the words of the brief, and where the
// music has to turn or stay out of the way. Who is in the footage, what they say and where it is kept has no place in it.

import type { TURNS } from "@video/model.ts";
import type { MusicBrief } from "@video/manifest.ts";
import { DRUMS, INSTRUMENTS, LIMITS, type Instrument, type Score, SCORE_SCHEMA, SCORE_VERSION } from "./score.ts";

/** What can happen in the music at a moment: words a story picks from, so that no other text goes along. */
const CHANGES: Record<typeof TURNS[number], string> = {
  enter: "a new voice or the melody enters here",
  lift: "it rises: more voices, more movement",
  open: "it opens wide: the strongest moment of the piece",
  soften: "it steps back: fewer voices, softer",
  stop: "it holds its breath: nothing new starts here for about a bar",
  close: "it begins to come to rest and ends from here",
};

/** `prompt`: mood, tempo and instruments, in plain words. */
export type Brief = MusicBrief & { prompt: string };

const names = Object.entries(INSTRUMENTS).map(([name, i]) => `- ${name}: ${i.sounds}, keys ${i.low} to ${i.high}${name === "drums" ? ` (only ${Object.entries(DRUMS).map(([k, what]) => `${k} ${what}`).join(", ")})` : ""}`).join("\n");

const SYSTEM = `You compose short instrumental music for films. You write it as a score, in JSON; a synthesizer with a fixed set of instruments plays exactly the notes you write, so everything that is to be heard has to be a note.

The score:
- "version" is ${SCORE_VERSION}. "bpm" counts quarter notes, ${LIMITS.bpm.join(" to ")}.
- All times are in beats from 0, and a beat is a quarter note whatever the meter: beat b sounds at b * 60 / bpm seconds. Fractions are fine.
- "parts": one for each instrument, at most ${LIMITS.parts}. Each note is [start beat, length in beats, MIDI key, velocity 1-127]. "level" is how loud the part is beside the others.
- "dynamics" is the loudness of the whole as points [beat, 0 to 1] with straight lines between them.
Instruments:
${names}

Music that works:
- Choose the tempo so that the moments you are given fall on a beat, the strong ones on the first beat of a bar. That comes before any tempo the brief wishes for.
- One idea that is stated, varied and brought home; a harmony that moves; a melody with rests in it. Play the parts as people do: velocities that breathe, not one loop copied through.
- Fill the length you are given and end inside it: the last harmony starts early enough to ring out, and "dynamics" reach 0 at the end. No note starts after the end.
- Where something else has to be heard, thin the music out: long soft notes in the low and middle keys, no melody, no drums.
- At most ${LIMITS.notes} notes, no more than ${LIMITS.voices} at once.`;

const at = (ms: number) => `${(ms / 1000).toFixed(2)} s`;

/** The request, the same words for the same brief: a call that is sent again is known as the one before. */
export function composeRequest(brief: Brief): { system: string; user: string; schema: typeof SCORE_SCHEMA } {
  const moments = brief.turns.map((t) => `- at ${at(t.at_ms)}: ${CHANGES[t.change]}`);
  const quiet = brief.quiet.map((q) => `- from ${at(q.from_ms)} to ${at(q.to_ms)}`);
  return {
    system: SYSTEM,
    user: [
      `Length: exactly ${at(brief.duration_ms)}.`,
      `The brief: ${brief.prompt}`,
      ...(moments.length ? ["What has to happen, from the start of the music:", ...moments] : []),
      ...(quiet.length ? ["Something else has to be heard here:", ...quiet] : []),
    ].join("\n"),
    schema: SCORE_SCHEMA,
  };
}

/** The same notes on other instruments; what lies outside the new one moves by octaves. */
export function revoice(score: Score, voices: Partial<Record<Instrument, Instrument>>): Score {
  return {
    ...score,
    parts: score.parts.map((p) => {
      const instrument = voices[p.instrument];
      if (!instrument || p.instrument === "drums" || instrument === "drums") return p;
      const { low, high } = INSTRUMENTS[instrument];
      const fit = (key: number) => (key < low ? key + 12 * Math.ceil((low - key) / 12) : key > high ? key - 12 * Math.ceil((key - high) / 12) : key);
      return { ...p, instrument, notes: p.notes.map(([start, length, key, velocity]) => [start, length, fit(key), velocity]) };
    }),
  };
}
