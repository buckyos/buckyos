// From a frozen edit list to a film in the Workspace (TODO D3, D4, F4): what is missing is made, Workflow cuts, the film
// is filed beside the others. Each step first looks whether it is done, so that a request picked up again — after a
// crash, a restart, a lost answer — goes on where it stopped and pays nothing twice.

import { manifestDigest, manifestText, type Manifest, type ManifestTrack, montageInput, missingOf, parseManifest } from "@video/manifest.ts";
import { type Instrument, LIMITS, parseScore, ScoreError } from "../music/score.ts";
import { revoice } from "../music/compose.ts";
import { libraryMusic } from "../music/library.ts";
import { ModelError } from "../model.ts";
import { render, RENDERER_VERSION } from "../music/render.ts";
import { generationKey, keptMusic, soundKey, tuneKey } from "./story.ts";
import { asList, change, type EventLink, FILM_LIST, FILMS, type FileRef, filmOps, type Json, MADE, type Made, type MusicSpec, type Op, type Row, setFile, type Shot, STORIES, type Track } from "./types.ts";
import { used as spent } from "./requests.ts";
import { canonical, digestOf } from "@video/digest.ts";
import { timelineOf } from "@video/timeline.ts";
import { bring, commit, EditError, isConflict, job, mark, nowText, row, rows, run, type RunOutput, Stopped, type Zone } from "./zone.ts";

export interface FilmResult {
  film: string;
  title: string;
  file: FileRef;
  duration_ms: number;
  size: number;
  width: number;
  height: number;
  again: boolean;
  warnings: Json[];
  took_ms: number;
}

interface Cut {
  film_obj_id: string;
  bytes: number;
  duration_ms: number;
  width: number;
  height: number;
  fps: number;
  video_codec: string;
  audio_codec: string;
  shots: { id: string; start_ms: number; end_ms: number }[];
  tracks: { id: string; start_ms: number; end_ms: number }[];
  warnings: Record<string, Json>[];
  temp_bytes?: number;
}

