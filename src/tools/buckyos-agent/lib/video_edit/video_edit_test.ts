// deno test -A lib/video_edit   (in src/tools/buckyos-agent)
import assert from "node:assert/strict";
import { act } from "../../commands/video_edit.ts";
import { manifestDigest, manifestOf, manifestText, revisionOf } from "@video/manifest.ts";
import { clock } from "@video/model.ts";
import { ArgError } from "../cli.ts";
import { ModelError } from "../model.ts";
import { composeRequest } from "../music/compose.ts";
import { readWav } from "../music/render.ts";
import { sampleScore } from "../music/testing.ts";
import { composeScore, musicWays, picturesPerAsk } from "./connect.ts";
import { addFootage, type Bench, bench, haveService, type Service, startService } from "./testing.ts";
import { change, FILM_LIST, insert, JOBS, MATERIALS, PROJECTS, type Request, requestText, STORIES, type Story } from "./types.ts";
import { current, fromFile, labels, type StoryFile, toFile } from "./story.ts";
import { commit, EditError, job, mark, row, rows } from "./zone.ts";

let service: Service | undefined;
const scenario = (name: string, fn: (b: Bench) => Promise<void>) => Deno.test({ name, ignore: !haveService, sanitizeResources: false, sanitizeOps: false, fn: async () => fn(await bench(service ??= await startService())) });
globalThis.addEventListener("unload", () => { service?.stop(); });

const LIMITS = { footage_only: true, local_only: false, music_generation: false };
const run = async (b: Bench, line: string, flags: Record<string, string | true> = {}, zone = b.zone) => {
  const [verb, id] = line.split(" ");
  return await act(zone, verb, id, new Map(Object.entries(flags)));
};
const refused = async (code: string, p: Promise<unknown>) => {
  const e = await p.then(() => null, (x) => x);
  assert.equal(e?.code, code, e ? `${e.code}: ${e.message}` : "nothing was refused");
  return e as Error & { details: Record<string, unknown> };
};
const file = async (story: unknown) => {
  const path = await Deno.makeTempFile({ suffix: ".json" });
  await Deno.writeTextFile(path, JSON.stringify(story));
  return path;
};

async function batch(b: Bench, words = "", limits: Partial<typeof LIMITS> = {}) {
  const [car, look, back, music, style] = await addFootage(b, [{ name: "车上.mp4", ms: 20_000 }, { name: "到达.mp4", ms: 60_000 }, { name: "返程.mp4", ms: 30_000 }, { name: "配乐.m4a", ms: 25_000 }, { name: "喜欢的.mp4", ms: 40_000 }]);
  const materials = [car, look, back, music, style].map((f, i) => ({ title: f.member, role: (["footage", "footage", "footage", "music", "style"] as const)[i], file: f }));
  await commit(b.zone, [
    insert(PROJECTS, [{ record_id: "p1", values: { title: "金字塔", topic: words, limits: { ...LIMITS, ...limits } } }]),
    insert(MATERIALS, materials.map((m, i) => ({ record_id: `m${i}`, values: { title: m.title, project: "p1", order: i, role: m.role, file: m.file } }))),
  ], "batch");
  const ask = async (id: string, request: Partial<Request> = {}, kind = "story") => {
    const r: Request = { words, limits: { ...LIMITS, ...limits }, language: "zh-CN", materials, ...request };
    await commit(b.zone, [insert(JOBS, [{ record_id: id, values: { title: "写故事", kind, state: "sent", project: "p1", story: request.story, request: requestText(r), created_at: new Date(b.zone.now()).toISOString() } }])], "request");
  };
  await ask("j1");
  return { car, look, back, music, style, ask };
}

const shot = (id: string, title: string, material: string, from: string, to: string, more = {}) => ({ id, title, material, in: from, out: to, text: `${title}的画面`, reason: `${title}的理由`, ...more });
const pyramid = (): StoryFile => ({
  title: "终于看到了", summary: "给没同行的家人看。", why: "先听孩子一路上在问什么，再跟着他的目光看过去。",
  shots: [shot("car", "还有多久？", "m1", "0:06", "0:10", { sound_note: "“到了没有”" }), shot("look", "他先看见了", "m2", "0:08", "0:13"), shot("view", "顺着手指望过去", "m2", "0:16", "0:23", { reveal: true }), shot("people", "人有多小", "m2", "0:31", "0:36"), shot("back", "一起走回去", "m3", "0:12", "0:21")],
  tracks: [{ id: "music", kind: "music", material: "m4", from: { shot: "view", offset: "0:00" }, fade_out: "3" }],
});

async function written(b: Bench, id = "j1", story = pyramid()): Promise<string> {
  const path = await file(story);
  await run(b, `look ${id}`);
  await run(b, `look ${id}`, { story: path });
  return String(((await run(b, `write ${id}`, { story: path })).detail as { story: string }).story);
}
const shotNamed = (s: Story, title: string) => s.shots.find((x) => x.title === title)!;

async function askFilm(b: Bench, id: string, story: string, lengths = new Map<string, number>()) {
  const now = await current(b.zone, story);
  const m = manifestOf(now.story, lengths);
  await commit(b.zone, [insert(JOBS, [{ record_id: id, values: { title: m.story.title, kind: "film", state: "sent", project: "p1", story, manifest: manifestText(m), digest: manifestDigest(m), created_at: new Date(b.zone.now()).toISOString() } }])], "film");
  return m;
}

const photograph = { title: "合影", material: "m1", text: "人群站在塔前", reason: "交代同行的人" };

Deno.test("a photo holds for three seconds by default and a story file round-trips local cues and motion", () => {
  const material = labels({ words: "", limits: LIMITS, language: "zh-CN", materials: [
    { title: "合影", role: "footage", file: { entity_id: "vs-raw", member: "photo.WEBP", object_id: "a" } },
    { title: "返程", role: "footage", file: { entity_id: "vs-raw", member: "back.mp4", object_id: "b" } },
  ] });
  const ctx = { material, limits: LIMITS, lengths: new Map(), id: "photos", newId: (i: number) => "s" + i, base: null };
  const read = fromFile({ title: "一家人", summary: "", shots: [
    { ...photograph, motion: "zoom_out", captions: [{ text: "我们到了", start: "300ms", end: "2167ms" }] },
    shot("last", "返程", "m2", "0:03", "0:06", { join: "slide_right 400ms", motion: "pan_left" }),
  ] }, ctx);
  assert.deepEqual(read.problems, []);
  const [photo, video] = read.story.shots;
  assert.deepEqual([photo.photo, photo.in_ms, photo.out_ms, photo.sound.mode], [true, 0, 3000, "mute"]);
  assert.equal(video.photo, undefined);
  const printed = toFile(read.story, material);
  assert.equal(printed.shots[0].duration, "0:03");
  assert.equal(printed.shots[0].in, undefined);
  assert.equal(printed.shots[0].out, undefined);
  assert.deepEqual(fromFile(printed, { ...ctx, base: read.story }).story, read.story);
  for (const wrong of [{ in: "1" }, { sound: "keep" }, { motion: "spin" }, { captions: "text" }, { captions: [null] }, { captions: [{ text: "ok", end: "2" }] }, { material: "m2", duration: "3" }]) {
    assert.ok(fromFile({ title: "错误", shots: [{ ...photograph, ...wrong }] }, ctx).problems.length, JSON.stringify(wrong));
  }
});

