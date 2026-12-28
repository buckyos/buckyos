import { readFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  parseToml,
  tomlBoolean,
  tomlNumber,
  tomlString,
} from "../../jarvis_media_dv/config.ts";
import {
  callChatCompletions,
  callInference,
  callImagesGenerate,
  callLlmChatHelper,
  loginGateway,
  loginRefreshingSudoSystemConfig,
  loginSudoToken,
  type GatewaySession,
  type RpcClient,
} from "./gateway.ts";
import { buildExactRequest, assertResponseShape } from "./payloads.ts";
import { runPreflight } from "./preflight.ts";
import { withAiccSettingsOverride, withMockSettings } from "./settings_transaction.ts";
import { configValue } from "./mock_settings.ts";
import { ProviderScheduler } from "./scheduler.ts";
import { buildFinancialReport } from "./finance.ts";
import { defectFromFailure, writeReport } from "./report.ts";
import type {
  AcceptanceReport,
  CaseReport,
  MatrixCell,
  ProviderInventory,
} from "./types.ts";
import { CANONICAL_API_TYPES, methodsForApiType } from "./canonical.ts";
import { buildStaticManifest } from "./cases.ts";
import { buildT1Coverage } from "./coverage.ts";
import { validateProviderBaseline } from "./manifest.ts";
import {
  assertExactOnlyIsUnmounted,
  assertRuntimeLogicalEntrypoint,
  buildRouteExposureRuntimeCells,
  loadLogicalEntrypointBaseline,
  loadRouteExposureContract,
  logicalDefinitionsFromModelsList,
  type RuntimeLogicalDefinition,
} from "./route_exposure.ts";
import { queryRouteTraces, queryUsageEvents } from "./usage_audit.ts";
import { inventoriesFromModelsList } from "./inventory.ts";
import { withMockQuotaTruth } from "./quota_transaction.ts";
import {
  ConfigFeedCli,
  createFeedWorkRoot,
  FeedPublisher,
  type FeedSourceFile,
  type PublishedSnapshot,
  type PublisherEntry,
  PRIMARY_TEST_TRUST,
  SECONDARY_TEST_TRUST,
  StaticFeedServer,
  tamperPublishedItem,
  testPublisherDid,
} from "./config_feed_fixture_service.ts";
import {
  buildDynamicCatalogItems,
  type FeedPhase,
  feedTestDisplayName,
  FEED_TEST_MOUNT_V1,
  FEED_TEST_MOUNT_V2,
  FEED_TEST_PROFILE_ID,
  FEED_TEST_RULES_ID,
  preinstalledOpenAiModelDriver,
} from "./config_feed_cases.ts";
import {
  checkNowUnchanged,
  controlPanelClient,
  ControlPanelFeedSettings,
  expectOutcome,
  expectSnapshotTaken,
  type FeedSettingsWriter,
  type FeedSourceSetting,
  isFromPublisher,
  isolateMetadataOverrides,
  LOCAL_METADATA_RELATIVE_DIR,
  LocalTestFileSettings,
  metadataFeedCheckNow,
  metadataFeedStatus,
  type MetadataItem,
  metadataItems,
  overrideSystemConfigMetadata,
  publisherStatus,
  requireItem,
  waitMetadataConverged,
} from "./config_feed_transaction.ts";

type Options = {
  configPath: string;
  gatewayUrl: string;
  sessionToken?: string;
  username?: string;
  password?: string;
  otherTenantSessionToken?: string;
  appId: string;
  mockBaseUrl: string;
  mockControlUrl: string;
  mockPort: number;
  startLocalMock: boolean;
  configAllowsMutation: boolean;
  cliAllowsMutation: boolean;
  reportDir: string;
  timeoutMs: number;
  globalConcurrency: number;
  providerConcurrency: number;
  providerMinIntervalMs: number;
  caseIds: string[];
  allowAiccRestart: boolean;
  restartViaDocker: boolean;
  /** `$BUCKYOS_ROOT` of the AICC node: local metadata overrides and `etc/config_feed/local.json`. */
  systemRoot: string;
  /** Where the test publisher and sources are registered. */
  configFeedSettings: "local_test" | "control_panel";
  configFeedBindHost: string;
  /** The host AICC uses to reach the static feed server. */
  configFeedPublicHost: string;
  /** A built `config-feed` binary; empty runs it with `cargo run` in `src/`. */
  configFeedBinary: string;
};

class SkipCase extends Error {
  constructor(message: string) {
    super(message);
    this.name = "SkipCase";
  }
}

type AiMethodResponse = {
  task_id: string;
  status: "succeeded" | "running" | "failed";
  result?: unknown;
  event_ref?: string;
};

function compactFailure(value: unknown, depth = 0): Record<string, unknown> | undefined {
  if (!value || typeof value !== "object" || depth > 4) return undefined;
  const object = value as Record<string, unknown>;
  const summary: Record<string, unknown> = {};
  for (const key of ["code", "type", "message"] as const) {
    const field = object[key];
    if (typeof field === "string") summary[key] = field.slice(0, 500);
    else if (typeof field === "number") summary[key] = field;
  }
  if (Object.keys(summary).length > 0) return summary;
  for (const key of ["error", "result", "cause"] as const) {
    const nested = compactFailure(object[key], depth + 1);
    if (nested) return nested;
  }
  return undefined;
}

function failedResponseDiagnostic(response: AiMethodResponse): string {
  return JSON.stringify({
    status: response.status,
    task_id: response.task_id,
    event_ref: response.event_ref,
    error: compactFailure(response.result),
  });
}

const here = dirname(fileURLToPath(import.meta.url));

function env(name: string): string | undefined {
  const value = Deno.env.get(name)?.trim();
  return value || undefined;
}

function configFeedSettingsMode(value: string | undefined): Options["configFeedSettings"] {
  if (value === undefined || value === "local_test") return "local_test";
  if (value === "control_panel") return "control_panel";
  throw new Error(`fixtures.config_feed_settings must be local_test or control_panel, got ${value}`);
}

function requiredArg(args: string[], index: number, name: string): string {
  const value = args[index + 1]?.trim();
  if (!value || value.startsWith("--")) throw new Error(`${name} requires a value`);
  return value;
}

async function options(args: string[]): Promise<Options> {
  let configPath = "aicc_acceptance.local.toml";
  for (let index = 0; index < args.length; index += 1) {
    if (args[index] === "--config") configPath = requiredArg(args, index, "--config");
  }
  let config: ReturnType<typeof parseToml> = {};
  try {
    config = parseToml(await Deno.readTextFile(configPath));
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  const parsed: Options = {
    configPath,
    gatewayUrl: tomlString(config, "gateway.url") ?? env("BUCKYOS_TEST_GATEWAY_URL") ?? "",
    sessionToken: tomlString(config, "auth.session_token") ?? env("BUCKYOS_APPCLIENT_SESSION_TOKEN"),
    username: tomlString(config, "auth.username") ?? env("BUCKYOS_TEST_USERNAME"),
    password: tomlString(config, "auth.password") ?? env("BUCKYOS_TEST_PASSWORD"),
    otherTenantSessionToken: tomlString(config, "auth.other_tenant_session_token") ??
      env("BUCKYOS_TEST_OTHER_TENANT_SESSION_TOKEN"),
    appId: tomlString(config, "auth.app_id") ?? env("BUCKYOS_TEST_APP_ID") ?? "aicc-tests",
    mockPort: tomlNumber(config, "mock.port") ?? 18080,
    mockBaseUrl: tomlString(config, "mock.base_url") ?? "",
    mockControlUrl: tomlString(config, "mock.control_url") ?? "",
    startLocalMock: tomlBoolean(config, "mock.start_local") ?? false,
    configAllowsMutation: tomlBoolean(config, "mock.allow_config_mutation") ?? false,
    cliAllowsMutation: false,
    reportDir: tomlString(config, "runner.report_dir") ?? "reports/acceptance",
    timeoutMs: tomlNumber(config, "runner.timeout_ms") ?? 120_000,
    globalConcurrency: tomlNumber(config, "runner.global_concurrency") ?? 8,
    providerConcurrency: tomlNumber(config, "runner.provider_concurrency") ?? 2,
    providerMinIntervalMs: tomlNumber(config, "runner.provider_min_interval_ms") ?? 50,
    caseIds: [],
    allowAiccRestart: tomlBoolean(config, "runner.allow_aicc_restart") ?? false,
    restartViaDocker: tomlBoolean(config, "runner.restart_via_docker") ?? false,
    systemRoot: tomlString(config, "fixtures.system_root") ?? env("AICC_SYSTEM_ROOT") ?? "/opt/buckyos",
    configFeedSettings: configFeedSettingsMode(
      tomlString(config, "fixtures.config_feed_settings") ?? env("AICC_CONFIG_FEED_SETTINGS"),
    ),
    configFeedBindHost: tomlString(config, "fixtures.config_feed_bind_host") ??
      env("AICC_CONFIG_FEED_BIND_HOST") ?? "127.0.0.1",
    configFeedPublicHost: tomlString(config, "fixtures.config_feed_public_host") ??
      env("AICC_CONFIG_FEED_PUBLIC_HOST") ?? "",
    configFeedBinary: tomlString(config, "fixtures.config_feed_bin") ?? env("AICC_CONFIG_FEED_BIN") ?? "",
  };
  if (!parsed.configFeedPublicHost) parsed.configFeedPublicHost = parsed.configFeedBindHost;
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if (arg === "--") continue;
    if (arg === "--config") index += 1;
    else if (arg === "--gateway-url") parsed.gatewayUrl = requiredArg(args, index++, arg);
    else if (arg === "--session-token") parsed.sessionToken = requiredArg(args, index++, arg);
    else if (arg === "--username") parsed.username = requiredArg(args, index++, arg);
    else if (arg === "--password") parsed.password = requiredArg(args, index++, arg);
    else if (arg === "--mock-base-url") parsed.mockBaseUrl = requiredArg(args, index++, arg);
    else if (arg === "--mock-control-url") parsed.mockControlUrl = requiredArg(args, index++, arg);
    else if (arg === "--case") parsed.caseIds.push(requiredArg(args, index++, arg));
    else if (arg === "--start-local-mock") parsed.startLocalMock = true;
    else if (arg === "--allow-config-mutation") parsed.cliAllowsMutation = true;
    else if (arg === "--allow-aicc-restart") parsed.allowAiccRestart = true;
    else if (arg === "--report-dir") parsed.reportDir = requiredArg(args, index++, arg);
    else throw new Error(`unknown argument ${arg}`);
  }
  parsed.gatewayUrl = parsed.gatewayUrl.replace(/\/+$/, "");
  if (!parsed.gatewayUrl) throw new Error("gateway URL is required");
  if (!parsed.mockBaseUrl) parsed.mockBaseUrl = `http://127.0.0.1:${parsed.mockPort}`;
  parsed.mockBaseUrl = parsed.mockBaseUrl.replace(/\/+$/, "");
  if (!parsed.mockControlUrl) parsed.mockControlUrl = parsed.mockBaseUrl;
  parsed.mockControlUrl = parsed.mockControlUrl.replace(/\/+$/, "");
  if (!/^https?:\/\//.test(parsed.mockBaseUrl)) throw new Error("mock.base_url must be HTTP(S)");
  if (!/^https?:\/\//.test(parsed.mockControlUrl)) throw new Error("mock.control_url must be HTTP(S)");
  if (!parsed.configAllowsMutation || !parsed.cliAllowsMutation) {
    throw new Error(
      "T1 requires mock.allow_config_mutation=true and --allow-config-mutation; settings are backed up and restored",
    );
  }
  return parsed;
}

function wants(input: Pick<Options, "caseIds">, caseId: string): boolean {
  const isCurrentT1Case = buildStaticManifest().some((testCase) =>
    testCase.layer === "T1" && testCase.case_id === caseId
  ) || caseId.startsWith("t1.route.exposure.");
  return isCurrentT1Case && (input.caseIds.length === 0 || input.caseIds.includes(caseId));
}

async function waitHealth(baseUrl: string, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  let last = "not attempted";
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`${baseUrl}/__mock/health`);
      if (response.ok) return;
      last = `${response.status} ${await response.text()}`;
    } catch (error) {
      last = String(error);
    }
    await new Promise((resolvePromise) => setTimeout(resolvePromise, 200));
  }
  throw new Error(`mock provider is unreachable at ${baseUrl}: ${last}`);
}

async function recordExactProviderFailures(input: {
  session: GatewaySession;
  mockControlUrl: string;
  pathPrefix: string;
  scenario: "not_found" | "connection_failed";
  cell: MatrixCell;
  runId: string;
  caseId: string;
  attempts: number;
  timeoutMs: number;
}): Promise<void> {
  await setScenario(input.mockControlUrl, input.scenario, input.pathPrefix);
  for (let attempt = 0; attempt < input.attempts; attempt += 1) {
    const request = buildExactRequest({
      cell: { ...input.cell, case_id: `${input.caseId}.health.${attempt}` },
      runId: input.runId,
      fixtures: {},
    });
    let failed = false;
    try {
      const initial = await callChatCompletions(input.session.aicc, request) as AiMethodResponse;
      if (initial.status === "failed") failed = true;
      else await terminal(input.session, initial, Math.min(input.timeoutMs, 10_000));
    } catch {
      failed = true;
    }
    if (!failed) throw new Error(`${input.scenario} health probe unexpectedly succeeded`);
  }
}

async function restartAicc(session: GatewaySession, input: Options): Promise<string> {
  if (!input.allowAiccRestart) {
    throw new Error("AICC restart requires runner.allow_aicc_restart=true or --allow-aicc-restart");
  }
  const processCommand = (command: string, args: string[]) => new Deno.Command(
    input.restartViaDocker ? "docker" : command,
    {
      args: input.restartViaDocker
        ? ["run", "--rm", "--pid=host", "--privileged", "alpine:latest", command, ...args]
        : args,
      stdout: "piped",
      stderr: "piped",
    },
  ).output();
  const output = await processCommand("pgrep", ["-f", "/bin/aicc/aicc$"]);
  if (!output.success) throw new Error("cannot locate the supervised AICC process");
  const pids = new TextDecoder().decode(output.stdout).trim().split(/\s+/)
    .filter(Boolean).map(Number).filter((pid) => Number.isInteger(pid) && pid > 1);
  if (pids.length !== 1) throw new Error(`expected one supervised AICC process, found ${pids.length}`);
  const oldPid = pids[0];
  const inspected = await processCommand("cat", [`/proc/${oldPid}/cmdline`]);
  const command = new TextDecoder().decode(inspected.stdout).replace(/\0/g, " ").trim();
  if (!inspected.success || !command.endsWith("/bin/aicc/aicc")) {
    throw new Error(`refusing to restart unexpected PID ${oldPid}`);
  }
  if (input.restartViaDocker) {
    const killed = await processCommand("kill", ["-TERM", String(oldPid)]);
    if (!killed.success) {
      throw new Error(`configured Docker AICC restart failed: ${new TextDecoder().decode(killed.stderr).trim()}`);
    }
  } else {
    Deno.kill(oldPid, "SIGTERM");
  }
  const deadline = Date.now() + input.timeoutMs;
  let last = "restart not observed";
  while (Date.now() < deadline) {
    try {
      const current = await processCommand("pgrep", ["-f", "/bin/aicc/aicc$"]);
      const pid = Number(new TextDecoder().decode(current.stdout).trim());
      if (current.success && Number.isInteger(pid) && pid > 1 && pid !== oldPid) {
        await session.aicc.call("models.list", {});
        return `${oldPid}->${pid}`;
      }
      last = `current PID ${Number.isFinite(pid) ? pid : "missing"}`;
    } catch (error) {
      last = String(error);
    }
    await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
  }
  throw new Error(`AICC did not recover after supervised restart: ${last}`);
}

async function provisionSecondTenant(
  input: Options,
  runId: string,
): Promise<() => Promise<void>> {
  if (input.otherTenantSessionToken) return async () => {};
  if (!input.username || !input.password) {
    throw new Error("T1 second-tenant provisioning requires auth.username and auth.password");
  }
  const { buckyos } = await import("buckyos");
  const userId = `aicct1-${runId.slice(-8).toLowerCase()}`;
  const password = `Aicc-T1-${crypto.randomUUID()}!`;
  const sudoToken = await loginSudoToken({
    gatewayUrl: input.gatewayUrl,
    username: input.username,
    password: input.password,
    appId: input.appId,
  });
  const controlPanel = new buckyos.kRPCClient(
    `${input.gatewayUrl}/kapi/control-panel`,
    sudoToken,
  ) as RpcClient;
  try {
    await controlPanel.call("user.create", {
      user_id: userId,
      password_hash: buckyos.hashPassword(userId, password),
      show_name: "AICC T1 secondary tenant",
      user_type: "user",
      allow_password_change: true,
    });
  } catch (error) {
    if (!String(error).includes("scheduler")) throw error;
  }
  const secondary = await loginGateway({
    gatewayUrl: input.gatewayUrl,
    username: userId,
    password,
    appId: input.appId,
  });
  input.otherTenantSessionToken = secondary.sessionToken;
  return async () => {
    const cleanupToken = await loginSudoToken({
      gatewayUrl: input.gatewayUrl,
      username: input.username,
      password: input.password,
      appId: input.appId,
    });
    const cleanupControlPanel = new buckyos.kRPCClient(
      `${input.gatewayUrl}/kapi/control-panel`,
      cleanupToken,
    ) as RpcClient;
    try {
      await cleanupControlPanel.call("user.delete", { user_id: userId });
    } catch (error) {
      if (!String(error).includes("scheduler")) throw error;
    }
  };
}

export async function withExhaustedProviderQuota<T>(session: Pick<GatewaySession, "aicc" | "userId">, provider: string, execute: () => Promise<T>): Promise<T> {
  const created = await session.aicc.call("quota.rule.create", { draft: {
    object: { type: "user", user_id: session.userId }, resource: { type: "provider", provider_instance_name: provider },
    kind: "periodic", period: "4h", limit_tokens: 0,
  } }) as { rule: { rule_id: string; version: number } };
  try { return await execute(); }
  finally { await session.aicc.call("quota.rule.delete", { rule_id: created.rule.rule_id, expected_version: created.rule.version }); }
}

// The caller's own usecase layer (design/aicc/aicc_router.md §11-§12): set the
// model and/or "when unavailable" policy of one usecase while `execute` runs,
// then clear both cells.
export async function withUsecaseRoute<T>(
  session: Pick<GatewaySession, "aicc">,
  usecase: string,
  cells: { model?: string; on_unavailable?: "none" | "same_model" | "not_pricier" | "next_model" },
  execute: () => Promise<T>,
): Promise<T> {
  const revision = async () =>
    (await session.aicc.call("routing.usecases", { view: "self" }) as { revision: number }).revision;
  await session.aicc.call("routing.usecase.set", { target: "user", usecase, ...cells, revision: await revision() });
  try { return await execute(); }
  finally {
    await session.aicc.call("routing.usecase.set", {
      target: "user", usecase, clear: ["model", "on_unavailable"], revision: await revision(),
    });
  }
}

// A user quota rule that refuses the primary lets the usecase's `same_model`
// policy move the call to the same model on the other Provider, once.
async function assertQuotaCallUsesBackup(session: GatewaySession, input: Options, primaryModel: string, primary: string, backup: string, id: string, sessionId?: string): Promise<void> {
  await withUsecaseRoute(session, "llm.chat", { model: primaryModel, on_unavailable: "same_model" }, async () => {
    const before = (await mockRequests(input.mockControlUrl)).length;
    const initial = await session.aicc.call("helper.llm_chat", {
      logical_model: "llm.chat", session_id: sessionId,
      policy: { allowed_provider_instances: [primary, backup] },
      messages: [{ role: "user", content: [{ type: "text", text: "Return BUCKYOS-AICC-4827" }] }],
      disable: { web_search: true }, max_output_tokens: 32, idempotency_key: id,
    }) as AiMethodResponse;
    await terminal(session, initial, input.timeoutMs);
    const calls = (await mockRequests(input.mockControlUrl)).slice(before).filter((request) => request.method === "POST" && String(request.path).endsWith("/responses"));
    if (calls.length !== 1 || !String(calls[0].path).startsWith("/instance-b/")) throw new Error(`exhausted primary reached Provider or backup was not called: ${JSON.stringify(calls.map((call) => call.path))}`);
  });
}

async function setScenario(baseUrl: string, scenario: string, pathPrefix?: string): Promise<void> {
  const response = await fetch(`${baseUrl}/__mock/scenario`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ scenario, path_prefix: pathPrefix }),
  });
  if (!response.ok) throw new Error(`failed to select mock scenario ${scenario}: ${await response.text()}`);
}

async function setProviderState(
  baseUrl: string,
  state: { health?: string; quota?: string; latency_ms?: number; capabilities?: string[] },
): Promise<void> {
  const response = await fetch(`${baseUrl}/__mock/provider_state`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(state),
  });
  if (!response.ok) throw new Error(`failed to set mock Provider state: ${await response.text()}`);
}

async function mockRequestCount(baseUrl: string): Promise<number> {
  return (await mockRequests(baseUrl)).length;
}

async function mockRequests(baseUrl: string): Promise<Array<Record<string, unknown>>> {
  const response = await fetch(`${baseUrl}/__mock/requests`);
  if (!response.ok) throw new Error(`mock request audit failed: ${response.status} ${await response.text()}`);
  const value = await response.json() as { requests?: unknown };
  if (!Array.isArray(value.requests)) throw new Error("mock request audit returned invalid requests");
  return value.requests as Array<Record<string, unknown>>;
}

