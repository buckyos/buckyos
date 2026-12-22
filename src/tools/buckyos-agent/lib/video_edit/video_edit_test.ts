// deno test -A lib/video_edit   (in src/tools/buckyos-agent)
import assert from "node:assert/strict";
import { act } from "../../commands/video_edit.ts";
import { manifestDigest, manifestOf, manifestText, revisionOf } from "@video/manifest.ts";
import { clock } from "@video/model.ts";
import { ArgError } from "../cli.ts";
import { picturesPerAsk } from "./connect.ts";
import { addFootage, type Bench, bench, haveService, type Service, startService } from "./testing.ts";
import { change, FILM_LIST, insert, JOBS, MATERIALS, PROJECTS, type Request, requestText, STORIES, type Story } from "./types.ts";
import { current, type StoryFile } from "./story.ts";
import { commit, job, mark, row, rows } from "./zone.ts";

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

scenario("music is composed only when allowed, kept, and cut to a new length instead of composed again", async (b) => {
  const { ask } = await batch(b, "", { music_generation: true });
  const f = pyramid();
  f.tracks = [{ id: "music", kind: "music", from: { shot: "view" }, fade_out: "3", generate: { prompt: "warm, slow, hopeful", instrumental: true, length: "21" } }];
  const story = await written(b, "j1", f);
  assert.equal(b.script.made.length, 0, "writing composes nothing");
  await askFilm(b, "f1", story);
  await run(b, "film f1");
  assert.deepEqual(b.script.made.map((m) => [m.kind, m.prompt, m.refs]), [["music", "warm, slow, hopeful", []]]);
  const now = await current(b.zone, story);
  assert.equal(now.story.tracks[0].made?.model, "music@test");
  // nine to eleven seconds: the same music, entered later
  await ask("j2", { story, words: "回头多留两秒" }, "revise");
  const path = `${await Deno.makeTempDir()}/s.json`;
  await run(b, `story ${story}`, { out: path });
  const g = JSON.parse(await Deno.readTextFile(path)) as StoryFile;
  g.shots[1].out = "0:15";
  g.shots[4].in = "0:14";
  await Deno.writeTextFile(path, JSON.stringify(g));
  await run(b, "look j2", { story: path });
  await run(b, "write j2", { story: path });
  const m = await askFilm(b, "f2", story);
  assert.deepEqual([m.timeline.tracks[0].start_ms, m.timeline.duration_ms], [11_000, 30_000]);
  await run(b, "film f2");
  assert.equal(b.script.made.length, 1, "it was not paid for twice");
  const cuts = b.script.runs.filter((r) => r.workflow === "media.montage").map((r) => (r.input.tracks as { start_ms: number; end_ms: number }[])[0]);
  assert.deepEqual(cuts.map((t) => [t.start_ms, t.end_ms]), [[9000, 30_000], [11_000, 30_000]]);

  // no route for music: the film is made with the shots' own sound, and says so
  await ask("j3", {}, "story");
  const h = { ...f, title: "没有配乐", tracks: [{ ...f.tracks[0], generate: { prompt: "something else", instrumental: true, length: "21" } }] };
  const third = await written(b, "j3", h);
  await askFilm(b, "f3", third);
  b.script.makeResult = () => Promise.reject(new Error("no_candidate_model for audio.music"));
  const quiet = await run(b, "film f3");
  assert.match(quiet.output, /no_music/);
  assert.deepEqual((b.script.runs.at(-1)!.input.tracks as unknown[]).length, 0);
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
