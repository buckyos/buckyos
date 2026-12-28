// Zone side of the configuration subscription tests: registering the test
// publisher and sources (node-local test file or Control Panel), the AICC
// `metadata_feed.*` / `metadata_items.list` RPCs, convergence, and hiding
// local metadata overrides that would shadow the published items.
import type { RpcClient } from "./gateway.ts";
import type { FeedItemKind, PublisherEntry } from "./config_feed_fixture_service.ts";
import { randomUUID } from "node:crypto";
import { lstat, mkdir, readdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

const METADATA_KEY = "services/aicc/driver_metadata";
export const LOCAL_TEST_RELATIVE_PATH = "etc/config_feed/local.json";
export const LOCAL_METADATA_RELATIVE_DIR = "etc/aicc/driver_metadata/local";

// ── Wire shapes (config_feed FeedStatus / CheckReport / ItemSummary, serde snake_case) ──

export type FeedSourceSetting = {
  url: string;
  enabled?: boolean;
  interval_secs?: number;
  channel?: string;
};

export type SettingOrigin = "default" | "system" | "local_test";

export type SourceOutcome =
  | { result: "not_published" }
  | { result: "unchanged"; publisher: string; snapshot_iat: number; repaired_items: number }
  | { result: "accepted"; publisher: string; snapshot_iat: number; new_items: number }
  | { result: "rejected"; publisher: string | null; snapshot_iat: number | null; reason: string }
  | { result: "merge_rejected"; publisher: string; snapshot_iat: number; reason: string }
  | { result: "fetch_failed"; error: string }
  | { result: "store_failed"; error: string };

export type CheckReport = {
  started_at: number;
  sources: Array<{ url: string; channel: string; outcome: SourceOutcome }>;
  generation_before: number;
  generation: number;
  digest_changed: boolean;
  compose_error: string | null;
};

export type FeedSourceStatus = {
  url: string;
  origin: SettingOrigin;
  enabled: boolean;
  channel: string;
  interval_secs: number;
  last_success_at: number | null;
  last_failure_at: number | null;
  last_error: string | null;
  consecutive_failures: number;
  next_check_at: number | null;
  last_result: string | null;
};

export type FeedPublisherStatus = {
  did: string;
  origin: SettingOrigin | null;
  trust: number;
  trust_in_effect: number | null;
  key_ids: string[];
  snapshot: {
    iat: number;
    exp: number;
    obj_id: string;
    items: number;
    accepted_at: number | null;
    fetched_from: string | null;
  } | null;
  expired: boolean;
  last_rejection: { at: number; url: string | null; snapshot_iat: number | null; reason: string } | null;
};

export type FeedStatus = {
  namespace: string;
  generation: number;
  digest: string;
  item_count: number;
  sources: FeedSourceStatus[];
  publishers: FeedPublisherStatus[];
  conflicts: unknown[];
  unselected: unknown[];
  last_compose_at: number | null;
  last_compose_error: { at: number; message: string; publisher: string | null; snapshot_iat: number | null } | null;
  settings_read_at: number | null;
  settings_error: { at: number; message: string } | null;
  settings_warnings: string[];
  local_error: { at: number; message: string } | null;
  startup: string;
  startup_note: string | null;
  scheduler_running: boolean;
};

export type MetadataProviderStatus = {
  provider_instance_name: string;
  metadata_applied_seq: number;
  routable: boolean;
  last_error?: string;
};

export type MetadataFeedStatus = {
  generation: number;
  feed: FeedStatus;
  providers: MetadataProviderStatus[];
};

export type ItemOrigin =
  | { type: "preinstalled" }
  | { type: "publisher"; did: string; snapshot_iat: number }
  | { type: "local"; layer_id: string };

export type ShadowedCandidate = {
  origin: ItemOrigin;
  trust: number;
  iat: number;
  obj_id: string;
  schema_version: number;
  reason: string;
  message?: string;
};

export type MetadataItem = {
  kind: string;
  id: string;
  obj_id: string;
  iat: number;
  schema_version: number;
  origin: ItemOrigin;
  trust: number;
  shadowed: ShadowedCandidate[];
};

export type MetadataItemsList = { generation: number; items: MetadataItem[] };

// ── AICC RPCs ──

export async function metadataFeedStatus(aicc: RpcClient): Promise<MetadataFeedStatus> {
  const status = await aicc.call("metadata_feed.status", {}) as MetadataFeedStatus;
  if (typeof status?.generation !== "number" || !status.feed || !Array.isArray(status.providers)) {
    throw new Error(`metadata_feed.status returned an unexpected shape: ${JSON.stringify(status)}`);
  }
  return status;
}

export async function metadataFeedCheckNow(
  aicc: RpcClient,
): Promise<{ report: CheckReport; status: MetadataFeedStatus }> {
  const response = await aicc.call("metadata_feed.check_now", {}) as {
    report?: CheckReport;
    status?: MetadataFeedStatus;
  };
  if (!response?.report || !Array.isArray(response.report.sources) || !response.status) {
    throw new Error(`metadata_feed.check_now returned an unexpected shape: ${JSON.stringify(response)}`);
  }
  return { report: response.report, status: response.status };
}

export async function metadataItems(aicc: RpcClient): Promise<MetadataItemsList> {
  const list = await aicc.call("metadata_items.list", {}) as MetadataItemsList;
  if (typeof list?.generation !== "number" || !Array.isArray(list.items)) {
    throw new Error(`metadata_items.list returned an unexpected shape: ${JSON.stringify(list)}`);
  }
  // The wire form of a shadow reason is `{"reason": "...", "message"?: "..."}`.
  for (const item of list.items) {
    item.shadowed = item.shadowed.map((candidate) => {
      const reason = candidate.reason as unknown;
      if (reason && typeof reason === "object") {
        const tagged = reason as { reason?: unknown; message?: unknown };
        return {
          ...candidate,
          reason: String(tagged.reason ?? ""),
          ...(typeof tagged.message === "string" ? { message: tagged.message } : {}),
        };
      }
      return candidate;
    });
  }
  return list;
}

export function sourceOutcome(report: CheckReport, url: string): SourceOutcome {
  const check = report.sources.find((source) => source.url === url.replace(/\/+$/, ""));
  if (!check) {
    throw new Error(`check_now did not check ${url}: ${JSON.stringify(report.sources.map((s) => s.url))}`);
  }
  return check.outcome;
}

export function expectOutcome<R extends SourceOutcome["result"]>(
  report: CheckReport,
  url: string,
  result: R,
): Extract<SourceOutcome, { result: R }> {
  const outcome = sourceOutcome(report, url);
  if (outcome.result !== result) {
    throw new Error(`${url}: expected ${result}, got ${JSON.stringify(outcome)}`);
  }
  return outcome as Extract<SourceOutcome, { result: R }>;
}

/**
 * The snapshot `iat` of `did` was taken from `url`: `accepted` by this check,
 * or `unchanged` when AICC's own scheduler pulled it first.
 */
export function expectSnapshotTaken(
  result: { report: CheckReport; status: MetadataFeedStatus },
  url: string,
  did: string,
  iat: number,
): void {
  const outcome = sourceOutcome(result.report, url);
  if (
    (outcome.result !== "accepted" && outcome.result !== "unchanged") ||
    outcome.publisher !== did || outcome.snapshot_iat !== iat
  ) {
    throw new Error(`${url}: expected the snapshot ${did}@${iat}, got ${JSON.stringify(outcome)}`);
  }
  if (result.report.compose_error) throw new Error(`closing compose failed: ${result.report.compose_error}`);
  const publisher = publisherStatus(result.status, did);
  if (publisher?.snapshot?.iat !== iat) {
    throw new Error(`publisher ${did} reports snapshot ${JSON.stringify(publisher?.snapshot)}, expected iat ${iat}`);
  }
}

export function findItem(list: MetadataItemsList, kind: string, id: string): MetadataItem | undefined {
  return list.items.find((item) => item.kind === kind && item.id === id);
}

export function requireItem(list: MetadataItemsList, kind: string, id: string): MetadataItem {
  const item = findItem(list, kind, id);
  if (!item) throw new Error(`metadata_items.list has no ${kind}/${id}`);
  return item;
}

export function isFromPublisher(item: MetadataItem | undefined, did: string): boolean {
  return item?.origin.type === "publisher" && item.origin.did === did;
}

export function publisherStatus(status: MetadataFeedStatus, did: string): FeedPublisherStatus | undefined {
  return status.feed.publishers.find((publisher) => publisher.did === did);
}

/**
 * Waits until every routable Provider has applied the effective metadata:
 * `metadata_applied_seq == generation`, with `generation >= atLeast`.
 */
export async function waitMetadataConverged(
  aicc: RpcClient,
  atLeast: number,
  timeoutMs: number,
): Promise<MetadataFeedStatus> {
  const deadline = Date.now() + timeoutMs;
  let last: MetadataFeedStatus | undefined;
  while (Date.now() < deadline) {
    last = await metadataFeedStatus(aicc);
    const lagging = last.providers.filter((provider) =>
      provider.routable && provider.metadata_applied_seq !== last!.generation
    );
    if (last.generation >= atLeast && lagging.length === 0) return last;
    await new Promise((resolvePromise) => setTimeout(resolvePromise, 250));
  }
  throw new Error(
    `metadata generation ${atLeast} did not converge: ${
      JSON.stringify(last && { generation: last.generation, providers: last.providers })
    }`,
  );
}

/** `check_now` that must not change the effective set (a rejected or replayed snapshot). */
export async function checkNowUnchanged(
  aicc: RpcClient,
): Promise<{ report: CheckReport; status: MetadataFeedStatus }> {
  const before = await metadataFeedStatus(aicc);
  const result = await metadataFeedCheckNow(aicc);
  if (
    result.report.digest_changed || result.report.generation !== before.generation ||
    result.status.feed.digest !== before.feed.digest
  ) {
    throw new Error(
      `the effective metadata changed: generation ${before.generation} -> ${result.report.generation}, ${
        JSON.stringify(result.report.sources)
      }`,
    );
  }
  return result;
}

// ── Registering the test publisher and sources ──

/** A Control Panel kRPC client on the same session (an administrator's Control Panel login). */
export async function controlPanelClient(gatewayUrl: string, sessionToken: string): Promise<RpcClient> {
  const { buckyos } = await import("buckyos");
  const Client = buckyos.kRPCClient as unknown as new (url: string, token: string) => RpcClient;
  return new Client(`${gatewayUrl.replace(/\/+$/, "")}/kapi/control-panel`, sessionToken);
}

/** Where the test's publishers and sources go; `apply` always replaces the test's previous entries. */
export interface FeedSettingsWriter {
  /** The `origin` the feed status reports for the test's entries. */
  readonly origin: SettingOrigin;
  readonly description: string;
  apply(input: { publishers: PublisherEntry[]; sources: FeedSourceSetting[] }): Promise<void>;
  restore(): Promise<void>;
}

type LocalTestDocument = { publishers?: PublisherEntry[]; sources?: FeedSourceSetting[] };

function mergeByKey<T>(base: T[], ours: T[], key: (value: T) => string): T[] {
  const keys = new Set(ours.map(key));
  return [...base.filter((value) => !keys.has(key(value))), ...ours];
}

const sourceKey = (source: FeedSourceSetting) => source.url.replace(/\/+$/, "");
const publisherKey = (publisher: PublisherEntry) => publisher.did;

/**
 * `$BUCKYOS_ROOT/etc/config_feed/local.json` of the AICC node: only that node,
 * no Control Panel session needed. Entries already in the file are kept unless
 * the test replaces the same `did` / `url`; the original bytes come back on restore.
 */
export class LocalTestFileSettings implements FeedSettingsWriter {
  readonly origin = "local_test" as const;
  readonly description: string;
  private readonly path: string;
  private readonly original: string | null;
  private readonly base: LocalTestDocument;
  private readonly createdDir: boolean;

  private constructor(path: string, original: string | null, base: LocalTestDocument, createdDir: boolean) {
    this.path = path;
    this.original = original;
    this.base = base;
    this.createdDir = createdDir;
    this.description = path;
  }

  static async open(systemRoot: string): Promise<LocalTestFileSettings> {
    const path = join(systemRoot, LOCAL_TEST_RELATIVE_PATH);
    const original = await readFile(path, "utf8").catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return null;
      throw error;
    });
    const base = original === null ? {} : JSON.parse(original) as LocalTestDocument;
    const dirExists = await lstat(dirname(path)).then(() => true, () => false);
    return new LocalTestFileSettings(path, original, base, !dirExists);
  }

  async apply(input: { publishers: PublisherEntry[]; sources: FeedSourceSetting[] }): Promise<void> {
    const document: LocalTestDocument = {
      ...this.base,
      publishers: mergeByKey(this.base.publishers ?? [], input.publishers, publisherKey),
      sources: mergeByKey(this.base.sources ?? [], input.sources, sourceKey),
    };
    await mkdir(dirname(this.path), { recursive: true });
    const temporary = `${this.path}.${randomUUID()}.tmp`;
    await writeFile(temporary, `${JSON.stringify(document, null, 2)}\n`);
    await rename(temporary, this.path);
  }

  async restore(): Promise<void> {
    if (this.original === null) {
      await rm(this.path, { force: true });
      if (this.createdDir) {
        const left = await readdir(dirname(this.path)).catch(() => ["?"]);
        if (left.length === 0) await rm(dirname(this.path), { recursive: true, force: true });
      }
      return;
    }
    const temporary = `${this.path}.${randomUUID()}.tmp`;
    await writeFile(temporary, this.original);
    await rename(temporary, this.path);
  }
}

