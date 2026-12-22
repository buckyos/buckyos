// From a frozen edit list to a film in the Workspace (TODO D3, D4, F4): what is missing is made, Workflow cuts, the film
// is filed beside the others. Each step first looks whether it is done, so that a request picked up again — after a
// crash, a restart, a lost answer — goes on where it stopped and pays nothing twice.

import { manifestDigest, manifestText, type Manifest, montageInput, missingOf, parseManifest } from "@video/manifest.ts";
import { generationKey } from "./story.ts";
import { asList, change, type EventLink, FILM_LIST, FILMS, type FileRef, filmOps, type Json, MADE, type Made, type Op, type Row, setFile, type Shot, STORIES, type Track } from "./types.ts";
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
  const { files, warnings } = await makeMissing(zone, id, manifest, stopped);
  if (manifest.limits.footage_only && (manifest.sources.some((s) => s.role === "generated") || manifest.shots.some((s) => s.kind !== "footage"))) {
    throw new EditError("footage_only", "only pictures the person took may be in this film");
  }

  zone.say("cutting the film");
  await mark(zone, id, { state: "cutting", stage: "cutting", detail: null });
  const input = montageInput(manifest, new Map([...files].map(([k, f]) => [k, f.object_id])));
  const sources: FileRef[] = [...manifest.sources.filter((s) => input.sources.some((x) => x.id === s.id)).map((s) => s.file), ...files.values()];
  const cut = await run<Cut>(zone, "media.montage", { ...input }, ["montage"], { files: sources, stopped, started: async (runId) => { await mark(zone, id, { run: runId }); } });
  const off = manifest.timeline.shots.find((s, i) => cut.shots[i]?.id !== s.shot || cut.shots[i].start_ms !== s.start_ms || cut.shots[i].end_ms !== s.end_ms);
  if (off || Math.abs(cut.duration_ms - manifest.timeline.duration_ms) > 100) {
    throw new EditError("not_as_asked", "the film did not come out on the times of the edit list", { shot: off?.shot, duration_ms: cut.duration_ms, wanted_ms: manifest.timeline.duration_ms });
  }

  await mark(zone, id, { state: "filing", stage: "filing" });
  const asset = await bring(zone, cut.film_obj_id);
  for (let attempt = 0;; attempt++) {
    const now = await job(zone, id);
    if (now.values.state === "stopped") throw new Stopped();
    const name = await freeName(zone, input.name);
    const record = {
      name, file: { entity_id: FILMS, member: name, object_id: asset.object_id }, duration_ms: cut.duration_ms, size: cut.bytes,
      media: { width: cut.width, height: cut.height, fps: cut.fps, video_codec: cut.video_codec, audio_codec: cut.audio_codec }, timeline: manifest.timeline,
      origin: { footage: manifest.shots.filter((s) => s.kind === "footage").length, generated: manifest.shots.filter((s) => s.kind === "generated").map((s) => s.id), music: manifest.tracks.filter((t) => t.generate).map((t) => t.id) },
      warnings: [...warnings, ...cut.warnings], made_at: nowText(zone),
    };
    const used = { ...(now.values.used as Record<string, Json> | undefined), film_ms: zone.now() - started, temp_bytes: cut.temp_bytes ?? null, bytes: cut.bytes };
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

/** The shots and tracks the edit list has no file for: made by a model, each once. A track that cannot be had leaves the
 * shots their own sound; a shot that cannot be had is said, for the person to choose something else. */
async function makeMissing(zone: Zone, id: string, m: Manifest, stopped: () => Promise<boolean>): Promise<{ files: Map<string, FileRef>; warnings: Json[] }> {
  const files = new Map<string, FileRef>();
  const warnings: Json[] = [];
  const { shots, tracks } = missingOf(m);
  if (shots.length + tracks.length === 0) return { files, warnings };
  if (shots.length && m.limits.footage_only) throw new EditError("footage_only", "only pictures the person took may be in this film");
  if (tracks.length && !m.limits.music_generation) throw new EditError("music_not_allowed", "the person has not allowed music to be generated");
  const make = zone.make;
  if (!make) throw new EditError("cannot_generate", "this session cannot generate video or music");
  await mark(zone, id, { state: "generating", stage: "generating" });
  const aspect = m.output.width > m.output.height ? "16:9" : m.output.width < m.output.height ? "9:16" : "1:1";

  for (const item of [...shots.map((s) => ({ kind: "video" as const, id: s.id, title: s.title, spec: s.generate! })), ...tracks.map((t) => ({ kind: "music" as const, id: t.id, title: "", spec: t.generate! }))]) {
    if (await stopped()) throw new Stopped();
    const key = item.kind === "video" ? generationKey(item.spec as NonNullable<Shot["generate"]>) : digestOf(item.spec).slice(0, 24);
    const name = `${item.kind}-${key}`;
    // the same thing made before, for whichever story: a file whose name says what it was made from
    const dir = await zone.aiws.call<{ content: { payload: { members?: Record<string, { object_id?: string }> } } }>("doc.read", { workspace_id: zone.workspace, entity_id: MADE });
    const held = Object.entries(dir.content.payload.members ?? {}).find(([n]) => n.startsWith(`${name}.`));
    if (held?.[1].object_id) {
      files.set(item.id, { entity_id: MADE, member: held[0], object_id: held[1].object_id });
      continue;
    }
    zone.say(item.kind === "video" ? `making the shot “${item.title}”` : "composing the music");
    const tasks = ((await job(zone, id)).values.tasks ?? {}) as Record<string, { task: string; key: string }>;
    const before = tasks[item.id]?.key === key ? tasks[item.id].task : undefined;
    try {
      const refs = item.kind === "video" ? await cutRefs(zone, m, item.spec as NonNullable<Shot["generate"]>, stopped) : [];
      const made = await make.call(zone, {
        kind: item.kind, prompt: [item.spec.prompt, (item.spec as { motion?: string }).motion].filter(Boolean).join("\n"), duration_ms: item.spec.duration_ms, ...(item.kind === "video" ? { aspect } : { instrumental: (item.spec as { instrumental: boolean }).instrumental }),
        refs, localOnly: m.limits.local_only, key: `video-edit:${zone.workspace}:${key}`, ...(before ? { task: before } : {}),
        // kept before the answer is there: a crash now must not pay again
        onTask: async (task) => { await mark(zone, id, { tasks: { ...(((await job(zone, id)).values.tasks ?? {}) as Record<string, Json>), [item.id]: { task, key } } }); },
      });
      const asset = await bring(zone, made.obj_id);
      const facts = await probe(zone, made.obj_id);
      if (item.kind === "video" && facts < item.spec.duration_ms - 100) {
        throw new EditError("made_too_short", `“${item.title}” came out ${facts} ms long instead of ${item.spec.duration_ms}; choose footage for it, or shorten it in the story`, { shot: item.id, duration_ms: facts });
      }
      const member = `${name}.${item.kind === "video" ? "mp4" : asset.media_type.includes("wav") ? "wav" : asset.media_type.includes("ogg") ? "ogg" : "mp3"}`;
      const file: FileRef = { entity_id: MADE, member, object_id: asset.object_id };
      await commit(zone, [setFile(MADE, member, asset.object_id), ...await remember(zone, m.story.id, item, { file, duration_ms: facts, model: made.model, task_id: made.task_id, key })], item.title || "music");
      files.set(item.id, file);
    } catch (e) {
      if (e instanceof Stopped || item.kind === "video") throw e;
      zone.say(`no music: ${(e as Error).message}`);
      warnings.push({ code: "no_music", track: item.id, message: (e as Error).message.slice(0, 300) });
    }
  }
  return { files, warnings };
}

/** What was made, on the story as it is now: the next film of it, or another cut, uses the same file. */
async function remember(zone: Zone, story: string, item: { kind: "video" | "music"; id: string; spec: unknown }, made: Made): Promise<Op[]> {
  const head = await row(zone, STORIES, story);
  if (!head) return [];
  if (item.kind === "music") {
    const list = ((head.values.tracks as { list?: Track[] } | undefined)?.list ?? []).map((t) => (t.id === item.id && t.generate && digestOf(t.generate).slice(0, 24) === made.key ? { ...t, made } : t));
    return change(STORIES, head, { tracks: asList(list) });
  }
  const table = String(head.values.shots ?? "");
  const shot = table ? await row(zone, table, item.id) : null;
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