scenario("a single photo is analysed once without speech or video windows, reused alone and mixed with a video through film", async (b) => {
  const { ask, car } = await batch(b);
  const [photo] = await addFootage(b, [{ name: "合影.JPG", ms: 0 }]);
  const materials = [photo, car].map((file) => ({ title: file.member, role: "footage" as const, file }));
  await ask("photos", { materials, limits: { ...LIMITS, local_only: true } });
  assert.match((await run(b, "take photos")).output, /m1 合影.JPG \[footage, photo\]/);
  const first: StoryFile = { title: "一家人", summary: "", shots: [{ ...photograph, duration: "4.2", motion: "zoom_in", captions: [{ text: "到齐了", start: "0.2", end: "2" }] }] };
  const path = await file(first);
  await refused("story_refused", run(b, "write photos", { story: path }));
  const askModel = b.zone.ask;
  b.zone.ask = (q) => {
    assert.equal(q.localOnly, true);
    assert.equal(q.content.filter((x) => "image" in x).length, 1);
    assert.match(JSON.stringify(q.content), /one still photograph/);
    assert.ok(!JSON.stringify(q.content).includes(photo.object_id));
    return askModel(q);
  };
  await run(b, "look photos", { story: path });
  await run(b, "look photos", { material: "m1" });
  assert.match((await run(b, "clips photos", { material: "m1" })).output, /photo.*duration.*\n\s+一段画面/);
  const story = String(((await run(b, "write photos", { story: path })).detail as { story: string }).story);
  const original = (await current(b.zone, story)).story;
  assert.equal(original.output.shape, "landscape");
  assert.equal(original.shots[0].still?.at_ms, 0);
  assert.deepEqual(b.script.runs.map(({ workflow, input }) => [workflow, input.mode]), [["media.shots", "photo"]]);
  assert.equal(b.script.asked.length, 1);
  b.zone.ask = askModel;
  await ask("mix", { materials, story }, "revise");
  await run(b, `story ${story}`, { out: path });
  const next = JSON.parse(await Deno.readTextFile(path)) as StoryFile;
  next.shots[0].duration = "6";
  next.shots.push(shot("car", "车上", "m2", "0:02", "0:04", { join: "wipe_left 500ms", motion: "pan_down" }));
  await Deno.writeTextFile(path, JSON.stringify(next));
  await run(b, "look mix", { story: path });
  await run(b, "write mix", { story: path });
  assert.equal(b.script.runs.filter((r) => r.input.obj_id === photo.object_id).length, 1);
  const manifest = await askFilm(b, "render", story, new Map([[photo.object_id, 0]]));
  assert.equal(manifest.timeline.duration_ms, 7500);
  await run(b, "film render");
  const output = b.script.runs.at(-1)!;
  assert.equal(output.workflow, "media.montage");
  const [still, carShot] = output.input.shots as Story["shots"];
  assert.deepEqual([still.photo, still.out_ms, still.sound.mode, still.motion, carShot.motion, carShot.join.type], [true, 6000, "mute", "zoom_in", "pan_down", "wipe_left"]);
  assert.deepEqual(still.captions, [{ text: "到齐了", start_ms: 200, end_ms: 2000 }]);
  assert.equal(b.script.lent.size, 0);
  assert.equal(b.script.made.length, 0);
});

scenario("two stories are written from footage looked through once", async (b) => {
  await batch(b, "孩子第一次看到金字塔");
  const taken = await run(b, "take j1");
  assert.match(taken.output, /孩子第一次看到金字塔/);
  assert.match(taken.output, /m2 到达\.mp4 \[footage\] not looked at/);
  b.script.lines = [{ start_ms: 8100, end_ms: 8600, text: "快看", precision: "phrase" }];
  const story = await written(b);
  const kinds = () => b.script.runs.map((r) => r.workflow).reduce((n: Record<string, number>, w) => ({ ...n, [w]: (n[w] ?? 0) + 1 }), {});
  // the style reference is looked at too, the music is not; each original once from afar, the used stretches closely
  assert.equal(b.script.runs.filter((r) => r.input.mode === "survey").length, 4);
  assert.deepEqual(b.script.runs.filter((r) => r.workflow === "media.shots" && r.input.mode === "windows" && r.input.interval_ms === 400).map((r) => r.input.windows), [[{ from_ms: 5000, to_ms: 11_000 }], [{ from_ms: 7000, to_ms: 14_000 }, { from_ms: 15_000, to_ms: 24_000 }, { from_ms: 30_000, to_ms: 37_000 }], [{ from_ms: 11_000, to_ms: 22_000 }]]);
  assert.equal(b.script.lent.size, 0, "every loan was given back");
  const now = await current(b.zone, story);
  assert.deepEqual(now.story.shots.map((s) => [s.title, s.in_ms, s.out_ms]), [["还有多久？", 6000, 10_000], ["他先看见了", 8000, 13_000], ["顺着手指望过去", 16_000, 23_000], ["人有多小", 31_000, 36_000], ["一起走回去", 12_000, 21_000]]);
  for (const s of now.story.shots) assert(s.still && s.still.at_ms >= s.in_ms && s.still.at_ms < s.out_ms, `${s.title}: its still is of its own stretch`);
  assert.equal(now.story.tracks[0].from && "shot" in now.story.tracks[0].from && now.story.tracks[0].from.shot, shotNamed(now.story, "顺着手指望过去").id, "the music hangs on the shot's lasting id");
  assert.equal((await job(b.zone, "j1")).values.state, "done");
  // nothing was cut, made or shared to get here
  assert.deepEqual([kinds()["media.montage"], b.script.made.length, (await rows(b.zone, FILM_LIST)).length], [undefined, 0, 0]);
  const canvas = await b.call<{ content: { payload: { layout: { mode: string } } } }>("doc.read", { workspace_id: b.zone.workspace, entity_id: `vs-${story}` });
  assert.equal(canvas.content.payload.layout.mode, "flow");

  // the same request again gives the same story
  const again = await run(b, "write j1", { story: await file(pyramid()) });
  assert.equal((again.detail as { story: string }).story, story);

  // another way to tell it, from what is known
  const before = kinds();
  const asked = b.script.asked.length;
  await commit(b.zone, [insert(JOBS, [{ record_id: "j2", values: { title: "再写一个", kind: "story", state: "sent", project: "p1", request: requestText({ words: "从脚步开始", limits: LIMITS, language: "zh-CN" }) } }])], "second");
  assert.ok((await run(b, "take j2")).output.includes(`${story} “终于看到了” 0:30: 还有多久？ (m1 0:06-0:10) → `), "what was told already");
  const known = await run(b, "look j2");
  assert.match(known.output, /known already/);
  assert.match((await run(b, "clips j2")).output, /^m2 .*looked at closely: 0:0/m);
  const other: StoryFile = { ...pyramid(), title: "站在金字塔脚下", shots: [pyramid().shots[3], pyramid().shots[2]], tracks: [] };
  const second = await run(b, "write j2", { story: await file(other) });
  assert.deepEqual([kinds(), b.script.asked.length], [before, asked], "no original was looked at again");
  assert.notEqual((second.detail as { story: string }).story, story);
  assert.equal((await rows(b.zone, STORIES)).length, 2);
});

