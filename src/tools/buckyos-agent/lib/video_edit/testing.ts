// A real AI Workspace service with a stand-in for Workflow and the models: what `video_edit` stores is judged by the
// service that keeps it. Needs `cargo build -p aiworkspace -p nfs_server`; without the binaries the tests say so and pass.

import { AiwsFailure } from "buckyos";
import type { Content } from "@video/analysis.ts";
import { DEFAULT_PHOTO_MS, type Join, type Op, overlaps, studioOps } from "./types.ts";
import { readWav } from "../music/render.ts";
import { sampleScore } from "../music/testing.ts";
import type { Asked, Composed, ComposeRequest, MadeFile, MakeRequest, MusicWays, Question, RunOutput, Zone } from "./zone.ts";
import { commit } from "./zone.ts";

const bin = (name: string) => Deno.env.get(name === "aiworkspace" ? "AIWS_BIN" : "NFS_BIN") ?? new URL(`../../../../target/debug/${name}`, import.meta.url).pathname;
export const haveService = (() => {
  try {
    return Deno.statSync(bin("aiworkspace")).isFile && Deno.statSync(bin("nfs_server")).isFile;
  } catch {
    console.warn("skipped: build aiworkspace and nfs_server first");
    return false;
  }
})();

const TOKEN = "tok-author";

export interface Service {
  base: string;
  nfs: string;
  stop(): Promise<void>;
}

function freePort(): number {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const { port } = listener.addr as Deno.NetAddr;
  listener.close();
  return port;
}

