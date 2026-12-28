// Publisher side of the configuration subscription (design/arch/config_feed.md §8–§9):
// a test publisher with its own key builds and signs a publish folder with the
// `config-feed` CLI, and a plain static HTTP server serves it to AICC. Nothing
// here talks to AICC; see config_feed_transaction.ts for that.
import { Buffer } from "node:buffer";
import { spawn } from "node:child_process";
import {
  cp,
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  rm,
  writeFile,
} from "node:fs/promises";
import {
  createServer,
  type IncomingHttpHeaders,
  type Server,
} from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve, sep } from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
export const REPO_SRC_DIR = resolve(here, "../../../src");
/** The AICC source directory: the only source of preinstalled and published items. */
export const AICC_METADATA_DIR = join(REPO_SRC_DIR, "frame/aicc/driver_metadata");
export const FEED_NAMESPACE = "aicc";
export const FEED_CHANNEL = "stable";
// The fixture must win over the official publisher (100) for the items it exercises.
export const PRIMARY_TEST_TRUST = 200;
export const SECONDARY_TEST_TRUST = 150;
const LAYOUT_FILE = "feed.layout.json";
const LOCK_FILE = "feed.lock.json";

export type FeedItemKind =
  | "model_driver"
  | "provider_rules"
  | "provider_pricing"
  | "known_provider"
  | "logical_tree";

/** One content file of a source directory; it becomes one published item. */
export type FeedSourceFile = {
  kind: FeedItemKind;
  id: string;
  contents: Record<string, unknown>;
};

export type PublisherKey = { kid: string; jwk: Record<string, unknown> };

/** A trust-table entry (`system/publisher_trust` / `etc/config_feed/local.json`). */
export type PublisherEntry = {
  did: string;
  keys: PublisherKey[];
  trust: Record<string, number>;
};

export type SnapshotEntry = {
  kind: string;
  id: string;
  obj_id: string;
  path: string;
  iat: number;
  schema_version: number;
};

export type SnapshotClaims = {
  publisher: string;
  namespace: string;
  channel: string;
  iat: number;
  exp: number;
  items: SnapshotEntry[];
};

type LayoutKind = { kind: string; dir: string; suffix?: string; id_field: string };

async function loadLayout(dir: string): Promise<LayoutKind[]> {
  const layout = JSON.parse(await readFile(join(dir, LAYOUT_FILE), "utf8")) as {
    namespace?: unknown;
    kinds?: unknown;
  };
  if (layout.namespace !== FEED_NAMESPACE || !Array.isArray(layout.kinds)) {
    throw new Error(`${dir}/${LAYOUT_FILE} is not the ${FEED_NAMESPACE} layout`);
  }
  return layout.kinds as LayoutKind[];
}

/** The `config-feed` CLI: `AICC_CONFIG_FEED_BIN`, or `cargo run` in `src/`. */
export class ConfigFeedCli {
  private readonly options: { binary?: string; srcDir?: string };

  constructor(options: { binary?: string; srcDir?: string } = {}) {
    this.options = options;
  }

  async run(args: string[]): Promise<{ stdout: string; stderr: string }> {
    const binary = this.options.binary?.trim();
    const command = binary || "cargo";
    const fullArgs = binary
      ? args
      : ["run", "--quiet", "-p", "config_feed", "--bin", "config-feed", "--", ...args];
    return await new Promise((resolvePromise, reject) => {
      const child = spawn(command, fullArgs, {
        cwd: this.options.srcDir ?? REPO_SRC_DIR,
        env: process.env,
        stdio: ["ignore", "pipe", "pipe"],
      });
      let stdout = "";
      let stderr = "";
      child.stdout?.on("data", (chunk) => stdout += String(chunk));
      child.stderr?.on("data", (chunk) => stderr += String(chunk));
      child.once("error", reject);
      child.once("close", (code) => {
        if (code === 0) resolvePromise({ stdout, stderr });
        else {
          reject(new Error(
            `config-feed ${args[0]} failed (${code}): ${stderr.trim() || stdout.trim()}`,
          ));
        }
      });
    });
  }

