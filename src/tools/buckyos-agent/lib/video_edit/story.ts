// A story as the Agent writes and reads it — a file with clock times and the material's short names — and as it is kept
// (TODO C2–C4). Checked before anything is stored: what does not hold leaves the story as it was, with the reasons.

import { markdownToBlocks, textReplaceAll } from "buckyos";
import * as a from "@video/analysis.ts";
import { differences, type Difference, mergeStory, newStretches, writeStory } from "@video/edits.ts";
import { revisionOf } from "@video/manifest.ts";
import { blocking, problemsOf, timelineOf } from "@video/timeline.ts";
import { INSTRUMENTS } from "../music/score.ts";
import { type Material, materialsOf, stillsOf } from "./look.ts";
import {
  ANALYSIS, canvasOf, CLIPS, clock, CUT, DEFAULT_OUTPUT, DEFAULT_PHOTO_MS, type EventLink, type FileRef, isPhoto, type Json, JOBS, JOINS, type Join, type Limits, MATERIALS, type Motion, MOTIONS, type MusicSpec, type Op, parseClock, type Problem,
  type Request, type Row, SHAPES, type Shot, SOUND_MODES, STORIES, type Story, storyOf, storyOps, setFile, STILLS, type Track, TURNS, change,
} from "./types.ts";
import { bring, commit, EditError, nowText, row, rows, run, storyRows, type Zone } from "./zone.ts";
import { digestOf } from "@video/digest.ts";

export interface StoryFile {
  title: string;
  summary: string;
  /** Why it is told this way: what one wants to know first, when it is answered, what stays. */
  why?: string;
  /** What the reader sees above the shots, as Markdown; the summary and the reasons when it is left out. */
  overview?: string;
  output?: { shape?: string; fade_out?: string };
  limits?: Partial<Limits>;
  shots: ShotFile[];
  tracks?: TrackFile[];
  events?: { id?: string; shot: string; offset?: string; length?: string; target: EventLink["target"] }[];
  /** The revision this was made from, as `video_edit story` printed it. */
  revision?: string;
}
interface ShotFile {
  id?: string;
  title: string;
  material?: string;
  in?: string;
  out?: string;
  duration?: string;
  motion?: string;
  captions?: { text: string; start: string; end: string }[];
  text: string;
  reason: string;
  join?: string;
  sound?: string;
  sound_note?: string;
  still_at?: string;
  fit?: string;
  reveal?: boolean;
  generate?: { prompt: string; length: string; purpose: "bridge" | "missing"; motion?: string; instead?: string; refs?: { material: string; in: string; out: string; as: "first_frame" | "last_frame" | "clip"; keep_sound?: boolean }[] };
}
interface TrackFile {
  id?: string;
  kind: "music" | "voice";
  title?: string;
  material?: string;
  start?: string;
  from: { shot: string; offset?: string } | { at: string };
  to?: { shot: string; offset?: string } | { at: string };
  gain_db?: number;
  fade_in?: string;
  fade_out?: string;
  /** Where the track steps back for what is heard in a shot. */
  quiet?: { shot: string; offset?: string; length?: string; gain_db?: number }[];
  required?: boolean;
  generate?: { prompt: string; instrumental?: boolean; by?: "score" | "audio"; voices?: Record<string, string>; turns?: { shot: string; offset?: string; change: typeof TURNS[number] }[] };
}

const seconds = (ms: number) => clock(ms).replace(/^0:(\d\d\.?\d*)$/, "0:$1");
export function exact(ms: number): string {
  // tenths as a person writes them, else to the millisecond
  return ms % 100 === 0 ? seconds(ms) : `${ms}ms`;
}
export const joinText = (j: Join) => (j.type === "cut" ? "cut" : `${j.type} ${j.ms}ms`);

/** The material of a request, and any further file a story already uses. */
export function labels(request: Request, story?: Story): Material[] {
  const list = materialsOf(request);
  const add = (file: FileRef | undefined, role: string, photo?: true) => {
    if (!file) return;
    const present = list.find((m) => m.file.object_id === file.object_id && m.file.entity_id === file.entity_id);
    if (present) {
      if (photo) present.photo = true;
    } else list.push({ label: `x${list.length + 1}`, title: file.member, role, file, ...(photo ? { photo } : {}) });
  };
  for (const s of story?.shots ?? []) if (s.kind === "footage") add(s.source, "footage", s.photo);
  for (const t of story?.tracks ?? []) add(t.file, t.kind);
  return list;
}

