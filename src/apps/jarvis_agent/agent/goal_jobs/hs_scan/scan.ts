// The Inbox scan of the HomeStation goal (duty `scan`, goal skill inbox_scan): batches of the owner's HomeStation
// Inbox, one model request each, and what the model found written back (HomeStation protocol: `scan.pending`,
// `scan.put`, `relations.put`, `events.put`). No inference of the goal's own: the goal tunes the constants and the
// prompt below in its own copy of this directory and installs that as a new version of the job.
//
// A batch asks, for every item:
// - each criterion it still lacks a verdict for (a rule with `scan`): hit or not, and why in one sentence;
// - for an item new since the last scan of relations (`relate`): how it relates to the other items of the batch and
//   to the recent ones (`same_event`, `follow_up`, `rebuts`, `same_story_revised`), and which event it is part of
//   (one of the recent events, or a new one with a title, a summary and what each item adds).
// A run goes on until the Inbox has nothing left, its time is up, or today's cap of items or tokens is reached
// (kept in `data/state.json`, by UTC day); what is left waits for the next run. Model tokens are paid from the
// goal's budget (`OPENDAN_MODEL_BUDGET`, recorded in `OPENDAN_USAGE_LOG` by the model client).

/** The logical model of the scan. */
export const MODEL = "llm.summarize";
/** Items a batch asks for (HomeStation gives at most 30). */
export const BATCH = 30;
/** Items scanned a day, and tokens spent a day, at most. */
export const DAILY_ITEMS = 600;
export const DAILY_SPEND = 600_000;
/** No new batch after this long: the job's timeout is 300 seconds. */
export const RUN_MS = 240_000;
export const STATE_FILE = "state.json";

export const PROMPT = `You sort new items of a person's reading inbox. You are given criteria, a batch of items, and for relating them the person's recent events and recent item titles. Answer with the JSON the schema asks for, nothing else.

Items, for each one:
- verdicts: one for every criterion the item lists in "check", and for no other. "hit" is true only when the item itself is about what the criterion describes; an item that only mentions one of its words is not a hit. Titles in a criterion's "not_these" are items the person removed as unwanted: an item like them is not a hit. "why": one short sentence that a reader understands without seeing the criterion: what in the item makes it a hit, or why it is not.
- relations: only for an item with "relate": true, to another item of the batch (i…) or to a recent one (p…), and only when you are sure. One relation per pair, the kind that fits best:
  - same_event: both report the same matter (the same incident, announcement, match, release);
  - follow_up: this item reports a later development of the other;
  - rebuts: this item disputes, corrects or contradicts the other;
  - same_story_revised: this item is the same report as the other, revised or published again.
  The same subject without the same matter is no relation. "why": what links them, in one short sentence.
An item without verdicts to give or relations to name may be left out of "items".

Events: group the items with "relate": true by matter.
- An item about the matter of an existing event (E…): that event ("event": its id), with its title and summary, changed only when the new items change them.
- A matter that at least two items share (two items of the batch, or one of them and a recent item p…) and that has no event yet: a new event ("event": ""), with a title of at most 12 words and a summary of one sentence; its members include the recent item.
- Every member has "adds": what this item adds to what was known before it, in one short sentence; for the first report of a matter, what happened.
- Items that belong to no matter stay out. An item is in one event at most.

Write every why, title, summary and adds in the language the criteria are written in; when there are no criteria, in the language of the existing events; otherwise in the language most items are written in.`;

const KINDS = ["same_event", "follow_up", "rebuts", "same_story_revised"] as const;
type RelationKind = (typeof KINDS)[number];

const text = { type: "string" };
export const SCHEMA = {
  type: "object",
  additionalProperties: false,
  required: ["items", "events"],
  properties: {
    items: {
      type: "array",
      items: {
        type: "object",
        additionalProperties: false,
        required: ["id", "verdicts", "relations"],
        properties: {
          id: text,
          verdicts: {
            type: "array",
            items: {
              type: "object",
              additionalProperties: false,
              required: ["rule", "hit", "why"],
              properties: { rule: text, hit: { type: "boolean" }, why: text },
            },
          },
          relations: {
            type: "array",
            items: {
              type: "object",
              additionalProperties: false,
              required: ["to", "kind", "why"],
              properties: { to: text, kind: { type: "string", enum: [...KINDS] }, why: text },
            },
          },
        },
      },
    },
    events: {
      type: "array",
      items: {
        type: "object",
        additionalProperties: false,
        required: ["event", "title", "summary", "members"],
        properties: {
          event: text,
          title: text,
          summary: text,
          members: {
            type: "array",
            items: {
              type: "object",
              additionalProperties: false,
              required: ["item", "adds"],
              properties: { item: text, adds: text },
            },
          },
        },
      },
    },
  },
};