  async keygen(input: { out: string; did: string; kid: string; trust?: number }): Promise<PublisherEntry> {
    const { stdout } = await this.run([
      "keygen",
      "--out",
      input.out,
      "--did",
      input.did,
      "--kid",
      input.kid,
      "--trust",
      String(input.trust ?? 50),
    ]);
    const entry = JSON.parse(stdout) as PublisherEntry;
    if (entry.did !== input.did || entry.keys?.[0]?.kid !== input.kid) {
      throw new Error(`config-feed keygen printed an unexpected entry: ${stdout}`);
    }
    return entry;
  }

  async lock(dir: string): Promise<string> {
    return (await this.run(["lock", dir])).stdout;
  }

  async build(dir: string, out: string, channel = FEED_CHANNEL): Promise<string> {
    return (await this.run(["build", dir, "--channel", channel, "--out", out])).stdout;
  }

  /** Signs `<feedRoot>/<namespace>/<channel>/snapshot.unsigned.json`; returns the snapshot `iat`. */
  async sign(feedRoot: string, input: {
    key: string;
    kid: string;
    publisher: string;
    channel?: string;
    expDays?: number;
  }): Promise<number> {
    const { stdout } = await this.run([
      "sign",
      feedRoot,
      "--namespace",
      FEED_NAMESPACE,
      "--channel",
      input.channel ?? FEED_CHANNEL,
      "--key",
      input.key,
      "--kid",
      input.kid,
      "--publisher",
      input.publisher,
      ...(input.expDays ? ["--exp-days", String(input.expDays)] : []),
    ]);
    const iat = Number(/\biat (\d+)\b/.exec(stdout)?.[1]);
    if (!Number.isSafeInteger(iat)) {
      throw new Error(`config-feed sign printed no iat: ${stdout}`);
    }
    return iat;
  }

  async verify(feedRoot: string, trustFile: string): Promise<string> {
    return (await this.run(["verify", feedRoot, "--trust", trustFile])).stdout;
  }
}

/** The claims of `<feedRoot>/aicc/<channel>/snapshot.jwt`, without verification. */
export async function readSnapshotClaims(
  feedRoot: string,
  channel = FEED_CHANNEL,
): Promise<SnapshotClaims> {
  const jwt = (await readFile(
    join(feedRoot, FEED_NAMESPACE, channel, "snapshot.jwt"),
    "utf8",
  )).trim();
  const payload = jwt.split(".")[1];
  if (!payload) throw new Error(`${feedRoot}: snapshot.jwt is not a JWT`);
  return JSON.parse(Buffer.from(payload, "base64url").toString("utf8")) as SnapshotClaims;
}

export type PublishedSnapshot = {
  feedRoot: string;
  iat: number;
  items: SnapshotEntry[];
};

/**
 * One test publisher: a DID, an Ed25519 key made by `config-feed keygen`, its
 * own source directory (layout + lock copied from the repository, so the
 * `iat` of an unchanged item keeps its preinstalled value) and a publish folder.
 */
export class FeedPublisher {
  readonly feedRoot: string;
  readonly did: string;
  readonly kid: string;
  readonly entry: PublisherEntry;
  private readonly cli: ConfigFeedCli;
  private readonly root: string;
  private readonly keyPath: string;
  private readonly sourceDir: string;

  private constructor(input: {
    cli: ConfigFeedCli;
    did: string;
    kid: string;
    entry: PublisherEntry;
    root: string;
    keyPath: string;
    sourceDir: string;
  }) {
    this.cli = input.cli;
    this.did = input.did;
    this.kid = input.kid;
    this.entry = input.entry;
    this.root = input.root;
    this.keyPath = input.keyPath;
    this.sourceDir = input.sourceDir;
    this.feedRoot = join(input.root, "feed");
  }

  static async create(input: {
    cli: ConfigFeedCli;
    workRoot: string;
    name: string;
    did: string;
    trust?: number;
  }): Promise<FeedPublisher> {
    const root = join(input.workRoot, input.name);
    const sourceDir = join(root, "source");
    await mkdir(sourceDir, { recursive: true });
    await cp(join(AICC_METADATA_DIR, LAYOUT_FILE), join(sourceDir, LAYOUT_FILE));
    await cp(join(AICC_METADATA_DIR, LOCK_FILE), join(sourceDir, LOCK_FILE));
    const kid = `${input.did}#feed-1`;
    const keyPath = join(root, "publisher.pem");
    const entry = await input.cli.keygen({
      out: keyPath,
      did: input.did,
      kid,
      trust: input.trust ?? 50,
    });
    return new FeedPublisher({ cli: input.cli, did: input.did, kid, entry, root, keyPath, sourceDir });
  }

