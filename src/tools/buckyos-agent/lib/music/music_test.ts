// deno test -A lib/music   (in src/tools/buckyos-agent)
import assert from "node:assert/strict";
import { readWav, render } from "./render.ts";
import { checkScore, LIMITS, parseScore, type Score, SCORE_SCHEMA, ScoreError } from "./score.ts";
import { sampleScore } from "./testing.ts";

const refused = (run: () => unknown, message: string) => assert.throws(run, (e) => e instanceof ScoreError && (assert.ok(e.message.includes(message), e.message), true));
const same = (a: Uint8Array, b: Uint8Array) => a.length === b.length && a.every((x, i) => x === b[i]);

Deno.test("23 seconds are 1 104 000 frames of 48 kHz stereo, whole, unclipped and without a hole", () => {
  const { wav, frames, duration_ms, silences } = render(checkScore(sampleScore(23_000), 23_000), 23_000);
  const read = readWav(wav);
  assert.deepEqual([frames, duration_ms, silences], [1_104_000, 23_000, []]);
  assert.deepEqual([read.rate, read.channels, read.frames], [48_000, 2, 1_104_000]);
  assert(read.peak > 3000 && read.peak < 32_767, `peak ${read.peak}`);
  assert(read.samples.subarray(-20).every((s) => Math.abs(s) < 30), "it ends in a click");
});

Deno.test("a length that is no whole second is kept to the frame", () => {
  for (const ms of [7_337, 11_001]) {
    const { wav, duration_ms } = render(checkScore(sampleScore(ms, "strings"), ms), ms);
    assert.deepEqual([readWav(wav).frames, duration_ms], [ms * 48, ms]);
  }
});

Deno.test("the same score is the same file, and any other score or seed is another", () => {
  const ms = 6_000;
  const score = sampleScore(ms);
  const first = render(score, ms).wav;
  assert(same(first, render(structuredClone(score), ms).wav));
  const higher = structuredClone(score);
  higher.parts[0].notes[0][2] += 1;
  assert(!same(first, render(higher, ms).wav));
  assert(!same(first, render(sampleScore(ms, "strings"), ms).wav));
  assert(!same(first, render(score, ms, 7).wav));
});

Deno.test("one tune on another instrument keeps its notes and sounds different", () => {
  const ms = 5_000;
  const score = sampleScore(ms, "strings");
  const onPiano = { ...score, parts: score.parts.map((p) => (p.instrument === "strings" ? { ...p, instrument: "piano" as const } : p)) };
  checkScore(onPiano, ms);
  assert(!same(render(score, ms).wav, render(onPiano, ms).wav));
});

Deno.test("rests are heard as rests: a few seconds without notes are named, and a quiet part is not raised", () => {
  const score = sampleScore(12_000, "strings");
  score.parts = [{ instrument: "bass", level: 1, notes: [[0, 1, 40, 90], [10, 1, 40, 90]] }];
  score.dynamics = [[0, 1], [12, 1]];
  const { silences } = render(checkScore(score, 12_000), 12_000);
  assert.deepEqual(silences.length, 1);
  assert(silences[0].from_ms >= 1_000 && silences[0].to_ms <= 10_100, JSON.stringify(silences));
});

Deno.test("nothing audible is no music", () => {
  const score = { ...sampleScore(4_000), dynamics: [[0, 0]] as Score["dynamics"] };
  refused(() => render(checkScore(score, 4_000), 4_000), "nothing would be heard");
});

Deno.test("what is wrong with a score is said with its part and note", () => {
  const ms = 8_000;
  // deno-lint-ignore no-explicit-any
  const broken = (change: (s: any) => void) => {
    const score = structuredClone(sampleScore(ms));
    change(score);
    return () => parseScore(JSON.stringify(score), ms);
  };
  // deno-lint-ignore no-explicit-any
  const cases: [string, (s: any) => void][] = [
    ["part 1 (piano), note 3: key 130 is outside 21 to 108", (s) => s.parts[0].notes[2][2] = 130],
    ["part 3 (drums), note 1: there is no drum on key 50", (s) => s.parts[2].notes[0][2] = 50],
    ["part 2 (guitar), note 2: it starts at beat 90, and the music ends at beat 12.8", (s) => s.parts[1].notes[1][0] = 90],
    ["part 2 (guitar), note 1: a length of 0 beats", (s) => s.parts[1].notes[0][1] = 0],
    ["part 1 (piano), note 1: four numbers are expected", (s) => s.parts[0].notes[0] = [0, 1, "60", 80]],
    ["part 1 (piano), note 1: velocity 0", (s) => s.parts[0].notes[0][3] = 0],
    ["part 2: “theremin” is none of piano", (s) => s.parts[1].instrument = "theremin"],
    ["part 2: “constructor” is none of piano", (s) => s.parts[1].instrument = "constructor"],
    ["part 1: “sample” does not belong here", (s) => s.parts[0].sample = "file:///etc/passwd"],
    ["score: “script” does not belong here", (s) => s.script = "fetch('http://x')"],
    ["bpm: 40 to 220", (s) => s.bpm = 4000],
    ["version 2 is not played here", (s) => s.version = 2],
    ["dynamics, point 2: it comes before point 1", (s) => s.dynamics = [[5, 1], [1, 1]]],
    ["notes sound at once at beat 0", (s) => s.parts[0].notes = Array.from({ length: LIMITS.voices + 1 }, (_, i) => [0, 1, 21 + i, 60])],
    [`more than ${LIMITS.notes} notes`, (s) => s.parts.push({ ...s.parts[0], notes: Array.from({ length: LIMITS.notes }, () => [0, 1, 60, 60]) })],
  ];
  for (const [message, change] of cases) refused(broken(change), message);
  refused(() => parseScore("not json", ms), "no JSON");
  refused(() => parseScore(`"${"x".repeat(LIMITS.bytes)}"`, ms), "larger than");
  refused(() => checkScore(sampleScore(ms), LIMITS.duration_ms + 1), "cannot be played here");
  // a score of another length is not cut to this one without a word
  refused(() => checkScore(sampleScore(60_000), ms), "the music ends at beat 12.8");
});

Deno.test("the schema the model answers in is strict all the way down", () => {
  // deno-lint-ignore no-explicit-any
  const walk = (s: any): void => {
    if (s.type === "object") {
      assert.deepEqual([s.additionalProperties, s.required], [false, Object.keys(s.properties)]);
      Object.values(s.properties).forEach(walk);
    } else if (s.type === "array") walk(s.items);
  };
  walk(SCORE_SCHEMA.schema);
});

Deno.test("the largest score that is taken is played in a minute", () => {
  const ms = LIMITS.duration_ms;
  const score = sampleScore(ms);
  const started = performance.now();
  const { frames } = render(checkScore(score, ms), ms);
  assert.deepEqual(frames, ms * 48);
  assert(performance.now() - started < 60_000);
});