async function up(url: string, name: string) {
  for (let i = 0; i < 200; i++) {
    const answered = await fetch(url).then(async (r) => (await r.body?.cancel(), r.ok || r.status === 404), () => false);
    if (answered) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error(`${name} did not start`);
}

export async function startService(): Promise<Service> {
  const tmp = await Deno.makeTempDir({ prefix: "video-edit-" });
  const servers: Deno.ChildProcess[] = [];
  const bucket = { kind: "data", data_policy: "app_data", scope: "user" };
  await Deno.mkdir(`${tmp}/home`);
  await Deno.writeTextFile(`${tmp}/tokens.json`, JSON.stringify({ tokens: { [TOKEN]: { principal: "author", app_id: "system:control-panel" } } }));
  await Deno.writeTextFile(`${tmp}/named-store.json`, JSON.stringify({ stores: [{ path: `${tmp}/named-store` }] }));
  await Deno.writeTextFile(`${tmp}/buckets.json`, JSON.stringify({ aiworkspace: { storage_quota_mib: 4096, buckets: { assets: bucket, objects: bucket, library: bucket, exports: { ...bucket, data_policy: "temp", default_ttl_days: 7 } } } }));
  const [nfsAddress, address] = [`127.0.0.1:${freePort()}`, `127.0.0.1:${freePort()}`];
  servers.push(new Deno.Command(bin("nfs_server"), { args: ["--data-dir", `${tmp}/nfs`, "--export", `home=${tmp}/home`, "--named-store", `${tmp}/named-store`, "--bucket-specs", `${tmp}/buckets.json`, "--listen", nfsAddress, "--log-level", "warn"], stdout: "null", stderr: "null" }).spawn());
  await up(`http://${nfsAddress}/`, "nfs_server");
  servers.push(new Deno.Command(bin("aiworkspace"), {
    args: ["--data-dir", `${tmp}/data`, "--listen", address, "--auth-file", `${tmp}/tokens.json`, "--nfs-server", `http://${nfsAddress}`, "--named-store-config", `${tmp}/named-store.json`, "--log-level", "warn"],
    env: { AIWS_MEDIA_PORT: "off" }, stdout: "null", stderr: "null",
  }).spawn());
  const base = `http://${address}/kapi/aiworkspace`;
  await up(`${base}/healthz`, "aiworkspace");
  return {
    base, nfs: `http://${nfsAddress}`,
    stop: async () => {
      for (const s of servers.reverse()) {
        s.kill("SIGKILL");
        await s.status;
      }
      await Deno.remove(tmp, { recursive: true });
    },
  };
}

/** What the stand-ins did, and what they are to do next. */
export interface Script {
  runs: { workflow: string; input: Record<string, unknown> }[];
  asked: Content[][];
  pictures: number;
  made: MakeRequest[];
  /** Fails the next run of this workflow. */
  fail: Map<string, { code: string; message: string }>;
  /** Fails every question while set. */
  noModel: string | null;
  answer: (frames: { index: number; time_ms: number }[]) => unknown;
  lines: unknown[];
  duration: Map<string, number>;
  lent: Set<string>;
  onRun?: (workflow: string) => Promise<void>;
  makeResult?: (r: MakeRequest) => Promise<MadeFile>;
  /** How music can be made; a score only, as in a Zone without a music model. */
  ways: MusicWays;
  /** Times the routes were asked. */
  waysAsked: number;
  composed: ComposeRequest[];
  composeResult?: (r: ComposeRequest) => Promise<Composed>;
  /** Bytes that were kept, by object. */
  kept: { name: string; bytes: Uint8Array; obj_id: string }[];
}

export interface Bench {
  zone: Zone;
  script: Script;
  upload(name: string, content: string | Uint8Array): Promise<string>;
  as(session: string): Zone;
  call: Zone["aiws"]["call"];
}

let seq = 0;

/** A Workspace with the studio in it, and a zone on it. */
export async function bench(service: Service): Promise<Bench> {
  const call = async <T = Record<string, unknown>>(method: string, params: Record<string, unknown>): Promise<T> => {
    const response = await fetch(service.base, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ method, params, sys: [++seq, TOKEN] }) });
    const body = await response.json();
    if (body.error) throw new Error(`${method}: ${JSON.stringify(body.error)}`);
    if (body.result?.ok === false) throw new AiwsFailure(body.result.error);
    return body.result as T;
  };
  const workspace = String((await call("ws.create", { title: "金字塔" })).workspace_id);
  const upload = async (name: string, content: string | Uint8Array): Promise<string> => {
    const response = await fetch(`${service.nfs}/bucket/v1/user/aiworkspace/author/assets/upload/${crypto.randomUUID()}/${encodeURIComponent(name)}`, { method: "PUT", body: content as BodyInit });
    if (!response.ok) throw new Error(await response.text());
    return (await response.json()).obj_id;
  };
  const script: Script = { runs: [], asked: [], pictures: 40, made: [], fail: new Map(), noModel: null, lines: [], duration: new Map(), lent: new Set(), ways: { score: { model: "openai/gpt-6.3-astra@test" }, audio: { why: "audio.music: no_candidate_model" } }, waysAsked: 0, composed: [], kept: [], answer: (frames) => ({ clips: [{ first: frames[0].index, last: frames.at(-1)!.index, key: frames[0].index, text: "一段画面", certainty: "seen" }] }) };
  const results = new Map<string, RunOutput>();
  // every moment ends in `0` when it is written in base 36: what is made from the time has to stand that
  let clock = Math.ceil(Date.parse("2026-12-21T20:00:00Z") / 36) * 36;
  const work = async (workflow: string, input: Record<string, unknown>): Promise<Record<string, unknown>> => {
    const object = String(input.obj_id ?? "");
    const duration_ms = script.duration.get(object) ?? 60_000;
    switch (workflow) {
      case "media.shots": {
        if (input.mode === "photo") {
          const image_obj_id = await upload("at-0.jpg", `photo ${object}`);
          return { frames: {
            frames: [{ index: 0, asked_ms: 0, time_ms: 0, reason: "photo", image_obj_id, width: 640, height: 360 }],
            media: { duration_ms: DEFAULT_PHOTO_MS, width: 1920, height: 1080, has_audio: false, photo: true },
            covered: [{ from_ms: 0, to_ms: DEFAULT_PHOTO_MS }], gaps: [],
          } };
        }
        const windows = input.mode === "survey" ? [{ from_ms: 0, to_ms: duration_ms }] : input.windows as { from_ms: number; to_ms: number }[];
        const step = Number(input.interval_ms);
        const times = windows.flatMap((w) => Array.from({ length: Math.max(1, Math.ceil((w.to_ms - w.from_ms) / step)) }, (_, i) => w.from_ms + i * step));
        const frames = await Promise.all(times.map(async (time_ms, index) => ({ index, asked_ms: time_ms, time_ms, reason: "cover", image_obj_id: await upload(`${time_ms}.jpg`, `still ${object} ${time_ms}`), width: 640, height: 360 })));
        return { frames: { frames, media: { duration_ms, width: 1080, height: 1920, has_audio: true, fps: 30 }, covered: windows, gaps: [] } };
      }
      case "media.speech":
        return { heard: { status: script.lines.length ? "ok" : "no_speech", duration_ms, lines: script.lines, segments: [] } };
      case "media.piece":
        return { piece: { duration_ms, media: {}, ...(input.as === "length" ? {} : { obj_id: await upload("piece.mp4", `piece ${object} ${input.from_ms}-${input.to_ms} ${input.keep_sound}`) }) } };
      case "media.montage": {
        const shots = input.shots as { id: string; in_ms: number; out_ms: number; join: Join }[];
        let end = 0;
        const placed = shots.map((s, i) => {
          const start_ms = end - (i > 0 && overlaps(s.join.type) ? s.join.ms : 0);
          end = start_ms + s.out_ms - s.in_ms;
          return { id: s.id, start_ms, end_ms: end };
        });
        return { montage: { film_obj_id: await upload("film.mp4", `film ${JSON.stringify(input)}`), bytes: 1000, duration_ms: end, width: 1080, height: 1920, fps: 30, video_codec: "h264", audio_codec: "aac", shots: placed, tracks: (input.tracks as { id: string; start_ms: number; end_ms: number }[]).map(({ id, start_ms, end_ms }) => ({ id, start_ms, end_ms })), warnings: [] } };
      }
    }
    throw new Error(`no stand-in for ${workflow}`);
  };
  const zoneFor = (session: string): Zone => ({
    workspace,
    aiws: {
      call: async (method, params) => {
        // the loan is what the real store enforces; here it is only watched
        if (method === "asset.grant_use") for (const f of params.files as { object_id: string }[]) script.lent.add(f.object_id);
        if (method === "asset.release_use") for (const id of params.object_ids as string[]) script.lent.delete(id);
        return await call(method, params);
      },
    },
    workflow: {
      createRun: async (request) => {
        const [workflow, input] = [String(request.workflow_id), request.input as Record<string, unknown>];
        const reads = workflow === "media.montage" ? (input.sources as { obj_id: string }[]).map((s) => s.obj_id) : input.as === "length" ? [] : [String(input.obj_id)];
        for (const id of reads) if (!script.lent.has(id)) throw new Error(`author cannot read \`${id}\``);
        script.runs.push({ workflow, input });
        const run_id = `run-${script.runs.length}`;
        await script.onRun?.(workflow);
        const failed = script.fail.get(workflow);
        script.fail.delete(workflow);
        results.set(run_id, failed
          ? { terminal: true, status: "failed", output: {}, node_errors: { step: failed } }
          : { terminal: true, status: "completed", output: await work(workflow, input), delivery: { hold_error: null } });
        return { run_id };
      },
      getRunOutput: (id) => Promise.resolve(results.get(id)!),
      cancelRun: () => Promise.resolve({}),
    },
    picturesPerAsk: () => Promise.resolve(script.pictures),
    ask: (q: Question): Promise<Asked> => {
      if (script.noModel) return Promise.reject(Object.assign(new Error(script.noModel), { code: "model" }));
      script.asked.push(q.content);
      const frames = q.content.flatMap((c) => ("text" in c ? [...c.text.matchAll(/^Still (\d+) at (?:(\d+):)?([\d.]+):$/g)].map((m) => ({ index: Number(m[1]), time_ms: Math.round((Number(m[2] ?? 0) * 60 + Number(m[3])) * 1000) })) : []));
      return Promise.resolve({ text: JSON.stringify(script.answer(frames)), model: "vision@test", usage: { input_tokens: 100, output_tokens: 20, total_tokens: 120 } });
    },
    make: async (r) => {
      script.made.push(r);
      if (script.makeResult) return await script.makeResult(r);
      await r.onTask(`t-${script.made.length}`);
      return { obj_id: await upload(`${r.kind}.bin`, `${r.kind} ${r.prompt}`), task_id: `t-${script.made.length}`, model: `${r.kind}@test` };
    },
    musicWays: () => Promise.resolve((script.waysAsked++, script.ways)),
    compose: async (r) => {
      script.composed.push(r);
      if (script.composeResult) return await script.composeResult(r);
      return { text: JSON.stringify(sampleScore(r.brief.duration_ms)), model: "openai/gpt-6.3-astra@test", task_id: `c-${script.composed.length}`, tokens: 5000, cost: { amount: .1, currency: "USD" } };
    },
    keep: async (name, bytes) => {
      const obj_id = await upload(name, bytes);
      script.kept.push({ name, bytes, obj_id });
      if (name.endsWith(".wav")) script.duration.set(obj_id, Math.round(readWav(bytes).frames / 48));
      return obj_id;
    },
    read: (file) => {
      const held = script.kept.find((k) => k.obj_id === file.object_id);
      return held ? Promise.resolve(held.bytes) : Promise.reject(new Error(`${file.member} cannot be read`));
    },
    now: () => (clock += 36),
    id: (prefix) => prefix + crypto.randomUUID().replaceAll("-", "").slice(0, 16),
    sleep: () => Promise.resolve(),
    say: () => undefined,
    me: { agent: "did:bns:jarvis", session: `work-${session}` },
  });
  const zone = zoneFor("1");
  await commit(zone, studioOps("zh-CN"), "studio");
  return { zone, script, upload, call, as: zoneFor };
}

/** Files into the footage directory, as the phone puts them there. */
export async function addFootage(b: Bench, files: { name: string; ms: number; dir?: string }[]): Promise<{ entity_id: string; member: string; object_id: string }[]> {
  const out = [];
  const operations: Op[] = [];
  for (const f of files) {
    const entity_id = f.dir ?? "vs-raw";
    const { object_id } = await b.call<{ object_id: string }>("asset.import_object", { workspace_id: b.zone.workspace, obj_id: await b.upload(f.name, `${f.name} ${crypto.randomUUID()}`) });
    b.script.duration.set(object_id, f.ms);
    operations.push({ op: "dir.set_member", entity_id, name: f.name, member: { kind: "file", object_id }, expect: { rev: 0 } });
    out.push({ entity_id, member: f.name, object_id });
  }
  await commit(b.zone, operations, "footage");
  return out;
}