scenario("what does not hold is refused with every reason, and nothing is stored", async (b) => {
  await batch(b);
  await run(b, "look j1");
  const wrong = pyramid();
  wrong.shots[0].material = "m5";
  wrong.shots[1].out = "0:08";
  wrong.shots[2].join = "wipe 1";
  wrong.shots[3].reason = "";
  const e = await refused("story_refused", run(b, "write j1", { story: await file(wrong) }));
  assert.match(e.message, /m5 was given for its style only/);
  assert.match(e.message, /"wipe" is none of/);
  assert.match(e.message, /reason \(why it is here\)/);
  const late = pyramid();
  late.shots[4].out = "0:31";
  assert.match((await refused("story_refused", run(b, "write j1", { story: await file(late) }))).message, /30000 ms long, the shot ends at 31000/);
  const made = pyramid();
  made.shots.splice(1, 0, { title: "下车", text: "孩子跳下车", reason: "接上", generate: { prompt: "a boy jumps out of a car", length: "5", purpose: "missing", instead: "直接切到抬头" } });
  assert.match((await refused("story_refused", run(b, "write j1", { story: await file(made) }))).message, /only pictures the person took/);
  // a stretch seen from afar only is no ground for a promise
  const far = await refused("look_closely", run(b, "write j1", { story: await file(pyramid()) }));
  assert.match(far.message, /m2 0:08-0:13/);
  assert.equal((await rows(b.zone, STORIES)).length, 0);
});

scenario("without speech recognition there is still a story, and later only the speech is had", async (b) => {
  await batch(b);
  b.script.fail.set("media.speech", { code: "no_candidate_model", message: "no model for audio.asr" });
  const calls = () => b.script.runs.filter((r) => r.workflow === "media.shots").length;
  const always = b.script.onRun;
  b.script.onRun = async (w) => { if (w === "media.speech") b.script.fail.set(w, { code: "no_candidate_model", message: "no model for audio.asr" }); await always?.(w); };
  const { output } = await run(b, "look j1");
  assert.match(output, /m1 车上\.mp4: partial.*sound unavailable\n/);
  assert.equal(output.match(/no speech recognition: go on with the pictures/g)?.length, 1, "said once for all of them");
  const path = await file(pyramid());
  await run(b, "look j1", { story: path });
  const notes = (await run(b, "write j1", { story: path })).output;
  assert.match(notes, /could not be examined: ““到了没有”” is not confirmed/);
  const pictures = calls();
  b.script.onRun = always;
  b.script.lines = [{ start_ms: 6200, end_ms: 7000, text: "到了没有", precision: "phrase" }];
  await commit(b.zone, [insert(JOBS, [{ record_id: "j2", values: { title: "再写", kind: "story", state: "sent", project: "p1", request: requestText({ words: "", limits: LIMITS, language: "zh-CN" }) } }])], "second");
  await run(b, "look j2");
  assert.equal(calls(), pictures);
  assert.match((await run(b, "clips j2", { material: "m1" })).output, /0:06\.2-0:07 speech: “到了没有”/);
});

scenario("a model that takes few pictures is asked in smaller parts, and nothing between them is left out", async (b) => {
  await batch(b);
  b.script.pictures = 7;
  await run(b, "look j1");
  const asked = b.script.asked.map((c) => c.filter((x) => "image" in x).map((x) => (x as { image: string }).image));
  assert.ok(asked.length > 3 && asked.every((l) => l.length <= 7), JSON.stringify(asked.map((l) => l.length)));
  // each part begins with the still the one before ended with
  assert.equal(asked[1][0], asked[0].at(-1));
});

Deno.test("how many pictures go into one question is what the routed model takes, else what AICC takes of any", async () => {
  const chat = (answer: () => unknown) => ({ routeResolve: () => Promise.resolve().then(answer), helperLlmChat: () => Promise.reject(new Error("not asked")) }) as never;
  assert.equal(await picturesPerAsk(chat(() => ({ input_limits: { max_images: 100 } })), false), 100);
  assert.equal(await picturesPerAsk(chat(() => ({ input_limits: {} })), true), 16);
  assert.equal(await picturesPerAsk(chat(() => { throw new Error("no route"); }), false), 16);
});

scenario("without a vision model the request waits and says why, and goes on when there is one", async (b) => {
  await batch(b);
  b.script.noModel = "no_candidate_model";
  await refused("model", run(b, "look j1"));
  assert.equal((await rows(b.zone, "vs-analysis")).length, 0);
  b.script.noModel = null;
  assert.match((await run(b, "look j1")).output, /m1 车上\.mp4: looked/);
});

scenario("“the end two seconds shorter, the look two seconds longer” changes two cuts and nothing else", async (b) => {
  const { ask } = await batch(b);
  const story = await written(b);
  const start = await current(b.zone, story);
  await ask("j2", { story, words: "最后走路那段短两秒，孩子回头那儿多留两秒", from: [{ story, revision: revisionOf(start.story) }] }, "revise");
  assert.match((await run(b, "take j2")).output, /asked with the story on the screen as it is now \(0:30\)/);
  const path = `${await Deno.makeTempDir()}/s.json`;
  await run(b, `story ${story}`, { out: path });
  const f = JSON.parse(await Deno.readTextFile(path)) as StoryFile;
  f.shots[1].out = "0:15";
  f.shots[4].in = "0:14";
  await Deno.writeTextFile(path, JSON.stringify(f));
  // the two seconds more are looked at first
  assert.match((await refused("look_closely", run(b, "write j2", { story: path }))).message, /m2 0:14-0:15/);
  await run(b, "look j2", { story: path });
  // meanwhile the person gives another shot a better name
  const { row: head, shots, table } = await current(b.zone, story);
  const car = shots.find((r) => r.values.title === "还有多久？")!;
  await commit(b.zone, change(table, car, { title: "到了没有" }), "by hand");
  assert.match((await run(b, "take j2")).output, /the story was changed since/);
  const done = await run(b, "write j2", { story: path });
  assert.deepEqual(done.output.split("\n").filter((l) => l.startsWith("changed")).map((l) => l.split(": ")[1]), ["out_ms", "in_ms"]);
  const after = await current(b.zone, story);
  assert.deepEqual(after.story.shots.map((s) => [s.id, s.title, s.out_ms - s.in_ms]), start.story.shots.map((s, i) => [s.id, i === 0 ? "到了没有" : s.title, [4000, 7000, 7000, 5000, 7000][i]]));
  assert.equal(after.story.tracks[0].from && "shot" in after.story.tracks[0].from && after.story.tracks[0].from.shot, start.story.shots[2].id);
  assert.equal(head.record_id, story);
  const changes = (await job(b.zone, "j2")).values.changes as { list: { shot: string }[] };
  assert.equal(changes.list.length, 2, "the person can see what was changed");

  // another title is the canvas's too; one a person gave the canvas stays
  const called = async () => (await b.call<{ content: { payload: { title: string }; key_revs: Record<string, number> } }>("doc.read", { workspace_id: b.zone.workspace, entity_id: `vs-${story}` })).content;
  const retitle = async (request: string, title: string) => {
    await ask(request, { story, words: `叫“${title}”` }, "revise");
    await run(b, `story ${story}`, { out: path });
    await Deno.writeTextFile(path, JSON.stringify({ ...JSON.parse(await Deno.readTextFile(path)), title }));
    await run(b, `write ${request}`, { story: path });
  };
  await retitle("t1", "他先看见了金字塔");
  assert.equal((await called()).payload.title, "他先看见了金字塔");
  await commit(b.zone, [{ op: "entity.set_keys", entity_id: `vs-${story}`, keys: [{ key: "title", value: "给外婆看的", expect: { rev: (await called()).key_revs.title } }] }], "by hand");
  await retitle("t2", "快看");
  assert.equal((await called()).payload.title, "给外婆看的");

  // both change the same cut: nothing is written, both are shown
  await ask("j3", { story, words: "回头再长一点" }, "revise");
  await run(b, `story ${story}`, { out: path });
  const g = JSON.parse(await Deno.readTextFile(path)) as StoryFile;
  g.shots[1].in = "0:07.5";
  await Deno.writeTextFile(path, JSON.stringify(g));
  await run(b, "look j3", { story: path });
  const now = await current(b.zone, story);
  await commit(b.zone, change(now.table, now.shots.find((r) => r.record_id === start.story.shots[1].id)!, { in_ms: 9000 }), "by hand");
  const e = await refused("changed_meanwhile", run(b, "write j3", { story: path }));
  assert.deepEqual((e.details.conflicts as { key: string; mine: number; theirs: number }[]).map((c) => [c.key, c.mine, c.theirs]), [["in_ms", 7500, 9000]]);
  assert.equal((await current(b.zone, story)).story.shots[1].in_ms, 9000);
});