async function auditSuccessfulTask(input: {
  session: GatewaySession;
  taskId: string;
  exactModel: string;
  providerInstance: string;
  startedAtMs: number;
  timeoutMs: number;
}): Promise<{ traceId: string; usage: Record<string, unknown> }> {
  const deadline = Date.now() + Math.min(input.timeoutMs, 10_000);
  let last = "usage and trace not queried";
  while (Date.now() < deadline) {
    try {
      const [usageEvents, traces] = await Promise.all([
        queryUsageEvents({
          aicc: input.session.aicc,
          startTimeMs: input.startedAtMs - 1_000,
          endTimeMs: Date.now() + 1_000,
          taskIds: [input.taskId],
        }),
        queryRouteTraces({
          aicc: input.session.aicc,
          startTimeMs: input.startedAtMs - 1_000,
          endTimeMs: Date.now() + 1_000,
          taskIds: [input.taskId],
        }),
      ]);
      if (usageEvents.length !== 1 || traces.length !== 1) {
        last = `expected one usage event and one route trace, found ${usageEvents.length}/${traces.length}`;
      } else {
        const usage = usageEvents[0];
        const trace = traces[0];
        if (usage.provider_model !== input.exactModel) {
          throw new Error(`usage attributed to ${usage.provider_model}, expected ${input.exactModel}`);
        }
        if (trace.selected_exact_model !== input.exactModel) {
          throw new Error(`trace selected ${trace.selected_exact_model ?? "<missing>"}, expected ${input.exactModel}`);
        }
        if (trace.provider_instance_name !== input.providerInstance) {
          throw new Error(`trace instance ${trace.provider_instance_name ?? "<missing>"}, expected ${input.providerInstance}`);
        }
        return { traceId: trace.trace_id, usage: usage.usage_json };
      }
    } catch (error) {
      last = String(error);
    }
    await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
  }
  throw new Error(`durable task audit failed for ${input.taskId}: ${last}`);
}

function inventories(raw: unknown): ProviderInventory[] {
  return inventoriesFromModelsList(raw);
}

function taskValue(raw: unknown): Record<string, unknown> {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const envelope = raw as Record<string, unknown>;
  const task = envelope.task;
  return task && typeof task === "object" && !Array.isArray(task)
    ? task as Record<string, unknown>
    : envelope;
}

async function waitForMockInventories(
  aicc: RpcClient,
  runId: string,
  timeoutMs: number,
): Promise<ProviderInventory[]> {
  const suffix = runId.replace(/[^a-zA-Z0-9_-]/g, "-");
  const expected = [
    `dv-openai-a-${suffix}`,
    `dv-openai-b-${suffix}`,
    `dv-claude-${suffix}`,
    `dv-gemini-${suffix}`,
    `dv-minimax-${suffix}`,
    `dv-openrouter-${suffix}`,
    `dv-typesafe-${suffix}`,
    `dv-doubao-speech-${suffix}`,
    `dv-fal-${suffix}`,
    `dv-custom-openai-${suffix}`,
    `dv-custom-claude-${suffix}`,
    `dv-custom-gemini-${suffix}`,
  ];
  const deadline = Date.now() + timeoutMs;
  let latest: ProviderInventory[] = [];
  let lastReloadAt = 0;
  while (Date.now() < deadline) {
    if (Date.now() - lastReloadAt >= 2_000) {
      await aicc.call("service.reload_settings", {});
      lastReloadAt = Date.now();
    }
    latest = inventories(await aicc.call("models.list", {}));
    const selected = latest.filter((item) => expected.includes(item.provider_instance_name));
    const openAiReady = selected.some((item) =>
      item.provider_instance_name === `dv-openai-a-${suffix}` &&
      item.models.some((model) => model.provider_model_id === "gpt-5.6") &&
      item.models.some((model) => model.provider_model_id === "gpt-5.6:reasoning-high")
    );
    const geminiReady = selected.some((item) =>
      item.provider_driver === "google-gemini" && item.models.some((model) =>
        model.api_types.includes("video.generate")
      )
    );
    const falReady = selected.some((item) =>
      item.provider_instance_name === `dv-fal-${suffix}` &&
      item.models.some((model) => model.api_types.includes("image.upscale")) &&
      item.models.some((model) => model.api_types.includes("video.upscale"))
    );
    const minimaxReady = selected.some((item) =>
      item.provider_instance_name === `dv-minimax-${suffix}` &&
      item.models.some((model) =>
        model.provider_model_id === "image-01" &&
        model.api_types.includes("image.txt2img") &&
        model.api_types.includes("image.img2img")
      ) &&
      item.models.some((model) =>
        model.provider_model_id === "MiniMax-H3" &&
        model.api_types.includes("video.generate")
      )
    );
    const typesafeReady = selected.some((item) =>
      item.provider_instance_name === `dv-typesafe-${suffix}` &&
      item.models.some((model) => model.api_types.includes("decision"))
    );
    const doubaoSpeechReady = selected.some((item) =>
      item.provider_instance_name === `dv-doubao-speech-${suffix}` &&
      item.models.some((model) => model.api_types.includes("audio.tts")) &&
      item.models.some((model) => model.api_types.includes("audio.asr"))
    );
    const customReady = ["openai", "claude", "gemini"].every((protocol) =>
      selected.some((item) =>
        item.provider_instance_name === `dv-custom-${protocol}-${suffix}` && item.models.length > 0
      )
    );
    if (
      expected.every((name) => selected.some((item) => item.provider_instance_name === name)) &&
      openAiReady && geminiReady && falReady && minimaxReady && typesafeReady && customReady &&
      doubaoSpeechReady
    ) {
      return selected;
    }
    await new Promise((resolvePromise) => setTimeout(resolvePromise, 500));
  }
  const found = latest.map((item) => ({
    provider_driver: item.provider_driver,
    provider_instance_name: item.provider_instance_name,
    models: item.models.map((model) => ({
      provider_model_id: model.provider_model_id,
      api_types: model.api_types,
    })),
  }));
  throw new Error(`mock inventories did not converge; expected=${expected.join(",")} found=${JSON.stringify(found)}`);
}

async function terminal(
  session: GatewaySession,
  initial: AiMethodResponse,
  timeoutMs: number,
): Promise<unknown> {
  if (initial.status === "failed") {
    const task = taskValue(
      await session.taskManager.call("get_task", { task_id: initial.task_id }),
    ) as { error?: unknown };
    throw new Error(
      `AICC returned failed: ${failedResponseDiagnostic(initial)}: ${JSON.stringify(compactFailure(task.error) ?? {})}`,
    );
  }
  if (initial.status === "succeeded") return initial;
  const deadline = Date.now() + timeoutMs;
  let lastTask: unknown;
  while (Date.now() < deadline) {
    const task = taskValue(await session.taskManager.call("get_task", { task_id: initial.task_id })) as {
      phase?: string;
      outcome?: string;
      result?: { result?: { output?: unknown } };
      error?: unknown;
    };
    lastTask = task;
    if (task.phase === "Terminal") {
      if (task.outcome !== "Succeeded") {
        throw new Error(`task ended ${task.outcome}: ${JSON.stringify(compactFailure(task.error) ?? {})}`);
      }
      const output = task.result?.result?.output;
      if (!output || typeof output !== "object" || Array.isArray(output)) {
        throw new Error(`task ${initial.task_id} completed without an AICC result output`);
      }
      const execution = output as Record<string, unknown>;
      const value = execution.value;
      return {
        ...(value && typeof value === "object" && !Array.isArray(value) ? value : {}),
        task_id: initial.task_id,
        status: "succeeded",
        usage: execution.usage,
        cost: execution.cost,
        artifacts: execution.artifacts,
      };
    }
    await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
  }
  throw new Error(`task ${initial.task_id} timed out; last=${JSON.stringify(lastTask)}`);
}

async function routedCompletion(
  session: GatewaySession,
  initial: AiMethodResponse,
  startedAtMs: number,
  timeoutMs: number,
): Promise<string> {
  if (initial.status === "failed") throw new Error(`AICC returned failed: ${failedResponseDiagnostic(initial)}`);
  const deadline = Date.now() + Math.min(timeoutMs, 10_000);
  let last = "route trace and usage not queried";
  while (Date.now() < deadline) {
    try {
      const usage = await queryUsageEvents({
        aicc: session.aicc,
        startTimeMs: startedAtMs - 1_000,
        endTimeMs: Date.now() + 1_000,
        taskIds: [initial.task_id],
      });
      const selected = usage.at(-1)?.provider_model;
      if (selected && usage.length > 0) return selected;
      last = `selected=${selected ?? "<missing>"} usage_events=${usage.length}`;
    } catch (error) {
      last = String(error);
    }
    await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
  }
  throw new Error(`routed completion audit failed for ${initial.task_id}: ${last}`);
}

function selectedExactModel(value: unknown, depth = 0): string | undefined {
  if (depth > 10 || !value || typeof value !== "object") return undefined;
  if (Array.isArray(value)) {
    for (const item of value) {
      const found = selectedExactModel(item, depth + 1);
      if (found) return found;
    }
    return undefined;
  }
  const objectValue = value as Record<string, unknown>;
  if (typeof objectValue.selected_exact_model === "string") return objectValue.selected_exact_model;
  for (const child of Object.values(objectValue)) {
    const found = selectedExactModel(child, depth + 1);
    if (found) return found;
  }
  return undefined;
}

function namedObjectId(value: unknown, depth = 0): string | undefined {
  if (depth > 12 || !value || typeof value !== "object") return undefined;
  if (Array.isArray(value)) {
    for (const item of value) {
      const found = namedObjectId(item, depth + 1);
      if (found) return found;
    }
    return undefined;
  }
  const objectValue = value as Record<string, unknown>;
  for (const key of ["obj_id", "object_id", "artifact_id"] as const) {
    if (typeof objectValue[key] === "string" && objectValue[key]) return objectValue[key];
  }
  for (const child of Object.values(objectValue)) {
    const found = namedObjectId(child, depth + 1);
    if (found) return found;
  }
  return undefined;
}

function outputKinds(apiType: string): string[] {
  if (apiType.startsWith("embedding.")) return ["embedding"];
  if (apiType.startsWith("image.")) return ["image"];
  if (apiType.startsWith("audio.")) return apiType === "audio.asr" ? ["text"] : ["audio"];
  if (apiType.startsWith("video.")) return ["video"];
  if (apiType.startsWith("vision.")) return apiType === "vision.ocr" || apiType === "vision.caption"
    ? ["text"]
    : ["structured"];
  if (apiType === "rerank" || apiType === "agent.computer_use") return ["structured"];
  return ["text"];
}

function cellFor(
  inventory: ProviderInventory,
  model: ProviderInventory["models"][number],
  apiType: string,
  method: string,
): MatrixCell {
  return {
    case_id: `t1.mock.${inventory.provider_instance_name}.${model.provider_model_id}.${method}`
      .toLowerCase().replace(/[^a-z0-9._-]+/g, "-"),
    provider_driver: inventory.provider_driver,
    provider_instance: inventory.provider_instance_name,
    exact_model: model.exact_model,
    provider_model_id: model.provider_model_id,
    api_type: apiType,
    method,
    baseline_status: "active",
    input_kinds: [],
    output_kinds: outputKinds(apiType),
    source_urls: [],
    estimated_cost_usd: 0,
  };
}

function mockCells(values: ProviderInventory[]): MatrixCell[] {
  const preferredModel = (apiType: string) => {
    const candidates = values.flatMap((inventory) =>
      inventory.models.filter((model) => model.api_types.includes(apiType)).map((model) => ({ inventory, model }))
    );
    const preferredIds: Partial<Record<string, string[]>> = {
      "embedding.text": ["text-embedding-3-small", "gemini-embedding-2-preview"],
      "embedding.multimodal": ["gemini-embedding-2-preview"],
      "image.txt2img": ["gpt-image-2"],
      "image.img2img": ["gpt-image-2"],
      "image.inpaint": ["gpt-image-2"],
      "audio.tts": ["gpt-4o-mini-tts", "gemini-2.5-flash-preview-tts"],
      "audio.asr": ["gpt-transcribe", "gemini-2.5-flash"],
    };
    const preferences = preferredIds[apiType] ?? [];
    return candidates.sort((left, right) => {
      const leftRank = preferences.indexOf(left.model.provider_model_id);
      const rightRank = preferences.indexOf(right.model.provider_model_id);
      return (leftRank < 0 ? Number.MAX_SAFE_INTEGER : leftRank) -
        (rightRank < 0 ? Number.MAX_SAFE_INTEGER : rightRank);
    })[0];
  };
  const cells: MatrixCell[] = [];
  for (const inventory of values) {
    const model = inventory.models.find((item) => item.api_types.includes("llm"));
    if (!model) continue;
    cells.push(cellFor(inventory, model, "llm", "chat.completions.create"));
  }
  const firstLlm = values.flatMap((inventory) =>
    inventory.models.filter((model) => model.api_types.includes("llm")).map((model) => ({ inventory, model }))
  )[0];
  if (firstLlm) {
    for (const method of methodsForApiType("llm").filter((method) => method !== "chat.completions.create")) {
      cells.push(cellFor(firstLlm.inventory, firstLlm.model, "llm", method));
    }
  }
  for (const apiType of CANONICAL_API_TYPES) {
    if (apiType === "llm") continue;
    const candidate = preferredModel(apiType);
    if (!candidate) continue;
    for (const method of methodsForApiType(apiType)) {
      cells.push(cellFor(candidate.inventory, candidate.model, apiType, method));
    }
  }
  return cells;
}

function routeExposureCaseId(cell: {
  provider_driver: string;
  model_pattern: string;
  api_type: string;
}): string {
  return `t1.route.exposure.${cell.provider_driver}.${cell.model_pattern}.${cell.api_type}`
    .toLowerCase().replace(/[^a-z0-9._-]+/g, "-");
}

function routeExposurePatternMatches(pattern: string, value: string): boolean {
  const escaped = pattern.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*");
  return new RegExp(`^${escaped}$`, "i").test(value);
}

