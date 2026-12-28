// What `video_edit` reaches: the Workspace, Workflow and the models, behind one interface that the tests stand in for.
// Everything here can be run again after a crash: a run is asked for with `ensure`, a Commit is looked up before it is
// repeated, and rows have ids made from what they are about.

import { commitOps } from "buckyos";
import type { Content } from "@video/analysis.ts";
import type { Brief } from "../music/compose.ts";
import { change, type FileRef, type FileRefLike, JOBS, type Made, type Op, type Row } from "./types.ts";

export interface Asked {
  text: string;
  model: string;
  usage: { input_tokens: number; output_tokens: number; total_tokens: number } | null;
}

export interface Question {
  system: string;
  content: Content[];
  schema: { name: string; schema: unknown };
  localOnly: boolean;
  traceId: string;
}

export interface RunOutput {
  terminal: boolean;
  status: string;
  output: Record<string, unknown>;
  node_errors?: Record<string, { code: string; message: string; details?: unknown }>;
  run_error?: { code?: string; message?: string } | null;
  delivery?: { hold_error?: string | null };
}

export interface Zone {
  workspace: string;
  aiws: { call<T = Record<string, unknown>>(method: string, params: Record<string, unknown>): Promise<T> };
  workflow: {
    createRun(request: Record<string, unknown>): Promise<{ run_id: string }>;
    getRunOutput(runId: string): Promise<RunOutput>;
    cancelRun(request: { run_id: string; reason?: string }): Promise<unknown>;
  };
  ask(question: Question): Promise<Asked>;
  /** Pictures the vision model takes in one question. */
  picturesPerAsk(localOnly: boolean): Promise<number>;
  /** Makes a clip or a track (M2); resumes `task` instead of paying again when it is given. */
  make?(request: MakeRequest): Promise<MadeFile>;
  /** How music can be made here now, asked of the routes: nothing is made. */
  musicWays(localOnly: boolean): Promise<MusicWays>;
  /** A score as a model wrote it, unchecked. The same `key` is the same order, however often it is sent. */
  compose(request: ComposeRequest): Promise<Composed>;
  /** Keeps what was made here as an object. */
  keep(name: string, bytes: Uint8Array, mime: string): Promise<string>;
  /** The bytes of a file of the Workspace. */
  read(file: FileRef): Promise<Uint8Array>;
  now(): number;
  id(prefix: string): string;
  sleep(ms: number): Promise<void>;
  say(line: string): void;
  me: { agent: string; session: string };
}

export interface MakeRequest {
  kind: "video" | "music";
  prompt: string;
  duration_ms: number;
  aspect?: string;
  instrumental?: boolean;
  /** Pieces of footage that may leave, already cut to what was allowed. */
  refs: { as: string; obj_id: string }[];
  localOnly: boolean;
  key: string;
  task?: string;
  onTask(task: string): Promise<void>;
}
export interface MadeFile {
  obj_id: string;
  task_id: string;
  model: string;
}

/** The model that would do it, or why none can. */
export type Way = { model: string } | { why: string };
/** `score`: a model writes the notes and the Zone plays them. `audio`: a model gives the sound. */
export interface MusicWays {
  score: Way;
  audio: Way;
}
export interface ComposeRequest {
  brief: Brief;
  localOnly: boolean;
  key: string;
  /** Told when the model goes on in a task. */
  onTask(task: string): Promise<void>;
}
export interface Composed {
  text: string;
  model: string;
  task_id: string;
  tokens: number;
  cost?: Made["cost"];
}

/** Something the person or the Agent has to know, with a word a program can go by. */
export class EditError extends Error {
  constructor(readonly code: string, message: string, readonly details?: unknown, readonly retry = false) {
    super(message);
    this.name = "EditError";
  }
}

export const nowText = (zone: Zone) => new Date(zone.now()).toISOString();

/** Rows of a table, or of several at one moment (`Row`s in id order). */
export async function rows(zone: Zone, table: string, where = "", params: unknown[] = []): Promise<Row[]> {
  const out: Row[] = [];
  for (let after = "";;) {
    const sql = `SELECT _record FROM "~${table}" WHERE _id > ? ${where ? `AND (${where})` : ""} ORDER BY _id LIMIT 2000`;
    const page = await zone.aiws.call<{ rows: unknown[][] }>("doc.query", { workspace_id: zone.workspace, sql, params: [after, ...params], max_rows: 5000 });
    const got = page.rows.map(([record]) => (typeof record === "string" ? JSON.parse(record) : record) as Row);
    out.push(...got);
    if (got.length < 2000) return out;
    after = got[got.length - 1].record_id;
  }
}

