// Duty `topics` of the HomeStation goal (goal skill topic_desk): the Topics the owner handed to the Agent (HomeStation
// Threads whose `follow` is set), each one looked at without a model, so that the goal's check can tell when an issue
// is due, when a Topic kept on one canvas has news, and when someone wrote on its paper. Nothing is written: the job
// reads HomeStation (`threads.list`, `reading.list`, `inbox.search`), the notes on the paper (`buckyos aiws notes`) and
// what the goal recorded on its desk.
//
// The desk is this job's working directory (its `data/`, kept across versions): `topics/<thread id>/` holds the goal's
// `TOPIC.md`, `issues/<key>.md` and `log.jsonl`, one line per issue or update done or skipped (`{key, at, mode, …}`)
// and per look at the notes alone (`{at, mode: "notes", …}`).
//
// Result line `metrics`:
//   followed  Threads that have `follow`
//   topics    one entry per followed Thread:
//     thread, name, mode (issue | living), template
//     paper     {workspace_id, folder} or null (no issue yet)
//     last_at   the latest of `follow.last.at` and the last issue or update in log.jsonl (ms), null before the first
//     keys      the keys of the last issues and updates in log.jsonl and `follow.last.key`: done or skipped
//     new       items that joined the Thread since last_at (since following began before the first), plus Inbox items
//               tagged `topic:<thread id>` since then; null when HomeStation did not answer for it
//     unread    of the Thread's newest 50 items, those the owner never opened; null likewise
//     items     items in the Thread; null likewise
//     notes     comments on the paper's canvases (flow canvases: on a Block or a passage) made or changed by anyone
//               but this Agent since the last line of log.jsonl (an issue, an update, or a look at the notes alone:
//               `mode: notes`) or last_at;
//               null without a paper, or when AI Workspace did not answer
//     due       issue: {key, at} of the last issue time at or before this run (key `yyyymmdd-hhmm` on the wall clock
//               of `schedule.timezone`); null for living, without one, or when that time came before following
//               began (`follow.since`)
//     next      issue: {key, at} of the next issue time after this run
//     key       issue: due.key; living: the key an update now takes, `yyyymmdd-hhmm` in UTC of when the newest new
//               item joined (before the first update: the newest item), null with nothing new
//     error     what could not be read for this Topic (the rest is still there)

import { type Cron, type Issue, lastIssue, nextIssue, parseCron, utcKey } from "./cron.ts";

/** The goal's desk under the working directory. */
export const DESK = "topics";
/** Lines of log.jsonl whose keys count as done. */
export const KEYS = 8;
/** Items of a Thread looked at for `unread`; new items looked at for the living key. */
export const WINDOW = 50;
/** Inbox items looked at for the Topic's tag. */
export const TAGGED = 100;

// deno-lint-ignore no-explicit-any
type Json = any;

/** A HomeStation method of the owner's (`home` is added by the caller). */
export type Call = (method: string, params: Record<string, unknown>) => Promise<unknown>;

export interface Paper {
  workspace_id: string;
  folder: string;
}

/** Notes on the canvases under the paper's folder changed after `since` by others than this Agent. */
export type Notes = (paper: Paper, since: number) => Promise<number>;

export interface Deps {
  call: Call;
  notes: Notes;
  /** The job's `data/`. */
  dataDir: string;
  now?: () => number;
}

export interface Topic {
  thread: string;
  name: string;
  mode: "issue" | "living";
  template: string;
  paper: Paper | null;
  last_at: number | null;
  keys: string[];
  new: number | null;
  unread: number | null;
  items: number | null;
  notes: number | null;
  due: Issue | null;
  next: Issue | null;
  key: string | null;
  error?: string;
}

export interface Metrics {
  followed: number;
  /** null when HomeStation was not reached. */
  topics: Topic[] | null;
}

export interface Outcome {
  summary: string;
  kind?: "transient" | "auth" | "program";
  metrics: Metrics;
  code: number;
}

interface Failure {
  name?: string;
  code?: string;
  message?: string;
  data?: { status?: number } | null;
}

const AUTH_CODES = ["forbidden", "no_permission", "permission_denied", "access_denied", "invalid_token", "token_expired", "unauthorized"];

