// Looking through the originals (TODO B1–B4): stills and speech from Workflow, judged by a vision model, kept in the
// Workspace so that the next story — or the next request, after a crash — pays only for what is still missing.

import * as a from "@video/analysis.ts";
import { digestOf } from "@video/digest.ts";
import { ANALYSIS, asList, CLIPS, DEFAULT_PHOTO_MS, type FileRef, insert, isPhoto, type Level, type Op, type Request, type Row, setFile, STILLS } from "./types.ts";
import { bring, commit, EditError, isConflict, nowText, rows, run, type Zone } from "./zone.ts";

export const VISION = "llm.vision";

export interface Material {
  label: string;
  title: string;
  role: string;
  photo?: true;
  file: { entity_id: string; member: string; object_id: string };
}
/** The files of a request, by the names the Agent calls them: m1, m2, … in the person's order. */
export const materialsOf = (request: Request): Material[] => (request.materials ?? []).map((m, i) => ({
  label: `m${i + 1}`, ...m, ...(isPhoto(m.file.member) ? { photo: true as const } : {}),
}));

export interface LookOptions {
  level: Level;
  /** Stretches of a material, by its object id; none: all of it. */
  windows?: Map<string, a.Window[]>;
  language: string;
  localOnly: boolean;
  stopped: () => Promise<boolean>;
}
export interface Looked {
  label: string;
  title: string;
  state: "known" | "looked" | "partial" | "failed";
  media?: a.MediaFacts;
  speech?: string;
  clips: number;
  note?: string;
  tokens: number;
}

/** The folder of an original's stills: named by the object, so that two files of one name never share one. */
export const stillsOf = (object: string) => digestOf(object).slice(0, 16);

const rowId = (prefix: string, of: unknown) => `${prefix}-${digestOf(of).slice(0, 24)}`;

export async function look(zone: Zone, materials: Material[], options: LookOptions): Promise<Looked[]> {
  const out: Looked[] = [];
  const seen = new Set<string>();
  for (const m of materials) {
    if (seen.has(m.file.object_id)) continue;
    seen.add(m.file.object_id);
    const windows = options.windows?.get(m.file.object_id);
    if (options.windows && !windows) continue;
    try {
      out.push(await one(zone, m, options, windows));
    } catch (e) {
      const code = (e as EditError).code;
      // one bad file does not hold up the others; a model that is not there, or a stop, concerns them all
      if (code === "stopped" || code === "model" || code === undefined) throw e;
      zone.say(`${m.label} ${m.title}: ${(e as Error).message}`);
      out.push({ label: m.label, title: m.title, state: "failed", clips: 0, note: `${code}: ${(e as Error).message}`, tokens: 0 });
    }
  }
  return out;
}

