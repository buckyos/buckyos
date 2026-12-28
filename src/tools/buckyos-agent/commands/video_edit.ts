// video_edit — smart video editing in an AI Workspace, the Agent's side.
// Doc: src/frame/aiworkspace/video-edit/README.md; how a work session goes about it: cmd_skills/video_edit.
// The parts are in lib/video_edit/: requests (who has one), look (what is in the originals), story (the script and its
// shots), film (from the edit list to the file). Every verb can be run again; none starts what it did not say.

import { ArgError, bailArgError, parseArgvOrExit, requireString } from "../lib/cli.ts";
import { bailRuntimeError, emitAndExit, errorResult, EXIT_AICC_FAILED, EXIT_ARG_ERROR, EXIT_SUCCESS, successResult } from "../lib/result.ts";
import type { JsonValue } from "../lib/types.ts";
import { coveredBy, findings } from "@video/analysis.ts";
import { revisionOf } from "@video/manifest.ts";
import { problemsOf, timelineOf } from "@video/timeline.ts";
import { ANALYSIS, CLIPS, clock, DEFAULT_PHOTO_MS, JOBS, JOINS, type Level, MAX_CAPTION_CHARS, MAX_CAPTIONS, MOTIONS, parseClock, type Request, type Row, STORIES, type Story } from "../lib/video_edit/types.ts";
import { look, type Material, materialsOf } from "../lib/video_edit/look.ts";
import { current, exact, facts, fromFile, labels, type StoryFile, toFile, unlooked, write } from "../lib/video_edit/story.ts";
import { makeFilm } from "../lib/video_edit/film.ts";
import { open, report, requestIn, take, used } from "../lib/video_edit/requests.ts";
import { connect } from "../lib/video_edit/connect.ts";
import { EditError, isConflict, job, mark, rows, type Zone } from "../lib/video_edit/zone.ts";

const TOOL = "video_edit";

export const HELP = `Usage: video_edit <verb> [request] --workspace <ws_…> [options]

Smart video editing in an AI Workspace: a request there (a row of vs-jobs) → the footage looked through →
a story as a canvas of shots → a film. The Workspace holds everything; run any verb again after a break and
it goes on where it was.

  requests                     requests that are not finished
  take <request>               take it for this work session; prints what the person asked, the material (m1, m2, …)
                               and what it may use. Refused while another session has it.
  look <request>               examine each photo once, and videos for stills, speech and usable stretches.
      --material m1,m3           these only
      --time 0:08-0:15           closely at a stretch (with one --material)
      --story <file.json>        closely at every stretch a story file uses, its new ones first
  clips <request>              the stretches and lines found, in time order
      --material m2  --time 0:00-1:00  --page 2
  story <story id>             a story in the form it is written in  [--out <file.json>]
  write <request> --story <file.json>
                               check the story and put it into the Workspace: a new canvas, or — for a change — only what
                               differs, laid over what the person changed meanwhile. Nothing is stored when it does not hold.
      --dry-run                  check only
  film <request>               make the film of a film request: generate what is missing (if allowed), cut, file it
  report <request> --state waiting|failed --detail <text>
                               why it cannot go on, for the person to read
  check <file.json> …          check a story file's times offline; give video lengths and identify photos with --lengths
      --lengths '{"m1":"photo","m2":"0:20"}'

Story file:
  { "title", "summary", "why", "overview"?: Markdown, "output"?: {"shape": portrait|landscape|square, "fade_out"},
    "shots": [{ "title", "material": "m2", "in": "0:08", "out": "0:13", "text": what is seen, "reason": why it is here,
                "join"?: "cut" or a transition with duration, e.g. "wipe_left 600ms" (${JOINS.slice(1).join(", ")}),
                "motion"?: ${MOTIONS.join("|")} (move within the original picture),
                "captions"?: [{ "text": "At last", "start": "0:00.5", "end": "0:03" }],
                "sound"?: "keep" | "under" | "mute" (+ " -6dB"), "sound_note"?, "still_at"?, "fit"?: contain|cover,
                "reveal"?: true (nothing before it may let it through), "id": keep it when changing a story,
                "generate"?: { "prompt", "length", "purpose": missing|bridge, "motion"?, "instead"?, "refs"? } }],
    "tracks"?: [{ "id", "kind": music|voice, "material": "m5", "from": {"shot": id, "offset": "0:00"}, "to"?, "start"?,
                  "gain_db"?, "fade_in"?, "fade_out"?, "required"?: true (the person wants music: no film without it),
                  "quiet"?: [{ "shot", "offset"?, "length"?, "gain_db"?: -15; -60 is silence }] (steps back for the
                  seconds of a line or a sound, not for whole shots; to the end of the shot without a length),
                  "generate"?: { "prompt": mood, tempo, instruments, "instrumental"?: true, "by"?: score|audio,
                                 "voices"?: {"strings": "piano"} (same notes, other instruments),
                                 "turns"?: [{ "shot", "offset"?, "change": enter|lift|open|soften|stop|close }] } }],
    "events"?: [{ "shot", "offset", "target": {"entity_id"} }] }
  Give shots that a track or an event points at an "id". Times: 0:08, 1:02.5, 62.5 or 8100ms, from the start of the original.
  A photo uses "duration" (default ${exact(DEFAULT_PHOTO_MS)}) in place of "in" and "out". It is silent and has no "still_at".
  Captions are burned into the film. Start/end count from this shot's first frame. Up to ${MAX_CAPTIONS} per shot, one line of
  ${MAX_CAPTION_CHARS} characters at most. Avoid overlaps, including during a dissolve, wipe or slide.
  If instrumental music generation fails, film uses the local CC0 library and reports music_fallback with the track title and reason.
`;