// ── HomeStation (K9) ───────────────────────────────────────────────────────

export interface PendingRule {
  id: string;
  rev: number;
  criterion: string;
  negatives?: string[];
}

export interface PendingItem {
  obj_id: string;
  title: string;
  summary?: string;
  text?: string;
  source?: string;
  tags?: string[];
  at?: number;
  /** The rules this item still lacks a verdict of. */
  rules: string[];
  /** New since the last scan of relations. */
  relate: boolean;
}

export interface Pending {
  rules: PendingRule[];
  items: PendingItem[];
  context?: {
    events?: { id: string; title: string; summary: string; updated_at?: number }[];
    recent?: { obj_id: string; title: string; source?: string; at?: number }[];
  };
  /** Items still to scan, this batch included. */
  pending: number;
}

export interface Verdict {
  rule_id: string;
  rev: number;
  obj_id: string;
  hit: boolean;
  why: string;
}

export interface Relation {
  a: string;
  b: string;
  kind: RelationKind;
  why: string;
}

export interface EventPut {
  id?: string;
  title: string;
  summary: string;
  members: { obj_id: string; adds: string }[];
}

/** A HomeStation method of the owner's (`home` is added by the caller). */
export type Call = (method: string, params: Record<string, unknown>) => Promise<unknown>;

/** The model client of the buckyos-agent commands (`lib/model.ts`, `MeteredModel`). */
export interface Model {
  ask(request: {
    model: string;
    system: string;
    user: string;
    schema: { name: string; schema: unknown };
    traceId?: string;
  }): Promise<{ text: string }>;
  /** Tokens used through it so far. */
  tokens: number;
}

export interface Limits {
  batch: number;
  dailyItems: number;
  dailyTokens: number;
  runMs: number;
}

export interface ScanDeps {
  call: Call;
  model: Model;
  /** The job's `data/`. */
  dataDir: string;
  now?: () => number;
  limits?: Partial<Limits>;
  runId?: string;
}

export type Stop =
  | "done"
  | "time"
  | "daily_items"
  | "daily_tokens"
  | "budget"
  | "repeat"
  | "model_config"
  | "failed";

export interface Metrics {
  scanned: number;
  hits: number;
  relations: number;
  events: number;
  tokens: number;
  /** Items still to scan after this run; null when HomeStation was not reached. */
  pending: number | null;
  /** Why the run stopped. */
  stop: Stop;
}

export interface Outcome {
  summary: string;
  kind?: "transient" | "auth" | "program" | "budget";
  metrics: Metrics;
  /** The exit code. */
  code: number;
}

// ── one batch ──────────────────────────────────────────────────────────────

const clip = (value: unknown, max: number) => String(value ?? "").replace(/\s+/g, " ").trim().slice(0, max);
const day = (ms: number | undefined) => (typeof ms === "number" && ms > 0 ? new Date(ms).toISOString().slice(0, 16) : undefined);

interface Labels {
  rules: Map<string, PendingRule>;
  ruleLabel: Map<string, string>;
  items: Map<string, PendingItem>;
  events: Map<string, { id: string; title: string; summary: string }>;
  recent: Map<string, string>;
}

/** What the model is given: short labels instead of ids (`R1`, `i1`, `E1`, `p1`). */
export function modelInput(page: Pending): { input: unknown; labels: Labels } {
  const labels: Labels = { rules: new Map(), ruleLabel: new Map(), items: new Map(), events: new Map(), recent: new Map() };
  const known = new Map(page.rules.map((rule) => [rule.id, rule]));
  const criteria: unknown[] = [];
  for (const item of page.items) {
    for (const id of item.rules) {
      const rule = known.get(id);
      if (!rule || labels.ruleLabel.has(id)) continue;
      const label = `R${labels.ruleLabel.size + 1}`;
      labels.ruleLabel.set(id, label);
      labels.rules.set(label, rule);
      criteria.push({ rule: label, criterion: rule.criterion, ...(rule.negatives?.length ? { not_these: rule.negatives } : {}) });
    }
  }
  const inBatch = new Set(page.items.map((item) => item.obj_id));
  const items = page.items.map((item, n) => {
    const label = `i${n + 1}`;
    labels.items.set(label, item);
    return {
      id: label,
      title: item.title,
      ...(item.summary ? { summary: item.summary } : {}),
      ...(item.text ? { text: item.text } : {}),
      ...(item.source ? { source: item.source } : {}),
      ...(item.tags?.length ? { tags: item.tags } : {}),
      ...(day(item.at) ? { at: day(item.at) } : {}),
      check: item.rules.flatMap((id) => labels.ruleLabel.has(id) ? [labels.ruleLabel.get(id)!] : []),
      relate: item.relate,
    };
  });
  const relating = page.items.some((item) => item.relate);
  const events = relating
    ? (page.context?.events ?? []).map((event, n) => {
      const label = `E${n + 1}`;
      labels.events.set(label, event);
      return { id: label, title: event.title, summary: event.summary };
    })
    : [];
  const recent = relating
    ? (page.context?.recent ?? []).filter((entry) => !inBatch.has(entry.obj_id)).map((entry, n) => {
      const label = `p${n + 1}`;
      labels.recent.set(label, entry.obj_id);
      return { id: label, title: entry.title, ...(entry.source ? { source: entry.source } : {}), ...(day(entry.at) ? { at: day(entry.at) } : {}) };
    })
    : [];
  return { input: { criteria, items, events, recent }, labels };
}