/** A stored story in the form it is written in. */
export function toFile(story: Story, material: Material[], why = ""): StoryFile {
  const label = (file?: FileRef) => material.find((m) => m.file.object_id === file?.object_id && m.file.entity_id === file?.entity_id)?.label;
  const anchor = (at: Track["from"]) => ("shot" in at ? { shot: at.shot, offset: exact(at.offset_ms) } : { at: exact(at.at_ms) });
  return {
    title: story.title, summary: story.summary, ...(why ? { why } : {}), revision: revisionOf(story),
    output: { shape: story.output.shape, fade_out: exact(story.output.fade_out_ms) },
    shots: story.shots.map((s) => ({
      id: s.id, title: s.title, ...(s.kind === "footage" ? { material: label(s.source), ...(s.photo ? { duration: exact(s.out_ms) } : { in: exact(s.in_ms), out: exact(s.out_ms) }) } : {}), text: s.text, reason: s.reason, join: joinText(s.join),
      sound: s.sound.gain_db ? `${s.sound.mode} ${s.sound.gain_db}dB` : s.sound.mode, ...(s.sound_note ? { sound_note: s.sound_note } : {}), ...(s.still && !s.photo ? { still_at: exact(s.still.at_ms) } : {}), ...(s.fit ? { fit: s.fit } : {}), ...(s.reveal ? { reveal: true } : {}),
      ...(s.motion ? { motion: s.motion } : {}),
      ...(s.captions?.length ? { captions: s.captions.map((c) => ({ text: c.text, start: exact(c.start_ms), end: exact(c.end_ms) })) } : {}),
      ...(s.generate ? { generate: { prompt: s.generate.prompt, length: exact(s.out_ms - s.in_ms), purpose: s.generate.purpose, motion: s.generate.motion, instead: s.generate.instead, refs: s.generate.refs?.map((r) => ({ material: material.find((m) => m.file.object_id === r.source)?.label ?? r.source, in: exact(r.in_ms), out: exact(r.out_ms), as: r.as, keep_sound: r.keep_sound })) } } : {}),
    })),
    tracks: story.tracks.map((t) => ({
      id: t.id, kind: t.kind, title: t.title, ...(t.file ? { material: label(t.file) } : {}), start: exact(t.in_ms), from: anchor(t.from), ...(t.to ? { to: anchor(t.to) } : {}), gain_db: t.gain_db, fade_in: exact(t.fade_in_ms), fade_out: exact(t.fade_out_ms),
      ...(t.quiet?.length ? { quiet: t.quiet.map((q) => ({ ...anchor(q), ...(q.length_ms !== undefined ? { length: exact(q.length_ms) } : {}), gain_db: q.gain_db })) as TrackFile["quiet"] } : {}), ...(t.required ? { required: true } : {}),
      ...(t.generate ? { generate: { ...t.generate, ...(t.generate.turns ? { turns: t.generate.turns.map((x) => ({ ...anchor(x), change: x.change })) as NonNullable<TrackFile["generate"]>["turns"] } : { turns: undefined }) } } : {}),
    })),
    ...(story.events.length ? { events: story.events.map((e) => ({ id: e.id, shot: e.shot, offset: exact(e.offset_ms), ...(e.length_ms ? { length: exact(e.length_ms) } : {}), target: e.target })) } : {}),
  };
}

export interface ReadContext {
  material: Material[];
  limits: Limits;
  lengths: Map<string, number>;
  /** The story it changes: what the file leaves out of a shot it keeps comes from here. */
  base: Story | null;
  id: string;
  newId: (n: number) => string;
}