const PAGE = 60;

function windowOf(text: string): { from_ms: number; to_ms: number } {
  const [from, to] = text.split(/\s*-\s*/).map((t) => parseClock(t));
  if (from === null || from === undefined || to === null || to === undefined || to <= from) throw new ArgError(`--time takes from-to, such as 0:08-0:15, not ${text}`);
  return { from_ms: from, to_ms: to };
}

function chosen(material: Material[], text: string | undefined): Material[] {
  if (!text) return material;
  return text.split(",").map((label) => {
    const m = material.find((x) => x.label === label.trim());
    if (!m) throw new ArgError(`there is no material ${label} (${material.map((x) => x.label).join(", ")})`);
    return m;
  });
}

const allowed = (r: Request) => [
  r.limits.footage_only ? "only the person's own pictures: no generated shot or transition" : "a missing shot or transition may be generated",
  r.limits.local_only ? "the footage stays in the Zone: local models only" : "the Zone's usual models may look at the footage",
  r.limits.music_generation ? "music may be generated; what a model is told is mood, tempo and instruments, never the footage" : "no generated music: use what is in the material, else the shots' own sound; where new music would help, tell the person that they can allow it (允许生成配乐)",
];

/** What the routes say of music now; nothing is made. */
async function musicWays(zone: Zone, r: Request): Promise<string> {
  const { score, audio } = await zone.musicWays(r.limits.local_only);
  return [
    "ways to new music here now, used in this order when the film is made:",
    "model" in score ? `  a score written by ${score.model} and played in the Zone (instrumental, up to 5 minutes)` : `  no score: ${score.why}`,
    "model" in audio ? `  sound from ${audio.model}` : `  no music model: ${audio.why}`,
    "  local CC0 library for instrumental music if generation fails or is unavailable",
  ].join("\n");
}