export class AnswerError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "AnswerError";
  }
}

export interface Writes {
  verdicts: Verdict[];
  relations: Relation[];
  events: EventPut[];
  seen: string[];
  /** Verdicts the batch asked for and the answer did not give. */
  missing: number;
}

// deno-lint-ignore no-explicit-any
type Json = any;

/** The answer, back in HomeStation's ids; whatever names nothing of the batch is dropped. */
export function interpret(answer: string, labels: Labels): Writes {
  let parsed: Json;
  try {
    parsed = JSON.parse(answer);
  } catch {
    throw new AnswerError(`the answer is no JSON: ${clip(answer, 200)}`);
  }
  if (!parsed || !Array.isArray(parsed.items) || !Array.isArray(parsed.events)) {
    throw new AnswerError(`the answer lacks items or events: ${clip(answer, 200)}`);
  }
  const verdicts: Verdict[] = [];
  const relations: Relation[] = [];
  const given = new Set<string>();
  const pairs = new Set<string>();
  const target = (label: unknown) => {
    const key = String(label ?? "");
    return labels.items.get(key)?.obj_id ?? labels.recent.get(key);
  };
  for (const entry of parsed.items as Json[]) {
    const item = labels.items.get(String(entry?.id ?? ""));
    if (!item) continue;
    for (const v of Array.isArray(entry.verdicts) ? entry.verdicts : []) {
      const rule = labels.rules.get(String(v?.rule ?? ""));
      if (!rule || !item.rules.includes(rule.id) || typeof v.hit !== "boolean") continue;
      const key = `${item.obj_id}\n${rule.id}`;
      if (given.has(key)) continue;
      given.add(key);
      verdicts.push({ rule_id: rule.id, rev: rule.rev, obj_id: item.obj_id, hit: v.hit, why: clip(v.why, 300) });
    }
    if (!item.relate) continue;
    for (const r of Array.isArray(entry.relations) ? entry.relations : []) {
      const b = target(r?.to);
      const kind = KINDS.find((k) => k === r?.kind);
      if (!b || !kind || b === item.obj_id) continue;
      const pair = [item.obj_id, b].sort().join("\n");
      if (pairs.has(pair)) continue;
      pairs.add(pair);
      relations.push({ a: item.obj_id, b, kind, why: clip(r.why, 300) });
    }
  }
  const placed = new Set<string>();
  const events: EventPut[] = [];
  for (const e of parsed.events as Json[]) {
    const existing = e?.event ? labels.events.get(String(e.event)) : undefined;
    if (e?.event && !existing) continue;
    const members: EventPut["members"] = [];
    let fromBatch = 0;
    for (const m of Array.isArray(e.members) ? e.members : []) {
      const label = String(m?.item ?? "");
      const item = labels.items.get(label);
      const obj = item?.relate ? item.obj_id : labels.recent.get(label);
      if (!obj || placed.has(obj)) continue;
      placed.add(obj);
      if (item) fromBatch += 1;
      members.push({ obj_id: obj, adds: clip(m.adds, 300) });
    }
    if (!fromBatch || (!existing && members.length < 2)) {
      for (const m of members) placed.delete(m.obj_id);
      continue;
    }
    const title = clip(e.title, 120) || existing?.title || "";
    if (!title) continue;
    events.push({
      ...(existing ? { id: existing.id } : {}),
      title,
      summary: clip(e.summary, 500) || existing?.summary || "",
      members,
    });
  }
  let missing = 0;
  for (const item of labels.items.values()) {
    for (const id of item.rules) if (labels.ruleLabel.has(id) && !given.has(`${item.obj_id}\n${id}`)) missing += 1;
  }
  const seen = [...labels.items.values()].filter((item) => item.relate).map((item) => item.obj_id);
  return { verdicts, relations, events, seen, missing };
}