export async function makeFilm(zone: Zone, id: string): Promise<FilmResult> {
  const started = zone.now();
  let request = await job(zone, id);
  const film = `f-${digestOf([zone.workspace, id]).slice(0, 16)}`;
  const filed = await row(zone, FILM_LIST, film);
  if (filed) {
    if (request.values.state !== "done") request = await mark(zone, id, { state: "done", film, stage: null, detail: null });
    return resultOf(filed, true, 0);
  }
  if (request.values.state === "stopped") throw new Stopped();
  const manifest = parseManifest(String(request.values.manifest ?? ""));
  // the row is the person's to change as any other: what is cut is what was asked for, or nothing
  if (manifestDigest(manifest) !== request.values.digest) throw new EditError("edit_list_changed", "the edit list is not the one that was asked for; ask for the film again");
  if (canonical(timelineOf({ shots: manifest.shots as unknown as Shot[], tracks: manifest.tracks as unknown as Track[], events: manifest.events as EventLink[] })) !== canonical(manifest.timeline)) {
    throw new EditError("edit_list_changed", "the times of the edit list do not follow from its shots; ask for the film again");
  }
  const stopped = async () => (await job(zone, id)).values.state === "stopped";
  const { files, music, warnings } = await makeMissing(zone, id, manifest, stopped);
  if (manifest.limits.footage_only && (manifest.sources.some((s) => s.role === "generated") || manifest.shots.some((s) => s.kind !== "footage"))) {
    throw new EditError("footage_only", "only pictures the person took may be in this film");
  }

  zone.say("cutting the film");
  await mark(zone, id, { state: "cutting", stage: "cutting", detail: null });
  const input = montageInput(manifest, new Map([...files].map(([k, f]) => [k, f.object_id])));
  const sources: FileRef[] = [...manifest.sources.filter((s) => input.sources.some((x) => x.id === s.id)).map((s) => s.file), ...files.values()];
  const cutting = zone.now();
  const cut = await run<Cut>(zone, "media.montage", { ...input }, ["montage"], { files: sources, stopped, started: async (runId) => { await mark(zone, id, { run: runId }); } });
  const off = manifest.timeline.shots.find((s, i) => cut.shots[i]?.id !== s.shot || cut.shots[i].start_ms !== s.start_ms || cut.shots[i].end_ms !== s.end_ms);
  for (const track of input.tracks) {
    const source = music.get(track.id);
    if (!source || !("library" in source)) continue;
    const placed = cut.tracks.find((c) => c.id === track.id);
    if (placed?.start_ms !== track.start_ms || placed.end_ms !== track.end_ms) {
      throw new EditError("not_as_asked", "the film is missing part of its library music", { track: track.id });
    }
  }
  if (off || Math.abs(cut.duration_ms - manifest.timeline.duration_ms) > 100) {
    throw new EditError("not_as_asked", "the film did not come out on the times of the edit list", { shot: off?.shot, duration_ms: cut.duration_ms, wanted_ms: manifest.timeline.duration_ms });
  }

  const cut_ms = zone.now() - cutting;
  // what is heard in the film, not what was planned for it
  const heard = manifest.tracks.filter((t) => cut.tracks.some((c) => c.id === t.id)).map((t) => {
    const source = music.get(t.id) ?? t;
    if ("library" in source) return { id: t.id, kind: t.kind, from: "library", ...source.library };
    const { score, made } = source;
    return { id: t.id, kind: t.kind, from: !t.generate ? "file" : score ? "score" : "audio", ...(t.generate ? { model: (score ?? made)?.model ?? null, task_id: (score ?? made)?.task_id ?? null, ...(score ? { renderer: RENDERER_VERSION } : {}) } : {}) };
  });
  await mark(zone, id, { state: "filing", stage: "filing" });
  const asset = await bring(zone, cut.film_obj_id);
  for (let attempt = 0;; attempt++) {
    const now = await job(zone, id);
    if (now.values.state === "stopped") throw new Stopped();
    const name = await freeName(zone, input.name);
    const record = {
      name, file: { entity_id: FILMS, member: name, object_id: asset.object_id }, duration_ms: cut.duration_ms, size: cut.bytes,
      media: { width: cut.width, height: cut.height, fps: cut.fps, video_codec: cut.video_codec, audio_codec: cut.audio_codec }, timeline: manifest.timeline,
      origin: { footage: manifest.shots.filter((s) => s.kind === "footage").length, generated: manifest.shots.filter((s) => s.kind === "generated").map((s) => s.id), music: heard.filter((t) => t.from === "score" || t.from === "audio").map((t) => t.id), tracks: heard },
      warnings: [...warnings, ...cut.warnings], made_at: nowText(zone),
    };
    const used = { ...(now.values.used as Record<string, Json> | undefined), film_ms: zone.now() - started, cut_ms, temp_bytes: cut.temp_bytes ?? null, bytes: cut.bytes };
    try {
      await commit(zone, filmOps(film, now, manifest, record as Parameters<typeof filmOps>[3], { used, updated_at: nowText(zone) }), manifest.story.title);
      break;
    } catch (e) {
      if (await row(zone, FILM_LIST, film)) break;
      if (!isConflict(e) || attempt >= 4) throw e;
      await zone.sleep(300);
    }
  }
  return resultOf((await row(zone, FILM_LIST, film))!, false, zone.now() - started);
}

function resultOf(r: Row, again: boolean, took_ms: number): FilmResult {
  const v = r.values;
  const media = (v.media ?? {}) as { width?: number; height?: number };
  return {
    film: r.record_id, title: String(v.title), file: v.file as FileRef, duration_ms: Number(v.duration_ms), size: Number(v.size), width: media.width ?? 0, height: media.height ?? 0, again,
    warnings: ((v.warnings as { list?: Json[] } | undefined)?.list ?? []), took_ms,
  };
}

