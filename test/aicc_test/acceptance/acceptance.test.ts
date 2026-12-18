import {
  assertDecisionResult,
  decisionFixture,
  decisionInput,
  openrouterDecisionFixture,
} from "./decision.ts";
import assert from "node:assert/strict";
import { chmod, mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createServer } from "node:http";
import process from "node:process";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  CANONICAL_API_TYPES,
  methodsForApiType,
  parseCanonicalAssociationsFromRequirements,
} from "./canonical.ts";
import { buildStaticManifest } from "./cases.ts";
import {
  analyzeProviderMatrix,
  buildProviderMatrix,
  validateCaseManifest,
  validateProviderBaseline,
} from "./manifest.ts";
import { runPreflight } from "./preflight.ts";
import {
  ACCEPTANCE_REPORT_SCHEMA_VERSION,
  assertNoSecrets,
  caseTotals,
  isProviderRestricted,
  redact,
  validateAcceptanceReport,
} from "./report.ts";
import { buildMockSettings, configValue } from "./mock_settings.ts";
import { inventoriesFromModelsList } from "./inventory.ts";
import {
  withAiccSettingsOverride,
  withMockSettings,
} from "./settings_transaction.ts";
import { ProviderScheduler } from "./scheduler.ts";
import {
  buildFinancialReport,
  CostBudget,
  exceedsUsdBudget,
  extractFinance,
} from "./finance.ts";
import {
  indexUsageByTask,
  providerCoverage,
  queryUsageEvents,
  usageEventFinance,
} from "./usage_audit.ts";
import { selectSingleProviderInstances } from "./inventory_selection.ts";
import { assertResponseShape, buildExactRequest, firstReusableResource } from "./payloads.ts";
import {resumedRunStartedAt} from "./report.ts";
import { manifestCoverage, routeExposureCoverage, withExhaustedProviderQuota } from "./run_t1_gateway.ts";
import {
  applyProviderTokens,
  instanceDriver,
  configuredProviderInstanceOverrides,
  configuredProviderTokens,
  scopeOfficialInventoriesToInstanceRules,
} from "./provider_credentials.ts";
import { filterPhysicalModels } from "./model_coverage.ts";
import {
  bindOfficialCatalogInstances,
  fetchOfficialCatalogs,
  fetchOfficialModelIds,
  OPENROUTER_CATALOG_TASK_TYPES,
  openRouterTaskTypes,
  scopeInventoriesToRequestedCases,
} from "./official_catalog.ts";
import { refreshProviderInventoriesUntilSuccess } from "./inventory_refresh.ts";
import {
  buildNdnGatewayConfig,
  gatewayRouterArgs,
  readNdnFixtureObject,
} from "./ndn_fixture_service.ts";
import {
  buildDynamicCatalogItems,
  buildT15OpenAiRulesItems,
  FEED_TEST_MOUNT_V1,
  FEED_TEST_MOUNT_V2,
} from "./config_feed_cases.ts";
import {
  AICC_METADATA_DIR,
  ConfigFeedCli,
  createFeedWorkRoot,
  FeedPublisher,
  readSnapshotClaims,
  StaticFeedServer,
  tamperPublishedItem,
  testPublisherDid,
} from "./config_feed_fixture_service.ts";
import {
  checkNowUnchanged,
  ControlPanelFeedSettings,
  expectOutcome,
  expectSnapshotTaken,
  isFromPublisher,
  isolateMetadataOverrides,
  LocalTestFileSettings,
  overrideSystemConfigMetadata,
  requireItem,
  waitMetadataConverged,
} from "./config_feed_transaction.ts";
import { withMockQuotaTruth } from "./quota_transaction.ts";
import type { ProviderInventory } from "./types.ts";
import { buildT1Coverage } from "./coverage.ts";
import {
  callChatCompletions,
  callInference,
  hasCompletedInference,
  openAiccArtifact,
  reauthenticatingRpcClient,
  refreshingGatewaySession,
  type GatewaySession,
  type RpcClient,
} from "./gateway.ts";
import {
  buildT15Manifest,
  contractTestModelId,
  loadProviderProtocolCatalog,
  protocolContract,
  type ProviderProtocolContract,
  selectOfficialModels,
  T15_PNG_BASE64,
  T15_SCREENSHOT_BASE64,
  validateProviderAuxiliaryRequest,
  validateProviderProtocolCatalog,
  validateProviderRequest,
  type VideoScenario,
  videoScenarioOf,
  validateProviderSuccessFixture,
} from "./provider_protocol_contracts.ts";
import {
  assertT15ResponseMapping,
  buildT15TypedParams,
  firstReusableArtifact,
  exactModel,
  variantCells,
  variantWireDiagnostics,
  channelDisablesCase,
  scopeProtocolModels,
  buildHealthRecoveryCase,
  protocolModelIds,
  TaskWaitTimeout,
  terminal as waitT15Task,
} from "./run_t15_gateway.ts";
import {
  createT15MockHandler,
  qwenResponsesVideoErrors,
  T15_PROVIDER_DISCOVERY_CONTRACTS,
} from "./t15_mock_provider.ts";
import {
  MOCK_PROVIDER_CONTRACT_VERSION,
  MOCK_PROVIDER_MANAGEMENT_ROUTES,
  MOCK_PROVIDER_SCENARIOS,
  validateMockProviderContract,
} from "./mock_provider_contract.ts";
import {
  minimaxDiscoveryModelIds,
  minimaxVideoFixture,
  t1MockProviderServer,
} from "./mock_provider.ts";
import {
  assertExactOnlyIsUnmounted,
  assertRouteExposureCompleteness,
  assertRuntimeLogicalEntrypoint,
  buildRouteExposureRuntimeCells,
  loadLogicalEntrypointBaseline,
  loadRouteExposureContract,
  logicalDefinitionsFromModelsList,
  validateLogicalEntrypointBaseline,
  validateRouteExposureContract,
} from "./route_exposure.ts";
import {
  assertBackgroundRemovalTransparency,
  validateArtifactBytes,
  validateNamedArtifact,
} from "./artifact_validation.ts";
import {
  assertJudgeModelAvailable,
  judgeProviderDriver,
  outputResources,
  parseJudgeVerdict,
  parseJudgeVerdictTexts,
  responseText,
  runJudge,
  selectJudgeModel,
} from "./judge.ts";
import { parseToml } from "../../jarvis_media_dv/config.ts";
import { ASSET_LABEL, SCENARIOS } from "../../jarvis_media_dv/scenarios.ts";
import {
  buildEntryCoverage,
  productDefects,
  type StepResult,
} from "../../jarvis_media_dv/jarvis_media_dv.ts";

const here = dirname(fileURLToPath(import.meta.url));

function t15FieldValue(
  field: string,
  contract: ProviderProtocolContract,
  model: string,
  apiType: string,
): unknown {
  if (contract.body_field_formats?.[field] === "http_url") {
    return `https://fixtures.example/${field}`;
  }
  if (contract.body_field_formats?.[field] === "http_url_or_data_uri") {
    return "data:application/octet-stream;base64,dDE1LWZpeHR1cmU=";
  }
  if (field === "model") return model;
  if (field === "input" && ["deepseek.responses.v1", "openrouter.responses.v1"].includes(contract.id) &&
    ["vision.ocr", "vision.caption"].includes(apiType)) {
    return [{ role: "user", content: [
      { type: "input_text", text: "Read this image" },
      { type: "input_image", image_url: `data:image/png;base64,${T15_PNG_BASE64}` },
    ] }];
  }
  if (field === "messages") {
    if (apiType === "audio.asr") return [{ role: "user", content: [
      {type: "input_audio", input_audio: {data: "UklGRm1vY2s=", format: "wav"}},
      {type: "text", text: "Transcribe the speech verbatim."},
    ] }];
    return [{ role: "user", content: "BUCKYOS-AICC-4827" }];
  }
  if (field === "input" && contract.operation.startsWith("dashscope.")) {
    if (contract.operation === "dashscope.image_generation") {
      return {
        messages: [{ role: "user", content: [{ text: "BUCKYOS-AICC-4827" }] }],
      };
    }
    return contract.operation === "dashscope.image_edit"
      ? {
        messages: [{
          role: "user",
          content: [{ image: "data:image/png;base64,aW1hZ2U=" }, {
            text: "BUCKYOS-AICC-4827",
          }],
        }],
      }
      : { prompt: "BUCKYOS-AICC-4827" };
  }
  if (field === "instances") return [{ prompt: "BUCKYOS-AICC-4827" }];
  if (field === "documents") return ["wrong", "BUCKYOS-AICC-4827"];
  if (field === "content" && contract.async_protocol === "doubao_video") {
    return [{ type: "text", text: "BUCKYOS-AICC-4827" }];
  }
  if (field === "content" && contract.async_protocol === "minimax_video_v2") {
    return [{ type: "text", text: "BUCKYOS-AICC-4827" }];
  }
  if (field === "content") return { parts: [{ text: "BUCKYOS-AICC-4827" }] };
  if (field === "tools") return [{ type: contract.computer_screenshot_handshake ? "computer" : "computer_preview" }];
  if (field === "input" && contract.computer_screenshot_handshake) {
    return [{role:"user",content:[{type:"input_text",text:"Click the button"},
      {type:"input_image",image_url:"data:image/png;base64,cG5n"}]}];
  }
  if (
    field === "response_format" &&
    contract.id === "gemini.interactions.tts.v1beta"
  ) {
    return { type: "audio", mime_type: "audio/l16" };
  }
  if (field === "response_format" && apiType.startsWith("video.")) {
    return { type: "video", resolution: "720p" };
  }
  if (
    field === "requests" &&
    contract.id === "gemini.batch-embed-contents.v1beta"
  ) {
    return ["first", "second"].map((text) => ({
      model: "models/gemini-embedding-001",
      content: { parts: [{ text }] },
    }));
  }
  if (
    field === "generation_config" &&
    contract.id === "gemini.interactions.tts.v1beta"
  ) {
    return { speech_config: [{ voice: "Kore" }] };
  }
  const type = contract.body_field_types[field]?.[0] ?? "string";
  if (type === "array") {
    return [{ type: "message", role: "user", content: "BUCKYOS-AICC-4827" }];
  }
  if (type === "object") return {};
  if (type === "number" || type === "integer") return 1;
  if (type === "boolean") return true;
  return `t15-${field}`;
}

function t15ProviderRequest(
  baseUrl: string,
  contract: ProviderProtocolContract,
  model: string,
  extraBody: Record<string, unknown> = {},
  apiType = contract.api_types[0],
): { url: string; init: RequestInit } {
  let path = contract.path.replaceAll("{model}", encodeURIComponent(model));
  const headers = new Headers(contract.required_headers ?? {});
  for (const [name, value] of headers) {
    if (value === "<uuid>") {
      headers.set(name, "123e4567-e89b-42d3-a456-426614174000");
    }
  }
  if (contract.auth.kind === "header") {
    headers.set(contract.auth.name, `${contract.auth.prefix}t15-secret`);
  } else {
    const url = new URL(`${baseUrl}${path}`);
    url.searchParams.set(
      contract.auth.name,
      `${contract.auth.prefix}t15-secret`,
    );
    path = `${url.pathname}${url.search}`;
  }
  const requiredFields = [
    ...contract.required_body_fields,
    ...(contract.required_body_fields_by_api_type?.[apiType] ?? []),
  ];
  const fields = Object.fromEntries(
    requiredFields.map((field) => [
      field,
      t15FieldValue(field, contract, model, apiType),
    ]),
  );
  if (contract.operation === "ark.contents.generate" && apiType === "video.edit") {
    fields.duration = -1;
    fields.ratio = "adaptive";
    fields.omni_reference_task_type = "edit";
  }
  for (
    const [pointer, value] of Object.entries({
      ...(contract.required_body_values ?? {}),
      ...(contract.required_body_values_by_model?.[model] ?? {}),
    })
  ) {
    const tokens = pointer.split("/").slice(1).map((token) =>
      token.replace(/~1/g, "/").replace(/~0/g, "~")
    );
    let target = fields as Record<string, unknown>;
    for (const token of tokens.slice(0, -1)) {
      if (
        target[token] === null || typeof target[token] !== "object"
      ) {
        target[token] = {};
      }
      target = target[token] as Record<string, unknown>;
    }
    target[tokens.at(-1)!] = value;
  }
  for (
    const [pointer, value] of Object.entries(
      contract.json_string_body_values ?? {},
    )
  ) {
    const tokens = pointer.split("/").slice(1).map((token) =>
      token.replace(/~1/g, "/").replace(/~0/g, "~")
    );
    let target = fields as Record<string, unknown>;
    for (const token of tokens.slice(0, -1)) {
      if (
        target[token] === null || typeof target[token] !== "object"
      ) {
        target[token] = {};
      }
      target = target[token] as Record<string, unknown>;
    }
    target[tokens.at(-1)!] = JSON.stringify(value);
  }
  for (const pointer of contract.required_body_paths ?? []) {
    const tokens = pointer.split("/").slice(1).map((token) =>
      token.replace(/~1/g, "/").replace(/~0/g, "~")
    );
    let target = fields as Record<string, unknown>;
    for (const token of tokens.slice(0, -1)) {
      if (
        target[token] === null || typeof target[token] !== "object"
      ) {
        target[token] = {};
      }
      target = target[token] as Record<string, unknown>;
    }
    target[tokens.at(-1)!] ??= "t15-required";
  }
  if (contract.id === "doubao.translation.responses.v3") {
    fields.input = [{
      role: "user",
      content: [{
        type: "input_text",
        text: "Translate this marker: BUCKYOS-AICC-4827",
        translation_options: { target_language: "en" },
      }],
    }];
  }
  if (contract.api_types.includes("decision")) {
    Object.assign(
      fields,
      contract.operation === "decisions.create"
        ? openrouterDecisionFixture.wire_request
        : decisionFixture.wire_request,
      { model },
    );
  }
  if (contract.id === "minimax.music-generation.v1") {
    fields.lyrics = "[Verse]\nBUCKYOS-AICC-4827";
  }
  if (contract.content_type === "multipart/form-data") {
    const form = new FormData();
    for (const [field, value] of Object.entries({ ...fields, ...extraBody })) {
      if (value && typeof value === "object") {
        form.append(field, new Blob(["t15"]), `${field}.bin`);
      } else form.append(field, String(value));
    }
    return {
      url: `${baseUrl}${path}`,
      init: { method: contract.http_method, headers, body: form },
    };
  }
  headers.set("content-type", contract.content_type);
  return {
    url: `${baseUrl}${path}`,
    init: {
      method: contract.http_method,
      headers,
      body: JSON.stringify({ ...fields, ...extraBody }),
    },
  };
}

test("T2 reads Named Data from the configured native NDN route and preserves HTTP failures", async () => {
  const reader = await readNdnFixtureObject("http://gateway.test/aicc-test-ndn-run/", {
    obj_id: "cyfile:4827",
  }, async (url) => {
    assert.equal(String(url), "http://gateway.test/aicc-test-ndn-run/cyfile:4827");
    return new Response(new Uint8Array([1, 2, 3]), { headers: { "content-length": "3" } });
  });
  assert.equal(reader.totalSize, 3);
  assert.deepEqual(new Uint8Array(await new Response(reader.body).arrayBuffer()), new Uint8Array([1, 2, 3]));
  await assert.rejects(() => readNdnFixtureObject("http://gateway.test/ndn", {
    obj_id: "cyfile:missing",
  }, async () => new Response(null, { status: 404 })), /HTTP 404/);
});

test("T2 fixture NDN service is isolated and routed only for the run lifetime", () => {
  const config = buildNdnGatewayConfig({
    controlPort: 13452,
    dataPort: 34080,
    routePrefix: "/aicc-test-ndn-run-1",
    namedStoreConfigPath: "/opt/buckyos/storage/named_store.json",
  }) as {
    stacks: Record<string, { bind: string }>;
    servers: Record<string, Record<string, unknown>>;
  };
  assert.equal(config.stacks.__control_server__.bind, "127.0.0.1:13452");
  assert.equal(config.stacks.aicc_ndn_http.bind, "127.0.0.1:34080");
  assert.deepEqual(config.servers.aicc_ndn, {
    type: "cyfs-dir",
    named_store_config_path: "/opt/buckyos/storage/named_store.json",
    url_prefix: "/aicc-test-ndn-run-1",
  });
  assert.deepEqual(
    gatewayRouterArgs({
      action: "add_router",
      routePrefix: "/aicc-test-ndn-run-1",
      dataPort: 34080,
      gatewayControlUrl: "http://127.0.0.1:13451",
    }),
    [
      "add_router",
      "--id",
      "server:node_gateway",
      "--uri",
      "/aicc-test-ndn-run-1",
      "--target",
      "http://127.0.0.1:34080",
      "--server",
      "http://127.0.0.1:13451",
    ],
  );
});
test("config feed items modify existing documents and add a feed-only profile without revision_seq", async () => {
  const first = await buildDynamicCatalogItems("v1");
  const second = await buildDynamicCatalogItems("v2");
  assert.deepEqual(
    first.map((file) => `${file.kind}:${file.id}`),
    [
      "model_driver:openai",
      "provider_rules:aicc-config-feed-openai",
      "provider_rules:sn",
      "known_provider:aicc-config-feed-openai",
    ],
  );
  for (const file of [...first, ...second]) {
    assert.equal("revision_seq" in file.contents, false, `${file.kind}/${file.id}`);
  }
  const models = (files: typeof first) => files[0].contents.models as Array<Record<string, unknown>>;
  const mounts = (files: typeof first) =>
    models(files).find((model) => model.id === "text-embedding-3-large")?.logical_mounts as string[];
  assert.equal(models(first).some((model) => model.id === "text-embedding-3-small"), false);
  assert.equal(models(second).some((model) => model.id === "text-embedding-3-small"), true);
  assert.ok(mounts(first).includes(FEED_TEST_MOUNT_V1) && !mounts(first).includes(FEED_TEST_MOUNT_V2));
  assert.ok(mounts(second).includes(FEED_TEST_MOUNT_V2) && !mounts(second).includes(FEED_TEST_MOUNT_V1));
  const known = (files: typeof first) =>
    (files[3].contents.providers as Array<Record<string, unknown>>)[0];
  assert.equal(known(first).display_name, "AICC Config Feed V1");
  assert.equal(known(second).provider_rules_id, "aicc-config-feed-openai");
  const sn = first[2].contents.model_driver_overrides as Record<string, unknown>;
  assert.equal("text-embedding-3-small" in sn, false);
  const t15 = await buildT15OpenAiRulesItems();
  assert.deepEqual(t15.map((file) => `${file.kind}:${file.id}`), ["provider_rules:openai"]);
  const rule = (t15[0].contents.models as Array<Record<string, unknown>>)[0];
  assert.equal(rule.id, "gpt-5.6");
  assert.equal((rule.provider_options as Record<string, unknown>).service_tier, "default");
});

test("metadata override isolation removes whole documents by identity and restores their bytes and modes", async () => {
  const root = await mkdtemp(join(tmpdir(), "aicc-feed-isolation-"));
  const original = JSON.stringify({schema_version: 1, model_drivers: [
    {model_driver_id: "openai", models: [{id: "target"}, {id: "unrelated-model-in-same-file"}]},
    {model_driver_id: "kimi", models: [{id: "keep"}]},
  ], provider_rules: [{provider_profile_id: "openai"}], known_providers: [{catalog_id: "feed-test"}],
    logical_trees: [{catalog_id: "default"}]}, null, 2) + "\n";
  let stored = original;
  const client: RpcClient = {call: async (method, params) => {
    if (method === "sys_config_get") return {value: stored};
    assert.equal(method, "sys_config_set");
    stored = (params as {value: string}).value;
    return null;
  }};
  try {
    await mkdir(join(root, "models"));
    await mkdir(join(root, "providers"));
    await mkdir(join(root, "logical-tree"));
    const file = join(root, "models", "custom-name.json");
    const bytes = ' {"model_driver_id":"openai","models":[{"id":"target"},{"id":"another"}]}\n';
    await writeFile(file, bytes);
    await chmod(file, 0o640);
    const before = await stat(file);
    await writeFile(join(root, "models", "kimi.json"), '{"model_driver_id":"kimi"}');
    await writeFile(join(root, "providers", "openai.json"), '{"provider_profile_id":"openai"}');
    await writeFile(join(root, "logical-tree", "tree.json"), '{"catalog_id":"default"}');
    const restore = await isolateMetadataOverrides({systemConfig: client, localRoot: root, items: [
      {kind: "model_driver", id: "openai"},
      {kind: "known_provider", id: "feed-test"},
      {kind: "logical_tree", id: "default"},
    ]});
    await assert.rejects(readFile(file), {code: "ENOENT"});
    await assert.rejects(readFile(join(root, "logical-tree", "tree.json")), {code: "ENOENT"});
    assert.deepEqual(JSON.parse(stored).model_drivers, [{model_driver_id: "kimi", models: [{id: "keep"}]}]);
    assert.deepEqual(JSON.parse(stored).provider_rules, [{provider_profile_id: "openai"}]);
    assert.deepEqual(JSON.parse(stored).known_providers, []);
    assert.deepEqual(JSON.parse(stored).logical_trees, []);
    assert.equal(await readFile(join(root, "providers", "openai.json"), "utf8"), '{"provider_profile_id":"openai"}');
    assert.equal(await readFile(join(root, "models", "kimi.json"), "utf8"), '{"model_driver_id":"kimi"}');
    await restore();
    await restore();
    assert.equal(stored, original);
    assert.equal(await readFile(file, "utf8"), bytes);
    assert.equal((await stat(file)).mode, before.mode);
    assert.deepEqual((await readdir(join(root, "models"))).sort(), ["custom-name.json", "kimi.json"]);
    assert.deepEqual(await readdir(join(root, "logical-tree")), ["tree.json"]);
  } finally {
    await rm(root, {recursive: true, force: true});
  }
});

test("metadata override isolation rolls back moved files when setup fails after a system-config write", async () => {
  const root = await mkdtemp(join(tmpdir(), "aicc-feed-rollback-"));
  const original = '{"schema_version":1,"provider_rules":[{"provider_profile_id":"openai"}]}';
  let stored = original;
  let writes = 0;
  const client: RpcClient = {call: async (method, params) => {
    if (method === "sys_config_get") return {value: stored};
    stored = (params as {value: string}).value;
    if (++writes === 1) throw new Error("connection lost after write");
    return null;
  }};
  try {
    await mkdir(join(root, "providers"));
    const file = join(root, "providers", "override.json");
    const bytes = '{"provider_profile_id":"openai","models":[{"id":"whole-file"}]}';
    await writeFile(file, bytes);
    await assert.rejects(isolateMetadataOverrides({systemConfig: client, localRoot: root,
      items: [{kind: "provider_rules", id: "openai"}]}), /connection lost/);
    assert.equal(stored, original);
    assert.equal(await readFile(file, "utf8"), bytes);
    assert.deepEqual(await readdir(join(root, "providers")), ["override.json"]);
  } finally {
    await rm(root, {recursive: true, force: true});
  }
});

test("metadata override restoration retries with refreshed authentication", async () => {
  const root = await mkdtemp(join(tmpdir(), "aicc-feed-auth-"));
  const original = '{"schema_version":1,"model_drivers":[{"model_driver_id":"openai"}]}';
  let expired = false;
  const client: RpcClient = {call: async (method) => {
    if (method === "sys_config_get") return {value: original};
    if (expired) throw new Error("ExpiredSignature");
    return null;
  }};
  try {
    const restore = await isolateMetadataOverrides({systemConfig: client, localRoot: root,
      items: [{kind: "model_driver", id: "openai"}]});
    expired = true;
    await assert.rejects(restore(), AggregateError);
    let restored = 0;
    await restore({call: async (method, params) => {
      assert.equal(method, "sys_config_set");
      assert.equal((params as {value: string}).value, original);
      restored += 1;
      return null;
    }});
    await restore();
    assert.equal(restored, 1);
  } finally {
    await rm(root, {recursive: true, force: true});
  }
});

test("system-config metadata override adds whole documents and restores or deletes the key", async () => {
  const calls: Array<[string, Record<string, unknown>]> = [];
  let stored: string | null = '{"schema_version":1,"model_drivers":[{"model_driver_id":"openai","models":[]},{"model_driver_id":"kimi"}]}';
  const client: RpcClient = {call: async (method, params) => {
    calls.push([method, params]);
    if (method === "sys_config_get") {
      if (stored === null) throw new Error("key not found");
      return {value: stored};
    }
    if (method === "sys_config_delete") {
      stored = null;
      return null;
    }
    stored = (params as {value: string}).value;
    return null;
  }};
  const original = stored;
  const restore = await overrideSystemConfigMetadata({systemConfig: client, items: [
    {kind: "model_driver", contents: {model_driver_id: "openai", models: [{id: "local"}]}},
  ]});
  assert.deepEqual(JSON.parse(stored!).model_drivers, [
    {model_driver_id: "kimi"},
    {model_driver_id: "openai", models: [{id: "local"}]},
  ]);
  await restore();
  await restore();
  assert.equal(stored, original);

  stored = null;
  const restoreAbsent = await overrideSystemConfigMetadata({systemConfig: client, items: [
    {kind: "provider_rules", contents: {provider_profile_id: "openai"}},
  ]});
  assert.deepEqual(JSON.parse(stored!), {schema_version: 1, provider_rules: [{provider_profile_id: "openai"}]});
  await restoreAbsent();
  assert.equal(stored, null);
  assert.equal(calls.filter(([method]) => method === "sys_config_delete").length, 1);
});

const publisherEntry = (did: string, trust = 50) => ({
  did,
  keys: [{kid: `${did}#feed-1`, jwk: {kty: "OKP", crv: "Ed25519", x: "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo"}}],
  trust: {"*": trust},
});

test("the local test file keeps foreign entries, replaces the test's own and restores the original bytes", async () => {
  const root = await mkdtemp(join(tmpdir(), "aicc-feed-local-"));
  try {
    const path = join(root, "etc/config_feed/local.json");
    await mkdir(dirname(path), {recursive: true});
    const original = JSON.stringify({
      publishers: [publisherEntry("did:web:keep.example"), publisherEntry("did:web:test.example", 1)],
      sources: [{url: "http://127.0.0.1:1/keep"}, {url: "http://127.0.0.1:2/feed/", enabled: false}],
    }, null, 1);
    await writeFile(path, original);
    const settings = await LocalTestFileSettings.open(root);
    assert.equal(settings.origin, "local_test");
    await settings.apply({publishers: [publisherEntry("did:web:test.example")], sources: [{url: "http://127.0.0.1:2/feed", interval_secs: 3600}]});
    await settings.apply({publishers: [publisherEntry("did:web:test.example", -1)], sources: [{url: "http://127.0.0.1:3/other"}]});
    const written = JSON.parse(await readFile(path, "utf8"));
    assert.deepEqual(written.publishers.map((entry: {did: string; trust: Record<string, number>}) => [entry.did, entry.trust["*"]]),
      [["did:web:keep.example", 50], ["did:web:test.example", -1]]);
    assert.deepEqual(written.sources.map((source: {url: string}) => source.url),
      ["http://127.0.0.1:1/keep", "http://127.0.0.1:2/feed/", "http://127.0.0.1:3/other"]);
    await settings.restore();
    assert.equal(await readFile(path, "utf8"), original);

    const fresh = await mkdtemp(join(tmpdir(), "aicc-feed-local-fresh-"));
    const created = await LocalTestFileSettings.open(fresh);
    await created.apply({publishers: [publisherEntry("did:web:test.example")], sources: [{url: "http://127.0.0.1:2/feed"}]});
    assert.equal(JSON.parse(await readFile(join(fresh, "etc/config_feed/local.json"), "utf8")).publishers.length, 1);
    await created.restore();
    await assert.rejects(stat(join(fresh, "etc/config_feed")), {code: "ENOENT"});
    await rm(fresh, {recursive: true, force: true});
  } finally {
    await rm(root, {recursive: true, force: true});
  }
});

test("Control Panel feed settings write with the version they read and restore the stored documents", async () => {
  const calls: Array<[string, Record<string, unknown>]> = [];
  let publishersVersion: number | null = 7;
  let sourcesVersion: number | null = null;
  const stored = {publishers: [publisherEntry("did:web:keep.example")]};
  const client: RpcClient = {call: async (method, params) => {
    calls.push([method, params]);
    if (method === "config_feed.publishers.get") {
      return {publishers: [], stored, version: publishersVersion};
    }
    if (method === "config_feed.sources.get") return {sources: [], stored: null, version: sourcesVersion};
    if (method === "config_feed.publishers.set") {
      assert.equal(params.version, publishersVersion);
      publishersVersion = (publishersVersion ?? 0) + 1;
      return {publishers: params.publishers, stored: {publishers: params.publishers}, version: publishersVersion};
    }
    assert.equal(method, "config_feed.sources.set");
    assert.equal(params.version, sourcesVersion);
    sourcesVersion = (sourcesVersion ?? 0) + 1;
    return {sources: params.sources, stored: {sources: params.sources}, version: sourcesVersion};
  }};
  const settings = await ControlPanelFeedSettings.open(client);
  assert.equal(settings.origin, "system");
  await settings.apply({publishers: [publisherEntry("did:web:test.example")], sources: [{url: "http://127.0.0.1:9/feed"}]});
  await settings.restore();
  const sets = calls.filter(([method]) => method.endsWith(".set"));
  assert.deepEqual(sets.map(([method, params]) => [method, params.version]), [
    ["config_feed.publishers.set", 7],
    ["config_feed.sources.set", null],
    ["config_feed.publishers.set", 8],
    ["config_feed.sources.set", 1],
  ]);
  assert.deepEqual((sets[0][1].publishers as Array<{did: string}>).map((entry) => entry.did),
    ["did:web:keep.example", "did:web:test.example"]);
  assert.deepEqual(sets[2][1].publishers, stored.publishers);
  assert.deepEqual(sets[3][1].sources, []);
});

function fakeSnapshotJwt(claims: Record<string, unknown>): string {
  const part = (value: unknown) => Buffer.from(JSON.stringify(value)).toString("base64url");
  return `${part({alg: "EdDSA", kid: "k"})}.${part(claims)}.sig`;
}

test("the static feed server serves mounted folders only and records credential headers", async () => {
  const root = await mkdtemp(join(tmpdir(), "aicc-feed-server-"));
  const server = await StaticFeedServer.start();
  try {
    const itemPath = "items/abc.json";
    await mkdir(join(root, "aicc/stable"), {recursive: true});
    await mkdir(join(root, "aicc/items"), {recursive: true});
    await writeFile(join(root, "aicc/stable/snapshot.jwt"), fakeSnapshotJwt({
      publisher: "did:web:test.example", namespace: "aicc", channel: "stable", iat: 10, exp: 20,
      items: [{kind: "known_provider", id: "x", obj_id: "cfgitem:abc", path: itemPath, iat: 9, schema_version: 1}],
    }));
    await writeFile(join(root, "aicc", itemPath), JSON.stringify({namespace: "aicc", kind: "known_provider", id: "x",
      iat: 9, schema_version: 1, content: {catalog_id: "x"}}));
    const url = server.mount("primary", root);
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+\/primary$/);
    const snapshot = await fetch(`${url}/aicc/stable/snapshot.jwt`);
    assert.equal(snapshot.status, 200);
    assert.equal((await readSnapshotClaims(root)).iat, 10);
    assert.equal((await fetch(`${url}/aicc/../../etc/passwd`)).status, 404);
    assert.equal((await fetch(`${url.replace("/primary", "/other")}/aicc/stable/snapshot.jwt`)).status, 404);
    assert.deepEqual(server.credentialedRequests(), []);
    await fetch(`${url}/aicc/${itemPath}`, {headers: {authorization: "Bearer leaked"}});
    assert.deepEqual(server.credentialedRequests().map((request) => request.path), [`/primary/aicc/${itemPath}`]);
    server.unmount("primary");
    assert.equal((await fetch(`${url}/aicc/stable/snapshot.jwt`)).status, 404);

    const objId = await tamperPublishedItem(root, "known_provider", "x");
    assert.equal(objId, "cfgitem:abc");
    const tampered = JSON.parse(await readFile(join(root, "aicc", itemPath), "utf8"));
    assert.equal(tampered.content.aicc_acceptance_tampered, true);
    assert.equal(tampered.content.catalog_id, "x");
    await assert.rejects(tamperPublishedItem(root, "known_provider", "missing"), /no known_provider\/missing/);
    assert.equal(testPublisherDid("aicc-t1-2026-11-29T01-02-03-000Z-AbCd", "primary"),
      "did:web:primary-aicc-t1-2026-11-29t01-02-03-000z-abcd.aicc-acceptance.test");
  } finally {
    await server.stop();
    await rm(root, {recursive: true, force: true});
  }
});