/** How a failed HomeStation call counts. */
export function callKind(err: unknown): "auth" | "transient" | "program" {
  const f = (err ?? {}) as Failure;
  const message = String(f.message ?? err);
  const status = typeof f.data?.status === "number" ? f.data.status : undefined;
  if (message.includes("homestation.agentNotAllowed") || AUTH_CODES.includes(f.code ?? "") || /no permission|forbidden/i.test(message)) {
    return "auth";
  }
  if (status === 401 || status === 403) return "auth";
  if (
    f.code === "transport" || f.code === "timeout" || err instanceof TypeError ||
    (f.code === "http_error" && (status === 408 || status === 429 || (status ?? 0) >= 500))
  ) {
    return "transient";
  }
  return "program";
}

const say = (err: unknown) => String((err as Error | null)?.message ?? err).replace(/\s+/g, " ").slice(0, 200);

interface Line {
  key?: string;
  at: number;
  mode?: string;
}

/** The lines of the Topic's log.jsonl (the tail of a long one). */
async function readLog(dataDir: string, thread: string): Promise<Line[]> {
  let text = "";
  try {
    const file = await Deno.open(`${dataDir}/${DESK}/${thread}/log.jsonl`);
    try {
      const size = (await file.stat()).size;
      const from = Math.max(0, size - 64 * 1024);
      await file.seek(from, Deno.SeekMode.Start);
      const buf = new Uint8Array(size - from);
      let read = 0;
      while (read < buf.length) {
        const n = await file.read(buf.subarray(read));
        if (n === null) break;
        read += n;
      }
      text = new TextDecoder().decode(buf.subarray(0, read));
    } finally {
      file.close();
    }
  } catch {
    return [];
  }
  const out: Line[] = [];
  for (const line of text.split("\n")) {
    try {
      const entry = JSON.parse(line);
      if (typeof entry?.at !== "number") continue;
      out.push({ at: entry.at, ...(typeof entry.key === "string" && entry.key ? { key: entry.key } : {}), ...(typeof entry.mode === "string" ? { mode: entry.mode } : {}) });
    } catch {
      // a partial first line of the tail, or a line that is no record
    }
  }
  return out;
}

const admitted = (page: Json) =>
  Object.values((page?.meta ?? {}) as Record<string, { admitted_at?: number }>)
    .map((m) => m?.admitted_at)
    .filter((t): t is number => typeof t === "number");

async function topicOf(thread: Json, deps: Deps, now: number): Promise<Topic> {
  const f = thread.follow;
  const id = String(thread.id);
  const errors: string[] = [];
  const log = await readLog(deps.dataDir, id);
  // A look at the notes alone (`mode: notes`) is no issue or update: it counts for the notes only.
  const updates = log.filter((l) => l.mode !== "notes");
  const lastAt = Math.max(f.last?.at ?? 0, updates.at(-1)?.at ?? 0) || null;
  const keys = [...new Set([...updates.filter((l) => l.key).slice(-KEYS).map((l) => l.key!), ...(f.last?.key ? [f.last.key] : [])])];
  const since = lastAt ?? f.since ?? 0;
  const notesSince = Math.max(since, log.at(-1)?.at ?? 0);
  const paper: Paper | null = f.paper?.workspace_id && f.paper?.folder ? { workspace_id: f.paper.workspace_id, folder: f.paper.folder } : null;
  const topic: Topic = {
    thread: id,
    name: String(thread.name ?? "").slice(0, 60),
    mode: f.mode === "living" ? "living" : "issue",
    template: String(f.template ?? ""),
    paper,
    last_at: lastAt,
    keys,
    new: null,
    unread: null,
    items: null,
    notes: null,
    due: null,
    next: null,
    key: null,
  };
  if (topic.mode === "issue") {
    const tz = f.schedule?.timezone ?? "UTC";
    let cron: Cron | null = null;
    try {
      cron = f.schedule?.cron ? parseCron(f.schedule.cron) : null;
      if (cron) {
        // An issue time from before following began is no issue of this Topic: none is due yet.
        const due = lastIssue(cron, tz, now);
        topic.due = due && due.at >= (f.since ?? 0) ? due : null;
        topic.next = nextIssue(cron, tz, now);
        topic.key = topic.due?.key ?? null;
      } else errors.push(`schedule: no cron the job reads (${JSON.stringify(f.schedule?.cron ?? null)})`);
    } catch (err) {
      errors.push(`schedule: ${say(err)} (timezone ${tz})`);
    }
  }
  try {
    const fresh = (await deps.call("reading.list", { list: id, since, limit: WINDOW })) as Json;
    const recent = (await deps.call("reading.list", { list: id, limit: WINDOW })) as Json;
    const tagged = ((await deps.call("inbox.search", { query: `topic:${id}`, since, limit: TAGGED })) as Json)?.items ?? [];
    const mine = (tagged as Json[]).filter((i) => Array.isArray(i?.tags) && i.tags.includes(`topic:${id}`));
    topic.new = (Number(fresh?.total) || 0) + mine.length;
    topic.items = Number(recent?.total) || 0;
    topic.unread = Object.values((recent?.meta ?? {}) as Record<string, { opened_at?: number }>).filter((m) => !m?.opened_at).length;
    if (topic.mode === "living") {
      const arrived = [...admitted(fresh), ...mine.map((i: Json) => i.at).filter((t: unknown): t is number => typeof t === "number")];
      const newest = arrived.length ? Math.max(...arrived) : lastAt === null ? Math.max(0, ...admitted(recent)) : 0;
      topic.key = newest > 0 ? utcKey(newest) : null;
    }
  } catch (err) {
    errors.push(`HomeStation: ${say(err)}`);
  }
  if (paper) {
    try {
      topic.notes = await deps.notes(paper, notesSince);
    } catch (err) {
      errors.push(`notes: ${say(err)}`);
    }
  }
  if (errors.length) topic.error = errors.join("; ");
  return topic;
}