scenario("a request belongs to one work session, and comes back to it", async (b) => {
  await batch(b);
  await run(b, "take j1");
  const other = b.as("2");
  const e = await refused("taken", run(b, "take j1", {}, other));
  assert.match(e.message, /work-1/);
  // the same session after a restart; another only when nothing was heard for long
  assert.match((await run(b, "take j1")).summary, /taken up again/);
  const old = await job(b.zone, "j1");
  await commit(b.zone, change(JOBS, old, { updated_at: "2026-12-21T10:00:00Z" }), "long ago");
  await run(b, "take j1", {}, other);
  assert.deepEqual([(await job(b.zone, "j1")).values.session, (await job(b.zone, "j1")).values.attempt], ["work-2", 2]);
  await mark(b.zone, "j1", { state: "stopped" });
  await refused("stopped", run(b, "take j1"));
  await refused("stopped", run(b, "look j1"));
  assert.equal((await job(b.zone, "j1")).values.state, "stopped");
  await refused("no_request", run(b, "take nothing"));
});

scenario("a film is what was asked for, once, whatever becomes of the story", async (b) => {
  await batch(b);
  const story = await written(b);
  const a = await askFilm(b, "fa", story);
  // two shots of one length change places, and that is another film
  const now = await current(b.zone, story);
  const [car, look] = [now.shots.find((r) => r.values.title === "还有多久？")!, now.shots.find((r) => r.values.title === "他先看见了")!];
  await commit(b.zone, [...change(now.table, car, { order: look.values.order }), ...change(now.table, look, { order: car.values.order })], "swap");
  const second = await askFilm(b, "fb", story);
  assert.notEqual(a.story.revision, second.story.revision);
  assert.equal(revisionOf((await current(b.zone, story)).story), second.story.revision);
  // B is done first
  await run(b, "take fb");
  await run(b, "film fb");
  await run(b, "take fa");
  await run(b, "film fa");
  const orders = b.script.runs.filter((r) => r.workflow === "media.montage").map((r) => (r.input.shots as { id: string }[]).map((s) => s.id));
  assert.deepEqual(orders, [second.shots.map((s) => s.id), a.shots.map((s) => s.id)]);
  const films = await rows(b.zone, FILM_LIST);
  assert.deepEqual(films.map((f) => [f.values.job, f.values.revision]).sort(), [["fa", a.story.revision], ["fb", second.story.revision]]);
  const dir = await b.call<{ content: { payload: { members: Record<string, unknown> } } }>("doc.read", { workspace_id: b.zone.workspace, entity_id: "vs-films" });
  assert.deepEqual(Object.keys(dir.content.payload.members).sort(), ["终于看到了 2.mp4", "终于看到了.mp4"]);
  // asked again it is there already
  const again = await run(b, "film fa");
  assert.match(again.summary, /there already/);
  assert.equal(b.script.runs.filter((r) => r.workflow === "media.montage").length, 2);
  assert.equal((await rows(b.zone, FILM_LIST)).length, 2);
});

scenario("a film whose answer was lost, stopped or tampered with", async (b) => {
  await batch(b);
  const story = await written(b);
  await askFilm(b, "f1", story);
  b.script.fail.set("media.montage", { code: "interrupted", message: "the service restarted" });
  const e = await refused("interrupted", run(b, "film f1"));
  assert.equal((e as unknown as { retry: boolean }).retry, true);
  assert.equal((await rows(b.zone, FILM_LIST)).length, 0);
  // filed, but the request was not told
  await run(b, "film f1");
  await commit(b.zone, change(JOBS, await job(b.zone, "f1"), { state: "filing" }), "as if the answer was lost");
  assert.match((await run(b, "film f1")).summary, /there already/);
  assert.equal((await job(b.zone, "f1")).values.state, "done");

  // stopped while it is being cut: the late film is let go
  await askFilm(b, "f2", story);
  b.script.onRun = async (w) => { if (w === "media.montage") await commit(b.zone, change(JOBS, await job(b.zone, "f2"), { state: "stopped" }), "stop"); };
  await refused("stopped", run(b, "film f2"));
  b.script.onRun = undefined;
  assert.deepEqual([(await rows(b.zone, FILM_LIST)).length, (await job(b.zone, "f2")).values.state], [1, "stopped"]);

  // an edit list somebody changed is not the one that was asked for
  const m = await askFilm(b, "f3", story);
  m.shots[0].out_ms += 1000;
  await commit(b.zone, change(JOBS, await job(b.zone, "f3"), { manifest: manifestText(m) }), "tamper");
  await refused("edit_list_changed", run(b, "film f3"));

  // an original taken out, or replaced by another of the same name, is not cut from
  await askFilm(b, "f4", story);
  const [other] = await addFootage(b, [{ name: "别的.mp4", ms: 20_000 }]);
  const raw = await b.call<{ content: { key_revs: Record<string, number> } }>("doc.read", { workspace_id: b.zone.workspace, entity_id: "vs-raw" });
  await commit(b.zone, [{ op: "dir.set_member", entity_id: "vs-raw", name: "车上.mp4", member: { kind: "file", object_id: other.object_id }, expect: { rev: raw.content.key_revs["m:车上.mp4"] } }], "replace");
  assert.match((await refused("file_not_usable", run(b, "film f4"))).message, /no longer there, or is another file now/);
});