test("check_now helpers accept a snapshot pulled by AICC's own scheduler and refuse a changed set", async () => {
  const status = (generation: number, digest: string, iat: number | null) => ({
    generation,
    feed: {digest, publishers: [{did: "did:web:p.example", snapshot: iat === null ? null : {iat}}]},
    providers: [{provider_instance_name: "a", metadata_applied_seq: generation, routable: true}],
  });
  const report = (outcome: Record<string, unknown>, generation: number, changed = false) => ({
    started_at: 1, sources: [{url: "http://h/feed", channel: "stable", outcome}],
    generation_before: generation, generation, digest_changed: changed, compose_error: null,
  });
  const unchanged = {result: "unchanged", publisher: "did:web:p.example", snapshot_iat: 5, repaired_items: 0};
  expectSnapshotTaken({report: report(unchanged, 3), status: status(3, "d", 5)} as never, "http://h/feed/", "did:web:p.example", 5);
  assert.throws(() => expectSnapshotTaken({report: report(unchanged, 3), status: status(3, "d", 4)} as never,
    "http://h/feed", "did:web:p.example", 5), /reports snapshot/);
  assert.throws(() => expectSnapshotTaken({report: report({result: "rejected", publisher: null, snapshot_iat: null, reason: "x"}, 3),
    status: status(3, "d", 5)} as never, "http://h/feed", "did:web:p.example", 5), /expected the snapshot/);
  assert.equal(expectOutcome(report({result: "rejected", publisher: null, snapshot_iat: null, reason: "kid"}, 3) as never,
    "http://h/feed", "rejected").reason, "kid");
  assert.throws(() => expectOutcome(report(unchanged, 3) as never, "http://h/other", "unchanged"), /did not check/);

  let generation = 3;
  let digest = "d";
  const aicc: RpcClient = {call: async (method) => {
    if (method === "metadata_feed.status") return status(generation, digest, 5);
    assert.equal(method, "metadata_feed.check_now");
    return {report: report(unchanged, generation, digest !== "d"), status: status(generation, digest, 5)};
  }};
  await checkNowUnchanged(aicc);
  assert.equal((await waitMetadataConverged(aicc, 3, 1_000)).generation, 3);
  await assert.rejects(waitMetadataConverged(aicc, 4, 300), /did not converge/);
  const items = {generation: 3, items: [{kind: "model_driver", id: "openai", obj_id: "cfgitem:1", iat: 1, schema_version: 1,
    origin: {type: "publisher", did: "did:web:p.example", snapshot_iat: 5}, trust: 50, shadowed: []}]};
  assert.ok(isFromPublisher(requireItem(items as never, "model_driver", "openai"), "did:web:p.example"));
  assert.throws(() => requireItem(items as never, "model_driver", "kimi"), /has no model_driver\/kimi/);
  const realCheckNow = aicc.call;
  aicc.call = async (method, params) => {
    if (method === "metadata_feed.check_now") {
      generation = 4;
      digest = "e";
      return {report: {...report(unchanged, 4, true), generation_before: 3}, status: status(4, "e", 5)};
    }
    return realCheckNow(method, params);
  };
  await assert.rejects(checkNowUnchanged(aicc), /effective metadata changed/);
});

test("the config-feed CLI builds, signs and verifies a publish folder the static server can serve", {
  skip: process.env.AICC_ACCEPTANCE_CONFIG_FEED_CLI === "1"
    ? false
    : "set AICC_ACCEPTANCE_CONFIG_FEED_CLI=1 to build and run config-feed (cargo)",
  timeout: 900_000,
}, async () => {
  const work = await createFeedWorkRoot("selftest");
  const server = await StaticFeedServer.start();
  try {
    const cli = new ConfigFeedCli({binary: process.env.AICC_CONFIG_FEED_BIN || undefined});
    const publisher = await FeedPublisher.create({cli, workRoot: work, name: "primary",
      did: testPublisherDid("selftest", "primary")});
    assert.deepEqual(publisher.entry.trust, { aicc: 50 });
    assert.equal(publisher.entry.keys[0].kid, `${publisher.did}#feed-1`);
    const v1 = await publisher.publish(await buildDynamicCatalogItems("v1"));
    assert.deepEqual(v1.items.map((item) => `${item.kind}:${item.id}`).sort(), [
      "known_provider:aicc-config-feed-openai",
      "model_driver:openai",
      "provider_rules:aicc-config-feed-openai",
      "provider_rules:sn",
    ]);
    const lock = JSON.parse(await readFile(join(AICC_METADATA_DIR, "feed.lock.json"), "utf8")) as {
      items: Array<{kind: string; id: string; iat: number}>;
    };
    const preinstalled = lock.items.find((item) => item.kind === "model_driver" && item.id === "openai")!;
    const openAi = v1.items.find((item) => item.kind === "model_driver" && item.id === "openai")!;
    assert.ok(openAi.iat > preinstalled.iat, "a changed item gets a newer iat than the preinstalled one");
    const v2 = await publisher.publish(await buildDynamicCatalogItems("v2"));
    assert.ok(v2.iat > v1.iat);
    const rules = (snapshot: typeof v1) =>
      snapshot.items.find((item) => item.kind === "provider_rules" && item.id === "aicc-config-feed-openai")!;
    assert.equal(rules(v2).obj_id, rules(v1).obj_id, "unchanged content keeps its iat and ObjId");
    const replay = await publisher.copyFolder("replay");
    assert.equal((await readSnapshotClaims(replay)).iat, v2.iat);
    const back = await publisher.publish(await buildDynamicCatalogItems("v1"));
    const openAiBack = back.items.find((item) => item.kind === "model_driver" && item.id === "openai")!;
    assert.ok(openAiBack.iat > openAi.iat && openAiBack.obj_id !== openAi.obj_id, "republished content gets a new iat");
    const url = server.mount("primary", publisher.feedRoot);
    const response = await fetch(`${url}/aicc/stable/snapshot.jwt`);
    assert.equal(response.status, 200);
    const item = await fetch(`${url}/aicc/${openAiBack.path}`);
    assert.equal(item.status, 200);
    assert.equal((await item.json() as {kind: string}).kind, "model_driver");
    await tamperPublishedItem(replay, "known_provider", "aicc-config-feed-openai");
    const trust = join(work, "trust.json");
    await writeFile(trust, JSON.stringify({publishers: [publisher.entry]}));
    await assert.rejects(cli.verify(replay, trust),
      /known_provider\/aicc-config-feed-openai .*ObjId is \S+, the snapshot says/);
  } finally {
    await server.stop();
    await rm(work, {recursive: true, force: true});
  }
});

test("judge model selection prefers current exact Gemini and honors overrides", () => {
  const inventories: ProviderInventory[] = [
    {
      provider_driver: "openai",
      provider_instance_name: "openai-main",
      models: [{
        exact_model: "gpt-5.6-sol@openai-main",
        provider_model_id: "gpt-5.6-sol",
        api_types: ["llm"],
        logical_mounts: [],
      }],
    },
    {
      provider_driver: "google-gemini",
      provider_instance_name: "google-gemini-main",
      models: [{
        exact_model: "gemini-3.7-flash@google-gemini-main",
        provider_model_id: "gemini-3.7-flash",
        api_types: ["llm"],
        logical_mounts: [],
      }],
    },
  ];
  assert.equal(
    selectJudgeModel("llm.plan.default", inventories),
    "gemini-3.7-flash@google-gemini-main",
  );
  assert.equal(selectJudgeModel("custom@judge", inventories), "custom@judge");
  assert.doesNotThrow(() =>
    assertJudgeModelAvailable(
      "gemini-3.7-flash@google-gemini-main",
      inventories,
    )
  );
  assert.throws(
    () => assertJudgeModelAvailable("missing@judge", inventories),
    /not present in the selected Provider inventories/,
  );
  assert.doesNotThrow(() =>
    assertJudgeModelAvailable("llm.logical.judge", inventories)
  );
  assert.equal(
    judgeProviderDriver("gemini-3.7-flash@google-gemini-main", inventories),
    "google-gemini",
  );
  assert.equal(judgeProviderDriver("llm.logical.judge", inventories), "judge");
});

test("Judge verdict parser enforces the requested strict schema", () => {
  assert.deepEqual(
    parseJudgeVerdict('{"pass":true,"score":0.9,"reason":"meets rubric"}', 0.8),
    {
      passed: true,
      score: 0.9,
      reason: "meets rubric",
    },
  );
  assert.throws(() =>
    parseJudgeVerdict('{"pass":true,"score":0.9,"reasoning":"ok"}', 0.8)
  );
  assert.throws(() =>
    parseJudgeVerdict('{"pass":true,"score":0.9,"reason":"ok","extra":1}', 0.8)
  );
  assert.throws(() =>
    parseJudgeVerdict('{"pass":true,"score":0.7,"reason":"ok"}', 0.8)
  );
  assert.equal(
    parseJudgeVerdict(
      `{"pass":true,"score":0.9,"reason":"${"x".repeat(241)}"}`,
      0.8,
    ).reason.length,
    240,
  );
  assert.throws(() =>
    parseJudgeVerdict('prefix {"pass":true,"score":0.9,"reason":"ok"}', 0.8)
  );
  assert.deepEqual(
    parseJudgeVerdictTexts([
      "We need a strict JSON verdict.",
      '{"pass":true,"score":0.9,"reason":"meets rubric"}',
    ], 0.8),
    { passed: true, score: 0.9, reason: "meets rubric" },
  );
  assert.throws(() =>
    parseJudgeVerdictTexts([
      'prefix {"pass":true,"score":0.9,"reason":"ok"}',
      '{"pass":true,"score":0.9,"reason":"ok","extra":1}',
    ], 0.8)
  );
});

test("Judge request uses the canonical nested JSON schema response format", async () => {
  let captured: Record<string, unknown> | undefined;
  await runJudge({
    aicc: {} as never,
    taskManager: {} as never,
    model: "judge-model@judge-provider",
    runId: "judge-run",
    caseId: "judge-case",
    rubricVersion: "test",
    rubric: ["output is correct"],
    testedModel: "tested-model@tested-provider",
    testedProviderInstance: "tested-provider",
    preferDifferentProvider: true,
    threshold: 0.7,
    testedRequest: {},
    terminalResponse: {},
    timeoutMs: 1_000,
    invoke: (request) => {
      captured = request;
      return Promise.resolve({
        task_id: "judge-task",
        status: "succeeded",
        result: {
          message: { content: '{"pass":true,"score":1,"reason":"ok"}' },
        },
      });
    },
  });
  const inputJson = (captured?.payload as Record<string, unknown>)
    .input_json as Record<string, unknown>;
  assert.match(
    JSON.stringify(inputJson.messages),
    /do not require an output attachment/,
  );
  assert.deepEqual(inputJson.response_format, {
    type: "json_schema",
    json_schema: {
      name: "aicc_t2_judge_verdict",
      strict: true,
      schema: {
        type: "object",
        properties: {
          pass: { type: "boolean" },
          score: { type: "number", description: "Must be between 0 and 1." },
          reason: { type: "string", pattern: ".+", description: "Must be 240 characters or fewer." },
        },
        required: ["pass", "score", "reason"],
        additionalProperties: false,
      },
    },
  });
});

test("Judge video resources retain a filename for Qwen Responses lowering", async () => {
  let captured: Record<string, unknown> | undefined;
  await callChatCompletions({
    call: (_method, params) => {
      captured = params;
      return Promise.resolve({ task_id: "judge-video", status: "running" });
    },
  }, {
    model: { alias: "qwen3.8-omni-flash@qwen-t2" },
    payload: {
      input_json: {
        messages: [{
          role: "user",
          content: [{ type: "text", text: "judge" }],
        }],
      },
      resources: [{
        kind: "url",
        url: "https://example.test/result.mp4",
        mime_hint: "video/mp4",
      }],
    },
  });
  assert.deepEqual(
    ((captured?.messages as Array<Record<string, unknown>>)[0]
      .content as unknown[])[1],
    {
      type: "document",
      source: {
        kind: "url",
        url: "https://example.test/result.mp4",
        mime_hint: "video/mp4",
      },
      title: "video.mp4",
    },
  );
});

test("shared TOML parser accepts finite decimal and exponent numbers", () => {
  assert.deepEqual(parseToml("cost = 0.01\nsmall = -2.5e-3\nwhole = 8\n"), {
    cost: 0.01,
    small: -0.0025,
    whole: 8,
  });
  assert.throws(() => parseToml("cost = 1e999\n"), /non-finite TOML number/);
});

test("Judge text extraction ignores echoed Provider request bodies", () => {
  const texts = responseText({
    result: {
      message: {
        content: [
          { type: "text", text: '{"pass":true}' },
          { type: "thinking", text: "untrusted private reasoning" },
        ],
      },
      extra: {
        candidate_text: "untrusted duplicated transcript",
        provider_io: {
          input: { messages: [{ content: "untrusted echoed judge prompt" }] },
        },
      },
    },
  });
  assert.deepEqual(texts, ['{"pass":true}']);
});

test("Judge resource extraction includes request resources and output artifacts", () => {
  assert.deepEqual(
    outputResources({
      payload: {
        resources: [{
          kind: "base64",
          mime: "image/png",
          data_base64: "aW1hZ2U=",
        }],
      },
      result: {
        artifacts: [{
          mime: "audio/mpeg",
          resource: { kind: "named_object", obj_id: "chunk:test" },
        }],
      },
    }),
    [{
      type: "image",
      source: { kind: "base64", mime: "image/png", data_base64: "aW1hZ2U=" },
    }, {
      type: "document",
      source: {
        kind: "named_object",
        obj_id: "chunk:test",
        mime_hint: "audio/mpeg",
      },
    }],
  );
});

test("LLM acceptance exposes only the breaking-change chat method", async () => {
  assert.deepEqual(methodsForApiType("llm"), ["chat.completions.create"]);
  assert.doesNotMatch(JSON.stringify(await baseline()), /llm\.completion/);
});

test("canonical requirements preserve separate api_type and method value sets", async () => {
  const source = await readFile(
    join(here, "aicc_e2e_test_requirements.md"),
    "utf8",
  );
  const associations = parseCanonicalAssociationsFromRequirements(source);
  assert.deepEqual(associations.get("llm"), ["chat.completions.create"]);
  assert.deepEqual(associations.get("image.txt2img"), ["images.generate"]);
  assert.notEqual("image.txt2img", associations.get("image.txt2img")?.[0]);
  assert.deepEqual([...associations.keys()], CANONICAL_API_TYPES);
});

async function baseline() {
  return validateProviderBaseline(JSON.parse(
    await readFile(join(here, "provider_capability_baseline.json"), "utf8"),
  ));
}

function matrixInputs(inventories: ProviderInventory[]) {
  return {
    officialInventories: structuredClone(inventories),
    aiccInventories: inventories,
  };
}

test("openrouter catalog task types resolve onto the unified video API", async () => {
  const profile = (await baseline()).providers.find((item) =>
    item.provider_driver === "openrouter"
  )!;
  const declared = profile.official_catalog.task_type_api_types ?? {};
  for (const taskType of OPENROUTER_CATALOG_TASK_TYPES) {
    assert.ok(
      (declared[taskType] ?? []).length > 0,
      `openrouter task type ${taskType} has no task_type_api_types mapping`,
    );
  }
  const taskTypes = (input: string[]) =>
    openRouterTaskTypes({
      id: "fixture/video",
      architecture: { input_modalities: input, output_modalities: ["video"] },
    });
  assert.deepEqual(taskTypes(["text"]), ["video.generate"]);
  assert.deepEqual(taskTypes(["image"]), ["video.generate"]);
  assert.deepEqual(taskTypes(["text", "image"]), ["video.generate"]);
  assert.deepEqual(taskTypes(["video"]), ["video.generate"]);
});

test("official catalog fetches paginated Provider inventory independently of AICC", async () => {
  const profile = (await baseline()).providers.find((item) =>
    item.provider_driver === "claude"
  )!;
  const requests: URL[] = [];
  const ids = await fetchOfficialModelIds({
    profile,
    token: "catalog-test-token",
    timeoutMs: 1_000,
    fetcher: async (input, init) => {
      const url = new URL(input.toString());
      requests.push(url);
      assert.equal(
        new Headers(init?.headers).get("x-api-key"),
        "catalog-test-token",
      );
      return new Response(
        JSON.stringify(
          requests.length === 1
            ? {
              data: [{ id: "claude-opus-5" }],
              has_more: true,
              last_id: "page-1",
            }
            : { data: [{ id: "claude-fable-5" }], has_more: false },
        ),
        {
          status: 200,
          headers: { "content-type": "application/json" },
        },
      );
    },
  });
  assert.deepEqual(ids, ["claude-fable-5", "claude-opus-5"]);
  assert.equal(requests[1].searchParams.get("after_id"), "page-1");
});

test("official catalog endpoint can follow an explicitly configured Provider region", async () => {
  const providerBaseline = await baseline();
  const requests: URL[] = [];
  const requestHeaders: Headers[] = [];
  await fetchOfficialCatalogs({
    baseline: providerBaseline,
    drivers: ["minimax"],
    instanceNames: { minimax: "minimax-cn" },
    tokens: { minimax: "catalog-test-token" },
    endpointOverrides: {
      minimax: "https://api.minimaxi.com/anthropic/v1/models",
    },
    timeoutMs: 1_000,
    fetcher: async (input, init) => {
      requests.push(new URL(input.toString()));
      requestHeaders.push(new Headers(init?.headers));
      return new Response(JSON.stringify({ data: [{ id: "MiniMax-M3" }] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    },
  });
  assert.equal(
    requests[0].toString(),
    "https://api.minimaxi.com/anthropic/v1/models?limit=1000",
  );
  assert.equal(requestHeaders[0].get("x-api-key"), "catalog-test-token");
  assert.equal(requestHeaders[0].get("anthropic-version"), null);
});

test("MiniMax official documentation supplements media models omitted by models API", async () => {
  const providerBaseline = await baseline();
  const inventory = (await fetchOfficialCatalogs({
    baseline: providerBaseline,
    drivers: ["minimax"],
    instanceNames: { minimax: "minimax-cn" },
    tokens: { minimax: "catalog-test-token" },
    timeoutMs: 1_000,
    fetcher: async () =>
      new Response(
        JSON.stringify({
          data: [{ id: "MiniMax-M3" }],
        }),
        { status: 200 },
      ),
  }))[0];
  assert.deepEqual(
    inventory.models.map((model) => model.provider_model_id),
    [
      "asr-1.0",
      "image-01",
      "MiniMax-H3",
      "MiniMax-H3-Max",
      "MiniMax-M3",
      "speech-2.8-hd",
      "speech-2.8-turbo",
    ],
  );
});

test("Qwen official documentation supplements media models omitted by models API", async () => {
  const providerBaseline = await baseline();
  const inventory = (await fetchOfficialCatalogs({
    baseline: providerBaseline,
    drivers: ["qwen"],
    instanceNames: { qwen: "qwen-t2" },
    tokens: { qwen: "catalog-test-token" },
    endpointOverrides: {
      qwen: "https://dashscope.aliyuncs.com/compatible-mode/v1/models",
    },
    timeoutMs: 1_000,
    fetcher: async () =>
      new Response(
        JSON.stringify({
          object: "list",
          data: [{ id: "qwen3.8-flash", object: "model" }],
        }),
        { status: 200 },
      ),
  }))[0];
  assert.deepEqual(
    inventory.models.map((model) => model.provider_model_id),
    ["qwen-image-edit", "qwen3.8-flash", "wan2.6-t2v", "wanx2.1-t2i-turbo"],
  );
});

test("Kimi account inventory is never supplemented from public documentation", async () => {
  const providerBaseline = await baseline();
  const inventory = (await fetchOfficialCatalogs({
    baseline: providerBaseline,
    drivers: ["kimi"],
    instanceNames: { kimi: "kimi-main" },
    tokens: { kimi: "catalog-test-token" },
    timeoutMs: 1_000,
    fetcher: async () =>
      new Response(
        JSON.stringify({
          object: "list",
          data: [{ id: "kimi-k2.6", object: "model" }],
        }),
        { status: 200 },
      ),
  }))[0];
  assert.deepEqual(
    inventory.models.map((model) => model.provider_model_id),
    ["kimi-k2.6"],
  );
});

test("Doubao official catalog preserves lifecycle and task evidence without cross-product speech inventory", async () => {
  const providerBaseline = await baseline();
  const inventory = (await fetchOfficialCatalogs({
    baseline: providerBaseline,
    drivers: ["doubao"],
    instanceNames: { doubao: "doubao-main" },
    tokens: { doubao: "catalog-test-token" },
    timeoutMs: 1_000,
    fetcher: async () =>
      new Response(
        JSON.stringify({
          object: "list",
          data: [
            {
              id: "doubao-seed-current",
              object: "model",
              task_type: ["text_generation"],
            },
            {
              id: "doubao-seed-retiring",
              object: "model",
              status: "Retiring",
              task_type: ["text_generation"],
            },
            {
              id: "doubao-seed-shutdown",
              object: "model",
              status: "Shutdown",
              task_type: ["text_generation"],
            },
          ],
        }),
        { status: 200 },
      ),
  }))[0];
  assert.deepEqual(
    inventory.models.map((model) => model.provider_model_id),
    ["doubao-seed-current", "doubao-seed-retiring", "doubao-seed-shutdown"],
  );
  assert.deepEqual(inventory.models[0].official_task_types, ["text_generation"]);
  assert.equal(inventory.models[1].official_lifecycle_status, "Retiring");
  assert.equal(inventory.models[2].official_lifecycle_status, "Shutdown");

  const filtered = filterPhysicalModels({
    baseline: providerBaseline,
    source: "official_catalog",
    inventories: [inventory],
  });
  assert.deepEqual(
    filtered.inventories[0].models.map((model) => model.provider_model_id),
    ["doubao-seed-current"],
  );
  assert.deepEqual(
    filtered.coverage.filter((item) => item.reason === "deprecated_or_retiring")
      .map((item) => item.provider_model_id),
    ["doubao-seed-retiring", "doubao-seed-shutdown"],
  );
});

test("Doubao T2 derives canonical cells from configured official task types", async () => {
  const inventory: ProviderInventory = {
    provider_driver: "doubao",
    provider_instance_name: "doubao-main",
    models: [{
      exact_model: "future-ark-model-260101@doubao-main",
      provider_model_id: "future-ark-model-260101",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
      official_task_types: [
        "text_generation",
        "visual_question_answering",
        "speech_to_text",
      ],
    }],
  };
  const result = analyzeProviderMatrix({
    baseline: await baseline(),
    officialInventories: [inventory],
    aiccInventories: [inventory],
  });
  assert.deepEqual(result.mismatches, []);
  assert.deepEqual(
    result.cells.map((cell) => cell.api_type).sort(),
    ["llm", "vision.caption", "vision.ocr"],
  );
});

test("frozen official inventory is explicit and does not make a network request", async () => {
  const profile = (await baseline()).providers.find((item) =>
    item.provider_driver === "doubao-agent-plan"
  )!;
  let requests = 0;
  const ids = await fetchOfficialModelIds({
    profile,
    timeoutMs: 1_000,
    fetcher: async () => {
      requests += 1;
      throw new Error("frozen inventory must not use the network");
    },
  });
  assert.deepEqual(ids, [
    "deepseek-v4-flash",
    "deepseek-v4-pro",
    "deepseek-v4.1-flash",
    "deepseek-v4.1-flash-economy",
    "doubao-embedding-vision",
    "doubao-seed-2.0-mini",
    "doubao-seed-2.1-lite",
    "doubao-seed-2.1-pro",
    "doubao-seed-evolving",
    "doubao-seed-tts-2.0",
    "doubao-seedance-2.0",
    "doubao-seedance-2.0-fast",
    "doubao-seedance-2.0-mini",
    "doubao-seedance-2.5",
    "doubao-seedream-5-0-pro",
    "doubao-seedream-5.0-flash",
    "glm-5.3",
    "glm-5.3-flash",
    "kimi-k2.8-preview",
    "kimi-k3",
    "kimi-k3.1-pro",
  ]);
  assert.equal(requests, 0);
  assert.equal(profile.official_catalog.checked_at, "2026-11-16");
  assert.match(
    profile.official_catalog.risk ?? "",
    /not revalidated at run time/,
  );
});

test("targeted T2 inventory reconciliation keeps only requested physical models", () => {
  const inventories: ProviderInventory[] = [{
    provider_driver: "doubao",
    provider_instance_name: "doubao-main",
    models: [
      {
        exact_model: "doubao-seed-2-0-lite-260428@doubao-main",
        provider_model_id: "doubao-seed-2-0-lite-260428",
        api_types: ["llm", "vision.ocr", "vision.caption"],
        logical_mounts: [],
      },
      {
        exact_model: "doubao-seedance-2-0-260128@doubao-main",
        provider_model_id: "doubao-seedance-2-0-260128",
        api_types: ["video.generate"],
        logical_mounts: [],
      },
    ],
  }];
  const scoped = scopeInventoriesToRequestedCases(inventories, [
    "t2.doubao.doubao-main.doubao-seed-2-0-lite-260428.vision.ocr",
  ]);
  assert.deepEqual(
    scoped[0].models.map((model) => model.provider_model_id),
    ["doubao-seed-2-0-lite-260428"],
  );
});

test("Doubao Agent Plan capability rules distinguish text-only and vision models", async () => {
  const instance = "doubao-agent-plan-main";
  const models: ProviderInventory["models"] = [
    {
      exact_model: `doubao-seed-2.1-pro@${instance}`,
      provider_model_id: "doubao-seed-2.1-pro",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    },
    {
      exact_model: `deepseek-v4-flash@${instance}`,
      provider_model_id: "deepseek-v4-flash",
      api_types: ["llm"],
      logical_mounts: [],
    },
    {
      exact_model: `deepseek-v4.1-flash@${instance}`,
      provider_model_id: "deepseek-v4.1-flash",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    },
    {
      exact_model: `glm-5.3@${instance}`,
      provider_model_id: "glm-5.3",
      api_types: ["llm"],
      logical_mounts: [],
    },
    {
      exact_model: `glm-5.3-flash@${instance}`,
      provider_model_id: "glm-5.3-flash",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    },
    {
      exact_model: `kimi-k3.1-pro@${instance}`,
      provider_model_id: "kimi-k3.1-pro",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    },
    {
      exact_model: `kimi-k3@${instance}`,
      provider_model_id: "kimi-k3",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    },
    {
      exact_model: `kimi-k2.8-preview@${instance}`,
      provider_model_id: "kimi-k2.8-preview",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    },
    {
      exact_model: `deepseek-v4.1-flash-economy@${instance}`,
      provider_model_id: "deepseek-v4.1-flash-economy",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    },
  ];
  const result = analyzeProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: instance,
      provider_driver: "doubao-agent-plan",
      models,
    }]),
  });
  assert.deepEqual(result.mismatches, []);
  assert.deepEqual(
    result.cells.filter((cell) =>
      cell.provider_model_id === "doubao-seed-2.1-pro"
    )
      .map((cell) => cell.api_type).sort(),
    ["llm", "vision.caption", "vision.ocr"],
  );
  assert.deepEqual(
    result.cells.filter((cell) =>
      cell.provider_model_id === "deepseek-v4-flash"
    )
      .map((cell) => cell.api_type),
    ["llm"],
  );
  assert.deepEqual(
    result.cells.filter((cell) =>
      cell.provider_model_id === "deepseek-v4.1-flash"
    )
      .map((cell) => cell.api_type).sort(),
    ["llm", "vision.caption", "vision.ocr"],
  );
  for (
    const model of [
      "glm-5.3-flash",
      "kimi-k3.1-pro",
      "kimi-k2.8-preview",
      "kimi-k3",
      "deepseek-v4.1-flash-economy",
    ]
  ) {
    assert.deepEqual(
      result.cells.filter((cell) => cell.provider_model_id === model)
        .map((cell) => cell.api_type).sort(),
      ["llm", "vision.caption", "vision.ocr"],
    );
  }
  for (const model of ["deepseek-v4-flash", "glm-5.3"]) {
    assert.deepEqual(
      result.cells.filter((cell) => cell.provider_model_id === model)
        .map((cell) => cell.api_type),
      ["llm"],
    );
  }
});

test("SN official catalog requires authenticated bearer access", async () => {
  const profile = (await baseline()).providers.find((item) =>
    item.provider_driver === "sn-ai-provider"
  )!;
  await assert.rejects(
    fetchOfficialModelIds({
      profile,
      timeoutMs: 1_000,
      fetcher: async () => new Response(),
    }),
    /official catalog credential is required/,
  );
  const ids = await fetchOfficialModelIds({
    profile,
    token: "sn-session-token",
    timeoutMs: 1_000,
    fetcher: async (_input, init) => {
      assert.equal(
        new Headers(init?.headers).get("authorization"),
        "Bearer sn-session-token",
      );
      return new Response(JSON.stringify({ data: [{ id: "gpt-5" }] }), {
        status: 200,
      });
    },
  });
  assert.deepEqual(ids, ["gpt-5"]);
});

test("Fal official catalog verifies the parameterized endpoint protocol scope", async () => {
  const profile = (await baseline()).providers.find((item) =>
    item.provider_driver === "fal"
  )!;
  const expected = profile.official_catalog.endpoint_ids!;
  const ids = await fetchOfficialModelIds({
    profile,
    token: "fal-catalog-token",
    timeoutMs: 1_000,
    fetcher: async (input, init) => {
      const url = new URL(input.toString());
      assert.deepEqual(url.searchParams.getAll("endpoint_id"), expected);
      assert.equal(url.searchParams.get("status"), "active");
      assert.equal(url.searchParams.get("limit"), String(expected.length));
      assert.equal(
        new Headers(init?.headers).get("authorization"),
        "Key fal-catalog-token",
      );
      return new Response(
        JSON.stringify({
          models: expected.map((endpoint_id) => ({ endpoint_id })),
          has_more: false,
          next_cursor: null,
        }),
        { status: 200 },
      );
    },
  });
  assert.deepEqual(
    ids,
    [...expected].sort((left, right) => left.localeCompare(right)),
  );
});

test("Fal scoped catalog fails closed when an endpoint is no longer active", async () => {
  const profile = (await baseline()).providers.find((item) =>
    item.provider_driver === "fal"
  )!;
  await assert.rejects(
    fetchOfficialModelIds({
      profile,
      token: "fal-catalog-token",
      timeoutMs: 1_000,
      fetcher: async () =>
        new Response(
          JSON.stringify({
            models: profile.official_catalog.endpoint_ids!.slice(1).map((
              endpoint_id,
            ) => ({ endpoint_id })),
            has_more: false,
          }),
          { status: 200 },
        ),
    }),
    /official catalog scope mismatch.*missing=fal-ai\/esrgan/,
  );
});

test("official catalog network failures do not expose query credentials", async () => {
  const profile = (await baseline()).providers.find((item) =>
    item.provider_driver === "google-gemini"
  )!;
  await assert.rejects(
    fetchOfficialModelIds({
      profile,
      token: "catalog-secret-value",
      timeoutMs: 1_000,
      fetcher: async (input) => {
        throw new Error(`failed ${input.toString()}`);
      },
    }),
    (error: unknown) => {
      assert.doesNotMatch(String(error), /catalog-secret-value/);
      assert.match(String(error), /network error/);
      return true;
    },
  );
});

test("T2 stops each selected Provider inventory refresh after its first success", async () => {
  const selected: ProviderInventory[] = ["openai", "claude"].map((driver) => ({
    provider_driver: driver,
    provider_instance_name: `${driver}-main`,
    inventory_revision: `${driver}-before`,
    models: [],
  }));
  const calls: Array<{ method: string; params: Record<string, unknown> }> = [];
  let reads = 0;
  const result = await refreshProviderInventoriesUntilSuccess({
    aicc: {
      call: async (method, params) => {
        calls.push({ method, params });
        return {
          ok: true,
          provider_instance_name: params.provider_instance_name,
          inventory_revision: `${params.provider_instance_name}-refresh`,
          unmatched_count: 2,
        };
      },
    },
    selectedInventories: selected,
    readInventories: async () => {
      reads += 1;
      return selected.map((inventory) => ({
        ...inventory,
        inventory_revision: `${inventory.provider_driver}-after`,
      }));
    },
    maxAttempts: 3,
    retryDelayMs: 0,
  });
  assert.equal(reads, 1);
  assert.deepEqual(
    calls,
    selected.map((inventory) => ({
      method: "provider.refresh_models",
      params: { provider_instance_name: inventory.provider_instance_name },
    })),
  );
  assert.deepEqual(
    result.evidence.map((item) => item.after_inventory_revision),
    ["openai-after", "claude-after"],
  );
  assert.deepEqual(
    result.evidence.map((item) => item.unmatched_count),
    [2, 2],
  );
});

test("T2 stops before models.list when a Provider inventory refresh fails", async () => {
  let refreshCalls = 0;
  let reads = 0;
  await assert.rejects(
    refreshProviderInventoriesUntilSuccess({
      aicc: {
        call: async () => {
          refreshCalls += 1;
          return { ok: false };
        },
      },
      selectedInventories: [{
        provider_driver: "openai",
        provider_instance_name: "openai-main",
        models: [],
      }],
      readInventories: async () => {
        reads += 1;
        return [];
      },
      maxAttempts: 3,
      retryDelayMs: 0,
    }),
    /provider inventory refresh failed/,
  );
  assert.equal(refreshCalls, 3);
  assert.equal(reads, 0);
});

test("T2 inventory refresh backs off until the first success and then stops", async () => {
  let refreshCalls = 0;
  const delays: number[] = [];
  const result = await refreshProviderInventoriesUntilSuccess({
    aicc: {
      call: async (_method, params) => {
        refreshCalls += 1;
        if (refreshCalls < 3) throw new Error("rate limited");
        return {
          ok: true,
          provider_instance_name: params.provider_instance_name,
          inventory_revision: "openai-success",
        };
      },
    },
    selectedInventories: [{
      provider_driver: "openai",
      provider_instance_name: "openai-main",
      models: [],
    }],
    readInventories: async () => [{
      provider_driver: "openai",
      provider_instance_name: "openai-main",
      inventory_revision: "openai-success",
      models: [],
    }],
    maxAttempts: 5,
    retryDelayMs: 100,
    providerRetryDelayMs: { openai: 250 },
    sleep: async (delayMs) => {
      delays.push(delayMs);
    },
  });
  assert.equal(refreshCalls, 3);
  assert.deepEqual(delays, [250, 500]);
  assert.equal(result.evidence[0].attempt_count, 3);
});

test("official catalogs bind to refreshed AICC Provider instances", () => {
  const catalogs: ProviderInventory[] = [{
    provider_driver: "openai",
    provider_instance_name: "openai-catalog",
    models: [{
      exact_model: "gpt-5@openai-catalog",
      provider_model_id: "gpt-5",
      api_types: [],
      logical_mounts: [],
    }],
  }];
  const bound = bindOfficialCatalogInstances(catalogs, [{
    provider_driver: "openai",
    provider_instance_name: "openai-live",
    models: [],
  }]);
  assert.equal(bound[0].provider_instance_name, "openai-live");
  assert.equal(bound[0].models[0].exact_model, "gpt-5@openai-live");
});

test("official catalog is the inventory baseline and exposes AICC omissions", async () => {
  const instance = "openai-test-a";
  const officialInventories: ProviderInventory[] = [{
    provider_instance_name: instance,
    provider_driver: "openai",
    models: ["gpt-5.6-sol", "gpt-6"].map((id) => ({
      exact_model: `${id}@${instance}`,
      provider_model_id: id,
      api_types: [],
      logical_mounts: [],
    })),
  }];
  const aiccInventories: ProviderInventory[] = [{
    provider_instance_name: instance,
    provider_driver: "openai",
    models: [{
      exact_model: `gpt-5.6-sol@${instance}`,
      provider_model_id: "gpt-5.6-sol",
      api_types: ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    }],
  }];
  const result = analyzeProviderMatrix({
    baseline: await baseline(),
    officialInventories,
    aiccInventories,
  });
  assert.ok(
    result.mismatches.includes(
      "official_supported_but_aicc_missing openai/gpt-6",
    ),
  );
  assert.ok(
    result.cells.some((cell) => cell.provider_model_id === "gpt-5.6-sol"),
  );
  assert.ok(result.cells.every((cell) => cell.provider_model_id !== "gpt-6"));
});