export async function row(zone: Zone, table: string, id: string): Promise<Row | null> {
  return (await rows(zone, table, "_id = ?", [id]))[0] ?? null;
}

/** A story's row and its shots as they are at one moment. */
export async function storyRows(zone: Zone, story: string, table: string, stories: string): Promise<{ row: Row; shots: Row[] } | null> {
  const sql = `SELECT 's' AS t, _record FROM "~${stories}" WHERE _id = ? UNION ALL SELECT 'x', _record FROM "~${table}"`;
  const page = await zone.aiws.call<{ rows: unknown[][] }>("doc.query", { workspace_id: zone.workspace, sql, params: [story], max_rows: 5000 });
  const all = page.rows.map(([t, record]) => [t, (typeof record === "string" ? JSON.parse(record) : record) as Row] as const);
  const head = all.find(([t]) => t === "s")?.[1];
  return head ? { row: head, shots: all.filter(([t]) => t === "x").map(([, r]) => r) } : null;
}

export async function commit(zone: Zone, operations: Op[], message: string, key: string = zone.id("ve-")): Promise<void> {
  await commitOps(zone.aiws as Parameters<typeof commitOps>[0], zone.workspace, operations as Parameters<typeof commitOps>[2], { message, idempotencyKey: key });
}

/** Somebody else wrote there first: a cell moved on, or the row is there already. */
export function isConflict(e: unknown): boolean {
  const { code, subCode, data } = (e ?? {}) as { code?: string; subCode?: string; data?: { errors?: { sub_code?: string }[] } };
  return code === "REVISION_CONFLICT" || [code, subCode, ...(data?.errors ?? []).map((x) => x.sub_code)].includes("ID_CONFLICT");
}

/** The person stopped the request: whatever is still coming in is let go. */
export class Stopped extends EditError {
  constructor() {
    super("stopped", "the person stopped this request; nothing more is written for it");
  }
}

export async function job(zone: Zone, id: string): Promise<Row> {
  const found = await row(zone, JOBS, id);
  if (!found) throw new EditError("no_request", `there is no request ${id} in ${zone.workspace}`);
  return found;
}

/** Write to a request: read now, so that a stop that came in between is seen and not written over. */
export async function mark(zone: Zone, id: string, values: Record<string, unknown>, more: Op[] = []): Promise<Row> {
  for (let attempt = 0;; attempt++) {
    const now = await job(zone, id);
    if (now.values.state === "stopped" && values.state !== "stopped") throw new Stopped();
    // the state is always written on what was read, also when it stays the same: a stop meanwhile is a conflict
    const operations = [...change(JOBS, now, { ...values, updated_at: nowText(zone) }), ...more];
    try {
      await commit(zone, operations, "video edit");
      return await job(zone, id);
    } catch (e) {
      if (!isConflict(e) || attempt >= 4 || more.length > 0) throw e;
      await zone.sleep(200 * (attempt + 1));
    }
  }
}

export interface RunOptions {
  /** The files the run reads: lent to this session until it is accepted. */
  files: FileRefLike[];
  /** Asked now and then while waiting; true ends the run. */
  stopped?: () => Promise<boolean>;
  started?: (runId: string) => Promise<void>;
  limitMs?: number;
}

/** One Workflow run, from asking to its result: the originals are lent only while it is taken in, a run the service
 * forgot (it keeps them in memory) is asked for again — what it had finished comes from its cache. */