const score = (more = {}): NonNullable<StoryFile["tracks"]> => [{ id: "music", kind: "music", from: { shot: "view" }, fade_out: "3", generate: { prompt: "warm, slow, hopeful; piano and strings" }, ...more }];
const reads = async (b: Bench, member: RegExp) => Object.keys((await b.call<{ content: { payload: { members?: Record<string, unknown> } } }>("doc.read", { workspace_id: b.zone.workspace, entity_id: "vs-made" })).content.payload.members ?? {}).filter((n) => member.test(n));
const montages = (b: Bench) => b.script.runs.filter((r) => r.workflow === "media.montage").map((r) => r.input.tracks as { id: string; source: string; start_ms: number; end_ms: number; quiet?: unknown[] }[]);
const revise = async (b: Bench, id: string, story: string, change: (f: StoryFile) => void) => {
  const path = `${await Deno.makeTempDir()}/s.json`;
  await run(b, `story ${story}`, { out: path });
  const f = JSON.parse(await Deno.readTextFile(path)) as StoryFile;
  change(f);
  await Deno.writeTextFile(path, JSON.stringify(f));
  await run(b, `look ${id}`, { story: path });
  return await run(b, `write ${id}`, { story: path });
};
const usedBy = async (b: Bench, id: string) => (await job(b.zone, id)).values.used as Record<string, number>;

scenario("without a music model a score is written once, played here, and cut to a new length instead of written again", async (b) => {
  const { ask } = await batch(b, "", { music_generation: true });
  b.script.lines = [{ start_ms: 8100, end_ms: 9600, text: "快看，金字塔！", precision: "phrase" }];
  assert.match((await run(b, "take j1")).output, /a score written by openai\/gpt-6\.3-astra@test and played in the Zone.*\n {2}no music model: audio\.music: no_candidate_model/);
  const f = pyramid();
  f.tracks = score({ quiet: [{ shot: "people", offset: "1", length: "2" }, { shot: "back", offset: "6", gain_db: -60 }], generate: { prompt: "warm, slow, hopeful; piano and strings", turns: [{ shot: "view", change: "enter" }, { shot: "back", change: "soften" }] } });
  const story = await written(b, "j1", f);
  assert.deepEqual([b.script.composed.length, b.script.made.length, b.script.kept.length], [0, 0, 0], "writing asks the routes and no model");
  await askFilm(b, "f1", story);
  // the session that makes the film reads what the owner allowed from the edit list
  assert.match((await run(b, "take f1")).output, /music may be generated.*\n- `film` makes what its edit list still lacks/);
  await run(b, "film f1");
  const [{ brief, key, localOnly }] = b.script.composed;
  assert.deepEqual([b.script.composed.length, b.script.made.length, localOnly], [1, 0, false]);
  assert.deepEqual(brief, { prompt: "warm, slow, hopeful; piano and strings", duration_ms: 21_000, turns: [{ at_ms: 0, change: "enter" }, { at_ms: 12_000, change: "soften" }], quiet: [{ from_ms: 8000, to_ms: 10_000 }, { from_ms: 18_000, to_ms: 21_000 }] });
  // the request as it leaves: nothing of the footage, the family or the Workspace
  const { system, user } = composeRequest(brief);
  assert.doesNotMatch(system + user, new RegExp([b.zone.workspace, story, "金字塔", "快看", "车上", "vs-", "cyfile", "did:"].join("|")));
  assert.match(key, new RegExp(`^video-edit:${b.zone.workspace}:f1:music:`));
  // the notes and the sound are two files, the sound exactly as long as it is needed
  const made = (await current(b.zone, story)).story.tracks[0];
  assert.deepEqual([(await reads(b, /^score-\w+\.json$/)).length, (await reads(b, /^music-\w+\.wav$/)).length], [1, 1]);
  assert.deepEqual([made.made?.duration_ms, made.made?.model, made.score?.task_id, made.score?.cost], [21_000, "openai/gpt-6.3-astra@test", "c-1", { amount: .1, currency: "USD" }]);
  assert.equal(readWav(b.script.kept.find((k) => k.name === "music.wav")!.bytes).frames, 21 * 48_000);
  assert.deepEqual(montages(b)[0].map((t) => [t.start_ms, t.end_ms, t.quiet]), [[9000, 30_000, [{ start_ms: 17_000, end_ms: 19_000, gain_db: -15 }, { start_ms: 27_000, end_ms: 30_000, gain_db: -60 }]]]);
  const origin = (id: string) => rows(b.zone, FILM_LIST).then((l) => l.find((r) => r.values.job === id)!.values.origin as Record<string, unknown>);
  assert.deepEqual(await origin("f1"), { footage: 5, generated: [], music: ["music"], tracks: [{ id: "music", kind: "music", from: "score", model: "openai/gpt-6.3-astra@test", task_id: "c-1", renderer: 1 }] });
  const spent = await usedBy(b, "f1");
  assert.deepEqual([spent.tokens, ["compose_ms", "check_ms", "render_ms", "cut_ms"].every((k) => spent[k] > 0)], [5000, true]);

  // nine to eleven seconds: the same music, entered later
  await ask("j2", { story, words: "回头多留两秒" }, "revise");
  await revise(b, "j2", story, (g) => { g.shots[1].out = "0:15"; g.shots[4].in = "0:14"; });
  const m = await askFilm(b, "f2", story);
  assert.deepEqual([m.timeline.tracks[0].start_ms, m.timeline.duration_ms], [11_000, 30_000]);
  await run(b, "film f2");
  assert.deepEqual(montages(b).map((t) => [t[0].start_ms, t[0].end_ms]), [[9000, 30_000], [11_000, 30_000]]);
  assert.deepEqual([b.script.composed.length, b.script.kept.length], [1, 2], "neither written nor played again");
  assert.deepEqual((await origin("f2")).tracks, (await origin("f1")).tracks);

  // on other instruments: played again from the same notes
  await ask("j3", { story, words: "弦乐换成钢琴" }, "revise");
  await revise(b, "j3", story, (g) => { g.tracks![0].generate!.voices = { piano: "strings" }; });
  await askFilm(b, "f3", story);
  await run(b, "film f3");
  assert.deepEqual([b.script.composed.length, b.script.kept.filter((k) => k.name === "music.wav").length], [1, 2]);
  assert.notEqual(b.script.kept[2].obj_id, b.script.kept[1].obj_id);

  // another tune is another order
  await ask("j4", { story, words: "换一首" }, "revise");
  await revise(b, "j4", story, (g) => { g.tracks![0].generate = { prompt: "light, playful, walking pace" }; });
  await askFilm(b, "f4", story);
  await run(b, "film f4");
  assert.deepEqual(b.script.composed.map((c) => [c.brief.prompt, c.brief.duration_ms]).at(-1), ["light, playful, walking pace", 19_000]);
  assert.equal(b.script.composed.length, 2);
});

