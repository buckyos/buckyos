// The real Zone behind `video_edit`: the session's own SDK clients.

import { buckyos, ndm_proxy } from "buckyos";
import { AiccWaitTimeout, callAicc, describeFailure, resumeAiccTask } from "../aicc.ts";
import { uploadNamed } from "../bucket.ts";
import { deliverArtifact, pickArtifact, readResource } from "../io.ts";
import { composeRequest } from "../music/compose.ts";
import type { VideoCondition } from "../video.ts";
import { aiccModelError, MeteredModel, type ModelCall } from "../model.ts";
import { initRuntime } from "../runtime.ts";
import { VISION } from "./look.ts";
import { type Asked, type Composed, type ComposeRequest, EditError, type MadeFile, type MakeRequest, type MusicWays, type Question, type Way, type Zone } from "./zone.ts";

const PROGRESS = "__BUCKYOS_AGENT_PROGRESS__";

interface Chat {
  routeResolve(request: Record<string, unknown>): Promise<{ input_limits?: Record<string, number>; selected_exact_model?: string }>;
  helperLlmChat(request: Record<string, unknown>): Promise<Answer>;
}
interface Answer {
  status: string;
  message?: { content: { type: string; text?: string }[] };
  usage?: { input_tokens?: number; output_tokens?: number; total_tokens?: number };
  cost?: { amount: number; currency: string };
  finish_reason?: string;
  route_trace?: { final_model?: string };
  error?: unknown;
  task_id?: string;
}
const textOf = (answer: Answer): string => (answer.message?.content ?? []).flatMap((p) => (p.type === "text" && typeof p.text === "string" ? [p.text] : [])).join("");
const usageOf = ({ usage }: Answer) => {
  const { input_tokens = 0, output_tokens = 0, total_tokens } = usage ?? {};
  return usage ? { input_tokens, output_tokens, total_tokens: total_tokens ?? input_tokens + output_tokens } : null;
};

/** What AICC takes of a model that states no number of its own (`media_fit::AICC_DEFAULT_MAX_RESOURCES`). */
const PICTURES = 16;

export async function picturesPerAsk(chat: Chat, localOnly: boolean): Promise<number> {
  // without a route the question itself says why
  const route = await chat.routeResolve({ api_type: "llm", logical_model: VISION, requirements: { json_schema: true }, disable: {}, policy: { no_fallback: true, ...(localOnly ? { local_only: true } : {}) } }).catch(() => null);
  return route?.input_limits?.max_images || PICTURES;
}

/** One question with pictures to the Zone's vision model: a JSON answer, no other model behind the caller's back. */
export async function askVision(chat: Chat, q: Question): Promise<Asked> {
  let response;
  try {
    response = await chat.helperLlmChat({
      logical_model: VISION,
      messages: [
        { role: "system", content: [{ type: "text", text: q.system }] },
        { role: "user", content: q.content.map((c) => ("text" in c ? { type: "text", text: c.text } : { type: "image", source: { kind: "named_object", obj_id: c.image } })) },
      ],
      response_format: { type: "json_schema", json_schema: { name: q.schema.name, schema: q.schema.schema, strict: true } },
      requirements: { json_schema: true },
      policy: { no_fallback: true, ...(q.localOnly ? { local_only: true } : {}) },
      execution_mode: "immediate",
      trace_id: q.traceId,
    });
    if (response.status === "failed") throw response.error;
  } catch (e) {
    const failed = aiccModelError(VISION, e);
    // no model, no balance, not allowed: the same for every original, so the whole request waits for it
    throw new EditError(failed.kind === "config" || failed.kind === "budget" ? "model" : "model_call", failed.message, { model: VISION, code: failed.code, local_only: q.localOnly }, failed.kind === "transient");
  }
  return { text: textOf(response), model: response.route_trace?.final_model ?? VISION, usage: usageOf(response) };
}

const COMPOSE = "llm.compose";
const MUSIC = "audio.music";
const policy = (localOnly: boolean) => ({ no_fallback: true, ...(localOnly ? { local_only: true } : {}) });

export async function musicWays(chat: Chat, localOnly: boolean): Promise<MusicWays> {
  const ask = async (api_type: string, logical_model: string, requirements: Record<string, unknown>): Promise<Way> => {
    try {
      return { model: (await chat.routeResolve({ api_type, logical_model, requirements, disable: {}, policy: policy(localOnly) })).selected_exact_model ?? logical_model };
    } catch (e) {
      const failed = aiccModelError(logical_model, e);
      // not to be reached is not the same as not there
      if (failed.kind === "transient") throw new EditError("model_call", failed.message, { model: logical_model, code: failed.code }, true);
      return { why: failed.message };
    }
  };
  const [score, audio] = await Promise.all([ask("llm", COMPOSE, { json_schema: true }), ask(MUSIC, MUSIC, {})]);
  return { score, audio };
}