async function one(zone: Zone, m: Material, options: LookOptions, asked?: a.Window[]): Promise<Looked> {
  const level = m.photo ? "close" : options.level;
  const object = m.file.object_id;
  const rules = a.rulesOf(level, VISION);
  const before = await rows(zone, ANALYSIS, "object = ?", [object]);
  const facts = before.map((r) => r.values.media as a.MediaFacts | undefined).find(Boolean);
  const covered = a.coveredBy(before, object, level, rules);
  const result: Looked = { label: m.label, title: m.title, state: "known", media: facts, speech: speechOf(before), clips: 0, tokens: 0 };

  let todo: a.Window[];
  if (m.photo) todo = facts?.photo && covered.length ? [] : [{ from_ms: 0, to_ms: DEFAULT_PHOTO_MS }];
  else if (level === "survey") todo = covered.length && facts && a.missing({ from_ms: 0, to_ms: facts.duration_ms }, covered).length === 0 ? [] : [{ from_ms: 0, to_ms: facts?.duration_ms ?? 0 }];
  else {
    const end = facts?.duration_ms ?? Number.MAX_SAFE_INTEGER;
    const wide = a.mergeWindows((asked ?? [{ from_ms: 0, to_ms: end }]).map((w) => ({ from_ms: Math.max(0, w.from_ms - a.MARGIN_MS), to_ms: Math.min(end, w.to_ms + a.MARGIN_MS) })));
    todo = wide.flatMap((w) => a.missing(w, covered)).filter((w) => w.to_ms > w.from_ms);
  }

  // speech is a run of its own: without it the pictures still count, and it can be had later by itself
  const speech: Speech | null = result.speech === undefined || result.speech === "unavailable"
    ? m.photo ? { status: "absent", lines: [] } : await hear(zone, m, options, before)
    : null;
  if (speech) result.speech = speech.status;
  const lines = speech?.lines ?? (await rows(zone, CLIPS, "object = ? AND \"kind#raw\" = 'line'", [object])).map((r) => {
    const f = a.foundOf(r);
    return { start_ms: f.in_ms, end_ms: f.out_ms, text: f.text, precision: (f.precision ?? "segment") as a.Line["precision"] };
  });

  let first = true;
  while (todo.length > 0) {
    if (await options.stopped()) throw new EditError("stopped", "stopped");
    zone.say(`${m.label} ${m.title}: ${m.photo ? "looking at the photo" : level === "survey" ? "looking it through" : `a close look at ${todo.map((w) => `${w.from_ms}-${w.to_ms} ms`).join(", ")}`}`);
    const sampling = level === "survey" ? a.SURVEY : a.CLOSE;
    const shots = await run<a.Shots>(zone, "media.shots", {
      obj_id: object, ...sampling, ...(m.photo ? { mode: "photo", max_frames: 1 } : level === "survey" ? { mode: "survey" } : { mode: "windows", windows: todo.slice(0, 64) }),
    }, ["frames"], { files: [m.file], stopped: options.stopped });
    result.media = shots.media;
    const size = m.photo ? 1 : Math.min(a.FRAMES_PER_ASK, await zone.picturesPerAsk(options.localOnly));
    const clips: a.Clip[] = [];
    let tokens = 0, model = VISION, dropped = 0;
    for (const span of shots.covered) {
      const frames = shots.frames.filter((f) => f.time_ms >= span.from_ms - 200 && f.time_ms < span.to_ms + 200);
      if (!frames.length) continue;
      const lists: a.Clip[][] = [];
      const parts = a.parts(frames, size);
      for (const part of parts) {
        const answer = await judge(zone, part, lines, options, result.speech ?? "unavailable", part === parts.at(-1) ? span.to_ms : part.at(-1)!.time_ms + 1, `${object}/${level}`);
        lists.push(answer.clips);
        [tokens, model, dropped] = [tokens + answer.tokens, answer.model, dropped + answer.dropped];
      }
      clips.push(...a.joinParts(lists));
    }
    if (clips.length === 0) throw new EditError("nothing_found", "the model named no usable stretch", { frames: shots.frames.length }, true);
    await keep(zone, m, level, rules, shots, clips, first ? speech : null, { model, tokens, dropped, stills: shots.frames.length });
    result.state = result.state === "partial" ? "partial" : "looked";
    result.clips += clips.length;
    result.tokens += tokens;
    first = false;
    if (m.photo || level === "survey") break;
    todo = [...shots.gaps, ...todo.slice(64)].filter((w) => w.to_ms - w.from_ms > 40);
  }
  if (first && speech) await keepSpeech(zone, m, before, speech);
  if (result.speech === "unavailable") {
    result.state = result.state === "known" ? "known" : "partial";
    result.note = speech?.note === NO_RECOGNISER
      ? `${NO_RECOGNISER}: go on with the pictures, claim nothing that was said, and mention it in the report`
      : `the sound could not be examined (${speech?.note ?? "speech recognition"}); the pictures count, run it again to add the speech`;
  }
  return result;
}

const speechOf = (list: Row[]): string | undefined => list.map((r) => r.values.speech as string | undefined).filter(Boolean).sort((x, y) => (x === "unavailable" ? 1 : 0) - (y === "unavailable" ? 1 : 0))[0];

const NO_RECOGNISER = "this Zone has no speech recognition";

interface Speech {
  status: "ok" | "no_speech" | "absent" | "unavailable";
  lines: a.Line[];
  note?: string;
}

async function hear(zone: Zone, m: Material, options: Pick<LookOptions, "localOnly" | "stopped">, before: Row[] = []): Promise<Speech> {
  if ((before.find((r) => r.values.media)?.values.media as a.MediaFacts | undefined)?.has_audio === false) return { status: "absent", lines: [] };
  // times first; a recogniser that cannot give them refuses, and is asked for the words alone
  let last: unknown;
  for (const timestamps of ["segment", "none"]) {
    try {
      const heard = await run<{ status: Speech["status"]; lines: a.Line[] }>(zone, "media.speech", { obj_id: m.file.object_id, timestamps, local_only: options.localOnly }, ["heard", "silent"], { files: [m.file], stopped: options.stopped });
      return { status: heard.status, lines: heard.lines };
    } catch (e) {
      if (["stopped", "file_not_usable"].includes((e as EditError).code)) throw e;
      last = e;
      // nobody to ask: neither now without times nor in a minute
      if (/no_candidate_model/.test(`${(e as EditError).code} ${(e as Error).message}`)) return { status: "unavailable", lines: [], note: NO_RECOGNISER };
    }
  }
  zone.say(`${m.label} ${m.title}: no speech recognition (${(last as Error).message})`);
  return { status: "unavailable", lines: [], note: `${(last as EditError).code ?? "error"}: ${(last as Error).message}`.slice(0, 500) };
}

