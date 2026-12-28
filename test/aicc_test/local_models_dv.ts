// Local models DV (notepads/local-model-runtime-todo.md §8, "本机 Zone DV"; design/aicc/local_models.md).
//
// Drives a real Zone step by step, as the admin (devtest by default):
//
//   deno run -A --unsafely-ignore-certificate-errors local_models_dv.ts <command> [args]
//
// Commands:
//   status                         hardware.get, engine.list, catalog.list, model.list and the `local` models in AICC
//   inspect <app did>              apps.inspect by identifier: trust, size, blockers, warnings, status.model
//   install <app did>              apps.inspect + apps.submit, then follows apps.install.status to the end
//   follow <task id>               follows an install task again (after a restart)
//   provider [name]                AICC's provider.list entry for the instance (default local)
//   config get <key> | list <key> | set <key> <value>   system-config as the admin (set uses the sudo grant)
//   user-create <user> <pw> | user-delete <user>   a normal account (sudo) for the pricing check
//   as <user> <pw> chat <exact model> | as <user> <pw> <aicc method> [json]   the same with that user's session
//   aicc <method> [json] [--sudo]  an AICC management call as the admin (price.*, credit.*)
//   chat <logical model> [opts]    helper.llm_chat through AICC; opts: --local-only, --max <tokens>, --text <prompt>
//   options <driver> <catalog id>  deploy.options for a catalog model (engine × variant × node, the recommended one)
//   prepare <app did> <engine>     deploy.prepare: the engine to use once the model App is installed
//   set <app id> <json>            model.set { app_id, ...json }
//   load <app id> | unload <app id>
//   device <node> <json>           device.set { node_id, ...json }
//   engine <node> <json>           engine.select { node_id, ...json }
//   uninstall <app instance id> [retain|delete]    apps.uninstall { selector, data_disposition: "delete" }
//   watch <seconds>                model.list every 2 s: state, node, reservations, measured memory, waiting
//
// Environment: BUCKYOS_TEST_ZONE_HOST etc. as in test_helpers/buckyos_client.ts; LM_DV_DIR (optional) records
// every request and response as JSON.

import { initTestRuntime } from "../test_helpers/buckyos_client.ts";

type Rpc = { call(method: string, params: Record<string, unknown>, options?: { sessionToken: string }): Promise<unknown> };

const DIR = Deno.env.get("LM_DV_DIR")?.trim();
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
const show = (value: unknown) => JSON.stringify(value, null, 2);

async function record(name: string, value: unknown) {
  if (!DIR) return;
  await Deno.mkdir(DIR, { recursive: true });
  const stamp = new Date().toISOString().replaceAll(":", "-");
  await Deno.writeTextFile(`${DIR}/${stamp}-${name}.json`, show(value));
}

async function call(rpc: Rpc, method: string, params: Record<string, unknown>, sessionToken?: string) {
  const started = Date.now();
  try {
    const result = await rpc.call(method, params, sessionToken ? { sessionToken } : undefined);
    await record(method, { params, result, ms: Date.now() - started });
    return result;
  } catch (error) {
    await record(`${method}-error`, { params, error: String(error), ms: Date.now() - started });
    throw error;
  }
}

const { buckyos, userId } = await initTestRuntime();
const lm = buckyos.getServiceRpcClient("local-models") as unknown as Rpc;
const cp = buckyos.getServiceRpcClient("control-panel") as unknown as Rpc;
const aicc = buckyos.getServiceRpcClient("aicc") as unknown as Rpc;
const tasks = buckyos.getServiceRpcClient("task-manager") as unknown as Rpc;

const [command, ...args] = Deno.args;

// Changing what is installed needs the admin's sudo grant (the Desktop password box). The DV Zone's admin is
// devtest / bucky2025 (kernel/buckyos-api/src/test_config.rs); override with BUCKYOS_TEST_ADMIN_USER / _PASSWORD.
async function sudoToken(): Promise<string> {
  const user = Deno.env.get("BUCKYOS_TEST_ADMIN_USER") ?? "devtest";
  const password = Deno.env.get("BUCKYOS_TEST_ADMIN_PASSWORD") ?? "bucky2025";
  const nonce = Date.now();
  // deno-lint-ignore no-explicit-any
  const sdk = buckyos as any;
  const cfg = sdk.getBuckyOSConfig?.();
  const url = `${cfg?.defaultProtocol ?? "https://"}${cfg?.zoneHost}/kapi/verify-hub`;
  const rpc = new sdk.kRPCClient(url, null, nonce);
  const res = await rpc.call("sudo_by_password", {
    username: user,
    password: sdk.hashPassword(user, password, nonce),
    target: { kind: "system", service_id: "control-panel" },
    login_nonce: nonce,
  });
  if (typeof res?.session_token !== "string") throw new Error("sudo_by_password returned no session token");
  return res.session_token;
}

