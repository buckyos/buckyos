// audio.caption DV (notepads/aicc-audio-caption-todo.md, acceptance).
//
// Runs against a real Zone, phase by phase:
//
//   deno run -A --unsafely-ignore-certificate-errors audio_caption_dv.ts <phase>
//
// Phases:
//   noroute    before a captioning model is added: audio.caption has no
//              candidate (the Zone may well have speech recognizers)
//   provider   add (or replace) the captioning instance
//   contract   default request, usecase path, request errors, a zh-CN
//              segmented range, two candidates, a range longer than the
//              backend covers
//
// Environment:
//   CAPTION_DV_DIR       output directory (required): requests, responses, timings
//   CAPTION_DV_PROFILE   Provider profile of the instance (required for `provider`)
//   CAPTION_DV_INSTANCE  instance name (default `caption-local`)
//   CAPTION_DV_MODEL     provider model ID (required)
//   CAPTION_DV_URL       base URL (required for `provider`)
//   CAPTION_DV_KEY       bearer key (required for `provider`)
//   CAPTION_DV_SHORT     audio the backend can take whole (WAV or MP3)
//   CAPTION_DV_LONG      longer audio for the range checks (WAV or MP3)
//   CAPTION_DV_RANGE     `start,end` inside CAPTION_DV_LONG (default `30,50`)
//   CAPTION_DV_TAIL      `start,end` ending at the end of CAPTION_DV_LONG (optional)
//   CAPTION_DV_TOO_LONG  `start,end` longer than the backend covers (optional);
//                        `whole` sends CAPTION_DV_LONG without a range
//   CAPTION_DV_FLAC      a FLAC file: a range on it is a request error (optional)
// Each file is uploaded to the Zone first and passed as a `named_object`
// (inline audio is capped at 4 MiB).

import { ndm } from "buckyos";
import { initTestRuntime } from "../test_helpers/buckyos_client.ts";

const env = (name: string, fallback?: string): string => {
  const value = Deno.env.get(name)?.trim();
  if (value) return value;
  if (fallback !== undefined) return fallback;
  throw new Error(`${name} is required`);
};

const DIR = env("CAPTION_DV_DIR");
const INSTANCE = env("CAPTION_DV_INSTANCE", "caption-local");