type ControlPanelView<K extends "publishers" | "sources"> = {
  stored: Record<K, unknown[]> | null;
  version: number | null;
} & Record<K, unknown[]>;

/**
 * `system/publisher_trust` and `system/config_feed/sources` through Control
 * Panel (`config_feed.publishers.*`, `config_feed.sources.*`; set needs an
 * administrator's Control Panel session). Every write passes the version read
 * before it; restore writes the stored documents back (an absent key comes back
 * as an empty document, which means the same: the defaults).
 */
export class ControlPanelFeedSettings implements FeedSettingsWriter {
  readonly origin = "system" as const;
  readonly description = "Control Panel config_feed.publishers/sources";
  private readonly controlPanel: RpcClient;
  private readonly basePublishers: PublisherEntry[];
  private readonly baseSources: FeedSourceSetting[];
  private publishersVersion: number | null;
  private sourcesVersion: number | null;

  private constructor(
    controlPanel: RpcClient,
    basePublishers: PublisherEntry[],
    baseSources: FeedSourceSetting[],
    publishersVersion: number | null,
    sourcesVersion: number | null,
  ) {
    this.controlPanel = controlPanel;
    this.basePublishers = basePublishers;
    this.baseSources = baseSources;
    this.publishersVersion = publishersVersion;
    this.sourcesVersion = sourcesVersion;
  }