/** One order for a score. A lost answer is asked for again under the same key, which AICC knows: the model works, and
 * is paid, once. Whether the score is any good is for the caller to see. */
export async function composeScore(chat: Chat, r: ComposeRequest, over: (task: string) => Promise<boolean>, sleep: (ms: number) => Promise<void>): Promise<Composed & { usage: Asked["usage"] }> {
  const { system, user, schema } = composeRequest(r.brief);
  const request = {
    logical_model: COMPOSE,
    messages: [{ role: "system", content: [{ type: "text", text: system }] }, { role: "user", content: [{ type: "text", text: user }] }],
    response_format: { type: "json_schema", json_schema: { ...schema, strict: true } },
    requirements: { json_schema: true },
    policy: policy(r.localOnly),
    execution_mode: "immediate",
    idempotency_key: r.key,
  };
  const waiting = (message: string, task?: string) => new EditError("still_generating", `${COMPOSE}: ${message}; run this again to go on waiting`, { model: COMPOSE, task_id: task }, true);
  for (let lost = 0, asked = 0;; asked++) {
    let answer: Answer;
    try {
      answer = await chat.helperLlmChat(request);
    } catch (e) {
      const failed = aiccModelError(COMPOSE, e);
      const { code, data } = e as { code?: string; data?: { code?: string } | null };
      // an error AICC itself gave carries its code twice; a broken connection leaves open what became of the order
      if (code ? data?.code === code || failed.kind !== "transient" : failed.kind === "config") throw new EditError("generation_failed", failed.message, { model: COMPOSE, code: failed.code });
      if (++lost >= 4) throw waiting(`the answer did not arrive (${failed.message})`);
      await sleep(lost * 5000);
      continue;
    }
    if (answer.task_id) await r.onTask(answer.task_id);
    if (answer.status === "running") {
      if (asked >= 8 || !answer.task_id || !await over(answer.task_id)) throw waiting(`task ${answer.task_id} is still running`, answer.task_id);
      await sleep(1000);
      continue;
    }
    if (answer.status !== "succeeded") {
      const failed = aiccModelError(COMPOSE, answer.error);
      throw new EditError("generation_failed", failed.message, { model: COMPOSE, code: failed.code, task_id: answer.task_id });
    }
    const usage = usageOf(answer);
    return { text: textOf(answer), model: answer.route_trace?.final_model ?? COMPOSE, task_id: answer.task_id ?? "", usage, tokens: usage?.total_tokens ?? 0, ...(answer.cost ? { cost: answer.cost } : {}) };
  }
}

export async function connect(workspace: string): Promise<Zone> {
  const runtime = await initRuntime();
  const sdk = runtime.buckyos as typeof buckyos;
  const env = (name: string) => Deno.env.get(name)?.trim() ?? "";
  const chat = sdk.getAiccClient() as unknown as Chat;
  // counted and kept within a Goal's budget as every model call of these commands
  let call: ModelCall;
  const metered = new MeteredModel((request) => call(request));
  const aiws = sdk.getAiWorkspaceClient() as unknown as Zone["aiws"];
  const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
  return {
    workspace,
    aiws,
    workflow: sdk.getWorkflowClient() as unknown as Zone["workflow"],
    ask: async (q) => {
      call = () => askVision(chat, q);
      return await metered.ask({ model: VISION, system: q.system, user: "", schema: q.schema, traceId: q.traceId });
    },
    picturesPerAsk: (localOnly) => picturesPerAsk(chat, localOnly),
    make: (request) => make(runtime, request),
    musicWays: (localOnly) => musicWays(chat, localOnly),
    compose: async (request) => {
      let made: Composed;
      call = async () => {
        const done = await composeScore(chat, request, async (task) => (await resumeAiccTask(runtime, task, WAIT_MS)).status !== "running", sleep);
        made = done;
        return done;
      };
      await metered.ask({ model: COMPOSE, system: "", user: "", schema: { name: "score", schema: null } });
      return made!;
    },
    keep: async (name, bytes, mime) => (await uploadNamed(runtime, bytes, name, { mime })).obj_id,
    read: async (file) => {
      const files = [{ entity_id: file.entity_id, object_id: file.object_id }];
      await aiws.call("asset.grant_use", { workspace_id: workspace, files });
      try {
        // deno-lint-ignore no-explicit-any
        return (await readResource({ kind: "named_object", obj_id: file.object_id }, (ndm_proxy as any).createNdmProxyClient())).bytes;
      } finally {
        await aiws.call("asset.release_use", { workspace_id: workspace, object_ids: [file.object_id] }).catch(() => undefined);
      }
    },
    now: Date.now,
    id: (prefix) => prefix + crypto.randomUUID().replaceAll("-", "").slice(0, 16),
    sleep,
    say: (line) => console.error(`${PROGRESS}${JSON.stringify({ agent_tool_progress: "1", kind: "video_edit", message: line })}`),
    me: { agent: env("OPENDAN_AGENT_DID") || runtime.userId, session: env("OPENDAN_SESSION_ID") || `cli-${runtime.userId}` },
  };
}