scenario("music that is on its way is waited for; what was paid for is never ordered again", async (b) => {
  await batch(b, "", { music_generation: true });
  const f = pyramid();
  f.tracks = score();
  const story = await written(b, "j1", f);
  await askFilm(b, "f1", story);
  // the model is at work and the wait ends: no film without music in between
  const waiting = () => new EditError("still_generating", "still running", undefined, true);
  b.script.composeResult = async (r) => { await r.onTask("c-9"); throw waiting(); };
  await refused("still_generating", run(b, "film f1"));
  assert.deepEqual([(await rows(b.zone, FILM_LIST)).length, montages(b).length], [0, 0]);
  const step = async (id = "f1") => ((await job(b.zone, id)).values.tasks as Record<string, Record<string, unknown>>).music;
  assert.deepEqual([(await step()).way, (await step()).task], ["score", "c-9"]);
  // meanwhile the model left the Zone and a music model came: the order stays what it was
  b.script.ways = { score: { why: "no_candidate_model" }, audio: { model: "suno@test" } };
  b.script.composeResult = undefined;
  // the score is there, the Zone fails while it is played
  const { keep } = b.zone;
  b.zone.keep = (name, ...rest) => (name.endsWith(".wav") ? Promise.reject(new Error("disk full")) : keep(name, ...rest));
  await assert.rejects(run(b, "film f1"), /disk full/);
  b.zone.keep = keep;
  assert.deepEqual([b.script.composed.length, new Set(b.script.composed.map((c) => c.key)).size, (await reads(b, /^score-/)).length], [2, 1, 1], "one order, asked for twice");
  // the sound is there, the cut fails
  b.script.fail.set("media.montage", { code: "interrupted", message: "the service restarted" });
  await refused("interrupted", run(b, "film f1"));
  await run(b, "film f1");
  assert.deepEqual([b.script.composed.length, b.script.made.length, (await reads(b, /^music-/)).length, montages(b).at(-1)!.length], [2, 0, 1, 1]);
  assert.equal(b.script.kept.filter((k) => k.name === "music.wav").length, 1);

  // the notes were filed and the row never heard of it: they are found by their name
  await askFilm(b, "f2", (await written2(b)));
  b.script.composeResult = undefined;
  b.zone.keep = (name, ...rest) => (name.endsWith(".wav") ? Promise.reject(new Error("killed")) : keep(name, ...rest));
  await assert.rejects(run(b, "film f2"), /killed/);
  b.zone.keep = keep;
  const orders = b.script.composed.length;
  await commit(b.zone, change(JOBS, await job(b.zone, "f2"), { tasks: null }), "as if it was killed");
  await run(b, "film f2");
  assert.equal(b.script.composed.length, orders);
});
/** A second story with a tune of its own. */
async function written2(b: Bench): Promise<string> {
  b.script.ways = { score: { model: "openai/gpt-6.3-astra@test" }, audio: { why: "no_candidate_model" } };
  await commit(b.zone, [insert(JOBS, [{ record_id: "j9", values: { title: "再写一个", kind: "story", state: "sent", project: "p1", request: requestText({ words: "", limits: { ...LIMITS, music_generation: true }, language: "zh-CN" }) } }])], "second");
  return await written(b, "j9", { ...pyramid(), title: "另一个", tracks: score({ generate: { prompt: "quiet morning, solo guitar" } }) });
}

scenario("an unusable score falls back to a local loop, even after an interrupted cut or an exhausted account", async (b) => {
  const { ask } = await batch(b, "", { music_generation: true });
  const f = pyramid();
  f.tracks = score({ start: "3", fade_in: "0.5", quiet: [{ shot: "people", offset: "1", length: "2", gain_db: -18 }] });
  const story = await written(b, "j1", f);
  const wrong = sampleScore(21_000);
  wrong.parts[1].notes[3][2] = 200;
  const answer = (text: string) => ({ text, model: "m", task_id: "c-1", tokens: 1 });
  b.script.composeResult = () => Promise.resolve(answer(JSON.stringify(wrong)));
  await askFilm(b, "f1", story);
  // the cut is interrupted after that; taken up again, nothing is paid for a second time
  b.script.fail.set("media.montage", { code: "interrupted", message: "the service restarted" });
  await refused("interrupted", run(b, "film f1"));
  const film = await run(b, "film f1");
  assert.match(film.output, /music_fallback.*part 2 \(guitar\), note 4: key 200 is outside 40 to 84.*bad_score/);
  assert.deepEqual([b.script.composed.length, b.script.made.length, b.script.kept.length], [1, 0, 1]);
  const [saved] = await reads(b, /./);
  assert.match(saved, /^library-heart-shaped-\w+-2\.mp3$/);
  assert.deepEqual(montages(b).at(-1), [{
    id: "music", source: "g4", kind: "music", in_ms: 3000, start_ms: 9000, end_ms: 30000, gain_db: -12, fade_in_ms: 500, fade_out_ms: 3000,
    quiet: [{ start_ms: 17000, end_ms: 19000, gain_db: -18 }],
  }]);
  assert.deepEqual((await rows(b.zone, FILM_LIST))[0].values.origin, { footage: 5, generated: [], music: [], tracks: [{
    id: "music", kind: "music", from: "library", title: "Heart-Shaped", scene: "warm", artist: "Abstraction", license: "CC0-1.0", source: "https://tallbeard.itch.io/music-loop-bundle",
  }] });
  assert.equal((await current(b.zone, story)).story.tracks[0].made, undefined);

  // no Credit: said as such, and no other model is asked instead
  b.script.ways = { score: { model: "m" }, audio: { model: "suno@test" } };
  b.script.composeResult = () => Promise.reject(new EditError("generation_failed", "llm.compose: credit_insufficient: your AI Credit balance is used up", { code: "credit_insufficient" }));
  await askFilm(b, "f2", story);
  assert.match((await run(b, "film f2")).output, /credit_insufficient.*"account"/);
  assert.deepEqual([b.script.composed.length, b.script.made.length], [2, 0]);

  await ask("j2", { story, words: "一定要有配乐" }, "revise");
  await revise(b, "j2", story, (g) => { g.tracks![0].required = true; });
  await askFilm(b, "f3", story);
  b.script.fail.set("media.montage", { code: "interrupted", message: "restart" });
  await refused("interrupted", run(b, "film f3"));
  assert.match((await run(b, "film f3")).output, /music_fallback.*credit_insufficient/);
  assert.deepEqual([b.script.composed.length, b.script.kept.length, (await rows(b.zone, FILM_LIST)).length], [3, 1, 3]);
});

scenario("no model uses local music only for an allowed instrumental track", async (b) => {
  const { ask } = await batch(b, "", { music_generation: true, local_only: true });
  b.script.ways = { score: { why: "no_candidate_model" }, audio: { why: "no_candidate_model" } };
  const tracks = [
    ...score({ generate: { prompt: "strings" } }),
    ...score({ id: "voice", kind: "voice" }),
    ...score({ id: "singing", generate: { prompt: "song", instrumental: false } }),
  ];
  const story = await written(b, "j1", { ...pyramid(), title: "公路旅行", tracks });
  await askFilm(b, "f1", story);
  const film = await run(b, "film f1");
  assert.match(film.output, /music_fallback.*no_way_to_music.*Freefall/);
  assert.equal(film.output.match(/no_music/g)?.length, 2);
  assert.deepEqual(montages(b).at(-1)?.map((t) => t.id), ["music"]);
  assert.deepEqual([b.script.composed.length, b.script.made.length, b.script.kept.length], [0, 0, 1]);
  await ask("j2", { story, words: "一定要有演唱" }, "revise");
  await revise(b, "j2", story, (g) => { g.tracks![2].required = true; });
  await askFilm(b, "f2", story);
  await refused("music_needed", run(b, "film f2"));
  assert.equal(montages(b).length, 1);
  b.script.ways.audio = { model: "test" };
  await run(b, "film f2");
  assert.equal(b.script.made[0].instrumental, false);
  assert.deepEqual(montages(b).at(-1)?.map((t) => t.id), ["music", "singing"]);
});