// ── failures ───────────────────────────────────────────────────────────────

interface Failure {
  name?: string;
  kind?: string;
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

const modelKind = (err: unknown) => {
  const f = (err ?? {}) as Failure;
  return f.name === "ModelError" ? f.kind : f.name === "AnswerError" ? "failed" : undefined;
};

class CallError extends Error {
  constructor(readonly method: string, readonly failure: unknown) {
    super(`${method}: ${(failure as Error | null)?.message ?? String(failure)}`);
  }
}

// ── the day's account ──────────────────────────────────────────────────────

interface DayState {
  schema: "hs-scan.state/1";
  /** UTC date. */
  day: string;
  items: number;
  tokens: number;
}

async function loadDay(dataDir: string, today: string): Promise<DayState> {
  try {
    const kept = JSON.parse(await Deno.readTextFile(`${dataDir}/${STATE_FILE}`));
    if (kept?.schema === "hs-scan.state/1" && kept.day === today) {
      return { schema: kept.schema, day: today, items: Number(kept.items) || 0, tokens: Number(kept.tokens) || 0 };
    }
  } catch {
    // none yet, or unreadable: a new day
  }
  return { schema: "hs-scan.state/1", day: today, items: 0, tokens: 0 };
}

async function saveDay(dataDir: string, state: DayState) {
  const path = `${dataDir}/${STATE_FILE}`;
  await Deno.writeTextFile(`${path}.tmp`, JSON.stringify(state));
  await Deno.rename(`${path}.tmp`, path);
}

// ── the run ────────────────────────────────────────────────────────────────

const STOPPED: Record<Stop, string> = {
  done: "the Inbox has nothing more to scan",
  time: "the run's time is up",
  daily_items: "today's cap of items",
  daily_tokens: "today's cap of tokens",
  budget: "the goal's model budget is used up",
  repeat: "the model left the same items unanswered twice",
  model_config: "no model can be used for the scan",
  failed: "it failed",
};

export async function scan(deps: ScanDeps): Promise<Outcome> {
  const limits: Limits = { batch: BATCH, dailyItems: DAILY_ITEMS, dailyTokens: DAILY_SPEND, runMs: RUN_MS, ...deps.limits };
  const now = deps.now ?? Date.now;
  const started = now();
  const today = new Date(started).toISOString().slice(0, 10);
  const account = await loadDay(deps.dataDir, today);
  const tokensBefore = deps.model.tokens;
  const tokensToday = account.tokens;
  // Every token of the run counts for the day, those of a batch that failed too.
  const count = () => account.tokens = tokensToday + deps.model.tokens - tokensBefore;
  const metrics: Metrics = { scanned: 0, hits: 0, relations: 0, events: 0, tokens: 0, pending: null, stop: "done" };
  const asked = new Set<string>();
  const answered = new Set<string>();
  let slowest = 0;
  let pages = 0;

  const call = async (method: string, params: Record<string, unknown>) => {
    try {
      return (await deps.call(method, params)) as Json;
    } catch (err) {
      throw new CallError(method, err);
    }
  };
  const end = (stop: Stop, extra: { kind?: Outcome["kind"]; code?: number; why?: string } = {}): Outcome => {
    metrics.stop = stop;
    metrics.tokens = deps.model.tokens - tokensBefore;
    const what = `scanned ${metrics.scanned} item(s): ${metrics.hits} hit(s), ${metrics.relations} relation(s), ${metrics.events} event(s), ${metrics.tokens} token(s)`;
    const left = metrics.pending === null ? "" : `; ${metrics.pending} waiting`;
    const why = extra.why ? `: ${extra.why}` : "";
    return {
      summary: `${what}${left} (stopped: ${STOPPED[stop]}${why})`,
      ...(extra.kind ? { kind: extra.kind } : {}),
      metrics,
      code: extra.code ?? 0,
    };
  };
  // Stopped before any page: what is waiting still counts for the check.
  const peek = async () => {
    if (pages > 0) return;
    try {
      metrics.pending = Number((await call("scan.pending", { limit: 1 }))?.pending) || 0;
    } catch {
      metrics.pending = null;
    }
  };

  try {
    for (;;) {
      if (account.items >= limits.dailyItems) {
        await peek();
        return end("daily_items");
      }
      if (account.tokens >= limits.dailyTokens) {
        await peek();
        return end("daily_tokens");
      }
      if (pages > 0 && now() - started + slowest > limits.runMs) return end("time");
      const limit = Math.min(limits.batch, limits.dailyItems - account.items);
      const page = (await call("scan.pending", { limit })) as Pending;
      pages += 1;
      const items = Array.isArray(page?.items) ? page.items : [];
      metrics.pending = Number(page?.pending) || items.length;
      if (!items.length) {
        metrics.pending = 0;
        return end("done");
      }
      const revs = new Map((page.rules ?? []).map((rule) => [rule.id, rule.rev]));
      const keysOf = (item: PendingItem) => [
        ...item.rules.map((id) => `${item.obj_id}\n${id}\n${revs.get(id)}`),
        ...(item.relate ? [`${item.obj_id}\nrelate`] : []),
      ];
      const fresh = items.filter((item) => keysOf(item).some((key) => !asked.has(key)));
      if (!fresh.length) {
        const again = items.flatMap(keysOf).filter((key) => answered.has(key));
        if (again.length) {
          return end("failed", {
            kind: "program",
            code: 1,
            why: `HomeStation gave ${again.length} answer(s) of this run back as still to scan (e.g. ${again[0].replace(/\n/g, " ")}): scan.put did not take them`,
          });
        }
        return end("repeat");
      }
      const batch: Pending = { ...page, items: fresh };
      const { input, labels } = modelInput(batch);
      const t0 = now();
      let writes: Writes | null = null;
      for (let attempt = 1; !writes; attempt++) {
        try {
          const answer = await deps.model.ask({
            model: MODEL,
            system: PROMPT,
            user: JSON.stringify(input),
            schema: { name: "inbox_scan", schema: SCHEMA },
            ...(deps.runId ? { traceId: `${deps.runId}-${pages}-${attempt}` } : {}),
          });
          writes = interpret(answer.text, labels);
        } catch (err) {
          const kind = modelKind(err);
          const why = (err as Error).message;
          if (kind === "budget") return end("budget", { why });
          if (kind === "config") return end("model_config", { kind: "budget", code: 1, why });
          if (kind === "transient") return end("failed", { kind: "transient", code: 1, why });
          if (kind === "failed" && attempt < 2) continue;
          if (kind === "failed") return end("failed", { kind: "program", code: 1, why: `twice: ${why}` });
          throw err;
        }
      }
      for (const item of fresh) for (const key of keysOf(item)) asked.add(key);
      if (writes.relations.length) {
        const r = await call("relations.put", { relations: writes.relations });
        metrics.relations += Number(r?.written ?? writes.relations.length) || 0;
      }
      if (writes.events.length) {
        const r = await call("events.put", { events: writes.events });
        metrics.events += Array.isArray(r?.events) ? r.events.length : writes.events.length;
      }
      if (writes.verdicts.length || writes.seen.length) {
        await call("scan.put", { verdicts: writes.verdicts, seen: writes.seen });
      }
      for (const v of writes.verdicts) answered.add(`${v.obj_id}\n${v.rule_id}\n${v.rev}`);
      for (const obj of writes.seen) answered.add(`${obj}\nrelate`);
      const done = new Set([...writes.verdicts.map((v) => v.obj_id), ...writes.seen]);
      metrics.scanned += done.size;
      metrics.hits += writes.verdicts.filter((v) => v.hit).length;
      metrics.pending = Math.max(0, metrics.pending - fresh.length);
      account.items += fresh.length;
      count();
      await saveDay(deps.dataDir, account);
      slowest = Math.max(slowest, now() - t0);
    }
  } catch (err) {
    if (err instanceof CallError) {
      const kind = callKind(err.failure);
      return end("failed", { kind, code: 1, why: `HomeStation ${err.message}` });
    }
    return end("failed", { kind: "program", code: 1, why: (err as Error)?.message ?? String(err) });
  } finally {
    count();
    await saveDay(deps.dataDir, account).catch(() => {});
  }
}

/** A run that could not even start (no tools, no runtime). */
export function failure(step: string, err: unknown, kind: Outcome["kind"] = "transient"): Outcome {
  return {
    summary: `${step}: ${(err as Error | null)?.message ?? String(err)}`,
    kind,
    metrics: { scanned: 0, hits: 0, relations: 0, events: 0, tokens: 0, pending: null, stop: "failed" },
    code: 1,
  };
}