test("official catalog coverage rules remove logical aliases and deduplicate physical models", async () => {
  const providerBaseline = structuredClone(await baseline());
  const openai = providerBaseline.providers.find((item) =>
    item.provider_driver === "openai"
  )!;
  openai.coverage_rules = [
    ...(openai.coverage_rules ?? []),
    {
      model_pattern: "gpt-current",
      action: "alias",
      physical_model_id: "gpt-5.6-sol",
      reason: "logical_alias",
      source_urls: ["https://platform.openai.com/docs/api-reference/models"],
      evidence_summary: "Test alias for one physical model.",
    },
    {
      model_pattern: "gpt-cheapest",
      action: "exclude",
      reason: "logical_alias",
      source_urls: ["https://platform.openai.com/docs/api-reference/models"],
      evidence_summary: "Test routing alias rather than a physical model.",
    },
  ];
  const result = filterPhysicalModels({
    baseline: providerBaseline,
    source: "official_catalog",
    inventories: [{
      provider_instance_name: "openai-main",
      provider_driver: "openai",
      models: ["gpt-5.6-sol", "gpt-current", "gpt-cheapest"].map((id) => ({
        exact_model: `${id}@openai-main`,
        provider_model_id: id,
        api_types: [],
        logical_mounts: [],
      })),
    }],
  });
  assert.deepEqual(
    result.inventories[0].models.map((model) => model.provider_model_id),
    ["gpt-5.6-sol"],
  );
  assert.equal(
    result.coverage.find((item) => item.provider_model_id === "gpt-current")
      ?.reason,
    "duplicate_physical_model",
  );
  assert.equal(
    result.coverage.find((item) => item.provider_model_id === "gpt-cheapest")
      ?.reason,
    "logical_alias",
  );
});

test("preflight covers protocol, providers, and static cases", async () => {
  const result = await runPreflight();
  assert.equal(result.canonical_api_types, CANONICAL_API_TYPES.length);
  assert.ok(result.static_cases > CANONICAL_API_TYPES.length);
  assert.ok(result.t15_cases > CANONICAL_API_TYPES.length);
  assert.equal(
    result.mock_provider_contract_version,
    MOCK_PROVIDER_CONTRACT_VERSION,
  );
  assert.ok(
    result.route_exposure.logical_routable > CANONICAL_API_TYPES.length,
  );
  assert.equal(result.route_exposure.unclassified, 0);
  assert.ok(Object.keys(result.route_exposure.by_provider_api).length > 10);
  assert.deepEqual(result.provider_drivers, [
    "claude",
    "deepseek",
    "doubao",
    "doubao-agent-plan",
    "doubao-speech",
    "fal",
    "glm",
    "google-gemini",
    "kimi",
    "minimax",
    "openai",
    "openrouter",
    "qwen",
    "sn-ai-provider",
    "typesafe",
  ]);
});

test("route exposure contract classifies every Provider Profile x Model Rule x API type", async () => {
  const providerBaseline = await baseline();
  const contract = await loadRouteExposureContract();
  const logicalEntrypoints = await loadLogicalEntrypointBaseline();
  const summary = assertRouteExposureCompleteness(
    providerBaseline,
    contract,
    logicalEntrypoints,
  );
  const expectedCells =
    providerBaseline.providers.flatMap((provider) =>
      provider.rules.flatMap((rule) => rule.api_types)
    ).length;
  assert.equal(
    summary.logical_routable + summary.exact_only + summary.excluded +
      summary.not_applicable,
    expectedCells,
  );
  assert.equal(summary.unclassified, 0);
});

test("route exposure cell snapshot rejects an API added under an existing model rule", async () => {
  const providerBaseline = structuredClone(await baseline());
  const contract = await loadRouteExposureContract();
  const logicalEntrypoints = await loadLogicalEntrypointBaseline();
  const qwen = providerBaseline.providers.find((provider) => provider.provider_driver === "qwen")!;
  for (const model of ["qwen3.8-max", "qwen3.8-flash", "qwen3.8-omni-flash", "qwen3.7-plus"]) {
    const rule = qwen.rules.find((item) => item.model_pattern === model)!;
    assert.deepEqual(rule.api_types, ["llm", "vision.ocr", "vision.caption"]);
  }
  assert.deepEqual(
    qwen.rules.find((item) => item.model_pattern === "wanx2.1-t2i-turbo")?.api_types,
    ["image.txt2img"],
  );
  assert.deepEqual(
    qwen.rules.find((item) => item.model_pattern === "qwen-image-edit")?.api_types,
    ["image.img2img"],
  );
  assert.deepEqual(
    qwen.rules.find((item) => item.model_pattern === "wan2.6-t2v")?.api_types,
    ["video.generate"],
  );
  const rule = qwen.rules.find((rule) => rule.model_pattern === "*")!;
  rule.api_types.push("vision.caption");
  rule.methods.push(...methodsForApiType("vision.caption"));
  assert.throws(
    () => assertRouteExposureCompleteness(providerBaseline, contract, logicalEntrypoints),
    /capability cell snapshot differs/,
  );
});

test("route exposure does not infer exact_only from a missing mount", async () => {
  const providerBaseline = await baseline();
  const contract = await loadRouteExposureContract();
  const logicalEntrypoints = await loadLogicalEntrypointBaseline();
  const openai = providerBaseline.providers.find((provider) =>
    provider.provider_driver === "openai"
  )!;
  const cells = buildRouteExposureRuntimeCells({
    baseline: providerBaseline,
    contract,
    logicalEntrypoints,
    inventories: [{
      provider_instance_name: "openai-test",
      provider_driver: "openai",
      provider_profile_id: "openai",
      models: [{
        exact_model: "gpt-image-2@openai-test",
        provider_model_id: "gpt-image-2",
        api_types: ["image.txt2img"],
        logical_mounts: [],
      }],
    }],
  });
  assert.equal(openai.provider_profile_id, "openai");
  assert.equal(cells.length, 1);
  assert.equal(cells[0].exposure.mode, "logical_routable");
  assert.equal(cells[0].exposure.logical_entrypoint, "image.txt2img");
});

test("exact_only exposure must be explicit, justified, and unmounted", async () => {
  const providerBaseline = structuredClone(await baseline());
  const raw = structuredClone(await loadRouteExposureContract());
  const logicalEntrypoints = await loadLogicalEntrypointBaseline();
  const openai = raw.profiles.find((provider) =>
    provider.provider_driver === "openai"
  )!;
  openai.overrides.push({
    model_pattern: "gpt-image-*",
    api_type: "image.txt2img",
    mode: "exact_only",
    reason: "Fixture verifies the exact-only exception contract.",
  });
  const contract = validateRouteExposureContract(raw);
  assert.doesNotThrow(() =>
    assertRouteExposureCompleteness(
      providerBaseline,
      contract,
      logicalEntrypoints,
    )
  );
  const [cell] = buildRouteExposureRuntimeCells({
    baseline: providerBaseline,
    contract,
    logicalEntrypoints,
    inventories: [{
      provider_instance_name: "openai-test",
      provider_driver: "openai",
      provider_profile_id: "openai",
      models: [{
        exact_model: "gpt-image-2@openai-test",
        provider_model_id: "gpt-image-2",
        api_types: ["image.txt2img"],
        logical_mounts: [],
      }],
    }],
  });
  const logicalDefinitions = [{
    path: "image.txt2img.openai",
    api_type: "image.txt2img",
  }];
  assert.doesNotThrow(() =>
    assertExactOnlyIsUnmounted(cell, logicalDefinitions)
  );
  cell.logical_mounts.push("image.txt2img.openai");
  assert.throws(
    () => assertExactOnlyIsUnmounted(cell, logicalDefinitions),
    /has logical mounts/,
  );
});

test("logical entrypoint baseline keeps API types independent from logical paths", async () => {
  const logicalEntrypoints = await loadLogicalEntrypointBaseline();
  assert.equal(logicalEntrypoints.api_type_defaults.llm, "llm.chat");
  assert.equal(
    logicalEntrypoints.api_type_defaults["agent.computer_use"],
    "agent_runtime.computer_use",
  );
  assert.equal(
    logicalEntrypoints.entrypoints.some((entrypoint) =>
      entrypoint.path === "llm"
    ),
    false,
  );

  const invalid = structuredClone(logicalEntrypoints);
  invalid.api_type_defaults.llm = "llm";
  assert.throws(
    () => validateLogicalEntrypointBaseline(invalid),
    /default logical entrypoint llm\/llm is not declared/,
  );
});

test("route exposure rejects undeclared bare LLM root", async () => {
  const providerBaseline = await baseline();
  const raw = structuredClone(await loadRouteExposureContract());
  const logicalEntrypoints = await loadLogicalEntrypointBaseline();
  const openai = raw.profiles.find((provider) =>
    provider.provider_driver === "openai"
  )!;
  const llmOverride = openai.overrides.find((override) =>
    override.model_pattern === "gpt-5.6*" && override.api_type === "llm"
  )!;
  llmOverride.logical_entrypoint = "llm";
  const contract = validateRouteExposureContract(raw);
  assert.throws(
    () =>
      assertRouteExposureCompleteness(
        providerBaseline,
        contract,
        logicalEntrypoints,
      ),
    /references undeclared logical entrypoint llm/,
  );
});

test("runtime logical definitions validate semantic API ownership", () => {
  const definitions = logicalDefinitionsFromModelsList({
    logical_definitions: [
      { path: "llm.chat", api_type: "llm" },
      { path: "agent_runtime.computer_use", api_type: "agent.computer_use" },
    ],
  });
  assert.doesNotThrow(() =>
    assertRuntimeLogicalEntrypoint(
      "agent_runtime.computer_use",
      "agent.computer_use",
      definitions,
    )
  );
  assert.throws(
    () =>
      assertRuntimeLogicalEntrypoint(
        "agent_runtime.computer_use",
        "llm",
        definitions,
      ),
    /declares agent\.computer_use, expected llm/,
  );
  assert.throws(
    () =>
      assertRuntimeLogicalEntrypoint(
        "agent.computer_use",
        "agent.computer_use",
        definitions,
      ),
    /is absent from models\.list/,
  );
});

test("exact_only mount checks use runtime node API type instead of path prefix", () => {
  const cell = {
    provider_driver: "openai",
    provider_profile_id: "openai",
    provider_instance: "openai-test",
    model_pattern: "computer-use-preview*",
    api_type: "agent.computer_use",
    exposure: { mode: "exact_only" as const, reason: "fixture" },
    exact_model: "computer-use-preview@openai-test",
    logical_mounts: ["agent_runtime.computer_use"],
  };
  assert.throws(
    () =>
      assertExactOnlyIsUnmounted(cell, [{
        path: "agent_runtime.computer_use",
        api_type: "agent.computer_use",
      }]),
    /has logical mounts: agent_runtime\.computer_use/,
  );
  assert.throws(
    () =>
      assertExactOnlyIsUnmounted(
        { ...cell, logical_mounts: ["agent_runtime.unknown"] },
        [],
      ),
    /mounts without an API-typed logical definition: agent_runtime\.unknown/,
  );
});

test("T1 report keeps route exposure matrix details separate from static manifest coverage", () => {
  const coverage = routeExposureCoverage([{
    run_id: "run",
    case_id: "t1.route.exposure.doubao.doubao-seedream-.image.txt2img",
    layer: "T1",
    status: "failed",
    provider_driver: "doubao",
    provider_profile_id: "doubao",
    provider_instance: "doubao-mock",
    model_rule: "doubao-seedream-*",
    exposure_mode: "logical_routable",
    api_type: "image.txt2img",
    method: "route.resolve",
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  }]);
  assert.equal(coverage.planned, 1);
  assert.equal(coverage.failed, 1);
  assert.deepEqual(coverage.cells[0], {
    case_id: "t1.route.exposure.doubao.doubao-seedream-.image.txt2img",
    provider_profile_id: "doubao",
    model_rule: "doubao-seedream-*",
    api_type: "image.txt2img",
    exposure_mode: "logical_routable",
    status: "failed",
  });
});

test("T1 Mock Provider uses a fixed versioned control contract", () => {
  assert.doesNotThrow(validateMockProviderContract);
  assert.deepEqual(MOCK_PROVIDER_MANAGEMENT_ROUTES.reset, {
    method: "POST",
    path: "/__mock/reset",
  });
  assert.ok(MOCK_PROVIDER_SCENARIOS.includes("stream_success"));
  assert.ok(MOCK_PROVIDER_SCENARIOS.includes("async_success"));
  assert.ok(MOCK_PROVIDER_SCENARIOS.includes("rate_limit"));
});

test("T1 Mock Provider covers the MiniMax image inventory and H3 video lifecycle", () => {
  assert.ok(minimaxDiscoveryModelIds().includes("image-01"));
  assert.ok(minimaxDiscoveryModelIds().includes("MiniMax-H3"));
  assert.deepEqual(
    minimaxVideoFixture("POST", "/v2/video_generation", "http://mock"),
    { task_id: "minimax-video-mock", base_resp: { status_code: 0 } },
  );
  const completed = minimaxVideoFixture(
    "GET",
    "/v2/query/video_generation/minimax-video-mock",
    "http://mock",
  ) as { task: { status: string; content: { url: string } } };
  assert.equal(completed.task.status, "succeeded");
  assert.equal(
    completed.task.content.url,
    "http://mock/__mock/fixtures/video.mp4",
  );
  assert.deepEqual(
    minimaxVideoFixture(
      "DELETE",
      "/v2/video_generation/minimax-video-mock",
      "http://mock",
    ),
    { status: "cancelled", base_resp: { status_code: 0 } },
  );
});

test("T3 manifest includes six inbound kinds and multi-attachment history", () => {
  const kinds = new Set([
    "message-text",
    ...Object.values(ASSET_LABEL).map((mime) =>
      mime === "application/zip" ? "archive" : mime.split("/")[0]
    ),
  ]);
  assert.deepEqual([...kinds].sort(), [
    "archive",
    "audio",
    "image",
    "message-text",
    "text",
    "video",
  ]);
  const multi = SCENARIOS.find((scenario) =>
    scenario.id === "multi_attachment_current_and_history"
  );
  assert.ok(multi);
  assert.ok(multi.steps.some((step) => (step.attachments?.length ?? 0) >= 3));
  assert.ok(multi.steps.some((step) => Boolean(step.replyToStep)));
  const videoPackage = SCENARIOS.find((scenario) =>
    scenario.id === "multi_output_video_subtitle_cover"
  );
  assert.deepEqual(videoPackage?.steps[0].expect.artifacts, [
    "video/",
    "text/",
    "image/",
  ]);
  assert.deepEqual(videoPackage?.steps[0].expect.attachmentCount, {
    min: 3,
    max: 3,
  });
  assert.equal(
    SCENARIOS.find((scenario) => scenario.id === "document_vector_retrieval")
      ?.coverage?.status,
    "not_applicable",
  );
  for (
    const id of [
      "archive_valid_shapes",
      "archive_empty_rejected",
      "archive_corrupt_rejected",
      "archive_encrypted_rejected",
      "archive_path_traversal_rejected",
      "archive_many_files_rejected",
      "archive_large_expansion_rejected",
      "archive_deep_nesting_rejected",
    ]
  ) {
    const scenario = SCENARIOS.find((item) => item.id === id);
    assert.ok(scenario, `missing T3 archive scenario ${id}`);
    assert.ok(
      scenario.requiredAssets.some((asset) => asset.startsWith("archive_")),
    );
  }
  assert.equal(
    SCENARIOS.find((scenario) =>
      scenario.id === "duplicate_inbound_idempotency"
    )
      ?.steps[0].duplicateInbound,
    true,
  );
  assert.equal(
    SCENARIOS.find((scenario) =>
      scenario.id === "outbound_delivery_idempotency"
    )
      ?.steps[0].assertUniqueOutbound,
    true,
  );
  assert.equal(
    SCENARIOS.find((scenario) => scenario.id === "group_message_semantics")
      ?.requiresGroup,
    true,
  );
  assert.equal(
    SCENARIOS.find((scenario) => scenario.id === "forwarded_message_source")
      ?.steps[0].sourceDid,
    "did:bns:aicc-forward-origin",
  );
  assert.ok(
    SCENARIOS.filter((scenario) => !scenario.coverage)
      .flatMap((scenario) => scenario.steps)
      .some((step) => step.review.length > 0),
    "T3 must retain semantic rubrics for the parameterized LLM Judge",
  );
});

test("T3 entry audit proves six message kinds and multi-attachment in both directions", () => {
  const coverage = buildEntryCoverage({
    transports: ["msg-center"],
    scenarios: SCENARIOS,
    results: SCENARIOS.flatMap((scenario) =>
      scenario.steps.map((step) => ({
        transport: "msg-center" as const,
        scenario_id: scenario.id,
        step_id: step.id,
        status: "passed" as const,
      }))
    ),
  });
  assert.equal(coverage.length, 14);
  assert.deepEqual([...new Set(coverage.map((item) => item.kind))].sort(), [
    "archive",
    "audio",
    "document",
    "image",
    "multi_attachment",
    "text",
    "video",
  ]);
  assert.ok(coverage.every((item) => item.status === "covered"));
});

test("T3 report records product assertions with expected, observed, and evidence", () => {
  const base: StepResult = {
    transport: "msg-center",
    scenario_id: "text-basic",
    step_id: "reply",
    status: "failed",
    started_at: "2026-08-27T00:00:00.000Z",
    elapsed_ms: 1,
    prompt: "hello",
    reply_texts: [],
    reply_refs: [],
    automatic_checks: ["Jarvis returns a non-empty reply"],
    review: [],
    failure_class: "assertion_failed",
    error: "reply was empty",
  };
  const defects = productDefects([
    base,
    {
      ...base,
      step_id: "transport",
      failure_class: "message_transport_failed",
    },
  ]);
  assert.equal(defects.length, 1);
  assert.equal(defects[0].component, "Jarvis");
  assert.equal(defects[0].expected, "Jarvis returns a non-empty reply");
  assert.equal(defects[0].observed, "reply was empty");
  assert.deepEqual(defects[0].evidence_paths, [
    "summary.json",
    "conversations/msg-center-text-basic.md",
  ]);
});

test("T1 mock settings append run-scoped instances without mutating backup", () => {
  const original = {
    providers: [{
      provider_instance_name: "production",
      provider_profile_id: "openai",
    }],
    routing: { provider_weights: { production: 1 } },
  };
  const serialized = JSON.stringify(original);
  const decoded = configValue({ value: serialized });
  const patched = buildMockSettings(decoded.parsed, {
    baseUrl: "http://127.0.0.1:4827/",
    runId: "run:one",
  });
  assert.equal(JSON.stringify(original), serialized);
  const providers = patched.providers as Array<Record<string, unknown>>;
  assert.equal(providers[0].provider_instance_name, "production");
  assert.deepEqual(
    providers.slice(1, 3).map((item) => item.provider_instance_name),
    [
      "dv-openai-a-run-one",
      "dv-openai-b-run-one",
    ],
  );
  assert.equal(providers.length, 13);
  assert.deepEqual(providers[1].credentials, {
    api_token: { inline_secret: "mock-a-run-one" },
  });
  assert.deepEqual(providers[5].instance_rules, {
    enabled_inventory_models: [
      "asr-1.0",
      "speech-2.8-hd",
      "speech-2.8-turbo",
      "image-01",
      "MiniMax-H3",
      "MiniMax-H3-Max",
    ],
  });
  assert.deepEqual(
    providers.slice(10).map((
      item,
    ) => [item.provider_profile_id, item.protocol_adapter_id]),
    [
      ["custom", "openai-responses"],
      ["custom", "claude-messages"],
      ["custom", "gemini-generate-content"],
    ],
  );
  const routing = patched.routing as {
    provider_weights: Record<string, number>;
    logical_tree: { llm: { children: { dv_acceptance: { children: Record<string, { policy?: { allowed_provider_instances?: { value: string[] } } }> } } } };
  };
  assert.deepEqual(routing.provider_weights, { production: 1 });
  assert.deepEqual(
    routing.logical_tree.llm.children.dv_acceptance.children.locked.policy?.allowed_provider_instances?.value,
    ["dv-openai-a-run-one"],
  );
  assert.equal(decoded.serialized, serialized);
});

test("models.list flat catalog is grouped into Provider inventories", () => {
  const inventories = inventoriesFromModelsList({
    generation: "g1",
    models: [
      {
        exact_model: "gpt-5.6@openai-main",
        provider_model_id: "gpt-5.6",
        provider_instance_name: "openai-main",
        provider_profile_id: "openai",
        inventory_revision: "r1",
        api_types: ["llm"],
        logical_mounts: ["llm.openai"],
      },
      {
        exact_model: "gemini-2.5-flash@gemini-main",
        provider_model_id: "gemini-2.5-flash",
        provider_instance_name: "gemini-main",
        provider_profile_id: "gemini",
        api_types: ["llm"],
        logical_mounts: ["llm.gemini"],
      },
    ],
  });
  assert.equal(inventories.length, 2);
  assert.equal(inventories[0].provider_driver, "openai");
  assert.equal(inventories[0].inventory_revision, "r1");
  assert.equal(inventories[1].provider_driver, "google-gemini");
});

test("T1 settings transaction restores exact backup after execution failure", async () => {
  const backup = JSON.stringify({ openai: { enabled: false } }, null, 2);
  const writes: string[] = [];
  let current = backup;
  let reloads = 0;
  const systemConfig = {
    call: async (method: string, params: Record<string, unknown>) => {
      if (method === "sys_config_get") return { value: current };
      assert.equal(method, "sys_config_set");
      current = String(params.value);
      writes.push(current);
      return {};
    },
  };
  const aicc = {
    call: async () => {
      reloads += 1;
      return {};
    },
  };
  await assert.rejects(
    withMockSettings({
      systemConfig,
      aicc,
      baseUrl: "http://127.0.0.1:4827",
      runId: "failure",
      execute: async () => {
        throw new Error("injected");
      },
    }),
    /injected/,
  );
  assert.equal(writes.length, 2);
  assert.equal(writes[1], backup);
  assert.equal(reloads, 2);
});

test("settings transaction reauthenticates when the original cleanup session expires", async () => {
  const backup = JSON.stringify({ original: true });
  let current = backup;
  let originalWrites = 0;
  let refreshedWrites = 0;
  const originalSystemConfig = {
    call: async (method: string, params: Record<string, unknown>) => {
      if (method === "sys_config_get") return { value: current };
      originalWrites += 1;
      if (originalWrites > 1) throw new Error("session expired");
      current = String(params.value);
      return {};
    },
  };
  const refreshedSystemConfig = {
    call: async (method: string, params: Record<string, unknown>) => {
      if (method === "sys_config_get") return { value: current };
      current = String(params.value);
      refreshedWrites += 1;
      return {};
    },
  };
  const result = await withAiccSettingsOverride({
    systemConfig: originalSystemConfig,
    aicc: { call: async () => ({}) },
    description: "reauth cleanup",
    patch: (settings) => ({ ...settings, temporary: true }),
    execute: async () => "completed",
    refreshClients: async () => ({
      systemConfig: refreshedSystemConfig,
      aicc: { call: async () => ({}) },
    }),
  });
  assert.equal(result.result, "completed");
  assert.equal(result.cleanup, "restored");
  assert.equal(refreshedWrites, 1);
});

test("refreshing RPC client retries expired sudo tokens once and shares concurrent login", async () => {
  let reconnects = 0;
  const initial: RpcClient = {
    call: async () => {
      throw new Error(
        "RPC call error: Invalid token: JWT decode error: ExpiredSignature",
      );
    },
  };
  const refreshed: RpcClient = {
    call: async (method, params) => ({ method, params }),
  };
  const client = reauthenticatingRpcClient(initial, async () => {
    reconnects += 1;
    await new Promise((resolve) => setTimeout(resolve, 5));
    return refreshed;
  });
  const [first, second] = await Promise.all([
    client.call("sys_config_get", { key: "one" }),
    client.call("sys_config_get", { key: "two" }),
  ]);
  assert.deepEqual(first, { method: "sys_config_get", params: { key: "one" } });
  assert.deepEqual(second, {
    method: "sys_config_get",
    params: { key: "two" },
  });
  assert.equal(reconnects, 1);

  let unexpectedReconnects = 0;
  const unrelated = reauthenticatingRpcClient({
    call: async () => {
      throw new Error("provider unavailable");
    },
  }, async () => {
    unexpectedReconnects += 1;
    return refreshed;
  });
  await assert.rejects(
    unrelated.call("sys_config_get", {}),
    /provider unavailable/,
  );
  assert.equal(unexpectedReconnects, 0);
});

test("quota transaction refreshes the short-lived sudo session before cleanup", async () => {
  let created = 0;
  let deleted = 0;
  let refreshed = 0;
  const result = await withMockQuotaTruth({
    systemConfig: {
      call: async (method: string) => {
        assert.equal(method, "sys_config_set");
        created += 1;
        return {};
      },
    },
    refreshSystemConfig: async () => {
      refreshed += 1;
      return {
        call: async (method: string) => {
          assert.equal(method, "sys_config_delete");
          deleted += 1;
          return {};
        },
      };
    },
    userId: "owner",
    appId: "system:control-panel",
    inventories: [{
      provider_driver: "openai",
      provider_instance_name: "openai-test",
      provider_profile_id: "openai",
      inventory_revision: "test",
      models: [],
    }],
    execute: async () => {
      assert.equal(deleted, 0);
      return "completed";
    },
  });
  assert.equal(result, "completed");
  assert.equal(refreshed, 1);
  assert.equal(deleted, created);
  assert.ok(created > 0);
});

test("Provider credentials patch only the selected runtime instance without mutating input", () => {
  const original = {
    providers: [
      {
        provider_instance_name: "openai-one",
        provider_profile_id: "openai",
        credentials: { api_token: { inline_secret: "old-one" } },
      },
      {
        provider_instance_name: "openai-two",
        provider_profile_id: "openai",
        credentials: { api_token: { inline_secret: "old-two" } },
      },
      {
        provider_instance_name: "router",
        provider_profile_id: "openrouter",
        credentials: { api_token: { inline_secret: "old-router" } },
      },
      {
        provider_instance_name: "gemini",
        provider_profile_id: "gemini",
        credentials: { api_token: { inline_secret: "old-gemini" } },
      },
    ],
  };
  const patched = applyProviderTokens(original, {
    openai: "new-openai",
    openrouter: "new-router",
    "google-gemini": "new-gemini",
  }, {
    openai: "openai-two",
    openrouter: "router",
    "google-gemini": "gemini",
  }) as typeof original;
  assert.equal(
    original.providers[1].credentials.api_token.inline_secret,
    "old-two",
  );
  assert.equal(
    patched.providers[0].credentials.api_token.inline_secret,
    "old-one",
  );
  assert.equal(
    patched.providers[1].credentials.api_token.inline_secret,
    "new-openai",
  );
  assert.equal(
    patched.providers[2].credentials.api_token.inline_secret,
    "new-router",
  );
  assert.equal(
    patched.providers[3].credentials.api_token.inline_secret,
    "new-gemini",
  );
  assert.throws(
    () => applyProviderTokens(original, { openai: "secret" }, {}),
    /multiple configured instances/,
  );
});

test("Provider credentials accept TOML values or provider-specific environment variables", () => {
  const tokens = configuredProviderTokens({
    "provider_credentials.openai.api_token": "toml-openai",
  }, (name) => {
    if (name === "AICC_CLAUDE_API_TOKEN") return "env-claude";
    if (name === "AICC_GLM_API_TOKEN") return "env-glm";
    if (name === "AICC_DEEPSEEK_API_TOKEN") return "env-deepseek";
    if (name === "AICC_QWEN_API_TOKEN") return "env-qwen";
    if (name === "AICC_KIMI_API_TOKEN") return "env-kimi";
    if (name === "AICC_DOUBAO_API_TOKEN") return "env-doubao";
    if (name === "AICC_DOUBAO_AGENT_PLAN_API_TOKEN") {
      return "env-doubao-agent-plan";
    }
    return undefined;
  });
  assert.deepEqual(tokens, {
    openai: "toml-openai",
    claude: "env-claude",
    glm: "env-glm",
    deepseek: "env-deepseek",
    qwen: "env-qwen",
    kimi: "env-kimi",
    doubao: "env-doubao",
    "doubao-agent-plan": "env-doubao-agent-plan",
  });
});

test("Provider credential overrides report the instance they resolved to", () => {
  // `[instances.<driver>].name` defaults to an empty string in the example config. The patch
  // still resolves a concrete instance, and the runner needs that name to refresh inventory.
  const original = {
    providers: [
      {
        provider_instance_name: "openai-single",
        provider_profile_id: "openai",
      },
    ],
  };
  const resolved: Record<string, string> = {};
  applyProviderTokens(original, { openai: "token", openrouter: "router" }, {}, {}, resolved);
  assert.deepEqual(resolved, {
    openai: "openai-single",
    openrouter: "openrouter-main",
  });

  const explicit: Record<string, string> = {};
  applyProviderTokens(
    original,
    { openrouter: "router" },
    { openrouter: "router-t2" },
    {},
    explicit,
  );
  assert.deepEqual(explicit, { openrouter: "router-t2" });
});

test("Provider credential overrides apply configured static inventory subsets", () => {
  const rules = configuredProviderInstanceOverrides({
    "provider_credentials.doubao-speech.enabled_inventory_models": [
      "doubao-seed-tts-2.0",
      "doubao-seed-asr-2.0-fast",
    ],
    "provider_credentials.doubao-speech.base_url":
      "https://openspeech.bytedance.com/api/v3",
    "provider_credentials.doubao-speech.operation_base_urls": [
      "tts.unidirectional=https://openspeech.bytedance.com/api/v3/tts",
      "asr.recognize.flash=https://openspeech.bytedance.com/api/v3/auc/bigmodel",
    ],
  });
  const patched = applyProviderTokens(
    {},
    { "doubao-speech": "speech-token" },
    { "doubao-speech": "doubao-speech-t2" },
    rules,
  ) as { providers: Array<Record<string, unknown>> };
  assert.deepEqual(patched.providers[0].instance_rules, {
    enabled_inventory_models: [
      "doubao-seed-asr-2.0-fast",
      "doubao-seed-tts-2.0",
    ],
  });
  assert.equal(
    patched.providers[0].base_url,
    "https://openspeech.bytedance.com/api/v3",
  );
  assert.deepEqual(patched.providers[0].operation_base_urls, {
    "tts.unidirectional": "https://openspeech.bytedance.com/api/v3/tts",
    "asr.recognize.flash":
      "https://openspeech.bytedance.com/api/v3/auc/bigmodel",
  });

  const qwenRules = configuredProviderInstanceOverrides({
    "provider_credentials.qwen.workspace": "qwen-workspace",
  });
  const qwenPatched = applyProviderTokens(
    {},
    { qwen: "qwen-token" },
    { qwen: "qwen-t2" },
    qwenRules,
  ) as { providers: Array<Record<string, unknown>> };
  assert.equal(qwenPatched.providers[0].workspace, "qwen-workspace");

  const scoped = scopeOfficialInventoriesToInstanceRules([{
    provider_driver: "doubao-speech",
    provider_instance_name: "doubao-speech-t2",
    models: [
      {
        provider_model_id: "doubao-seed-tts-2.0",
        exact_model: "tts",
        api_types: ["audio.tts"],
        logical_mounts: [],
      },
      {
        provider_model_id: "doubao-seed-icl-2.0",
        exact_model: "icl",
        api_types: ["audio.tts"],
        logical_mounts: [],
      },
      {
        provider_model_id: "doubao-seed-asr-2.0-fast",
        exact_model: "asr",
        api_types: ["audio.asr"],
        logical_mounts: [],
      },
    ],
  }], rules);
  assert.deepEqual(
    scoped[0].models.map((model) => model.provider_model_id),
    ["doubao-seed-tts-2.0", "doubao-seed-asr-2.0-fast"],
  );
});

test("Provider credentials create one current-schema instance when the section is absent", () => {
  const patched = applyProviderTokens({}, {
    openai: "openai-token",
    "google-gemini": "gemini-token",
    kimi: "kimi-token",
    openrouter: "router-token",
    glm: "glm-token",
    deepseek: "deepseek-token",
    qwen: "qwen-token",
    doubao: "doubao-token",
    "doubao-agent-plan": "doubao-agent-plan-token",
  }, {}) as { providers: Array<Record<string, unknown>> };
  assert.equal(patched.providers.length, 9);
  assert.deepEqual(
    patched.providers.map((instance) => instance.provider_profile_id),
    [
      "openai",
      "gemini",
      "kimi",
      "openrouter",
      "glm",
      "deepseek",
      "qwen",
      "doubao",
      "doubao-agent-plan",
    ],
  );
  assert.deepEqual(patched.providers[6], {
    provider_instance_name: "qwen-main",
    provider_type: "cloud_api",
    provider_profile_id: "qwen",
    protocol_adapter_id: "qwen-responses",
    base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    credentials: { api_token: { inline_secret: "qwen-token" } },
    provider_rules_id: "qwen",
    enabled: true,
    timeout_ms: 300_000,
  });
  assert.equal(
    patched.providers[1].provider_instance_name,
    "google-gemini-main",
  );
  assert.equal(
    patched.providers[1].base_url,
    "https://generativelanguage.googleapis.com/v1beta",
  );
  assert.equal(patched.providers[2].provider_instance_name, "kimi-main");
  assert.equal(patched.providers[2].base_url, "https://api.moonshot.cn/v1");
  assert.equal(patched.providers[2].protocol_adapter_id, "kimi-chat");
  assert.equal(patched.providers[4].provider_instance_name, "glm-main");
  assert.equal(patched.providers[4].base_url, "https://api.z.ai/api/paas/v4");
  assert.equal(patched.providers[5].provider_instance_name, "deepseek-main");
  assert.equal(patched.providers[5].base_url, "https://api.deepseek.com");
  assert.equal(patched.providers[5].protocol_adapter_id, "openai-responses");
  assert.equal(patched.providers[7].provider_instance_name, "doubao-main");
  assert.equal(
    patched.providers[7].base_url,
    "https://ark.cn-beijing.volces.com/api/v3",
  );
  assert.equal(patched.providers[7].protocol_adapter_id, "doubao-responses");
  assert.equal(
    patched.providers[8].provider_instance_name,
    "doubao-agent-plan-main",
  );
  assert.equal(
    patched.providers[8].base_url,
    "https://ark.cn-beijing.volces.com/api/plan/v3",
  );
  assert.equal(patched.providers[8].protocol_adapter_id, "doubao-responses");
});