  /** This publisher's trust-table entry with another trust map (e.g. `{"*": -1}`). */
  withTrust(trust: Record<string, number>): PublisherEntry {
    return { ...structuredClone(this.entry), trust };
  }

  /** A copy of the publish folder, for mirrors, replays and tampering. */
  async copyFolder(name: string): Promise<string> {
    const target = join(this.root, name);
    await rm(target, { recursive: true, force: true });
    await cp(this.feedRoot, target, { recursive: true });
    return target;
  }

  /**
   * Replaces the content files of the source directory with `files`, then
   * `lock` → `build` → `sign` → `verify` into `feedRoot` (default: this
   * publisher's folder). Items whose content changed get a new `iat`.
   */
  async publish(files: FeedSourceFile[], feedRoot = this.feedRoot): Promise<PublishedSnapshot> {
    const layout = await loadLayout(this.sourceDir);
    for (const kind of layout) {
      await rm(join(this.sourceDir, kind.dir), { recursive: true, force: true });
    }
    for (const file of files) {
      const kind = layout.find((item) => item.kind === file.kind);
      if (!kind) throw new Error(`feed layout has no kind ${file.kind}`);
      if (file.contents[kind.id_field] !== file.id) {
        throw new Error(`${file.kind} ${file.id}: ${kind.id_field} is ${String(file.contents[kind.id_field])}`);
      }
      const folder = join(this.sourceDir, kind.dir);
      await mkdir(folder, { recursive: true });
      await writeFile(
        join(folder, `${file.id}${kind.suffix ?? ".json"}`),
        `${JSON.stringify(file.contents, null, 2)}\n`,
      );
    }
    await this.cli.lock(this.sourceDir);
    await this.cli.build(this.sourceDir, feedRoot);
    const iat = await this.cli.sign(feedRoot, {
      key: this.keyPath,
      kid: this.kid,
      publisher: this.did,
    });
    const trustFile = join(this.root, "verify-trust.json");
    await writeFile(trustFile, `${JSON.stringify({ publishers: [this.entry] }, null, 2)}\n`);
    await this.cli.verify(feedRoot, trustFile);
    const claims = await readSnapshotClaims(feedRoot);
    if (claims.iat !== iat || claims.publisher !== this.did) {
      throw new Error(`${feedRoot}: signed snapshot does not match the sign output`);
    }
    return { feedRoot, iat, items: claims.items };
  }
}

/**
 * Rewrites the published file of `(kind, id)` in `feedRoot` so its content no
 * longer matches the ObjId the snapshot names. The file still parses.
 */
export async function tamperPublishedItem(
  feedRoot: string,
  kind: string,
  id: string,
): Promise<string> {
  const claims = await readSnapshotClaims(feedRoot);
  const entry = claims.items.find((item) => item.kind === kind && item.id === id);
  if (!entry) throw new Error(`${feedRoot}: snapshot has no ${kind}/${id}`);
  const path = join(feedRoot, FEED_NAMESPACE, entry.path);
  const item = JSON.parse(await readFile(path, "utf8")) as { content?: Record<string, unknown> };
  if (!item.content || typeof item.content !== "object") {
    throw new Error(`${path} is not a config item`);
  }
  item.content = { ...item.content, aicc_acceptance_tampered: true };
  await writeFile(path, JSON.stringify(item));
  return entry.obj_id;
}

export type FeedRequest = {
  path: string;
  status: number;
  headers: IncomingHttpHeaders;
};

/** Headers that would carry a Zone credential; a feed request must have none. */
export const CREDENTIAL_HEADERS = ["authorization", "cookie", "proxy-authorization"];

/**
 * A plain static HTTP server: `mount(name, root)` publishes `root` at
 * `http://<host>:<port>/<name>`, which is the subscription source URL.
 */