async function runRouteExposureContractCases(args: {
  session: GatewaySession;
  runId: string;
  inventories: ProviderInventory[];
  logicalDefinitions: RuntimeLogicalDefinition[];
  input: Options;
}): Promise<CaseReport[]> {
  const baseline = validateProviderBaseline(JSON.parse(
    await readFile(join(here, "provider_capability_baseline.json"), "utf8"),
  ));
  const contract = await loadRouteExposureContract();
  const logicalEntrypoints = await loadLogicalEntrypointBaseline();
  const cells = buildRouteExposureRuntimeCells({
    baseline,
    contract,
    logicalEntrypoints,
    inventories: args.inventories,
  });
  const reports: CaseReport[] = [];
  for (const cell of cells) {
    const caseId = routeExposureCaseId(cell);
    if (!wants(args.input, caseId)) continue;
    const report = await executeT1Probe({
      runId: args.runId,
      caseId,
      method: cell.exposure.mode === "logical_routable"
        ? "route.resolve"
        : methodsForApiType(cell.api_type)[0],
      apiType: cell.api_type,
      failureClass: "baseline_mismatch",
      execute: async () => {
        if (cell.exposure.mode === "logical_routable") {
          assertRuntimeLogicalEntrypoint(
            cell.exposure.logical_entrypoint!,
            cell.api_type,
            args.logicalDefinitions,
          );
          // A usecase entrypoint is pinned to the representative through the
          // caller's own layer; a request can no longer pin a model. A spec
          // entrypoint has no layers, so it only has to stay on the instance.
          const entrypoint = cell.exposure.logical_entrypoint!;
          const isUsecase = logicalEntrypoints.entrypoints
            .some((item) => item.path === entrypoint && item.kind === "public_function");
          const resolve = async () => await args.session.aicc.call("route.resolve", {
            request_id: `${args.runId}:${caseId}`,
            api_type: cell.api_type,
            logical_model: entrypoint,
            requirements: {},
            disable: {},
            policy: { allowed_provider_instances: [cell.provider_instance] },
          }) as Record<string, unknown>;
          const response = isUsecase
            ? await withUsecaseRoute(args.session, entrypoint, { model: cell.exact_model }, resolve)
            : await resolve();
          if (response.provider_instance_name !== cell.provider_instance) {
            throw new Error(`logical entrypoint selected ${String(response.provider_instance_name)}, expected ${cell.provider_instance}`);
          }
          if (typeof response.selected_exact_model !== "string") {
            throw new Error("logical entrypoint returned no exact model");
          }
          if (isUsecase && response.selected_exact_model !== cell.exact_model) {
            throw new Error(`logical entrypoint did not expose representative ${cell.exact_model}; selected ${response.selected_exact_model}`);
          }
          if (response.provider_profile_id !== cell.provider_profile_id) {
            throw new Error(`logical entrypoint selected profile ${String(response.provider_profile_id)}, expected ${cell.provider_profile_id}`);
          }
          if (typeof response.provider_model_id !== "string" ||
            !routeExposurePatternMatches(cell.model_pattern, response.provider_model_id)) {
            throw new Error(`logical entrypoint selected model rule ${String(response.provider_model_id)}, expected ${cell.model_pattern}`);
          }
          if (typeof response.protocol_adapter_id !== "string" || !response.protocol_adapter_id ||
            typeof response.operation !== "string" || !response.operation) {
            throw new Error("logical route has no protocol adapter or operation");
          }
          const trace = response.route_trace as { final_model?: unknown } | undefined;
          if (!trace || trace.final_model !== response.selected_exact_model) {
            throw new Error("logical route trace does not identify the selected exact model");
          }
          return `${cell.exposure.logical_entrypoint} closed through ${String(response.selected_exact_model)}`;
        }
        if (cell.exposure.mode === "exact_only") {
          assertExactOnlyIsUnmounted(cell, args.logicalDefinitions);
          try {
            const routed = await args.session.aicc.call("route.resolve", {
              request_id: `${args.runId}:${caseId}:negative-logical-probe`,
              api_type: cell.api_type,
              logical_model: logicalEntrypoints.api_type_defaults[cell.api_type],
              requirements: {},
              disable: {},
              policy: { allowed_provider_instances: [cell.provider_instance] },
            }) as Record<string, unknown>;
            if (routed.selected_exact_model === cell.exact_model) {
              throw new Error(`${cell.exact_model} entered the logical candidate set despite exact_only exposure`);
            }
          } catch (error) {
            if (String(error).includes("entered the logical candidate set")) throw error;
          }
          const method = methodsForApiType(cell.api_type)[0];
          const inventory = args.inventories.find((item) => item.provider_instance_name === cell.provider_instance)!;
          const model = inventory.models.find((item) => item.exact_model === cell.exact_model)!;
          const request = buildExactRequest({
            cell: cellFor(inventory, model, cell.api_type, method),
            runId: args.runId,
            fixtures: {
              image: { kind: "base64", mime: "image/png", data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=" },
              mask: { kind: "base64", mime: "image/png", data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=" },
              audio: { kind: "base64", mime: "audio/wav", data_base64: "dDEtYXVkaW8=" },
              video: { kind: "base64", mime: "video/mp4", data_base64: "dDEtdmlkZW8=" },
            },
          });
          const initial = await callInference(args.session.aicc, method, request) as AiMethodResponse;
          await terminal(args.session, initial, args.input.timeoutMs);
          return `${cell.exact_model} executed without a logical mount`;
        }
        return `${cell.exposure.mode}: ${cell.exposure.reason}`;
      },
    });
    report.provider_driver = cell.provider_driver;
    report.provider_profile_id = cell.provider_profile_id;
    report.provider_instance = cell.provider_instance;
    report.model_rule = cell.model_pattern;
    report.exposure_mode = cell.exposure.mode;
    reports.push(report);
  }
  return reports;
}

export function routeExposureCoverage(
  cases: readonly CaseReport[],
): NonNullable<AcceptanceReport["route_exposure_coverage"]> {
  const cells = cases.filter((item) => item.case_id.startsWith("t1.route.exposure.")).map((item) => ({
    case_id: item.case_id,
    provider_profile_id: item.provider_profile_id ?? "unknown",
    model_rule: item.model_rule ?? "unknown",
    api_type: item.api_type ?? "unknown",
    exposure_mode: item.exposure_mode ?? "not_applicable",
    status: item.status,
  }));
  return {
    planned: cells.length,
    passed: cells.filter((item) => item.status === "passed").length,
    failed: cells.filter((item) => item.status === "failed").length,
    skipped: cells.filter((item) => item.status === "skipped").length,
    cells,
  };
}

async function runRouteCases(
  session: GatewaySession,
  adminSystemConfig: RpcClient,
  runId: string,
  mockInventories: ProviderInventory[],
  input: Options,
): Promise<CaseReport[]> {
  const openaiA = mockInventories.find((item) => item.provider_instance_name.includes("dv-openai-a-"));
  const openaiB = mockInventories.find((item) => item.provider_instance_name.includes("dv-openai-b-"));
  const modelA = openaiA?.models.find((item) => item.provider_model_id === "gpt-5.6:reasoning-high");
  const modelB = openaiB?.models.find((item) => item.provider_model_id === modelA?.provider_model_id);
  const logicalModel = modelA && modelB ? "llm.gpt-pro" : undefined;
  if (!openaiA || !openaiB || !modelA || !modelB || !logicalModel) {
    throw new Error(`route tests require two OpenAI mock instances with one shared LLM logical mount: ${JSON.stringify({
      openaiA: openaiA && {
        provider_instance_name: openaiA.provider_instance_name,
        models: openaiA.models.map((model) => ({
          provider_model_id: model.provider_model_id,
          api_types: model.api_types,
          logical_mounts: model.logical_mounts,
        })),
      },
      openaiB: openaiB && {
        provider_instance_name: openaiB.provider_instance_name,
        models: openaiB.models.map((model) => ({
          provider_model_id: model.provider_model_id,
          api_types: model.api_types,
          logical_mounts: model.logical_mounts,
        })),
      },
      modelA: modelA?.provider_model_id,
      modelB: modelB?.provider_model_id,
    })}`);
  }
  const exactRuleModel = openaiA.models.find((item) => item.provider_model_id === "gpt-image-2");
  const basicModel = openaiA.models.find((item) => item.provider_model_id === "gpt-5.3-codex");
  const exactRuleMount = exactRuleModel?.logical_mounts.find((mount) => mount === "image.txt2img.gpt-image-2");
  type RouteCase = {
    id: string;
    apiType: string;
    logicalModel: string;
    policy: Record<string, unknown>;
    expectedInstance?: string;
    expectedExactModel?: string;
    expectedProviderModelId?: string;
    reject: boolean;
    expectedErrorCodes?: string[];
  };
  const cases: RouteCase[] = [
    {
      id: "logical_model_selects_candidate",
      apiType: "llm",
      logicalModel,
      policy: {},
      expectedInstance: undefined,
      reject: false,
    },
    {
      id: "provider_allow",
      apiType: "llm",
      logicalModel,
      policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
      expectedInstance: openaiA.provider_instance_name,
      reject: false,
    },
    {
      id: "provider_deny",
      apiType: "llm",
      logicalModel,
      policy: {
        allowed_provider_instances: [openaiB.provider_instance_name],
        blocked_provider_instances: [openaiA.provider_instance_name],
      },
      expectedInstance: openaiB.provider_instance_name,
      reject: false,
    },
    {
      id: "missing_provider_instance",
      apiType: "llm",
      logicalModel,
      policy: { allowed_provider_instances: [`missing-${runId}`] },
      expectedInstance: undefined,
      reject: true,
      expectedErrorCodes: ["no_candidate_model"],
    },
    {
      id: "local_only",
      apiType: "llm",
      logicalModel,
      policy: { local_only: true },
      expectedInstance: undefined,
      reject: true,
      expectedErrorCodes: ["no_candidate_model"],
    },
    {
      id: "invalid_exact_model",
      apiType: "llm",
      logicalModel: modelA.exact_model,
      policy: {},
      expectedInstance: undefined,
      reject: true,
      expectedErrorCodes: ["invalid_model_name"],
    },
    {
      id: "invalid_logical_path",
      apiType: "llm",
      logicalModel: `missing.logical.${runId}`,
      policy: {},
      expectedInstance: undefined,
      reject: true,
      expectedErrorCodes: ["no_candidate_model"],
    },
    {
      id: "fallback_api_type_boundary",
      apiType: "embedding.text",
      logicalModel,
      policy: {},
      expectedInstance: undefined,
      reject: true,
      expectedErrorCodes: ["no_candidate_model"],
    },
  ];
  const versionCases = [
    { id: "version_exact_rule", apiType: "image.txt2img", model: exactRuleModel, mount: exactRuleMount },
  ];
  const preconditionFailures: CaseReport[] = [];
  for (const versionCase of versionCases) {
    if (versionCase.model && versionCase.mount) {
      cases.push({
        id: versionCase.id,
        apiType: versionCase.apiType,
        logicalModel: versionCase.mount,
        policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
        expectedInstance: openaiA.provider_instance_name,
        expectedProviderModelId: versionCase.model.provider_model_id,
        reject: false,
      });
      continue;
    }
    if (!wants(input, `t1.route.${versionCase.id}`)) continue;
    preconditionFailures.push({
      run_id: runId,
      case_id: `t1.route.${versionCase.id}`,
      layer: "T1",
      status: "failed",
      api_type: versionCase.apiType,
      method: "route.resolve",
      outbound_message_ids: [],
      artifact_ids: [],
      attempts: [{
        attempt: 1,
        started_at: new Date().toISOString(),
        elapsed_ms: 0,
        status: "failed",
        failure_class: "routing_failed",
        diagnostic: `AICC inventory omitted the mock route metadata model or logical mount; available=${JSON.stringify(openaiA.models.map((item) => ({ provider_model_id: item.provider_model_id, logical_mounts: item.logical_mounts })))}`,
        estimated_cost_usd: 0,
        cost_status: "not_called",
      }],
    });
  }
  const routeResults = [...await Promise.all(cases.filter((testCase) =>
    wants(input, `t1.route.${testCase.id}`)
  ).map(async (testCase) => {
    const started = Date.now();
    const caseId = `t1.route.${testCase.id}`;
    const report: CaseReport = {
      run_id: runId,
      case_id: caseId,
      layer: "T1",
      status: "failed",
      api_type: testCase.apiType,
      method: "route.resolve",
      outbound_message_ids: [],
      artifact_ids: [],
      attempts: [],
    };
    try {
      const response = await session.aicc.call("route.resolve", {
        request_id: `${runId}:${caseId}`,
        api_type: testCase.apiType,
        logical_model: testCase.logicalModel,
        requirements: {},
        disable: {},
        policy: testCase.policy,
      }) as Record<string, unknown>;
      if (testCase.reject) throw new Error("route unexpectedly resolved");
      const selected = response.selected_exact_model;
      const instance = response.provider_instance_name;
      if (typeof selected !== "string" || !selected.endsWith(`@${String(instance)}`)) {
        throw new Error(`route response has inconsistent model/instance: ${JSON.stringify(response)}`);
      }
      if (testCase.expectedInstance && instance !== testCase.expectedInstance) {
        throw new Error(`selected instance ${String(instance)}, expected ${testCase.expectedInstance}`);
      }
      if (testCase.expectedExactModel && selected !== testCase.expectedExactModel) {
        throw new Error(`selected exact model ${String(selected)}, expected ${testCase.expectedExactModel}`);
      }
      if (testCase.expectedProviderModelId && response.provider_model_id !== testCase.expectedProviderModelId) {
        throw new Error(`selected Provider model ${String(response.provider_model_id)}, expected ${testCase.expectedProviderModelId}`);
      }
      report.status = "passed";
      report.exact_model = selected;
      report.provider_instance = String(instance);
      report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "passed", estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
    } catch (error) {
      const diagnostic = String(error);
      const expectedErrorCodes = testCase.expectedErrorCodes;
      const expectedRejection = testCase.reject &&
        !diagnostic.includes("route unexpectedly resolved") &&
        expectedErrorCodes?.some((code) => diagnostic.includes(code));
      if (expectedRejection) {
        report.status = "passed";
        report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "passed", diagnostic: `expected routing rejection observed: ${diagnostic}`, estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
      } else {
        report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "failed", failure_class: "routing_failed", diagnostic, estimated_cost_usd: 0, cost_status: "not_called" });
      }
    }
    return report;
  })), ...preconditionFailures];

  const overlayTree = (path: string, leaf: Record<string, unknown>): Record<string, unknown> => {
    const parts = path.split(".");
    let node = leaf;
    for (let index = parts.length - 1; index > 0; index -= 1) {
      node = { children: { [parts[index]]: node } };
    }
    return { [parts[0]]: node };
  };
  const routeRequest = (caseId: string, overrides: Record<string, unknown> = {}): Record<string, unknown> => ({
    request_id: `${runId}:${caseId}`,
    api_type: "llm",
    logical_model: logicalModel,
    requirements: {},
    disable: {},
    policy: {},
    ...overrides,
  });
  const expectRouteRejected = async (request: Record<string, unknown>): Promise<string> => {
    try {
      await session.aicc.call("route.resolve", request);
    } catch (error) {
      return `route rejected: ${String(error).slice(0, 300)}`;
    }
    throw new Error("route unexpectedly resolved");
  };
  // Routing weights are administrator settings now (`routing` in the AICC
  // settings); a request can no longer carry them.
  const withRoutingSettings = async <T>(
    description: string,
    patch: (routing: Record<string, unknown>) => void,
    execute: () => Promise<T>,
  ): Promise<T> => (await withAiccSettingsOverride({
    systemConfig: session.systemConfig,
    aicc: session.aicc,
    description,
    patch: (settings) => {
      const patched = structuredClone(settings);
      const routing = (patched.routing ?? {}) as Record<string, unknown>;
      patch(routing);
      patched.routing = routing;
      return patched;
    },
    execute,
  })).result;
  const expectUsecaseSetRejected = async (usecase: string, model: string): Promise<string> => {
    const { revision } = await session.aicc.call("routing.usecases", { view: "self" }) as { revision: number };
    try {
      await session.aicc.call("routing.usecase.set", { target: "user", usecase, model, revision });
    } catch (error) {
      return `usecase layer write rejected: ${String(error).slice(0, 300)}`;
    }
    const { revision: next } = await session.aicc.call("routing.usecases", { view: "self" }) as { revision: number };
    await session.aicc.call("routing.usecase.set", { target: "user", usecase, clear: ["model"], revision: next });
    throw new Error(`routing.usecase.set accepted ${model} for ${usecase}`);
  };
  const pushRouteProbe = async (
    caseId: string,
    execute: () => Promise<string | undefined>,
  ): Promise<void> => {
    if (!wants(input, caseId)) return;
    routeResults.push(await executeT1Probe({
      runId,
      caseId,
      method: "route.resolve",
      apiType: "llm",
      failureClass: "routing_failed",
      execute,
    }));
  };

  await pushRouteProbe("t1.route.version_pattern_rule", async () => {
    if (openaiA.models.some((model) => model.provider_model_id === "gpt-5.6-luna-mock")) {
      throw new Error("an unknown pattern-only LLM identity entered the executable inventory");
    }
    return "Model Driver v2 omitted the unknown pattern-only LLM identity";
  });
  await pushRouteProbe("t1.route.version_default_rule", async () => {
    const response = await session.aicc.call("route.resolve", routeRequest("t1.route.version_default_rule", {
      logical_model: logicalModel,
      policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
    })) as Record<string, unknown>;
    if (
      response.provider_instance_name !== openaiA.provider_instance_name ||
      response.origin_model_id !== "gpt-5.6"
    ) {
      throw new Error(`finite Model Driver identity did not route as declared: ${JSON.stringify(response)}`);
    }
    return "finite Model Driver identity routed through its derived LLM specification";
  });

  await pushRouteProbe("t1.route.legal_missing_model", async () => {
    const before = await mockRequestCount(input.mockControlUrl);
    const request = buildExactRequest({
      cell: { ...cellFor(openaiA, modelA, "llm", "chat.completions.create"), case_id: "t1.route.legal_missing_model" },
      runId,
      fixtures: {},
    });
    request.model = { alias: `missing-model@${openaiA.provider_instance_name}` };
    try {
      await callChatCompletions(session.aicc, request);
      throw new Error("missing exact model unexpectedly resolved");
    } catch (error) {
      if (String(error).includes("unexpectedly resolved")) throw error;
    }
    const after = await mockRequestCount(input.mockControlUrl);
    if (after !== before) throw new Error("missing exact model unexpectedly reached Provider");
    return "legal missing exact model failed without Provider call";
  });

  await pushRouteProbe("t1.route.disabled_model", () => expectRouteRejected(routeRequest("t1.route.disabled_model", {
    requirements: { web_search: true },
    disable: { web_search: true },
  })));
  await pushRouteProbe("t1.route.unmounted_model", () => expectRouteRejected(routeRequest("t1.route.unmounted_model", {
    logical_model: "llm.dv_acceptance.unmounted",
  })));
  await pushRouteProbe("t1.route.corrupt_metadata", () => expectUsecaseSetRejected("llm.chat", "not-an-exact-or-logical-model"));
  await pushRouteProbe("t1.route.privacy_boundary", () => expectRouteRejected(routeRequest("t1.route.privacy_boundary", {
    policy: { local_only: true },
  })));
  await pushRouteProbe("t1.route.budget_filter", () => expectRouteRejected(routeRequest("t1.route.budget_filter", {
    policy: { max_cost: { amount: 0, currency: "USD" } },
  })));
  await pushRouteProbe("t1.route.context_limit_filter", () => expectRouteRejected(routeRequest("t1.route.context_limit_filter", {
    requirements: { min_context_tokens: 1_000_000_000 },
  })));
  await pushRouteProbe("t1.route.output_limit_filter", () => expectRouteRejected(routeRequest("t1.route.output_limit_filter", {
    estimated_output_tokens: 1_000_000_000,
  })));
  // The fixture node locks its allow list to instance A; a request may only
  // narrow it, so asking for B leaves no candidate.
  await pushRouteProbe("t1.route.locked_policy_cannot_override", () => expectRouteRejected(routeRequest("t1.route.locked_policy_cannot_override", {
    logical_model: "llm.dv_acceptance.locked",
    policy: { allowed_provider_instances: [openaiB.provider_instance_name] },
  })));
  await pushRouteProbe("t1.route.missing_metadata_is_conservative", async () => {
    const unclassified = openaiA.models.find((model) =>
      model.provider_model_id === "vendor-unknown-mock"
    );
    if (unclassified) throw new Error(`unknown model entered executable inventory: ${JSON.stringify(unclassified)}`);
    return "unknown discovered model was conservatively omitted from executable inventory";
  });

  await pushRouteProbe("t1.route.auto_mount_admission", async () => {
    const response = await session.aicc.call("route.resolve", routeRequest("t1.route.auto_mount_admission", {
      logical_model: logicalModel,
      policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
    })) as Record<string, unknown>;
    if (response.provider_instance_name !== openaiA.provider_instance_name) {
      throw new Error(`auto mount selected ${String(response.provider_instance_name)}`);
    }
    return `auto admission selected ${String(response.selected_exact_model)}`;
  });
  await pushRouteProbe("t1.route.manual_mount_requires_mapping", () => expectRouteRejected(routeRequest("t1.route.manual_mount_requires_mapping", {
    logical_model: "llm.dv_acceptance.manual",
    policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
  })));
  await pushRouteProbe("t1.route.min_line_admission", () => {
    if (!basicModel) throw new Error("min-line test model is missing from OpenAI mock inventory");
    return expectUsecaseSetRejected("llm.plan", basicModel.exact_model);
  });
  await pushRouteProbe("t1.route.disable_line_applied", async () => {
    const response = await session.aicc.call("route.resolve", routeRequest("t1.route.disable_line_applied", {
      logical_model: "llm.dv_acceptance.disable_line",
      policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
    })) as Record<string, unknown>;
    const disabled = Array.isArray(response.disabled_capabilities) ? response.disabled_capabilities : [];
    if (!disabled.includes("web_search")) {
      throw new Error(`disable_line missing from response: ${JSON.stringify(response)}`);
    }
    return "definition disable_line removed web_search";
  });

  const exactWeights = {
    [modelA.exact_model]: 0,
    [modelB.exact_model]: 1,
  };
  for (const [caseId, routingPatch] of [
    ["t1.route.global_exact_model_weight", (routing: Record<string, unknown>) => {
      routing.global_exact_model_weights = exactWeights;
    }],
    ["t1.route.logical_exact_model_weight", (routing: Record<string, unknown>) => {
      routing.logical_tree = overlayTree(logicalModel, {
        exact_model_weights: exactWeights,
      });
    }],
    ["t1.route.provider_instance_weight", (routing: Record<string, unknown>) => {
      routing.provider_weights = { [openaiA.provider_instance_name]: 0, [openaiB.provider_instance_name]: 1 };
    }],
  ] as const) {
    await pushRouteProbe(caseId, async () => {
      const response = await withRoutingSettings(`T1 ${caseId}`, routingPatch, async () =>
        await session.aicc.call("route.resolve", routeRequest(caseId, {
          policy: { allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name] },
        })) as Record<string, unknown>);
      if (response.provider_instance_name !== openaiB.provider_instance_name) {
        throw new Error(`zero-weight candidate was selected: ${JSON.stringify(response)}`);
      }
      return `weight filter selected ${String(response.selected_exact_model)}`;
    });
  }

  await pushRouteProbe("t1.route.system_config_then_user_layer", async () => {
    const systemModel = openaiA.models.find((model) => model.provider_model_id === "gpt-5.6");
    const requestModel = openaiB.models.find((model) => model.provider_model_id === "gpt-5.3-codex:reasoning-high");
    if (!systemModel || !requestModel) {
      throw new Error("system/user layer test models are missing from OpenAI mock inventory");
    }
    const systemResponse = await session.aicc.call("route.resolve", routeRequest("t1.route.system_config_then_user_layer.system", {
      logical_model: "llm.dv_acceptance.system_overlay",
      policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
    })) as Record<string, unknown>;
    if (
      systemResponse.provider_instance_name !== openaiA.provider_instance_name ||
      !String(systemResponse.provider_model_id).startsWith(systemModel.provider_model_id)
    ) {
      throw new Error(`system routing fixture selected an unexpected target: ${JSON.stringify(systemResponse)}`);
    }
    const requestResponse = await withUsecaseRoute(session, "llm.chat", { model: requestModel.exact_model }, async () =>
      await session.aicc.call("route.resolve", routeRequest("t1.route.system_config_then_user_layer.user", {
        logical_model: "llm.chat",
        policy: { allowed_provider_instances: [openaiB.provider_instance_name] },
      })) as Record<string, unknown>);
    if (
      requestResponse.provider_instance_name !== openaiB.provider_instance_name ||
      requestResponse.selected_exact_model !== requestModel.exact_model
    ) {
      throw new Error(`user layer did not choose the usecase model: ${JSON.stringify(requestResponse)}`);
    }
    return "system routing config served its node and the user layer chose llm.chat's model";
  });

  for (const [caseId, state] of [
    ["t1.route.offline_model", { health: "unavailable", quota: "normal" }],
    ["t1.route.health_filter", { health: "unavailable", quota: "normal" }],
    ["t1.route.quota_filter", { health: "available", quota: "exhausted" }],
  ] as const) {
    await pushRouteProbe(caseId, async () => {
      if (state.health === "unavailable") {
        try {
          // Observed failures never change the route (aicc_router.md §11.5):
          // a 404 or repeated connection failures leave the same model selected.
          const offlineModel = caseId === "t1.route.offline_model";
          const routeOnce = async (suffix: string) => await session.aicc.call("route.resolve", routeRequest(`${caseId}.${suffix}`, {
            policy: { allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name] },
          })) as Record<string, unknown>;
          const before = await routeOnce("before");
          const failing = [openaiA, openaiB].flatMap((inventory) =>
            inventory.models.filter((model) => model.exact_model === before.selected_exact_model)
              .map((model) => ({ inventory, model }))
          )[0];
          if (!failing) throw new Error(`baseline route left both mock instances: ${JSON.stringify(before)}`);
          await recordExactProviderFailures({
            session,
            mockControlUrl: input.mockControlUrl,
            pathPrefix: failing.inventory === openaiA ? "/instance-a/" : "/instance-b/",
            scenario: offlineModel ? "not_found" : "connection_failed",
            cell: cellFor(failing.inventory, failing.model, "llm", "chat.completions.create"),
            runId,
            caseId,
            attempts: offlineModel ? 1 : 3,
            timeoutMs: input.timeoutMs,
          });
          const after = await routeOnce("after");
          if (after.selected_exact_model !== before.selected_exact_model) {
            throw new Error(`observed failures moved the route from ${String(before.selected_exact_model)} to ${String(after.selected_exact_model)}`);
          }
          return offlineModel
            ? `a 404 on ${failing.model.exact_model} left the route on it`
            : `repeated failures on ${failing.inventory.provider_instance_name} left the route on ${failing.model.exact_model}`;
        } finally {
          await setScenario(input.mockControlUrl, "success", "/instance-b/");
          await setScenario(input.mockControlUrl, "success", "/instance-a/");
          await restartAicc(session, input);
        }
      }
      return await withExhaustedProviderQuota(session, openaiA.provider_instance_name, async () => {
        await assertQuotaCallUsesBackup(session, input, modelA.exact_model, openaiA.provider_instance_name, openaiB.provider_instance_name, `${runId}:${caseId}`);
        return `token quota blocked primary before inference and selected ${openaiB.provider_instance_name}`;
      });
    });
  }

  // Only a usecase's "when unavailable" policy switches models, once
  // (aicc_router.md §9). llm.chat is pinned to A's model in the caller's own
  // layer and A answers 5xx.
  const instanceCalls = async (before: number, prefix: string): Promise<number> =>
    (await mockRequests(input.mockControlUrl)).slice(before)
      .filter((request) => request.method === "POST" && String(request.path).startsWith(prefix)).length;
  const probeUnavailable = async (
    caseId: string,
    onUnavailable: "none" | "same_model" | "next_model",
    requestPolicy: Record<string, unknown>,
    expectBackup: boolean,
  ): Promise<string> => await withUsecaseRoute(session, "llm.chat", { model: modelA.exact_model, on_unavailable: onUnavailable }, async () => {
    await setScenario(input.mockControlUrl, "provider_5xx", "/instance-a/");
    try {
      const before = (await mockRequests(input.mockControlUrl)).length;
      let failure: unknown;
      try {
        const initial = await session.aicc.call("helper.llm_chat", {
          logical_model: "llm.chat",
          policy: { allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name], ...requestPolicy },
          messages: [{ role: "user", content: [{ type: "text", text: "Return BUCKYOS-AICC-4827" }] }],
          disable: { web_search: true }, max_output_tokens: 32, idempotency_key: `${runId}:${caseId}`,
        }) as AiMethodResponse;
        await terminal(session, initial, input.timeoutMs);
      } catch (error) {
        failure = error;
      }
      const backupCalls = await instanceCalls(before, "/instance-b/");
      if (expectBackup) {
        if (failure !== undefined || backupCalls !== 1) {
          throw new Error(`${onUnavailable} did not move ${modelA.exact_model} to ${openaiB.provider_instance_name} once: backup_calls=${backupCalls} error=${String(failure)}`);
        }
        return `${onUnavailable} switched once to ${openaiB.provider_instance_name}`;
      }
      if (failure === undefined || backupCalls !== 0) {
        throw new Error(`${caseId} switched models: backup_calls=${backupCalls} error=${String(failure)}`);
      }
      return `${modelA.exact_model} returned its real error and ${openaiB.provider_instance_name} got no request`;
    } finally {
      await setScenario(input.mockControlUrl, "success", "/instance-a/");
    }
  });
  await pushRouteProbe("t1.route.no_policy_no_switch", () =>
    probeUnavailable("t1.route.no_policy_no_switch", "none", {}, false));
  await pushRouteProbe("t1.route.next_model_switch", () =>
    probeUnavailable("t1.route.next_model_switch", "next_model", {}, true));
  await pushRouteProbe("t1.route.request_no_fallback", () =>
    probeUnavailable("t1.route.request_no_fallback", "same_model", { no_fallback: true }, false));
  await pushRouteProbe("t1.route.exact_default_no_fallback", async () => {
    const before = await mockRequestCount(input.mockControlUrl);
    const request = buildExactRequest({ cell: { ...cellFor(openaiA, modelA, "llm", "chat.completions.create"), case_id: "t1.route.exact_default_no_fallback" }, runId, fixtures: {} });
    request.model = { alias: `missing@${openaiA.provider_instance_name}` };
    try {
      const response = await callChatCompletions(session.aicc, request) as AiMethodResponse;
      if (response.status !== "failed") throw new Error("missing exact model unexpectedly fell back");
    } catch (error) {
      if (String(error).includes("unexpectedly fell back")) throw error;
    }
    if (await mockRequestCount(input.mockControlUrl) !== before) throw new Error("exact model fallback reached another Provider");
    return "exact typed request did not fallback";
  });
  // Scheduler profiles are administrator policy (settings `routing.policy`);
  // `cost_first` was removed and `balanced` is the default.
  const schedulerProfiles = ["latency_first", "quality_first", "balanced", "local_first", "strict_local"];
  for (const profile of schedulerProfiles) {
    const caseId = `t1.scheduler.profile.${profile}`;
    if (!wants(input, caseId)) continue;
    routeResults.push(await executeT1Probe({
      runId,
      caseId,
      method: "route.resolve",
      apiType: "llm",
      failureClass: "routing_failed",
      execute: async () => {
        const response = await withRoutingSettings(`T1 ${caseId}`, (routing) => {
          routing.policy = {
            ...(routing.policy as Record<string, unknown> | undefined),
            profile: { value: profile, locked: false },
          };
        }, async () => await session.aicc.call("route.resolve", routeRequest(caseId)) as Record<string, unknown>);
        if (typeof response.selected_exact_model !== "string") throw new Error(`${profile} returned no selected exact model`);
        return `${profile} selected ${String(response.selected_exact_model)}`;
      },
    }));
  }
  return routeResults;
}

