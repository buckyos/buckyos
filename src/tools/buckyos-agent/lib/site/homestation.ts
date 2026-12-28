// The owner's HomeStation as the Spider library talks to it (Spider Library
// Protocol §5.4–§5.6): `capture.put`, `capture.held`, `sources.list` and
// `rules.*` of `/kapi/homestation`, called with the Agent's session and
// `home: <owner>`.

import { errorCode } from "../reflow.ts";
import type { FeedObject, SourceNeeds } from "./types.ts";

export interface Capture {
  object: FeedObject;
  spider: { source: string; source_title: string; needs: SourceNeeds; article: string; url: string };
  /** The noun the FeedObject wraps (`cyprod`, `cyevent`, …), checked and kept by HomeStation with it. */
  wrapped?: { obj_type: string; object: unknown };
}

export interface CaptureResult {
  obj_id: string;
  state: "new" | "exists" | "replaced";
  replaced: string | null;
}

/** A source of HomeStation's own, as `sources.list` gives it. */
export interface HsSource {
  id: string;
  name: string;
  kind: string;
  url?: string;
  paused?: boolean;
  lastSuccessAt?: number | null;
  lastError?: { at?: number; reason?: string } | null;
  createdAt?: number;
}

/** A filtering rule of HomeStation (spider-garden TODO §3.12 K6). */
export interface Rule {
  id?: string;
  list: string;
  when: {
    sources?: string[];
    publishers?: string[];
    tags_all?: string[];
    tags_any?: string[];
    keywords_any?: string[];
    exclude_keywords?: string[];
    within_days?: number;
  };
  scan?: { criterion: string } | null;
  by?: string;
  rev?: number;
  updated_at?: number;
}

export interface RuleTest {
  hits: { obj_id: string; title: string; source: string; why: string; pending?: boolean }[];
  total: number;
  need_scan: number;
}

export interface HomeStation {
  put(capture: Capture): Promise<CaptureResult>;
  /**
   * Of `objIds`, those still held: FeedObjects in a reading list, saved, read later or liked, and what those
   * show (a picture card made from an article shows the article's picture).
   */
  held(objIds: string[]): Promise<string[]>;
  sources(): Promise<HsSource[]>;
  rules: {
    list(list?: string): Promise<Rule[]>;
    put(rule: Rule): Promise<{ rule: Rule; backfilled: number }>;
    test(rule: Rule): Promise<RuleTest>;
    delete(id: string): Promise<boolean>;
  };
}

/** The most ids one `capture.held` takes. */
export const MAX_HELD_ASK = 500;
const CALL_TIMEOUT_MS = 30_000;

interface Rpc {
  call(method: string, params: unknown): Promise<unknown>;
}

/** A sync is not held up by a HomeStation that does not answer: such a call fails like one that cannot reach it. */
export function homestation(rpc: Rpc, home: string, timeoutMs = CALL_TIMEOUT_MS): HomeStation {
  const call = async (method: string, params: Record<string, unknown>): Promise<unknown> => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<never>((_, reject) => {
      timer = setTimeout(
        () => reject(Object.assign(new Error(`${method}: HomeStation did not answer in ${timeoutMs} ms`), { code: "timeout" })),
        timeoutMs,
      );
    });
    try {
      return await Promise.race([rpc.call(method, { home, ...params }), late]);
    } finally {
      clearTimeout(timer);
    }
  };
  return {
    put: async (capture) => await call("capture.put", { ...capture }) as CaptureResult,
    held: async (objIds) => {
      const held: string[] = [];
      for (let i = 0; i < objIds.length; i += MAX_HELD_ASK) {
        const answer = await call("capture.held", { obj_ids: objIds.slice(i, i + MAX_HELD_ASK) }) as { held?: string[] };
        held.push(...answer.held ?? []);
      }
      return held;
    },
    sources: async () => ((await call("sources.list", {})) as { sources?: HsSource[] }).sources ?? [],
    rules: {
      list: async (list) => ((await call("rules.list", list ? { list } : {})) as { rules?: Rule[] }).rules ?? [],
      put: async (rule) => await call("rules.put", { rule }) as { rule: Rule; backfilled: number },
      test: async (rule) => await call("rules.test", { rule }) as RuleTest,
      delete: async (id) => ((await call("rules.delete", { id })) as { ok?: boolean }).ok === true,
    },
  };
}

/** HomeStation turned this one object down: sending it again brings the same answer. */
export function refusedObject(err: unknown): boolean {
  return errorCode(err) === "bad_request" || /\bbad_request: /.test((err as Error | null)?.message ?? "");
}

// ── site rules ─────────────────────────────────────────────────────────────