  static async open(controlPanel: RpcClient): Promise<ControlPanelFeedSettings> {
    const publishers = await controlPanel.call("config_feed.publishers.get", {}) as ControlPanelView<"publishers">;
    const sources = await controlPanel.call("config_feed.sources.get", {}) as ControlPanelView<"sources">;
    if (!Array.isArray(publishers?.publishers) || !Array.isArray(sources?.sources)) {
      throw new Error("config_feed.publishers.get / config_feed.sources.get returned an unexpected shape");
    }
    return new ControlPanelFeedSettings(
      controlPanel,
      (publishers.stored?.publishers ?? []) as PublisherEntry[],
      (sources.stored?.sources ?? []) as FeedSourceSetting[],
      publishers.version ?? null,
      sources.version ?? null,
    );
  }

  private async write(publishers: PublisherEntry[], sources: FeedSourceSetting[]): Promise<void> {
    const savedPublishers = await this.controlPanel.call("config_feed.publishers.set", {
      publishers,
      version: this.publishersVersion,
    }) as ControlPanelView<"publishers">;
    this.publishersVersion = savedPublishers.version ?? null;
    const savedSources = await this.controlPanel.call("config_feed.sources.set", {
      sources,
      version: this.sourcesVersion,
    }) as ControlPanelView<"sources">;
    this.sourcesVersion = savedSources.version ?? null;
  }