async function freeName(zone: Zone, wanted: string): Promise<string> {
  const dir = await zone.aiws.call<{ content: { payload: { members?: Record<string, unknown> } } }>("doc.read", { workspace_id: zone.workspace, entity_id: FILMS });
  const taken = new Set(Object.keys(dir.content.payload.members ?? {}).map((n) => n.toLowerCase()));
  const stem = wanted.replace(/\.mp4$/, "");
  let name = wanted;
  for (let n = 2; taken.has(name.toLowerCase()); n++) name = `${stem} ${n}.mp4`;
  return name;
}

type LibraryTrack = NonNullable<Awaited<ReturnType<typeof libraryMusic>>>;

async function makeMissing(zone: Zone, id: string, m: Manifest, stopped: () => Promise<boolean>) {
  const files = new Map<string, FileRef>();
  const music = new Map<string, Music | { library: LibraryTrack["credit"] }>();
  const warnings: Json[] = [];
  const { shots, tracks } = missingOf(m);
  if (shots.length + tracks.length === 0) return { files, music, warnings };
  if (shots.length && m.limits.footage_only) throw new EditError("footage_only", "only pictures the person took may be in this film");
  if (tracks.length && !m.limits.music_generation) throw new EditError("music_not_allowed", "the person has not allowed music to be generated");
  const make = zone.make;
  await mark(zone, id, { state: "generating", stage: "generating" });
  const aspect = m.output.width > m.output.height ? "16:9" : m.output.width < m.output.height ? "9:16" : "1:1";

  for (const shot of shots) {
    if (await stopped()) throw new Stopped();
    const spec = shot.generate!;
    const key = generationKey(spec);
    // the same thing made before, for whichever story: a file whose name says what it was made from
    const held = await madeBefore(zone, new RegExp(`^video-${key}\\.`));
    if (held) {
      files.set(shot.id, held);
      continue;
    }
    zone.say(`making the shot “${shot.title}”`);
    const step = await stepOf(zone, id, shot.id);
    if (!make) throw new EditError("cannot_generate", "this session cannot generate video");
    const made = await make.call(zone, {
      kind: "video", prompt: [spec.prompt, spec.motion].filter(Boolean).join("\n"), duration_ms: spec.duration_ms, aspect, refs: await cutRefs(zone, m, spec, stopped), localOnly: m.limits.local_only,
      key: `video-edit:${zone.workspace}:${key}`, ...(step?.key === key && step.task ? { task: step.task } : {}),
      // kept before the answer is there: a crash now must not pay again
      onTask: (task) => keepStep(zone, id, shot.id, { key, task }),
    });
    const asset = await bring(zone, made.obj_id);
    const facts = await probe(zone, made.obj_id);
    if (facts < spec.duration_ms - 100) {
      throw new EditError("made_too_short", `“${shot.title}” came out ${facts} ms long instead of ${spec.duration_ms}; choose footage for it, or shorten it in the story`, { shot: shot.id, duration_ms: facts });
    }
    const file: FileRef = { entity_id: MADE, member: `video-${key}.mp4`, object_id: asset.object_id };
    await commit(zone, [setFile(MADE, file.member, asset.object_id), ...await rememberShot(zone, m.story.id, shot.id, { file, duration_ms: facts, model: made.model, task_id: made.task_id, key })], shot.title);
    files.set(shot.id, file);
  }
  for (const track of tracks) {
    if (!track.brief) continue;
    if (await stopped()) throw new Stopped();
    try {
      const got = await makeMusic(zone, id, m, track);
      files.set(track.id, got.made.file);
      music.set(track.id, got);
    } catch (e) {
      if (!(e instanceof EditError) || e instanceof Stopped || e.retry) throw e;
      const account = ACCOUNT.includes((e.details as { code?: string } | undefined)?.code ?? "");
      const why = { track: track.id, reason: account ? "account" : e.code, message: e.message.slice(0, 300) };
      const loop = await substitute(m, track, e.code);
      if (loop) {
        if (await stopped()) throw new Stopped();
        const file = await useLibrary(zone, loop, track.brief.duration_ms);
        files.set(track.id, file);
        music.set(track.id, { library: loop.credit });
        warnings.push({ code: "music_fallback", ...why, ...loop.credit });
        zone.say(`using “${loop.credit.title}” from the local music library: ${why.reason}`);
        continue;
      }
      if (track.required) throw new EditError("music_needed", `the person wants music in this film and it could not be had: ${e.message}`, { track: track.id, reason: e.code, details: e.details });
      zone.say(`no music: ${e.message}`);
      warnings.push({ code: "no_music", ...why });
    }
  }
  return { files, music, warnings };
}

