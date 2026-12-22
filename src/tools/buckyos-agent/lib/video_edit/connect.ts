// The real Zone behind `video_edit`: the session's own SDK clients.

import { buckyos, ndm_proxy } from "buckyos";
import { AiccWaitTimeout, callAicc, describeFailure, resumeAiccTask } from "../aicc.ts";
import { deliverArtifact, pickArtifact } from "../io.ts";
import type { VideoCondition } from "../video.ts";
import { aiccModelError, MeteredModel } from "../model.ts";
import { initRuntime } from "../runtime.ts";
import { VISION } from "./look.ts";
import { type Asked, EditError, type MadeFile, type MakeRequest, type Question, type Zone } from "./zone.ts";

const PROGRESS = "__BUCKYOS_AGENT_PROGRESS__";

interface Chat {
  routeResolve(request: Record<string, unknown>): Promise<{ input_limits?: Record<string, number> }>;
  helperLlmChat(request: Record<string, unknown>): Promise<{
    status: string;
    message?: { content: { type: string; text?: string }[] };
    usage?: { input_tokens?: number; output_tokens?: number; total_tokens?: number };
    route_trace?: { final_model?: string };
    error?: unknown;
    task_id?: string;
  }>;
}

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
  const text = (response.message?.content ?? []).flatMap((p) => (p.type === "text" && typeof p.text === "string" ? [p.text] : [])).join("");
  const { input_tokens = 0, output_tokens = 0, total_tokens } = response.usage ?? {};
  return { text, model: response.route_trace?.final_model ?? VISION, usage: response.usage ? { input_tokens, output_tokens, total_tokens: total_tokens ?? input_tokens + output_tokens } : null };
}

export async function connect(workspace: string): Promise<Zone> {
  const runtime = await initRuntime();
  const sdk = runtime.buckyos as typeof buckyos;
  const env = (name: string) => Deno.env.get(name)?.trim() ?? "";
  const chat = sdk.getAiccClient() as unknown as Chat;
  let question: Question | undefined;
  // counted and kept within a Goal's budget as every model call of these commands
  const metered = new MeteredModel(async () => {
    const a = await askVision(chat, question!);
    return { text: a.text, model: a.model, usage: a.usage };
  });
  return {
    workspace,
    aiws: sdk.getAiWorkspaceClient() as unknown as Zone["aiws"],
    workflow: sdk.getWorkflowClient() as unknown as Zone["workflow"],
    ask: async (q) => {
      question = q;
      return await metered.ask({ model: VISION, system: q.system, user: "", schema: q.schema, traceId: q.traceId });
    },
    picturesPerAsk: (localOnly) => picturesPerAsk(chat, localOnly),
    make: (request) => make(runtime, request),
    now: Date.now,
    id: (prefix) => prefix + crypto.randomUUID().replaceAll("-", "").slice(0, 16),
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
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
  const method = r.kind === "video" ? "video.generate" : "audio.music";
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