// deno-lint-ignore no-explicit-any
type Any = any;

function modelLine(m: Any): string {
  const reservations = (m.reservations ?? []).map((r: Any) => `${r.pool}:${r.mb}`).join(",");
  const waiting = m.waiting ? ` waiting(${JSON.stringify(m.waiting)})` : "";
  return `${m.app_id} served=${m.served_name} state=${m.state}${m.reason ? ` reason=${m.reason}` : ""} node=${m.node_id ?? "-"} backend=${m.backend ?? "-"} need=${m.need_mb} measured=${m.measured_mb ?? "-"} res=[${reservations}] in_flight=${m.in_flight ?? 0} last_used=${m.last_used_at ?? "-"}${waiting}`;
}

async function localAiccModels(): Promise<string[]> {
  const listed = await call(aicc, "models.list", {}) as Any;
  const exact = (listed?.models ?? []).map((m: Any) => m.exact_model ?? m.id).filter((id: string) => typeof id === "string" && id.endsWith("@local"));
  return exact.sort();
}

async function status() {
  const nodes = await call(lm, "hardware.get", {}) as Any;
  console.log("== hardware.get\n" + show(nodes));
  console.log("== engine.list\n" + show(await call(lm, "engine.list", {})));
  const catalog = await call(lm, "catalog.list", {}) as Any;
  console.log(`== catalog.list (generation ${catalog.feed_generation})`);
  for (const item of catalog.items ?? []) {
    console.log(`  ${item.app_did} ${item.catalog?.id}/${item.variant} ${(item.size_bytes / 2 ** 30).toFixed(2)} GiB license=${item.license?.name} origin=${item.origin} installed=${JSON.stringify(item.installed_app_instances)} fits=${JSON.stringify(item.fits)}`);
  }
  const models = await call(lm, "model.list", {}) as Any;
  console.log("== model.list");
  for (const m of models.models ?? models.items ?? []) console.log("  " + modelLine(m));
  console.log("== AICC local models\n  " + (await localAiccModels()).join("\n  "));
}

async function inspect(did: string) {
  const result = await call(cp, "apps.inspect", { source: { kind: "identifier", identifier: did } }) as Any;
  const summary = {
    app: result.app ?? result.app_doc?.name,
    trust: result.trust,
    size: result.size,
    blockers: result.blockers,
    warnings: result.status?.warnings,
    target_issues: result.status?.target_issues,
    model: result.status?.model,
    landing: result.landing,
    actor: result.actor,
  };
  console.log(show(summary));
  return result;
}

async function install(did: string) {
  const inspected = await inspect(did);
  const plan = inspected.plan ?? inspected.install_plan;
  if (!plan?.plan_fingerprint) throw new Error(`no plan in apps.inspect: ${Object.keys(inspected)}`);
  const submitted = await call(cp, "apps.submit", {
    source: { kind: "identifier", identifier: did },
    plan,
    approved_plan_fingerprint: plan.plan_fingerprint,
    idempotency_key: `lm-dv-${Date.now()}`,
  }, await sudoToken()) as Any;
  console.log("submitted " + show(submitted));
  if (submitted.task_id) await follow(submitted.task_id);
}

/** Follows an install task (`apps.install.status`) to its end, printing each change. */
async function follow(taskId: string) {
  const started = Date.now();
  let last = "";
  for (;;) {
    const st = await call(cp, "apps.install.status", { task_id: taskId }) as Any;
    const line = `${Math.round((Date.now() - started) / 1000)}s ${st.task_phase} ${st.task_outcome ?? ""} ${(st.completed_stages ?? []).slice(-1).join("")} ${st.progress?.message ?? ""}`;
    if (line.replace(/^\d+s /, "") !== last) {
      console.log(line);
      last = line.replace(/^\d+s /, "");
    }
    if (st.task_phase === "Terminal") {
      console.log(show({ task_outcome: st.task_outcome, commit_point: st.commit_point, result: st.result, readiness: st.readiness, progress: st.progress }));
      return;
    }
    await sleep(2000);
  }
}