test("Provider credentials create an explicitly named run-scoped instance without rewriting an existing account type", () => {
  const original = {
    providers: [{
      provider_instance_name: "doubao-main",
      provider_profile_id: "doubao",
      protocol_adapter_id: "doubao-responses",
      base_url: "https://ark.cn-beijing.volces.com/api/plan/v3",
      credentials: { api_token: { inline_secret: "agent-plan-token" } },
    }],
  };
  const patched = applyProviderTokens(original, { doubao: "standard-token" }, {
    doubao: "doubao-standard-t2",
  }) as { providers: Array<Record<string, unknown>> };
  assert.equal(original.providers.length, 1);
  assert.equal(patched.providers.length, 2);
  assert.equal(
    patched.providers[0].base_url,
    "https://ark.cn-beijing.volces.com/api/plan/v3",
  );
  assert.deepEqual(patched.providers[1], {
    provider_instance_name: "doubao-standard-t2",
    provider_type: "cloud_api",
    provider_profile_id: "doubao",
    protocol_adapter_id: "doubao-responses",
    base_url: "https://ark.cn-beijing.volces.com/api/v3",
    credentials: { api_token: { inline_secret: "standard-token" } },
    provider_rules_id: "doubao",
    enabled: true,
    timeout_ms: 300_000,
  });
});

test("provider scheduler runs sessions concurrently within global and provider limits", async () => {
  const scheduler = new ProviderScheduler(3, {
    maxConcurrency: 2,
    minIntervalMs: 0,
  });
  let globalActive = 0;
  let globalPeak = 0;
  const providerActive = new Map<string, number>();
  const providerPeaks = new Map<string, number>();
  const items = ["openai", "openai", "openai", "claude", "claude", "claude"]
    .map((provider_driver, id) => ({ provider_driver, id }));
  const started = Date.now();
  const results = await scheduler.run(items, async (item) => {
    globalActive += 1;
    globalPeak = Math.max(globalPeak, globalActive);
    const active = (providerActive.get(item.provider_driver) ?? 0) + 1;
    providerActive.set(item.provider_driver, active);
    providerPeaks.set(
      item.provider_driver,
      Math.max(providerPeaks.get(item.provider_driver) ?? 0, active),
    );
    await new Promise((resolve) => setTimeout(resolve, 40));
    providerActive.set(item.provider_driver, active - 1);
    globalActive -= 1;
    return item.id;
  });
  assert.deepEqual(results, [0, 1, 2, 3, 4, 5]);
  assert.equal(globalPeak, 3);
  assert.ok([...providerPeaks.values()].every((peak) => peak <= 2));
  assert.ok(
    Date.now() - started < 210,
    "execution unexpectedly became fully serial",
  );
});

test("provider scheduler enforces request start interval per provider", async () => {
  const scheduler = new ProviderScheduler(4, {
    maxConcurrency: 3,
    minIntervalMs: 30,
  });
  const starts: number[] = [];
  await scheduler.run(
    Array.from({ length: 4 }, () => ({ provider_driver: "openai" })),
    async () => {
      starts.push(Date.now());
    },
  );
  for (let index = 1; index < starts.length; index += 1) {
    assert.ok(
      starts[index] - starts[index - 1] >= 24,
      `start interval was ${starts[index] - starts[index - 1]}ms`,
    );
  }
});

test("finance extracts AICC usage and USD cost without treating missing cost as zero", () => {
  assert.deepEqual(
    extractFinance({
      result: {
        usage: { input_tokens: 10, output_tokens: 5, total_tokens: 15 },
        cost: { amount: 0.0012, currency: "USD" },
      },
    }),
    {
      usage: {
        input_tokens: 10,
        output_tokens: 5,
        total_tokens: 15,
        request_units: undefined,
      },
      actualCostUsd: 0.0012,
      rawCostUsd: undefined,
      creditAppliedUsd: undefined,
    },
  );
  assert.deepEqual(extractFinance({ result: { usage: { total_tokens: 2 } } }), {
    usage: {
      input_tokens: undefined,
      output_tokens: undefined,
      total_tokens: 2,
      request_units: undefined,
    },
    actualCostUsd: undefined,
    rawCostUsd: undefined,
    creditAppliedUsd: undefined,
  });
  assert.deepEqual(
    extractFinance({
      result: {
        cost: { amount: 0.02, currency: "USD" },
        extra: {
          billing: {
            raw_cost_usd: 0.05,
            sn_ai_provider_credit_applied_usd: 0.03,
          },
        },
      },
    }),
    {
      usage: undefined,
      actualCostUsd: 0.02,
      rawCostUsd: 0.05,
      creditAppliedUsd: 0.03,
    },
  );
});

test("finance budget reserves concurrent attempts and reports unknown exposure", () => {
  const budget = new CostBudget(0.03);
  const first = budget.reserve(0.01);
  const second = budget.reserve(0.01);
  assert.throws(() => budget.reserve(0.02), /budget exhausted/);
  budget.settle(first, 0.012);
  budget.settle(second);
  const report = buildFinancialReport({
    budgetUsd: 0.03,
    plannedMaxCalls: 2,
    plannedMaxCostUsd: 0.02,
    entries: [
      {
        case_id: "a",
        attempt: 1,
        provider_driver: "openai",
        provider_instance: "one",
        exact_model: "m@one",
        api_type: "llm",
        method: "chat.completions.create",
        started_at: "now",
        status: "passed",
        estimated_cost_usd: 0.01,
        actual_cost_usd: 0.012,
        cost_status: "actual",
      },
      {
        case_id: "b",
        attempt: 1,
        provider_driver: "openai",
        provider_instance: "one",
        exact_model: "m@one",
        api_type: "llm",
        method: "chat.completions.create",
        started_at: "now",
        status: "failed",
        estimated_cost_usd: 0.01,
        cost_status: "unknown",
      },
    ],
  });
  assert.equal(report.actual_cost_usd, 0.012);
  assert.equal(report.estimated_exposure_usd, 0.01);
  assert.equal(report.unknown_cost_calls, 1);
  assert.equal(report.by_provider[0].calls, 2);
});

test("financial budget comparison ignores multiplication roundoff only", () => {
  assert.equal(exceedsUsdBudget(0.01 * 76, 0.76), false);
  assert.equal(exceedsUsdBudget(0.760001, 0.76), true);
  const budget = new CostBudget(0.76);
  for (let index = 0; index < 76; index += 1) budget.reserve(0.01);
  assert.equal(budget.budgetExceeded(), false);
});

test("durable usage audit paginates and preserves finance snapshot", async () => {
  let page = 0;
  const events = await queryUsageEvents({
    aicc: {
      call: async (_method, params) => {
        page += 1;
        assert.equal((params.time_range as { kind: string }).kind, "explicit");
        return page === 1
          ? {
            events: [{
              event_id: "e1",
              task_id: "t1",
              capability: "llm",
              request_model: "m",
              provider_model: "m@p",
              input_tokens: 3,
              output_tokens: 2,
              total_tokens: 5,
              usage_json: {},
              finance_snapshot_json: {
                amount: 0.02,
                currency: "USD",
                billing: {
                  raw_cost_usd: 0.05,
                  sn_ai_provider_credit_applied_usd: 0.03,
                },
              },
              created_at_ms: 1,
            }],
            next_cursor: "next",
          }
          : {
            events: [{
              event_id: "e2",
              task_id: "t2",
              capability: "image",
              request_model: "i",
              provider_model: "i@p",
              request_units: 1,
              usage_json: {},
              created_at_ms: 2,
            }],
          };
      },
    },
    startTimeMs: 0,
    endTimeMs: 3,
    taskIds: ["t1", "t2"],
  });
  assert.equal(events.length, 2);
  assert.equal(indexUsageByTask(events).get("t1")?.length, 1);
  assert.deepEqual(usageEventFinance(events[0]), {
    usage: {
      input_tokens: 3,
      output_tokens: 2,
      total_tokens: 5,
      request_units: undefined,
    },
    actualCostUsd: 0.02,
    rawCostUsd: 0.05,
    creditAppliedUsd: 0.03,
  });
});

test("T3 provider audit derives driver coverage from exact models and runtime inventory", () => {
  const coverage = providerCoverage({
    exactModels: [
      "vendor@model@openai-main",
      "claude-4@claude-main",
      "malformed",
    ],
    inventories: [
      { provider_instance_name: "openai-main", provider_driver: "openai" },
      { provider_instance_name: "claude-main", provider_driver: "claude" },
    ],
    expectedDrivers: ["openai", "claude", "fal"],
  });
  assert.deepEqual(coverage.observedInstances, ["claude-main", "openai-main"]);
  assert.deepEqual(coverage.observedDrivers, ["claude", "openai"]);
  assert.deepEqual(coverage.missingExpectedDrivers, ["fal"]);
});

test("T1 manifest coverage does not count declared but unexecuted cases", () => {
  const coverage = manifestCoverage([{
    run_id: "run",
    case_id: "t1.route.exact_model_hits_instance",
    layer: "T1",
    status: "passed",
    api_type: "llm",
    method: "chat.completions.create",
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  }]);
  assert.equal(coverage.executed, 1);
  assert.equal(coverage.passed, 1);
  assert.ok(coverage.total > coverage.executed);
  assert.ok(
    coverage.unexecuted_case_ids.includes(
      "t1.route.logical_model_selects_candidate",
    ),
  );
});

test("T1 report separates requirement branches from combination cells", () => {
  const manifest = buildStaticManifest();
  const selected = manifest.find((item) =>
    item.case_id === "t1.task.concurrent_idempotency"
  );
  assert.ok(selected);
  const coverage = buildT1Coverage(manifest, [{
    run_id: "run",
    case_id: selected.case_id,
    layer: "T1",
    status: "failed",
    method: selected.method,
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  }]);
  const branch = coverage.branches.find((item) =>
    item.branch_id === "task.concurrent_idempotency"
  );
  assert.equal(branch?.status, "failed");
  assert.ok(coverage.total_branches > 50);
  assert.equal(
    coverage.combination_groups.find((item) =>
      item.group_id === "cross_cutting"
    )?.executed_cells,
    1,
  );
  assert.equal(
    coverage.combination_groups.find((item) =>
      item.group_id === "canonical_api_routes"
    )?.executed_cells,
    0,
  );
});

test("T1 requirement coverage keeps optional credential skips distinct from failures", () => {
  const manifest = buildStaticManifest();
  const selected = manifest.find((item) =>
    item.case_id === "t1.security.cross_tenant"
  );
  assert.ok(selected);
  const coverage = buildT1Coverage(manifest, [{
    run_id: "run",
    case_id: selected.case_id,
    layer: "T1",
    status: "skipped",
    method: selected.method,
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  }]);
  assert.equal(
    coverage.branches.find((item) => item.branch_id === "security.cross_tenant")
      ?.status,
    "skipped",
  );
  assert.equal(coverage.skipped_branches, 1);
  assert.equal(coverage.failed_branches, 0);
});

test("manifest rejects duplicate case ids", () => {
  const manifest = buildStaticManifest();
  assert.throws(
    () => validateCaseManifest([manifest[0], manifest[0]]),
    /duplicate case_id/,
  );
});

test("manifest rejects an illegal method and api_type association", () => {
  const testCase = structuredClone(
    buildStaticManifest().find((item) => item.api_type === "image.txt2img")!,
  );
  testCase.method = "image.txt2img";
  assert.throws(
    () => validateCaseManifest([testCase]),
    /method is not valid for api_type/,
  );
});

test("provider baseline requires profile, adapter, and model driver identities", async () => {
  const valid = await baseline();
  const invalid = structuredClone(valid) as unknown as Record<string, unknown>;
  const providers = invalid.providers as Array<Record<string, unknown>>;
  delete providers[0].provider_profile_id;
  assert.throws(() => validateProviderBaseline(invalid), /provider_profile_id/);
});

test("T2 provider matrix has one minimal cell per physical model and API type", async () => {
  const cells = buildProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: "fal-test-a",
      provider_driver: "fal",
      models: [{
        exact_model: "fal-ai/esrgan@fal-test-a",
        provider_model_id: "fal-ai/esrgan",
        api_types: ["image.upscale"],
        logical_mounts: ["image.upscale"],
      }],
    }]),
  });
  assert.equal(cells.length, 1);
  assert.equal(cells[0].exact_model, "fal-ai/esrgan@fal-test-a");
  assert.equal(cells[0].method, "image.upscale");
  assert.equal(cells[0].resource_representation, "url");
  assert.equal(cells[0].variant, undefined);
});

test("Doubao standard ASR T2 uses the official URL-only input form", async () => {
  const cells = buildProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: "doubao-speech-t2",
      provider_driver: "doubao-speech",
      models: [{
        exact_model: "doubao-seed-asr-2.0@doubao-speech-t2",
        provider_model_id: "doubao-seed-asr-2.0",
        api_types: ["audio.asr"],
        logical_mounts: [],
      }],
    }]),
  });
  assert.equal(cells.length, 1);
  assert.equal(cells[0].resource_representation, "url");
});

test("T2 selects one configured instance per provider and rejects ambiguity", () => {
  const inventories = ["one", "two"].map((name) => ({
    provider_instance_name: name,
    provider_driver: "openai",
    models: [],
  }));
  assert.throws(() =>
    selectSingleProviderInstances({
      inventories,
      drivers: ["openai"],
      configured: {},
    }), /multiple instances/);
  assert.deepEqual(
    selectSingleProviderInstances({
      inventories,
      drivers: ["openai"],
      configured: { openai: "two" },
    }).map((item) => item.provider_instance_name),
    ["two"],
  );
});

test("T2 embedding assertion verifies usage, cost, space, count, and finite dimensions", () => {
  const cell = {
    case_id: "embedding",
    provider_driver: "openai",
    provider_instance: "one",
    exact_model: "embed@one",
    provider_model_id: "embed",
    api_type: "embedding.text",
    method: "embedding.text",
    baseline_status: "active" as const,
    input_kinds: ["text"],
    output_kinds: ["embedding"],
    source_urls: [],
  };
  assert.doesNotThrow(() =>
    assertResponseShape(cell, {
      task_id: "task",
      status: "succeeded",
      result: {
        message: { role: "assistant", content: [] },
        usage: { input_tokens: 2 },
        cost: { amount: 0.001, currency: "USD" },
        extra: {
          embedding: {
            embedding_space_id: "openai:embed:2",
            data: [
              { index: 0, embedding: [0.1, 0.2] },
              { index: 1, embedding: [0.3, 0.4] },
            ],
          },
        },
      },
    })
  );
  assert.throws(() =>
    assertResponseShape(cell, {
      task_id: "task",
      status: "succeeded",
      result: {
        message: { role: "assistant", content: [] },
        usage: { input_tokens: 2 },
        cost: { amount: 0.001, currency: "USD" },
        extra: {
          embedding: {
            embedding_space_id: "space",
            data: [{ embedding: [0.1, Number.NaN] }],
          },
        },
      },
    }), /item count|finite vector/);
});

test("generated-artifact continuation selects a complete ResourceRef, never manifest metadata", () => {
  assert.deepEqual(firstReusableResource([{obj_id:"cyfile:metadata",mime:"image/png"},
    {kind:"named_object",obj_id:"cyfile:resource",_content_type:"image"}]),{kind:"named_object",obj_id:"cyfile:resource"});
  assert.throws(()=>firstReusableResource([{obj_id:"cyfile:metadata"}]),/ResourceRef/);
  assert.throws(()=>firstReusableResource([{kind:"base64",data_base64:"aW1hZ2U="}]),/ResourceRef/);
  const source = {kind:"named_object",obj_id:"cyfile:generated-video"};
  assert.deepEqual(firstReusableArtifact({input:{video:{kind:"base64",mime:"video/mp4",data_base64:"aW5wdXQ="}},
    result:{output:{video:source}}}),source);
  for (const apiType of ["video.edit", "video.extend", "video.upscale"]) {
    assert.deepEqual(buildT15TypedParams(apiType, "model@provider", "run", "immediate", apiType,
      {sourceResource:source}).video, source);
  }
});

test("resume completion lookup is owner-scoped and rejects ambiguous task keys", async () => {
  const lookup=async(tasks:Array<{task_id:string}>,outcome="Succeeded")=>await hasCompletedInference({userId:"owner",idempotencyKey:"run:case",
    taskManager:{call:async(method,params)=>{
      if(method==="list_tasks"){
        assert.equal(params.creator_user_id,"owner");assert.equal(params.idempotency_key,"run:case");return {tasks};
      }
      assert.equal(params.task_id,"t1");return {phase:"Terminal",outcome};
    }}});
  assert.equal(await lookup([{task_id:"t1"}]),true);
  assert.equal(await lookup([{task_id:"t1"}],"Failed"),false);
  assert.equal(await lookup([]),false);
  await assert.rejects(()=>lookup([{task_id:"t1"},{task_id:"t2"}]),/multiple tasks/);
});

test("T2 resume retains the original audit window and rejects paths", () => {
  assert.equal(resumedRunStartedAt("aicc-2026-10-19T09-42-55-268Z-f490ac88"),"2026-10-19T09:42:55.268Z");
  assert.throws(()=>resumedRunStartedAt("../../aicc-run"),/invalid resume/);
});

test("T2 typed image results are independent of optional provider message content", () => {
  const cell = {
    case_id:"image",provider_driver:"sn-ai-provider",provider_instance:"one",
    exact_model:"image@one",provider_model_id:"image",api_type:"image.txt2img",
    method:"images.generate",baseline_status:"active" as const,input_kinds:["text"],
    output_kinds:["image"],source_urls:[],
  };
  const response = {task_id:"task",status:"succeeded",usage:{input_tokens:2},
    images:[{kind:"named_object",obj_id:"cyfile:test"}],
    message:{role:"assistant",content:[{type:"text",text:""}]}};
  assert.doesNotThrow(() => assertResponseShape(cell,response));
  assert.throws(() => assertResponseShape(cell,{...response,images:[]}),/artifact output/);
  assert.throws(() => assertResponseShape(cell,{...response,images:[{kind:"named_object"}]}),/addressable/);
});

test("T2 successful protocol response cannot omit durable accounting fields", () => {
  const cell = {
    case_id: "llm",
    provider_driver: "openai",
    provider_instance: "one",
    exact_model: "gpt@one",
    provider_model_id: "gpt",
    api_type: "llm",
    method: "chat.completions.create",
    baseline_status: "active" as const,
    input_kinds: ["text"],
    output_kinds: ["text"],
    source_urls: [],
  };
  assert.throws(() =>
    assertResponseShape(cell, {
      task_id: "task",
      status: "succeeded",
      result: {
        message: { role: "assistant", content: [{ type: "text", text: "ok" }] },
      },
    }), /usage/);
});

test("T2 LLM output variants build and assert JSON schema and tool-call contracts", () => {
  const base = {
    case_id: "llm",
    provider_driver: "openai",
    provider_instance: "one",
    exact_model: "gpt@one",
    provider_model_id: "gpt",
    api_type: "llm",
    method: "chat.completions.create",
    baseline_status: "active" as const,
    input_kinds: ["text"],
    source_urls: [],
  };
  const jsonCell = { ...base, output_kinds: ["json"] };
  const jsonRequest = buildExactRequest({
    cell: jsonCell,
    runId: "run",
    fixtures: {},
  });
  assert.deepEqual(jsonRequest.requirements, {
    must_features: ["json_output"],
    resp_format: "json",
  });
  assert.doesNotThrow(() =>
    assertResponseShape(jsonCell, {
      task_id: "task",
      status: "succeeded",
      result: {
        message: {
          role: "assistant",
          content: [{ type: "text", text: '{"marker":"BUCKYOS-AICC-4827"}' }],
        },
        usage: {},
        cost: {},
      },
    })
  );
  const toolCell = { ...base, output_kinds: ["tool_call"] };
  const toolRequest = buildExactRequest({
    cell: toolCell,
    runId: "run",
    fixtures: {},
  });
  assert.equal(
    ((((toolRequest.payload as Record<string, unknown>).input_json as Record<
      string,
      unknown
    >)
      .tool_specs) as unknown[]).length,
    1,
  );
  assert.doesNotThrow(() =>
    assertResponseShape(toolCell, {
      task_id: "task",
      status: "succeeded",
      result: {
        message: {
          role: "assistant",
          content: [{
            type: "tool_use",
            call_id: "call-1",
            name: "echo_marker",
            args: { marker: "BUCKYOS-AICC-4827" },
          }],
        },
        usage: {},
        cost: {},
      },
    })
  );
});

test("T2 plain-text LLM marker assertion tolerates typographic separator spacing", () => {
  const cell = {
    case_id: "llm",
    provider_driver: "doubao",
    provider_instance: "doubao-standard-t2",
    exact_model: "doubao-seed-character-251128@doubao-standard-t2",
    provider_model_id: "doubao-seed-character-251128",
    api_type: "llm",
    method: "responses.create",
    baseline_status: "active" as const,
    input_kinds: ["text"],
    output_kinds: ["text"],
    source_urls: [],
  };
  const response = (text: string) => ({
    task_id: "task",
    status: "succeeded",
    result: {
      message: { role: "assistant", content: [{ type: "text", text }] },
      usage: {},
      cost: {},
    },
  });
  assert.doesNotThrow(() =>
    assertResponseShape(cell, response("BUCKYOS - AICC - 4827"))
  );
  assert.throws(
    () => assertResponseShape(cell, response("BUCKYOS AICC 4827")),
    /omitted the requested acceptance marker/,
  );
});

test("typed inference adapter removes the legacy request envelope", async () => {
  const calls: Array<{ method: string; params: Record<string, unknown> }> = [];
  const client: RpcClient = {
    call: (method, params) => {
      calls.push({ method, params });
      return Promise.resolve({ task_id: "task", status: "running" });
    },
  };
  const request = {
    model: { alias: "gpt@test" },
    payload: {
      input_json: {
        messages: [{
          role: "user",
          content: [{ type: "text", text: "hello" }],
        }],
      },
      resources: [{
        kind: "url",
        url: "https://example.invalid/image.png",
        mime_hint: "image/png",
      }],
      options: {},
    },
    idempotency_key: "idem",
  };

  await callInference(client, "chat.completions.create", request);
  await callInference(client, "images.generate", {
    ...request,
    payload: { input_json: { prompt: "a fox" }, resources: [], options: {} },
  });

  assert.equal(calls[0].method, "chat.completions.create");
  assert.equal(calls[0].params.exact_model, "gpt@test");
  assert.equal("model" in calls[0].params, false);
  assert.equal("payload" in calls[0].params, false);
  assert.equal(
    (calls[0].params.messages as Array<{ content: unknown[] }>)[0].content
      .length,
    2,
  );
  assert.equal(calls[1].method, "images.generate");
  assert.equal(calls[1].params.prompt, "a fox");
  assert.equal("payload" in calls[1].params, false);
});

test("T2 artifact downloads go through the authenticated AICC endpoint", async (context) => {
  const requests: Array<{
    method?: string;
    url?: string;
    authorization?: string;
    body: unknown;
  }> = [];
  const server = createServer(async (request, response) => {
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(Buffer.from(chunk));
    requests.push({
      method: request.method,
      url: request.url,
      authorization: request.headers.authorization,
      body: JSON.parse(Buffer.concat(chunks).toString("utf8")),
    });
    response.writeHead(200, {
      "content-type": "video/mp4",
      "content-length": "12",
    });
    response.end(
      Buffer.from([0, 0, 0, 12, 0x66, 0x74, 0x79, 0x70, 0, 0, 0, 0]),
    );
  });
  await new Promise<void>((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() =>
    new Promise<void>((resolvePromise, reject) =>
      server.close((error) => error ? reject(error) : resolvePromise())
    )
  );
  const address = server.address();
  assert.ok(address && typeof address === "object");

  const response = await openAiccArtifact({
    gatewayUrl: `http://127.0.0.1:${address.port}/`,
    sessionToken: "test-session-token",
    url: "https://provider.example/artifacts/video.mp4",
    artifactId: "provider-artifact-1",
  });

  assert.equal(response.status, 200);
  assert.equal((await response.arrayBuffer()).byteLength, 12);
  assert.deepEqual(requests, [{
    method: "POST",
    url: "/kapi/aicc/artifact/open",
    authorization: "Bearer test-session-token",
    body: {
      url: "https://provider.example/artifacts/video.mp4",
      artifact_id: "provider-artifact-1",
    },
  }]);
});

test("Gateway session renews all service clients and download credentials together", async () => {
  const token = (exp: number) => `header.${Buffer.from(JSON.stringify({ exp })).toString("base64url")}.signature`;
  const expiredToken = token(Math.floor(Date.now() / 1000) - 1);
  const freshToken = token(Math.floor(Date.now() / 1000) + 900);
  const calls: string[] = [];
  const initialClient: RpcClient = { call: async () => { throw new Error("expired client must not be used"); } };
  const initial: GatewaySession = { sessionToken: expiredToken, userId: "owner", aicc: initialClient, taskManager: initialClient, systemConfig: initialClient };
  let logins = 0;
  const session = refreshingGatewaySession(initial, async () => {
    logins += 1;
    await new Promise((resolve) => setTimeout(resolve, 5));
    const client: RpcClient = { call: async (method) => { calls.push(method); return method; } };
    return { sessionToken: freshToken, userId: "owner", aicc: client, taskManager: client, systemConfig: client };
  });
  assert.deepEqual(await Promise.all([
    session.aicc.call("models.list", {}), session.taskManager.call("get_task", {}), session.systemConfig.call("sys_config_get", {}),
  ]), ["models.list", "get_task", "sys_config_get"]);
  await session.ensureAuthenticated?.();
  assert.equal(logins, 1);
  assert.equal(session.sessionToken, freshToken);
  assert.equal(calls.length, 3);
});

test("T2 computer use grounds its click in a matching screenshot and viewport", () => {
  const cell = {
    case_id: "computer", provider_driver: "sn-ai-provider", provider_instance: "sn-test",
    exact_model: "gpt-6-sol@sn-test", provider_model_id: "gpt-6-sol", api_type: "agent.computer_use",
    method: "agent.computer_use", baseline_status: "active" as const,
    input_kinds: ["text", "image"], output_kinds: ["computer_action"], source_urls: [],
  };
  const request = buildExactRequest({ cell, runId: "computer-test", fixtures: {} });
  const input = (request.payload as { input_json: Record<string, unknown> }).input_json;
  const environment = input.environment as { viewport: { width: number; height: number }; screenshot: { data_base64: string } };
  const screenshot = Buffer.from(environment.screenshot.data_base64, "base64");
  assert.equal(screenshot.readUInt32BE(16), environment.viewport.width);
  assert.equal(screenshot.readUInt32BE(20), environment.viewport.height);
  assert.deepEqual(environment.viewport, { width: 1280, height: 720 });
  assert.match(String(input.task), /click.*blue rectangular button/);
  const response = (type: string, x: number, y: number) => ({
    task_id: "computer-task", status: "succeeded", usage: {}, cost: {},
    actions: [{ type, x, y }], requires_next_observation: true,
  });
  assert.doesNotThrow(() => assertResponseShape(cell, response("left_click", 610, 350)));
  assert.throws(() => assertResponseShape(cell, response("left_click", 100, 100)), /inside the screenshot button/);
  assert.throws(() => assertResponseShape(cell, response("right_click", 640, 360)), /inside the screenshot button/);
});

test("Gateway session retries only expired authentication and preserves request identity", async () => {
  let logins = 0;
  const params = { idempotency_key: "same-call" };
  const initialClient: RpcClient = { call: async () => { throw new Error("Invalid token: ExpiredSignature"); } };
  const session = refreshingGatewaySession({ sessionToken: "opaque", userId: "owner", aicc: initialClient, taskManager: initialClient, systemConfig: initialClient }, async () => {
    logins += 1;
    const client: RpcClient = { call: async (method, request) => {
      assert.equal(request, params);
      if (method === "model-failure") throw new Error("Provider returned HTTP 500");
      return "ok";
    } };
    return { sessionToken: "renewed", userId: "owner", aicc: client, taskManager: client, systemConfig: client };
  });
  assert.equal(await session.aicc.call("inference", params), "ok");
  await assert.rejects(session.aicc.call("model-failure", params), /Provider returned HTTP 500/);
  assert.equal(logins, 1);
});

test("T2 request defaults are driven by the capability baseline cell", () => {
  const request = buildExactRequest({
    cell: {
      case_id: "minimax-video",
      provider_driver: "minimax",
      provider_instance: "minimax-main",
      exact_model: "MiniMax-H3-Max@minimax-main",
      provider_model_id: "MiniMax-H3-Max",
      api_type: "video.generate",
      method: "video.generate",
      baseline_status: "active",
      input_kinds: ["text"],
      output_kinds: ["video"],
      request_defaults: { output: { duration_seconds: 5, size: { short_edge: 768 } } },
      source_urls: [],
    },
    runId: "run",
    fixtures: {},
  });
  assert.deepEqual(
    ((request.payload as { input_json: Record<string, unknown> }).input_json).output,
    { duration_seconds: 5, size: { short_edge: 768 } },
  );
});

test("T2 generated media requests use minimum-cost output settings", async () => {
  const request = (
    apiType: string,
    requestDefaults?: Record<string, unknown>,
  ) =>
    buildExactRequest({
      cell: {
        case_id: apiType,
        provider_driver: "test",
        provider_instance: "test-main",
        exact_model: "model@test-main",
        provider_model_id: "model",
        api_type: apiType,
        method: apiType === "image.txt2img" ? "images.generate" : apiType,
        baseline_status: "active",
        input_kinds: ["text"],
        output_kinds: [apiType.split(".")[0]],
        request_defaults: requestDefaults,
        source_urls: [],
      },
      runId: "run",
      fixtures: {},
    }).payload as { input_json: Record<string, unknown> };

  assert.deepEqual(request("image.txt2img", {
    size: "1024x1024",
    quality: "low",
  }).input_json, {
    prompt: "A blue square containing 4827",
    n: 1,
    size: "1024x1024",
    quality: "low",
  });
  assert.deepEqual(request("video.generate", {
    output: { size: { short_edge: 480 }, audio: "none" },
  }).input_json, {
    prompt: "A paper plane moving across a desk",
    output: { size: { short_edge: 480 }, audio: "none" },
  });
  assert.deepEqual(request("audio.music").input_json, {
    prompt:
      "A four-second calm ambient instrumental test tone, very slow and quiet, with no vocals, no speech, no samples, no percussion, and no dance beat",
    duration_seconds: 4,
    instrumental: true,
  });

  const providerBaseline = await baseline();
  const defaults = (provider: string, pattern: string, apiType: string) =>
    providerBaseline.providers.find((item) => item.provider_driver === provider)
      ?.rules
      .find((rule) => rule.model_pattern === pattern)?.request_defaults
      ?.[apiType];
  assert.deepEqual(defaults("openai", "gpt-image-*", "image.txt2img"), {
    n: 1,
    size: "1024x1024",
    quality: "low",
  });
  const snVideoDefaults = defaults("sn-ai-provider", "wan-3.0", "video.generate");
  assert.deepEqual(snVideoDefaults, {
    output: { duration_seconds: 2, size: { width: 854, height: 480 } },
  });
  const snVideoInput = request("video.generate", snVideoDefaults).input_json;
  assert.deepEqual(snVideoInput.output, snVideoDefaults?.output);
  for (const field of ["duration_seconds", "resolution", "aspect_ratio"]) {
    assert.equal(field in snVideoInput, false);
  }
  assert.deepEqual(defaults("google-gemini", "gemini-omni-*", "video.generate"), {
    output: { duration_seconds: 4, size: { short_edge: 720 } },
  });
  assert.deepEqual(defaults("minimax", "MiniMax-H3", "video.generate"), {
    output: { duration_seconds: 4, size: { short_edge: 768 } },
  });
  assert.deepEqual(defaults("minimax", "MiniMax-H3-Max", "video.generate"), {
    output: { duration_seconds: 5, size: { short_edge: 768 } },
  });
  assert.deepEqual(defaults("doubao", "doubao-seedance-2-0-260128", "video.generate"), {
    output: { duration_seconds: 4, size: { short_edge: 480 }, audio: "none" },
  });
});

test("T2 multimodal embedding request honors the selected input combination", () => {
  const request = buildExactRequest({
    cell: {
      case_id: "embedding-text-only",
      provider_driver: "doubao-agent-plan",
      provider_instance: "doubao-agent-plan-main",
      exact_model: "doubao-embedding-vision@doubao-agent-plan-main",
      provider_model_id: "doubao-embedding-vision",
      api_type: "embedding.multimodal",
      method: "embedding.multimodal",
      baseline_status: "active",
      input_kinds: ["text"],
      output_kinds: ["embedding"],
      source_urls: [],
    },
    runId: "run",
    fixtures: {
      image: { kind: "base64", mime: "image/png", data_base64: "aW1hZ2U=" },
    },
  });
  assert.deepEqual(
    (request.payload as { resources: unknown[] }).resources,
    [],
  );
});

test("active official model families are not excluded by lifecycle filters", async () => {
  const providerBaseline = await baseline();
  const rules = (driver: string) =>
    providerBaseline.providers
      .find((provider) => provider.provider_driver === driver)
      ?.coverage_rules ?? [];
  assert.equal(
    rules("openai").some((rule) => rule.model_pattern === "gpt-5.5*"),
    false,
  );
  assert.equal(
    rules("claude").some((rule) => rule.model_pattern === "claude-opus-4-*"),
    false,
  );
  assert.equal(
    rules("google-gemini").some((rule) =>
      ["gemini-2.5-*", "gemini-3.1-*", "gemini-3.5-*", "gemini-3.6-*"].includes(
        rule.model_pattern,
      )
    ),
    false,
  );
  for (const driver of ["google-gemini", "fal"]) {
    assert.equal(
      providerBaseline.providers.find((provider) =>
        provider.provider_driver === driver
      )
        ?.rules.some((rule) =>
          rule.model_pattern === "*" && rule.status === "removed"
        ),
      false,
    );
  }
});

test("T2 video extension requests the protocol-fixed seven second duration", () => {
  const request = buildExactRequest({
    cell: {
      case_id: "video-extend",
      provider_driver: "google-gemini",
      provider_instance: "gemini-main",
      exact_model: "gemini-omni-1.1-flash@gemini-main",
      provider_model_id: "gemini-omni-1.1-flash",
      api_type: "video.extend",
      method: "video.extend",
      baseline_status: "active",
      input_kinds: ["video"],
      output_kinds: ["video"],
      source_urls: [],
      resource_representation: "base64",
    },
    runId: "run",
    fixtures: {
      video: { kind: "base64", mime: "video/mp4", data_base64: "AA==" },
    },
  });
  assert.equal(
    ((request.payload as Record<string, unknown>).input_json as Record<
      string,
      unknown
    >).duration_seconds,
    7,
  );
});

test("provider matrix fails on AICC capability over-advertising", async () => {
  const providerBaseline = await baseline();
  assert.throws(() =>
    buildProviderMatrix({
      baseline: providerBaseline,
      ...matrixInputs([{
        provider_instance_name: "openai-test-a",
        provider_driver: "openai",
        models: [{
          exact_model: "gpt-5.6-sol@openai-test-a",
          provider_model_id: "gpt-5.6-sol",
          api_types: ["llm", "rerank", "vision.ocr", "vision.caption"],
          logical_mounts: ["llm.openai.gpt-5.6-sol"],
        }],
      }]),
    }), /official_not_supported_but_aicc_advertised/);
});

test("provider matrix exposes baseline mismatches for reporting", async () => {
  const result = analyzeProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: "openai-test-a",
      provider_driver: "openai",
      models: [{
        exact_model: "gpt-5.6-sol@openai-test-a",
        provider_model_id: "gpt-5.6-sol",
        api_types: ["llm", "rerank", "vision.ocr", "vision.caption"],
        logical_mounts: [],
      }],
    }]),
  });
  assert.ok(result.mismatches.some((item) => item.includes("aicc_advertised")));
});