let failures = 0;
function check(name: string, ok: boolean, detail: unknown = "") {
  if (!ok) failures++;
  const text = detail === "" ? "" : ` — ${typeof detail === "string" ? detail : JSON.stringify(detail)}`;
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${text.slice(0, 1200)}`);
}

// deno-lint-ignore no-explicit-any
function errorText(error: any): string {
  return String(error?.message ?? error);
}

async function record(name: string, value: unknown) {
  await Deno.mkdir(DIR, { recursive: true });
  await Deno.writeTextFile(`${DIR}/${name}.json`, JSON.stringify(value, null, 2));
}

/** Uploads a local file to the Zone (as a user picking it in Files would) and returns its object reference. */
// deno-lint-ignore no-explicit-any
async function audio(buckyos: any, path: string) {
  const bytes = await Deno.readFile(path);
  const lower = path.toLowerCase();
  const mime = lower.endsWith(".mp3") ? "audio/mpeg" : lower.endsWith(".flac") ? "audio/flac" : "audio/wav";
  const rpc = buckyos.getServiceRpcClient("nfs-server");
  const url = buckyos.getZoneServiceURL("nfs-server");
  const endpoint = url.slice(0, url.indexOf("/kapi/"));
  const sessionToken = rpc.getSessionToken();
  const file = new File([bytes], path.split("/").pop()!, { type: mime });
  // deno-lint-ignore no-explicit-any
  const sdk = ndm as any;
  const snapshot = await sdk.importFiles([file], { mode: "single_file", endpoint, sessionToken });
  try {
    await sdk.ensureUploaded(snapshot.sessionId, { endpoint, sessionToken });
    const objId = snapshot.selection.objectId as string;
    console.log(`uploaded ${path} (${bytes.length} bytes) as ${objId}`);
    return { kind: "named_object", obj_id: objId };
  } finally {
    sdk.releaseImportSession(snapshot.sessionId);
  }
}

function withoutAudio(params: Record<string, unknown>) {
  const { audio: _audio, ...rest } = params;
  return rest;
}

// deno-lint-ignore no-explicit-any
async function waitTask(buckyos: any, taskId: string): Promise<any> {
  const tm = buckyos.getTaskManagerClient();
  for (let i = 0; i < 1800; i++) {
    // deno-lint-ignore no-explicit-any
    const task: any = await tm.getTask(taskId);
    if (task?.phase === "Terminal") return task;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error(`task ${taskId} did not finish`);
}

/** Calls audio.caption through the raw kRPC client (the server checks, not the SDK) and waits for the task. */
// deno-lint-ignore no-explicit-any
async function caption(buckyos: any, name: string, params: Record<string, unknown>): Promise<any> {
  const rpc = buckyos.getServiceRpcClient("aicc");
  const started = Date.now();
  // deno-lint-ignore no-explicit-any
  let response: any = await rpc.call("audio.caption", params);
  if (response.status !== "succeeded") {
    const task = await waitTask(buckyos, response.task_id);
    if (task.outcome !== "Succeeded" && task.outcome !== "Completed") {
      throw new Error(`task ${response.task_id} ${task.outcome}: ${JSON.stringify(task.error ?? task.message ?? task.data)}`);
    }
    response = task.result?.result ?? task.result ?? task.data?.aicc?.output;
  }
  const elapsedMs = Date.now() - started;
  await record(name, { request: withoutAudio(params), elapsed_ms: elapsedMs, response });
  return { response, elapsedMs };
}

// deno-lint-ignore no-explicit-any
async function expectError(buckyos: any, name: string, params: Record<string, unknown>, expected: RegExp) {
  try {
    const result = await caption(buckyos, `error_${name.replace(/\W+/g, "_")}`, params);
    check(name, false, { unexpected_success: result.response });
  } catch (error) {
    const text = errorText(error);
    await record(`error_${name.replace(/\W+/g, "_")}`, { request: withoutAudio(params), error: text });
    check(name, expected.test(text), text.slice(0, 400));
  }
}

function range(text: string): { start_seconds: number; end_seconds: number } {
  const [start, end] = text.split(",").map(Number);
  return { start_seconds: start, end_seconds: end };
}

// deno-lint-ignore no-explicit-any
function segmentsCover(segments: any[], start: number, end: number): boolean {
  if (!Array.isArray(segments) || segments.length === 0) return false;
  if (Math.abs(segments[0].start_seconds - start) > 1e-6) return false;
  if (Math.abs(segments[segments.length - 1].end_seconds - end) > 1e-6) return false;
  return segments.every((segment, index) =>
    segment.end_seconds > segment.start_seconds && String(segment.text ?? "").trim() !== "" &&
    (index === 0 || Math.abs(segment.start_seconds - segments[index - 1].end_seconds) < 1e-6)
  );
}

async function phaseNoRoute() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  try {
    const route = await aicc.routeResolve({ api_type: "audio.caption", logical_model: "audio.caption" } as never);
    check("audio.caption has no candidate yet", false, route);
  } catch (error) {
    check("audio.caption has no candidate yet", /no_candidate|no candidate|NoCandidate/i.test(errorText(error)), errorText(error).slice(0, 300));
  }
  // The Zone's speech recognizers are not candidates for describing music.
  try {
    const asr = await aicc.routeResolve({ api_type: "audio.asr", logical_model: "audio.asr" } as never);
    console.log("audio.asr resolves to", asr.selected_exact_model);
  } catch (error) {
    console.log("audio.asr has no candidate either:", errorText(error).slice(0, 200));
  }
}

async function phaseProvider() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const listed = await aicc.listProviders();
  if (listed.providers.some((provider: { provider_instance_name: string }) => provider.provider_instance_name === INSTANCE)) {
    await aicc.deleteProvider({ provider_instance_name: INSTANCE });
  }
  const added = await aicc.addProvider({
    provider_instance_name: INSTANCE,
    provider_type: "local_inference",
    provider_profile_id: env("CAPTION_DV_PROFILE"),
    base_url: env("CAPTION_DV_URL"),
    credentials: { api_token: { inline_secret: env("CAPTION_DV_KEY") } },
    timeout_ms: 900_000,
  } as never);
  check(`add ${INSTANCE}`, added.ok, added);
  const view = (await aicc.listProviders()).providers.find((provider: { provider_instance_name: string; inventory: { state: string; model_count: number } }) => provider.provider_instance_name === INSTANCE);
  check(`${INSTANCE} inventory loaded`, view?.inventory.state === "loaded" && view.inventory.model_count >= 1, view?.inventory);
}

async function phaseContract() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const exact = `${env("CAPTION_DV_MODEL")}@${INSTANCE}`;
  const short = await audio(buckyos, env("CAPTION_DV_SHORT"));
  const long = await audio(buckyos, env("CAPTION_DV_LONG"));

  // Usecase path.
  const route = await aicc.routeResolve({ api_type: "audio.caption", logical_model: "audio.caption" } as never);
  check("route.resolve(audio.caption) selects the model", route.selected_exact_model === exact, route.selected_exact_model);

  // Default request: only the model and the audio.
  const plain = await caption(buckyos, "default", { exact_model: exact, audio: short });
  const first = plain.response.captions?.[0];
  check("default request: one non-empty description without segments",
    plain.response.captions?.length === 1 && String(first?.text ?? "").trim() !== "" && first?.segments === undefined,
    { text: first?.text, elapsed_ms: plain.elapsedMs });

  // Request errors, checked by the server (raw kRPC, no SDK checks).
  const bad: Array<[string, Record<string, unknown>, RegExp]> = [
    ["negative start", { time_range: { start_seconds: -1, end_seconds: 5 } }, /negative/],
    ["empty range", { time_range: { start_seconds: 5, end_seconds: 5 } }, /empty/],
    ["n = 0", { n: 0 }, /positive/],
    ["past the end of the audio", { time_range: { start_seconds: 1, end_seconds: 100_000 } }, /past the end/],
  ];
  for (const [name, change, expected] of bad) {
    await expectError(buckyos, name, { exact_model: exact, audio: short, ...change }, expected);
  }

  // A zh-CN segmented range of a longer piece.
  const window = range(env("CAPTION_DV_RANGE", "30,50"));
  const zh = await caption(buckyos, "range_zh_segments", {
    exact_model: exact, audio: long, time_range: window, language: "zh-CN", return_segments: true,
  });
  const zhCaption = zh.response.captions?.[0];
  check("zh-CN range: segments cover the range on the source time axis",
    segmentsCover(zhCaption?.segments, window.start_seconds, window.end_seconds),
    { text: zhCaption?.text, segments: zhCaption?.segments, elapsed_ms: zh.elapsedMs });
  check("zh-CN range: Chinese text", /[一-鿿]/.test(String(zhCaption?.text ?? "")), zhCaption?.text);

  // Two candidates, each with its own segments.
  const two = await caption(buckyos, "range_two_candidates", {
    exact_model: exact, audio: long, time_range: window, style: "dense", n: 2, return_segments: true,
  });
  const candidates = two.response.captions ?? [];
  check("n = 2: two candidates, each covering the range",
    candidates.length === 2 && candidates.every((item: { segments: unknown[] }) => segmentsCover(item.segments, window.start_seconds, window.end_seconds)),
    { counts: candidates.map((item: { segments?: unknown[] }) => item.segments?.length), elapsed_ms: two.elapsedMs });

  // The tail of a long piece.
  const tail = Deno.env.get("CAPTION_DV_TAIL");
  if (tail) {
    const result = await caption(buckyos, "tail_segments", {
      exact_model: exact, audio: long, time_range: range(tail), return_segments: true,
    });
    const item = result.response.captions?.[0];
    check("the tail of the long piece is described to its end",
      segmentsCover(item?.segments, range(tail).start_seconds, range(tail).end_seconds),
      { text: item?.text, segments: item?.segments, elapsed_ms: result.elapsedMs });
  }

  // Beyond what the backend covers: handled, or a stated limit.
  const tooLong = Deno.env.get("CAPTION_DV_TOO_LONG");
  if (tooLong) {
    const params: Record<string, unknown> = { exact_model: exact, audio: long, return_segments: true };
    if (tooLong !== "whole") params.time_range = range(tooLong);
    try {
      const result = await caption(buckyos, "too_long", params);
      const item = result.response.captions?.[0];
      check("a long input is described to its end", Array.isArray(item?.segments), item);
    } catch (error) {
      const text = errorText(error);
      await record("too_long", { request: withoutAudio(params), error: text });
      check("a long input gets a stated length limit", /(at most|limit|covers)[^.]*\d+ ?s\b/i.test(text), text.slice(0, 400));
    }
  }

  const flac = Deno.env.get("CAPTION_DV_FLAC");
  if (flac) {
    await expectError(buckyos, "a range on FLAC (length unreadable)", {
      exact_model: exact, audio: await audio(buckyos, flac), time_range: { start_seconds: 1, end_seconds: 5 },
    }, /needs WAV or MP3/);
  }
}

const phases: Record<string, () => Promise<void>> = {
  noroute: phaseNoRoute,
  provider: phaseProvider,
  contract: phaseContract,
};
const phase = Deno.args[0];
if (!phases[phase]) {
  console.error(`usage: audio_caption_dv.ts <${Object.keys(phases).join("|")}>`);
  Deno.exit(2);
}
await phases[phase]();
console.log(failures === 0 ? "ALL PASS" : `${failures} FAILED`);
Deno.exit(failures === 0 ? 0 : 1);