async function commitId(): Promise<string> {
  try {
    const output = await new Deno.Command("git", {
      args: ["rev-parse", "HEAD"],
      cwd: resolve(here, "../../.."),
      stdout: "piped",
      stderr: "null",
    }).output();
    return output.success ? new TextDecoder().decode(output.stdout).trim() : "unknown";
  } catch {
    return "unknown";
  }
}

function canonicalCaseId(item: CaseReport): string {
  return item.case_id;
}

export function manifestCoverage(cases: readonly CaseReport[]): NonNullable<AcceptanceReport["manifest_coverage"]> {
  const manifest = buildStaticManifest();
  const known = new Set(manifest.map((item) => item.case_id));
  const statuses = new Map<string, CaseReport["status"][]>();
  for (const item of cases) {
    const mapped = canonicalCaseId(item);
    if (!known.has(mapped)) continue;
    const values = statuses.get(mapped) ?? [];
    values.push(item.status);
    statuses.set(mapped, values);
  }
  const failed = [...statuses.values()].filter((values) => values.includes("failed")).length;
  const passed = [...statuses.values()].filter((values) =>
    !values.includes("failed") && values.includes("passed")
  ).length;
  const unexecutedCaseIds = manifest.map((item) => item.case_id).filter((caseId) => !statuses.has(caseId));
  return {
    total: manifest.length,
    executed: statuses.size,
    passed,
    failed,
    coverage_rate: manifest.length === 0 ? 1 : statuses.size / manifest.length,
    unexecuted_case_ids: unexecutedCaseIds,
  };
}

async function executeT1Probe(input: {
  runId: string;
  caseId: string;
  method: string;
  apiType?: string;
  failureClass: CaseReport["attempts"][number]["failure_class"];
  execute: () => Promise<string | undefined>;
}): Promise<CaseReport> {
  const started = Date.now();
  const report: CaseReport = {
    run_id: input.runId,
    case_id: input.caseId,
    layer: "T1",
    status: "failed",
    api_type: input.apiType,
    method: input.method,
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  };
  try {
    const diagnostic = await input.execute();
    report.status = "passed";
    report.attempts.push({
      attempt: 1,
      started_at: new Date(started).toISOString(),
      elapsed_ms: Date.now() - started,
      status: "passed",
      diagnostic,
      estimated_cost_usd: 0,
      actual_cost_usd: 0,
      cost_status: "actual",
    });
  } catch (error) {
    if (error instanceof SkipCase) {
      report.status = "skipped";
      report.attempts.push({
        attempt: 1,
        started_at: new Date(started).toISOString(),
        elapsed_ms: Date.now() - started,
        status: "skipped",
        diagnostic: error.message,
        estimated_cost_usd: 0,
        cost_status: "not_called",
      });
      return report;
    }
    report.attempts.push({
      attempt: 1,
      started_at: new Date(started).toISOString(),
      elapsed_ms: Date.now() - started,
      status: "failed",
      failure_class: input.failureClass,
      diagnostic: String(error),
      estimated_cost_usd: 0,
      cost_status: "unknown",
    });
  }
  return report;
}