async function describe(zone: Zone, r: Row, request: Request): Promise<string> {
  const analysed = await rows(zone, ANALYSIS);
  const lines = [`request ${r.record_id} (${r.values.kind}): ${r.values.title}`, `asked: ${request.words || "(nothing said: propose one story yourself)"}`, `language: ${request.language}`, ...allowed(request).map((a) => `- ${a}`), ...(r.values.kind === "film" ? ["- `film` makes what its edit list still lacks, music too, within these limits"] : request.limits.music_generation ? [await musicWays(zone, request)] : [])];
  if (request.story) lines.push(`changes story ${request.story}${request.shots?.length ? `, at shots ${request.shots.join(", ")}` : ""}`);
  for (const f of request.from ?? []) {
    if (f.story !== request.story) {
      lines.push(`starts from story ${f.story} at revision ${f.revision}${f.shots?.length ? ` (shots ${f.shots.join(", ")})` : ""}`);
      continue;
    }
    // what the person had before them when they asked: the same words asked twice are two changes
    const { story } = await current(zone, f.story);
    lines.push(revisionOf(story) === f.revision
      ? `  asked with the story on the screen as it is now (${clock(timelineOf(story).duration_ms)}): whatever was changed before is in it already, and this comes on top`
      : `  asked with revision ${f.revision} on the screen; the story was changed since`);
  }
  if (r.values.kind !== "film") {
    lines.push("material:");
    for (const m of materialsOf(request)) {
      const seen = analysed.filter((x) => x.values.object === m.file.object_id);
      const media = seen.find((x) => x.values.media)?.values.media as { duration_ms: number; width: number; height: number } | undefined;
      const kind = m.photo ? `${m.role}, photo` : m.role;
      const duration = media && !m.photo ? ` ${clock(media.duration_ms)}` : "";
      lines.push(`  ${m.label} ${m.title} [${kind}]${duration}${media ? ` ${media.width}x${media.height}` : ""} ${seen.length ? "looked through" : "not looked at"}`);
    }
  }
  if (r.values.kind === "story") {
    // another telling has to be another one: what was told of this footage, by which shots
    const told = (await rows(zone, STORIES)).filter((x) => x.values.project === r.values.project && x.values.state !== "archived");
    if (told.length) lines.push("told already (a new story differs in what it shows first or in when it answers; these stay as they are):");
    for (const x of told) {
      const { story } = await current(zone, x.record_id);
      const material = labels(request, story);
      const cuts = story.shots.map((k) => `${k.title} (${k.source ? `${material.find((m) => m.file.object_id === k.source!.object_id)?.label} ${k.photo ? "photo " : exact(k.in_ms) + "-"}${exact(k.out_ms)}` : "generated"})`);
      lines.push(`  ${story.id} “${story.title}” ${clock(timelineOf(story).duration_ms)}: ${cuts.join(" → ")}`);
    }
  }
  lines.push(`this request is open until ${r.values.kind === "film" ? "`film`" : "`write`"} or \`report\` closes it`);
  return lines.join("\n");
}

async function clipText(zone: Zone, material: Material[], within: { from_ms: number; to_ms: number } | undefined, page: number): Promise<string> {
  const [all, analysis] = [await rows(zone, CLIPS), await rows(zone, ANALYSIS)];
  const lines = material.flatMap((m) => {
    if (m.photo) {
      const found = findings(all, m.file.object_id);
      return [`${m.label} ${m.title} [${m.role}, photo] ${found.length ? 'set "duration" for the hold' : "nothing found yet"}`, ...found.map((f) => `  ${f.certainty === "seen" ? "" : `[${f.certainty}] `}${f.text}`)];
    }
    const found = findings(all, m.file.object_id, within);
    const close = coveredBy(analysis, m.file.object_id, "close").map((w) => `${exact(w.from_ms)}-${exact(w.to_ms)}`);
    return [`${m.label} ${m.title} [${m.role}]${found.length ? "" : ": nothing found yet"}${close.length ? ` looked at closely: ${close.join(", ")}` : ""}`, ...found.map((f) => f.kind === "line"
      ? `  ${exact(f.in_ms)}-${exact(f.out_ms)} speech${f.precision === "segment" ? " (somewhere in it)" : ""}: “${f.text}”`
      : `  ${exact(f.in_ms)}-${exact(f.out_ms)} ${f.level === "close" ? "" : "(from afar) "}${f.certainty === "seen" ? "" : `[${f.certainty}] `}${f.text}${f.stills[0] ? `  still ${exact(f.stills[0].at_ms)} ${f.stills[0].file.object_id}` : ""}`)];
  });
  const pages = Math.max(1, Math.ceil(lines.length / PAGE));
  if (page > pages) throw new ArgError(`there are ${pages} pages`);
  return [...lines.slice((page - 1) * PAGE, page * PAGE), ...(pages > 1 ? [`page ${page} of ${pages}`] : [])].join("\n");
}