const WAIT_MS = 20 * 60_000;

/** A piece of footage as a model takes it: a keyframe, or a clip whose own sound is heard only when that was allowed
 * (the piece then has some). */
function condition(ref: MakeRequest["refs"][number], i: number): VideoCondition {
  const resource = { kind: "named_object" as const, obj_id: ref.obj_id };
  if (ref.as === "clip") return { type: "reference_video", id: `ref${i + 1}`, resource } as VideoCondition;
  const position = ref.as === "first_frame" ? "start" : "end";
  return { type: "keyframe", id: position === "start" ? "first" : "last", position, resource } as VideoCondition;
}

/** A clip or a track from a model, through the Zone's own routes and the owner's account rules. */
async function make(runtime: Awaited<ReturnType<typeof initRuntime>>, r: MakeRequest): Promise<MadeFile> {
  const method = r.kind === "video" ? "video.generate" : MUSIC;
  // deno-lint-ignore no-explicit-any
  const ndm = (ndm_proxy as any).createNdmProxyClient();
  const failed = (message: string, details?: unknown) => new EditError("generation_failed", message, details);
  let call;
  let key = r.key;
  try {
    if (r.task) {
      const before = await resumeAiccTask(runtime, r.task, WAIT_MS);
      if (before.status === "running") throw new EditError("still_generating", `${method} task ${r.task} is still running; run this again to go on waiting`, { task_id: r.task }, true);
      if (before.status === "succeeded") call = before;
      // it failed there: the same key would only give the same failure back
      else key = `${r.key}:after:${r.task}`;
    }
    if (!call) {
      const duration_seconds = Math.ceil(r.duration_ms / 1000);
      const request = r.kind === "music"
        ? { prompt: r.prompt, duration_seconds, instrumental: r.instrumental ?? true }
        : { prompt: r.prompt, conditions: r.refs.map(condition), output: { duration_seconds, ...(r.aspect ? { aspect_ratio: r.aspect } : {}) } };
      call = await callAicc(runtime, { method, model: method, request, idempotencyKey: key, waitTimeoutMs: WAIT_MS, ...(r.localOnly ? { localOnly: true } : {}) } as Parameters<typeof callAicc>[1]);
    }
  } catch (e) {
    if (e instanceof EditError) throw e;
    // still running there: known by its task, so that the next run waits for it and does not order it again
    if (e instanceof AiccWaitTimeout) {
      await r.onTask(e.taskId);
      throw new EditError("still_generating", `${method} task ${e.taskId} is still running; run this again to go on waiting`, { task_id: e.taskId }, true);
    }
    const why = aiccModelError(method, e);
    throw new EditError(why.kind === "config" ? "cannot_generate" : "generation_failed", why.message, { code: why.code }, why.kind === "transient");
  }
  await r.onTask(call.taskId);
  if (call.status === "failed" || !call.summary) throw failed(describeFailure(call), { task_id: call.taskId });
  const artifact = pickArtifact(call.summary, r.kind === "video" ? "video" : "audio");
  if (!artifact) throw failed("the model returned no file", { task_id: call.taskId });
  const saved = await deliverArtifact(runtime, call.summary, artifact, ndm, { tool: "video_edit", defaultMime: r.kind === "video" ? "video/mp4" : "audio/mpeg" });
  const trace = (call.summary as { route_trace?: { final_model?: string }; exact_model?: string });
  return { obj_id: saved.obj_id, task_id: call.taskId, model: trace.route_trace?.final_model ?? trace.exact_model ?? method };
}