/** What the person said into the microphone instead of writing it. */
export async function dictation(zone: Zone, voice: FileRef, options: Pick<LookOptions, "localOnly" | "stopped">): Promise<string> {
  const heard = await hear(zone, { label: "voice", title: voice.member, role: "voice", file: voice }, options);
  const words = heard.lines.map((l) => l.text.trim()).filter(Boolean).join(" ");
  if (!words) throw new EditError("not_heard", heard.note ? `the recording could not be written down: ${heard.note}` : "nothing was said in the recording", { file: voice.member });
  return words;
}

async function judge(zone: Zone, frames: a.Frame[], lines: a.Line[], options: LookOptions, speech: string, end: number, trace: string) {
  let tokens = 0;
  for (let attempt = 0;; attempt++) {
    const answer = await zone.ask({ system: a.ASK.system, content: a.question(frames, lines, options.language, options.level, speech), schema: a.ASK.schema, localOnly: options.localOnly, traceId: `video_edit:${trace}` });
    tokens += answer.usage?.total_tokens ?? 0;
    const read = a.readAnswer(answer.text, frames, end);
    if (read && read.clips.length > 0) return { ...read, tokens, model: answer.model };
    if (attempt >= 1) throw new EditError("model_answer", "the model gave no list of stretches that could be read", { model: answer.model }, true);
  }
}

const lineRows = (object: string, lines: a.Line[]) => insert(CLIPS, [...new Map(lines.map((l) => [rowId("l", { object, l }), l])).entries()].map(([record_id, l]) => ({ record_id, values: { title: l.text.slice(0, 200) || "…", object, kind: "line", in_ms: l.start_ms, out_ms: l.end_ms, text: l.text, precision: l.precision } })));

async function keep(zone: Zone, m: Material, level: Level, rules: string, shots: a.Shots, clips: a.Clip[], speech: Speech | null, used: Record<string, unknown>) {
  const object = m.file.object_id;
  const short = stillsOf(object);
  const stills = new Map<number, string>();
  for (const c of clips) if (!stills.has(c.key.time_ms)) stills.set(c.key.time_ms, (await bring(zone, c.key.image_obj_id)).object_id);
  const dir = await zone.aiws.call<{ content: { payload: { members?: Record<string, { object_id?: string }> }; key_revs?: Record<string, number> } }>("doc.read", { workspace_id: zone.workspace, entity_id: STILLS });
  const name = (ms: number) => `${short}/${ms}.jpg`;
  const files = [...stills].filter(([ms]) => !dir.content.payload.members?.[name(ms)]).map(([ms, id]) => setFile(STILLS, name(ms), id, dir.content.key_revs?.[`m:${name(ms)}`] ?? 0));
  const held = (ms: number) => ({ entity_id: STILLS, member: name(ms), object_id: dir.content.payload.members?.[name(ms)]?.object_id ?? stills.get(ms)! });
  const operations: Op[] = [
    ...files,
    insert(ANALYSIS, [{ record_id: a.analysisId(object, level, rules, shots.covered), values: {
      title: m.title, object, level, rules, media: shots.media, covered: asList(shots.covered), gaps: asList(shots.gaps), ...(speech ? { speech: speech.status, speech_note: speech.note } : {}), used, made_at: nowText(zone),
    } }]),
    insert(CLIPS, clips.map((c) => ({ record_id: rowId("c", { object, level, rules, in: c.in_ms, out: c.out_ms }), values: {
      title: c.text.slice(0, 200), object, kind: "shot", level, in_ms: c.in_ms, out_ms: c.out_ms, text: c.text, certainty: c.certainty, stills: asList([{ file: held(c.key.time_ms), at_ms: c.key.time_ms }]), rules,
    } }))),
    ...(speech?.lines.length ? [lineRows(object, speech.lines)] : []),
  ];
  try {
    await commit(zone, operations, "video analysis");
  } catch (e) {
    // the same original looked at by another request in the meantime: its findings are there now
    if (!isConflict(e) || !(await rows(zone, ANALYSIS, "_id = ?", [a.analysisId(object, level, rules, shots.covered)])).length) throw e;
  }
}

/** The speech alone, had later than the pictures. */
async function keepSpeech(zone: Zone, m: Material, before: Row[], speech: Speech) {
  const row = before.find((r) => r.values.speech === "unavailable") ?? before[0];
  if (!row || (speech.status === "unavailable" && row.values.speech === "unavailable")) return;
  const cell = (field_id: string) => ({ record_id: row.record_id, field_id, expect: { rev: row.revs[field_id] ?? 0 } });
  await commit(zone, [
    { op: "table.set_values", source_id: ANALYSIS, values: [{ ...cell("speech"), value: speech.status }] },
    ...(speech.lines.length ? [lineRows(m.file.object_id, speech.lines)] : []),
  ], "video speech").catch((e) => { if (!isConflict(e)) throw e; });
}