scenario("a pending order or a stopped film never triggers library music", async (b) => {
  await batch(b, "", { music_generation: true });
  const story = await written(b, "j1", { ...pyramid(), tracks: score() });
  await askFilm(b, "f1", story);
  b.script.composeResult = async (request) => {
    await request.onTask("pending");
    throw new EditError("still_generating", "waiting", {}, true);
  };
  await refused("still_generating", run(b, "film f1"));
  b.script.composeResult = () => Promise.reject(new ModelError("budget", "token limit", "model_budget"));
  await refused("still_generating", run(b, "film f1"));
  b.script.composeResult = async () => {
    await mark(b.zone, "f1", { state: "stopped" });
    throw new EditError("generation_failed", "stopped");
  };
  await refused("stopped", run(b, "film f1"));
  assert.deepEqual([b.script.kept.length, montages(b).length], [0, 0]);
});

scenario("an exhausted model budget uses a verified local file and a new film can still use the model", async (b) => {
  await batch(b, "", { music_generation: true });
  const story = await written(b, "j1", { ...pyramid(), tracks: score() });
  b.script.composeResult = () => Promise.reject(new ModelError("budget", "token limit", "model_budget"));
  await askFilm(b, "f1", story);
  assert.match((await run(b, "film f1")).output, /music_fallback.*token limit.*"account"/);
  const original = b.script.kept[0];
  const read = b.zone.read;
  b.zone.read = (file) => file.object_id === original.obj_id ? Promise.resolve(new Uint8Array(original.bytes.length)) : read(file);
  await askFilm(b, "f2", story);
  await run(b, "film f2");
  assert.equal(b.script.kept.length, 2);
  assert.notEqual(b.script.kept[1].name, original.name);
  assert.deepEqual(b.script.kept[1].bytes, original.bytes);
  b.zone.read = read;
  b.script.ways = { score: { why: "no_candidate_model" }, audio: { model: "test" } };
  await askFilm(b, "f3", story);
  assert.doesNotMatch((await run(b, "film f3")).output, /music_fallback/);
  assert.equal(b.script.made.length, 1);
  assert.equal((await current(b.zone, story)).story.tracks[0].made?.model, "music@test");
});

scenario("music comes by the way the person allows and the Zone has", async (b) => {
  const { ask } = await batch(b, "", { music_generation: true, local_only: true });
  const both = { score: { model: "astra@test" }, audio: { model: "suno@test" } };
  let n = 0;
  const film = async (tracks: StoryFile["tracks"], ways: typeof b.script.ways, limits: Partial<typeof LIMITS> = { music_generation: true }) => {
    const before = [b.script.composed.length, b.script.made.length];
    b.script.ways = ways;
    const id = `x${++n}`;
    await ask(id, { limits: { ...LIMITS, ...limits } });
    await askFilm(b, `f${id}`, await written(b, id, { ...pyramid(), title: id, tracks }));
    const { output } = await run(b, `film f${id}`);
    return { output, calls: [b.script.composed.length - before[0], b.script.made.length - before[1]], heard: montages(b).at(-1)!.length };
  };
  const tune = (words: string, more = {}) => score({ generate: { prompt: words, ...more } });
  // a music model is asked when there is no score, when it is wanted, and for a song
  assert.deepEqual((await film(tune("one"), { ...both, score: { why: "no_candidate_model" } })).calls, [0, 1]);
  assert.deepEqual((await film(tune("two", { by: "audio" }), both)).calls, [0, 1]);
  assert.deepEqual((await film(tune("three", { instrumental: false }), both)).calls, [0, 1]);
  assert.deepEqual((await film(tune("four"), both)).calls, [1, 0]);
  assert.equal(b.script.composed.at(-1)!.localOnly, false);
  const none = await film(tune("five"), { score: { why: "llm.compose: no_candidate_model" }, audio: { why: "audio.music: policy_denied" } });
  assert.deepEqual([none.calls, none.heard], [[0, 0], 1]);
  assert.match(none.output, /llm\.compose: no_candidate_model.*audio\.music: policy_denied.*no_way_to_music/);
  // music from the material, or none: no model is even asked about
  const asked = b.script.waysAsked;
  assert.deepEqual([(await film([{ id: "own", kind: "music", material: "m4", from: { shot: "view" } }], both, {})).heard, (await film([], both, {})).heard], [1, 0]);
  assert.deepEqual([b.script.waysAsked, b.script.composed.length], [asked, 1]);
  // not allowed, it cannot even be written into a story
  await ask("no", { limits: LIMITS });
  await refused("story_refused", written(b, "no", { ...pyramid(), tracks: tune("six") }));
  // the footage stays in the Zone, and so does the order for its music
  await ask("own", { limits: { ...LIMITS, local_only: true, music_generation: true } });
  await askFilm(b, "fown", await written(b, "own", { ...pyramid(), title: "own", tracks: tune("seven") }));
  assert.match((await run(b, "take fown")).output, /local models only\n- music may be generated/);
  await run(b, "film fown");
  assert.equal(b.script.composed.at(-1)!.localOnly, true);
});

scenario("a request for music carries nothing that was said in the footage", async (b) => {
  await batch(b, "", { music_generation: true });
  b.script.lines = [{ start_ms: 8100, end_ms: 9600, text: "快看，金字塔！", precision: "phrase" }];
  for (const prompt of ["温暖，孩子说“快看 金字塔”之后展开", "like https://example.com/song.mp3", "for did:bns:alice"]) {
    const f = { ...pyramid(), tracks: score({ generate: { prompt } }) };
    assert.match((await refused("story_refused", written(b, "j1", f))).message, /\[music\] generate\.prompt/);
  }
  const f = { ...pyramid(), tracks: score({ generate: { prompt: "warm", voices: { strings: "drums" }, turns: [{ shot: "nowhere", change: "enter" }, { shot: "view", change: "explode" as never }] }, quiet: [{ shot: "view", gain_db: 3 }] }) };
  const e = await refused("story_refused", written(b, "j1", f));
  for (const words of [/"drums" is none of piano/, /there is no shot "nowhere"/, /"explode" is none of enter/]) assert.match(e.message, words);
});