const readJson = async (path: string): Promise<unknown> => {
  try {
    return JSON.parse(await Deno.readTextFile(path));
  } catch (e) {
    throw new ArgError(`${path}: ${(e as Error).message}`);
  }
};

/** The story a file was printed from, kept beside it: what changed is judged against that, not against today. */
const basePath = (path: string) => `${path}.base`;

export async function act(zone: Zone, verb: string, id: string | undefined, flags: Map<string, string | true>): Promise<{ summary: string; output: string; detail: JsonValue }> {
  const need = (what: string) => {
    if (!id) throw new ArgError(`video_edit ${verb} takes ${what}`);
    return id;
  };
  switch (verb) {
    case "requests": {
      const list = await open(zone);
      return { summary: `${list.length} open`, output: list.map((r) => `${r.record_id} ${r.values.kind} ${r.values.state} ${r.values.title}${r.values.session ? ` (session ${r.values.session})` : ""}`).join("\n") || "none", detail: { requests: list.map((r) => r.record_id) } };
    }
    case "take": {
      const taken = await take(zone, need("a request"));
      return { summary: `${taken.resumed ? "taken up again" : "taken"}: ${taken.row.values.title}`, output: await describe(zone, taken.row, taken.request), detail: { request: taken.row.record_id, kind: String(taken.row.values.kind), session: zone.me.session, attempt: Number(taken.row.values.attempt) } };
    }
    case "look": {
      const r = await job(zone, need("a request"));
      const request = await requestIn(zone, r);
      const path = requireString(flags, "story"), time = requireString(flags, "time");
      let material = chosen(materialsOf(request), requireString(flags, "material"));
      let level: Level = "survey";
      let windows: Map<string, { from_ms: number; to_ms: number }[]> | undefined;
      if (time) {
        if (material.length !== 1) throw new ArgError("--time goes with one --material");
        if (material[0].photo) throw new ArgError("--time is for videos; look at a photo with --material alone");
        [level, windows] = ["close", new Map([[material[0].file.object_id, [windowOf(time)]]])];
      } else if (path) {
        const now = request.story ? await current(zone, request.story) : null;
        material = labels(request, now?.story);
        const known = await facts(zone);
        const read = fromFile(await readJson(path), { material, limits: request.limits, lengths: known.lengths, base: now?.story ?? null, id: "look", newId: (n) => `n${n}` });
        if (read.problems.length) throw new EditError("story_refused", read.problems.map((p) => p.message).join("\n"));
        [level, windows] = ["close", unlooked(read.story, known.analysis, now?.story)];
        if (windows.size === 0) return { summary: "everything the story uses has been looked at closely", output: "nothing left to look at", detail: { looked: [] } };
      }
      const started = zone.now();
      await mark(zone, r.record_id, { state: "analysing", stage: "analysing" });
      const done = await look(zone, material.filter((m) => windows || ["footage", "style"].includes(m.role)), {
        level, windows, language: request.language, localOnly: request.limits.local_only, stopped: async () => (await job(zone, r.record_id)).values.state === "stopped",
      });
      await used(zone, r.record_id, { look_ms: zone.now() - started, tokens: done.reduce((n, d) => n + d.tokens, 0), originals: done.filter((d) => d.state !== "known").length, reused: done.filter((d) => d.state === "known").length });
      const text = done.map((d) => `${d.label} ${d.title}: ${d.state === "known" ? "known already" : d.state}${d.clips ? `, ${d.clips} stretches` : ""}${d.speech ? `, sound ${d.speech}` : ""}`).join("\n")
        + [...new Set(done.flatMap((d) => d.note ?? []))].map((n) => `\n${done.filter((d) => d.note === n).map((d) => d.label).join(", ")}: ${n}`).join("");
      const close = windows ? `\n\n${await clipText(zone, material.filter((m) => windows!.has(m.file.object_id)), time ? windowOf(time) : undefined, 1)}` : "";
      return { summary: `${done.length} looked at, ${done.filter((d) => d.state === "failed").length} failed`, output: text + close, detail: { looked: done.map((d) => ({ material: d.label, state: d.state, speech: d.speech ?? null, stretches: d.clips, tokens: d.tokens })) } };
    }
    case "clips": {
      const request = await requestIn(zone, await job(zone, need("a request")));
      const time = requireString(flags, "time");
      const story = request.story ? (await current(zone, request.story)).story : undefined;
      const material = chosen(labels(request, story), requireString(flags, "material")).filter((m) => ["footage", "style"].includes(m.role));
      const output = await clipText(zone, material, time ? windowOf(time) : undefined, Number(requireString(flags, "page") ?? 1));
      return { summary: "what is in the footage", output, detail: {} };
    }
    case "story": {
      const now = await current(zone, need("a story id"));
      const list = await rows(zone, JOBS, "story = ?", [now.story.id]);
      const request = list.length ? await requestIn(zone, list[0]) : { words: "", limits: now.story.limits, language: "zh-CN", materials: [] };
      const file = toFile(now.story, labels(request, now.story), String(now.row.values.why ?? ""));
      const out = requireString(flags, "out");
      const text = JSON.stringify(file, null, 2);
      if (out) {
        await Deno.writeTextFile(out, text + "\n");
        await Deno.writeTextFile(basePath(out), JSON.stringify(now.story));
      }
      const line = timelineOf(now.story);
      const times = now.story.shots.map((s, i) => `  ${clock(line.shots[i].start_ms)}-${clock(line.shots[i].end_ms)} ${s.id} ${s.title}`).join("\n");
      return { summary: `“${now.story.title}”, ${clock(line.duration_ms)}, revision ${file.revision}`, output: `${times}\n${out ? `written to ${out}` : text}`, detail: { story: now.story.id, revision: file.revision!, duration_ms: line.duration_ms } };
    }
    case "write": {
      const path = requireString(flags, "story");
      if (!path) throw new ArgError("write takes --story <file.json>");
      const r = await job(zone, need("a request"));
      const request = await requestIn(zone, r);
      const base = await Deno.readTextFile(basePath(path)).then((t) => JSON.parse(t) as Story, () => null);
      const dry = flags.get("dry-run") === true;
      if (!dry) await mark(zone, r.record_id, { state: "writing", stage: "writing" });
      const done = await write(zone, r, request, await readJson(path), base && base.id === request.story ? base : null, dry);
      return {
        summary: `${dry ? "it holds" : done.created ? "a new story" : "the story is changed"}: ${clock(done.duration_ms)}`,
        output: [...done.changes.map((c) => `${c.change} ${c.shot} ${c.title}${c.keys.length ? `: ${c.keys.join(", ")}` : ""}`), ...done.notes.map((n) => `note: ${n}`)].join("\n"),
        detail: { story: done.story, revision: done.revision, duration_ms: done.duration_ms, canvas: done.canvas, url: `obj://aiworkspace/${zone.workspace}/entities/${done.canvas}`, notes: done.notes },
      };
    }
    case "film": {
      const film = await makeFilm(zone, need("a film request"));
      return {
        summary: `${film.again ? "the film is there already" : "the film is made"}: “${film.title}” ${clock(film.duration_ms)}, ${film.width}x${film.height}, ${(film.size / 1048576).toFixed(1)} MiB`,
        output: film.warnings.map((w) => `note: ${JSON.stringify(w)}`).join("\n"),
        detail: { film: film.film, file: film.file.member, object: film.file.object_id, url: `obj://aiworkspace/${zone.workspace}/entities/${film.file.entity_id}`, duration_ms: film.duration_ms, size: film.size, again: film.again, took_ms: film.took_ms, warnings: film.warnings },
      };
    }
    case "report": {
      const state = requireString(flags, "state"), detail = requireString(flags, "detail");
      if ((state !== "waiting" && state !== "failed") || !detail) throw new ArgError("report takes --state waiting|failed and --detail <text>");
      await report(zone, need("a request"), state, detail);
      return { summary: `the person reads: ${detail}`, output: "", detail: { state } };
    }
    default:
      throw new ArgError(`unknown verb ${verb}`);
  }
}