async function substitute(m: Manifest, track: ManifestTrack, code: string) {
  if (track.kind !== "music" || !track.generate?.instrumental || !track.brief) return;
  if (!["no_way_to_music", "generation_failed", "cannot_generate", "bad_score"].includes(code)) return;
  const at = m.timeline.tracks.find((t) => t.track === track.id);
  if (!at) return;
  const titles = m.shots.filter((_, i) => m.timeline.shots[i].end_ms > at.start_ms && m.timeline.shots[i].start_ms < at.end_ms).map((s) => s.title);
  return await libraryMusic(track.generate.prompt, [m.story.title, ...titles].join(" "), track.brief.duration_ms);
}

async function useLibrary(zone: Zone, loop: LibraryTrack, need: number): Promise<FileRef> {
  const members = await madeMembers(zone);
  let member = loop.member;
  for (let i = 2; members[member]; i++) {
    const object_id = members[member].object_id;
    if (object_id) {
      const file = { entity_id: MADE, member, object_id };
      if (loop.matches(await zone.read(file))) return file;
    }
    member = loop.member.replace(".mp3", `-${i}.mp3`);
  }
  const asset = await bring(zone, await zone.keep(member, loop.bytes(), "audio/mpeg"));
  const duration_ms = await probe(zone, asset.object_id);
  if (!(duration_ms >= need)) throw new EditError("library_short", `${member} plays ${duration_ms} ms, expected at least ${need}`);
  await commit(zone, [setFile(MADE, member, asset.object_id)], "music library");
  return { entity_id: MADE, member, object_id: asset.object_id };
}

type Music = { made: Made; score?: Made };
/** Refusals that are about the account and not about models: said as such. */
const ACCOUNT = ["credit_insufficient", "quota_exhausted", "budget_exceeded", "provider_balance_exhausted", "model_budget"];

/** What was done for one shot or track of a request, kept on its row before and after everything that is paid for. */
interface Step {
  /** What it was made from. */
  key: string;
  task?: string;
  /** How the music comes; once a model was asked, no other way is tried. */
  way?: "score" | "audio";
  /** Orders before this one that came to nothing. */
  tries?: number;
  score?: Made;
  made?: Made;
  /** It came to nothing for certain, and why. */
  over?: { code: string; message: string; details?: unknown };
}
const stepsOf = async (zone: Zone, id: string) => ((await job(zone, id)).values.tasks ?? {}) as Record<string, Step>;
const stepOf = async (zone: Zone, id: string, item: string): Promise<Step | undefined> => (await stepsOf(zone, id))[item];
const keepStep = async (zone: Zone, id: string, item: string, step: Step) => { await mark(zone, id, { tasks: { ...await stepsOf(zone, id), [item]: step } }); };

async function madeMembers(zone: Zone) {
  const dir = await zone.aiws.call<{ content: { payload: { members?: Record<string, { object_id?: string }> } } }>("doc.read", { workspace_id: zone.workspace, entity_id: MADE });
  return dir.content.payload.members ?? {};
}