export class StaticFeedServer {
  readonly requests: FeedRequest[] = [];
  readonly port: number;
  private readonly mounts = new Map<string, string>();
  private readonly server: Server;
  private readonly publicHost: string;

  private constructor(server: Server, publicHost: string, port: number) {
    this.server = server;
    this.publicHost = publicHost;
    this.port = port;
  }

  static async start(input: { bindHost?: string; publicHost?: string } = {}): Promise<StaticFeedServer> {
    const bindHost = input.bindHost ?? "127.0.0.1";
    let instance: StaticFeedServer | undefined;
    const server = createServer((request, response) => {
      void instance!.serve(request.method ?? "GET", request.url ?? "/", request.headers)
        .then(({ status, body }) => {
          response.writeHead(status, {
            "content-type": status === 200 ? "application/octet-stream" : "text/plain",
            "cache-control": "no-store",
          });
          response.end(request.method === "HEAD" ? undefined : body);
        })
        .catch((error) => {
          response.writeHead(500, { "content-type": "text/plain" });
          response.end(String(error));
        });
    });
    await new Promise<void>((resolvePromise, reject) => {
      server.once("error", reject);
      server.listen(0, bindHost, () => resolvePromise());
    });
    const port = (server.address() as AddressInfo).port;
    instance = new StaticFeedServer(server, input.publicHost ?? bindHost, port);
    return instance;
  }

  mount(name: string, root: string): string {
    if (!/^[a-zA-Z0-9_-]+$/.test(name)) throw new Error(`invalid mount name ${name}`);
    this.mounts.set(name, resolve(root));
    return this.url(name);
  }

  unmount(name: string): void {
    this.mounts.delete(name);
  }

  url(name: string): string {
    return `http://${this.publicHost}:${this.port}/${name}`;
  }

  /** Requests that reached a mount and carried any credential header. */
  credentialedRequests(): FeedRequest[] {
    return this.requests.filter((request) =>
      CREDENTIAL_HEADERS.some((header) => request.headers[header] !== undefined)
    );
  }

  private async serve(
    method: string,
    rawUrl: string,
    headers: IncomingHttpHeaders,
  ): Promise<{ status: number; body: Uint8Array | string }> {
    const path = decodeURIComponent(new URL(rawUrl, "http://feed.invalid").pathname);
    const record = (status: number) => {
      this.requests.push({ path, status, headers });
      return status;
    };
    if (method !== "GET" && method !== "HEAD") return { status: record(405), body: "method not allowed" };
    const [, name, ...rest] = path.split("/");
    const root = name ? this.mounts.get(name) : undefined;
    if (!root || rest.length === 0) return { status: record(404), body: "not found" };
    const file = resolve(root, ...rest);
    if (file !== root && !file.startsWith(`${root}${sep}`)) {
      return { status: record(404), body: "not found" };
    }
    try {
      const body = await readFile(file);
      return { status: record(200), body };
    } catch {
      return { status: record(404), body: "not found" };
    }
  }

  async stop(): Promise<void> {
    await new Promise<void>((resolvePromise) => this.server.close(() => resolvePromise()));
  }
}

/** A scratch directory for publishers' keys, sources and publish folders. */
export async function createFeedWorkRoot(runId: string): Promise<string> {
  return await mkdtemp(join(tmpdir(), `aicc-config-feed-${runId.replace(/[^a-zA-Z0-9_-]/g, "-").slice(0, 40)}-`));
}

/** A DID for this run's test publisher; lower case, valid for `name_lib::is_did`. */
export function testPublisherDid(runId: string, name: string): string {
  const slug = `${name}-${runId}`.toLowerCase().replace(/[^a-z0-9-]+/g, "-")
    .replace(/-+/g, "-").replace(/^-|-$/g, "").slice(0, 60);
  return `did:web:${slug}.aicc-acceptance.test`;
}

/** Lists the item files of a publish folder relative to it (for diagnostics). */
export async function listPublishedFiles(feedRoot: string): Promise<string[]> {
  const out: string[] = [];
  const walk = async (dir: string): Promise<void> => {
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (entry.isDirectory()) await walk(path);
      else out.push(relative(feedRoot, path));
    }
  };
  await walk(feedRoot);
  return out.sort();
}