function line(t: Topic): string {
  const parts: string[] = [t.mode];
  if (t.due) parts.push(`due ${t.due.key}${t.keys.includes(t.due.key) ? " done" : ""}`);
  if (t.new !== null) parts.push(`${t.new} new`);
  if (t.notes) parts.push(`${t.notes} note(s)`);
  if (t.error) parts.push(`error: ${t.error}`);
  return `${t.thread} (${parts.join(", ")})`;
}

export async function topicScan(deps: Deps): Promise<Outcome> {
  const now = (deps.now ?? Date.now)();
  let threads: Json[];
  try {
    threads = (((await deps.call("threads.list", {})) as Json)?.threads ?? []) as Json[];
  } catch (err) {
    const kind = callKind(err);
    return { summary: `HomeStation threads.list: ${say(err)}`, kind, metrics: { followed: 0, topics: null }, code: 1 };
  }
  const followed = threads.filter((t) => t?.follow && typeof t.id === "string");
  const topics: Topic[] = [];
  for (const thread of followed) topics.push(await topicOf(thread, deps, now));
  const metrics: Metrics = { followed: followed.length, topics };
  if (!followed.length) return { summary: "no Topic is followed", metrics, code: 0 };
  const summary = `${followed.length} Topic(s) followed: ${topics.map(line).join("; ")}`;
  if (topics.every((t) => t.new === null)) return { summary, kind: "transient", metrics, code: 1 };
  return { summary, metrics, code: 0 };
}

/** A run that could not even start (no tools, no runtime). */
export function failure(step: string, err: unknown, kind: Outcome["kind"] = "transient"): Outcome {
  return { summary: `${step}: ${say(err)}`, kind, metrics: { followed: 0, topics: null }, code: 1 };
}

/**
 * The notes on a paper as `buckyos aiws notes` lists them (the command the goal reads them with), without those of
 * `agent` (this Agent's DID).
 */
export function cliNotes(agent: string | undefined, program = "buckyos"): Notes {
  return async (paper, since) => {
    const out = await new Deno.Command(program, {
      args: ["aiws", "notes", paper.folder, "--workspace", paper.workspace_id, "--since", String(since)],
      stdin: "null",
      stdout: "piped",
      stderr: "piped",
    }).output();
    const text = new TextDecoder().decode(out.stdout).trim();
    let envelope: Json;
    try {
      envelope = JSON.parse(text.split("\n").at(-1) ?? "");
    } catch {
      throw new Error(`buckyos aiws notes exited ${out.code}: ${new TextDecoder().decode(out.stderr).trim().slice(0, 200) || text.slice(0, 200)}`);
    }
    if (!envelope?.ok) throw new Error(`buckyos aiws notes: ${envelope?.error?.code ?? "?"} ${envelope?.error?.message ?? ""}`.trim());
    const notes = (envelope.data?.notes ?? []) as Json[];
    return notes.filter((n) => !agent || n?.author !== agent).length;
  };
}