async function madeBefore(zone: Zone, name: RegExp): Promise<FileRef | undefined> {
  const held = Object.entries(await madeMembers(zone)).find(([n, f]) => name.test(n) && f.object_id);
  return held && { entity_id: MADE, member: held[0], object_id: held[1].object_id! };
}

/** One track: a score written by a model and played here, or the sound itself from a music model. The notes and the
 * sound are two files, so that a sound that was lost, or is wanted on other instruments, is played again and not paid
 * for again. */
async function makeMusic(zone: Zone, id: string, m: Manifest, track: ManifestTrack): Promise<Music> {
  const spec = track.generate!;
  const brief = { prompt: spec.prompt, ...track.brief! };
  const key = digestOf([soundKey(spec), spec.by ?? null, brief]).slice(0, 24);
  const last = await stepOf(zone, id, track.id);
  let step: Step = last?.key === key ? last : { key };
  if (step.made) return { made: step.made, ...(step.score ? { score: step.score } : {}) };
  const keep = async (more: Partial<Step>) => await keepStep(zone, id, track.id, step = { ...step, ...more });
  if (step.over) {
    if (!track.required || await substitute(m, track, step.over.code)) throw new EditError(step.over.code, step.over.message, step.over.details);
    step = { key, tries: (step.tries ?? 0) + 1 };
  }
  try {
    const held = await musicBefore(zone, spec, key, brief.duration_ms);
    const score = spec.by === "audio" ? undefined : step.score ?? track.score ?? held.score;
    if (held.made) {
      const got = { made: held.made, ...(score ? { score } : {}) };
      const operations = await rememberMusic(zone, m.story.id, track.id, got);
      if (operations.length) await commit(zone, operations, "music");
      await keep(got);
      return got;
    }
    const way = score ? "score" : step.way ?? await wayOf(zone, spec, brief.duration_ms, m.limits.local_only);
    const order = `video-edit:${zone.workspace}:${id}:${track.id}:${key}${step.tries ? `:${step.tries}` : ""}`;
    if (step.way !== way) await keep({ way });
    if (way === "score") {
      const notes = score ? { score, text: new TextDecoder().decode(await zone.read(score.file)) } : await written(zone, id, m, track, brief, key, order, keep);
      return await played(zone, id, m, track, notes.score, notes.text, key, keep);
    }
    if (!zone.make) throw new EditError("cannot_generate", "this session cannot generate audio");
    zone.say("a model is making the music");
    const made = await zone.make({
      kind: "music", prompt: spec.prompt, duration_ms: brief.duration_ms, instrumental: spec.instrumental, refs: [], localOnly: m.limits.local_only, key: order, ...(step.task ? { task: step.task } : {}),
      onTask: (task) => keep({ task }),
    });
    return await filed(zone, m, track, made.obj_id, key, { model: made.model, task_id: made.task_id }, undefined, keep);
  } catch (cause) {
    let error = cause;
    if (cause instanceof ModelError && cause.code === "model_budget") {
      if (step.task) throw new EditError("still_generating", cause.message, { task_id: step.task }, true);
      error = new EditError("generation_failed", cause.message, { code: cause.code });
    }
    if (error instanceof EditError && !(error instanceof Stopped) && !error.retry) await keep({ over: { code: error.code, message: error.message, details: error.details } });
    throw error;
  }
}