function text(message: Any): string {
  const content = message?.content ?? message?.message?.content ?? [];
  if (typeof content === "string") return content;
  return content.map((c: Any) => c.text ?? "").join("");
}

async function awaitTask(externalTaskId: string): Promise<Any> {
  const deadline = Date.now() + 15 * 60_000;
  let id: number | undefined;
  while (Date.now() < deadline && id === undefined) {
    const raw = await tasks.call("list_tasks", { app_id: "control-panel", task_type: "aicc.compute", source_user_id: userId, source_app_id: "control-panel" }) as Any;
    const list = raw?.tasks ?? raw ?? [];
    id = list.find((t: Any) => t.data?.request?.external_task_id === externalTaskId)?.id;
    if (id === undefined) await sleep(1000);
  }
  if (id === undefined) throw new Error(`AICC task not found: ${externalTaskId}`);
  while (Date.now() < deadline) {
    const raw = await tasks.call("get_task", { id }) as Any;
    const task = raw?.task ?? raw;
    if (task.status === "Completed") return task.data?.result?.output;
    if (["Failed", "Canceled"].includes(task.status)) throw new Error(`task ${id} ${task.status}: ${JSON.stringify(task.data?.error ?? task.message)}`);
    await sleep(1000);
  }
  throw new Error(`AICC task timed out: ${externalTaskId}`);
}

async function chat(logical: string, opts: string[]) {
  const localOnly = opts.includes("--local-only");
  const maxAt = opts.indexOf("--max");
  const textAt = opts.indexOf("--text");
  const prompt = textAt >= 0 ? opts[textAt + 1] : "Reply with exactly: local-ok";
  const exact = logical.includes("@");
  const request: Record<string, unknown> = {
    ...(exact ? { exact_model: logical } : { logical_model: logical, requirements: {} }),
    messages: [{ role: "user", content: [{ type: "text", text: prompt }] }],
    temperature: 0,
    max_output_tokens: maxAt >= 0 ? Number(opts[maxAt + 1]) : 64,
    idempotency_key: `lm-dv-${Date.now()}`,
    ...(localOnly ? { policy: { local_only: true } } : {}),
  };
  const started = Date.now();
  let response: Any;
  try {
    response = await call(aicc, exact ? "chat.completions.create" : "helper.llm_chat", request);
  } catch (error) {
    console.log(`ERROR after ${Date.now() - started} ms: ${error}`);
    return;
  }
  let message = response?.message;
  if (response?.status === "failed") {
    console.log(`FAILED after ${Date.now() - started} ms: ${show(response.result ?? response)}`);
    return;
  }
  if (!message && response?.task_id) message = await awaitTask(response.task_id);
  const served = response?.route_trace?.final_model ?? response?.result?.route_trace?.final_model;
  console.log(`OK ${Date.now() - started} ms model=${served ?? "?"} finish=${response?.finish_reason ?? "?"} usage=${JSON.stringify(response?.usage ?? {})} text=${JSON.stringify(text(message)).slice(0, 400)}`);
  await record("chat-result", { response, message });
}

async function watch(seconds: number) {
  const until = Date.now() + seconds * 1000;
  let last = "";
  while (Date.now() < until) {
    const models = await lm.call("model.list", {}) as Any;
    const lines = (models.models ?? models.items ?? []).map(modelLine).join("\n  ");
    if (lines !== last) {
      console.log(`${new Date().toISOString()}\n  ${lines}`);
      last = lines;
    }
    await sleep(2000);
  }
}