Deno.test("an order for a score is one order, whatever happens to its answers", async () => {
  const brief = { prompt: "warm", duration_ms: 23_000, turns: [], quiet: [] };
  const sent: Record<string, unknown>[] = [];
  const tasks: string[] = [];
  const order = async (answers: (Error | Record<string, unknown>)[], over = true) => {
    sent.length = tasks.length = 0;
    const chat = { helperLlmChat: (r: Record<string, unknown>) => (sent.push(r), Promise.resolve(answers.shift()!).then((a) => { if (a instanceof Error) throw a; return a; })), routeResolve: () => Promise.reject(new Error("unused")) };
    return await composeScore(chat as never, { brief, localOnly: true, key: "k1", onTask: (t) => (tasks.push(t), Promise.resolve()) }, () => Promise.resolve(over), () => Promise.resolve());
  };
  const lost = Object.assign(new Error("fetch failed"), { code: "transport" });
  const running = { status: "running", task_id: "t1" };
  const done = { status: "succeeded", task_id: "t1", message: { content: [{ type: "text", text: "{}" }] }, usage: { input_tokens: 5, output_tokens: 7 }, cost: { amount: 2, currency: "credit" }, route_trace: { final_model: "openai/gpt-6.3-astra" } };
  const got = await order([lost, running, done]);
  assert.deepEqual(got, { text: "{}", model: "openai/gpt-6.3-astra", task_id: "t1", tokens: 12, usage: { input_tokens: 5, output_tokens: 7, total_tokens: 12 }, cost: { amount: 2, currency: "credit" } });
  assert.deepEqual([sent.length, new Set(sent.map((r) => JSON.stringify(r))).size, tasks], [3, 1, ["t1", "t1"]], "the same request, to the letter");
  assert.deepEqual([sent[0].logical_model, sent[0].idempotency_key, sent[0].policy, (sent[0].response_format as { json_schema: { strict: boolean } }).json_schema.strict], ["llm.compose", "k1", { no_fallback: true, local_only: true }, true]);
  // nobody knows what became of it: waited for, never given up as failed
  assert.deepEqual([(await refused("still_generating", order([lost, lost, lost, lost])) as unknown as { retry: boolean }).retry, sent.length], [true, 4]);
  await refused("still_generating", order([running], false));
  // what AICC says is final, also when it says to try later
  const aicc = (code: string, retriable = false) => Object.assign(new Error(`${code}: no`), { code, data: { code, message: "no", retriable } });
  for (const e of [aicc("credit_insufficient"), aicc("rate_limited", true), aicc("no_candidate_model")]) {
    assert.deepEqual([(await refused("generation_failed", order([e])) as unknown as { retry: boolean }).retry, sent.length], [false, 1]);
  }
  await refused("generation_failed", order([{ status: "failed", task_id: "t2", error: { code: "provider_failed", message: "no" } }]));
});

Deno.test("the ways to music are asked of the routes, under the limits of the request", async () => {
  const asked: Record<string, unknown>[] = [];
  const answer = (score: () => unknown) => ({ routeResolve: async (r: Record<string, unknown>) => (asked.push(r), r.logical_model === "llm.compose" ? await score() : { selected_exact_model: "suno/v9" }), helperLlmChat: () => Promise.reject(new Error("no model may be asked")) }) as never;
  const refuse = (code: string) => () => { throw Object.assign(new Error("no"), { code, data: { code, message: "no" } }); };
  assert.deepEqual(await musicWays(answer(() => ({ selected_exact_model: "openai/gpt-6.3-astra" })), true), { score: { model: "openai/gpt-6.3-astra" }, audio: { model: "suno/v9" } });
  assert.deepEqual(asked.map((r) => [r.api_type, r.logical_model, r.policy]), [["llm", "llm.compose", { no_fallback: true, local_only: true }], ["audio.music", "audio.music", { no_fallback: true, local_only: true }]]);
  assert.deepEqual((await musicWays(answer(refuse("no_candidate_model")), false)).score, { why: "llm.compose: no_candidate_model: no" });
  await refused("model_call", musicWays(answer(() => { throw Object.assign(new Error("down"), { code: "transport" }); }), false));
});

scenario("a missing shot is made from the allowed piece alone, once", async (b) => {
  const { look } = await batch(b, "", { footage_only: false });
  const f = pyramid();
  f.shots.splice(1, 0, { id: "out", title: "下车", text: "孩子跳下车", reason: "接上两段", generate: { prompt: "a boy jumps out of a car", length: "5", purpose: "missing", instead: "直接切到抬头", refs: [{ material: "m2", in: "0:08", out: "0:13", as: "clip" }] } });
  const story = await written(b, "j1", f);
  assert.equal(b.script.made.length, 0);
  await askFilm(b, "f1", story);
  // the task is known before the answer is there: after a crash it is waited for, not ordered again
  b.script.makeResult = async (r) => { await r.onTask("t-9"); throw Object.assign(new Error("connection lost"), { code: "still_generating" }); };
  await refused("still_generating", run(b, "film f1"));
  b.script.makeResult = undefined;
  await run(b, "film f1");
  assert.deepEqual(b.script.made.map((m) => m.task), [undefined, "t-9"]);
  const piece = b.script.runs.find((r) => r.workflow === "media.piece" && r.input.as === "clip")!;
  assert.deepEqual([piece.input.obj_id, piece.input.from_ms, piece.input.to_ms, piece.input.keep_sound], [look.object_id, 8000, 13_000, false]);
  assert.notEqual(b.script.made[1].refs[0].obj_id, look.object_id, "the whole original never leaves");
  const film = (await rows(b.zone, FILM_LIST))[0];
  assert.deepEqual((film.values.origin as { generated: string[] }).generated.length, 1, "the film says what was generated");
  assert.equal(clock(Number(film.values.duration_ms)), "0:35");
  // another shot changed: the made one is kept
  const now = await current(b.zone, story);
  await commit(b.zone, change(now.table, now.shots.find((r) => r.values.title === "人有多小")!, { out_ms: 35_000 }), "by hand");
  await askFilm(b, "f2", story);
  await run(b, "film f2");
  assert.equal(b.script.made.length, 2);
});

scenario("what was said instead of written is written down once, into the request", async (b) => {
  const { ask, look } = await batch(b);
  const [voice] = await addFootage(b, [{ name: "voice.webm", ms: 4000 }]);
  await ask("j2", { words: "", voice });
  const line = (text: string, start_ms: number) => ({ text, start_ms, end_ms: start_ms + 1000, precision: "segment" as const });
  b.script.lines = [line("用第一份的开头", 0), line("中段换成第二份", 1500)];
  const taken = await run(b, "take j2");
  assert.match(taken.output, /用第一份的开头 中段换成第二份/);
  assert.equal(b.script.runs.filter((r) => r.workflow === "media.speech").length, 1);
  // taken up again after a restart: it is in the row by now
  await run(b, "take j2");
  assert.equal(b.script.runs.filter((r) => r.workflow === "media.speech").length, 1);
  assert.equal((JSON.parse(String((await job(b.zone, "j2")).values.request)) as Request).words, "用第一份的开头 中段换成第二份");
  // nothing to be heard: said as such, never guessed at
  b.script.lines = [];
  await ask("j3", { words: "", voice: look });
  await refused("not_heard", run(b, "take j3"));
});

scenario("arguments that make no sense are named", async (b) => {
  await batch(b);
  for (const [line, flags] of [["look j1", { time: "0:10-0:05", material: "m1" }], ["look j1", { time: "0:05-0:10" }], ["look j1", { material: "m9" }], ["dance j1", {}], ["report j1", { state: "done", detail: "x" }]] as const) {
    await assert.rejects(run(b, line, flags as unknown as Record<string, string>), ArgError);
  }
  await run(b, "report j1", { state: "waiting", detail: "需要您选一首配乐" });
  assert.deepEqual([(await job(b.zone, "j1")).values.state, (await job(b.zone, "j1")).values.detail], ["waiting", "需要您选一首配乐"]);
  assert.equal(await row(b.zone, JOBS, "zz"), null);
});