const OBJECT = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** The file as a story; every slip is named where it is, all of them at once. */
export function fromFile(input: unknown, ctx: ReadContext): { story: Story; problems: Problem[]; why: string; overview?: string; stillAt: Map<string, number> } {
  const problems: Problem[] = [];
  const f = (OBJECT(input) ? input : {}) as unknown as StoryFile;
  const say = (message: string, shot?: string) => problems.push({ code: "file", message, ...(shot ? { shot } : {}) });
  const time = (v: string | undefined, what: string, shot?: string, usual = 0): number => {
    if (v === undefined || v === "") return usual;
    const ms = parseClock(String(v));
    if (ms === null) say(`${what}: "${v}" is no time; write 0:08.1, 62.5 or 8100ms`, shot);
    return ms ?? usual;
  };
  const find = (label: string | undefined, what: string, roles: string[], shot?: string): Material | undefined => {
    const m = ctx.material.find((x) => x.label === label);
    if (!m) say(`${what}: there is no material "${label}" (${ctx.material.map((x) => x.label).join(", ")})`, shot);
    else if (!roles.includes(m.role)) {
      say(m.role === "style" ? `${what}: ${label} was given for its style only; nothing of it may be in the film` : `${what}: ${label} is ${m.role}, not ${roles.join(" or ")}`, shot);
      return undefined;
    }
    return m;
  };
  if (!f.title?.trim()) say("title: missing");
  if (!Array.isArray(f.shots)) say("shots: a list of shots");
  const ids = new Map<string, string>();
  const stillAt = new Map<string, number>();
  const kept = new Map((ctx.base?.shots ?? []).map((s) => [s.id, s]));
  const shots = (Array.isArray(f.shots) ? f.shots : []).map((s, i): Shot => {
    const known = s.id !== undefined && kept.has(s.id) ? s.id : undefined;
    const id = known ?? ctx.newId(i + 1);
    if (s.id !== undefined) {
      if (ids.has(s.id)) say(`shot ${i + 1}: the id "${s.id}" is used twice`, s.id);
      ids.set(s.id, id);
    }
    const at = s.id ?? `#${i + 1}`;
    if (!s.title?.trim() || !s.text?.trim() || !s.reason?.trim()) say(`shot ${i + 1}: title, text (what is seen) and reason (why it is here) are for the reader and none may be left out`, at);
    const [kind = "cut", length, extra] = (s.join ?? "cut").trim().split(/\s+/);
    if (!JOINS.includes(kind as Join["type"])) say(`join: "${kind}" is none of ${JOINS.join(", ")}`, at);
    if (extra || (kind === "cut" && length)) say('join: use "cut" alone or a transition with one duration, such as "wipe_left 600ms"', at);
    const join: Join = kind === "cut" || !JOINS.includes(kind as Join["type"]) ? CUT : { type: kind as Join["type"], ms: time(length, "join", at, 800) };
    const m = s.generate ? undefined : find(s.material, `shot ${i + 1}`, ["footage"], at);
    if (m?.photo) {
      if (s.in !== undefined || s.out !== undefined || s.still_at !== undefined) say("a photo takes duration, without in, out or still_at", at);
      if (s.sound !== undefined && s.sound !== "mute") say("a photo has no sound; leave sound out or set it to mute", at);
    } else if (s.duration !== undefined) say("duration is for a photo; give in and out for a video, or generate.length for a generated shot", at);
    const sound = /^(\w+)(?:\s+(-?\d+(?:\.\d+)?)\s*dB)?$/.exec((s.sound ?? (m?.photo ? "mute" : "keep")).trim());
    if (!sound || !SOUND_MODES.includes(sound[1] as never)) say(`sound: "${s.sound}" is none of ${SOUND_MODES.join(", ")} (with a gain: "keep -6dB")`, at);
    if (s.motion !== undefined && !MOTIONS.includes(s.motion as Motion)) say(`motion: choose ${MOTIONS.join(", ")} or leave it out`, at);
    if (s.captions !== undefined && !Array.isArray(s.captions)) say("captions: give a list of { text, start, end }", at);
    const captions = Array.isArray(s.captions) ? s.captions.flatMap((c, n) => {
      const name = `caption ${n + 1}`;
      if (!OBJECT(c) || typeof c.text !== "string" || typeof c.start !== "string" || !c.start.trim() || typeof c.end !== "string" || !c.end.trim()) {
        say(`${name}: give text, start and end, timed from the start of this shot`, at);
        return [];
      }
      return [{ text: c.text, start_ms: time(c.start, `${name} start`, at), end_ms: time(c.end, `${name} end`, at) }];
    }) : [];
    const old = known ? kept.get(known) : undefined;
    const still = old?.source?.object_id === m?.file.object_id ? old?.still : undefined;
    const wish = s.still_at ? time(s.still_at, "still_at", at) : undefined;
    if (wish !== undefined && wish !== still?.at_ms) stillAt.set(id, wish);
    const shared = {
      id, title: s.title ?? "", text: s.text ?? "", reason: s.reason ?? "", join, sound: { mode: (SOUND_MODES.includes(sound?.[1] as never) ? sound![1] : "keep") as Shot["sound"]["mode"], ...(sound?.[2] ? { gain_db: Number(sound[2]) } : {}) },
      ...(s.sound_note ? { sound_note: s.sound_note } : {}), ...(s.fit === "cover" ? { fit: "cover" as const } : {}), ...(s.reveal ? { reveal: true } : {}),
      ...(s.motion ? { motion: s.motion as Motion } : {}), ...(captions.length ? { captions } : {}),
      ...(still && !stillAt.has(id) ? { still } : {}),
    };
    if (s.generate) {
      const length = time(s.generate.length, "generate.length", at);
      const refs = s.generate.refs?.map((r) => {
        const ref = find(r.material, "generate.refs", ["footage"], at);
        if (ref?.photo) say("generate.refs takes a stretch of video; use a photo directly as a shot", at);
        return { source: ref?.file.object_id ?? "", in_ms: time(r.in, "refs.in", at), out_ms: time(r.out, "refs.out", at), as: r.as, ...(r.keep_sound ? { keep_sound: true } : {}) };
      });
      const generate = { prompt: s.generate.prompt, duration_ms: length, purpose: s.generate.purpose, ...(s.generate.motion ? { motion: s.generate.motion } : {}), ...(refs?.length ? { refs } : {}), ...(s.generate.instead ? { instead: s.generate.instead } : {}) };
      // what was made for exactly this stays with it, however the rest of the story changes
      const made = old?.made && old.made.key === generationKey(generate) ? { made: old.made } : {};
      return { ...shared, kind: "generated", in_ms: 0, out_ms: length, generate, ...made };
    }
    if (m?.photo) return { ...shared, kind: "footage", photo: true, source: m.file, in_ms: 0, out_ms: time(s.duration, "duration", at, DEFAULT_PHOTO_MS) };
    return { ...shared, kind: "footage", ...(m ? { source: m.file } : {}), in_ms: time(s.in, "in", at), out_ms: time(s.out, "out", at) };
  });
  const anchor = (at: TrackFile["from"] | undefined, what: string): Track["from"] => {
    if (at && "at" in at) return { at_ms: time(at.at, what) };
    const shot = at && "shot" in at ? at.shot : "";
    if (!ids.has(shot) && !kept.has(shot)) say(`${what}: there is no shot "${shot}"`);
    return { shot: ids.get(shot) ?? shot, offset_ms: time(at && "shot" in at ? at.offset : undefined, what) };
  };
  const tracks = (f.tracks ?? []).map((t, i): Track => {
    const m = t.generate ? undefined : find(t.material, `track ${i + 1}`, t.kind === "voice" ? ["voice", "music"] : ["music", "voice"]);
    const old = ctx.base?.tracks.find((x) => x.id === t.id);
    const at = `track ${i + 1}`;
    const place = (p: { shot: string; offset?: string }, what: string) => anchor({ shot: p.shot, offset: p.offset }, `${at}, ${what}`) as { shot: string; offset_ms: number };
    const quiet = (t.quiet ?? []).map((q) => ({ ...place(q, "quiet"), ...(q.length ? { length_ms: time(q.length, "quiet.length") } : {}), gain_db: q.gain_db ?? -15 }));
    const generate = t.generate ? musicSpec(t.generate, (what) => say(`${at}: ${what}`), (x) => place(x, "turns")) : undefined;
    const length = m && ctx.lengths.get(m.file.object_id);
    return {
      id: t.id && /^[\w-]{1,40}$/.test(t.id) ? t.id : `t${i + 1}`, kind: t.kind === "voice" ? "voice" : "music", ...(t.title ? { title: t.title } : {}), ...(m ? { file: m.file } : {}), in_ms: time(t.start, "start"),
      from: anchor(t.from, `track ${i + 1}`), ...(t.to ? { to: anchor(t.to, `track ${i + 1}`) } : {}), gain_db: Number.isFinite(t.gain_db) ? t.gain_db! : t.kind === "voice" ? 0 : -12,
      fade_in_ms: time(t.fade_in, "fade_in"), fade_out_ms: time(t.fade_out, "fade_out"), ...(length ? { duration_ms: length } : {}), ...(quiet.length ? { quiet } : {}), ...(t.required ? { required: true } : {}),
      ...(generate ? { generate, ...keptMusic(old, generate) } : {}),
    };
  });
  const events = (f.events ?? []).map((e, i): EventLink => ({ id: e.id ?? `e${i + 1}`, ...(anchor({ shot: e.shot, offset: e.offset }, `event ${i + 1}`) as { shot: string; offset_ms: number }), ...(e.length ? { length_ms: time(e.length, "length") } : {}), target: e.target }));
  const shape = f.output?.shape;
  if (shape && !SHAPES.includes(shape as never)) say(`output.shape: "${shape}" is none of ${SHAPES.join(", ")}`);
  // the person's limits hold; a story may only be stricter
  const limits: Limits = {
    footage_only: ctx.limits.footage_only || f.limits?.footage_only === true, local_only: ctx.limits.local_only || f.limits?.local_only === true,
    music_generation: ctx.limits.music_generation && f.limits?.music_generation !== false,
  };
  const base = ctx.base?.output ?? DEFAULT_OUTPUT;
  const output = { ...base, ...(shape && SHAPES.includes(shape as never) ? { shape: shape as Story["output"]["shape"], height: shape === "portrait" ? 1920 : 1080 } : {}), fade_out_ms: time(f.output?.fade_out, "fade_out", undefined, base.fade_out_ms) };
  return { story: { id: ctx.id, title: f.title?.trim() ?? "", summary: f.summary?.trim() ?? "", shots, tracks, events, output, limits }, problems, why: f.why?.trim() ?? "", ...(f.overview ? { overview: f.overview } : {}), stillAt };
}