switch (command) {
  case "user-create": {
    // A normal (restricted) account for the pricing check (Q8). The stored hash is hashPassword(user, pw) with no nonce.
    // deno-lint-ignore no-explicit-any
    const sdk = buckyos as any;
    console.log(show(await call(cp, "user.create", {
      user_id: args[0],
      password_hash: sdk.hashPassword(args[0], args[1]),
      user_type: "user",
    }, await sudoToken())));
    break;
  }
  case "user-delete": {
    console.log(show(await call(cp, "user.delete", { user_id: args[0] }, await sudoToken())));
    break;
  }
  case "as": {
    // as <user> <password> chat <exact model>: the same request with that user's own session (policy and prices apply).
    // deno-lint-ignore no-explicit-any
    const sdk = buckyos as any;
    const cfg = sdk.getBuckyOSConfig?.();
    const base = `${cfg?.defaultProtocol ?? "https://"}${cfg?.zoneHost}`;
    const nonce = Date.now();
    const login = await new sdk.kRPCClient(`${base}/kapi/control-panel`, null, nonce).call("auth.login", {
      username: args[0],
      password: sdk.hashPassword(args[0], args[1], nonce),
      appid: "control-panel",
      target: { kind: "system", service_id: "control-panel" },
      login_nonce: nonce,
    });
    const userAicc = new sdk.kRPCClient(`${base}/kapi/aicc`, login.session_token) as Rpc;
    if (args[2] === "chat") {
      const started = Date.now();
      try {
        const r = await call(userAicc, "chat.completions.create", {
          exact_model: args[3],
          messages: [{ role: "user", content: [{ type: "text", text: "Reply with exactly: local-ok" }] }],
          max_output_tokens: 16,
          idempotency_key: `lm-dv-${Date.now()}`,
        }) as Any;
        console.log(`as ${args[0]}: ${r?.status} ${Date.now() - started} ms ${JSON.stringify(r?.usage ?? {})} ${r?.error?.code ?? ""} ${r?.error?.message ?? ""}`);
      } catch (e) {
        console.log(`as ${args[0]}: ERROR ${e}`);
      }
    } else {
      console.log(show(await call(userAicc, args[2], JSON.parse(args[3] ?? "{}"))));
    }
    break;
  }
  case "aicc": {
    // aicc <method> [json] [--sudo]: an AICC management call as the admin (price.get, price.update, credit.*).
    const sudo = args.includes("--sudo");
    console.log(show(await call(aicc, args[0], JSON.parse(args[1] && args[1] !== "--sudo" ? args[1] : "{}"), sudo ? await sudoToken() : undefined)));
    break;
  }
  case "config": {
    // System-config read/write as the admin (a write uses the sudo grant), e.g. to stop a system service.
    const sc = buckyos.getServiceRpcClient("system_config") as unknown as Rpc;
    if (args[0] === "get") {
      const got = await call(sc, "sys_config_get", { key: args[1] }) as Any;
      console.log(typeof got?.value === "string" ? got.value : show(got));
    } else if (args[0] === "list") {
      console.log(show(await call(sc, "sys_config_list", { key: args[1] })));
    } else if (args[0] === "set") {
      console.log(show(await call(sc, "sys_config_set", { key: args[1], value: args[2] }, await sudoToken())));
    } else {
      throw new Error("config get <key> | config list <key> | config set <key> <value>");
    }
    break;
  }
  case "provider": {
    // AICC's own view of the `local` instance: health, last error, how many models it has.
    const list = await call(aicc, "provider.list", {}) as Any;
    const entry = (list?.providers ?? []).find((p: Any) => p.provider_instance_name === (args[0] ?? "local"));
    console.log(show(entry ?? list));
    break;
  }
  case "status":
    await status();
    break;
  case "inspect":
    await inspect(args[0]);
    break;
  case "install":
    await install(args[0]);
    break;
  case "follow":
    await follow(args[0]);
    break;
  case "chat":
    await chat(args[0], args.slice(1));
    break;
  case "set":
    console.log(show(await call(lm, "model.set", { app_id: args[0], ...JSON.parse(args[1]) })));
    break;
  case "options":
    console.log(show(await call(lm, "deploy.options", { catalog: { driver: args[0], id: args[1] } })));
    break;
  case "prepare":
    console.log(show(await call(lm, "deploy.prepare", { app_did: args[0], engine: args[1] })));
    break;
  case "load":
  case "unload":
    console.log(show(await call(lm, `model.${command}`, { app_id: args[0] })));
    break;
  case "device":
    console.log(show(await call(lm, "device.set", { node_id: args[0], ...JSON.parse(args[1]) })));
    break;
  case "engine":
    console.log(show(await call(lm, "engine.select", { node_id: args[0], ...JSON.parse(args[1]) })));
    break;
  case "uninstall":
    // App management offers retain or delete; the model page always sends delete.
    const started = await call(cp, "apps.uninstall", { selector: args[0], data_disposition: args[1] ?? "delete", idempotency_key: `lm-dv-${Date.now()}` }, await sudoToken()) as Any;
    // `apps.install.status` reads install tasks only; check the result with `status`.
    console.log(show(started));
    break;
  case "watch":
    await watch(Number(args[0] ?? 60));
    break;
  default:
    console.log("commands: status | inspect <did> | install <did> | chat <model> [--local-only] [--max n] [--text t] | set <app_id> <json> | load|unload <app_id> | device <node> <json> | engine <node> <json> | uninstall <app instance id> [retain|delete] | watch <s>");
}