/** Music made before for the same words and the same moments, for whichever story, with what is known of it there. */
async function musicBefore(zone: Zone, spec: MusicSpec, key: string, duration_ms: number): Promise<Partial<Music>> {
  const [score, made] = [await madeBefore(zone, new RegExp(`^score-${key}\\.json$`)), await madeBefore(zone, new RegExp(`^music-${key}\\.(wav|mp3|ogg)$`))];
  if (!score && !made) return {};
  const tracks = (await rows(zone, STORIES)).flatMap((r) => (r.values.tracks as { list?: Track[] } | undefined)?.list ?? []);
  const known = (file: FileRef) => tracks.flatMap((t) => [t.score, t.made]).find((x) => x?.file.object_id === file.object_id);
  return {
    ...(score ? { score: known(score) ?? { file: score, duration_ms, key: tuneKey(spec) } } : {}),
    ...(made ? { made: known(made) ?? { file: made, duration_ms: await probe(zone, made.object_id), key: soundKey(spec) } } : {}),
  };
}

/** The way the music comes: asked of the routes, before anything is ordered. */
async function wayOf(zone: Zone, spec: MusicSpec, duration_ms: number, localOnly: boolean): Promise<"score" | "audio"> {
  const ways = await zone.musicWays(localOnly);
  const not = [
    spec.by === "audio" ? "a music model is asked for" : !spec.instrumental ? "a score has no voices" : duration_ms > LIMITS.duration_ms ? `a score plays ${LIMITS.duration_ms / 1000} s at most` : "why" in ways.score ? ways.score.why : null,
    spec.by === "score" ? "a score is asked for" : "why" in ways.audio ? ways.audio.why : null,
  ];
  if (!not[0]) return "score";
  if (!not[1]) return "audio";
  throw new EditError("no_way_to_music", `no music can be made here now. By a score: ${not[0]}. By a music model: ${not[1]}`, { score: not[0], audio: not[1] });
}

/** The score, ordered once, checked, and filed before a note of it is played. */
async function written(zone: Zone, id: string, m: Manifest, track: ManifestTrack, brief: Parameters<Zone["compose"]>[0]["brief"], key: string, order: string, keep: (more: Partial<Step>) => Promise<void>): Promise<{ score: Made; text: string }> {
  zone.say("a model is writing the music");
  const started = zone.now();
  const got = await zone.compose({ brief, localOnly: m.limits.local_only, key: order, onTask: (task) => keep({ task }) });
  const answered = zone.now();
  await spent(zone, id, { compose_ms: answered - started, tokens: got.tokens });
  checked(track, () => parseScore(got.text, brief.duration_ms));
  await spent(zone, id, { check_ms: zone.now() - answered });
  const object = await bring(zone, await zone.keep("score.json", new TextEncoder().encode(got.text), "application/json"));
  const file: FileRef = { entity_id: MADE, member: `score-${key}.json`, object_id: object.object_id };
  const score: Made = { file, duration_ms: brief.duration_ms, model: got.model, task_id: got.task_id, key: tuneKey(track.generate!), ...(got.cost ? { cost: got.cost } : {}) };
  await commit(zone, [setFile(MADE, file.member, file.object_id), ...await rememberMusic(zone, m.story.id, track.id, { score })], "score");
  await keep({ score });
  return { score, text: got.text };
}

/** The sound of a score, played here at the length it was written for. */
async function played(zone: Zone, id: string, m: Manifest, track: ManifestTrack, score: Made, text: string, key: string, keep: (more: Partial<Step>) => Promise<void>): Promise<Music> {
  zone.say("playing the score");
  const started = zone.now();
  const { wav, duration_ms, silences } = checked(track, () => render(revoice(parseScore(text, score.duration_ms), (track.generate!.voices ?? {}) as Partial<Record<Instrument, Instrument>>), score.duration_ms));
  await spent(zone, id, { render_ms: zone.now() - started });
  if (silences.length) zone.say(`the music rests ${silences.map((s) => `from ${s.from_ms} to ${s.to_ms} ms`).join(", ")}`);
  return await filed(zone, m, track, await zone.keep("music.wav", wav, "audio/wav"), key, { model: score.model, task_id: score.task_id }, { score, duration_ms }, keep);
}

function checked<T>(track: ManifestTrack, look: () => T): T {
  try {
    return look();
  } catch (e) {
    if (e instanceof ScoreError) throw new EditError("bad_score", `the score cannot be played: ${e.message}`.slice(0, 1000), { track: track.id });
    throw e;
  }
}