/** `check`: the times of a story file, offline (A1). */
async function check(path: string, flags: Map<string, string | true>): Promise<{ summary: string; output: string; detail: JsonValue }> {
  const lengths = JSON.parse(requireString(flags, "lengths") ?? "{}") as Record<string, string>;
  const file = await readJson(path) as StoryFile;
  const names = [...new Set([...(file.shots ?? []).map((s) => s.material), ...(file.tracks ?? []).map((t) => t.material)].filter((m): m is string => !!m))];
  const music = new Set((file.tracks ?? []).map((t) => t.material));
  const material = names.map((label): Material => {
    const photo = lengths[label] === "photo" || (lengths[label] === undefined && file.shots.some((s) => s.material === label && s.duration !== undefined));
    return { label, title: label, role: music.has(label) ? "music" : "footage", file: { entity_id: "vs-raw", member: label, object_id: `cyfile:${label}` }, ...(photo ? { photo } : {}) };
  });
  const known = new Map(Object.entries(lengths).filter(([, v]) => v !== "photo").map(([k, v]) => [`cyfile:${k}`, parseClock(v) ?? 0]));
  const read = fromFile(file, { material, limits: { footage_only: false, local_only: false, music_generation: true, ...file.limits }, lengths: known, base: null, id: "check", newId: (n) => file.shots[n - 1].id ?? `n${n}` });
  const problems = [...read.problems, ...problemsOf(read.story, known)];
  const line = timelineOf(read.story);
  const output = [
    ...read.story.shots.map((s, i) => `${clock(line.shots[i].start_ms)}-${clock(line.shots[i].end_ms)}  ${s.id}  ${s.photo ? "photo " : clock(s.in_ms) + "-"}${clock(s.out_ms)} of ${s.source?.member ?? "(generated)"}  ${s.title}`),
    ...line.tracks.map((t) => `${clock(t.start_ms)}-${clock(t.end_ms)}  track ${t.track}`), ...problems.map((p) => `! ${p.shot ?? p.track ?? p.event ?? ""} ${p.message}`),
  ].join("\n");
  return { summary: `${clock(line.duration_ms)}, revision ${revisionOf(read.story)}, ${problems.length} problems`, output, detail: { duration_ms: line.duration_ms, problems: problems as unknown as JsonValue } };
}