const CONDITIONS = ["sources", "publishers", "tags_all", "tags_any", "keywords_any", "exclude_keywords"] as const;

/** A rule of `list` that takes everything of `source`: no other condition, no scan. */
export function feedsSource(rule: Rule, list: string, source: string): boolean {
  const when = rule.when ?? {};
  return rule.list === list && !rule.scan && (when.sources ?? []).includes(source) &&
    CONDITIONS.every((field) => field === "sources" || !(when[field] ?? []).length);
}

/**
 * `site rules feed`: the articles of `source` go into the default Feed. A rule
 * that does so already is left as it is.
 */
export async function feedRule(
  hs: HomeStation,
  source: string,
): Promise<{ rule: Rule; backfilled: number; existed: boolean }> {
  const existing = (await hs.rules.list("feed")).find((rule) => feedsSource(rule, "feed", source));
  if (existing) return { rule: existing, backfilled: 0, existed: true };
  const put = await hs.rules.put({ list: "feed", when: { sources: [source] }, by: "agent" });
  return { ...put, existed: false };
}

export function describeRule(rule: Rule): string {
  const when = rule.when ?? {};
  const parts: string[] = CONDITIONS.flatMap((field) => (when[field] ?? []).length ? [`${field}: ${when[field]!.join(", ")}`] : []);
  if (when.within_days !== undefined) parts.push(`within ${when.within_days} day(s)`);
  if (rule.scan?.criterion) parts.push(`scan: ${rule.scan.criterion}`);
  return `${rule.id ?? "(new)"} → ${rule.list}  ${parts.join("; ") || "no condition"}${
    rule.by ? `  (by ${rule.by}${rule.rev ? `, rev ${rule.rev}` : ""})` : ""
  }`;
}

export function describeRuleTest(test: RuleTest): string {
  return [
    `${test.total} object(s) match now${test.hits.length < test.total ? `, ${test.hits.length} shown` : ""}; ${test.need_scan} wait for a scan`,
    ...test.hits.map((hit) => `${hit.obj_id}  ${hit.source}  ${hit.title} — ${hit.why}${hit.pending ? " (waits for a scan)" : ""}`),
  ].join("\n");
}

// ── site hs-sources ────────────────────────────────────────────────────────

const HOUR_MS = 3_600_000;
const FAILING_MS = 6 * HOUR_MS;
const LONG_FAILING_MS = 72 * HOUR_MS;
const MAX_FAILING = 20;
/** The kinds HomeStation fetches by itself (`spider.rs`). */
const FETCHED_KINDS = ["rss", "website"];

export interface FailingSource {
  id: string;
  title: string;
  kind: string;
  since: number;
  error: string;
}

export interface HsSourcesMetrics {
  sources: number;
  failing_6h: number;
  failing_3d: number;
  failing: FailingSource[];
}

/**
 * The sources HomeStation fetches by itself, and those that have failed for
 * more than 6 hours. A source fails from its last success on; one that never
 * fetched, from when it was made, or else from when this job first saw it
 * failing (`seen`, kept in the job's `data/`).
 */
export function hsSourcesReport(
  listed: HsSource[],
  now: number,
  seen: Record<string, number>,
): { metrics: HsSourcesMetrics; seen: Record<string, number>; summary: string } {
  const fetched = listed.filter((source) => FETCHED_KINDS.includes(source.kind));
  const next: Record<string, number> = {};
  const failing: FailingSource[] = [];
  for (const source of fetched) {
    if (source.paused || !source.lastError) continue;
    let since = source.lastSuccessAt ?? source.createdAt;
    if (since == null) since = next[source.id] = seen[source.id] ?? source.lastError.at ?? now;
    failing.push({ id: source.id, title: source.name, kind: source.kind, since, error: source.lastError.reason ?? "" });
  }
  failing.sort((a, b) => a.since - b.since || (a.id < b.id ? -1 : 1));
  const long = failing.filter((source) => now - source.since > FAILING_MS);
  const metrics: HsSourcesMetrics = {
    sources: fetched.length,
    failing_6h: long.length,
    failing_3d: long.filter((source) => now - source.since > LONG_FAILING_MS).length,
    failing: long.slice(0, MAX_FAILING),
  };
  const hours = (ms: number) => Math.floor((now - ms) / HOUR_MS);
  const summary = [
    `HomeStation fetches ${metrics.sources} source(s); ${metrics.failing_6h} failing for more than 6 hours, ${metrics.failing_3d} for more than 3 days`,
    ...metrics.failing.map((source) =>
      `${source.id}  ${source.kind}  ${source.title}  failing for ${hours(source.since)}h: ${source.error}`
    ),
  ].join("\n");
  return { metrics, seen: next, summary };
}