/** Sound, looked at as the film will read it, then filed. */
async function filed(zone: Zone, m: Manifest, track: ManifestTrack, obj_id: string, key: string, by: Pick<Made, "model" | "task_id">, of: { score: Made; duration_ms: number } | undefined, keep: (more: Partial<Step>) => Promise<void>): Promise<Music> {
  const asset = await bring(zone, obj_id);
  const duration_ms = await probe(zone, obj_id);
  if (of && Math.abs(duration_ms - of.duration_ms) > 20) throw new EditError("render_failed", `the music plays ${duration_ms} ms, its score ${of.duration_ms}`, { track: track.id }, true);
  const member = `music-${key}.${of || asset.media_type.includes("wav") ? "wav" : asset.media_type.includes("ogg") ? "ogg" : "mp3"}`;
  const got: Music = { made: { file: { entity_id: MADE, member, object_id: asset.object_id }, duration_ms, ...by, key: soundKey(track.generate!) }, ...(of ? { score: of.score } : {}) };
  await commit(zone, [setFile(MADE, member, asset.object_id), ...await rememberMusic(zone, m.story.id, track.id, got)], "music");
  await keep(got);
  return got;
}

/** What was made, on the story as it is now: the next film of it, or another cut, uses the same file. */
async function rememberMusic(zone: Zone, story: string, track: string, got: Partial<Music>): Promise<Op[]> {
  const head = await row(zone, STORIES, story);
  if (!head) return [];
  const list = ((head.values.tracks as { list?: Track[] } | undefined)?.list ?? []).map((t) => (t.id === track && t.generate ? { ...t, ...keptMusic({ ...t, ...got }, t.generate) } : t));
  return change(STORIES, head, { tracks: asList(list) });
}

async function rememberShot(zone: Zone, story: string, id: string, made: Made): Promise<Op[]> {
  const table = String((await row(zone, STORIES, story))?.values.shots ?? "");
  const shot = table ? await row(zone, table, id) : null;
  return shot?.values.generate && generationKey(shot.values.generate as NonNullable<Shot["generate"]>) === made.key ? change(table, shot, { made }) : [];
}

/** How long a file really plays: from the file, not from what was asked for. */
async function probe(zone: Zone, obj_id: string): Promise<number> {
  return (await run<{ duration_ms: number }>(zone, "media.piece", { obj_id, as: "length" }, ["piece"], { files: [] })).duration_ms;
}

/** The pieces of footage a model may see: cut to the stretch that was allowed, without their sound unless that was
 * allowed too. The whole original never leaves. */
async function cutRefs(zone: Zone, m: Manifest, spec: NonNullable<Shot["generate"]>, stopped: () => Promise<boolean>): Promise<{ as: string; obj_id: string }[]> {
  if (!spec.refs?.length) return [];
  if (m.limits.local_only) throw new EditError("local_only", "the footage may not leave the Zone, and this shot is to be made from it");
  const materials = await rows(zone, "vs-materials");
  const out: { as: string; obj_id: string }[] = [];
  for (const ref of spec.refs) {
    const file = m.sources.find((s) => s.file.object_id === ref.source)?.file ?? materials.map((r) => r.values.file as FileRef | undefined).find((f) => f?.object_id === ref.source);
    if (!file) throw new EditError("ref_missing", "a reference of this shot is no longer among the material");
    const piece = await run<{ obj_id: string }>(zone, "media.piece", { obj_id: ref.source, from_ms: ref.in_ms, to_ms: ref.out_ms, as: ref.as, keep_sound: ref.keep_sound === true }, ["piece"], { files: [file], stopped });
    out.push({ as: ref.as, obj_id: piece.obj_id });
  }
  return out;
}

export type { RunOutput };
export { manifestText };