export async function run(argv: string[]): Promise<never> {
  const parsed = parseArgvOrExit(TOOL, HELP, argv, ["dry-run"]);
  const [verb, id] = parsed.positional;
  let zone: Zone | undefined;
  try {
    if (!verb) throw new ArgError(HELP);
    if (verb === "check") {
      if (!id) throw new ArgError("check takes a story file");
      const done = await check(id, parsed.flags);
      emitAndExit(successResult(TOOL, `${TOOL} check`, done.summary, done.detail, done.output), EXIT_SUCCESS);
    }
    const workspace = requireString(parsed.flags, "workspace");
    if (!workspace) throw new ArgError("--workspace is required");
    try {
      zone = await connect(workspace);
    } catch (e) {
      bailRuntimeError(TOOL, e);
    }
    const done = await act(zone, verb, id, parsed.flags);
    emitAndExit(successResult(TOOL, `${TOOL} ${verb} => done`, done.summary, done.detail, done.output), EXIT_SUCCESS);
  } catch (e) {
    if (e instanceof ArgError) bailArgError(TOOL, e);
    const known = e instanceof EditError ? e : isConflict(e) ? new EditError("changed_meanwhile", "somebody changed the same place at this moment; run it again", undefined, true) : null;
    const code = known?.code ?? (e as { code?: string })?.code ?? "error";
    const message = (e as Error)?.message ?? String(e);
    // what stopped a request that is being worked on is on its row too, for the person who looks there
    if (zone && id && ["look", "write", "film"].includes(verb ?? "") && !["stopped", "story_refused", "look_closely", "changed_meanwhile", "taken", "done", "stale", "no_request"].includes(code)) {
      await mark(zone, id, { state: "waiting", detail: `${code}: ${message}`.slice(0, 2000), stage: verb ?? null }).catch(() => undefined);
    }
    emitAndExit(errorResult(TOOL, `${TOOL} ${verb} => ${code}`, message, { code, retry: known?.retry ?? false, details: JSON.parse(JSON.stringify(known?.details ?? null)) }), code === "error" ? EXIT_AICC_FAILED : EXIT_ARG_ERROR);
  }
}
if (import.meta.main) await run(Deno.args);