function musicSpec(g: NonNullable<TrackFile["generate"]>, say: (what: string) => void, place: (at: { shot: string; offset?: string }) => { shot: string; offset_ms: number }): MusicSpec {
  if (!g.prompt?.trim()) say("generate.prompt: the mood, tempo and instruments of the music");
  if (g.by && g.by !== "score" && g.by !== "audio") say(`generate.by: "${g.by}" is neither score nor audio`);
  const pitched = Object.keys(INSTRUMENTS).filter((n) => n !== "drums");
  for (const name of Object.entries(g.voices ?? {}).flat()) if (!pitched.includes(name)) say(`generate.voices: "${name}" is none of ${pitched.join(", ")}`);
  const turns = (g.turns ?? []).map((x) => {
    if (!TURNS.includes(x.change)) say(`generate.turns: "${x.change}" is none of ${TURNS.join(", ")}`);
    return { ...place(x), change: x.change };
  });
  return { prompt: g.prompt ?? "", instrumental: g.instrumental ?? true, ...(g.by ? { by: g.by } : {}), ...(Object.keys(g.voices ?? {}).length ? { voices: g.voices } : {}), ...(turns.length ? { turns } : {}) };
}

/** What in the words for a music model comes from the footage: a line somebody says in it, or an address. */
function carries(prompt: string, clips: readonly Row[]): string | undefined {
  const plain = (s: string) => s.toLowerCase().replace(/[\p{P}\p{Z}\s]+/gu, "");
  const words = plain(prompt);
  const said = clips.map((r) => (r.values.kind === "line" ? String(r.values.text ?? "") : "")).find((line) => plain(line).length >= 4 && words.includes(plain(line)));
  return said ?? /\S*(?::\/\/|@|\bdid:|\bcyfile:|\bws_)\S*/i.exec(prompt)?.[0];
}