test("provider matrix derives capabilities from the official catalog, not a catch-all rule", async () => {
  const result = analyzeProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: "openrouter-default",
      provider_driver: "openrouter",
      models: [
        {
          exact_model: "openai/gpt-5.4@openrouter-default",
          provider_model_id: "openai/gpt-5.4",
          api_types: ["llm", "vision.ocr", "vision.caption"],
          official_task_types: ["llm", "vision.ocr", "vision.caption"],
          logical_mounts: [],
        },
        {
          exact_model: "openai/gpt-4o-mini-tts@openrouter-default",
          provider_model_id: "openai/gpt-4o-mini-tts",
          api_types: ["audio.tts"],
          official_task_types: ["audio.tts"],
          logical_mounts: [],
        },
        {
          exact_model: "google/lyria-3@openrouter-default",
          provider_model_id: "google/lyria-3",
          api_types: ["audio.music"],
          official_task_types: ["audio.music"],
          logical_mounts: [],
        },
        {
          exact_model: "bytedance/seedance-2.0@openrouter-default",
          provider_model_id: "bytedance/seedance-2.0",
          api_types: ["video.generate"],
          official_task_types: ["video.generate"],
          logical_mounts: [],
        },
      ],
    }]),
  });
  const apiTypes = (providerModelId: string) =>
    result.cells
      .filter((cell) => cell.provider_model_id === providerModelId)
      .map((cell) => cell.api_type);
  // Without this, the catch-all `*` rule replaced the catalog with `["llm"]`,
  // so TTS, music and video models produced no case at all while vision capable
  // models were reported as `official_not_supported_but_aicc_advertised`.
  assert.deepEqual(apiTypes("openai/gpt-5.4"), ["llm", "vision.ocr", "vision.caption"]);
  assert.deepEqual(apiTypes("openai/gpt-4o-mini-tts"), ["audio.tts"]);
  assert.deepEqual(apiTypes("google/lyria-3"), ["audio.music"]);
  assert.deepEqual(apiTypes("bytedance/seedance-2.0"), ["video.generate"]);
  assert.deepEqual(result.mismatches, []);
});

test("a catch-all rule stays a fallback for models the catalog leaves unspecified", async () => {
  const result = analyzeProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: "kimi-default",
      provider_driver: "kimi",
      models: [{
        exact_model: "kimi-k2@kimi-default",
        provider_model_id: "kimi-k2",
        api_types: ["llm"],
        logical_mounts: [],
      }],
    }]),
  });
  assert.deepEqual(result.cells.map((cell) => cell.api_type), ["llm"]);
});

test("physical model coverage excludes lifecycle and logical aliases while retaining variants", async () => {
  const result = filterPhysicalModels({
    baseline: await baseline(),
    inventories: [
      {
        provider_instance_name: "openai-default",
        provider_driver: "openai",
        models: [
          {
            exact_model: "gpt-image-1@openai-default",
            provider_model_id: "gpt-image-1",
            api_types: ["image.txt2img"],
            logical_mounts: [],
          },
          {
            exact_model: "sora-2@openai-default",
            provider_model_id: "sora-2",
            api_types: ["video.generate"],
            logical_mounts: [],
          },
          {
            exact_model: "gpt-3.5-turbo@openai-default",
            provider_model_id: "gpt-3.5-turbo",
            api_types: ["llm"],
            logical_mounts: [],
          },
          {
            exact_model: "gpt-5.1-codex-mini@openai-default",
            provider_model_id: "gpt-5.1-codex-mini",
            api_types: ["llm"],
            logical_mounts: [],
          },
          {
            exact_model: "o4-mini@openai-default",
            provider_model_id: "o4-mini",
            api_types: ["llm"],
            logical_mounts: [],
          },
          {
            exact_model: "gpt-5.6-sol@openai-default",
            provider_model_id: "gpt-5.6-sol",
            api_types: ["llm"],
            logical_mounts: [],
          },
          {
            exact_model: "gpt-5.6-sol:reasoning-high@openai-default",
            provider_model_id: "gpt-5.6-sol:reasoning-high",
            provider_actual_model_id: "gpt-5.6-sol",
            api_types: ["llm"],
            logical_mounts: [],
          },
        ],
      },
      {
        provider_instance_name: "gemini-default",
        provider_driver: "google-gemini",
        models: [
          {
            exact_model: "gemini-flash-latest@gemini-default",
            provider_model_id: "gemini-flash-latest",
            api_types: ["llm"],
            logical_mounts: [],
          },
          {
            exact_model: "gemini-3.7-flash@gemini-default",
            provider_model_id: "gemini-3.7-flash",
            api_types: ["llm"],
            logical_mounts: [],
          },
        ],
      },
    ],
  });
  assert.deepEqual(
    result.inventories[0].models.map((model) => model.provider_model_id),
    [
      "gpt-5.6-sol:reasoning-high",
      "gpt-5.6-sol",
    ],
  );
  assert.deepEqual(
    result.inventories[1].models.map((model) => model.provider_model_id),
    ["gemini-3.7-flash"],
  );
  assert.equal(
    result.coverage.find((item) => item.provider_model_id === "gpt-image-1")
      ?.reason,
    "deprecated_or_retiring",
  );
  assert.equal(
    result.coverage.find((item) => item.provider_model_id === "sora-2")?.reason,
    "deprecated_or_retiring",
  );
  assert.equal(
    result.coverage.find((item) => item.provider_model_id === "gpt-3.5-turbo")
      ?.reason,
    "deprecated_or_retiring",
  );
  assert.equal(
    result.coverage.find((item) =>
      item.provider_model_id === "gpt-5.1-codex-mini"
    )?.reason,
    "deprecated_or_retiring",
  );
  assert.equal(
    result.coverage.find((item) => item.provider_model_id === "o4-mini")
      ?.reason,
    "deprecated_or_retiring",
  );
  assert.equal(
    result.coverage.find((item) =>
      item.provider_model_id === "gemini-flash-latest"
    )?.reason,
    "logical_alias",
  );
  assert.equal(
    result.coverage.find((item) =>
      item.provider_model_id.includes("reasoning-high")
    )?.status,
    "included",
  );
});

test("SN matrix uses its inventory and original-vendor capability evidence", async () => {
  const cells = buildProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: "sn-default",
      provider_driver: "sn-ai-provider",
      models: [{
        exact_model: "qwen3.6-plus@sn-default",
        provider_model_id: "qwen3.6-plus",
        api_types: [
          "llm",
          "vision.caption",
        ],
        logical_mounts: [],
      }, {
        exact_model: "qwen3-embedding-8b@sn-default",
        provider_model_id: "qwen3-embedding-8b",
        api_types: ["embedding.text"],
        logical_mounts: [],
      }, {
        exact_model: "gpt-image-2@sn-default",
        provider_model_id: "gpt-image-2",
        api_types: ["image.txt2img", "image.img2img", "image.inpaint"],
        logical_mounts: [],
      }],
    }]),
  });
  assert.deepEqual([...new Set(cells.map((cell) => cell.api_type))].sort(), [
    "embedding.text",
    "image.img2img",
    "image.inpaint",
    "image.txt2img",
    "llm",
    "vision.caption",
  ]);
  assert.ok(cells.every((cell) => cell.provider_driver === "sn-ai-provider"));
});

test("T2 Gemini Embedding 2 has one minimal cell per API type and no variant cells", async () => {
  const cells = buildProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs([{
      provider_instance_name: "gemini-default",
      provider_driver: "google-gemini",
      models: [{
        exact_model: "gemini-embedding-2@gemini-default",
        provider_model_id: "gemini-embedding-2",
        api_types: ["embedding.text", "embedding.multimodal"],
        logical_mounts: [],
      }],
    }]),
  });
  assert.equal(cells.length, 2);
  assert.deepEqual(cells.map((cell) => cell.api_type).sort(), [
    "embedding.multimodal",
    "embedding.text",
  ]);
  assert.ok(cells.every((cell) => cell.variant === undefined));
  assert.ok(cells.every((cell) => cell.resource_representation === undefined));
});

test("T1.5 protocol catalog is independent, traceable, and strict on Provider wire", async () => {
  const catalog = await loadProviderProtocolCatalog();
  assert.equal(catalog.providers.length, 15);
  assert.deepEqual(
    catalog.providers.map((provider) => provider.provider_driver).sort(),
    [
      "claude",
      "deepseek",
      "doubao",
      "doubao-agent-plan",
      "doubao-speech",
      "fal",
      "glm",
      "google-gemini",
      "kimi",
      "minimax",
      "openai",
      "openrouter",
      "qwen",
      "sn-ai-provider",
      "typesafe",
    ],
  );
  const contract = protocolContract(
    catalog,
    "claude",
    "anthropic.messages.2023-06-01",
  );
  assert.deepEqual(
    validateProviderRequest(contract, {
      method: "POST",
      pathname: "/v1/messages",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-api-key": "test-key",
        "anthropic-version": "2023-06-01",
      }),
      body: {
        model: "claude-test",
        messages: [{ role: "user", content: "hello" }],
        max_tokens: 16,
      },
    }),
    [],
  );
  const claudeToolErrors = validateProviderRequest(contract, {
    method: "POST",
    pathname: "/v1/messages",
    query: new URLSearchParams(),
    headers: new Headers({
      "content-type": "application/json",
      "x-api-key": "test-key",
      "anthropic-version": "2023-06-01",
    }),
    body: {
      model: "claude-test",
      max_tokens: 16,
      messages: [
        {
          role: "assistant",
          content: [{
            type: "tool_use",
            id: "call-1",
            name: "weather",
            input: {},
          }],
        },
        { role: "user", content: [{ type: "text", text: "skip the result" }] },
      ],
    },
  });
  assert.ok(
    claudeToolErrors.some((error) =>
      error.includes("immediately return every preceding Claude tool_use")
    ),
  );
  const geminiInteractions = protocolContract(
    catalog,
    "google-gemini",
    "gemini.interactions.v1beta",
  );
  const geminiToolErrors = validateProviderRequest(geminiInteractions, {
    method: "POST",
    pathname: "/v1beta/interactions",
    query: new URLSearchParams(),
    headers: new Headers({
      "content-type": "application/json",
      "x-goog-api-key": "test-key",
    }),
    body: {
      model: "gemini-test",
      input: [
        {
          type: "model_output",
          content: [{
            type: "function_call",
            id: "call-1",
            name: "weather",
            arguments: {},
          }],
        },
        { type: "function_result", id: "call-1", result: "sunny" },
      ],
    },
  });
  assert.ok(
    geminiToolErrors.some((error) =>
      error.includes("content cannot contain Gemini interaction steps")
    ),
  );
  assert.ok(
    geminiToolErrors.some((error) =>
      error.includes("function_result requires call_id")
    ),
  );
  assert.deepEqual(
    validateProviderRequest(geminiInteractions, {
      method: "POST",
      pathname: "/v1beta/interactions",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-goog-api-key": "test-key",
      }),
      body: {
        model: "gemini-test",
        input: [
          {
            type: "function_call",
            id: "call-1",
            name: "weather",
            arguments: {},
          },
          {
            type: "function_result",
            call_id: "call-1",
            name: "weather",
            result: [{ type: "text", text: "sunny" }],
          },
        ],
      },
    }),
    [],
  );
  const geminiNameErrors = validateProviderRequest(geminiInteractions, {
    method: "POST",
    pathname: "/v1beta/interactions",
    query: new URLSearchParams(),
    headers: new Headers({
      "content-type": "application/json",
      "x-goog-api-key": "test-key",
    }),
    body: {
      model: "gemini-test",
      input: [
        { type: "function_call", id: "call-1", name: "weather", arguments: {} },
        {
          type: "function_result",
          call_id: "call-1",
          name: "other",
          result: [],
        },
      ],
    },
  });
  assert.ok(
    geminiNameErrors.some((error) => error.includes("name does not match")),
  );
  const geminiConfigErrors = validateProviderRequest(geminiInteractions, {
    method: "POST",
    pathname: "/v1beta/interactions",
    query: new URLSearchParams(),
    headers: new Headers({
      "content-type": "application/json",
      "x-goog-api-key": "test-key",
    }),
    body: {
      model: "gemini-test",
      input: "hello",
      generation_config: { temperature: 0.7, candidate_count: 2 },
      response_format: { type: "json_object" },
    },
  });
  assert.ok(
    geminiConfigErrors.some((error) =>
      error.includes("generation_config.temperature")
    ),
  );
  assert.ok(
    geminiConfigErrors.some((error) =>
      error.includes("generation_config.candidate_count")
    ),
  );
  assert.ok(
    geminiConfigErrors.some((error) =>
      error.includes("typed Gemini response format")
    ),
  );
  const openAiChat = protocolContract(
    catalog,
    "kimi",
    "kimi.chat-completions.v1",
  );
  const chatToolErrors = validateProviderRequest(openAiChat, {
    method: "POST",
    pathname: openAiChat.path,
    query: new URLSearchParams(),
    headers: new Headers({
      "content-type": "application/json",
      authorization: "Bearer test-key",
    }),
    body: {
      model: "chat-test",
      messages: [{ role: "tool", content: "sunny" }],
    },
  });
  assert.ok(
    chatToolErrors.some((error) =>
      error.includes("tool_call_id must be a non-empty string")
    ),
  );
  assert.deepEqual(
    validateProviderRequest(contract, {
      method: "POST",
      pathname: "/v1/messages",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-api-key": "test-key",
        "anthropic-version": "2023-06-01",
      }),
      body: {
        model: "claude-test",
        messages: [{ role: "user", content: "hello" }],
        max_tokens: 16,
        invented_by_aicc: true,
      },
    }),
    ["unknown body field invented_by_aicc"],
  );
  assert.deepEqual(
    validateProviderRequest(contract, {
      method: "POST",
      pathname: "/v1/messages",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-api-key": "test-key",
        "anthropic-version": "2023-06-01",
      }),
      body: { model: "claude-test", messages: {}, max_tokens: "16" },
    }),
    [
      "body field messages has invalid type",
      "body field max_tokens has invalid type",
    ],
  );
  assert.deepEqual(
    validateProviderRequest(contract, {
      method: "POST",
      pathname: "/v1/messages",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-api-key": "test-key",
        "anthropic-version": "2023-06-01",
      }),
      body: { model: "claude-test", messages: [null], max_tokens: 16 },
    }),
    ["body field messages[0] must be an object"],
  );
  const openaiResponses = protocolContract(
    catalog,
    "openai",
    "openai.responses.v1",
  );
  assert.deepEqual(
    validateProviderRequest(openaiResponses, {
      method: "POST",
      pathname: "/v1/responses",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        authorization: "Bearer test-key",
      }),
      body: {
        model: "gpt-test",
        input: [{
          type: "message",
          role: "assistant",
          content: [{ type: "input_text", text: "previous answer" }],
        }],
      },
    }),
    ["body field input[0].content[0].type=input_text; assistant messages require output_text or refusal"],
  );
  assert.deepEqual(
    validateProviderRequest(openaiResponses, {
      method: "POST",
      pathname: "/v1/responses",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        authorization: "Bearer test-key",
      }),
      body: {
        model: "gpt-test",
        input: [{
          type: "message",
          role: "assistant",
          content: [{ type: "output_text", text: "previous answer" }],
        }],
      },
    }),
    [],
  );
  assert.ok(
    contract.official_sources.every((source) => source.startsWith("https://")),
  );
  const sn = protocolContract(
    catalog,
    "sn-ai-provider",
    "sn.openai-responses.v1",
  );
  assert.equal(sn.path, "/api/v1/ai/responses");
  assert.ok(
    sn.official_sources.every((source) =>
      source.includes("buckyos/sn-business/blob/main")
    ),
  );
  assert.equal(
    catalog.providers.find((provider) => provider.provider_driver === "qwen")
      ?.instance_fields?.workspace,
    "t15-workspace",
  );
  const selected = selectOfficialModels(catalog, "google-gemini", "seed-4827");
  assert.deepEqual(
    selected,
    selectOfficialModels(catalog, "google-gemini", "seed-4827"),
  );
  const gemini = catalog.providers.find((provider) =>
    provider.provider_driver === "google-gemini"
  )!;
  for (const [apiType, modelId] of Object.entries(selected)) {
    assert.ok(
      gemini.official_first_party_model_ids?.[apiType].includes(modelId),
    );
  }
  const invalidCatalog = structuredClone(catalog);
  invalidCatalog.providers[0].contracts[0].official_sources = [
    "https://example.com/not-provider-evidence",
  ];
  assert.throws(
    () => validateProviderProtocolCatalog(invalidCatalog),
    /Provider official domain/,
  );
  const doubaoStandardAsr = protocolContract(
    catalog,
    "doubao-speech",
    "doubao-speech.asr.task.v3",
  );
  const doubaoStandardAsrRequest = (audio: Record<string, unknown>) =>
    validateProviderRequest(doubaoStandardAsr, {
      method: "POST",
      pathname: "/api/v3/auc/bigmodel/submit",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-api-key": "test-key",
        "x-api-resource-id": "volc.seedasr.auc",
      }),
      body: {
        user: {},
        audio,
        request: {
          enable_speaker_info: true,
          show_utterances: true,
        },
      },
    });
  assert.deepEqual(
    doubaoStandardAsrRequest({ url: "https://example.com/a.wav" }),
    [],
  );
  assert.deepEqual(
    doubaoStandardAsrRequest({ data: "UklGRg==" }),
    ["body /audio/url is required", "body /audio/data is forbidden"],
  );
  assert.ok(
    catalog.providers.flatMap((provider) => provider.contracts)
      .every((candidate) =>
        validateProviderSuccessFixture(candidate).length === 0
      ),
  );
  const invalidGeminiFixture = structuredClone(
    protocolContract(catalog, "google-gemini", "gemini.interactions.v1beta"),
  );
  invalidGeminiFixture.success_fixture = {
    id: "wrong",
    outputs: [{ type: "text", text: "wrong" }],
  };
  assert.deepEqual(validateProviderSuccessFixture(invalidGeminiFixture), [
    "outputs is not an Interactions response field",
    "steps must be a non-empty array",
  ]);
  const geminiInteraction = protocolContract(
    catalog,
    "google-gemini",
    "gemini.interactions.v1beta",
  );
  const geminiRequest = (generation_config: Record<string, unknown>) =>
    validateProviderRequest(geminiInteraction, {
      method: "POST",
      pathname: "/v1beta/interactions",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-goog-api-key": "test-key",
      }),
      body: {
        model: "gemini-2.5-flash",
        input: ["hello"],
        generation_config,
      },
    });
  assert.deepEqual(geminiRequest({ thinking_level: "high" }), []);
  assert.deepEqual(geminiRequest({ thinking_budget: 24576 }), [
    "body field generation_config.thinking_budget is not defined by Gemini v1beta",
  ]);
  const claudeMessages = protocolContract(
    catalog,
    "claude",
    "anthropic.messages.2023-06-01",
  );
  const claudeRequest = (thinking: Record<string, unknown>) =>
    validateProviderRequest(claudeMessages, {
      method: "POST",
      pathname: "/v1/messages",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        "x-api-key": "test-key",
        "anthropic-version": "2023-06-01",
      }),
      body: {
        model: "claude-sonnet-5",
        max_tokens: 256,
        messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }],
        thinking,
      },
    });
  assert.deepEqual(claudeRequest({ type: "adaptive" }), []);
  assert.deepEqual(claudeRequest({ type: "enabled", budget_tokens: 1024 }), []);
  assert.deepEqual(claudeRequest({ type: "manual" }), [
    "body field thinking.type=manual is invalid for anthropic.messages.2023-06-01; expected adaptive|disabled|enabled",
  ]);
  const minimaxAsr = protocolContract(
    catalog,
    "minimax",
    "minimax.speech-to-text.v1",
  );
  assert.deepEqual(
    validateProviderRequest(minimaxAsr, {
      method: "POST",
      pathname: "/v1/speech_to_text",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "multipart/form-data; boundary=test",
        authorization: "Bearer test-key",
      }),
      body: { model: "asr-1.0", file: { name: "speech.wav" } },
    }),
    [],
  );
});

test("T1.5 Flash OCR and caption require the actual inline PNG in user content", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const png = Buffer.from(T15_PNG_BASE64, "base64");
  assert.equal(png.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
  assert.equal(png.readUInt32BE(16), 1);
  const image = { type: "input_image", image_url: `data:image/png;base64,${T15_PNG_BASE64}` };
  for (const [driver, model] of [
    ["deepseek", "deepseek-flash"],
    ["openrouter", "deepseek/deepseek-v4.1-flash-1214"],
  ]) {
    const contract = protocolContract(catalog, driver, `${driver}.responses.v1`);
    for (const api of ["vision.ocr", "vision.caption"]) {
      const params = buildT15TypedParams(api, `${model}@mock`, "flash");
      assert.deepEqual(params[api === "vision.ocr" ? "document" : "image"], {
        kind: "base64", mime: "image/png", data_base64: T15_PNG_BASE64,
      });
      const errors = (input: unknown) => {
        const { init } = t15ProviderRequest("https://mock.test", contract, model, { input }, api);
        return validateProviderRequest(contract, {
          method: "POST", pathname: contract.path, query: new URLSearchParams(),
          headers: new Headers(init.headers), body: JSON.parse(String(init.body)),
        }, api);
      };
      assert.deepEqual(errors([{ role: "user", content: [image] }]), []);
      assert.match(errors("read this").join("\n"), /user input_image/);
      assert.match(errors([{ role: "assistant", content: [image] }]).join("\n"), /assistant/);
      for (const part of [
        { type: "input_text", text: "read this" },
        { type: "input_file", file_data: image.image_url },
        { ...image, file_id: "file-api-4827" },
        { ...image, image_url: "data:image/png;base64,dDE1LWZpeHR1cmU=" },
        { ...image, image_url: "http://localhost/private" },
      ]) {
        assert.ok(errors([{ type: "message", role: "user", content: [part] }]).length > 0);
      }
    }
  }
});

test("T1.5 Flash Mock pairs out-of-order tools and rejects lost or misplaced screenshots", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const cases = buildT15Manifest(catalog).filter((item) => item.tags.includes("tool_screenshots"));
  assert.equal(cases.length, 2);
  const handler = createT15MockHandler(catalog);
  const server = createServer((req, res) => void handler(req, res));
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  context.after(() => new Promise<void>((resolve, reject) =>
    server.close((error) => error ? reject(error) : resolve())));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const base = `http://127.0.0.1:${address.port}`;
  for (const item of cases) {
    const model = item.provider_driver === "deepseek" ? "deepseek-flash" : "deepseek/deepseek-v4.1-flash-1214";
    assert.equal(item.model_selector?.value, model);
    const params = buildT15TypedParams("llm", `${model}@mock`, "flash", "immediate", item.case_id);
    const messages = params.messages as Array<{ content: Array<{ call_id?: string; content?: unknown[] }> }>;
    assert.deepEqual(messages[1].content.map((part) => part.call_id), ["status-4827", "shot-4827"]);
    assert.deepEqual(messages.slice(2).map((message) => message.content[0].call_id), ["shot-4827", "status-4827"]);
    assert.deepEqual(messages[2].content[0].content, [
      { type: "image", source: { kind: "base64", mime: "image/png", data_base64: T15_SCREENSHOT_BASE64 } },
    ]);
    const contract = protocolContract(catalog, item.provider_driver!, item.protocol_contract_id!);
    const select = async (selection_seed: string) => {
      const selected = await fetch(`${base}/__mock/select`, {
        method: "POST", headers: {"content-type": "application/json"},
        body: JSON.stringify({
          provider_driver: item.provider_driver, contract_id: contract.id,
          api_type: "llm", scenario: "success", selection_seed,
        }),
      });
      assert.equal(selected.status, 200);
    };
    const check = async (input: unknown[], expected: number, override = model) => {
      const req = t15ProviderRequest(base, contract, override, { input });
      const result = await fetch(req.url, req.init);
      assert.equal(result.status, expected, `${item.case_id} ${await result.text()}`);
    };
    const image = { type: "input_image", image_url: `data:image/png;base64,${T15_PNG_BASE64}` };
    const user = { type: "message", role: "user", content: [image] };
    const first = { type: "function_call", call_id: "status-4827", name: "read_status", arguments: "{}" };
    const second = { type: "function_call", call_id: "shot-4827", name: "read_screenshot", arguments: "{}" };
    const shot = { type: "function_call_output", call_id: "shot-4827", output: [
      { type: "input_image", image_url: `data:image/png;base64,${T15_SCREENSHOT_BASE64}` },
    ] };
    const status = { type: "function_call_output", call_id: "status-4827", output: [{ type: "input_text", text: "ready" }] };
    const valid = [user, first, second, shot, status];
    await select(`flash:${item.case_id}`);
    await check(valid, 200);
    await check(valid, 400, "wrong-model");
    await check([user], 400);
    await check([user, first, second, { ...shot, output: [image] }, status], 400);
    await check([user, first, second, { ...shot, output: "image omitted" }, status], 400);
    await check([user, first, second, { ...shot, output: status.output }, { ...status, output: shot.output }], 400);
    await select("flash:llm");
    await check(valid, 200);
    await check([first, status, first, status], 200);
    for (const invalid of [
      [status, first], [first, second, shot], [first, first, status], [first, status, status],
      [first, { ...status, call_id: "unknown" }], [second, { ...shot, output: image }],
      [second, { ...shot, output: [{ type: "input_file", file_data: image.image_url }] }],
      [second, { ...shot, image_url: image.image_url }],
    ]) await check(invalid, 400);
  }
});

test("T1.5 Provider mock rejects non-official wire and redacts captured credentials", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) =>
    void handler(request, response)
  );
  await new Promise<void>((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() =>
    new Promise<void>((resolvePromise, reject) =>
      server.close((error) => error ? reject(error) : resolvePromise())
    )
  );
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;
  assert.equal((await fetch(`${baseUrl}/health`)).status, 200);
  assert.equal(
    (await fetch(`${baseUrl}/__mock/select`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        provider_driver: "qwen",
        contract_id: "qwen.responses.compatible-v1",
        scenario: "success",
      }),
    })).status,
    200,
  );
  assert.equal((await fetch(`${baseUrl}/health`)).status, 200);
  const qwenCatalog = await fetch(`${baseUrl}/compatible-mode/v1/models`, {
    headers: { authorization: "Bearer t15-secret-value" },
  });
  assert.equal(qwenCatalog.status, 200);
  const qwenCatalogIds = new Set(
    ((await qwenCatalog.json()) as { data: Array<{ id: string }> }).data.map((
      model,
    ) => model.id),
  );
  assert.ok(qwenCatalogIds.has("qwen3.8-max"));
  assert.ok(qwenCatalogIds.has("deepseek-v4-flash"));
  assert.ok(!qwenCatalogIds.has("wanx2.1-t2i-turbo"));
  assert.equal(
    (await fetch(`${baseUrl}/__mock/select`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        provider_driver: "openai",
        contract_id: "openai.responses.v1",
        scenario: "success",
      }),
    })).status,
    200,
  );
  const unauthenticatedDiscovery = await fetch(`${baseUrl}/v1/models`);
  assert.equal(unauthenticatedDiscovery.status, 401);
  const discovery = await fetch(`${baseUrl}/v1/models`, {
    headers: { authorization: "Bearer t15-secret-value" },
  });
  assert.equal(discovery.status, 200);
  assert.ok(
    ((await discovery.json()) as { data: Array<{ id: string }> }).data.some((
      model,
    ) => model.id === "gpt-5.6"),
  );
  assert.equal(
    (await fetch(`${baseUrl}/__mock/select`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        provider_driver: "sn-ai-provider",
        contract_id: "sn.openai-responses.v1",
        scenario: "success",
      }),
    })).status,
    200,
  );
  const snDiscovery = await fetch(`${baseUrl}/api/v1/ai/models`, {
    headers: { authorization: "Bearer t15-secret-value" },
  });
  assert.equal(snDiscovery.status, 200);
  assert.ok(
    Array.isArray(((await snDiscovery.json()) as { items: unknown[] }).items),
  );
  const select = async () => {
    const response = await fetch(`${baseUrl}/__mock/select`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        provider_driver: "claude",
        contract_id: "anthropic.messages.2023-06-01",
        scenario: "success",
      }),
    });
    assert.equal(response.status, 200);
  };
  await select();
  const controlState = await fetch(`${baseUrl}/__control/state`);
  assert.equal(controlState.status, 200);
  const headers = {
    "content-type": "application/json",
    "x-api-key": "t15-secret-value",
    "anthropic-version": "2023-06-01",
  };
  const valid = await fetch(`${baseUrl}/v1/messages`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model: "claude-test",
      messages: [{ role: "user", content: "hello" }],
      max_tokens: 16,
    }),
  });
  assert.equal(valid.status, 200);
  const audit = await (await fetch(`${baseUrl}/__mock/requests`)).json() as {
    requests: Array<
      { headers: Record<string, string>; validation_errors: string[] }
    >;
  };
  assert.equal(audit.requests.length, 1);
  assert.equal(audit.requests[0].headers["x-api-key"], "[REDACTED]");
  assert.deepEqual(audit.requests[0].validation_errors, []);
  await select();
  const validNamedSchema = await fetch(`${baseUrl}/v1/messages`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model: "claude-test",
      messages: [{ role: "user", content: "hello" }],
      max_tokens: 16,
      output_config: {
        format: {
          type: "json_schema",
          schema: {
            type: "object",
            properties: {
              minimum: { $ref: "#/$defs/maximum" },
            },
            required: ["minimum"],
            additionalProperties: false,
            $defs: {
              maximum: { type: "number" },
            },
          },
        },
      },
    }),
  });
  assert.equal(validNamedSchema.status, 200);
  await select();
  const invalidSchema = await fetch(`${baseUrl}/v1/messages`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model: "claude-test",
      messages: [{ role: "user", content: "hello" }],
      max_tokens: 16,
      output_config: { format: { type: "json_schema", schema: { type: "number", minimum: 0 } } },
    }),
  });
  assert.equal(invalidSchema.status, 400);
  assert.match(await invalidSchema.text(), /minimum is not supported/);
  await select();
  const invalidDocument = await fetch(`${baseUrl}/v1/messages`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model: "claude-test",
      messages: [{ role: "user", content: [{
        type: "document",
        source: { type: "base64", media_type: "image/png", data: "aW1hZ2U=" },
      }] }],
      max_tokens: 16,
    }),
  });
  assert.equal(invalidDocument.status, 400);
  assert.match(await invalidDocument.text(), /document media_type is invalid/);
  await select();
  const invalid = await fetch(`${baseUrl}/v1/messages`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model: "claude-test",
      messages: [{ role: "user", content: "hello" }],
      max_tokens: 16,
      invented: true,
    }),
  });
  assert.equal(invalid.status, 400);
  assert.match(await invalid.text(), /unknown body field invented/);
});

test("T1.5 all URL artifact fixtures use the separate artifact authority", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const contracts = catalog.providers.flatMap((provider) =>
    provider.contracts.flatMap((contract) => {
      const urls = JSON.stringify(contract).match(
        /http:\/\/[^"\\]+\/artifacts\/[^"\\]+/g,
      ) ?? [];
      return urls.length === 0
        ? []
        : [{ provider: provider.provider_driver, contract: contract.id, urls }];
    })
  );
  assert.ok(contracts.length > 0);
  assert.deepEqual(
    new Set(contracts.map((entry) => entry.provider)),
    new Set(["fal", "minimax", "glm", "doubao-agent-plan", "doubao", "qwen"]),
  );
  for (const entry of contracts) {
    for (const url of entry.urls) {
      assert.equal(
        new URL(url).hostname,
        "mock-artifact",
        `${entry.provider}/${entry.contract} URL artifact must use the separate artifact authority`,
      );
    }
  }
});