  async apply(input: { publishers: PublisherEntry[]; sources: FeedSourceSetting[] }): Promise<void> {
    await this.write(
      mergeByKey(this.basePublishers, input.publishers, publisherKey),
      mergeByKey(this.baseSources, input.sources, sourceKey),
    );
  }

  async restore(): Promise<void> {
    await this.write(this.basePublishers, this.baseSources);
  }
}

// ── Hiding local overrides of the published items ──

const OVERRIDE_KINDS = [
  ["models", "model_drivers", "model_driver", "model_driver_id"],
  ["providers", "provider_rules", "provider_rules", "provider_profile_id"],
  ["pricing", "provider_pricing", "provider_pricing", "provider_profile_id"],
  ["known-providers", "known_providers", "known_provider", "catalog_id"],
  ["logical-tree", "logical_trees", "logical_tree", "catalog_id"],
] as const;

async function readOptional(systemConfig: RpcClient, key: string): Promise<string | null> {
  try {
    const raw = await systemConfig.call("sys_config_get", { key }) as { value?: unknown } | null;
    if (raw === null) return null;
    if (typeof raw.value !== "string") throw new Error(`${key} has no string value`);
    return raw.value;
  } catch (error) {
    if (/not.?found|key.?not.?found/i.test(String(error))) return null;
    throw error;
  }
}