/** The tune: the words it was asked for with. Where it turns, how long it plays and how loud are no part of it: a cut
 * that moved lays the same music otherwise. Another tune is asked for in other words. */
export const tuneKey = (g: MusicSpec): string => digestOf([g.prompt, g.instrumental]).slice(0, 24);
/** The tune on its instruments: one file of sound. */
export const soundKey = (g: MusicSpec): string => digestOf([g.prompt, g.instrumental, g.voices ?? {}]).slice(0, 24);
/** What a track has that still answers `generate`: the sound, or only the notes when other instruments are to play them. */
export function keptMusic(has: Pick<Track, "score" | "made"> | undefined, generate: MusicSpec): Pick<Track, "score" | "made"> {
  const score = has?.score?.key === tuneKey(generate) && generate.by !== "audio" ? has.score : undefined;
  const made = has?.made?.key === soundKey(generate) && (!generate.by || generate.by === (has.score ? "score" : "audio")) ? has.made : undefined;
  return { ...(score ? { score } : {}), ...(made ? { made } : {}) };
}

export const generationKey = (g: NonNullable<Shot["generate"]>): string => digestOf(g).slice(0, 24);

/** The shape most of the footage has, by how long it plays. */
export function usualShape(shots: readonly Shot[], facts: Map<string, a.MediaFacts>): Story["output"]["shape"] {
  let upright = 0, lying = 0;
  for (const s of shots) {
    const m = s.source && facts.get(s.source.object_id);
    if (!m) continue;
    if (m.height > m.width) upright += s.out_ms - s.in_ms;
    else lying += s.out_ms - s.in_ms;
  }
  return lying > upright ? "landscape" : "portrait";
}

export interface Written {
  story: string;
  created: boolean;
  revision: string;
  duration_ms: number;
  canvas: string;
  changes: Difference[];
  notes: string[];
}

/** Everything `write` needs to know of what was found so far. */
export async function facts(zone: Zone): Promise<{ analysis: Row[]; clips: Row[]; media: Map<string, a.MediaFacts>; lengths: Map<string, number> }> {
  const [analysis, clips] = [await rows(zone, ANALYSIS), await rows(zone, CLIPS)];
  const media = new Map(analysis.filter((r) => r.values.media).map((r) => [String(r.values.object), r.values.media as a.MediaFacts]));
  return { analysis, clips, media, lengths: new Map([...media].map(([k, m]) => [k, m.duration_ms])) };
}

/** The stretches of `story` nobody has looked at closely yet, by material. */
export function unlooked(story: Story, analysis: Row[], only?: Story | null): Map<string, a.Window[]> {
  const out = new Map<string, a.Window[]>();
  for (const { photo, source } of story.shots) {
    if (photo && source && !analysis.some((r) => r.values.object === source.object_id && (r.values.media as a.MediaFacts)?.photo)) out.set(source.object_id, []);
  }
  for (const s of newStretches(only ?? null, story)) {
    const left = a.missing({ from_ms: s.from_ms, to_ms: s.to_ms }, a.coveredBy(analysis, s.file.object_id, "close"));
    if (left.length) out.set(s.file.object_id, a.mergeWindows([...(out.get(s.file.object_id) ?? []), ...left]));
  }
  return out;
}