test("T1.5 URL artifact server preserves signed URLs and rejects Provider credentials", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  let handler: ReturnType<typeof createT15MockHandler>;
  const artifactServer = createServer((request, response) =>
    void handler(request, response)
  );
  await new Promise<void>((resolvePromise, reject) => {
    artifactServer.once("error", reject);
    artifactServer.listen(0, "127.0.0.1", resolvePromise);
  });
  const artifactAddress = artifactServer.address();
  assert.ok(artifactAddress && typeof artifactAddress === "object");
  handler = createT15MockHandler(catalog, {
    artifactPort: artifactAddress.port,
  });
  const providerServer = createServer((request, response) =>
    void handler(request, response)
  );
  await new Promise<void>((resolvePromise, reject) => {
    providerServer.once("error", reject);
    providerServer.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() =>
    Promise.all([
      new Promise<void>((resolvePromise, reject) =>
        artifactServer.close((error) =>
          error ? reject(error) : resolvePromise()
        )
      ),
      new Promise<void>((resolvePromise, reject) =>
        providerServer.close((error) =>
          error ? reject(error) : resolvePromise()
        )
      ),
    ]).then(() => undefined)
  );
  const providerAddress = providerServer.address();
  assert.ok(providerAddress && typeof providerAddress === "object");
  const providerBase = `http://127.0.0.1:${providerAddress.port}`;
  const genericArtifactUrl =
    `http://127.0.0.1:${artifactAddress.port}/artifacts/result.png`;
  assert.equal((await fetch(genericArtifactUrl)).status, 200);
  assert.equal(
    (await fetch(genericArtifactUrl, {
      headers: { authorization: "Bearer leaked-provider-token" },
    })).status,
    400,
  );
  assert.equal(
    (await fetch(`${providerBase}/__mock/select`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        provider_driver: "doubao",
        contract_id: "doubao.images.v3",
        api_type: "image.txt2img",
        scenario: "success",
        selection_seed: "artifact-run-1",
      }),
    })).status,
    200,
  );
  const generated = await fetch(`${providerBase}/api/v3/images/generations`, {
    method: "POST",
    headers: {
      authorization: "Bearer t15-secret",
      "content-type": "application/json",
    },
    body: JSON.stringify({
      model: "doubao-seedream-5-0-pro-260628",
      prompt: "a fox",
      response_format: "url",
    }),
  });
  assert.equal(generated.status, 200);
  const artifactUrl =
    ((await generated.json()) as { data: Array<{ url: string }> }).data[0].url;
  assert.equal(new URL(artifactUrl).port, String(artifactAddress.port));
  assert.notEqual(new URL(artifactUrl).origin, providerBase);
  assert.equal(
    new URL(artifactUrl).searchParams.get("aicc_mock_selection"),
    "artifact-run-1",
  );
  const artifact = await fetch(artifactUrl);
  assert.equal(artifact.status, 200);
  assert.deepEqual([...new Uint8Array(await artifact.arrayBuffer())], [
    0xff,
    0xd8,
    0xff,
    0xd9,
  ]);
  assert.equal(
    (await fetch(artifactUrl, {
      headers: { authorization: "Bearer leaked-provider-token" },
    })).status,
    400,
  );
});

test("T1.5 Provider mock serves every contract for all Provider profiles", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  assert.equal(catalog.providers.length, 15);
  assert.deepEqual(
    new Set(Object.keys(T15_PROVIDER_DISCOVERY_CONTRACTS)),
    new Set(catalog.providers.map((provider) => provider.provider_driver)),
  );
  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) =>
    void handler(request, response)
  );
  await new Promise<void>((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() =>
    new Promise<void>((resolvePromise, reject) =>
      server.close((error) => error ? reject(error) : resolvePromise())
    )
  );
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;

  for (const provider of catalog.providers) {
    for (const contract of provider.contracts) {
      for (const apiType of contract.api_types) {
        const selected = await fetch(`${baseUrl}/__mock/select`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            provider_driver: provider.provider_driver,
            contract_id: contract.id,
            api_type: apiType,
            scenario: "success",
          }),
        });
        assert.equal(
          selected.status,
          200,
          `${provider.provider_driver}/${contract.id} selection`,
        );
        const model = contractTestModelId(provider, contract, apiType);
        const extraBody = provider.provider_driver === "google-gemini" &&
            ["vision.detect", "vision.segment"].includes(apiType)
          ? {
            response_format: {
              type: "text",
              mime_type: "application/json",
              schema: {
                type: "object",
                properties: {
                  boxes: {
                    type: "array",
                    items: {
                      type: "object",
                      properties: {
                        box_2d: { type: "array", items: { type: "integer" } },
                        ...(apiType === "vision.segment"
                          ? {
                            mask: {
                              type: "array",
                              items: {
                                type: "array",
                                items: { type: "integer" },
                              },
                            },
                          }
                          : {}),
                        label: { type: "string" },
                      },
                      required: apiType === "vision.segment"
                        ? ["box_2d", "mask", "label"]
                        : ["box_2d", "label"],
                    },
                  },
                },
                required: ["boxes"],
              },
            },
          }
          : ["doubao", "doubao-agent-plan"].includes(provider.provider_driver) &&
            ["vision.ocr", "vision.caption"].includes(apiType) &&
            model.startsWith("doubao-seed-")
            ? { max_output_tokens: 2048, reasoning: { effort: "minimal" } }
            : {};
        const providerRequest = t15ProviderRequest(
          baseUrl,
          contract,
          model,
          extraBody,
          apiType,
        );
        const response = await fetch(providerRequest.url, providerRequest.init);
        assert.equal(
          response.status,
          200,
          `${provider.provider_driver}/${contract.id}/${apiType}: ${await response
            .clone()
            .text()}`,
        );
        const audit = await (await fetch(`${baseUrl}/__mock/requests`))
          .json() as {
            requests: Array<
              { headers: Record<string, string>; validation_errors: string[] }
            >;
          };
        assert.equal(
          audit.requests.length,
          1,
          `${provider.provider_driver}/${contract.id}/${apiType} audit count`,
        );
        assert.deepEqual(
          audit.requests[0].validation_errors,
          [],
          `${provider.provider_driver}/${contract.id}/${apiType} wire validation`,
        );
        const authHeader = contract.auth.kind === "header"
          ? contract.auth.name.toLowerCase()
          : undefined;
        if (authHeader) {
          assert.equal(audit.requests[0].headers[authHeader], "[REDACTED]");
        }
      }
    }
  }
});

test("T1.5 shared endpoints require API-specific media fields", async () => {
  const catalog = await loadProviderProtocolCatalog();
  for (
    const [providerDriver, contractId, apiType, expectedError] of [
      [
        "minimax",
        "minimax.image-generation.v1",
        "image.img2img",
        "missing body field subject_reference",
      ],
    ] as const
  ) {
    const contract = protocolContract(catalog, providerDriver, contractId);
    const headers = new Headers({ "content-type": contract.content_type });
    headers.set(contract.auth.name, `${contract.auth.prefix}t15-secret`);
    const body = Object.fromEntries(
      contract.required_body_fields.map((field) => [
        field,
        t15FieldValue(field, contract, "mock-model", apiType),
      ]),
    );
    if (contract.id === "minimax.video-generation.v2") {
      body.content = [{ type: "text", text: "BUCKYOS-AICC-4827" }];
    }
    const errors = validateProviderRequest(contract, {
      method: contract.http_method,
      pathname: contract.path,
      query: new URLSearchParams(),
      headers,
      body,
    }, apiType);
    assert.ok(
      errors.includes(expectedError),
      `${contractId}/${apiType} accepted a request without its API-specific media input`,
    );
  }
});

test("T1.5 video.generate scenarios must reach each Provider in its documented field and role", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const image = (url: string) => ({ type: "image_url", image_url: { url } });
  const wire = (contractId: string, scenario: VideoScenario | undefined) => {
    switch (contractId) {
      case "minimax.video-generation.v2":
      case "doubao.video-tasks.v3": {
        const roles = scenario === "keyframe" ? ["first_frame"]
          : scenario === "keyframes" ? ["first_frame", "last_frame"]
          : scenario === "reference-images" ? ["reference_image", "reference_image"]
          : [];
        return { content: [{ type: "text", text: "go" }, ...roles.map((role, i) => ({ ...image(`https://media.example/${i}.png`), role }))] };
      }
      case "openrouter.videos.v1":
        return {
          prompt: "go",
          ...(scenario === "keyframe" || scenario === "keyframes"
            ? { frame_images: [{ ...image("https://media.example/a.png"), frame_type: "first_frame" }, ...(scenario === "keyframes" ? [{ ...image("https://media.example/b.png"), frame_type: "last_frame" }] : [])] }
            : {}),
          ...(scenario === "reference-images" ? { input_references: [image("https://media.example/a.png"), image("https://media.example/b.png")] } : {}),
        };
      default:
        throw new Error(contractId);
    }
  };
  for (const [provider, contractId] of [
    ["minimax", "minimax.video-generation.v2"],
    ["doubao", "doubao.video-tasks.v3"],
    ["openrouter", "openrouter.videos.v1"],
  ] as const) {
    const contract = protocolContract(catalog, provider, contractId);
    const headers = new Headers({ "content-type": contract.content_type });
    headers.set(contract.auth.name, `${contract.auth.prefix}t15-secret`);
    const scenarios = [undefined, ...(contract.video_generate_scenarios ?? [])];
    for (const sent of scenarios) {
      for (const expected of scenarios) {
        const body = {
          ...Object.fromEntries(contract.required_body_fields.map((field) => [field, t15FieldValue(field, contract, "mock-model", "video.generate")])),
          ...wire(contractId, sent),
        };
        const errors = validateProviderRequest(contract, {
          method: contract.http_method,
          pathname: contract.path,
          query: new URLSearchParams(),
          headers,
          body,
        }, "video.generate", expected).filter((error) => error.startsWith("video.generate"));
        assert.equal(errors.length === 0, sent === expected, `${contractId}: sent ${sent ?? "text"}, expected ${expected ?? "text"}: ${errors.join("; ")}`);
      }
    }
  }
  assert.equal(videoScenarioOf("t1.5.minimax.c.video.generate.video-keyframes"), "keyframes");
  assert.equal(videoScenarioOf("seed:t1.5.minimax.c.video.generate.video-keyframe"), "keyframe");
  assert.equal(videoScenarioOf("t1.5.minimax.c.video.generate.success"), undefined);
  const keyframes = buildT15TypedParams("video.generate", "MiniMax-H3@t15-minimax", "run", "immediate", "t1.5.minimax.c.video.generate.video-keyframes");
  assert.deepEqual(
    (keyframes.conditions as Array<{ type: string; position?: string }>).map((condition) => [condition.type, condition.position]),
    [["keyframe", "start"], ["keyframe", "end"]],
  );
  assert.equal(buildT15TypedParams("video.generate", "MiniMax-H3@t15-minimax", "run").conditions, undefined);
  const manifest = buildT15Manifest(catalog);
  for (const scenario of ["keyframe", "keyframes", "reference-images"]) {
    assert.ok(manifest.some((item) => item.case_id === `t1.5.openrouter.openrouter.videos.v1.video.generate.video-${scenario}`), scenario);
  }
});

test("T1.5 fal contracts accept Base64 data URIs and reject other URI schemes", async () => {
  const catalog = await loadProviderProtocolCatalog();
  for (
    const contractId of [
      "fal.esrgan.queue-v1",
      "fal.imageutils-rembg.queue-v1",
      "fal.deepfilternet3.queue-v1",
      "fal.video-upscaler.queue-v1",
    ]
  ) {
    const contract = protocolContract(catalog, "fal", contractId);
    const field = contract.required_body_fields[0];
    const headers = new Headers({
      "content-type": contract.content_type,
      authorization: "Key t15-secret",
    });
    const dataUriErrors = validateProviderRequest(contract, {
      method: contract.http_method,
      pathname: contract.path,
      query: new URLSearchParams(),
      headers,
      body: { [field]: "data:image/png;base64,aW1hZ2U=" },
    });
    assert.deepEqual(
      dataUriErrors,
      [],
      `${contractId} rejected a Base64 data URI`,
    );
    const invalidErrors = validateProviderRequest(contract, {
      method: contract.http_method,
      pathname: contract.path,
      query: new URLSearchParams(),
      headers,
      body: { [field]: "file:///tmp/provider-input" },
    });
    assert.ok(
      invalidErrors.includes(
        `body field ${field} must be an HTTP(S) URL or Base64 data URI`,
      ),
      `${contractId} accepted an unsupported resource URI`,
    );
  }
});

test("T1.5 Provider mock implements each machine discovery contract and rejects catalog-only discovery", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) =>
    void handler(request, response)
  );
  await new Promise<void>((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() =>
    new Promise<void>((resolvePromise, reject) =>
      server.close((error) => error ? reject(error) : resolvePromise())
    )
  );
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;

  for (const provider of catalog.providers) {
    const discovery =
      T15_PROVIDER_DISCOVERY_CONTRACTS[provider.provider_driver];
    const contract = provider.contracts[0];
    assert.equal(
      (await fetch(`${baseUrl}/__mock/select`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          provider_driver: provider.provider_driver,
          contract_id: contract.id,
          scenario: "success",
        }),
      })).status,
      200,
    );
    if (discovery.mode === "catalog_only") {
      assert.equal(
        (await fetch(`${baseUrl}${provider.endpoint_path}/models`)).status,
        404,
        provider.provider_driver,
      );
      continue;
    }
    const unauthenticated = await fetch(`${baseUrl}${discovery.path}`);
    assert.equal(
      unauthenticated.status,
      401,
      `${provider.provider_driver} unauthenticated discovery`,
    );
    const url = new URL(`${baseUrl}${discovery.path}`);
    for (
      const [name, value] of Object.entries(discovery.required_query ?? {})
    ) url.searchParams.set(name, value);
    const headers = new Headers(discovery.required_headers ?? {});
    if (contract.auth.kind === "header") {
      headers.set(contract.auth.name, `${contract.auth.prefix}t15-secret`);
    } else {url.searchParams.set(
        contract.auth.name,
        `${contract.auth.prefix}t15-secret`,
      );}
    const response = await fetch(url, { headers });
    assert.equal(
      response.status,
      200,
      `${provider.provider_driver} discovery: ${await response.clone().text()}`,
    );
    const fixture = await response.json() as Record<string, unknown>;
    if (discovery.response_shape === "gemini") {
      assert.ok(Array.isArray(fixture.models));
      for (const model of fixture.models as Array<Record<string, unknown>>) {
        assert.equal(model.name, `models/${model.baseModelId}`);
      }
    } else if (discovery.response_shape === "sn") {
      assert.ok(Array.isArray(fixture.items));
    } else {
      assert.ok(Array.isArray(fixture.data));
      if (provider.provider_driver === "openrouter") {
        const models = fixture.data as Array<{id: string; architecture: {input_modalities: string[]; output_modalities: string[]}}>;
        const flashId = "deepseek/deepseek-v4.1-flash-1214";
        for (const id of [flashId, "z-ai/glm-5.3-flashx", "moonshotai/kimi-k3.1-pro", "x-ai/grok-4.7"]) {
          const model = models.find((model) => model.id === id)!;
          assert.ok(model.architecture.input_modalities.includes("image"), id);
          assert.deepEqual(model.architecture.output_modalities, ["text"], id);
        }
        const flash = fixture.data.find((model) => model.id === flashId);
        assert.equal(flash.canonical_slug, "deepseek/deepseek-v4.1-flash-20261214");
        assert.equal(flash.context_length, 1048576);
        assert.equal(flash.top_provider.max_completion_tokens, 393216);
        assert.ok(flash.endpoints.includes("/api/v1/responses"));
        for (const key of ["tools", "response_format", "reasoning", "reasoning_effort"]) {
          assert.ok(flash.supported_parameters.includes(key));
        }
      }
      if (provider.provider_driver === "doubao") {
        const models = fixture.data as Array<Record<string, unknown>>;
        assert.ok(models.every((model) => Array.isArray(model.task_type)));
        const official = JSON.parse(await readFile(new URL("./fixtures/doubao-models.json", import.meta.url), "utf8"));
        for (const officialModel of official.data) {
          assert.deepEqual(models.find(model => model.id === officialModel.id)?.task_type, officialModel.task_type, officialModel.id);
        }
        assert.ok(models.every((model) => model.id !== "doubao-seed-tts-2.0"));
      }
      if (provider.provider_driver === "qwen") {
        const ids = new Set(
          (fixture.data as Array<Record<string, unknown>>).map((model) =>
            model.id
          ),
        );
        assert.ok(ids.has("qwen3.8-max"));
        assert.ok(!ids.has("wanx2.1-t2i-turbo"));
        assert.ok(!ids.has("qwen-image-edit"));
        assert.ok(!ids.has("wan2.6-t2v"));
      }
    }
  }
});

test("T1.5 Provider mock serves every declared streaming and official error fixture", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) =>
    void handler(request, response)
  );
  await new Promise<void>((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() =>
    new Promise<void>((resolvePromise, reject) =>
      server.close((error) => error ? reject(error) : resolvePromise())
    )
  );
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;

  for (const provider of catalog.providers) {
    const primary = provider.contracts[0];
    const model = provider.test_model_ids[primary.api_types[0]];
    for (const fixture of catalog.error_fixtures[provider.provider_driver]) {
      assert.equal(
        (await fetch(`${baseUrl}/__mock/select`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            provider_driver: provider.provider_driver,
            contract_id: primary.id,
            scenario: fixture.scenario,
          }),
        })).status,
        200,
      );
      const providerRequest = t15ProviderRequest(baseUrl, primary, model);
      assert.equal(
        (await fetch(providerRequest.url, providerRequest.init)).status,
        fixture.status,
        `${provider.provider_driver}/${fixture.scenario}`,
      );
    }
    for (
      const contract of provider.contracts.filter((candidate) =>
        candidate.stream_protocol
      )
    ) {
      assert.equal(
        (await fetch(`${baseUrl}/__mock/select`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            provider_driver: provider.provider_driver,
            contract_id: contract.id,
            scenario: "stream_success",
          }),
        })).status,
        200,
      );
      const providerRequest = t15ProviderRequest(
        baseUrl,
        contract,
        provider.test_model_ids[contract.api_types[0]],
        { stream: true },
      );
      const response = await fetch(providerRequest.url, providerRequest.init);
      assert.equal(
        response.status,
        200,
        `${provider.provider_driver}/${contract.id} stream`,
      );
      assert.match(
        response.headers.get("content-type") ?? "",
        /^text\/event-stream/,
      );
      const streamBody = await response.text();
      assert.match(streamBody, /BUCKYOS-AICC-4827/);
      if (contract.stream_protocol === "gemini_interactions") {
        assert.deepEqual(
          streamBody.split("\n").filter((line) => line.startsWith("event: ")),
          [
            "event: interaction.created",
            "event: interaction.status_update",
            "event: step.start",
            "event: step.delta",
            "event: step.stop",
            "event: interaction.completed",
            "event: done",
          ],
        );
        assert.equal(streamBody.includes("content.delta"), false);
        assert.match(streamBody, /data: \[DONE\]/);
      }
      if (contract.stream_protocol === "openai_responses") {
        for (
          const event of [
            "response.output_item.added",
            "response.content_part.added",
            "response.output_text.done",
            "response.output_item.done",
          ]
        ) {
          assert.match(
            streamBody,
            new RegExp(`event: ${event.replaceAll(".", "\\.")}`),
          );
        }
      }
      assert.equal(
        (await fetch(`${baseUrl}/__mock/select`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            provider_driver: provider.provider_driver,
            contract_id: contract.id,
            scenario: "stream_interrupted",
          }),
        })).status,
        200,
      );
      const interruptedRequest = t15ProviderRequest(
        baseUrl,
        contract,
        provider.test_model_ids[contract.api_types[0]],
        { stream: true },
      );
      const interrupted = await fetch(
        interruptedRequest.url,
        interruptedRequest.init,
      );
      assert.equal(
        interrupted.status,
        200,
        `${provider.provider_driver}/${contract.id} interrupted stream`,
      );
      const interruptedBody = await interrupted.text();
      const terminalMarker = contract.stream_protocol === "openai_responses"
        ? "response.completed"
        : contract.stream_protocol === "claude_messages"
        ? "message_stop"
        : contract.stream_protocol === "gemini_interactions"
        ? "interaction.completed"
        : "[DONE]";
      assert.equal(
        interruptedBody.includes(terminalMarker),
        false,
        `${contract.id} interrupted terminal marker`,
      );
    }
  }
});

test("T1.5 async lifecycle validates and captures official poll/result wire", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(catalog, "fal", "fal.esrgan.queue-v1");
  assert.deepEqual(
    validateProviderAuxiliaryRequest(contract, {
      method: "GET",
      pathname: "/fal-ai/esrgan/requests/fal_mock_1/status",
      query: new URLSearchParams(),
      headers: new Headers({ authorization: "Key test-key" }),
    }).errors,
    [],
  );
  assert.match(
    validateProviderAuxiliaryRequest(contract, {
      method: "GET",
      pathname: "/fal-ai/esrgan/requests/fal_mock_1/status",
      query: new URLSearchParams(),
      headers: new Headers(),
    }).errors.join(";"),
    /authentication/,
  );
  const rembg = protocolContract(
    catalog,
    "fal",
    "fal.imageutils-rembg.queue-v1",
  );
  assert.deepEqual(
    validateProviderAuxiliaryRequest(rembg, {
      method: "GET",
      pathname: "/fal-ai/imageutils/requests/fal_mock_1/status",
      query: new URLSearchParams(),
      headers: new Headers({ authorization: "Key test-key" }),
    }).errors,
    [],
  );

  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) => void handler(request, response));
  await new Promise<void>((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() => new Promise<void>((resolvePromise, reject) => server.close((error) => error ? reject(error) : resolvePromise())));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;
  const headers = { authorization: "Key test-key" };
  for (
    const falContract of catalog.providers.find((provider) => provider.provider_driver === "fal")!.contracts
  ) {
    assert.equal(
      (await fetch(`${baseUrl}/__mock/select`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          provider_driver: "fal",
          contract_id: falContract.id,
          scenario: "async_success",
        }),
      })).status,
      200,
    );
    const resourceField = falContract.required_body_fields[0];
    const mediaType = resourceField === "audio_url" ? "audio/wav" : resourceField === "video_url" ? "video/mp4" : "image/png";
    const submitted = await fetch(`${baseUrl}${falContract.path}`, {
      method: "POST",
      headers: { ...headers, "content-type": falContract.content_type },
      body: JSON.stringify({
        [resourceField]: `data:${mediaType};base64,dDE1LWZpeHR1cmU=`,
      }),
    });
    assert.equal(submitted.status, 200, falContract.id);
    const links = await submitted.json() as {
      response_url: string;
      status_url: string;
      cancel_url: string;
    };
    assert.equal((await fetch(links.status_url, { headers })).status, 200);
    assert.equal((await fetch(links.response_url, { headers })).status, 200);
    assert.equal(
      (await fetch(links.cancel_url, { method: "PUT", headers })).status,
      202,
    );
    const canonicalResult = falContract.async_steps?.find((step) => step.name === "result" && !step.path.endsWith("/response"));
    assert.ok(canonicalResult);
    assert.equal(
      (await fetch(
        `${baseUrl}${canonicalResult.path.replace("{request_id}", "fal_mock_1")}`,
        { headers },
      )).status,
      200,
    );
  }
  const audit = await (await fetch(`${baseUrl}/__mock/requests`)).json() as {
    requests: Array<{ async_step?: string; validation_errors: string[] }>;
  };
  assert.ok(
    audit.requests.every((request) => request.validation_errors.length === 0),
  );
});

test("computer Mock enforces screenshot correlation and background Mock forbids synchronous submits", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(catalog,"sn-ai-provider","sn.openai-responses.computer.v1");
  const handler = createT15MockHandler(catalog);
  const server = createServer((request,response) => void handler(request,response));
  await new Promise<void>((resolvePromise) => server.listen(0,"127.0.0.1",resolvePromise));
  context.after(() => new Promise<void>((resolvePromise,reject) => server.close((error) => error ? reject(error) : resolvePromise())));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;
  await fetch(`${baseUrl}/__mock/select`,{method:"POST",headers:{"content-type":"application/json"},
    body:JSON.stringify({provider_driver:"sn-ai-provider",contract_id:contract.id,api_type:"agent.computer_use",scenario:"success"})});
  const first = t15ProviderRequest(baseUrl,contract,"gpt-6-sol");
  const response = await (await fetch(first.url,first.init)).json() as {id:string;output:Array<{call_id:string;actions:Array<{type:string}>}>};
  assert.equal(response.output[0].actions[0].type,"screenshot");
  const body = JSON.parse(first.init.body as string);
  const follow = {...body,previous_response_id:response.id,input:[{type:"computer_call_output",call_id:"wrong",
    output:{type:"computer_screenshot",image_url:body.input[0].content[1].image_url,detail:"original"}}]};
  assert.equal((await fetch(first.url,{...first.init,body:JSON.stringify(follow)})).status,400);
  follow.input[0].call_id = response.output[0].call_id;
  const final = await fetch(first.url,{...first.init,body:JSON.stringify(follow)});
  assert.equal(final.status,200);
  assert.equal((await final.json()).output[0].actions[0].type,"click");
  const background = protocolContract(catalog,"sn-ai-provider","sn.openai-responses.background.v1");
  const request = t15ProviderRequest(baseUrl,background,"gpt-6-sol");
  const fields = JSON.parse(request.init.body as string);
  fields.background = false;
  assert.ok(validateProviderRequest(background,{method:"POST",pathname:background.path,query:new URLSearchParams(),
    headers:new Headers(request.init.headers),body:fields}).some((error) => error.includes("background")));
});

test("T1.5 Provider mock completes every declared async lifecycle", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) =>
    void handler(request, response)
  );
  await new Promise<void>((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolvePromise);
  });
  context.after(() =>
    new Promise<void>((resolvePromise, reject) =>
      server.close((error) => error ? reject(error) : resolvePromise())
    )
  );
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;
  const asyncContracts = catalog.providers.flatMap((provider) =>
    provider.contracts
      .filter((contract) => contract.async_protocol)
      .map((contract) => ({ provider, contract }))
  );
  // `t15_mock_provider.ts` still answers `google_lro`, but no shipped contract
  // declares it any more: the Veo 3.1 previews were shut down on 2026-10-22 and
  // Gemini Omni routes video through `interactions.create`. The predictLongRunning
  // path keeps its Rust coverage through `video::test_support::channel_contract`.
  assert.deepEqual(
    new Set(asyncContracts.map(({ contract }) => contract.async_protocol)),
    new Set([
      "openai_responses",
      "openai_video",
      "fal_queue",
      "minimax_video_v2",
      "openrouter_video",
      "glm_video",
      "doubao_video",
      "doubao_asr",
      "qwen_media",
    ]),
  );

  for (const { provider, contract } of asyncContracts) {
    assert.equal(
      (await fetch(`${baseUrl}/__mock/select`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          provider_driver: provider.provider_driver,
          contract_id: contract.id,
          api_type: contract.api_types[0],
          scenario: "async_success",
        }),
      })).status,
      200,
    );
    const submit = t15ProviderRequest(
      baseUrl,
      contract,
      provider.test_model_ids[contract.api_types[0]],
    );
    const submitted = await fetch(submit.url, submit.init);
    assert.equal(submitted.status, 200, `${contract.id} submit`);
    if (contract.async_protocol === "openai_video") {
      const job = await submitted.json() as {created_at: number};
      assert.ok(Math.abs(job.created_at - Date.now() / 1000) < 60,
        `${contract.id} must create a fresh video artifact with an unexpired native ID`);
    }
    for (const step of contract.async_steps ?? []) {
      let path = step.path
        .replaceAll("{request_id}", "fal_mock_1")
        .replaceAll(
          "{operation_id}",
          contract.async_protocol === "google_lro"
            ? "gemini_mock_1"
            : contract.async_protocol === "gemini_interactions"
            ? "interaction_background_mock_1"
            : contract.async_protocol === "glm_video" ||
                contract.async_protocol === "doubao_video"
            ? "glm_video_mock_1"
            : contract.async_protocol === "openrouter_video"
            ? String(contract.success_fixture?.id)
            : encodeURIComponent(String(contract.success_fixture?.id ?? "video_mock_1")),
        );
      const url = new URL(`${baseUrl}${path}`);
      for (const field of step.required_query_fields ?? []) {
        url.searchParams.set(
          field,
          field === "task_id" ? "minimax_video_mock_1" : field === "index" ? "0" : "minimax_file_mock_1",
        );
      }
      const headers = new Headers();
      if (contract.auth.kind === "header") {
        headers.set(contract.auth.name, `${contract.auth.prefix}t15-secret`);
      } else {url.searchParams.set(
          contract.auth.name,
          `${contract.auth.prefix}t15-secret`,
        );}
      const response = await fetch(url, { method: step.http_method, headers });
      assert.ok(
        [200, 202].includes(response.status),
        `${contract.id}/${step.name}: ${response.status} ${await response
          .clone().text()}`,
      );
      if (
        step.name !== "result" ||
        !response.headers.get("content-type")?.startsWith("application/json")
      ) continue;
      const result = await response.json() as Record<string, unknown>;
      const serialized = JSON.stringify(result);
      assert.equal(
        serialized.includes("http://mock"),
        false,
        `${contract.id} leaked placeholder artifact authority`,
      );
      const artifactUrl = serialized.match(
        /http:\/\/127\.0\.0\.1:\d+\/artifacts\/[^"\\]+/,
      )?.[0];
      if (artifactUrl) {
        const artifactResponse = await fetch(artifactUrl);
        assert.equal(
          artifactResponse.status,
          200,
          `${contract.id} artifact ${artifactUrl}: ${await artifactResponse
            .clone().text()}`,
        );
      }
    }
    const audit = await (await fetch(`${baseUrl}/__mock/requests`)).json() as {
      requests: Array<{ async_step?: string; validation_errors: string[] }>;
    };
    assert.ok(
      audit.requests.every((request) => request.validation_errors.length === 0),
      contract.id,
    );
    assert.deepEqual(
      new Set(
        audit.requests.map((request) => request.async_step).filter(Boolean),
      ),
      new Set((contract.async_steps ?? []).map((step) => step.name)),
      `${contract.id} lifecycle audit`,
    );
  }
});

test("T1.5 manifest owns Provider normal, streaming, async, error, and variant cells", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const manifest = validateCaseManifest(buildT15Manifest(catalog, [{
    provider_driver: "openai",
    contract_id: "openai.responses.v1",
    api_type: "llm",
    model: {
      exact_model: "gpt-5.4:reasoning-high@t15-openai",
      provider_model_id: "gpt-5.4:reasoning-high",
      provider_actual_model_id: "gpt-5.4",
      provider_options: { reasoning: { effort: "high" } },
      api_types: ["llm"],
      logical_mounts: [],
    },
  }]));
  assert.ok(manifest.some((item) => item.mock_scenario === "stream_success"));
  assert.ok(
    manifest.filter((item) =>
      item.mock_scenario === "stream_success" ||
      item.mock_scenario === "stream_interrupted"
    ).every((item) => item.execution_mode === "stream"),
  );
  assert.ok(
    manifest.filter((item) =>
      item.mock_scenario !== "stream_success" &&
      item.mock_scenario !== "stream_interrupted"
    ).every((item) => item.execution_mode === "immediate"),
  );
  assert.ok(manifest.some((item) => item.mock_scenario === "async_success"));
  assert.ok(manifest.some((item) => item.mock_scenario === "async_failed"));
  assert.ok(manifest.some((item) => item.mock_scenario === "async_cancel"));
  assert.ok(
    manifest.some((item) =>
      item.case_id === "t1.5.openai.openai.responses.v1.llm.history"
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.case_id === "t1.5.openai.openai.responses.v1.llm.tool-history"
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.case_id ===
        "t1.5.openrouter.openrouter.responses.v1.llm.tool-history"
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.case_id ===
        "t1.5.claude.anthropic.messages.2023-06-01.llm.tool-history"
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.case_id ===
        "t1.5.google-gemini.gemini.interactions.v1beta.llm.tool-history"
    ),
  );
  const qwenVideoInput = manifest.find((item) =>
    item.case_id === "t1.5.qwen.qwen.responses.compatible-v1.llm.video-input"
  );
  assert.equal(qwenVideoInput?.model_selector?.value, "qwen3.8-omni-flash");
  assert.ok(qwenVideoInput?.tags.includes("video_input"));
  const qwenInlineArtifact = manifest.find((item) =>
    item.case_id ===
      "t1.5.qwen.qwen.responses.compatible-v1.llm.inline-artifact-provider-state"
  );
  assert.equal(qwenInlineArtifact?.mock_scenario, "inline_artifact_success");
  assert.ok(qwenInlineArtifact?.tags.includes("task_result_artifact"));
  assert.ok(
    qwenInlineArtifact?.tags.includes("inline_artifact_provider_state"),
  );
  const qwenAggregatedChat = manifest.find((item) =>
    item.case_id ===
      "t1.5.qwen.qwen.chat-completions.compatible-v1.llm.success"
  );
  assert.equal(qwenAggregatedChat?.model_selector?.value, "deepseek-v4-flash");
  assert.equal(qwenAggregatedChat?.method, "chat.completions.create");
  for (
    const caseId of [
      "t1.5.openai.openai.responses.v1.llm.native-history",
      "t1.5.openrouter.openrouter.responses.v1.llm.native-history",
      "t1.5.claude.anthropic.messages.2023-06-01.llm.structured-output",
    ]
  ) {
    assert.ok(manifest.some((item) => item.case_id === caseId), caseId);
  }
  const switchCases = manifest.filter((item) =>
    item.tags.includes("provider_switch_matrix")
  );
  assert.ok(
    switchCases.some((item) =>
      item.switch_source_provider_driver === "openai" &&
      item.provider_driver === "google-gemini"
    ),
  );
  assert.ok(
    switchCases.some((item) =>
      item.switch_source_provider_driver === "google-gemini" &&
      item.provider_driver === "claude"
    ),
  );
  assert.ok(
    switchCases.some((item) =>
      item.switch_source_provider_driver === "claude" &&
      item.provider_driver === "openrouter"
    ),
  );
  assert.ok(
    switchCases.every((item) =>
      item.session === "shared-provider-switch" &&
      item.api_type === "llm" &&
      item.switch_source_provider_driver !== item.provider_driver
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.tags.includes("task_result_artifact") &&
      item.provider_driver === "openai"
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.tags.includes("task_result_artifact") &&
      item.provider_driver === "google-gemini"
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.tags.includes("task_result_artifact") &&
      item.provider_driver === "fal"
    ),
  );
  assert.ok(
    manifest.some((item) =>
      item.expected_error_class === "provider_protocol_failed"
    ),
  );
  assert.ok(
    manifest.filter((item) => item.tags.includes("official_error"))
      .every((item) =>
        typeof item.expected_retriable === "boolean" &&
        !("expected_retryable" in item)
      ),
  );
  assert.ok(manifest.some((item) => item.tags.includes("variant")));
  assert.ok(
    manifest.every((item) =>
      item.layer === "T1.5" && item.semantic_rubric.length === 0
    ),
  );
  assert.ok(
    buildStaticManifest().every((item) =>
      !item.case_id.startsWith("t1.protocol.")
    ),
  );
});

