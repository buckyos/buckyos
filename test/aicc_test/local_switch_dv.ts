// The engine switch check of local models (notepads/local-model-phase2-todo.md §8, Apple Silicon, "切换验证"):
// one caller, through AICC, with `qwen3.5-4b@local`. It names no engine and is run unchanged on the GGUF variant
// (llama.cpp), on the MLX variant (mlx-serve) and on the GGUF variant again; nothing in AICC's configuration changes
// in between.
//
//   deno run -A --unsafely-ignore-certificate-errors local_switch_dv.ts [label]
//
// Checks: an answer without thinking (`:reasoning-none`), thinking on the bare model, the stream execution mode, a
// tool call, JSON Schema output and an image. Prints one line per check and the backend local-models reports.
// Environment: as local_models_dv.ts (BUCKYOS_TEST_ZONE_HOST etc.); LM_SWITCH_MODEL overrides the logical id.

import { initTestRuntime } from "../test_helpers/buckyos_client.ts";

// deno-lint-ignore no-explicit-any
type Any = any;
type Rpc = { call(method: string, params: Record<string, unknown>): Promise<unknown> };

const MODEL = Deno.env.get("LM_SWITCH_MODEL") ?? "qwen3.5-4b";
const LABEL = Deno.args[0] ?? "run";
// 64×64, one red (220, 20, 20).
const RED_PNG =
  "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAIAAAAlC+aJAAAAT0lEQVR42u3PQQkAAAgEsAtx/ZMZxgi+hcEKLNO+FgEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQGBywKqxUDxqh7TUQAAAABJRU5ErkJggg==";

const { buckyos, userId } = await initTestRuntime();
const aicc = buckyos.getServiceRpcClient("aicc") as unknown as Rpc;
const lm = buckyos.getServiceRpcClient("local-models") as unknown as Rpc;
const tasks = buckyos.getServiceRpcClient("task-manager") as unknown as Rpc;
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const blocks = (message: Any): Any[] => (Array.isArray(message?.content) ? message.content : []);
const text = (message: Any) => blocks(message).filter((b) => b.type === "text").map((b) => b.text).join("");
const thinking = (message: Any) => blocks(message).filter((b) => b.type === "thinking").map((b) => b.text ?? b.summary ?? "").join("");

// A `running` answer (the stream mode) ends in task-manager: the task's `result.output` (as local_models_dv.ts).
async function finalMessage(response: Any): Promise<Any> {
  if (response?.message || !response?.task_id) return response;
  const deadline = Date.now() + 15 * 60_000;
  let id: number | undefined;
  while (Date.now() < deadline && id === undefined) {
    const raw = await tasks.call("list_tasks", { app_id: "control-panel", task_type: "aicc.compute", source_user_id: userId, source_app_id: "control-panel" }) as Any;
    id = (raw?.tasks ?? raw ?? []).find((t: Any) => t.data?.request?.external_task_id === response.task_id)?.id;
    if (id === undefined) await sleep(500);
  }
  if (id === undefined) throw new Error(`AICC task not found: ${response.task_id}`);
  while (Date.now() < deadline) {
    const raw = await tasks.call("get_task", { id }) as Any;
    const task = raw?.task ?? raw;
    if (task.status === "Completed") {
      const output = task.data?.result?.output;
      return output?.message ? output : { message: output };
    }
    if (["Failed", "Canceled"].includes(task.status)) throw new Error(`task ${id} ${task.status}: ${JSON.stringify(task.data?.error ?? task.message)}`);
    await sleep(500);
  }
  throw new Error(`AICC task timed out: ${response.task_id}`);
}

async function chat(variant: string, request: Record<string, unknown>) {
  const exact = `${MODEL}${variant}@local`;
  const started = Date.now();
  const response = await aicc.call("chat.completions.create", {
    exact_model: exact,
    temperature: 0,
    max_output_tokens: 1024,
    idempotency_key: `lm-switch-${LABEL}-${crypto.randomUUID()}`,
    ...request,
  }) as Any;
  if (response?.status === "failed") throw new Error(JSON.stringify(response.result ?? response));
  const result = await finalMessage(response);
  return { result, message: result?.message, ms: Date.now() - started, status: response?.status };
}