/** The story a request is about, with the base it was asked on: what the person saw then. */
export async function current(zone: Zone, id: string): Promise<{ row: Row; shots: Row[]; story: Story; table: string }> {
  const head = await row(zone, STORIES, id);
  const table = String(head?.values.shots ?? "");
  const both = head && table ? await storyRows(zone, id, table, STORIES) : null;
  if (!both) throw new EditError("no_story", `there is no story ${id}`);
  return { ...both, table, story: storyOf(both.row, both.shots) };
}

export async function write(zone: Zone, jobRow: Row, request: Request, input: unknown, base: Story | null, dryRun: boolean): Promise<Written> {
  const target = request.story;
  const now = target ? await current(zone, target) : null;
  const from = target ? base ?? now!.story : null;
  if (target && !base && (input as StoryFile)?.revision && (input as StoryFile).revision !== revisionOf(now!.story)) {
    throw new EditError("stale", "the story has changed since this file was made: print it again with `video_edit story`", { revision: revisionOf(now!.story) });
  }
  const known = await facts(zone);
  const id = target ?? `s-${digestOf([zone.workspace, jobRow.record_id]).slice(0, 12)}`;
  if (!target && await row(zone, STORIES, id)) {
    const done = await current(zone, id);
    return { story: id, created: false, revision: revisionOf(done.story), duration_ms: timelineOf(done.story).duration_ms, canvas: canvasOf(id), changes: [], notes: ["this request already has its story"] };
  }
  const material = labels(request, now?.story);
  const read = fromFile(input, { material, limits: request.limits, lengths: known.lengths, base: from, id, newId: (n) => (target ? zone.id("n-") : `n${n}-${digestOf([id, n]).slice(0, 6)}`) });
  let mine = read.story;
  if (!target && !(input as StoryFile).output?.shape) {
    const shape = usualShape(mine.shots, known.media);
    mine = { ...mine, output: { ...mine.output, shape, height: shape === "portrait" ? 1920 : 1080 } };
  }
  const unknown = material.filter((m) => mine.shots.some((s) => s.source?.object_id === m.file.object_id) && (m.photo ? !known.media.get(m.file.object_id)?.photo : !known.lengths.has(m.file.object_id)));
  const problems = [
    ...read.problems, ...(read.problems.length ? [] : blocking(problemsOf(mine, known.lengths))),
    ...mine.tracks.flatMap((t): Problem[] => {
      const told = t.generate && carries(t.generate.prompt, known.clips);
      return told ? [{ code: "private", message: `generate.prompt: “${told}” is from the footage or an address; a request for music says mood, tempo and instruments and nothing of who or what is filmed`, track: t.id }] : [];
    }),
    ...unknown.map((m): Problem => ({ code: "not_looked_at", message: `${m.label} ${m.title} has not been looked through: \`video_edit look\` first` })),
  ];
  if (problems.length) throw new EditError("story_refused", problems.map((p) => (p.shot ? `[${p.shot}] ` : p.track ? `[${p.track}] ` : "") + p.message).join("\n"), { problems });
  const close = unlooked(mine, known.analysis, from);
  if (close.size) {
    const list = [...close].flatMap(([object, windows]) => windows.map((w) => ({ material: material.find((m) => m.file.object_id === object)?.label, from: exact(w.from_ms), to: exact(w.to_ms) })));
    throw new EditError("look_closely", `these stretches have only been looked at from afar: ${list.map((l) => `${l.material} ${l.from}-${l.to}`).join(", ")}. \`video_edit look <request> --story <file>\` looks at them; read what it finds, then write again`, { stretches: list });
  }

  // brought together with what the person changed meanwhile
  const merged = now && from ? mergeStory(from, mine, now.story) : { story: mine, conflicts: [] };
  if (merged.conflicts.length) throw new EditError("changed_meanwhile", `the person changed the same places meanwhile: ${merged.conflicts.map((c) => `${c.shot ?? "story"}.${c.key}`).join(", ")}`, { conflicts: merged.conflicts });
  const after = blocking(problemsOf(merged.story, known.lengths));
  if (after.length) throw new EditError("story_refused", `with the changes made meanwhile it no longer holds: ${after.map((p) => p.message).join("; ")}`, { problems: after });

  const notes: string[] = [];
  for (const s of merged.story.shots) {
    if (s.kind !== "footage" || s.sound.mode === "mute") continue;
    for (const l of a.cutLines(known.clips, s.source!.object_id, s.in_ms, s.out_ms)) notes.push(`[${s.id}] the cut goes through “${l.text}” (${exact(l.in_ms)}-${exact(l.out_ms)})`);
    if (s.sound_note && known.analysis.filter((r) => r.values.object === s.source!.object_id).every((r) => !["ok", "no_speech"].includes(String(r.values.speech ?? "")))) notes.push(`[${s.id}] the sound of this original could not be examined: “${s.sound_note}” is not confirmed`);
  }
  for (const p of problemsOf(merged.story, known.lengths)) notes.push(p.message);
  if (merged.story.tracks.some((t) => t.generate && !t.made)) {
    const ways = await zone.musicWays(merged.story.limits.local_only);
    if ("why" in ways.score && "why" in ways.audio) {
      const fallback = merged.story.tracks.some((t) => t.kind === "music" && t.generate?.instrumental && !t.made)
        ? "the film can use instrumental music from the local CC0 library" : "the local library has no vocals";
      notes.push(`music generation is unavailable, ${fallback}. ${ways.score.why}. ${ways.audio.why}`);
    }
  }
  const line = timelineOf(merged.story);
  const result = { story: id, created: !target, revision: "", duration_ms: line.duration_ms, canvas: canvasOf(id), changes: now ? differences(now.story, merged.story) : [], notes };
  if (dryRun) return { ...result, revision: revisionOf(merged.story) };

  const { story, operations } = await withStills(zone, merged.story, read.stillAt);
  const at = nowText(zone);
  const closing = (r: Row) => change(JOBS, r, { state: "done", story: id, changes: now ? { list: result.changes as unknown as Json[] } : null, detail: null, stage: null, updated_at: at });
  const last = await row(zone, JOBS, jobRow.record_id);
  if (last?.values.state === "stopped") throw new EditError("stopped", "the person stopped this request");
  // the canvas has the story's title already
  const introduce = (summary: string, why: string) => read.overview ?? [summary, why].filter(Boolean).join("\n\n");
  const why = read.why || String(now?.row.values.why ?? "");
  const ops: Op[] = now
    ? [
      ...operations, ...writeStory(now.row, now.shots, now.table, story, read.why ? { why: read.why } : {}),
      ...await introduction(zone, now.row, introduce(story.summary, why), introduce(now.story.summary, String(now.row.values.why ?? "")), read.overview !== undefined, notes),
      ...await retitled(zone, id, now.story.title, story.title), ...closing(last!),
    ]
    : [...operations, ...storyOps({
      story, project: String(jobRow.values.project ?? ""), why: read.why, job: jobRow.record_id, at, ...(request.from ? { base: { from: request.from } as unknown as Json } : {}),
      overview: markdownToBlocks(introduce(story.summary, read.why)) as unknown as Json[],
    }, request.language, `v${zone.now().toString(36)}z`), ...closing(last!)];
  await commit(zone, ops, story.title);
  return { ...result, revision: revisionOf(story) };
}