test("T1.5 Qwen Responses mock enforces the official video input shape", () => {
  assert.deepEqual(qwenResponsesVideoErrors({
    input: [{
      role: "user",
      content: [{
        type: "input_video",
        video_url: "https://example.test/media?id=4827",
      }],
    }],
    }),
    [],
  );
  assert.match(
    qwenResponsesVideoErrors({
      input: [{
        role: "user",
        content: [{
          type: "input_file",
          filename: "video.mp4",
          file_url: "https://example.test/video.mp4",
        }],
      }],
    }).join("; "),
    /must use input_video/,
  );
});

test("T1.5 variants are independently derived from official expectations", async () => {
  const catalog = structuredClone(await loadProviderProtocolCatalog());
  const provider = catalog.providers.find((candidate) =>
    candidate.provider_driver === "openai"
  );
  assert.ok(provider);
  provider.official_variant_rules = [{
    model_ids: ["gpt-5.5"],
    variants: {
      "reasoning-none": { reasoning: { effort: "none" } },
      "reasoning-low": { reasoning: { effort: "low" } },
      "reasoning-medium": { reasoning: { effort: "medium" } },
      "reasoning-high": { reasoning: { effort: "high" } },
      "reasoning-xhigh": { reasoning: { effort: "xhigh" } },
    },
  }];
  const inventory: ProviderInventory = {
    provider_instance_name: "openai-t15",
    provider_driver: "openai",
    models: [
      {
        exact_model: "gpt-5.5@openai-t15",
        provider_model_id: "gpt-5.5",
        api_types: ["llm"],
        logical_mounts: [],
      },
      ...["none", "low", "medium", "high", "xhigh"].map((effort) => ({
        exact_model: `gpt-5.5:reasoning-${effort}@openai-t15`,
        provider_model_id: `gpt-5.5:reasoning-${effort}`,
        provider_actual_model_id: "gpt-5.5",
        provider_options: { reasoning: { effort } },
        api_types: ["llm"],
        logical_mounts: [],
      })),
    ],
  };
  const cells = variantCells(catalog, inventory);
  assert.equal(cells.length, 5);
  assert.deepEqual(
    cells.find((cell) =>
      cell.model.provider_model_id.endsWith("reasoning-high")
    )?.expected_provider_options,
    { reasoning: { effort: "high" } },
  );
  assert.throws(
    () =>
      variantCells(catalog, {
        ...inventory,
        models: inventory.models.slice(0, -1),
      }),
    /missing official metadata variant gpt-5\.5:reasoning-xhigh/,
  );
  assert.throws(
    () =>
      variantCells(catalog, {
        ...inventory,
        models: [...inventory.models, {
          exact_model: "gpt-5.5:reasoning-max@openai-t15",
          provider_model_id: "gpt-5.5:reasoning-max",
          provider_actual_model_id: "gpt-5.5",
          provider_options: { reasoning: { effort: "max" } },
          api_types: ["llm"],
          logical_mounts: [],
        }],
      }),
    /undocumented metadata variant gpt-5\.5:reasoning-max/,
  );
  assert.throws(
    () => variantCells(catalog, { ...inventory, models: [] }),
    /missing official base model/,
  );
});

test("SN OCR variants select synchronous or background contracts by documented model scope", async () => {
  const catalog = structuredClone(await loadProviderProtocolCatalog());
  const provider = catalog.providers.find((item) => item.provider_driver === "sn-ai-provider")!;
  const selected = ["gpt-6-sol","kimi-k3","qwen3.7-plus"];
  provider.official_variant_rules = provider.official_variant_rules!.map((rule) => ({...rule,
    model_ids:rule.model_ids.filter((model) => selected.includes(model))})).filter((rule) => rule.model_ids.length);
  const models = provider.official_variant_rules.flatMap((rule) => rule.model_ids.flatMap((model) => [
    {exact_model:`${model}@sn-test`,provider_model_id:model,api_types:["vision.ocr"],logical_mounts:[]},
    ...Object.keys(rule.variants).map((variant) => ({exact_model:`${model}:${variant}@sn-test`,
      provider_model_id:`${model}:${variant}`,api_types:["vision.ocr"],logical_mounts:[]}))]));
  const cells = variantCells(catalog,{provider_driver:"sn-ai-provider",provider_instance_name:"sn-test",models});
  assert.ok(cells.length > 0);
  for (const cell of cells) {
    assert.equal(cell.contract_id,cell.model.provider_model_id.startsWith("gpt-")
      ? "sn.openai-responses.background.v1" : "sn.openai-responses.v1");
  }
  const requests = [{body:{model:"gpt-6-sol",reasoning:{effort:"low"}}},{body:null},{body:null}];
  assert.deepEqual(variantWireDiagnostics("gpt-6-sol",{reasoning:{effort:"low"}},requests),[]);
  assert.ok(variantWireDiagnostics("gpt-6-sol",{reasoning:{effort:"high"}},requests).some((error) => error.includes("reasoning")));
  assert.ok(variantWireDiagnostics("other",{},requests).some((error) => error.includes("model")));
});

test("T1.5 aggregate variants use their documented wire contract", async () => {
  const catalog = structuredClone(await loadProviderProtocolCatalog());
  const provider = catalog.providers.find((candidate) =>
    candidate.provider_driver === "qwen"
  );
  assert.ok(provider);
  provider.official_variant_rules = [{
    model_ids: ["vanchin/deepseek-v4-pro"],
    variants: {
      "reasoning-none": { enable_thinking: false },
    },
  }];
  const cells = variantCells(catalog, {
    provider_instance_name: "qwen-t15",
    provider_driver: "qwen",
    models: [{
      exact_model: "vanchin/deepseek-v4-pro@qwen-t15",
      provider_model_id: "vanchin/deepseek-v4-pro",
      api_types: ["llm"],
      logical_mounts: [],
    }, {
      exact_model: "vanchin/deepseek-v4-pro:reasoning-none@qwen-t15",
      provider_model_id: "vanchin/deepseek-v4-pro:reasoning-none",
      provider_actual_model_id: "vanchin/deepseek-v4-pro",
      provider_options: { enable_thinking: false },
      api_types: ["llm"],
      logical_mounts: [],
    }],
  });
  assert.equal(cells[0]?.contract_id, "qwen.chat-completions.compatible-v1");
});

test("T1.5 exact model selectors rebind to a recreated Provider instance", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const testCase = buildT15Manifest(catalog).find((candidate) =>
    candidate.provider_driver === "openai" &&
    candidate.api_type === "llm"
  );
  assert.ok(testCase);
  testCase.model_selector = {
    kind: "exact",
    value: "gpt-5.6:reasoning-high@openai-old",
  };
  assert.equal(
    exactModel(catalog, testCase, {
      provider_instance_name: "openai-new",
      provider_driver: "openai",
      models: [{
        exact_model: "gpt-5.6:reasoning-high@openai-new",
        provider_model_id: "gpt-5.6:reasoning-high",
        provider_actual_model_id: "gpt-5.6",
        api_types: ["llm"],
        logical_mounts: [],
      }],
    }),
    "gpt-5.6:reasoning-high@openai-new",
  );
});

test("T1.5 typed request fixtures use current provider-neutral methods without legacy envelopes", () => {
  const params = buildT15TypedParams("llm", "gpt-5.4@t15-openai", "run");
  assert.equal(params.exact_model, "gpt-5.4@t15-openai");
  assert.equal(params.execution_mode, "immediate");
  assert.ok(Array.isArray(params.messages));
  assert.equal("model" in params, false);
  assert.equal("payload" in params, false);
  assert.equal("stream" in params, false);

  const streamParams = buildT15TypedParams(
    "llm",
    "gpt-5.4@t15-openai",
    "run",
    "stream",
  );
  assert.equal(streamParams.execution_mode, "stream");
  assert.equal("stream" in streamParams, false);

  const decodedMessage = {
    role: "assistant",
    content: [{ type: "text", text: "decoded" }],
  };
  const nativeHistory = buildT15TypedParams(
    "llm",
    "gpt-5.4@t15-openai",
    "run",
    "immediate",
    "openai.responses.v1.native-history",
    { historyMessage: decodedMessage },
  );
  assert.equal((nativeHistory.messages as unknown[])[1], decodedMessage);
  const reasoningHistory = buildT15TypedParams(
    "llm",
    "openai/gpt-5.4@t15-openrouter",
    "run",
    "immediate",
    "openrouter.responses.v1.native-history",
    { historyMessage: decodedMessage },
  );
  assert.equal((reasoningHistory.messages as unknown[])[1], decodedMessage);
});

test("T1.5 success mapping requires canonical output, usage, and async attribution", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const llm = protocolContract(catalog, "openai", "openai.responses.v1");
  assert.doesNotThrow(() =>
    assertT15ResponseMapping("llm", {
      status: "succeeded",
      message: { role: "assistant", content: [{ type: "text", text: "ok" }] },
      usage: { input_tokens: 1, output_tokens: 1 },
    }, llm)
  );
  assert.throws(() =>
    assertT15ResponseMapping("llm", {
      status: "succeeded",
      usage: { input_tokens: 1 },
    }, llm), /missing mapped field message/);
  const video = protocolContract(catalog, "openai", "openai.videos.v1");
  assert.throws(() =>
    assertT15ResponseMapping("video.generate", {
      status: "succeeded",
      videos: [{ resource: { kind: "named_object", obj_id: "chunk:video" }, provider_metadata: {} }],
    }, video), /operation attribution/);
});

test("T2 excludes independently callable metadata variants", async () => {
  const inventories: ProviderInventory[] = [{
    provider_instance_name: "openai-main",
    provider_driver: "openai",
    models: [
      {
        exact_model: "gpt-5.4@openai-main",
        provider_model_id: "gpt-5.4",
        api_types: [
          "llm",
          "vision.ocr",
          "vision.caption",
          "image.txt2img",
          "image.img2img",
        ],
        logical_mounts: [],
      },
      {
        exact_model: "gpt-5.4:reasoning-high@openai-main",
        provider_model_id: "gpt-5.4:reasoning-high",
        provider_actual_model_id: "gpt-5.4",
        api_types: ["llm"],
        logical_mounts: [],
      },
    ],
  }];
  const cells = buildProviderMatrix({
    baseline: await baseline(),
    ...matrixInputs(inventories),
  });
  assert.ok(cells.length > 0);
  assert.ok(cells.every((cell) => !cell.provider_model_id.includes(":")));
});

test("report secret checks catch escaped and embedded keys while preserving case IDs", () => {
  for (const prefix of ["", "\n", "\t", "\\n", "\\t", "error_", "error-"]) {
    const report = { error: `${prefix}sk-proj-example123456789` };
    assert.throws(() => assertNoSecrets(report), /sensitive data/);
    assert.doesNotThrow(() => assertNoSecrets(redact(report)));
    assert.ok(!JSON.stringify(redact(report)).includes("sk-proj-"));
  }
  const report = { case_id: "t1.5.sn.image.inpaint.task-result-artifact" };
  assert.deepEqual(redact(report), report);
  assert.doesNotThrow(() => assertNoSecrets(report));
  assert.throws(() => assertNoSecrets({error: "sk-task-result-artifact"}), /sensitive data/);
});

test("report redaction removes secrets and totals statuses", () => {
  const safe = redact({
    api_key: "sk-secret-value-1234567890",
    nested: { authorization: "Bearer abc.def.ghi" },
    case_id: "t1.5.sn.image.inpaint.task-result-artifact",
  });
  assert.deepEqual(safe, {
    api_key: "[REDACTED]",
    nested: { authorization: "[REDACTED]" },
    case_id: "t1.5.sn.image.inpaint.task-result-artifact",
  });
  assert.doesNotThrow(() => assertNoSecrets(safe));
  const base = {
    run_id: "run",
    layer: "T1" as const,
    method: "chat.completions.create",
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  };
  const totals = caseTotals([
    { ...base, case_id: "passed", status: "passed" },
    { ...base, case_id: "restricted", status: "provider_restricted" },
  ]);
  assert.equal(totals.passed, 1);
  assert.equal(totals.provider_restricted, 1);
  assert.equal(totals.failed, 0);
  assert.equal(totals.skipped, 0);
  assert.equal(
    isProviderRestricted(new Error("request not allowed for this model")),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error("This model models/gemini-2.5-flash-lite is no longer available to new users."),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error("Request blocked for an unspecified policy reason. Please modify your input and retry."),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(new Error("provider request failed")),
    false,
  );
  assert.equal(
    isProviderRestricted(
      new Error(
        "OpenAI UnsupportedModel: model does not support the agent plan feature",
      ),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error("The requested model does not support the agent plan feature"),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error(
        "OpenAI ModelNotOpen: Your account has not activated the model example",
      ),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error(
        "OpenAI AccessDenied: you do not have access to the requested resource",
      ),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error(
        "OpenAI InvalidEndpointOrModel.NotFound: model does not exist or you do not have access to it",
      ),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(new Error("OpenAI InvalidEndpointOrModel.NotFound")),
    false,
  );
  assert.equal(
    isProviderRestricted(
      new Error("OpenAI PERMISSION_DENIED: Access to model denied. Please make sure you are eligible for using the model."),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error("Doubao TTS Authentication: Invalid X-Api-Key"),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error("Not found the model kimi-k3 or Permission denied"),
    ),
    true,
  );
  assert.equal(
    isProviderRestricted(
      new Error(
        "OpenAI AccountOverdueError: The request failed because your account has an overdue balance",
      ),
    ),
    true,
  );
});

test("report schema rejects version drift and duplicate case ids", () => {
  const caseReport = {
    run_id: "run-1",
    case_id: "t1.schema",
    layer: "T1",
    status: "passed",
    method: "route.resolve",
    outbound_message_ids: [],
    artifact_ids: [],
    attempts: [],
  };
  const report = {
    schema_version: ACCEPTANCE_REPORT_SCHEMA_VERSION,
    run_id: "run-1",
    started_at: "2026-09-02T00:00:00.000Z",
    finished_at: "2026-09-02T00:00:01.000Z",
    commit: "test-commit",
    baseline_revision: "test-baseline",
    allow_real_model_calls: false,
    planned_real_calls: 0,
    actual_real_calls: 0,
    estimated_cost_usd: 0,
    actual_cost_usd: 0,
    raw_cost_usd: 0,
    credit_applied_usd: 0,
    finance: buildFinancialReport({
      entries: [],
      budgetUsd: 0,
      plannedMaxCalls: 0,
      plannedMaxCostUsd: 0,
    }),
    cases: [caseReport],
    product_defects: [],
    cleanup: { status: "passed", details: [] },
    protocol_evidence_revision: "official-provider-protocols-test",
    official_evidence_checked_at: "2026-09-02",
    providers: ["openai"],
    limits: {
      global_concurrency: 1,
      provider_concurrency: 1,
      provider_min_interval_ms: 50,
    },
  };
  assert.doesNotThrow(() => validateAcceptanceReport(report));
  assert.throws(
    () => validateAcceptanceReport({ ...report, schema_version: 2 }),
    /unsupported acceptance report schema_version/,
  );
  assert.throws(
    () =>
      validateAcceptanceReport({ ...report, cases: [caseReport, caseReport] }),
    /duplicate report case_id/,
  );
  assert.throws(
    () =>
      validateAcceptanceReport({
        ...report,
        limits: { ...report.limits, provider_concurrency: -1 },
      }),
    /limits.provider_concurrency/,
  );
});

test("named artifact validation reads and verifies ZIP entries", async () => {
  let captured: Uint8Array | undefined;
  const bytes = new Uint8Array(
    await readFile(
      join(here, "../../jarvis_media_dv/assets/archive_mixed.zip"),
    ),
  );
  const audit = await validateNamedArtifact({
    openReader: async () => ({
      totalSize: bytes.length,
      body: new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(bytes);
          controller.close();
        },
      }),
    }),
  }, { obj_id: "mix256:test", label: "application/zip",capture:async (value,audit) => {
    assert.equal(audit.size,value.length);
    captured = new Uint8Array(value);
  } });
  assert.deepEqual(captured,bytes);
  assert.equal(audit.size, bytes.length);
  assert.match(audit.sha256, /^[0-9a-f]{64}$/);
  assert.ok((audit.archive_entries?.length ?? 0) > 0);
});

test("legacy DOC and PPT fixtures are genuine OLE Office binaries", async () => {
  for (
    const [name, stream] of [
      ["facts.doc", "WordDocument"],
      ["facts.ppt", "PowerPoint Document"],
    ] as const
  ) {
    const bytes = await readFile(join(here, "../fixtures", name));
    assert.deepEqual([...bytes.subarray(0, 8)], [
      0xd0,
      0xcf,
      0x11,
      0xe0,
      0xa1,
      0xb1,
      0x1a,
      0xe1,
    ]);
    assert.ok(
      bytes.includes(Buffer.from(stream, "utf16le")),
      `${name} is missing ${stream} OLE stream`,
    );
  }
  assert.ok(
    (await readFile(join(here, "../fixtures/facts.doc"))).includes(
      "I am a test document",
    ),
  );
  assert.ok(
    (await readFile(join(here, "../fixtures/facts.ppt"))).includes(
      "AICC-FIXTURE-7319",
    ),
  );
});

test("artifact validation records media metadata", async () => {
  const png = new Uint8Array(
    await readFile(join(here, "../fixtures/mask.png")),
  );
  const pngAudit = await validateArtifactBytes(png, {
    id: "inline",
    label: "image/png",
  });
  assert.equal(typeof pngAudit.metadata?.width, "number");
  assert.equal(typeof pngAudit.metadata?.height, "number");
  const transparent = new Uint8Array(
    await readFile(join(here, "../fixtures/transparent.png")),
  );
  const transparentAudit = await validateArtifactBytes(transparent, {
    id: "inline",
    label: "image/png",
  });
  assert.equal(transparentAudit.metadata?.alpha_min, 0);
  assert.equal(transparentAudit.metadata?.alpha_max, 255);
  assert.equal(transparentAudit.metadata?.transparent_pixels, 1);
  assert.equal(transparentAudit.metadata?.opaque_pixels, 1);
  assert.equal(transparentAudit.metadata?.transparent_ratio, 0.5);
  assert.equal(transparentAudit.metadata?.opaque_ratio, 0.5);
  assert.doesNotThrow(() =>
    assertBackgroundRemovalTransparency([transparentAudit])
  );
  assert.throws(() =>
    assertBackgroundRemovalTransparency([{
      ...transparentAudit,
      metadata: {
        format: "png",
        width: 100,
        height: 100,
        transparent_pixels: 1,
        opaque_pixels: 9999,
        transparent_ratio: 0.0001,
        opaque_ratio: 0.9999,
      },
    }])
  );
  const wav = new Uint8Array(
    await readFile(join(here, "../../jarvis_media_dv/assets/audio_speech.wav")),
  );
  const wavAudit = await validateArtifactBytes(wav, {
    id: "inline",
    label: "audio/wav",
  });
  assert.equal(typeof wavAudit.metadata?.sample_rate_hz, "number");
  assert.ok(Number(wavAudit.metadata?.duration_seconds) > 0);
});

test("TypeSafe official mixed fixture is strict and decision results preserve probabilities", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(
    catalog,
    "typesafe",
    "typesafe.systemone.v1",
  );
  const validate = (body: unknown) =>
    validateProviderRequest(contract, {
      method: "POST",
      pathname: "/v1/systemone",
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        authorization: "Bearer test-key",
      }),
      body,
    });
  assert.deepEqual(validate(decisionFixture.wire_request), []);
  const bad = structuredClone(decisionFixture.wire_request) as any;
  bad.questions.marker.extra = true;
  assert.ok(validate(bad).length > 0);
  bad.questions.marker = { type: "boolean", instructions: "Test" };
  assert.ok(validate(bad).length > 0);
  const result = {
    answers: [
      {
        id: "marker",
        type: "choice",
        selected: "present",
        probabilities: { present: 0.95, absent: 0.05 },
        confidence: 0.85,
      },
      {
        id: "priority",
        type: "score",
        score: 1.05,
        levels: ["Routine", "Urgent", "Critical"],
        probabilities: { "0": 0, "1": 0.95, "2": 0.05 },
      },
      { id: "contains", type: "boolean", probability_true: 0.98 },
    ],
  };
  assert.doesNotThrow(() => assertDecisionResult(result));
  assert.throws(() =>
    assertDecisionResult({ answers: result.answers.slice(1) })
  );
  result.answers[0].probabilities!.present = 0.1;
  assert.throws(() => assertDecisionResult(result));
});

test("Flash 1214 has three T2 cells per channel regardless of aliases and presets", async () => {
  const providerBaseline = await baseline();
  const flash = "deepseek-flash";
  const dated = "deepseek/deepseek-v4.1-flash-1214";
  const pro = "deepseek-v4-pro";
  const inventory = (driver: string, ids: string[]) => ({
    provider_instance_name: driver,
    provider_driver: driver,
    models: ids.map((id) => ({
      provider_model_id: id,
      exact_model: `${id}@${driver}`,
      api_types: id === pro ? ["llm"] : ["llm", "vision.ocr", "vision.caption"],
      logical_mounts: [],
    })),
  });
  for (const aliases of [[], ["deepseek-v4-flash", "deepseek-v4-flash-vision-exp"]]) {
    const inventories = [
      inventory("deepseek", [...aliases, flash, pro, `${flash}:reasoning-high`]),
      inventory("openrouter", [dated, `${dated}:batch`, `${dated}:tee`]),
    ];
    const matrix = analyzeProviderMatrix({
      baseline: providerBaseline,
      officialInventories: inventories,
      aiccInventories: [inventory("deepseek", [flash, pro]), inventory("openrouter", [dated])],
    });
    assert.deepEqual(matrix.mismatches, []);
    assert.equal(matrix.cells.length, 7);
    for (const id of [flash, dated]) {
      const cells = matrix.cells.filter((cell) => cell.provider_model_id === id);
      assert.deepEqual(cells.map((cell) => cell.api_type).sort(), ["llm", "vision.caption", "vision.ocr"]);
    }
  }
});

test("TypeSafe official catalog resolves confirmed aliases to one physical decision cell", async () => {
  const providerBaseline = await baseline();
  const profile = providerBaseline.providers.find((item) =>
    item.provider_driver === "typesafe"
  )!;
  const ids = await fetchOfficialModelIds({
    profile,
    token: "test-token",
    timeoutMs: 1000,
    fetcher: async (input, init) => {
      assert.equal(input.toString(), "https://api.typesafe.ai/v1/models");
      assert.equal(
        new Headers(init?.headers).get("authorization"),
        "Bearer test-token",
      );
      return new Response(
        JSON.stringify({
          models: [{ name: "jev-latest" }, { name: "jev-preview" }],
        }),
      );
    },
  });
  assert.deepEqual(ids, ["jev-latest", "jev-preview"]);
  const filtered = filterPhysicalModels({
    baseline: providerBaseline,
    source: "official_catalog",
    inventories: [{
      provider_instance_name: "typesafe-main",
      provider_driver: "typesafe",
      models: ids.map((id) => ({
        provider_model_id: id,
        exact_model: `${id}@typesafe-main`,
        api_types: [],
        logical_mounts: [],
      })),
    }],
  });
  assert.equal(filtered.inventories[0].models.length, 1);
  assert.equal(
    filtered.coverage.find((record) => record.status === "included")
      ?.physical_model_id,
    "jev-1.13.0",
  );
  const matrix = analyzeProviderMatrix({
    baseline: providerBaseline,
    officialInventories: filtered.inventories,
    aiccInventories: [{
      provider_instance_name: "typesafe-main",
      provider_driver: "typesafe",
      models: [{
        provider_model_id: "jev-1.13.0",
        exact_model: "jev-1.13.0@typesafe-main",
        api_types: ["decision"],
        logical_mounts: ["decision"],
      }],
    }],
  });
  assert.deepEqual(matrix.mismatches, []);
  assert.equal(matrix.cells.length, 1);
  assert.equal(matrix.cells[0].method, "decision.evaluate");
});

test("OpenRouter Decisions independently validates alpha wire and preserves the dated response", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(
    catalog,
    "openrouter",
    "openrouter.decisions.alpha",
  );
  const validate = (body: unknown, pathname = "/api/alpha/decisions") =>
    validateProviderRequest(contract, {
      method: "POST",
      pathname,
      query: new URLSearchParams(),
      headers: new Headers({
        "content-type": "application/json",
        authorization: "Bearer test-key",
      }),
      body,
    });
  assert.deepEqual(validate(openrouterDecisionFixture.wire_request), []);
  assert.ok(
    validate(
      openrouterDecisionFixture.wire_request,
      "/api/v1/api/alpha/decisions",
    ).length,
  );
  for (
    const mutate of [
      (body: any) => body.questions.contains.type = "boolean",
      (body: any) => delete body.questions.contains.criteria.false,
      (body: any) => body.questions.priority.criteria = ["only"],
      (body: any) => body.questions.marker.extra = true,
      (body: any) => body.messages = [],
    ]
  ) {
    const body = structuredClone(openrouterDecisionFixture.wire_request);
    mutate(body);
    assert.ok(validate(body).length);
  }
  assert.deepEqual(
    contract.success_fixture,
    openrouterDecisionFixture.wire_response,
  );
  assert.equal(contract.success_fixture.model, "typesafe/jev-1.13-20260917");
  assert.equal((contract.success_fixture.usage as any).cost, 0.000013356);
});

test("OpenRouter complete official catalog checks alias drift and plans one Jev physical call", async () => {
  const providerBaseline = await baseline();
  const profile = providerBaseline.providers.find((p) =>
    p.provider_driver === "openrouter"
  )!;
  const fixture = JSON.parse(
    await readFile(join(here, "fixtures/openrouter-jev-models.json"), "utf8"),
  );
  const fetchIds = (body: unknown) =>
    fetchOfficialModelIds({
      profile,
      token: "test-token",
      timeoutMs: 1000,
      fetcher: async (input, init) => {
        assert.equal(
          new URL(input.toString()).searchParams.get("output_modalities"),
          "all",
        );
        assert.equal(
          new Headers(init?.headers).get("authorization"),
          "Bearer test-token",
        );
        return new Response(JSON.stringify(body));
      },
    });
  const ids = await fetchIds(fixture);
  const inventory = {
    provider_instance_name: "openrouter-default",
    provider_driver: "openrouter",
    models: ids.map((id) => ({
      provider_model_id: id,
      exact_model: `${id}@openrouter-default`,
      api_types: [],
      logical_mounts: [],
    })),
  };
  const filtered = filterPhysicalModels({
    baseline: providerBaseline,
    source: "official_catalog",
    inventories: [inventory],
  });
  assert.equal(filtered.inventories[0].models.length, 1);
  assert.equal(
    filtered.inventories[0].models[0].provider_model_id,
    "typesafe/jev-1.13",
  );
  const matrix = analyzeProviderMatrix({
    baseline: providerBaseline,
    officialInventories: filtered.inventories,
    aiccInventories: [{
      ...inventory,
      models: [{
        provider_model_id: "typesafe/jev-1.13",
        exact_model: "typesafe/jev-1.13@openrouter-default",
        api_types: ["decision"],
        logical_mounts: ["decision"],
      }],
    }],
  });
  assert.deepEqual(matrix.mismatches, []);
  assert.equal(matrix.cells.length, 1);
  assert.equal(matrix.cells[0].method, "decision.evaluate");
  for (
    const change of [
      (body: any) =>
        body.data.find((m: any) => m.id === "~typesafe/jev-latest").alias_target
          .slug = "typesafe/jev-1.14",
      (body: any) =>
        body.data.find((m: any) => m.id === "typesafe/jev-1.13")
          .canonical_slug = "typesafe/jev-1.13-20260918",
      (body: any) =>
        body.data.find((m: any) => m.id === "typesafe/jev-1.13").architecture
          .output_modalities = ["text"],
    ]
  ) {
    const bad = structuredClone(fixture);
    change(bad);
    await assert.rejects(fetchIds(bad), /drift/);
  }
});


test("OpenRouter Gemini speech rejects a provider default that overrides the requested warm voice", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(catalog, "openrouter", "openrouter.audio.speech.v1");
  for (const model of contract.conformance_test_model_ids!["audio.tts"].filter(
    (model) => model.startsWith("google/"),
  )) {
    const request = t15ProviderRequest("https://mock.test", contract, model, {});
    const wire = {
      method: "POST",
      pathname: new URL(request.url).pathname,
      query: new URLSearchParams(),
      headers: new Headers(request.init.headers),
      body: JSON.parse(request.init.body as string),
    };
    wire.headers.set("content-type", "application/json");
    assert.deepEqual(validateProviderRequest(contract, wire), [], model);
    assert.ok(validateProviderRequest(contract, {
      ...wire,
      body: { ...wire.body, voice: "Kore" },
    }).length > 0, `${model} accepted a default voice instead of Sulafat`);
  }
});

test("review media wire regressions reject invalid sizes, duration, missing input, and removed fields", async () => {
  const catalog = await loadProviderProtocolCatalog();
  for (
    const [provider, id, valid, invalid] of [
      ["qwen", "qwen.dashscope.video_synthesis.v1", {
        parameters: { duration: 5, size: "1280*720" },
      }, [
        { parameters: { duration: 5.5 } },
        { parameters: { ratio: "16:9" } },
        { input: {} },
      ]],
      ["qwen", "qwen.dashscope.image_synthesis.v1", {
        parameters: { size: "1024*1024", n: 2 },
      }, [{ parameters: { size: "1024x1024" } }, { input: {} }]],
      ["qwen", "qwen.dashscope.image_generation.v1", {}, [{
        input: { messages: [] },
      }, {
        input: {
          messages: [{ role: "user", content: [{ image: "missing text" }] }],
        },
      }]],
      ["qwen", "qwen.dashscope.image_edit.v1", {}, [
        { input: { messages: [] } },
        {
          input: {
            messages: [{ role: "user", content: [{ text: "missing image" }] }],
          },
        },
      ]],
      ["doubao-agent-plan", "doubao-agent-plan.images.plan-v3", {
        size: "2848x1600",
      }, [{ size: "16:9" }]],
      ["doubao-agent-plan", "doubao-agent-plan.video-tasks.plan-v3", {
        duration: 5,
      }, [{ duration: 5.5 }, { operation: "extend" }, {
        continuation_handle: "opaque",
      }]],
      ["minimax", "minimax.music-generation.v1", { lyrics: "[Verse]\nhello" }, [
        { lyrics: "" },
      ]],
    ] as Array<
      [string, string, Record<string, unknown>, Array<Record<string, unknown>>]
    >
  ) {
    const contract = protocolContract(catalog, provider, id);
    const model = catalog.providers.find((item) =>
      item.provider_driver === provider
    )!.test_model_ids[contract.api_types[0]];
    const request = t15ProviderRequest(
      "https://mock.test",
      contract,
      model,
      valid,
    );
    const wire = {
      method: "POST",
      pathname: new URL(request.url).pathname,
      query: new URLSearchParams(),
      headers: new Headers(request.init.headers),
      body: JSON.parse(request.init.body as string),
    };
    wire.headers.set("content-type", "application/json");
    assert.deepEqual(validateProviderRequest(contract, wire), [], id);
    for (const fields of invalid) {
      assert.ok(
        validateProviderRequest(contract, {
          ...wire,
          body: { ...wire.body, ...fields },
        }).length > 0,
        `${id} accepted ${JSON.stringify(fields)}`,
      );
    }
  }
});

test("SN credentials create an isolated API-key instance and preserve activation providers", () => {
  const original = { providers: [{ provider_instance_name: "sn-activation", provider_profile_id: "sn", auth: { mode: "dynamic_login", login_profile: "device_jwt" }, credentials: { device_token_ref: { runtime_ref: "runtime://device-jwt" } } }] };
  const patched = applyProviderTokens(original, { "sn-ai-provider": "test-key" }, { "sn-ai-provider": "sn-isolated" });
  const providers = patched.providers as Array<Record<string, unknown>>;
  assert.deepEqual(providers[0], original.providers[0]);
  assert.equal(providers[1].provider_profile_id, "sn");
  assert.equal(providers[1].protocol_adapter_id, "sn-openai");
  assert.equal(providers[1].base_url, "https://sn.buckyos.ai/api/v1/ai");
  assert.deepEqual(providers[1].credentials, { api_token: { inline_secret: "test-key" } });
  assert.equal(original.providers.length, 1);
});

test("T1.5 derives TaskMgr artifact regressions for every image conformance model", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const cases = buildT15Manifest(catalog);
  for (const provider of ["sn-ai-provider", "openai"]) {
    for (const model of ["gpt-image-2.5-flare", "gpt-image-2.5-sunburst"]) {
      for (const api of ["image.txt2img", "image.img2img", "image.inpaint"]) {
        const selected = cases.filter((item) => item.provider_driver === provider && item.api_type === api && item.model_selector?.value === model);
        assert.ok(selected.some((item) => item.tags.includes("model_api_conformance") && item.case_id.endsWith(".success")));
        assert.ok(selected.some((item) => item.tags.includes("task_result_artifact")));
      }
    }
  }
});

test("T1.5 image variants retain wire expectations in derived TaskMgr regressions", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const cases = buildT15Manifest(catalog, [{
    provider_driver: "sn-ai-provider", contract_id: "sn.openai-responses.background.v1", api_type: "image.txt2img",
    model: { exact_model: "gpt-6-sol:reasoning-low@mock", provider_model_id: "gpt-6-sol:reasoning-low", api_types: ["image.txt2img"], logical_mounts: [] },
    expected_provider_options: { reasoning: { effort: "low" } },
  }]);
  const source = cases.find((item) => item.tags.includes("variant") && !item.tags.includes("task_result_artifact"))!;
  const derived = cases.find((item) => item.case_id === `${source.case_id}.task-result-artifact`)!;
  assert.ok(derived.tags.includes("task_result_artifact"));
  assert.deepEqual(derived.expected_provider_options, source.expected_provider_options);
  assert.deepEqual(derived.model_selector, source.model_selector);
});