/**
 * The two local layers (system-config `services/aicc/driver_metadata`, 1000,
 * and `etc/aicc/driver_metadata/local`, 900) sit above every publisher, so a
 * local override of a published `(kind, id)` would hide it. This removes those
 * whole documents (local files are renamed to hidden backups in the same
 * folder) and returns the restore function; a failed setup rolls back.
 * Call `service.reload_settings` afterwards so AICC reloads its local layers.
 */
export async function isolateMetadataOverrides(input: {
  systemConfig: RpcClient;
  localRoot: string;
  items: Array<{ kind: FeedItemKind; id: string }>;
}): Promise<(refreshedSystemConfig?: RpcClient) => Promise<void>> {
  const targets = new Set(input.items.map((item) => `${item.kind}:${item.id}`));
  const backup = await readOptional(input.systemConfig, METADATA_KEY);
  let patched = backup;
  if (backup !== null) {
    const document = JSON.parse(backup) as Record<string, unknown>;
    for (const [, field, kind, idField] of OVERRIDE_KINDS) {
      if (document[field] === undefined) continue;
      if (!Array.isArray(document[field])) throw new Error(`${METADATA_KEY}.${field} must be an array`);
      document[field] = (document[field] as Array<Record<string, unknown>>).filter((catalog) =>
        !targets.has(`${kind}:${catalog[idField]}`)
      );
    }
    if (JSON.stringify(document) !== JSON.stringify(JSON.parse(backup))) patched = JSON.stringify(document);
  }
  const candidates: Array<{ original: string; hidden: string }> = [];
  for (const [directory, , kind, idField] of OVERRIDE_KINDS) {
    const folder = join(input.localRoot, directory);
    const entries = await readdir(folder, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return [];
      throw error;
    });
    for (const entry of entries) {
      if (entry.name.startsWith(".")) continue;
      if (!entry.isFile() || !entry.name.endsWith(".json")) {
        throw new Error(`invalid local metadata entry: ${join(folder, entry.name)}`);
      }
      const original = join(folder, entry.name);
      const catalog = JSON.parse(await readFile(original, "utf8")) as Record<string, unknown>;
      if (targets.has(`${kind}:${catalog[idField]}`)) {
        candidates.push({ original, hidden: join(folder, `.aicc-config-feed-${randomUUID()}-${entry.name}`) });
      }
    }
  }
  const moved: typeof candidates = [];
  let configChanged = false;
  const restore = async (refreshedSystemConfig = input.systemConfig) => {
    const errors: unknown[] = [];
    for (const file of [...moved].reverse()) {
      try {
        const existing = await lstat(file.original).catch((error: NodeJS.ErrnoException) => {
          if (error.code === "ENOENT") return null;
          throw error;
        });
        if (existing) {
          throw new Error(`cannot restore local metadata over an existing file: ${file.original}; backup: ${file.hidden}`);
        }
        await rename(file.hidden, file.original);
        moved.splice(moved.indexOf(file), 1);
      } catch (error) {
        errors.push(error);
      }
    }
    if (configChanged) {
      try {
        await refreshedSystemConfig.call("sys_config_set", { key: METADATA_KEY, value: backup });
        configChanged = false;
      } catch (error) {
        errors.push(error);
      }
    }
    if (errors.length) throw new AggregateError(errors, "local metadata override restoration failed");
  };
  try {
    for (const file of candidates) {
      await rename(file.original, file.hidden);
      moved.push(file);
    }
    if (patched !== backup) {
      configChanged = true;
      await input.systemConfig.call("sys_config_set", { key: METADATA_KEY, value: patched });
    }
    return restore;
  } catch (error) {
    try {
      await restore();
    } catch (cleanupError) {
      throw new AggregateError([error, cleanupError], "local metadata override isolation and rollback failed");
    }
    throw error;
  }
}