/** A canvas goes by its story's title until a person calls it something else. */
async function retitled(zone: Zone, story: string, was: string, next: string): Promise<Op[]> {
  if (next === was) return [];
  const canvas = await zone.aiws.call<{ content: { payload: { title?: string }; key_revs?: Record<string, number> } }>("doc.read", { workspace_id: zone.workspace, entity_id: canvasOf(story) }).catch(() => null);
  if (canvas?.content.payload.title !== was) return [];
  return [{ op: "entity.set_keys", entity_id: canvasOf(story), keys: [{ key: "title", value: next, expect: { rev: canvas.content.key_revs?.title ?? 0 } }] }];
}

/** What stands above the shots says the same as they do: written anew with the story, unless a person rewrote it. */
async function introduction(zone: Zone, story: Row, next: string, was: string, given: boolean, notes: string[]): Promise<Op[]> {
  if (!given && next === was) return [];
  const id = String(story.values.overview ?? "");
  type Doc = Parameters<typeof textReplaceAll>[0];
  const doc = id ? await zone.aiws.call<Doc & Record<string, unknown>>("doc.read", { workspace_id: zone.workspace, entity_id: id }).catch(() => null) : null;
  if (!doc) return [];
  const words = (node: unknown): string => (OBJECT(node) ? typeof node.text === "string" ? node.text : Array.isArray(node.content) ? node.content.map(words).join("") : "" : "");
  const blocks = (list: unknown[]) => JSON.stringify(list.map(words).filter(Boolean));
  const stands = (doc.content?.content?.content ?? []) as unknown[];
  if (!given && blocks(stands) !== blocks(markdownToBlocks(was))) {
    notes.push("the introduction was rewritten by hand and stays as it is; give `overview` to change it");
    return [];
  }
  return textReplaceAll(doc, next) as unknown as Op[];
}