export async function run<T>(zone: Zone, workflow: string, input: Record<string, unknown>, node: string[], options: RunOptions): Promise<T> {
  const files = options.files.map(({ entity_id, object_id }) => ({ entity_id, object_id }));
  const started = zone.now();
  for (let attempt = 0;; attempt++) {
    const id = await start(zone, workflow, input, files);
    await options.started?.(id);
    const done = await wait(zone, id, options, started);
    if (done === null) {
      if (attempt >= 2) throw new EditError("run_lost", `${workflow} was lost ${attempt + 1} times`, { run_id: id }, true);
      zone.say(`${workflow}: the service restarted, asking again`);
      continue;
    }
    if (done.status !== "completed") throw failure(workflow, id, done);
    if (done.delivery?.hold_error) throw new EditError("not_delivered", `the result of ${workflow} was not handed over: ${done.delivery.hold_error}`, { run_id: id }, true);
    for (const name of node) if (done.output[name]) return done.output[name] as T;
    throw new EditError("no_result", `${workflow} ended without a result`, { run_id: id, steps: Object.keys(done.output) });
  }
}

async function start(zone: Zone, workflow: string, input: Record<string, unknown>, files: { entity_id: string; object_id: string }[]): Promise<string> {
  for (let attempt = 0;; attempt++) {
    if (files.length) await zone.aiws.call("asset.grant_use", { workspace_id: zone.workspace, files }).catch((e) => { throw unusable(e); });
    try {
      return (await zone.workflow.createRun({ workflow_id: workflow, input, auto_start: true, ensure: true, wait_ms: 200 })).run_id;
    } catch (e) {
      // another run of this session may have just given the same loan back
      const refused = /cannot read|permission|denied/i.test((e as Error)?.message ?? "");
      if (!refused || attempt >= 2) throw e;
      await zone.sleep(500);
    } finally {
      if (files.length) await zone.aiws.call("asset.release_use", { workspace_id: zone.workspace, object_ids: [...new Set(files.map((f) => f.object_id))] }).catch((e) => zone.say(`the loan was not given back: ${(e as Error).message}`));
    }
  }
}

function unusable(e: unknown): Error {
  const { subCode, data } = (e ?? {}) as { subCode?: string; data?: { refused?: { index: number; entity_id: string; reason: string }[] } };
  if (subCode !== "ASSET_NOT_USABLE") return e as Error;
  const words: Record<string, string> = { export: "may be seen but not taken out", gone: "is no longer there, or is another file now", unreadable: "cannot be read", private: "is in a private folder" };
  return new EditError("file_not_usable", (data?.refused ?? []).map((r) => `file ${r.index + 1} (${r.entity_id}) ${words[r.reason] ?? r.reason}`).join("; "), { refused: data?.refused });
}

async function wait(zone: Zone, id: string, options: RunOptions, started: number): Promise<RunOutput | null> {
  const limit = options.limitMs ?? 3 * 3600_000;
  for (let poll = 500, n = 0;; poll = Math.min(poll * 1.5, 5000), n++) {
    let now: RunOutput;
    try {
      now = await zone.workflow.getRunOutput(id);
    } catch (e) {
      if (/not_found|not found/i.test(`${(e as { code?: string }).code} ${(e as Error).message}`)) return null;
      if (zone.now() - started > limit) throw e;
      await zone.sleep(5000);
      continue;
    }
    if (now.terminal) return now;
    if (n % 3 === 2 && await options.stopped?.()) {
      await zone.workflow.cancelRun({ run_id: id, reason: "stopped by the person" }).catch(() => undefined);
      throw new Stopped();
    }
    if (zone.now() - started > limit) {
      await zone.workflow.cancelRun({ run_id: id, reason: "too long" }).catch(() => undefined);
      throw new EditError("timeout", `run ${id} did not end in ${Math.round(limit / 60_000)} minutes`, { run_id: id }, true);
    }
    await zone.sleep(poll);
  }
}

const RETRY = ["interrupted", "environment_changed", "timeout", "internal", "input_unavailable"];
function failure(workflow: string, id: string, done: RunOutput): EditError {
  const [node, error] = Object.entries(done.node_errors ?? {})[0] ?? ["", done.run_error ?? {}];
  const code = (error as { code?: string }).code ?? "run_failed";
  return new EditError(code, `${workflow}: ${(error as { message?: string }).message ?? done.status}`, { run_id: id, step: node, details: (error as { details?: unknown }).details }, RETRY.includes(code));
}

/** A stored object as an asset of the Workspace, its id there. */
export async function bring(zone: Zone, obj_id: string): Promise<{ object_id: string; media_type: string; size: number }> {
  return await zone.aiws.call("asset.import_object", { workspace_id: zone.workspace, obj_id });
}