async function runCases(
  session: GatewaySession,
  adminSystemConfig: RpcClient,
  mockBaseUrl: string,
  runId: string,
  mockInventories: ProviderInventory[],
  logicalDefinitions: RuntimeLogicalDefinition[],
  input: Options,
): Promise<CaseReport[]> {
  const results: CaseReport[] = [];
  results.push(...await runRouteExposureContractCases({
    session,
    runId,
    inventories: mockInventories,
    logicalDefinitions,
    input,
  }));
  const cells = mockCells(mockInventories);
  if (cells.length < 4) throw new Error(`expected at least four mock LLM adapters, found ${cells.length}`);
  const protocolCells = [...new Map(
    cells.map((cell) => [`${cell.api_type}\u0000${cell.method}`, cell] as const),
  ).values()];
  const scheduler = new ProviderScheduler(input.globalConcurrency, {
    maxConcurrency: input.providerConcurrency,
    minIntervalMs: input.providerMinIntervalMs,
  });
  await setScenario(input.mockControlUrl, "success");
  const successes = await scheduler.run(protocolCells.filter((cell) =>
    wants(input, `t1.route.api_type.${cell.api_type}.${cell.method}`)
  ), async (cell) => {
    const started = Date.now();
    const caseId = `t1.route.api_type.${cell.api_type}.${cell.method}`;
    const report: CaseReport = {
      run_id: runId,
      case_id: caseId,
      layer: "T1",
      status: "failed",
      provider_driver: cell.provider_driver,
      provider_instance: cell.provider_instance,
      exact_model: cell.exact_model,
      api_type: cell.api_type,
      method: cell.method,
      session_id: `${runId}:${caseId}`,
      outbound_message_ids: [],
      artifact_ids: [],
      attempts: [],
    };
    try {
      const request = buildExactRequest({
        cell: { ...cell, case_id: caseId },
        runId,
        fixtures: {
          image: { kind: "base64", mime: "image/png", data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=" },
          mask: { kind: "base64", mime: "image/png", data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=" },
          audio: { kind: "base64", mime: "audio/wav", data_base64: "dDEtYXVkaW8=" },
          video: { kind: "base64", mime: "video/mp4", data_base64: "dDEtdmlkZW8=" },
        },
      });
      const initial = await callInference(session.aicc, cell.method, request) as AiMethodResponse;
      const value = await terminal(session, initial, input.timeoutMs);
      assertResponseShape(cell, value);
      const audit = await auditSuccessfulTask({
        session,
        taskId: initial.task_id,
        exactModel: cell.exact_model,
        providerInstance: cell.provider_instance,
        startedAtMs: started,
        timeoutMs: input.timeoutMs,
      });
      report.status = "passed";
      report.task_id = initial.task_id;
      report.trace_id = audit.traceId;
      report.usage = audit.usage;
      report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "passed", estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
    } catch (error) {
      const diagnostic = String(error);
      report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "failed", failure_class: "routing_failed", diagnostic, estimated_cost_usd: 0, cost_status: "unknown" });
    }
    return report;
  });
  results.push(...successes);

  for (const [protocol, apiType, method] of [
    ["openai", "llm", "chat.completions.create"],
    ["claude", "llm", "chat.completions.create"],
    ["gemini", "llm", "chat.completions.create"],
  ] as const) {
    const caseId = `t1.custom.${protocol}`;
    if (!wants(input, caseId)) continue;
    const inventory = mockInventories.find((candidate) =>
      candidate.provider_instance_name.includes(`dv-custom-${protocol}-`)
    );
    const model = inventory?.models.find((candidate) => candidate.api_types.includes(apiType));
    if (!inventory || !model) {
      throw new Error(`${caseId} requires a custom ${protocol} inventory with ${apiType}`);
    }
    const cell = cellFor(inventory, model, apiType, method);
    const started = Date.now();
    const report: CaseReport = {
      run_id: runId,
      case_id: caseId,
      layer: "T1",
      status: "failed",
      provider_driver: `custom-${protocol}`,
      provider_instance: cell.provider_instance,
      exact_model: cell.exact_model,
      api_type: apiType,
      method,
      session_id: `${runId}:${caseId}`,
      outbound_message_ids: [],
      artifact_ids: [],
      attempts: [],
    };
    try {
      const request = buildExactRequest({
        cell: { ...cell, case_id: caseId },
        runId,
        fixtures: {
          image: { kind: "base64", mime: "image/png", data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=" },
        },
      });
      const initial = await callInference(session.aicc, method, request) as AiMethodResponse;
      const value = await terminal(session, initial, input.timeoutMs);
      assertResponseShape(cell, value);
      report.status = "passed";
      report.task_id = initial.task_id;
      report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "passed", diagnostic: `seed=${runId}; selected_official_model=${model.provider_model_id}`, estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
    } catch (error) {
      const diagnostic = String(error);
      report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "failed", failure_class: "provider_protocol_failed", diagnostic, estimated_cost_usd: 0, cost_status: "unknown" });
    }
    results.push(report);
  }

  results.push(...await runRouteCases(session, adminSystemConfig, runId, mockInventories, input));

  const exactInventory = mockInventories.find((inventory) =>
    inventory.provider_instance_name.includes("dv-openai-a-")
  );
  const exactBaseModel = exactInventory?.models.find((model) =>
    model.provider_model_id === "gpt-5.6"
  );
  const exactVariantModel = exactInventory?.models.find((model) =>
    model.provider_model_id === "gpt-5.6:reasoning-high"
  );
  if (!exactInventory || !exactBaseModel || !exactVariantModel) {
    throw new Error("exact and variant tests require gpt-5.6 base/reasoning-high inventory entries");
  }
  const exactCases = [
    {
      caseId: "t1.route.exact_model_hits_instance",
      model: exactBaseModel,
    },
    {
      caseId: "t1.route.metadata_variant_expands_exact_model",
      model: exactVariantModel,
    },
  ];
  for (const exactCase of exactCases) {
    if (!wants(input, exactCase.caseId)) continue;
    const started = Date.now();
    const report: CaseReport = {
      run_id: runId,
      case_id: exactCase.caseId,
      layer: "T1",
      status: "failed",
      provider_driver: exactInventory.provider_driver,
      provider_instance: exactInventory.provider_instance_name,
      exact_model: exactCase.model.exact_model,
      api_type: "llm",
      method: "chat.completions.create",
      outbound_message_ids: [],
      artifact_ids: [],
      attempts: [],
    };
    try {
      const cell = cellFor(exactInventory, exactCase.model, "llm", "chat.completions.create");
      const request = buildExactRequest({ cell: { ...cell, case_id: exactCase.caseId }, runId, fixtures: {} });
      const initial = await callChatCompletions(session.aicc, request) as AiMethodResponse;
      const value = await terminal(session, initial, input.timeoutMs);
      assertResponseShape(cell, value);
      const audit = await auditSuccessfulTask({
        session,
        taskId: initial.task_id,
        exactModel: exactCase.model.exact_model,
        providerInstance: exactInventory.provider_instance_name,
        startedAtMs: started,
        timeoutMs: input.timeoutMs,
      });
      report.status = "passed";
      report.task_id = initial.task_id;
      report.trace_id = audit.traceId;
      report.usage = audit.usage;
      report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "passed", diagnostic: `exact model ${exactCase.model.exact_model} executed without logical fallback`, estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
    } catch (error) {
      report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "failed", failure_class: "provider_protocol_failed", diagnostic: String(error), estimated_cost_usd: 0, cost_status: "unknown" });
    }
    results.push(report);
  }

  const embeddingModel = exactInventory.models.find((model) =>
    model.provider_model_id === "text-embedding-3-small"
  );
  if (!embeddingModel) throw new Error("embedding protocol tests require text-embedding-3-small");
  const embeddingCell = cellFor(exactInventory, embeddingModel, "embedding.text", "embedding.text");
  if (wants(input, "t1.embedding.large_batch_artifact")) {
  const largeEmbeddingStarted = Date.now();
  const largeEmbeddingCell: MatrixCell = {
    ...embeddingCell,
    case_id: "t1.embedding.large_batch_artifact",
    variant: "embedding_large_artifact",
  };
  const largeEmbeddingReport: CaseReport = {
    run_id: runId,
    case_id: largeEmbeddingCell.case_id,
    layer: "T1",
    status: "failed",
    provider_driver: exactInventory.provider_driver,
    provider_instance: exactInventory.provider_instance_name,
    exact_model: embeddingModel.exact_model,
    api_type: "embedding.text",
    method: "embedding.text",
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  };
  try {
    const request = buildExactRequest({ cell: largeEmbeddingCell, runId, fixtures: {} });
    const initial = await callInference(session.aicc, "embedding.text", request) as AiMethodResponse;
    const value = await terminal(session, initial, input.timeoutMs);
    assertResponseShape(largeEmbeddingCell, value);
    const audit = await auditSuccessfulTask({
      session,
      taskId: initial.task_id,
      exactModel: embeddingModel.exact_model,
      providerInstance: exactInventory.provider_instance_name,
      startedAtMs: largeEmbeddingStarted,
      timeoutMs: input.timeoutMs,
    });
    largeEmbeddingReport.status = "passed";
    largeEmbeddingReport.task_id = initial.task_id;
    largeEmbeddingReport.trace_id = audit.traceId;
    largeEmbeddingReport.usage = audit.usage;
    largeEmbeddingReport.attempts.push({ attempt: 1, started_at: new Date(largeEmbeddingStarted).toISOString(), elapsed_ms: Date.now() - largeEmbeddingStarted, status: "passed", diagnostic: "101 embedding rows returned through the artifact contract", estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
  } catch (error) {
    largeEmbeddingReport.attempts.push({ attempt: 1, started_at: new Date(largeEmbeddingStarted).toISOString(), elapsed_ms: Date.now() - largeEmbeddingStarted, status: "failed", failure_class: "provider_protocol_failed", diagnostic: String(error), estimated_cost_usd: 0, cost_status: "unknown" });
  }
  results.push(largeEmbeddingReport);
  }

  if (wants(input, "t1.embedding.space_mismatch_rejected")) {
  const spaceMismatchStarted = Date.now();
  const spaceMismatchReport: CaseReport = {
    run_id: runId,
    case_id: "t1.embedding.space_mismatch_rejected",
    layer: "T1",
    status: "failed",
    provider_driver: exactInventory.provider_driver,
    provider_instance: exactInventory.provider_instance_name,
    exact_model: embeddingModel.exact_model,
    api_type: "embedding.text",
    method: "embedding.text",
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  };
  const spaceRequestsBefore = await mockRequestCount(input.mockControlUrl);
  try {
    const request = buildExactRequest({ cell: { ...embeddingCell, case_id: spaceMismatchReport.case_id }, runId, fixtures: {} });
    const inputJson = (request.payload as Record<string, unknown>).input_json as Record<string, unknown>;
    inputJson.embedding_space_id = "incompatible-space-for-dv";
    const initial = await callInference(session.aicc, "embedding.text", request) as AiMethodResponse;
    await terminal(session, initial, input.timeoutMs);
    spaceMismatchReport.task_id = initial.task_id;
    spaceMismatchReport.attempts.push({ attempt: 1, started_at: new Date(spaceMismatchStarted).toISOString(), elapsed_ms: Date.now() - spaceMismatchStarted, status: "failed", failure_class: "provider_protocol_failed", diagnostic: "AICC ignored the requested embedding_space_id and returned a vector from a different space", estimated_cost_usd: 0, cost_status: "unknown" });
  } catch (error) {
    const requestsAfter = await mockRequestCount(input.mockControlUrl);
    if (requestsAfter >= spaceRequestsBefore && !String(error).toLowerCase().includes("timed out")) {
      spaceMismatchReport.status = "passed";
      spaceMismatchReport.attempts.push({ attempt: 1, started_at: new Date(spaceMismatchStarted).toISOString(), elapsed_ms: Date.now() - spaceMismatchStarted, status: "passed", diagnostic: `embedding space mismatch rejected: ${String(error)}`, estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
    } else {
      spaceMismatchReport.attempts.push({ attempt: 1, started_at: new Date(spaceMismatchStarted).toISOString(), elapsed_ms: Date.now() - spaceMismatchStarted, status: "failed", failure_class: "provider_protocol_failed", diagnostic: `embedding space mismatch did not produce a valid rejection: ${String(error)}`, estimated_cost_usd: 0, cost_status: "unknown" });
    }
  }
  results.push(spaceMismatchReport);
  }

  const executableRouteKeys = new Set(protocolCells.map((cell) => `${cell.api_type}\u0000${cell.method}`));
  for (const manifestCase of buildStaticManifest().filter((testCase) =>
    testCase.case_id.startsWith("t1.route.api_type.") &&
    !executableRouteKeys.has(`${testCase.api_type}\u0000${testCase.method}`) &&
    wants(input, testCase.case_id)
  )) {
    results.push(await executeT1Probe({
      runId,
      caseId: manifestCase.case_id,
      method: manifestCase.method,
      apiType: manifestCase.api_type ?? undefined,
      failureClass: "preflight_failed",
      execute: async () => {
        const reason = manifestCase.api_type === "agent.computer_use"
          ? "agent.computer_use is explicitly outside the Beta 2.2 first-release Provider scope"
          : `the first-release Provider baseline exposes no official model for ${manifestCase.api_type}/${manifestCase.method}`;
        throw new Error(reason);
      },
    }));
  }

  const openaiA = mockInventories.find((item) => item.provider_instance_name.includes("dv-openai-a-"));
  const openaiB = mockInventories.find((item) => item.provider_instance_name.includes("dv-openai-b-"));
  const modelA = openaiA?.models.find((item) => item.provider_model_id === "gpt-5.6:reasoning-high");
  const modelB = openaiB?.models.find((item) => item.provider_model_id === modelA?.provider_model_id);
  const logicalModel = modelA && modelB ? "llm.gpt-pro" : undefined;
  if (!openaiA || !openaiB || !modelA || !modelB || !logicalModel) {
    throw new Error("history cases need two OpenAI mock instances with a shared LLM mount");
  }
  const historyRouteRequest = (
    caseId: string,
    overrides: Record<string, unknown> = {},
  ): Record<string, unknown> => ({
    request_id: `${runId}:${caseId}`,
    api_type: "llm",
    logical_model: logicalModel,
    requirements: {},
    disable: {},
    policy: {},
    ...overrides,
  });
  const sessionRoute = async (
    sessionId: string,
    caseId: string,
    overrides: Record<string, unknown> = {},
  ): Promise<Record<string, unknown>> => await session.aicc.call("route.resolve", historyRouteRequest(caseId, {
    ...overrides,
    session_id: sessionId,
  })) as Record<string, unknown>;
  const seedSession = async (sessionId: string, caseId: string): Promise<void> => {
    const seeded = await sessionRoute(sessionId, `${caseId}.seed`, {
      policy: { allowed_provider_instances: [openaiA.provider_instance_name] },
    });
    if (seeded.selected_exact_model !== modelA.exact_model) {
      throw new Error(`history seed selected ${String(seeded.selected_exact_model)}`);
    }
  };
  const pushHistory = async (
    caseId: string,
    execute: (sessionId: string) => Promise<string>,
  ): Promise<void> => {
    if (!wants(input, caseId)) return;
    const sessionId = `${runId}:${caseId}`;
    results.push(await executeT1Probe({
      runId,
      caseId,
      method: "route.resolve",
      apiType: "llm",
      failureClass: "routing_failed",
      execute: async () => {
        await seedSession(sessionId, caseId);
        return await execute(sessionId);
      },
    }));
  };

  await pushHistory("t1.history.same_session_reuses_exact_model", async (sessionId) => {
    const routed = await sessionRoute(sessionId, "t1.history.same_session_reuses_exact_model", {
      policy: { allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name] },
    });
    if (routed.selected_exact_model !== modelA.exact_model) {
      throw new Error(`same session selected ${String(routed.selected_exact_model)}, expected ${modelA.exact_model}`);
    }
    return `same session reused ${modelA.exact_model}`;
  });

  await pushHistory("t1.history.hard_constraint_overrides.provider_denied", async (sessionId) => {
    const routed = await sessionRoute(sessionId, "t1.history.hard_constraint_overrides.provider_denied", {
      policy: {
        allowed_provider_instances: [openaiB.provider_instance_name],
        blocked_provider_instances: [openaiA.provider_instance_name],
      },
    });
    if (routed.selected_exact_model !== modelB.exact_model) {
      throw new Error(`provider deny selected ${String(routed.selected_exact_model)}`);
    }
    return `provider deny overrode history and selected ${modelB.exact_model}`;
  });

  // Health is not a hard constraint: observed failures never move a session
  // off its previous exact model (aicc_router.md §11.5).
  await pushHistory("t1.history.health_keeps_exact_model", async (sessionId) => {
    const caseId = "t1.history.health_keeps_exact_model";
    try {
      await recordExactProviderFailures({
        session,
        mockControlUrl: input.mockControlUrl,
        pathPrefix: "/instance-a/",
        scenario: "connection_failed",
        cell: cellFor(openaiA, modelA, "llm", "chat.completions.create"),
        runId,
        caseId,
        attempts: 3,
        timeoutMs: input.timeoutMs,
      });
      const routed = await sessionRoute(sessionId, `${caseId}.after`, {
        policy: { allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name] },
      });
      if (routed.selected_exact_model !== modelA.exact_model) throw new Error(`observed failures moved the session to ${String(routed.selected_exact_model)}`);
      return `repeated failures left the session on ${modelA.exact_model}`;
    } finally {
      await setScenario(input.mockControlUrl, "success", "/instance-a/");
      await restartAicc(session, input);
    }
  });

  const remainingHistoryReasons = [
    "api_type_changed",
    "required_capability_changed",
    "disabled_capability_changed",
    "quota_exhausted",
    "budget_exhausted",
    "local_only_changed",
    "context_limit_exceeded",
    "output_limit_exceeded",
    "locked_policy_changed",
  ];
  for (const reason of remainingHistoryReasons) {
    const caseId = `t1.history.hard_constraint_overrides.${reason}`;
    await pushHistory(caseId, async (sessionId) => {
      if (reason === "api_type_changed") {
        const imageModel = openaiA.models.find((item) =>
          item.api_types.includes("image.txt2img") &&
          item.logical_mounts.some((mount) => mount.startsWith("image."))
        );
        const imageMount = imageModel?.logical_mounts.find((mount) => mount.startsWith("image.txt2img"));
        if (!imageModel || !imageMount) throw new Error("no image route exists");
        const routed = await sessionRoute(sessionId, caseId, {
          api_type: "image.txt2img",
          logical_model: imageMount,
        });
        if (routed.selected_exact_model === modelA.exact_model) throw new Error("LLM history crossed API type");
        return `API type change selected ${String(routed.selected_exact_model)}`;
      }
      if (reason === "quota_exhausted") {
        return await withExhaustedProviderQuota(session, openaiA.provider_instance_name, async () => {
          await assertQuotaCallUsesBackup(session, input, modelA.exact_model, openaiA.provider_instance_name, openaiB.provider_instance_name, `${runId}:${caseId}`, sessionId);
          return `token quota overrode session history before inference and selected ${modelB.exact_model}`;
        });
      }
      const overrides: Record<string, unknown> = {
        policy: {
          allowed_provider_instances: [openaiB.provider_instance_name],
          blocked_provider_instances: [openaiA.provider_instance_name],
        },
      };
      const mustReject = ["disabled_capability_changed", "budget_exhausted", "local_only_changed", "context_limit_exceeded", "output_limit_exceeded", "locked_policy_changed", "quota_exhausted"].includes(reason);
      if (reason === "required_capability_changed") overrides.requirements = { tool_call: true };
      if (reason === "disabled_capability_changed") {
        overrides.requirements = { vision: true };
        overrides.disable = { vision: true };
      }
      if (reason === "budget_exhausted") overrides.policy = { max_cost: { amount: 0, currency: "USD" } };
      if (reason === "local_only_changed") overrides.policy = { local_only: true };
      if (reason === "context_limit_exceeded") overrides.requirements = { min_context_tokens: 1_000_000_000 };
      if (reason === "output_limit_exceeded") overrides.estimated_output_tokens = 1_000_000_000;
      if (reason === "locked_policy_changed") {
        overrides.policy = { allowed_provider_instances: [openaiA.provider_instance_name] };
      }
      // The administrator locks the allow list to B after the history was
      // recorded; the request's [A] can only narrow it, so nothing is left.
      const routeWithPolicy = () => sessionRoute(sessionId, caseId, overrides);
      const lockToB = async <T>(execute: () => Promise<T>): Promise<T> => (await withAiccSettingsOverride({
        systemConfig: session.systemConfig,
        aicc: session.aicc,
        description: `T1 ${caseId}`,
        patch: (settings) => {
          const patched = structuredClone(settings);
          const routing = (patched.routing ?? {}) as Record<string, unknown>;
          routing.policy = {
            ...(routing.policy as Record<string, unknown> | undefined),
            allowed_provider_instances: { value: [openaiB.provider_instance_name], locked: true },
          };
          patched.routing = routing;
          return patched;
        },
        execute,
      })).result;
      try {
        const routed = reason === "locked_policy_changed" ? await lockToB(routeWithPolicy) : await routeWithPolicy();
        if (mustReject) throw new Error(`${reason} unexpectedly selected ${String(routed.selected_exact_model)}`);
        if (routed.selected_exact_model !== modelB.exact_model) throw new Error(`${reason} selected ${String(routed.selected_exact_model)}`);
        return `${reason} overrode history and selected ${modelB.exact_model}`;
      } catch (error) {
        if (mustReject && !String(error).includes("unexpectedly selected")) {
          return `${reason} overrode history and rejected ineligible candidates`;
        }
        throw error;
      }
    });
  }

  if (wants(input, "t1.history.sessions_do_not_leak")) {
    results.push(await executeT1Probe({
      runId,
      caseId: "t1.history.sessions_do_not_leak",
      method: "route.resolve",
      apiType: "llm",
      failureClass: "routing_failed",
      execute: async () => {
        const seedId = `${runId}:history-isolated-seed`;
        await seedSession(seedId, "t1.history.sessions_do_not_leak");
        const freshA = await sessionRoute(`${runId}:fresh-a`, "t1.history.sessions_do_not_leak.a", {
          policy: { allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name] },
        });
        const freshB = await sessionRoute(`${runId}:fresh-b`, "t1.history.sessions_do_not_leak.b", {
          policy: { allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name] },
        });
        if (freshA.selected_exact_model !== freshB.selected_exact_model) {
          throw new Error(`fresh sessions diverged: ${String(freshA.selected_exact_model)} / ${String(freshB.selected_exact_model)}`);
        }
        return `seeding ${seedId} did not alter two fresh sessions`;
      },
    }));
  }

  const fallbackA = mockInventories.find((inventory) => inventory.provider_instance_name.includes("dv-openai-a-"));
  const fallbackB = mockInventories.find((inventory) => inventory.provider_instance_name.includes("dv-openai-b-"));
  const fallbackModelA = fallbackA?.models.find((model) =>
    model.provider_model_id === "gpt-5.6:reasoning-high"
  );
  const fallbackModelB = fallbackModelA && fallbackB?.models.find((model) =>
    model.provider_model_id === fallbackModelA.provider_model_id
  );
  const fallbackLogicalModel = fallbackModelA && fallbackModelB ? "llm.gpt-pro" : undefined;
  if (!fallbackA || !fallbackB || !fallbackModelA || !fallbackModelB || !fallbackLogicalModel) {
    throw new Error("runtime boundary cases require two OpenAI Mock instances with a shared logical model");
  }
  const fallbackCell = cellFor(fallbackA, fallbackModelA, "llm", "chat.completions.create");
  const runtimeBoundaryCases = [
    { caseId: "t1.runtime_boundary.rate_limit_fallback", scenario: "rate_limit", expectsFallback: false, failureClass: "provider_runtime_failed" },
    { caseId: "t1.runtime_boundary.server_error_fallback", scenario: "provider_5xx", expectsFallback: false, failureClass: "provider_runtime_failed" },
    { caseId: "t1.runtime_boundary.connection_failure_fallback", scenario: "connection_failed", expectsFallback: false, failureClass: "provider_runtime_failed" },
    { caseId: "t1.runtime_boundary.timeout_fallback", scenario: "timeout_long", expectsFallback: false, failureClass: "provider_runtime_failed" },
    { caseId: "t1.runtime_boundary.malformed_response_rejected", scenario: "malformed_response", expectsFallback: false, failureClass: "provider_protocol_failed" },
    { caseId: "t1.runtime_boundary.wrong_mime_rejected", scenario: "wrong_mime", expectsFallback: false, failureClass: "resource_failed" },
    { caseId: "t1.runtime_boundary.missing_usage_rejected", scenario: "missing_usage", expectsFallback: false, failureClass: "usage_failed" },
  ] as const;
  for (const boundary of runtimeBoundaryCases) {
    if (!wants(input, boundary.caseId)) continue;
    const started = Date.now();
    const report: CaseReport = {
      run_id: runId,
      case_id: boundary.caseId,
      layer: "T1",
      status: "failed",
      provider_driver: fallbackA.provider_driver,
      provider_instance: fallbackA.provider_instance_name,
      exact_model: fallbackModelA.exact_model,
      api_type: "llm",
      method: "chat.completions.create",
      outbound_message_ids: [],
      artifact_ids: [],
      attempts: [],
    };
    await setScenario(input.mockControlUrl, boundary.scenario, "/instance-a/");
    const before = await mockRequestCount(input.mockControlUrl);
    try {
      const request = buildExactRequest({ cell: { ...fallbackCell, case_id: boundary.caseId }, runId, fixtures: {} });
      let initial: AiMethodResponse;
      if (boundary.expectsFallback) {
        request.model = { alias: fallbackLogicalModel };
        initial = await callLlmChatHelper(session.aicc, request) as AiMethodResponse;
        const selected = await routedCompletion(session, initial, started, input.timeoutMs);
        if (selected === fallbackModelA.exact_model) {
          throw new Error(`runtime failure did not move away from ${fallbackModelA.exact_model}`);
        }
        report.status = "passed";
        report.task_id = initial.task_id;
        report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "passed", diagnostic: `${boundary.scenario} switched to ${selected}`, estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
      } else {
        initial = await callChatCompletions(session.aicc, request) as AiMethodResponse;
        const value = await terminal(session, initial, Math.min(input.timeoutMs, 10_000));
        if (boundary.scenario === "missing_usage") {
          await auditSuccessfulTask({
            session,
            taskId: initial.task_id,
            exactModel: fallbackModelA.exact_model,
            providerInstance: fallbackA.provider_instance_name,
            startedAtMs: started,
            timeoutMs: input.timeoutMs,
          });
        }
        throw new Error(`AICC accepted ${boundary.scenario}: ${JSON.stringify(value)}`);
      }
    } catch (error) {
      if (boundary.expectsFallback) {
        report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "failed", failure_class: boundary.failureClass, diagnostic: String(error), estimated_cost_usd: 0, cost_status: "unknown" });
      } else if ((await mockRequestCount(input.mockControlUrl)) > before) {
        report.status = "passed";
        report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "passed", diagnostic: `${boundary.scenario} rejected after reaching Provider boundary: ${String(error)}`, estimated_cost_usd: 0, actual_cost_usd: 0, cost_status: "actual" });
      } else {
        report.attempts.push({ attempt: 1, started_at: new Date(started).toISOString(), elapsed_ms: Date.now() - started, status: "failed", failure_class: boundary.failureClass, diagnostic: `failure occurred before Provider boundary: ${String(error)}`, estimated_cost_usd: 0, cost_status: "not_called" });
      }
    } finally {
      await setScenario(input.mockControlUrl, "success", "/instance-a/");
    }
    if (!boundary.expectsFallback) {
      try {
        const recoveryRequest = buildExactRequest({
          cell: { ...fallbackCell, case_id: `${boundary.caseId}.health_recovery` },
          runId,
          fixtures: {},
        });
        const recovery = await callChatCompletions(session.aicc, recoveryRequest) as AiMethodResponse;
        await terminal(session, recovery, Math.min(input.timeoutMs, 10_000));
      } catch (error) {
        report.status = "failed";
        report.attempts.push({
          attempt: 2,
          started_at: new Date().toISOString(),
          elapsed_ms: 0,
          status: "failed",
          failure_class: "provider_runtime_failed",
          diagnostic: `Provider health recovery failed after ${boundary.scenario}: ${String(error)}`,
          estimated_cost_usd: 0,
          cost_status: "unknown",
        });
      }
    }
    results.push(report);
  }

  const probeCell = cells.find((cell) => cell.provider_driver === "openai" && cell.method === "chat.completions.create") ?? cells[0];
  // Gemini no longer ships a `predictLongRunning` video model: the Veo 3.1
  // previews were shut down on 2026-10-22 and Gemini Omni routes video through
  // `interactions.create`, i.e. immediate execution. The async lifecycle probe
  // therefore runs on MiniMax H3, which is still a native task.
  const asyncInventory = mockInventories.find((inventory) =>
    inventory.provider_driver === "minimax" &&
    inventory.models.some((model) => model.api_types.includes("video.generate"))
  );
  const asyncModel = asyncInventory?.models.find((model) =>
    model.api_types.includes("video.generate")
  );
  const asyncProbeCell = asyncInventory && asyncModel
    ? cellFor(asyncInventory, asyncModel, "video.generate", "video.generate")
    : undefined;
  const cancelProbeCell = cells.find((cell) =>
    cell.provider_driver === "fal" && cell.api_type === "image.upscale" && cell.method === "image.upscale"
  );
  const invokeProbe = async (caseId: string, scenario = "success"): Promise<AiMethodResponse> => {
    await setScenario(input.mockControlUrl, scenario);
    const request = buildExactRequest({
      cell: { ...probeCell, case_id: caseId },
      runId,
      fixtures: {},
    });
    return await callInference(session.aicc, probeCell.method, request) as AiMethodResponse;
  };
  const pushProbe = async (
    caseId: string,
    method: string,
    failureClass: CaseReport["attempts"][number]["failure_class"],
    execute: () => Promise<string | undefined>,
    apiType = "llm",
  ): Promise<void> => {
    if (!wants(input, caseId)) return;
    results.push(await executeT1Probe({
      runId,
      caseId,
      method,
      apiType: method.startsWith("service.") || method.startsWith("node-daemon.") ? undefined : apiType,
      failureClass,
      execute,
    }));
  };

  const invokeAsyncProbe = async (
    caseId: string,
    scenario: "async_success" | "async_failed" | "async_pending" = "async_success",
  ): Promise<AiMethodResponse> => {
    if (!asyncProbeCell) {
      const available = cells.filter((cell) =>
        cell.provider_driver === "google-gemini" || cell.api_type.startsWith("video.")
      ).map((cell) => ({
        driver: cell.provider_driver,
        model: cell.exact_model,
        api_type: cell.api_type,
        method: cell.method,
      }));
      throw new Error(`Mock inventory has no asynchronous video.generate cell; available=${JSON.stringify(available)}`);
    }
    await setScenario(input.mockControlUrl, scenario);
    const request = buildExactRequest({
      cell: { ...asyncProbeCell!, case_id: caseId },
      runId,
      fixtures: {},
    });
    return await callInference(session.aicc, asyncProbeCell!.method, request) as AiMethodResponse;
  };

  await pushProbe("t1.task.immediate_succeeded", probeCell.method, "task_lifecycle_failed", async () => {
    try {
      const initial = await invokeProbe("t1.task.immediate_succeeded");
      if (initial.status !== "succeeded") {
        throw new Error(`expected immediate succeeded, received ${initial.status}`);
      }
      return `immediate task ${initial.task_id} succeeded`;
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  });

  await pushProbe("t1.task.running_succeeded", asyncProbeCell?.method ?? "video.generate", "task_lifecycle_failed", async () => {
    try {
      const initial = await invokeAsyncProbe("t1.task.running_succeeded");
      if (initial.status !== "running") throw new Error(`expected running, received ${initial.status}`);
      await terminal(session, initial, input.timeoutMs);
      return `running task ${initial.task_id} reached succeeded`;
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  }, "video.generate");

  await pushProbe("t1.task.running_failed", asyncProbeCell?.method ?? "video.generate", "task_lifecycle_failed", async () => {
    try {
      const initial = await invokeAsyncProbe("t1.task.running_failed", "async_failed");
      if (initial.status !== "running") throw new Error(`expected running task, received ${initial.status}`);
      try {
        await terminal(session, initial, input.timeoutMs);
      } catch (error) {
        return `running task ${initial.task_id} reached failed: ${String(error).slice(0, 240)}`;
      }
      throw new Error("provider failure unexpectedly completed successfully");
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  }, "video.generate");

  await pushProbe("t1.task.cancelled", cancelProbeCell?.method ?? "image.upscale", "task_lifecycle_failed", async () => {
    if (!cancelProbeCell) throw new Error("Mock inventory has no cancellable FAL queue cell");
    try {
      await setScenario(input.mockControlUrl, "async_pending");
      const request = buildExactRequest({
        cell: { ...cancelProbeCell, case_id: "t1.task.cancelled" },
        runId,
        fixtures: {
          image: {
            kind: "base64",
            mime: "image/png",
            data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
          },
        },
      });
      const initial = await callInference(
        session.aicc,
        cancelProbeCell.method,
        request,
      ) as AiMethodResponse;
      if (initial.status !== "running") throw new Error(`expected cancellable running task, received ${initial.status}`);
      const cancelled = await session.aicc.call("cancel", { task_id: initial.task_id }) as Record<string, unknown>;
      if (cancelled.accepted !== true) throw new Error(`AICC did not accept cancellation: ${JSON.stringify(cancelled)}`);
      const deadline = Date.now() + Math.min(input.timeoutMs, 10_000);
      let lastTask: Record<string, unknown> = {};
      while (Date.now() < deadline) {
        const task = taskValue(await session.taskManager.call("get_task", { task_id: initial.task_id }));
        lastTask = task;
        if (task.phase === "Terminal") {
          if (task.outcome !== "Canceled") throw new Error(`cancelled task outcome was ${String(task.outcome)}`);
          return `task ${initial.task_id} reached Canceled`;
        }
        await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
      }
      throw new Error(`cancelled task did not reach Terminal/Cancelled; last=${JSON.stringify(lastTask)}`);
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  }, "image.upscale");

  await pushProbe("t1.task.unknown", "get_task", "task_lifecycle_failed", async () => {
    try {
      await session.taskManager.call("get_task", { task_id: `${runId}-unknown-task` });
    } catch (error) {
      return `unknown task rejected: ${String(error).slice(0, 240)}`;
    }
    throw new Error("unknown task unexpectedly returned a task object");
  });

  await pushProbe("t1.task.idempotency_conflict_different_body", probeCell.method, "task_lifecycle_failed", async () => {
    const before = await mockRequestCount(input.mockControlUrl);
    const cell = { ...probeCell, case_id: "t1.task.idempotency_conflict_different_body" };
    const firstRequest = buildExactRequest({ cell, runId, fixtures: {} });
    firstRequest.idempotency_key = `${runId}:task-idempotency-conflict`;
    const secondRequest = structuredClone(firstRequest);
    const payload = secondRequest.payload as {
      input_json?: { messages?: Array<{ content?: Array<{ type?: string; text?: string }> }> };
    };
    const textBlock = payload.input_json?.messages?.[0]?.content?.[0];
    if (!textBlock || textBlock.type !== "text") throw new Error("cannot mutate idempotency conflict request body");
    textBlock.text = `${textBlock.text ?? ""} different-body`;
    const first = await callInference(session.aicc, probeCell.method, firstRequest) as AiMethodResponse;
    try {
      await callInference(session.aicc, probeCell.method, secondRequest);
    } catch (error) {
      const message = String(error);
      if (!/409|conflict|idemp/i.test(message)) {
        throw new Error(`different-body idempotency rejection was not a conflict: ${message}`);
      }
      await terminal(session, first, input.timeoutMs);
      const providerCalls = await mockRequestCount(input.mockControlUrl) - before;
      if (providerCalls !== 1) throw new Error(`idempotency conflict caused ${providerCalls} Provider calls`);
      return `same key with a different body rejected before a second Provider call`;
    }
    throw new Error("same idempotency key with a different request body unexpectedly succeeded");
  });

  await pushProbe("t1.task.concurrent_idempotency", probeCell.method, "task_lifecycle_failed", async () => {
    const before = await mockRequestCount(input.mockControlUrl);
    const cell = { ...probeCell, case_id: "t1.task.concurrent_idempotency" };
    const request = buildExactRequest({ cell, runId, fixtures: {} });
    request.idempotency_key = `${runId}:task-concurrent-idempotency`;
    const responses = await Promise.all(
      Array.from({ length: 5 }, () =>
        callInference(session.aicc, probeCell.method, structuredClone(request)) as Promise<AiMethodResponse>
      ),
    );
    const taskIds = new Set(responses.map((response) => response.task_id));
    if (taskIds.size !== 1) throw new Error(`concurrent idempotency created ${taskIds.size} tasks`);
    await terminal(session, responses[0], input.timeoutMs);
    const providerCalls = await mockRequestCount(input.mockControlUrl) - before;
    if (providerCalls !== 1) throw new Error(`concurrent idempotency caused ${providerCalls} Provider calls`);
    return `five concurrent submissions converged on one task and one Provider call`;
  });

  await pushProbe("t1.task.concurrent_completion", probeCell.method, "task_lifecycle_failed", async () => {
    const before = await mockRequestCount(input.mockControlUrl);
    await setScenario(input.mockControlUrl, "async_success");
    try {
      const requests = Array.from({ length: 12 }, (_, index) => buildExactRequest({
        cell: { ...probeCell, case_id: `t1.task.concurrent_completion.${index + 1}` },
        runId,
        fixtures: {},
      }));
      const initial = await Promise.all(requests.map((request) =>
        callInference(session.aicc, probeCell.method, request) as Promise<AiMethodResponse>
      ));
      if (new Set(initial.map((item) => item.task_id)).size !== initial.length) {
        throw new Error("unique concurrent requests did not create unique tasks");
      }
      await Promise.all(initial.map((item) => terminal(session, item, input.timeoutMs)));
      const providerCalls = await mockRequestCount(input.mockControlUrl) - before;
      if (providerCalls !== initial.length) {
        throw new Error(`${initial.length} concurrent tasks caused ${providerCalls} Provider calls`);
      }
      return `${initial.length} independent tasks completed concurrently with one Provider call each`;
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  });

  await pushProbe("t1.task.terminal_idempotent", asyncProbeCell?.method ?? "video.generate", "task_lifecycle_failed", async () => {
    const initial = await invokeAsyncProbe("t1.task.terminal_idempotent");
    try {
      await terminal(session, initial, input.timeoutMs);
      const rawSnapshots = await Promise.all(Array.from({ length: 5 }, () =>
        session.taskManager.call("get_task", { task_id: initial.task_id }) as Promise<Record<string, unknown>>
      ));
      const snapshots = rawSnapshots.map(taskValue);
      const terminalState = snapshots.map((task) => JSON.stringify({
        phase: task.phase,
        outcome: task.outcome,
        result: task.result,
        error: task.error,
      }));
      if (new Set(terminalState).size !== 1 || snapshots.some((task) => task.phase !== "Terminal")) {
        throw new Error("repeated terminal reads observed a mutable or non-terminal task state");
      }
      return `terminal state remained immutable across five reads`;
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  }, "video.generate");

  await pushProbe("t1.task.reload_recovery", asyncProbeCell?.method ?? "video.generate", "task_lifecycle_failed", async () => {
    const initial = await invokeAsyncProbe("t1.task.reload_recovery");
    try {
      if (initial.status !== "running") throw new Error(`expected running task, received ${initial.status}`);
      await session.aicc.call("service.reload_settings", {});
      await terminal(session, initial, input.timeoutMs);
      return `running task ${initial.task_id} completed across settings reload`;
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  }, "video.generate");

  await pushProbe("t1.task.restart_recovery", "node-daemon.restart", "task_lifecycle_failed", async () => {
    const initial = await invokeAsyncProbe("t1.task.restart_recovery");
    if (initial.status !== "running") throw new Error(`expected running task, received ${initial.status}`);
    const pids = await restartAicc(session, input);
    await terminal(session, initial, input.timeoutMs);
    return `running task ${initial.task_id} recovered across AICC restart ${pids}`;
  });

  await pushProbe("t1.usage.success_once", probeCell.method, "usage_failed", async () => {
    const started = Date.now();
    try {
      const initial = await invokeProbe("t1.usage.success_once");
      await terminal(session, initial, input.timeoutMs);
      const events = await queryUsageEvents({
        aicc: session.aicc,
        startTimeMs: started - 1_000,
        endTimeMs: Date.now() + 1_000,
        taskIds: [initial.task_id],
      });
      if (events.length !== 1) throw new Error(`expected exactly one usage event, found ${events.length}`);
      return `one durable usage event recorded for ${initial.task_id}`;
    } finally {
      await setScenario(input.mockControlUrl, "success");
    }
  });

  await pushProbe("t1.usage.idempotent_no_double_charge", probeCell.method, "usage_failed", async () => {
    const started = Date.now();
    const before = await mockRequestCount(input.mockControlUrl);
    const cell = { ...probeCell, case_id: "t1.usage.idempotent_no_double_charge" };
    const request = buildExactRequest({ cell, runId, fixtures: {} });
    request.idempotency_key = `${runId}:usage-idempotent`;
    const first = await callInference(session.aicc, probeCell.method, request) as AiMethodResponse;
    const second = await callInference(session.aicc, probeCell.method, request) as AiMethodResponse;
    await terminal(session, first, input.timeoutMs);
    if (second.task_id !== first.task_id) throw new Error(`idempotent retry created ${first.task_id} and ${second.task_id}`);
    const after = await mockRequestCount(input.mockControlUrl);
    if (after - before !== 1) throw new Error(`idempotent retry caused ${after - before} Provider calls`);
    const events = await queryUsageEvents({ aicc: session.aicc, startTimeMs: started - 1_000, endTimeMs: Date.now() + 1_000, taskIds: [first.task_id] });
    if (events.length !== 1) throw new Error(`idempotent retry produced ${events.length} usage events`);
    return `one task, Provider call, and usage event for idempotent retry`;
  });

  await pushProbe("t1.usage.fallback_attempts_attributed", "helper.llm_chat", "usage_failed", async () => {
    const openaiA = mockInventories.find((item) => item.provider_instance_name.includes("dv-openai-a-"));
    const openaiB = mockInventories.find((item) => item.provider_instance_name.includes("dv-openai-b-"));
    const baseModelsA = openaiA?.models.filter((item) =>
      item.api_types.includes("llm") && !item.exact_model.split("@")[0].includes(":")
    ) ?? [];
    const modelA = baseModelsA.find((item) => item.provider_model_id === "gpt-5.6") ?? baseModelsA[0];
    const modelB = modelA && openaiB?.models.find((item) =>
      item.provider_model_id === modelA.provider_model_id &&
      item.api_types.includes("llm") &&
      !item.exact_model.split("@")[0].includes(":")
    );
    const logical = modelA && modelB ? "llm.gpt-pro" : undefined;
    if (!openaiA || !openaiB || !modelA || !modelB || !logical) throw new Error("fallback attribution needs the same base model and logical mount on two instances");
    // llm.chat is pinned to A's model with `same_model`: A's 429 survives one
    // same-model retry, the policy moves the call to B once, and trace and
    // usage name both (aicc_router.md §9.3).
    return await withUsecaseRoute(session, "llm.chat", { model: modelA.exact_model, on_unavailable: "same_model" }, async () => {
      const before = await mockRequestCount(input.mockControlUrl);
      try {
        await setScenario(input.mockControlUrl, "rate_limit", "/instance-a/");
        const request = buildExactRequest({ cell: { ...probeCell, case_id: "t1.usage.fallback_attempts_attributed" }, runId, fixtures: {} });
        request.model = { alias: "llm.chat" };
        request.policy = {
          allowed_provider_instances: [openaiA.provider_instance_name, openaiB.provider_instance_name],
        };
        const payload = request.payload as Record<string, unknown>;
        const requestInput = payload.input_json as Record<string, unknown>;
        const requestOptions = payload.options as Record<string, unknown>;
        const route = await session.aicc.call("route.resolve", {
          request_id: `${runId}:t1.usage.fallback_attempts_attributed.route`,
          api_type: "llm",
          logical_model: "llm.chat",
          requirements: {},
          disable: {},
          policy: { ...request.policy as Record<string, unknown>, explain: true },
          session_id: requestOptions.session_id,
          estimated_output_tokens: requestInput.max_output_tokens,
        }) as Record<string, unknown>;
        if (route.selected_exact_model !== modelA.exact_model) {
          throw new Error(`usecase layer did not route llm.chat to ${modelA.exact_model}: ${JSON.stringify(route)}`);
        }
        let initial: AiMethodResponse;
        try {
          initial = await callLlmChatHelper(session.aicc, request) as AiMethodResponse;
        } catch (error) {
          throw new Error(`helper did not switch after ${JSON.stringify(route)}: ${String(error)}`);
        }
        await terminal(session, initial, input.timeoutMs);
        const providerCalls = await mockRequestCount(input.mockControlUrl) - before;
        if (providerCalls !== 3) {
          throw new Error(`same_model switch caused ${providerCalls} Provider calls; expected primary, one same-model retry, and backup`);
        }
        const traces = await queryRouteTraces({ aicc: session.aicc, startTimeMs: Date.now() - input.timeoutMs - 2_000, endTimeMs: Date.now() + 1_000, taskIds: [initial.task_id] });
        const traceText = JSON.stringify(traces);
        if (
          traces.length !== 1 || !traceText.includes('"kind":"unavailable"') ||
          !traceText.includes(modelA.exact_model) || !traceText.includes(modelB.exact_model)
        ) {
          throw new Error(`route trace did not record the same_model switch from A to B: ${traceText}`);
        }
        const events = await queryUsageEvents({
          aicc: session.aicc,
          startTimeMs: Date.now() - input.timeoutMs - 2_000,
          endTimeMs: Date.now() + 1_000,
          taskIds: [initial.task_id],
        });
        const usageText = JSON.stringify(events);
        if (
          events.length !== 1 || !usageText.includes(openaiB.provider_instance_name) ||
          (events[0] as { fallback_from?: unknown }).fallback_from !== modelA.exact_model
        ) {
          throw new Error(`usage was not attributed to the backup with fallback_from: ${usageText}`);
        }
        return `primary failure, same-model retry, and the same_model backup were attributed for task ${initial.task_id}`;
      } finally {
        await setScenario(input.mockControlUrl, "success", "/instance-a/");
      }
    });
  });

  const expectAuthRejected = async (token: string | null, label: string): Promise<string> => {
    const { buckyos } = await import("buckyos");
    const client = new buckyos.kRPCClient(`${input.gatewayUrl}/kapi/aicc`, token) as RpcClient;
    try {
      await client.call("models.list", {});
    } catch (error) {
      return `${label} rejected: ${String(error).slice(0, 180)}`;
    }
    throw new Error(`${label} unexpectedly accessed AICC`);
  };
  await pushProbe("t1.security.no_token", "models.list", "security_failed", () => expectAuthRejected(null, "missing token"));
  await pushProbe("t1.security.invalid_token", "models.list", "security_failed", () => expectAuthRejected("invalid-aicc-dv-token", "invalid token"));
  await pushProbe("t1.security.expired_token", "models.list", "security_failed", () => expectAuthRejected("eyJhbGciOiJub25lIn0.eyJleHAiOjF9.", "expired token"));
  const otherTenantToken = (): string => {
    if (!input.otherTenantSessionToken) {
      throw new SkipCase("auth.other_tenant_session_token is not configured; second-tenant isolation was not executed");
    }
    return input.otherTenantSessionToken;
  };
  await pushProbe("t1.security.cross_tenant", "get_task", "security_failed", async () => {
    const token = otherTenantToken();
    const initial = await invokeProbe("t1.security.cross_tenant");
    await terminal(session, initial, input.timeoutMs);
    const { buckyos } = await import("buckyos");
    const otherTaskManager = new buckyos.kRPCClient(
      `${input.gatewayUrl}/kapi/task-manager`,
      token,
    ) as RpcClient;
    try {
      await otherTaskManager.call("get_task", { task_id: initial.task_id });
    } catch (error) {
      return `secondary tenant rejected for task ${initial.task_id}: ${String(error).slice(0, 180)}`;
    }
    throw new Error("secondary tenant unexpectedly read the primary tenant task");
  });

  await pushProbe("t1.security.cross_tenant_task_cancel", "request_control", "security_failed", async () => {
    const token = otherTenantToken();
    const { buckyos } = await import("buckyos");
    let initial: AiMethodResponse | undefined;
    try {
      initial = await invokeAsyncProbe("t1.security.cross_tenant_task_cancel", "async_pending");
      if (initial.status !== "running") throw new Error(`expected running task, received ${initial.status}`);
      const otherAicc = new buckyos.kRPCClient(`${input.gatewayUrl}/kapi/aicc`, token) as RpcClient;
      try {
        await otherAicc.call("cancel", { task_id: initial.task_id });
      } catch (error) {
        return `secondary tenant rejected while cancelling ${initial.task_id}: ${String(error).slice(0, 180)}`;
      }
      throw new Error("secondary tenant unexpectedly cancelled the primary tenant task");
    } finally {
      if (initial?.status === "running") {
        try {
          await session.aicc.call("cancel", { task_id: initial.task_id });
        } catch {}
      }
      await setScenario(input.mockControlUrl, "success");
    }
  });

  await pushProbe("t1.security.cross_tenant_usage", "usage.query", "security_failed", async () => {
    const token = otherTenantToken();
    const initial = await invokeProbe("t1.security.cross_tenant_usage");
    await terminal(session, initial, input.timeoutMs);
    const { buckyos } = await import("buckyos");
    const otherAicc = new buckyos.kRPCClient(`${input.gatewayUrl}/kapi/aicc`, token) as RpcClient;
    try {
      const visible = await queryUsageEvents({
        aicc: otherAicc,
        startTimeMs: Date.now() - input.timeoutMs - 2_000,
        endTimeMs: Date.now() + 1_000,
        taskIds: [initial.task_id],
      });
      if (visible.length > 0) throw new Error("secondary tenant unexpectedly read primary usage events");
      return `secondary tenant usage query returned no events for ${initial.task_id}`;
    } catch (error) {
      if (/unexpectedly read/.test(String(error))) throw error;
      return `secondary tenant usage query rejected: ${String(error).slice(0, 180)}`;
    }
  });

  await pushProbe("t1.security.cross_tenant_message", "msg.list_session", "security_failed", async () => {
    const token = otherTenantToken();
    const { buckyos } = await import("buckyos");
    const primaryDid = session.userId.startsWith("did:") ? session.userId : `did:bns:${session.userId}`;
    const primaryMsgCenter = new buckyos.kRPCClient(`${input.gatewayUrl}/kapi/msg-center`, session.sessionToken) as RpcClient;
    const otherMsgCenter = new buckyos.kRPCClient(`${input.gatewayUrl}/kapi/msg-center`, token) as RpcClient;
    const created = await primaryMsgCenter.call("msg.create_session", {
      owner: primaryDid,
      peer_did: "did:web:jarvis.test.buckyos.io",
      title: `AICC T1 isolation ${runId}`,
    }) as { session_id?: unknown };
    if (typeof created.session_id !== "string" || !created.session_id) {
      throw new Error(`msg.create_session returned no session_id: ${JSON.stringify(created)}`);
    }
    const sessionId = created.session_id;
    try {
      try {
        await otherMsgCenter.call("msg.list_session", {
          owner: primaryDid,
          session_id: sessionId,
          limit: 100,
          descending: false,
          with_object: true,
        });
      } catch (error) {
        return `secondary tenant message query rejected: ${String(error).slice(0, 180)}`;
      }
      throw new Error("secondary tenant unexpectedly read a primary tenant session");
    } finally {
      await primaryMsgCenter.call("msg.delete_session", { owner: primaryDid, session_id: sessionId });
    }
  });

  await pushProbe("t1.security.cross_tenant_object", "ndm.open_reader", "security_failed", async () => {
    const token = otherTenantToken();
    const artifactCell: MatrixCell = {
      ...embeddingCell,
      case_id: "t1.security.cross_tenant_object",
      variant: "embedding_large_artifact",
    };
    const request = buildExactRequest({
      cell: artifactCell,
      runId,
      fixtures: {},
    });
    const initial = await callInference(session.aicc, "embedding.text", request) as AiMethodResponse;
    const completed = await terminal(session, initial, input.timeoutMs);
    const objId = namedObjectId(completed);
    if (!objId) throw new SkipCase("AICC Mock image result did not expose a Named Object ID");
    const { buckyos } = await import("buckyos");
    const otherAicc = new buckyos.kRPCClient(`${input.gatewayUrl}/kapi/aicc`, token) as RpcClient;
    try {
      await otherAicc.call("embedding.text", {
        exact_model: embeddingModel.exact_model,
        execution_mode: "immediate",
        idempotency_key: `${runId}:cross-tenant-object-read`,
        items: [{
          type: "resource",
          id: "foreign-artifact",
          resource: { kind: "named_object", obj_id: objId },
        }],
      });
    } catch (error) {
      return `secondary tenant AICC artifact read rejected: ${String(error).slice(0, 180)}`;
    }
    throw new Error("secondary tenant unexpectedly used primary AICC Named Object artifact");
  }, "embedding.text");

  await pushProbe("t1.security.rbac_admin_method", "service.reload_settings", "security_failed", async () => {
    const token = otherTenantToken();
    const { buckyos } = await import("buckyos");
    const otherAicc = new buckyos.kRPCClient(`${input.gatewayUrl}/kapi/aicc`, token) as RpcClient;
    try {
      await otherAicc.call("service.reload_settings", {});
    } catch (error) {
      return `non-admin secondary tenant rejected for reload_settings: ${String(error).slice(0, 180)}`;
    }
    throw new Error("non-admin secondary tenant unexpectedly invoked service.reload_settings");
  });

  await pushProbe("t1.config.reload_valid", "service.reload_settings", "assertion_failed", async () => {
    const before = inventories(await session.aicc.call("models.list", {})).map((item) => item.provider_instance_name).sort();
    await session.aicc.call("service.reload_settings", {});
    const after = inventories(await session.aicc.call("models.list", {})).map((item) => item.provider_instance_name).sort();
    if (JSON.stringify(before) !== JSON.stringify(after)) throw new Error("valid reload changed Provider inventory");
    return `valid reload preserved ${after.length} Provider instances`;
  });

  await pushProbe("t1.config.reload_invalid_keeps_old", "service.reload_settings", "assertion_failed", async () => {
    const raw = await session.systemConfig.call("sys_config_get", { key: "services/aicc/settings" });
    const backup = configValue(raw).serialized;
    let reloadRejected = false;
    try {
      await session.systemConfig.call("sys_config_set", { key: "services/aicc/settings", value: "{" });
      try {
        await session.aicc.call("service.reload_settings", {});
      } catch {
        reloadRejected = true;
      }
      const inventory = inventories(await session.aicc.call("models.list", {}));
      if (!reloadRejected) throw new Error("invalid settings reload unexpectedly succeeded");
      if (inventory.length === 0) throw new Error("invalid reload discarded the previous inventory");
      return `invalid reload rejected and previous ${inventory.length}-instance inventory remained active`;
    } finally {
      await session.systemConfig.call("sys_config_set", { key: "services/aicc/settings", value: backup });
      await session.aicc.call("service.reload_settings", {});
    }
  });

  await pushProbe("t1.config.provider_instance_isolation", "models.list", "assertion_failed", async () => {
    const openaiInstances = mockInventories.filter((item) => item.provider_driver === "openai");
    if (openaiInstances.length !== 2) throw new Error(`expected two isolated OpenAI instances, found ${openaiInstances.length}`);
    const names = new Set(openaiInstances.map((item) => item.provider_instance_name));
    if (names.size !== 2 || openaiInstances.some((item) => item.models.length === 0)) {
      throw new Error("OpenAI instance inventories are not independently addressable");
    }
    return `isolated inventories: ${[...names].join(", ")}`;
  });

  const withCurrentSettingsPatch = async <T>(
    patch: (settings: Record<string, unknown>) => Record<string, unknown>,
    execute: () => Promise<T>,
  ): Promise<T> => {
    const raw = await session.systemConfig.call("sys_config_get", { key: "services/aicc/settings" });
    const backup = configValue(raw);
    try {
      const next = patch(structuredClone(backup.parsed));
      await session.systemConfig.call("sys_config_set", {
        key: "services/aicc/settings",
        value: JSON.stringify(next),
      });
      await session.aicc.call("service.reload_settings", {});
      return await execute();
    } finally {
      await session.systemConfig.call("sys_config_set", {
        key: "services/aicc/settings",
        value: backup.serialized,
      });
      await session.aicc.call("service.reload_settings", {});
    }
  };
  const providersIn = (settings: Record<string, unknown>): Array<Record<string, unknown>> => {
    if (!Array.isArray(settings.providers)) throw new Error("AICC settings have no providers");
    return settings.providers as Array<Record<string, unknown>>;
  };
  const openaiInstancesIn = (settings: Record<string, unknown>): Array<Record<string, unknown>> =>
    providersIn(settings).filter((provider) =>
      provider.provider_profile_id === "openai"
    );
  const waitForProvider = async (name: string, present: boolean): Promise<void> => {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline) {
      const names = inventories(await session.aicc.call("models.list", {}))
        .map((item) => item.provider_instance_name);
      if (names.includes(name) === present) return;
      await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
    }
    throw new Error(`Provider ${name} did not become ${present ? "visible" : "absent"}`);
  };
  const addedProviderName = `dv-openai-added-${runId.replace(/[^a-zA-Z0-9_-]/g, "-")}`;
  const addProvider = (settings: Record<string, unknown>): Record<string, unknown> => {
    const instances = openaiInstancesIn(settings);
    const template = instances.find((item) =>
      String(item.provider_instance_name).includes("dv-openai-a-")
    );
    if (!template) throw new Error("cannot find Mock OpenAI template instance");
    providersIn(settings).push({
      ...structuredClone(template),
      provider_instance_name: addedProviderName,
      credentials: { api_token: { inline_secret: `mock-added-${runId}` } },
      base_url: `${mockBaseUrl}/instance-a/v1`,
    });
    return settings;
  };

  await pushProbe("t1.config.provider_add_refresh", "service.reload_settings", "assertion_failed", async () => {
    await withCurrentSettingsPatch(addProvider, async () => {
      await waitForProvider(addedProviderName, true);
      const added = inventories(await session.aicc.call("models.list", {}))
        .find((item) => item.provider_instance_name === addedProviderName);
      if (!added?.models.some((model) => model.provider_model_id === "gpt-5.6")) {
        throw new Error("added Provider inventory did not refresh its discovered model");
      }
    });
    await waitForProvider(addedProviderName, false);
    return `Provider add refreshed inventory and transaction restore removed ${addedProviderName}`;
  });

  await pushProbe("t1.config.provider_validate_rejects_duplicate", "service.reload_settings", "assertion_failed", async () => {
    const before = inventories(await session.aicc.call("models.list", {}))
      .map((item) => item.provider_instance_name).sort();
    let rejected = false;
    try {
      await withCurrentSettingsPatch((settings) => {
        const instances = openaiInstancesIn(settings);
        providersIn(settings).push(structuredClone(instances[0]));
        return settings;
      }, async () => {});
    } catch (error) {
      rejected = true;
      if (!/duplicate|instance|config|settings/i.test(String(error))) {
        throw new Error(`duplicate Provider validation returned an unexpected error: ${String(error)}`);
      }
    }
    if (!rejected) throw new Error("duplicate Provider instance unexpectedly passed validation");
    const after = inventories(await session.aicc.call("models.list", {}))
      .map((item) => item.provider_instance_name).sort();
    if (JSON.stringify(before) !== JSON.stringify(after)) {
      throw new Error("rejected duplicate Provider mutation changed active inventory");
    }
    return "duplicate Provider instance was rejected and active inventory was preserved";
  });

  await pushProbe("t1.config.provider_delete_isolation", "service.reload_settings", "assertion_failed", async () => {
    const preserved = mockInventories.filter((item) => item.provider_driver === "openai")
      .map((item) => item.provider_instance_name).sort();
    await withCurrentSettingsPatch(addProvider, async () => {
      await waitForProvider(addedProviderName, true);
      const raw = await session.systemConfig.call("sys_config_get", { key: "services/aicc/settings" });
      const current = configValue(raw).parsed;
      current.providers = (current.providers as Array<Record<string, unknown>>).filter((item) =>
        item.provider_instance_name !== addedProviderName
      );
      await session.systemConfig.call("sys_config_set", {
        key: "services/aicc/settings",
        value: JSON.stringify(current),
      });
      await session.aicc.call("service.reload_settings", {});
      await waitForProvider(addedProviderName, false);
      const remaining = inventories(await session.aicc.call("models.list", {}))
        .map((item) => item.provider_instance_name);
      if (preserved.some((name) => !remaining.includes(name))) {
        throw new Error("deleting one Provider instance removed a preserved sibling");
      }
    });
    return `deleting ${addedProviderName} preserved both original OpenAI instances`;
  });

  await pushProbe("t1.config.provider_update_rollback", "service.reload_settings", "assertion_failed", async () => {
    const original = mockInventories.find((item) =>
      item.provider_instance_name.includes("dv-openai-a-")
    );
    if (!original) throw new Error("missing original OpenAI A instance");
    let rejected = false;
    try {
      await withCurrentSettingsPatch((settings) => {
        const target = openaiInstancesIn(settings).find((item) =>
          item.provider_instance_name === original.provider_instance_name
        );
        if (!target) throw new Error("cannot find Provider instance to update");
        target.base_url = "not-a-valid-provider-url";
        return settings;
      }, async () => {});
    } catch {
      rejected = true;
    }
    await waitForProvider(original.provider_instance_name, true);
    const request = buildExactRequest({
      cell: { ...probeCell, exact_model: original.models.find((item) => item.api_types.includes("llm"))!.exact_model, case_id: "t1.config.provider_update_rollback" },
      runId,
      fixtures: {},
    });
    await terminal(
      session,
      await callInference(session.aicc, probeCell.method, request) as AiMethodResponse,
      input.timeoutMs,
    );
    return `${rejected ? "invalid update rejected" : "invalid update restored"}; original Provider remained callable after rollback`;
  });

  // ── Configuration subscription (design/arch/config_feed.md): a test publisher signs
  // a publish folder with `config-feed`, a static server serves it, the publisher
  // key and source go into the node-local test file (or system-config through
  // Control Panel), and every step goes through `metadata_feed.check_now`. ──
  const feedCaseIds = [
    "t1.config.config_feed.accept_and_route",
    "t1.config.config_feed.mirror_unchanged",
    "t1.config.config_feed.reject_tampered_and_replayed",
    "t1.config.config_feed.reject_untrusted_publisher",
    "t1.config.config_feed.trust_order",
    "t1.config.config_feed.republish_rollback",
    "t1.config.config_feed.local_override_shadows",
  ];
  if (feedCaseIds.some((caseId) => wants(input, caseId))) {
    const feedAdmin = session.aicc;
    const feedProviderName = `dv-feed-openai-${runId.replace(/[^a-zA-Z0-9_-]/g, "-")}`;
    const feedTimeout = input.timeoutMs;
    const cli = new ConfigFeedCli({ binary: input.configFeedBinary || undefined });
    let feedWork: string | undefined;
    let feedServer: StaticFeedServer | undefined;
    let feedSettings: FeedSettingsWriter | undefined;
    let restoreFeedOverrides: ((refreshed?: RpcClient) => Promise<void>) | undefined;
    let primary: FeedPublisher | undefined;
    let stranger: FeedPublisher | undefined;
    let primaryUrl = "";
    let replayRoot = "";
    let replayIat = 0;
    let accepted: PublishedSnapshot | undefined;
    let acceptedPhase: FeedPhase = "v1";
    let setupError: unknown;
    let feedProviderAdded = false;
    const otherPhase = (phase: FeedPhase): FeedPhase => phase === "v1" ? "v2" : "v1";
    const sourceOf = (url: string): FeedSourceSetting => ({ url, interval_secs: 3600 });
    const register = async (publishers: PublisherEntry[], urls: string[]) => {
      await feedSettings!.apply({ publishers, sources: urls.map(sourceOf) });
    };
    const itemIat = (snapshot: PublishedSnapshot, kind: string, id: string) => {
      const entry = snapshot.items.find((item) => item.kind === kind && item.id === id);
      if (!entry) throw new Error(`snapshot ${snapshot.iat} has no ${kind}/${id}`);
      return entry;
    };
    /** Publishes `phase` from the primary publisher and takes it through `check_now`. */
    const acceptPrimary = async (phase: FeedPhase): Promise<PublishedSnapshot> => {
      const files: FeedSourceFile[] = await buildDynamicCatalogItems(phase);
      const snapshot = await primary!.publish(files);
      await register([primary!.entry], [primaryUrl]);
      const result = await metadataFeedCheckNow(feedAdmin);
      expectSnapshotTaken(result, primaryUrl, primary!.did, snapshot.iat);
      await waitMetadataConverged(feedAdmin, result.report.generation, feedTimeout);
      const items = await metadataItems(feedAdmin);
      for (const file of files) {
        const item = requireItem(items, file.kind, file.id);
        const published = itemIat(snapshot, file.kind, file.id);
        if (!isFromPublisher(item, primary!.did) || item.obj_id !== published.obj_id || item.iat !== published.iat) {
          throw new Error(`${file.kind}/${file.id} is not the published item: ${JSON.stringify(item)}`);
        }
      }
      accepted = snapshot;
      acceptedPhase = phase;
      return snapshot;
    };
    /** Setup and the first accepted snapshot (v1); every config_feed case starts here. */
    const ensureFeed = async (): Promise<void> => {
      if (setupError) throw new SkipCase(`config feed setup failed earlier: ${String(setupError)}`);
      if (accepted) return;
      try {
        const items = await buildDynamicCatalogItems("v1");
        feedWork = await createFeedWorkRoot(runId);
        primary = await FeedPublisher.create({
          cli,
          workRoot: feedWork,
          name: "primary",
          did: testPublisherDid(runId, "primary"),
          trust: PRIMARY_TEST_TRUST,
        });
        feedServer = await StaticFeedServer.start({
          bindHost: input.configFeedBindHost,
          publicHost: input.configFeedPublicHost,
        });
        primaryUrl = feedServer.mount("primary", primary.feedRoot);
        restoreFeedOverrides = await isolateMetadataOverrides({
          systemConfig: adminSystemConfig,
          localRoot: join(input.systemRoot, LOCAL_METADATA_RELATIVE_DIR),
          items,
        });
        await feedAdmin.call("service.reload_settings", {});
        feedSettings = input.configFeedSettings === "control_panel"
          ? await ControlPanelFeedSettings.open(await controlPanelClient(input.gatewayUrl, session.sessionToken))
          : await LocalTestFileSettings.open(input.systemRoot);
        const v1 = await acceptPrimary("v1");
        replayRoot = await primary.copyFolder("replay-v1");
        replayIat = v1.iat;
        const status = await metadataFeedStatus(feedAdmin);
        const publisher = publisherStatus(status, primary.did);
        if (publisher?.origin !== feedSettings.origin || publisher.trust !== PRIMARY_TEST_TRUST || publisher.trust_in_effect !== PRIMARY_TEST_TRUST) {
          throw new Error(`publisher status does not show the registered entry: ${JSON.stringify(publisher)}`);
        }
        const source = status.feed.sources.find((item) => item.url === primaryUrl);
        if (source?.origin !== feedSettings.origin || source.last_success_at === null) {
          throw new Error(`source status does not show the registered address: ${JSON.stringify(source)}`);
        }
        const credentialed = feedServer.credentialedRequests();
        if (credentialed.length > 0) {
          throw new Error(`feed requests carried credentials: ${JSON.stringify(credentialed.map((r) => r.path))}`);
        }
        if (!feedServer.requests.some((request) => request.path === "/primary/aicc/stable/snapshot.jwt")) {
          throw new Error("AICC never fetched the snapshot from the test source");
        }
      } catch (error) {
        setupError = error;
        throw error;
      }
    };
    /** The inventory and catalog show `phase`; with a Provider on the feed-only profile, route and call it. */
    const assertPhase = async (phase: FeedPhase, providerName?: string) => {
      const mount = phase === "v1" ? FEED_TEST_MOUNT_V1 : FEED_TEST_MOUNT_V2;
      const stale = phase === "v1" ? FEED_TEST_MOUNT_V2 : FEED_TEST_MOUNT_V1;
      const status = await waitMetadataConverged(feedAdmin, 0, feedTimeout);
      const catalog = await session.aicc.call("provider.catalog", {}) as {
        generation?: unknown;
        providers?: Array<Record<string, unknown>>;
      };
      if (catalog.generation !== status.generation) {
        throw new Error(`provider.catalog generation ${String(catalog.generation)} != metadata generation ${status.generation}`);
      }
      const known = catalog.providers?.find((provider) => provider.provider_profile_id === FEED_TEST_PROFILE_ID);
      if (known?.display_name !== feedTestDisplayName(phase)) {
        throw new Error(`the feed-only Known Provider is not ${phase}: ${JSON.stringify(known)}`);
      }
      const openAi = inventories(await session.aicc.call("models.list", {})).find((inventory) =>
        inventory.provider_instance_name === mockInventories.find((item) => item.provider_driver === "openai")
          ?.provider_instance_name
      );
      const large = openAi?.models.find((model) => model.provider_model_id === "text-embedding-3-large");
      if (!large?.logical_mounts.includes(mount) || large.logical_mounts.includes(stale)) {
        throw new Error(`the published Model Driver mount ${mount} is not in the OpenAI inventory: ${JSON.stringify(large)}`);
      }
      const small = openAi?.models.some((model) =>
        model.provider_model_id === "text-embedding-3-small" && model.api_types.includes("embedding.text")
      );
      if (small !== (phase === "v2")) {
        throw new Error(`text-embedding-3-small should ${phase === "v2" ? "" : "not "}be routable in ${phase}`);
      }
      if (!providerName) return;
      await waitForProvider(providerName, true);
      const inventory = inventories(await session.aicc.call("models.list", {}))
        .find((item) => item.provider_instance_name === providerName);
      if (!inventory?.models.some((model) => model.logical_mounts.includes(mount))) {
        throw new Error(`the Provider on the feed-only profile did not inherit ${mount}`);
      }
      await setScenario(input.mockControlUrl, "success");
      const before = await mockRequestCount(input.mockControlUrl);
      await withMockQuotaTruth({
        systemConfig: adminSystemConfig,
        refreshSystemConfig: () => loginRefreshingSudoSystemConfig({
          gatewayUrl: input.gatewayUrl,
          username: input.username,
          password: input.password,
          appId: input.appId,
        }),
        userId: session.userId,
        appId: "system:control-panel",
        inventories: [inventory],
        execute: async () => {
          const routed = await session.aicc.call("route.resolve", {
            request_id: `${runId}:config-feed-${phase}-route`,
            api_type: "embedding.text",
            logical_model: mount,
            requirements: {},
            disable: {},
            policy: { allowed_provider_instances: [providerName] },
          }) as Record<string, unknown>;
          if (routed.provider_instance_name !== providerName || typeof routed.selected_exact_model !== "string") {
            throw new Error(`${mount} did not route to ${providerName}: ${JSON.stringify(routed)}`);
          }
          const initial = await callInference(session.aicc, "embedding.text", buildExactRequest({
            cell: {
              case_id: `t1.config.config_feed.accept_and_route.${phase}`,
              provider_driver: inventory.provider_driver,
              provider_instance: providerName,
              exact_model: String(routed.selected_exact_model),
              provider_model_id: "text-embedding-3-large",
              api_type: "embedding.text",
              method: "embedding.text",
              baseline_status: "active",
              input_kinds: ["text"],
              output_kinds: ["embedding"],
              source_urls: [],
            },
            runId,
            fixtures: {},
          })) as AiMethodResponse;
          await terminal(session, initial, feedTimeout);
        },
      });
      if (await mockRequestCount(input.mockControlUrl) <= before) {
        throw new Error(`${phase} feed-routed inference did not reach the Provider Mock`);
      }
    };
    /** Polls `metadata_items.list` until `(kind, id)` satisfies `accept` (local layers reload asynchronously). */
    const waitItem = async (kind: string, id: string, accept: (item: MetadataItem) => boolean) => {
      const deadline = Date.now() + feedTimeout;
      let last: MetadataItem | undefined;
      while (Date.now() < deadline) {
        last = requireItem(await metadataItems(feedAdmin), kind, id);
        if (accept(last)) return last;
        await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
      }
      throw new Error(`${kind}/${id} did not reach the expected origin: ${JSON.stringify(last)}`);
    };
    const deleteFeedProvider = async () => {
      if (!feedProviderAdded) return;
      await session.aicc.call("provider.delete", { provider_instance_name: feedProviderName });
      await waitForProvider(feedProviderName, false);
      feedProviderAdded = false;
    };

    try {
      await pushProbe("t1.config.config_feed.accept_and_route", "metadata_feed.check_now", "assertion_failed", async () => {
        await ensureFeed();
        if (acceptedPhase !== "v1") await acceptPrimary("v1");
        const dynamicProvider = {
          provider_instance_name: feedProviderName,
          provider_type: "cloud_api",
          provider_profile_id: FEED_TEST_PROFILE_ID,
          protocol_adapter_id: "openai-responses",
          provider_rules_id: FEED_TEST_RULES_ID,
          base_url: `${mockBaseUrl}/instance-a/v1`,
          credentials: { api_token: { inline_secret: `feed-mock-${runId}` } },
          auto_sync_models: true,
        };
        try {
          await assertPhase("v1");
          const validation = await session.aicc.call("provider.validate", dynamicProvider) as Record<string, unknown>;
          if (
            validation.base_url_reachable !== true || validation.auth_valid !== true ||
            (Array.isArray(validation.errors) && validation.errors.length > 0) ||
            (Array.isArray(validation.error_details) && validation.error_details.length > 0)
          ) {
            throw new Error(`Provider on the feed-only profile failed validation: ${JSON.stringify(validation)}`);
          }
          await session.aicc.call("provider.add", dynamicProvider);
          feedProviderAdded = true;
          await assertPhase("v1", feedProviderName);
          const v2 = await acceptPrimary("v2");
          await assertPhase("v2", feedProviderName);
          return `snapshots ${replayIat}/${v2.iat} from ${primary!.did} accepted from ${primaryUrl}; existing items modified, a model removed and restored, feed-only Provider Rules and Known Provider routed to ${feedProviderName} and reached the Mock`;
        } finally {
          await deleteFeedProvider();
        }
      });

      await pushProbe("t1.config.config_feed.mirror_unchanged", "metadata_feed.check_now", "assertion_failed", async () => {
        await ensureFeed();
        const mirrorUrl = feedServer!.mount("mirror", primary!.feedRoot);
        try {
          await register([primary!.entry], [primaryUrl, mirrorUrl]);
          const { report } = await checkNowUnchanged(feedAdmin);
          for (const url of [primaryUrl, mirrorUrl]) {
            const outcome = expectOutcome(report, url, "unchanged");
            if (outcome.publisher !== primary!.did || outcome.snapshot_iat !== accepted!.iat) {
              throw new Error(`${url} did not report the accepted snapshot: ${JSON.stringify(outcome)}`);
            }
          }
          if (!feedServer!.requests.some((request) => request.path === "/mirror/aicc/stable/snapshot.jwt")) {
            throw new Error("AICC never fetched the mirror");
          }
          return `the same signed folder from ${mirrorUrl} was taken once (unchanged, snapshot ${accepted!.iat})`;
        } finally {
          feedServer!.unmount("mirror");
          await register([primary!.entry], [primaryUrl]);
        }
      });

      await pushProbe("t1.config.config_feed.reject_tampered_and_replayed", "metadata_feed.check_now", "assertion_failed", async () => {
        await ensureFeed();
        if (accepted!.iat === replayIat) await acceptPrimary(otherPhase(acceptedPhase));
        const tamperedRoot = await primary!.copyFolder("tampered");
        const next = await primary!.publish(await buildDynamicCatalogItems(otherPhase(acceptedPhase)), tamperedRoot);
        const tamperedId = await tamperPublishedItem(tamperedRoot, "known_provider", FEED_TEST_PROFILE_ID);
        const tamperedUrl = feedServer!.mount("tampered", tamperedRoot);
        const replayUrl = feedServer!.mount("replay", replayRoot);
        try {
          await register([primary!.entry], [tamperedUrl]);
          const tampered = expectOutcome((await checkNowUnchanged(feedAdmin)).report, tamperedUrl, "rejected");
          if (!/ObjId mismatch/.test(tampered.reason) || !tampered.reason.includes(`known_provider/${FEED_TEST_PROFILE_ID}`)) {
            throw new Error(`tampered item was not rejected for its ObjId: ${JSON.stringify(tampered)}`);
          }
          await register([primary!.entry], [replayUrl]);
          const replayCheck = await checkNowUnchanged(feedAdmin);
          const replayed = expectOutcome(replayCheck.report, replayUrl, "rejected");
          if (!/^rollback/.test(replayed.reason) || replayed.snapshot_iat !== replayIat) {
            throw new Error(`replayed older snapshot was not rejected as a rollback: ${JSON.stringify(replayed)}`);
          }
          const publisher = publisherStatus(replayCheck.status, primary!.did);
          if (publisher?.snapshot?.iat !== accepted!.iat || !publisher.last_rejection) {
            throw new Error(`publisher high-water mark moved: ${JSON.stringify(publisher)}`);
          }
          return `snapshot ${next.iat} with a tampered item rejected (${tamperedId}, snapshot ObjId); replay of ${replayIat} rejected as rollback; effective set unchanged at ${accepted!.iat}`;
        } finally {
          feedServer!.unmount("tampered");
          feedServer!.unmount("replay");
          await register([primary!.entry], [primaryUrl]);
        }
      });

      await pushProbe("t1.config.config_feed.reject_untrusted_publisher", "metadata_feed.check_now", "assertion_failed", async () => {
        await ensureFeed();
        stranger ??= await FeedPublisher.create({
          cli,
          workRoot: feedWork!,
          name: "stranger",
          did: testPublisherDid(runId, "stranger"),
          trust: SECONDARY_TEST_TRUST,
        });
        await stranger.publish(await buildDynamicCatalogItems(otherPhase(acceptedPhase)));
        const strangerUrl = feedServer!.mount("stranger", stranger.feedRoot);
        try {
          await register([primary!.entry], [strangerUrl]);
          const unknown = expectOutcome((await checkNowUnchanged(feedAdmin)).report, strangerUrl, "rejected");
          if (unknown.publisher !== null || !/not in the trust table/.test(unknown.reason)) {
            throw new Error(`unknown publisher was not rejected by its kid: ${JSON.stringify(unknown)}`);
          }
          await register([primary!.entry, stranger.withTrust({ "*": -1 })], [strangerUrl]);
          const negative = await checkNowUnchanged(feedAdmin);
          const refused = expectOutcome(negative.report, strangerUrl, "rejected");
          if (refused.publisher !== stranger.did || !/not allowed/.test(refused.reason)) {
            throw new Error(`negative-trust publisher was not refused: ${JSON.stringify(refused)}`);
          }
          const status = publisherStatus(negative.status, stranger.did);
          if (status?.trust !== -1 || status.snapshot !== null) {
            throw new Error(`negative-trust publisher status is wrong: ${JSON.stringify(status)}`);
          }
          return `unknown kid and trust -1 snapshots from ${stranger.did} rejected; effective set unchanged`;
        } finally {
          feedServer!.unmount("stranger");
          await register([primary!.entry], [primaryUrl]);
        }
      });

      await pushProbe("t1.config.config_feed.trust_order", "metadata_feed.check_now", "assertion_failed", async () => {
        await ensureFeed();
        stranger ??= await FeedPublisher.create({
          cli,
          workRoot: feedWork!,
          name: "stranger",
          did: testPublisherDid(runId, "stranger"),
          trust: SECONDARY_TEST_TRUST,
        });
        const strangerPhase = otherPhase(acceptedPhase);
        const strangerSnapshot = await stranger.publish(await buildDynamicCatalogItems(strangerPhase));
        const strangerUrl = feedServer!.mount("stranger", stranger.feedRoot);
        const strangerEntry = stranger.withTrust({ aicc: SECONDARY_TEST_TRUST });
        try {
          // Lower trust: its newer items stay shadowed by the primary publisher.
          await register([primary!.entry, strangerEntry], [primaryUrl, strangerUrl]);
          const lower = await metadataFeedCheckNow(feedAdmin);
          expectSnapshotTaken(lower, strangerUrl, stranger.did, strangerSnapshot.iat);
          let items = await metadataItems(feedAdmin);
          const shadowedBy = requireItem(items, "model_driver", "openai");
          if (
            !isFromPublisher(shadowedBy, primary!.did) ||
            !shadowedBy.shadowed.some((candidate) =>
              candidate.origin.type === "publisher" && candidate.origin.did === stranger!.did &&
              candidate.reason === "lower_trust"
            )
          ) {
            throw new Error(`lower-trust publisher was not shadowed: ${JSON.stringify(shadowedBy)}`);
          }
          // The primary publisher stops being trusted: the stranger's items take effect at this pull.
          await register([primary!.withTrust({ "*": -1 }), strangerEntry], [primaryUrl, strangerUrl]);
          const flipped = await metadataFeedCheckNow(feedAdmin);
          if (!flipped.report.digest_changed || flipped.report.compose_error) {
            throw new Error(`distrusting the primary publisher did not recompose: ${JSON.stringify(flipped.report)}`);
          }
          await waitMetadataConverged(feedAdmin, flipped.report.generation, feedTimeout);
          items = await metadataItems(feedAdmin);
          const taken = requireItem(items, "model_driver", "openai");
          if (
            !isFromPublisher(taken, stranger.did) ||
            !taken.shadowed.some((candidate) =>
              candidate.origin.type === "publisher" && candidate.origin.did === primary!.did &&
              candidate.reason === "not_trusted"
            )
          ) {
            throw new Error(`the remaining publisher did not take over: ${JSON.stringify(taken)}`);
          }
          await assertPhase(strangerPhase);
          return `trust ${SECONDARY_TEST_TRUST} < ${PRIMARY_TEST_TRUST} kept ${stranger.did} shadowed; with ${primary!.did} at -1 its ${strangerPhase} items took effect`;
        } finally {
          feedServer!.unmount("stranger");
          await register([primary!.entry], [primaryUrl]);
          const back = await metadataFeedCheckNow(feedAdmin);
          await waitMetadataConverged(feedAdmin, back.report.generation, feedTimeout);
          const openAi = requireItem(await metadataItems(feedAdmin), "model_driver", "openai");
          if (!isFromPublisher(openAi, primary!.did)) {
            throw new Error(`restoring the primary trust did not bring its items back: ${JSON.stringify(openAi)}`);
          }
        }
      });

      await pushProbe("t1.config.config_feed.republish_rollback", "metadata_feed.check_now", "assertion_failed", async () => {
        await ensureFeed();
        const oldPhase = acceptedPhase;
        const oldItem = itemIat(accepted!, "model_driver", "openai");
        await acceptPrimary(otherPhase(oldPhase));
        const rolledBack = await acceptPrimary(oldPhase);
        const newItem = itemIat(rolledBack, "model_driver", "openai");
        if (newItem.iat <= oldItem.iat || newItem.obj_id === oldItem.obj_id) {
          throw new Error(`republished content did not get a new iat: ${JSON.stringify({ oldItem, newItem })}`);
        }
        await assertPhase(oldPhase);
        return `${oldPhase} content republished with iat ${newItem.iat} (was ${oldItem.iat}) and took effect again`;
      });

      await pushProbe("t1.config.config_feed.local_override_shadows", "service.reload_settings", "assertion_failed", async () => {
        await ensureFeed();
        const restore = await overrideSystemConfigMetadata({
          systemConfig: adminSystemConfig,
          items: [{ kind: "model_driver", contents: await preinstalledOpenAiModelDriver() }],
        });
        let restored = false;
        try {
          await feedAdmin.call("service.reload_settings", {});
          await waitItem("model_driver", "openai", (item) =>
            item.origin.type === "local" && item.origin.layer_id === "system_config" &&
            item.shadowed.some((candidate) =>
              candidate.origin.type === "publisher" && candidate.origin.did === primary!.did &&
              candidate.reason === "local_override"
            )
          );
          const overridden = await waitMetadataConverged(feedAdmin, 0, feedTimeout);
          await restore();
          restored = true;
          await feedAdmin.call("service.reload_settings", {});
          await waitItem("model_driver", "openai", (item) => isFromPublisher(item, primary!.did));
          await waitMetadataConverged(feedAdmin, overridden.generation + 1, feedTimeout);
          return `system_config override of model_driver/openai shadowed ${primary!.did} (local_override) and the published item came back after removal`;
        } finally {
          if (!restored) {
            await restore().catch(() => undefined);
            await feedAdmin.call("service.reload_settings", {}).catch(() => undefined);
          }
        }
      });
    } finally {
      // Restore the Zone's trust settings and pull once to remove the test publishers' items.
      const cleanupErrors: unknown[] = [];
      await deleteFeedProvider().catch((error) => cleanupErrors.push(error));
      if (feedSettings) {
        try {
          await feedSettings.restore();
          const result = await metadataFeedCheckNow(feedAdmin);
          if (result.report.compose_error) throw new Error(`closing compose failed: ${result.report.compose_error}`);
          await waitMetadataConverged(feedAdmin, result.report.generation, feedTimeout);
          const left = (await metadataItems(feedAdmin)).items.filter((item) =>
            item.origin.type === "publisher" &&
            [primary?.did, stranger?.did].includes(item.origin.did)
          );
          if (left.length > 0) {
            throw new Error(`test publishers still provide ${left.map((item) => `${item.kind}/${item.id}`).join(", ")}`);
          }
        } catch (error) {
          cleanupErrors.push(error);
        }
      }
      if (restoreFeedOverrides) {
        await restoreFeedOverrides().catch((error) => cleanupErrors.push(error));
        await feedAdmin.call("service.reload_settings", {}).catch((error) => cleanupErrors.push(error));
      }
      await feedServer?.stop().catch((error) => cleanupErrors.push(error));
      if (feedWork) await Deno.remove(feedWork, { recursive: true }).catch((error) => cleanupErrors.push(error));
      if (cleanupErrors.length > 0) {
        results.push({
          run_id: runId,
          case_id: "t1.cleanup.config_feed",
          layer: "T1",
          status: "failed",
          method: "metadata_feed.check_now",
          outbound_message_ids: [],
          artifact_ids: [],
          attempts: [{
            attempt: 1,
            started_at: new Date().toISOString(),
            elapsed_ms: 0,
            status: "failed",
            failure_class: "cleanup_failed",
            diagnostic: `config feed cleanup failed (${feedSettings?.description ?? "settings not opened"}): ${
              cleanupErrors.map(String).join("; ")
            }`,
            estimated_cost_usd: 0,
            cost_status: "not_called",
          }],
        });
      }
    }
  }

  await pushProbe("t1.config.restart_consistency", "node-daemon.restart", "assertion_failed", async () => {
    const before = await session.aicc.call("routing.get", {}) as Record<string, unknown>;
    const providersBefore = inventories(await session.aicc.call("models.list", {}))
      .map((item) => item.provider_instance_name).sort();
    const pids = await restartAicc(session, input);
    const after = await session.aicc.call("routing.get", {}) as Record<string, unknown>;
    const providersAfter = inventories(await session.aicc.call("models.list", {}))
      .map((item) => item.provider_instance_name).sort();
    if (JSON.stringify(before) !== JSON.stringify(after)) throw new Error("routing settings changed across restart");
    if (JSON.stringify(providersBefore) !== JSON.stringify(providersAfter)) throw new Error("Provider inventory changed across restart");
    return `settings and Provider inventory survived AICC restart ${pids}`;
  });

  await pushProbe("t1.observability.correlation", probeCell.method, "assertion_failed", async () => {
    const started = Date.now();
    const initial = await invokeProbe("t1.observability.correlation");
    await terminal(session, initial, input.timeoutMs);
    const [usageEvents, traces] = await Promise.all([
      queryUsageEvents({ aicc: session.aicc, startTimeMs: started - 1_000, endTimeMs: Date.now() + 1_000, taskIds: [initial.task_id] }),
      queryRouteTraces({ aicc: session.aicc, startTimeMs: started - 1_000, endTimeMs: Date.now() + 1_000, taskIds: [initial.task_id] }),
    ]);
    if (usageEvents.length !== 1 || traces.length !== 1) throw new Error(`correlation expected usage/trace 1/1, found ${usageEvents.length}/${traces.length}`);
    return `task ${initial.task_id} correlates one usage event and one route trace`;
  });

  await pushProbe("t1.observability.redaction", probeCell.method, "security_failed", async () => {
    const started = Date.now();
    const initial = await invokeProbe("t1.observability.redaction");
    await terminal(session, initial, input.timeoutMs);
    const [usageEvents, traces, requests] = await Promise.all([
      queryUsageEvents({ aicc: session.aicc, startTimeMs: started - 1_000, endTimeMs: Date.now() + 1_000, taskIds: [initial.task_id] }),
      queryRouteTraces({ aicc: session.aicc, startTimeMs: started - 1_000, endTimeMs: Date.now() + 1_000, taskIds: [initial.task_id] }),
      mockRequests(input.mockControlUrl),
    ]);
    const serialized = JSON.stringify({ usageEvents, traces, request: requests.at(-1) });
    if (serialized.includes(session.sessionToken) || serialized.includes(`mock-${runId}`)) {
      throw new Error("observability data exposed a session or Provider token");
    }
    if (!serialized.includes("[REDACTED]")) throw new Error("Provider authorization header was not visibly redacted");
    return `usage, trace, and Provider request audit are credential-redacted`;
  });
  return results;
}

async function main(): Promise<void> {
  const startedAt = new Date().toISOString();
  await runPreflight();
  const input = await options(Deno.args);
  const knownCaseIds = new Set(buildStaticManifest().map((item) => item.case_id));
  for (const caseId of input.caseIds) {
    if (!knownCaseIds.has(caseId) && !caseId.startsWith("t1.route.exposure.")) {
      throw new Error(`unknown T1 --case ${caseId}`);
    }
  }
  const runId = `aicc-t1-${new Date().toISOString().replace(/[:.]/g, "-")}-${crypto.randomUUID().slice(0, 8)}`;
  let child: Deno.ChildProcess | undefined;
  try {
    if (input.startLocalMock) {
      child = new Deno.Command("node", {
        args: ["--experimental-strip-types", join(here, "mock_provider.ts"), "--port", String(input.mockPort)],
        cwd: here,
        stdout: "inherit",
        stderr: "inherit",
      }).spawn();
    }
    await waitHealth(input.mockControlUrl);
    const session = await loginGateway({
      gatewayUrl: input.gatewayUrl,
      sessionToken: input.sessionToken,
      username: input.username,
      password: input.password,
      appId: input.appId,
    });
    const sudoSystemConfig = await loginRefreshingSudoSystemConfig({
      gatewayUrl: input.gatewayUrl,
      username: input.username,
      password: input.password,
      appId: input.appId,
    });
    const cleanupSecondTenant = await provisionSecondTenant(input, runId);
    let cases: CaseReport[] = [];
    let cleanup: AcceptanceReport["cleanup"] = {
      status: "passed",
      details: ["services/aicc/settings restored byte-for-byte", "mock Provider uses zero real model calls"],
    };
    try {
      const transaction = await withMockSettings({
          systemConfig: session.systemConfig,
          aicc: session.aicc,
          baseUrl: input.mockBaseUrl,
          runId,
          execute: async () => {
            const mockInventories = await waitForMockInventories(session.aicc, runId, input.timeoutMs);
            const modelsList = await session.aicc.call("models.list", {});
            const quotaInventories = inventories(modelsList);
            const logicalDefinitions = logicalDefinitionsFromModelsList(modelsList);
            return await withMockQuotaTruth({
              systemConfig: sudoSystemConfig,
              refreshSystemConfig: () => loginRefreshingSudoSystemConfig({
                gatewayUrl: input.gatewayUrl,
                username: input.username,
                password: input.password,
                appId: input.appId,
              }),
              userId: session.userId,
              appId: "system:control-panel",
              inventories: quotaInventories,
              execute: () => runCases(
                session,
                sudoSystemConfig,
                input.mockBaseUrl,
                runId,
                mockInventories,
                logicalDefinitions,
                input,
              ),
            });
          },
          refreshClients: async () => {
            const refreshed = await loginGateway({
              gatewayUrl: input.gatewayUrl,
              username: input.username,
              password: input.password,
              appId: input.appId,
            });
            return { systemConfig: refreshed.systemConfig, aicc: refreshed.aicc };
          },
      });
      cases = transaction.result;
    } catch (error) {
      const cleanupFailed = error instanceof AggregateError &&
        error.message.includes("cleanup failed");
      cleanup = {
        status: cleanupFailed ? "failed" : "passed",
        details: cleanupFailed
          ? ["automatic restoration failed; manual restoration of services/aicc/settings is required", String(error)]
          : ["services/aicc/settings restored after execution failure", String(error)],
      };
      cases = [{
        run_id: runId,
        case_id: cleanupFailed ? "t1.cleanup.settings_restore" : "t1.execution.gateway_mock",
        layer: "T1",
        status: "failed",
        method: cleanupFailed ? "sys_config_set" : "mock execution",
        outbound_message_ids: [],
        artifact_ids: [],
        attempts: [{
          attempt: 1,
          started_at: new Date().toISOString(),
          elapsed_ms: 0,
          status: "failed",
          failure_class: cleanupFailed ? "cleanup_failed" : "assertion_failed",
          diagnostic: String(error),
          estimated_cost_usd: 0,
          cost_status: "not_called",
        }],
      }];
    } finally {
      try {
        await cleanupSecondTenant();
      } catch (error) {
        cleanup = {
          status: "failed",
          details: [...cleanup.details, `second tenant cleanup failed: ${String(error)}`],
        };
        cases.push({
          run_id: runId,
          case_id: "t1.cleanup.second_tenant",
          layer: "T1",
          status: "failed",
          method: "user.delete",
          outbound_message_ids: [],
          artifact_ids: [],
          attempts: [{
            attempt: 1,
            started_at: new Date().toISOString(),
            elapsed_ms: 0,
            status: "failed",
            failure_class: "cleanup_failed",
            diagnostic: String(error),
            estimated_cost_usd: 0,
            cost_status: "not_called",
          }],
        });
      }
    }
    let residualInventories: ProviderInventory[] = [];
    try {
      const validationSession = input.username && input.password
        ? await loginGateway({
          gatewayUrl: input.gatewayUrl,
          username: input.username,
          password: input.password,
          appId: input.appId,
        })
        : session;
      residualInventories = inventories(await validationSession.aicc.call("models.list", {}))
        .filter((inventory) => inventory.provider_instance_name.includes(runId));
    } catch (error) {
      cleanup = {
        status: "failed",
        details: [
          ...cleanup.details,
          `AICC runtime inventory cleanup verification failed: ${String(error)}`,
        ],
      };
      cases.push({
        run_id: runId,
        case_id: "t1.cleanup.runtime_inventory_restore",
        layer: "T1",
        status: "failed",
        method: "models.list/service.reload_settings",
        outbound_message_ids: [],
        artifact_ids: [],
        attempts: [{
          attempt: 1,
          started_at: new Date().toISOString(),
          elapsed_ms: 0,
          status: "failed",
          failure_class: "cleanup_failed",
          diagnostic: String(error),
          estimated_cost_usd: 0,
          cost_status: "not_called",
        }],
      });
    }
    if (residualInventories.length > 0) {
      cleanup = {
        status: "failed",
        details: [
          ...cleanup.details,
          `AICC runtime inventory retained ${residualInventories.length} run-scoped Provider instance(s) after settings restoration`,
        ],
      };
      cases.push({
        run_id: runId,
        case_id: "t1.cleanup.runtime_inventory_restore",
        layer: "T1",
        status: "failed",
        method: "models.list/service.reload_settings",
        outbound_message_ids: [],
        artifact_ids: [],
        attempts: [{
          attempt: 1,
          started_at: new Date().toISOString(),
          elapsed_ms: 0,
          status: "failed",
          failure_class: "cleanup_failed",
          diagnostic: `runtime inventory retained: ${residualInventories.map((item) => item.provider_instance_name).join(", ")}`,
          estimated_cost_usd: 0,
          cost_status: "not_called",
        }],
      });
    }
    const finance = buildFinancialReport({ entries: [], budgetUsd: 0, plannedMaxCalls: 0, plannedMaxCostUsd: 0 });
    const confirmedRoutingAssertions = new Set([
      "t1.route.exact_model_hits_instance",
      "t1.route.metadata_variant_expands_exact_model",
      "t1.embedding.large_batch_artifact",
      "t1.embedding.space_mismatch_rejected",
      "t1.runtime_boundary.rate_limit_fallback",
      "t1.runtime_boundary.server_error_fallback",
      "t1.runtime_boundary.connection_failure_fallback",
      "t1.runtime_boundary.timeout_fallback",
      "t1.runtime_boundary.malformed_response_rejected",
      "t1.runtime_boundary.wrong_mime_rejected",
      "t1.runtime_boundary.missing_usage_rejected",
      "t1.history.same_session_reuses_exact_model",
      "t1.history.hard_constraint_overrides.provider_denied",
      "t1.route.invalid_logical_path",
      "t1.route.version_default_rule",
      "t1.route.disabled_model",
      "t1.route.output_limit_filter",
      "t1.route.locked_policy_cannot_override",
      "t1.route.missing_metadata_is_conservative",
      "t1.route.offline_model",
      "t1.route.health_filter",
      "t1.route.quota_filter",
      "t1.route.no_policy_no_switch",
      "t1.route.next_model_switch",
      "t1.route.request_no_fallback",
      "t1.task.running_succeeded",
      "t1.task.cancelled",
      "t1.task.idempotency_conflict_different_body",
      "t1.task.concurrent_idempotency",
      "t1.usage.idempotent_no_double_charge",
      "t1.usage.fallback_attempts_attributed",
      "t1.security.no_token",
      "t1.security.invalid_token",
      "t1.security.expired_token",
      "t1.security.cross_tenant",
      "t1.security.cross_tenant_task_cancel",
      "t1.security.cross_tenant_usage",
      "t1.security.cross_tenant_message",
      "t1.security.cross_tenant_object",
      "t1.security.rbac_admin_method",
      "t1.config.reload_invalid_keeps_old",
      "t1.cleanup.runtime_inventory_restore",
      "t1.observability.correlation",
    ]);
    const defects = cases.filter((item) =>
      item.status === "failed" && confirmedRoutingAssertions.has(item.case_id) &&
      !item.attempts.at(-1)?.diagnostic?.includes("seed case")
    ).map((item) => defectFromFailure({
      component: "AICC",
      caseReport: item,
      expected: "real AICC adapter behavior matches the deterministic HTTP mock contract",
      observed: item.attempts.at(-1)?.diagnostic ?? "case failed",
      evidencePaths: [`cases/${item.case_id}.json`],
    }));
    const report: AcceptanceReport = {
      schema_version: 1,
      run_id: runId,
      started_at: startedAt,
      finished_at: new Date().toISOString(),
      commit: await commitId(),
      baseline_revision: "T1-mock",
      allow_real_model_calls: false,
      planned_real_calls: 0,
      actual_real_calls: 0,
      estimated_cost_usd: 0,
      actual_cost_usd: 0,
      raw_cost_usd: 0,
      credit_applied_usd: 0,
      finance,
      cases,
      product_defects: defects,
      manifest_coverage: manifestCoverage(cases),
      t1_requirement_coverage: buildT1Coverage(buildStaticManifest(), cases),
      route_exposure_coverage: routeExposureCoverage(cases),
      cleanup,
      targeted_retest_command: (() => {
        const failed = [...new Set(cases.filter((item) => item.status === "failed").map(canonicalCaseId))]
          .filter((caseId) => knownCaseIds.has(caseId) || caseId.startsWith("t1.route.exposure."))
          .slice(0, 20);
        return failed.length === 0
          ? undefined
          : [
            "pnpm run acceptance:t1 --",
            "--config",
            JSON.stringify(input.configPath),
            "--allow-config-mutation",
            ...failed.flatMap((caseId) => ["--case", caseId]),
          ].join(" ");
      })(),
    };
    await writeReport(join(input.reportDir, runId), report);
    if (cases.some((item) => item.status === "failed")) Deno.exitCode = 1;
  } finally {
    if (child) {
      try {
        child.kill("SIGTERM");
      } catch {}
      await child.status.catch(() => undefined);
    }
  }
}

if (import.meta.main) {
  main().catch((error) => {
    console.error(`AICC T1 gateway acceptance failed: ${String(error)}`);
    Deno.exitCode = 1;
  });
}