/** Each shot with a still of its own stretch: one that was taken of the original before — its name says of which moment —
 * or one taken now. Never a still of another stretch, and never the picture the file opens with. */
async function withStills(zone: Zone, story: Story, wish: Map<string, number>): Promise<{ story: Story; operations: Op[] }> {
  const dir = await zone.aiws.call<{ content: { payload: { members?: Record<string, { object_id?: string }> }; key_revs?: Record<string, number> } }>("doc.read", { workspace_id: zone.workspace, entity_id: STILLS });
  const held = new Map<string, { file: FileRef; at_ms: number }[]>();
  for (const [member, m] of Object.entries(dir.content.payload.members ?? {})) {
    const name = /^([0-9a-f]{16})\/(\d+)\.jpg$/.exec(member);
    if (name && m.object_id) held.set(name[1], [...(held.get(name[1]) ?? []), { file: { entity_id: STILLS, member, object_id: m.object_id }, at_ms: Number(name[2]) }]);
  }
  const operations: Op[] = [];
  const need = new Map<string, { shot: Shot; at_ms: number }[]>();
  const stills = new Map<string, Shot["still"]>();
  for (const s of story.shots) {
    if (s.kind !== "footage" || !s.source) continue;
    if (s.photo) {
      stills.set(s.id, held.get(stillsOf(s.source.object_id))?.find((f) => f.at_ms === 0) ?? { file: s.source, at_ms: 0 });
      continue;
    }
    const inside = (ms: number) => ms >= s.in_ms && ms < s.out_ms;
    const asked = wish.get(s.id);
    const at = asked !== undefined && inside(asked) ? asked : undefined;
    if (at === undefined && s.still && inside(s.still.at_ms)) {
      stills.set(s.id, s.still);
      continue;
    }
    const middle = Math.floor((s.in_ms + s.out_ms) / 2);
    const near = (held.get(stillsOf(s.source.object_id)) ?? []).filter((x) => inside(x.at_ms)).sort((x, y) => Math.abs(x.at_ms - (at ?? middle)) - Math.abs(y.at_ms - (at ?? middle)))[0];
    if (near && (at === undefined || Math.abs(near.at_ms - at) < 300)) stills.set(s.id, near);
    else need.set(s.source.object_id, [...(need.get(s.source.object_id) ?? []), { shot: s, at_ms: at ?? middle }]);
  }
  for (const [object, list] of need) {
    const shots = await run<a.Shots>(zone, "media.shots", {
      obj_id: object, mode: "windows", interval_ms: 600_000, max_frames: 200, frame_max_edge: a.CLOSE.frame_max_edge, windows: a.mergeWindows(list.map((n) => ({ from_ms: n.at_ms, to_ms: n.at_ms + 60 }))),
    }, ["frames"], { files: [list[0].shot.source!] });
    for (const { shot, at_ms } of list) {
      const frame = shots.frames.filter((f) => f.time_ms >= shot.in_ms && f.time_ms < shot.out_ms).sort((x, y) => Math.abs(x.time_ms - at_ms) - Math.abs(y.time_ms - at_ms))[0];
      if (!frame) continue;
      const member = `${stillsOf(object)}/${frame.time_ms}.jpg`;
      const known = dir.content.payload.members?.[member]?.object_id ?? undefined;
      const object_id = known ?? (await bring(zone, frame.image_obj_id)).object_id;
      if (!known) operations.push(setFile(STILLS, member, object_id, dir.content.key_revs?.[`m:${member}`] ?? 0));
      stills.set(shot.id, { file: { entity_id: STILLS, member, object_id }, at_ms: frame.time_ms });
    }
  }
  const unique = [...new Map(operations.map((o) => [o.name, o])).values()];
  const shots = story.shots.map(({ still: _, ...s }) => (stills.has(s.id) ? { ...s, still: stills.get(s.id) } : s));
  return { story: { ...story, shots }, operations: unique };
}

/** The material of a batch as it is now, for a request that came without a list. */
export async function projectMaterials(zone: Zone, project: string): Promise<NonNullable<Request["materials"]>> {
  const list = await rows(zone, MATERIALS, "project = ?", [project]);
  return list.sort((x, y) => Number(x.values.order ?? 0) - Number(y.values.order ?? 0)).flatMap((r) => {
    const f = r.values.file as FileRef | undefined;
    return f ? [{ title: String(r.values.title), role: (r.values.role ?? "footage") as NonNullable<Request["materials"]>[number]["role"], file: f,
      ...(isPhoto(f.member, String(r.values.media_type ?? "")) ? { photo: true as const } : {}) }] : [];
  });
}