test("SN uploaded video edits require the model used by gateway admission", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(catalog, "sn-ai-provider", "sn.openai-video-edits.v1");
  const body: Record<string, unknown> = {
    model: "wan-3.0", prompt: "edit motion",
    video: { filename: "source.mp4", content_type: "video/mp4", bytes: 5 },
  };
  const captured = { method: "POST", pathname: contract.path, query: new URLSearchParams(),
    headers: new Headers({ authorization: "Bearer mock-token", "content-type": "multipart/form-data; boundary=fixture" }), body };
  assert.deepEqual(validateProviderRequest(contract, captured, "video.edit"), []);
  delete body.model;
  assert.ok(validateProviderRequest(contract, captured, "video.edit").includes("missing body field model"));
});

test("SN audio chat wire rejects URL audio and uncorrelated content shapes", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(catalog, "sn-ai-provider", "sn.audio-chat.v1");
  const request = t15ProviderRequest("https://mock.invalid", contract, "voxtral-small-24b-2507", {}, "audio.asr");
  const body = JSON.parse(request.init.body as string);
  const captured = {method: "POST", pathname: contract.path, query: new URLSearchParams(), headers: new Headers(request.init.headers), body};
  assert.deepEqual(validateProviderRequest(contract, captured, "audio.asr"), []);
  body.model = "gemini-4-argon";
  body.reasoning = { effort: "high" };
  assert.deepEqual(validateProviderRequest(contract, captured, "audio.asr"), []);
  body.reasoning = "high";
  assert.ok(validateProviderRequest(contract, captured, "audio.asr").some((error) => error.includes("reasoning")));
  delete body.reasoning;
  body.messages[0].content[0].input_audio.url = "https://example.invalid/audio.wav";
  assert.ok(validateProviderRequest(contract, captured, "audio.asr").some((error) => error.includes("inline input_audio")));
  delete body.messages[0].content[0].input_audio.url;
  body.messages[0].content[0].input_audio.data = "data:audio/wav;base64,UklGRm1vY2s=";
  assert.ok(validateProviderRequest(contract, captured, "audio.asr").some((error) => error.includes("inline input_audio")));
});

test("variant wire comparison ignores JSON object order while preserving values and array order", () => {
  const expected = {thinking: {type: "enabled", budget_tokens: 1024}, options: {steps: ["first", "second"]}};
  const actual = {model: "claude-haiku-4-5-20251001", options: {steps: ["first", "second"]}, thinking: {budget_tokens: 1024, type: "enabled"}};
  assert.deepEqual(variantWireDiagnostics(actual.model, expected, [{body: actual}]), []);
  actual.thinking.budget_tokens = 2048;
  assert.ok(variantWireDiagnostics(actual.model, expected, [{body: actual}]).some((error) => error.includes("thinking")));
  actual.thinking.budget_tokens = 1024;
  actual.options.steps.reverse();
  assert.ok(variantWireDiagnostics(actual.model, expected, [{body: actual}]).some((error) => error.includes("options")));
});


test("channel-disabled APIs retain vendor facts and reject leaked runtime capabilities", async () => {
  const source = await baseline();
  const rule = source.providers.find((provider) => provider.provider_driver === "sn-ai-provider")!.rules.find((rule) => rule.model_pattern === "qwen3.7-plus")!;
  assert.ok(rule.api_types.includes("vision.ocr"));
  assert.equal(rule.disabled_api_types, undefined);
  rule.disabled_api_types = ["vision.ocr"];
  const inventories = [{ provider_instance_name: "sn-disabled", provider_driver: "sn-ai-provider", models: [{ exact_model: "qwen3.7-plus@sn-disabled", provider_model_id: "qwen3.7-plus", api_types: ["llm", "vision.caption"], logical_mounts: [] }] }];
  const cells = buildProviderMatrix({ baseline: source, ...matrixInputs(inventories) });
  assert.equal(cells.length, 2);
  inventories[0].models[0].api_types.push("vision.ocr");
  assert.throws(() => buildProviderMatrix({ baseline: source, ...matrixInputs(inventories) }), /disabled_api_advertised/);
  rule.disabled_api_types = ["video.extend"];
  assert.throws(() => validateProviderBaseline(source), /subset/);
});


test("SN channel exclusions preserve vendor fixtures and keep proven APIs enabled", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const source = await baseline();
  const cases = buildT15Manifest(catalog).filter((item) => item.provider_driver === "sn-ai-provider");
  const profile = source.providers.find((item) => item.provider_driver === "sn-ai-provider")!;
  for (const model of ["qwen-image-3-pro", "wan-3.0"]) {
    const rule = profile.rules.find((item) => item.model_pattern === model)!;
    assert.deepEqual(rule.disabled_api_types, rule.api_types);
    assert.equal(profile.coverage_rules!.find((item) => item.model_pattern === model)!.action, "exclude");
    for (const api of rule.api_types) {
      const fixture = cases.find((item) => item.model_selector?.kind === "exact" && item.model_selector.value === model && item.api_type === api);
      assert.ok(fixture, `${model}/${api} retains its protocol fixture`);
      assert.equal(channelDisablesCase(catalog, source, fixture), true);
    }
  }
  for (const model of ["grok-4.7", "gpt-6.1-terra", "qwen3.7-plus"]) {
    for (const fixture of cases.filter((item) => item.model_selector?.kind === "exact" && item.model_selector.value === model)) {
      assert.equal(channelDisablesCase(catalog, source, fixture), false, fixture.case_id);
    }
  }
  const inventories: ProviderInventory[] = [{provider_instance_name:"sn-disabled",provider_driver:"sn-ai-provider",models:[
    {exact_model:"qwen3.7-plus@sn-disabled",provider_model_id:"qwen3.7-plus",api_types:["llm","vision.ocr","vision.caption"],logical_mounts:[]},
  ]}];
  const official = structuredClone(inventories);
  official[0].models.push({exact_model:"qwen-image-3-pro@sn-disabled",provider_model_id:"qwen-image-3-pro",api_types:["image.txt2img","image.img2img"],logical_mounts:[]});
  assert.equal(buildProviderMatrix({baseline:source,officialInventories:official,aiccInventories:inventories}).length, 3);
});

test("unified video results validate typed videos and nested document resources", () => {
  const cell = { api_type: "video.edit", output_kinds: ["video"] } as Parameters<typeof assertResponseShape>[0];
  const video = { resource: { kind: "url", url: "https://example.test/result.mp4" }, media_type: "video/mp4" };
  assert.doesNotThrow(() => assertResponseShape(cell, { task_id: "video", status: "succeeded", usage: { input_tokens: 0, output_tokens: 0 }, videos: [video] }));
  assert.doesNotThrow(() => assertResponseShape(cell, { task_id: "video", status: "succeeded", usage: { input_tokens: 0, output_tokens: 0 }, message: { role: "assistant", content: [{ type: "document", source: { mime: "video/mp4", resource: video.resource } }] } }));
  assert.throws(() => assertResponseShape(cell, { task_id: "video", status: "succeeded", usage: { input_tokens: 0, output_tokens: 0 }, videos: [{ ...video, resource: {} }] }), /addressable/);
});

test("quota exhaustion uses the current quota API and cleans up after an assertion failure", async () => {
  const calls: string[] = [];
  const aicc = { async call(method: string, params: unknown) {
    calls.push(method);
    if (method === "quota.rule.create") { assert.equal((params as any).draft.limit_tokens, 0); return { rule: { rule_id: "temporary", version: 1 } }; }
    assert.deepEqual(params, { rule_id: "temporary", expected_version: 1 }); return {};
  } };
  await assert.rejects(() => withExhaustedProviderQuota({ aicc, userId: "owner" } as any, "mock", async () => { throw new Error("probe failed"); }), /probe failed/);
  assert.deepEqual(calls, ["quota.rule.create", "quota.rule.delete"]);
});

test("T1 native mock preserves failed and successful asynchronous task scenarios", async () => {
  const server = t1MockProviderServer;
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address(); assert.ok(address && typeof address === "object");
  const base = `http://127.0.0.1:${address.port}`;
  try {
    for (const scenario of ["async_failed", "async_success"]) {
      await fetch(`${base}/__mock/reset`, { method: "POST" });
      await fetch(`${base}/__mock/scenario`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ scenario }) });
      const submitted = await (await fetch(`${base}/v2/video_generation`, { method: "POST", headers: { "content-type": "application/json" }, body: "{}" })).json() as any;
      const first = await (await fetch(`${base}/v2/query/video_generation/${submitted.task_id}`)).json() as any;
      const second = await (await fetch(`${base}/v2/query/video_generation/${submitted.task_id}`)).json() as any;
      assert.equal(first.task.status, "processing");
      assert.equal(second.task.status, scenario === "async_failed" ? "failed" : "succeeded");
    }
  } finally { await new Promise<void>((resolve, reject) => server.close((error) => error ? reject(error) : resolve())); }
});


test("SN background error expectations retain the detailed canonical task code", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const cases = buildT15Manifest(catalog);
  for (const [scenario, code] of [["invalid_argument", "invalid_request"], ["timeout", "timeout"]]) {
    const item = cases.find((item) => item.case_id === `t1.5.sn-ai-provider.sn.openai-responses.background.v1.vision.ocr.error.${scenario}`)!;
    assert.equal(item.expected_aicc_error_code, code);
    assert.equal(item.expected_provider_error_code, scenario);
  }
  for (const contract of ["sn.openai-videos.v1", "sn.openai-video-edits.v1", "sn.openai-video-extensions.v1"]) {
    const api = contract.includes("edits") ? "video.edit" : contract.includes("extensions") ? "video.extend" : "video.generate";
    for (const [scenario, code] of [["invalid_argument", "invalid_request"], ["timeout", "timeout"], ["upstream_json_required", "invalid_request"]]) {
      const item = cases.find((item) => item.case_id === `t1.5.sn-ai-provider.${contract}.${api}.error.${scenario}`)!;
      assert.equal(item.expected_aicc_error_code, code);
    }
  }
  const defaults = cases.find((item) => item.tags.includes("server_default_mode"))!;
  assert.equal(defaults.model_selector?.value, "qwen3.7-plus");
  assert.equal(defaults.method, "chat.completions.create");
});


test("targeted T1.5 model inventory keeps only the selected official preset contract", async () => {
  const source = await loadProviderProtocolCatalog();
  const id = "qwen/qwen3.8-max-0902";
  const scoped = scopeProtocolModels(source, ["openrouter"], [id]);
  const provider = scoped.providers.find((provider) => provider.provider_driver === "openrouter")!;
  assert.ok(protocolModelIds(source.providers.find((provider) => provider.provider_driver === "openrouter")!).includes(id));
  assert.deepEqual(provider.official_variant_rules!.flatMap((rule) => rule.model_ids), [id]);
  assert.ok(Object.values(provider.official_first_party_model_ids!).flat().every((model) => model === id));
  assert.ok(source.providers.find((provider) => provider.provider_driver === "openrouter")!.official_variant_rules!.length > 1);
  const imageId = "doubao-seedream-5-5-261028";
  const imageScope = scopeProtocolModels(source, ["doubao"], [imageId]);
  const imageCases = buildT15Manifest(imageScope).filter((testCase) =>
    testCase.provider_driver === "doubao" && testCase.tags.includes("model_api_conformance")
  );
  assert.equal(imageCases.length, 4);
  assert.ok(imageCases.every((testCase) => testCase.model_selector?.value === imageId));
  assert.ok(source.providers.find((provider) => provider.provider_driver === "doubao")!.contracts.some((contract) =>
    Object.values(contract.conformance_test_model_ids ?? {}).flat().includes("doubao-seedream-5-0-flash-260915")
  ));
  assert.throws(() => scopeProtocolModels(source, ["openrouter"], ["unknown-model"]), /unknown model/);
});


test("T3 provider attribution uses public provider profiles without inferring from instance names", () => {
  assert.equal(instanceDriver({ provider_profile_id: "sn", provider_instance_name: "temporary" }), "sn-ai-provider");
  assert.equal(instanceDriver({ provider_profile_id: "gemini" }), "google-gemini");
  assert.equal(instanceDriver({ provider_instance_name: "sn-ai-provider-main" }), "");
});

test("Kimi K3.1 Pro wire accepts fixed sampling values and rejects incompatible parameters", async () => {
  const catalog = await loadProviderProtocolCatalog();
  for (const [driver, contractId, model] of [
    ["kimi", "kimi.chat-completions.v1", "kimi-k3.1-pro"],
    ["openrouter", "openrouter.responses.v1", "moonshotai/kimi-k3.1-pro"],
    ["sn-ai-provider", "sn.openai-responses.v1", "kimi-k3.1-pro"],
  ]) {
    const contract = protocolContract(catalog, driver, contractId);
    const request = t15ProviderRequest("https://mock.invalid", contract, model, {}, "llm");
    const body = JSON.parse(request.init.body as string);
    const captured = { method: "POST", pathname: contract.path, query: new URLSearchParams(), headers: new Headers(request.init.headers), body };
    for (const field of ["temperature", "top_p", "n", "presence_penalty", "frequency_penalty", "thinking"]) delete body[field];
    assert.deepEqual(validateProviderRequest(contract, captured, "llm"), []);
    for (const [field, value] of Object.entries({ temperature: 1, top_p: 0.95, n: 1, presence_penalty: 0, frequency_penalty: 0 })) {
      if (!contract.allowed_body_fields.includes(field)) continue;
      body[field] = value;
      assert.deepEqual(validateProviderRequest(contract, captured, "llm"), [], `${driver} accepts fixed ${field}`);
      delete body[field];
    }
    for (const [field, value] of Object.entries({ temperature: 0.2, top_p: 0.5, n: 2, presence_penalty: 1, frequency_penalty: 1, thinking: { type: "disabled" } })) {
      body[field] = value;
      assert.ok(validateProviderRequest(contract, captured, "llm").some((error) => error.includes(field)), `${driver} must reject ${field}`);
      delete body[field];
    }
  }
});

test("Seedream single-image models reject sequential generation even when explicitly disabled", async () => {
  const catalog = await loadProviderProtocolCatalog();
  for (const [driver, contractId, model] of [
    ["doubao-agent-plan", "doubao-agent-plan.images.plan-v3", "doubao-seedream-5.0-flash"],
    ["doubao", "doubao.images.v3", "doubao-seedream-5-0-flash-260915"],
    ["doubao", "doubao.images.v3", "doubao-seedream-5-5-261028"],
    ["doubao", "doubao.images.v3", "doubao-seedream-5-0-pro-260628"],
    ["doubao-agent-plan", "doubao-agent-plan.images.plan-v3", "doubao-seedream-5-0-pro"],
  ]) {
    const contract = protocolContract(catalog, driver, contractId);
    const request = t15ProviderRequest("https://mock.invalid", contract, model, {}, "image.txt2img");
    const body = JSON.parse(request.init.body as string);
    const captured = { method: "POST", pathname: contract.path, query: new URLSearchParams(), headers: new Headers(request.init.headers), body };
    assert.deepEqual(validateProviderRequest(contract, captured, "image.txt2img"), []);
    body.sequential_image_generation = "disabled";
    assert.ok(validateProviderRequest(contract, captured, "image.txt2img").some(error => error.includes("sequential_image_generation")));
    delete body.sequential_image_generation;
    body.sequential_image_generation_options = { max_images: 1 };
    assert.ok(validateProviderRequest(contract, captured, "image.txt2img").some(error => error.includes("sequential_image_generation_options")));
  }
});

test("SN FlashX retains independent T2 cells and never deduplicates to Flash", async () => {
  const source = await baseline();
  const inventories: ProviderInventory[] = [{
    provider_instance_name: "sn-flashx-identity",
    provider_driver: "sn-ai-provider",
    models: ["glm-5.3-flash", "glm-5.3-flashx"].map((model) => ({
      exact_model: `${model}@sn-flashx-identity`, provider_model_id: model,
      api_types: ["llm", "vision.ocr", "vision.caption"], logical_mounts: [],
    })),
  }];
  const cells = buildProviderMatrix({ baseline: source, ...matrixInputs(inventories) });
  assert.equal(cells.filter((cell) => cell.baseline_status === "active").length, 6);
  for (const model of ["glm-5.3-flash", "glm-5.3-flashx"]) {
    assert.equal(cells.filter((cell) => cell.provider_model_id === model && cell.baseline_status === "active").length, 3);
  }
});

test("native client errors retain explicit canonical classifications without changing synchronous errors", async () => {
  const cases = buildT15Manifest(await loadProviderProtocolCatalog());
  for (const caseId of [
    "t1.5.openai.openai.videos.v1.video.generate.error.invalid_request",
    "t1.5.openai.openai.videos.v1.video.generate.error.not_found",
    "t1.5.openrouter.openrouter.videos.v1.video.generate.error.invalid_request",
    "t1.5.glm.glm.videos.generations.v4.video.generate.error.invalid_parameters",
    "t1.5.fal.fal.esrgan.queue-v1.image.upscale.error.validation",
    "t1.5.doubao.doubao.video-tasks.v3.video.generate.error.invalid_request",
    "t1.5.qwen.qwen.dashscope.image_synthesis.v1.image.txt2img.error.not_found",
  ]) assert.equal(cases.find((item) => item.case_id === caseId)?.expected_aicc_error_code, "invalid_request", caseId);
  for (const caseId of [
    "t1.5.openai.openai.responses.v1.llm.error.not_found",
    "t1.5.google-gemini.gemini.interactions.v1beta.llm.error.invalid_argument",
    "t1.5.openrouter.openrouter.responses.v1.llm.error.invalid_request",
    "t1.5.sn-ai-provider.sn.openai-responses.v1.llm.error.invalid_argument",
  ]) assert.equal(cases.find((item) => item.case_id === caseId)?.expected_aicc_error_code, "provider_error", caseId);
});

test("Seedance edit preserves duration while generation rejects invalid duration", async () => {
  const catalog = await loadProviderProtocolCatalog();
  for (const [driver, id] of [["doubao", "doubao.video-tasks.v3"], ["doubao-agent-plan", "doubao-agent-plan.video-tasks.plan-v3"]]) {
    const contract = protocolContract(catalog, driver, id);
    const model = catalog.providers.find((provider) => provider.provider_driver === driver)!.test_model_ids["video.edit"];
    const wire = t15ProviderRequest("http://localhost", contract, model, {}, "video.edit");
    const captured = { method: "POST", pathname: contract.path, query: new URLSearchParams(), headers: new Headers(wire.init.headers), body: JSON.parse(String(wire.init.body)) };
    assert.deepEqual(validateProviderRequest(contract, captured, "video.edit"), []);
    for (const duration of [5, 0, -2, -1.5]) {
      captured.body.duration = duration;
      assert.ok(validateProviderRequest(contract, captured, "video.edit").includes("video edit duration must equal -1"));
    }
    captured.body.duration = -1;
    assert.ok(validateProviderRequest(contract, captured, "video.generate").includes("duration must be a positive integer"));
  }
});

test("native polling wait timeouts are distinct from failed TaskMgr outcomes", async () => {
  const value = { status: "running", task_id: "polling-task" };
  await assert.rejects(() => waitT15Task({} as GatewaySession, value, 0), (error) => error instanceof TaskWaitTimeout && error.taskId === "polling-task");
  const session = { taskManager: { call: async () => ({ phase: "Terminal", outcome: "Failed", error: {code: "provider_error"} }) } } as unknown as GatewaySession;
  await assert.rejects(() => waitT15Task(session, value, 1000), (error) => error instanceof Error && !(error instanceof TaskWaitTimeout));
  const timeout = buildT15Manifest(await loadProviderProtocolCatalog()).find((item) => item.case_id === "t1.5.qwen.qwen.dashscope.image_synthesis.v1.image.txt2img.async_poll_timeout")!;
  assert.equal(timeout.expected_task_status, "running");
  assert.equal(timeout.expected_error_class, null);
  assert.ok(timeout.timeout_ms > 10_000);
});

test("reviewed official variants include Flash-Lite default-off and current GLM efforts", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const gemini = catalog.providers.find((provider) => provider.provider_driver === "google-gemini")!;
  assert.ok(gemini.official_variant_rules!.some((rule) => rule.model_ids.includes("gemini-2.5-flash-lite") && "reasoning-none" in rule.variants));
  const glm = catalog.providers.find((provider) => provider.provider_driver === "glm")!;
  const efforts = glm.official_variant_rules!.filter((rule) => rule.model_ids.includes("glm-5.3")).flatMap((rule) => Object.keys(rule.variants));
  assert.deepEqual(efforts.sort(), ["reasoning-high", "reasoning-low", "reasoning-max"]);
  const openrouter = catalog.providers.find((provider) => provider.provider_driver === "openrouter")!;
  assert.equal(openrouter.test_model_ids.llm, "openai/gpt-5.6-luna");
  assert.ok(!JSON.stringify(openrouter).includes('"openai/gpt-5.6"'));
});

test("SN cross-provider resources use an enabled image source and keep Wan disabled", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const cases = buildT15Manifest(catalog);
  const cross = cases.find((item) => item.case_id.startsWith("t1.5.resource.sn-ai-provider."))!;
  assert.equal(cross.artifact_source_model_id, "gpt-image-2");
  assert.equal(cross.artifact_source_api_type, "image.txt2img");
  assert.equal(cross.provider_driver, "openai");
  assert.equal(cross.api_type, "image.img2img");
  assert.equal(channelDisablesCase(catalog, await baseline(), { ...cross, provider_driver: "sn-ai-provider", protocol_contract_id: cross.artifact_source_contract_id, api_type: "image.txt2img" }), false);
  assert.equal(channelDisablesCase(catalog, await baseline(), { ...cross, provider_driver: "sn-ai-provider", protocol_contract_id: "sn.openai-video-edits.v1", api_type: "video.edit", model_selector: {kind: "exact", value: "wan-3.0"} }), true);
});

test("added OpenRouter presets are supported by the frozen official reasoning metadata", async () => {
  const evidence = JSON.parse(await readFile(join(here, "../fixtures/openrouter-reasoning-20261112.json"), "utf8"));
  const facts = new Map<string, {supported_efforts:string[];mandatory?:boolean}>(evidence.models.map((model: {id:string;reasoning:{supported_efforts:string[]}}) => [model.id,model.reasoning]));
  const catalog = await loadProviderProtocolCatalog();
  const provider = catalog.providers.find((provider) => provider.provider_driver === "openrouter")!;
  for (const rule of provider.official_variant_rules!) {
    for (const model of rule.model_ids) {
      const metadata = facts.get(model);
      if (!metadata) continue;
      for (const [variant, options] of Object.entries(rule.variants)) {
        const effort = variant.replace(/^reasoning-/, "");
        assert.ok(metadata.supported_efforts.includes(effort), `${model}/${effort}`);
        assert.deepEqual(options, {reasoning:{effort}});
      }
    }
  }
});


test("single-image contracts reject multi-image requests before Provider dispatch", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const cases = buildT15Manifest(catalog).filter(c => c.tags.includes("image_count_rejected"));
  for (const [driver, models] of [
    ["doubao", ["doubao-seedream-5-0-flash-260915", "doubao-seedream-5-5-261028", "doubao-seedream-5-0-pro-260628"]],
    ["doubao-agent-plan", ["doubao-seedream-5.0-flash", "doubao-seedream-5-0-pro"]],
  ] as const) {
    assert.deepEqual(cases.filter(c => c.provider_driver === driver).map(c => c.model_selector?.value).sort(), [...models].sort());
  }
  assert.ok(cases.every(c => c.tags.includes("canonical_rejection") && c.expected_aicc_error_code === "invalid_request"));
  const scope = scopeProtocolModels(catalog,["doubao"],["doubao-seedream-5-5-261028"]);
  assert.equal(buildT15Manifest(scope).filter(c => c.provider_driver === "doubao" && c.tags.includes("image_count_rejected")).length, 1);
});


test("health recovery after canonical image rejection uses a valid success request", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const rejected = buildT15Manifest(catalog).find(c => c.tags.includes("image_count_rejected"))!;
  const recovery = buildHealthRecoveryCase(rejected);
  assert.equal(recovery.expected_task_status, "succeeded");
  assert.equal(recovery.expected_error_class, null);
  assert.equal(recovery.expected_aicc_error_code, undefined);
  assert.equal(recovery.model_selector?.value, rejected.model_selector?.value);
  assert.ok(!recovery.tags.includes("canonical_rejection"));
  assert.ok(!recovery.tags.includes("image_count_rejected"));
  const params = buildT15TypedParams(recovery.api_type!, "image@temporary", "recovery", recovery.execution_mode, recovery.case_id);
  assert.equal(params.n, 1);
});


test("Doubao vision Mock accepts official reasoning levels and rejects unknown values", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) => void handler(request, response));
  await new Promise<void>((resolvePromise) => server.listen(0, "127.0.0.1", resolvePromise));
  context.after(() => new Promise<void>((resolvePromise, reject) =>
    server.close((error) => error ? reject(error) : resolvePromise())));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;
  for (const [provider, id, model] of [
    ["doubao", "doubao.responses.v3", "doubao-seed-2-1-pro-260915"],
    ["doubao-agent-plan", "doubao-agent-plan.responses.plan-v3", "doubao-seed-2.1-pro"],
  ]) {
    const contract = protocolContract(catalog, provider, id);
    for (const apiType of ["vision.ocr", "vision.caption"]) {
      await fetch(`${baseUrl}/__mock/select`, {method: "POST", headers: {"content-type": "application/json"},
        body: JSON.stringify({provider_driver: provider, contract_id: id, api_type: apiType, scenario: "success"})});
      for (const effort of ["none", "minimal", "low", "medium", "high", "xhigh", "max", "invalid"]) {
        const request = t15ProviderRequest(baseUrl, contract, model,
          {max_output_tokens: 2048, reasoning: {effort}}, apiType);
        const response = await fetch(request.url, request.init);
        assert.equal(response.status, effort === "invalid" ? 400 : 200,
          `${provider}/${apiType}/${effort}: ${await response.text()}`);
      }
    }
  }
});

test("Gemini thinking levels follow the official per-model table in the protocol Mock", async (context) => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(catalog, "google-gemini", "gemini.interactions.v1beta");
  const handler = createT15MockHandler(catalog);
  const server = createServer((request, response) => void handler(request, response));
  await new Promise<void>((resolvePromise) => server.listen(0, "127.0.0.1", resolvePromise));
  context.after(() => new Promise<void>((resolvePromise, reject) =>
    server.close((error) => error ? reject(error) : resolvePromise())));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const baseUrl = `http://127.0.0.1:${address.port}`;
  for (const apiType of contract.api_types) {
    await fetch(`${baseUrl}/__mock/select`, {method: "POST", headers: {"content-type": "application/json"},
      body: JSON.stringify({provider_driver: "google-gemini", contract_id: contract.id, api_type: apiType, scenario: "success"})});
    for (const [model, level, status] of [
      ["gemini-4-hydrogen", "low", 200],
      ["gemini-4-hydrogen", "xhigh", 200],
      ["gemini-4-hydrogen", "minimal", 400],
      ["gemini-4-neon", "medium", 200],
      ["gemini-4-neon", "xhigh", 200],
      ["gemini-4-neon", "minimal", 400],
      ["gemini-4-carbon", "high", 200],
      ["gemini-4-carbon", "xhigh", 400],
      ["gemini-4-argon", "minimal", 400],
      ["gemini-3.8-flash", "minimal", 400],
      ["gemini-3.1-pro-preview", "xhigh", 400],
      ["gemini-3.6-flash", "minimal", 200],
      ["gemini-3.6-flash", "xhigh", 400],
      ["unknown-model", "xhigh", 400],
      ["constructor", "xhigh", 400],
    ] as const) {
      const extra: Record<string, unknown> = {generation_config: {thinking_level: level}};
      if (["vision.detect", "vision.segment"].includes(apiType)) {
        const fields = apiType === "vision.segment" ? ["box_2d", "mask", "label"] : ["box_2d", "label"];
        extra.response_format = {type: "text", mime_type: "application/json", schema: {
          type: "object", properties: {boxes: {type: "array", items: {type: "object",
            properties: Object.fromEntries(fields.map((field) => [field,
              field === "label" ? {type: "string"} : {type: "array", items:
                field === "mask" ? {type: "array", items: {type: "integer"}} : {type: "integer"}}])),
            required: fields}}}, required: ["boxes"],
        }};
      }
      const request = t15ProviderRequest(baseUrl, contract, model, extra, apiType);
      const response = await fetch(request.url, request.init);
      assert.equal(response.status, status, `${apiType}/${model}/${level}: ${await response.text()}`);
    }
  }
});

test("Gemini per-model thinking levels must be non-empty arrays of strings", async () => {
  for (const invalid of [[], {}, {"gemini-4-hydrogen": "xhigh"}, {"gemini-4-hydrogen": [1]}, {"": ["xhigh"]}]) {
    const catalog = await loadProviderProtocolCatalog();
    const contract = protocolContract(catalog, "google-gemini", "gemini.interactions.v1beta");
    (contract.generation_config as unknown as Record<string, unknown>).thinking_level_values_by_model = invalid;
    assert.throws(() => validateProviderProtocolCatalog(catalog), /thinking_level_values_by_model/);
  }
});

test("Gemini Mock checks media content blocks against their MIME and the Content union", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const contract = protocolContract(catalog, "google-gemini", "gemini.interactions.v1beta");
  const errors = (input: unknown[]) => validateProviderRequest(contract, {
    method: "POST", pathname: "/v1beta/interactions", query: new URLSearchParams(),
    headers: new Headers({"x-goog-api-key": "mock", "content-type": "application/json"}),
    body: {model: "gemini-3.5-flash", input},
  }).filter((error) => error.includes("content") || error.includes("result"));
  const user = (block: Record<string, unknown>) => [{type: "user_input", content: [{type: "text", text: "look"}, block]}];
  const tool = (block: Record<string, unknown>) => [
    {type: "function_call", id: "call-1", name: "inspect", arguments: {}},
    {type: "function_result", call_id: "call-1", name: "inspect", result: [block]},
  ];
  for (const wrap of [user, tool]) {
    for (const block of [
      {type: "audio", data: "AAAA", mime_type: "audio/wav"},
      {type: "audio", data: "AAAA", mime_type: "audio/l16", sample_rate: 24000, channels: 1},
      {type: "video", uri: "https://media.example/a.mp4", mime_type: "video/mp4"},
      {type: "image", data: "AAAA", mime_type: "image/png"},
      {type: "document", data: "AAAA", mime_type: "application/pdf"},
      {type: "document", uri: "https://media.example/a.pdf", mime_type: null},
    ]) {
      assert.deepEqual(errors(wrap(block)), [], JSON.stringify(block));
    }
    for (const [block, message] of [
      [{type: "document", data: "AAAA", mime_type: "audio/wav"}, /not a Gemini document MIME/],
      [{type: "document", data: "AAAA", mime_type: "video/mp4"}, /not a Gemini document MIME/],
      [{type: "document", data: "AAAA", mime_type: "image/png"}, /not a Gemini document MIME/],
      [{type: "image", data: "AAAA", mime_type: "application/pdf"}, /not a Gemini image MIME/],
      [{type: "document", data: "AAAA", mime_type: "application/pdf", display_name: "a.pdf"}, /display_name is not defined/],
      [{type: "audio", data: "AAAA", mime_type: "audio/l16", sample_rate: 0}, /sample_rate must be a positive integer/],
      [{type: "audio", mime_type: "audio/wav"}, /exactly one of data or uri/],
    ] as const) {
      assert.match(errors(wrap(block as Record<string, unknown>)).join("\n"), message, JSON.stringify(block));
    }
  }
});

test("Gemini contracts follow the current clients and error envelopes", async () => {
  const catalog = await loadProviderProtocolCatalog();
  const gemini = catalog.providers.find((provider) => provider.provider_driver === "google-gemini")!;
  for (const contract of gemini.contracts) {
    if (contract.operation === "interactions.create") {
      assert.equal(contract.protocol_adapter_id, "gemini-interactions", contract.id);
      assert.equal(contract.error_fixture_key, "google-gemini-interactions", contract.id);
    } else {
      assert.equal(contract.protocol_adapter_id, "gemini-generate-content", contract.id);
      assert.equal(contract.error_fixture_key, undefined, contract.id);
    }
  }
  for (const fixture of catalog.error_fixtures["google-gemini-interactions"]) {
    const error = fixture.body.error as Record<string, unknown>;
    assert.match(String(error.code), /^[a-z_]+$/);
    assert.equal(error.status, undefined);
  }
  for (const fixture of catalog.error_fixtures["google-gemini"]) {
    const error = fixture.body.error as Record<string, unknown>;
    assert.equal(error.code, fixture.status);
    assert.match(String(error.status), /^[A-Z_]+$/);
  }
  assert.ok(gemini.official_first_party_model_ids!.llm.includes("gemini-4-neon"));
  assert.ok(gemini.official_first_party_model_ids!["video.generate"].includes("gemini-omni-1.2-flash"));
  const xhigh = gemini.official_variant_rules!.find((rule) => "reasoning-xhigh" in rule.variants)!;
  assert.deepEqual([...xhigh.model_ids].sort(), ["gemini-4-hydrogen", "gemini-4-neon"]);
  const custom = buildT15Manifest(catalog).filter((testCase) =>
    testCase.tags.includes("custom_provider") && testCase.provider_driver === "google-gemini"
  );
  assert.ok(custom.length > 0);
  for (const testCase of custom) {
    assert.equal(
      protocolContract(catalog, "google-gemini", testCase.protocol_contract_id!).protocol_adapter_id,
      gemini.custom_protocol_adapter_id,
      testCase.case_id,
    );
  }
  const broken = await loadProviderProtocolCatalog();
  broken.providers.find((provider) => provider.provider_driver === "google-gemini")!
    .custom_protocol_adapter_id = "gemini-unknown";
  assert.throws(() => validateProviderProtocolCatalog(broken), /custom_protocol_adapter_id/);
});