const user = (...content: Any[]) => [{ role: "user", content }];
const checks: [string, () => Promise<string>][] = [
  ["no thinking", async () => {
    const r = await chat(":reasoning-none", { messages: user({ type: "text", text: "Reply with exactly: local-ok" }) });
    if (!text(r.message).includes("local-ok")) throw new Error(`text ${JSON.stringify(text(r.message))}`);
    if (thinking(r.message)) throw new Error("thinking came back");
    return `${r.ms} ms, ${JSON.stringify(r.result?.usage ?? {})}`;
  }],
  ["thinking", async () => {
    const r = await chat("", { messages: user({ type: "text", text: "What is 17 * 23? Answer with the number only." }) });
    if (!thinking(r.message)) throw new Error("no thinking block");
    if (!text(r.message).includes("391")) throw new Error(`text ${JSON.stringify(text(r.message))}`);
    return `${r.ms} ms, thinking ${thinking(r.message).length} chars`;
  }],
  ["stream", async () => {
    const r = await chat(":reasoning-none", {
      execution_mode: "stream",
      messages: user({ type: "text", text: "Count from one to five in words, separated by commas." }),
    });
    if (!/one.*two.*three.*four.*five/is.test(text(r.message))) throw new Error(`text ${JSON.stringify(text(r.message))}`);
    return `${r.ms} ms, status ${r.status}`;
  }],
  ["tool call", async () => {
    const r = await chat(":reasoning-none", {
      messages: user({ type: "text", text: "What is the weather in Paris? Use the tool." }),
      tools: [{
        type: "function",
        name: "get_weather",
        description: "Get the weather of a city.",
        args_json_schema: { type: "object", properties: { city: { type: "string" } }, required: ["city"], additionalProperties: false },
      }],
    });
    const call = blocks(r.message).find((b) => b.type === "tool_use");
    if (call?.name !== "get_weather" || !String(call?.args?.city ?? "").toLowerCase().includes("paris")) {
      throw new Error(`blocks ${JSON.stringify(blocks(r.message)).slice(0, 300)}`);
    }
    return `${r.ms} ms, args ${JSON.stringify(call.args)}, finish ${r.result?.finish_reason}`;
  }],
  ["json schema", async () => {
    const r = await chat(":reasoning-none", {
      messages: user({ type: "text", text: "Give the capital of France and its population in millions." }),
      response_format: {
        type: "json_schema",
        json_schema: {
          name: "city",
          schema: {
            type: "object",
            properties: { capital: { type: "string" }, population_millions: { type: "number" } },
            required: ["capital", "population_millions"],
            additionalProperties: false,
          },
        },
      },
    });
    const parsed = JSON.parse(text(r.message));
    if (!String(parsed.capital).toLowerCase().includes("paris") || typeof parsed.population_millions !== "number") {
      throw new Error(`json ${text(r.message)}`);
    }
    return `${r.ms} ms, ${text(r.message)}`;
  }],
  ["image", async () => {
    const r = await chat(":reasoning-none", {
      messages: user(
        { type: "text", text: "What color is this image? Answer with one word." },
        { type: "image", source: { kind: "base64", mime: "image/png", data_base64: RED_PNG } },
      ),
    });
    if (!text(r.message).toLowerCase().includes("red")) throw new Error(`text ${JSON.stringify(text(r.message))}`);
    return `${r.ms} ms, ${JSON.stringify(text(r.message))}`;
  }],
];

const listed = (await lm.call("model.list", {})) as Any;
const model = (listed?.models ?? []).find((m: Any) => m.served_name === MODEL || String(m.app_id).includes(MODEL.replace(".", "-")));
console.log(`== ${LABEL}: ${MODEL}@local, app ${model?.app_id ?? "?"} engine=${model?.settings?.engine ?? "?"} backend=${model?.backend ?? "-"} state=${model?.state ?? "?"}`);
let failed = 0;
for (const [name, run] of checks) {
  try {
    console.log(`ok   ${name.padEnd(12)} ${await run()}`);
  } catch (error) {
    failed += 1;
    console.log(`FAIL ${name.padEnd(12)} ${String(error).slice(0, 400)}`);
  }
}
const after = (await lm.call("model.list", {})) as Any;
const now = (after?.models ?? []).find((m: Any) => m.app_id === model?.app_id);
console.log(`== ${LABEL}: ${checks.length - failed}/${checks.length}; backend=${now?.backend ?? "-"} need=${now?.need_mb ?? "-"} measured=${now?.measured_mb ?? "-"}`);
Deno.exit(failed ? 1 : 0);