/**
 * Adds whole documents to the system-config local layer
 * (`services/aicc/driver_metadata`, trust 1000) and returns the restore
 * function. Call `service.reload_settings` after both.
 */
export async function overrideSystemConfigMetadata(input: {
  systemConfig: RpcClient;
  items: Array<{ kind: FeedItemKind; contents: Record<string, unknown> }>;
}): Promise<(refreshedSystemConfig?: RpcClient) => Promise<void>> {
  const backup = await readOptional(input.systemConfig, METADATA_KEY);
  const document = backup === null
    ? { schema_version: 1 } as Record<string, unknown>
    : JSON.parse(backup) as Record<string, unknown>;
  for (const item of input.items) {
    const kind = OVERRIDE_KINDS.find(([, , name]) => name === item.kind);
    if (!kind) throw new Error(`no system-config field for ${item.kind}`);
    const [, field, , idField] = kind;
    const list = Array.isArray(document[field]) ? document[field] as Array<Record<string, unknown>> : [];
    document[field] = [...list.filter((entry) => entry[idField] !== item.contents[idField]), item.contents];
  }
  await input.systemConfig.call("sys_config_set", { key: METADATA_KEY, value: JSON.stringify(document) });
  let restored = false;
  return async (refreshedSystemConfig = input.systemConfig) => {
    if (restored) return;
    if (backup === null) {
      try {
        await refreshedSystemConfig.call("sys_config_delete", { key: METADATA_KEY });
      } catch (error) {
        if (!/not.?found|key.?not.?found/i.test(String(error))) throw error;
      }
    } else {
      await refreshedSystemConfig.call("sys_config_set", { key: METADATA_KEY, value: backup });
    }
    restored = true;
  };
}
