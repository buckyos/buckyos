// Check of the built-in HomeStation goal (its initial version: the goal may rewrite it with
// `agent-session goal check set`).
//
// The host runs it before any model call. The goal's routine is its jobs; the check answers `run: true` only when
// a duty needs judgement, and `reason` names the duty:
// - scan (goal skill inbox_scan; job hs-scan, which scans the owner's HomeStation Inbox every 10 minutes):
//   - the job failed FAILURES times in a row: once per installed version, so a repair that does not work wakes
//     the goal again;
//   - a backlog: HomeStation kept more than BACKLOG_ITEMS items waiting for the scan in every run seen for
//     BACKLOG_HOURS (BACKLOG_RUNS runs at least), or today's cap of the job stopped it on CAP_DAYS days in a row.
//     A rule whose `when` lets too much through, or a cap too low for what arrives: once, and again after
//     REMIND_DAYS while it lasts.
//   Anything else is the job's: a backlog that the next runs clear, a run stopped by the goal's own budget.
// - topics (goal skill topic_desk; job topic-scan, which looks at the Topics the owner handed over every 15 minutes:
//   `metrics.topics`, one entry per Topic), for one Topic at a time, `topics: <thread id> <what>`:
//   - issue (a new canvas per issue): its time has come (`due` or `next` at or before the slot), the goal has not
//     done or skipped it (its key is not in `keys`), and it is less than ISSUE_LATE_MS late. Later it is missed:
//     never made up for, named in the Topic's next reason;
//   - living (one canvas): LIVING_NEW new items or more, or one and LIVING_QUIET_MS since the last update, or the
//     first update of a Topic whose Thread has items; the update's `key` not done or skipped yet;
//   - notes: someone wrote on the Topic's paper since the goal last looked; at most once per NOTES_EVERY_MS;
//   - the job failed FAILURES times in a row: once per installed version.
//   An issue or update the goal was woken for and that a run of the job after the activation still finds undone
//   wakes it RETRIES more time(s), then waits for the next one.
// One reason per activation: an issue that is due first, then scan, then the other topics; the rest come at the next
// check. It reads only `ctx.jobs` (and `ctx.last_inference_at_ms`).

const JOB = "hs-scan";
const FAILURES = 3;
const BACKLOG_ITEMS = 200;
const BACKLOG_HOURS = 12;
const BACKLOG_RUNS = 3;
const CAP_DAYS = 3;
const REMIND_DAYS = 3;
const HOUR_MS = 3600 * 1000;
const DAY_MS = 24 * HOUR_MS;
const KEEP_DAYS = 14;

const TOPIC_JOB = "topic-scan";
const ISSUE_LATE_MS = 2 * HOUR_MS;
const LIVING_NEW = 3;
const LIVING_QUIET_MS = DAY_MS;
const NOTES_EVERY_MS = DAY_MS;
const RETRIES = 1;
const MISSED_KEEP = 5;

type Run = { run_id?: string; status: string; kind?: string; summary?: string; metrics?: Record<string, unknown> | null; ended_at_ms: number };
type Job = { job_id: string; version: number; enabled: boolean; failures: number; last_run?: Run | null };
type Ctx = { slot_ms: number; last_inference_at_ms?: number | null; jobs?: Job[] };
type ScanState = {
  /** The last run looked at. */
  run_at?: number;
  /** Since when every run left a backlog, and how many runs did. */
  high_since?: number;
  high_runs?: number;
  /** UTC days on which the daily cap stopped a run. */
  cap_days?: string[];
  told_backlog_at?: number;
  told_failing?: number;
};
type Issue = { key: string; at: number };
/** One entry of the topic-scan job's `metrics.topics`. */
type Topic = {
  thread: string;
  mode: "issue" | "living";
  template?: string;
  last_at?: number | null;
  keys?: string[];
  new?: number | null;
  unread?: number | null;
  items?: number | null;
  notes?: number | null;
  due?: Issue | null;
  next?: Issue | null;
  key?: string | null;
};
type TopicState = {
  /** The issue or update the goal was last woken for, when, and how many times. */
  woke?: string;
  woke_at?: number;
  tries?: number;
  /** The last issues missed, and the last of them a reason named. */
  missed?: string[];
  missed_told?: string;
  /** When notes last woke the goal. */
  notes_at?: number;
};
type TopicsState = { told_failing?: number; by?: Record<string, TopicState> };
type State = { scan?: ScanState; topics?: TopicsState };
/** A reason the goal may be woken for, and what the state becomes when it is. */
type Wake = { reason: string; urgent: boolean; apply: (s: TopicsState) => TopicsState };

const utcDay = (ms: number) => new Date(ms).toISOString().slice(0, 10);
const iso = (ms: number) => new Date(ms).toISOString();
const cut = (text: string | undefined) => (text ?? "").replace(/\s+/g, " ").trim().slice(0, 300);

/** Days in a row, ending today or yesterday, among `days`. */
function streak(days: string[], slot: number): number {
  const have = new Set(days);
  let at = have.has(utcDay(slot)) ? slot : slot - DAY_MS;
  let n = 0;
  while (have.has(utcDay(at))) {
    n += 1;
    at -= DAY_MS;
  }
  return n;
}

/** The scan's reason, its state when the reason is given, and when it is not (`quiet`: it comes again next time). */
function scan(ctx: Ctx, s: ScanState): { reason?: string; state: ScanState; quiet: ScanState } {
  const job = ctx.jobs?.find((j) => j.job_id === JOB);
  if (!job || !job.enabled) return { state: s, quiet: s };
  const slot = ctx.slot_ms;
  const next: ScanState = { ...s };
  const told: ScanState = {};
  const reasons: string[] = [];
  const last = job.last_run ?? null;

  if (job.failures < FAILURES) next.told_failing = undefined;
  else if (s.told_failing !== job.version) {
    told.told_failing = job.version;
    reasons.push(`job ${JOB} v${job.version} failed ${job.failures} times in a row: ${last?.kind ?? last?.status ?? "?"} ${cut(last?.summary)}`);
  }

  const m = last?.metrics ?? null;
  if (last && m && last.ended_at_ms !== s.run_at) {
    next.run_at = last.ended_at_ms;
    const pending = typeof m.pending === "number" ? m.pending : null;
    if (m.stop === "daily_items" || m.stop === "daily_tokens") {
      const day = utcDay(last.ended_at_ms);
      next.cap_days = [...(s.cap_days ?? []).filter((d) => d !== day), day].slice(-KEEP_DAYS);
    }
    if (pending !== null && pending > BACKLOG_ITEMS) {
      next.high_since = s.high_since ?? last.ended_at_ms;
      next.high_runs = (s.high_runs ?? 0) + 1;
    } else if (pending !== null) {
      next.high_since = undefined;
      next.high_runs = undefined;
    }
  }

  const backlog: string[] = [];
  const pending = typeof m?.pending === "number" ? m.pending : null;
  if (next.high_since !== undefined && slot - next.high_since >= BACKLOG_HOURS * HOUR_MS && (next.high_runs ?? 0) >= BACKLOG_RUNS) {
    backlog.push(
      `${pending} item(s) wait for the scan; more than ${BACKLOG_ITEMS} have waited in each of the last ${next.high_runs} run(s) since ${new Date(next.high_since).toISOString()} (the last run stopped: ${m?.stop ?? "?"})`,
    );
  }
  const capped = streak(next.cap_days ?? [], slot);
  if (capped >= CAP_DAYS) backlog.push(`the job's daily cap stopped the scan on ${capped} days in a row`);
  if (!backlog.length) next.told_backlog_at = undefined;
  else if (!next.told_backlog_at || slot - next.told_backlog_at >= REMIND_DAYS * DAY_MS) {
    told.told_backlog_at = slot;
    reasons.push(`backlog: ${backlog.join("; ")}`);
  }
  if (!reasons.length) return { state: next, quiet: next };
  return { reason: `scan: ${reasons.join("; ")}`, state: { ...next, ...told }, quiet: next };
}

const withTopic = (s: TopicsState, thread: string, t: TopicState): TopicsState => ({ ...s, by: { ...(s.by ?? {}), [thread]: t } });

/** The topics' reasons (each with the state it leaves), and the state when none of them is given. */
function topics(ctx: Ctx, s: TopicsState): { wakes: Wake[]; state: TopicsState } {
  const job = ctx.jobs?.find((j) => j.job_id === TOPIC_JOB);
  if (!job || !job.enabled) return { wakes: [], state: s };
  const slot = ctx.slot_ms;
  const wakes: Wake[] = [];
  let next: TopicsState = { ...s };
  const last = job.last_run ?? null;

  if (job.failures < FAILURES) next.told_failing = undefined;
  else if (s.told_failing !== job.version) {
    wakes.push({
      reason: `topics: job ${TOPIC_JOB} v${job.version} failed ${job.failures} times in a row: ${last?.kind ?? last?.status ?? "?"} ${cut(last?.summary)}`,
      urgent: false,
      apply: (st) => ({ ...st, told_failing: job.version }),
    });
  }

  const list = Array.isArray(last?.metrics?.topics) ? (last.metrics.topics as Topic[]) : null;
  if (!last || !list) return { wakes, state: next };
  const by: Record<string, TopicState> = {};
  for (const t of list) {
    if (typeof t?.thread !== "string") continue;
    const ts: TopicState = { ...(s.by?.[t.thread] ?? {}) };
    by[t.thread] = ts;
    const done = (key: string) => (t.keys ?? []).includes(key);
    const issue = t.mode === "issue" ? [t.next, t.due].filter((d): d is Issue => !!d && d.at <= slot).sort((a, b) => b.at - a.at)[0] : undefined;
    if (issue && !done(issue.key) && slot - issue.at > ISSUE_LATE_MS && !(ts.missed ?? []).includes(issue.key)) {
      ts.missed = [...(ts.missed ?? []), issue.key].slice(-MISSED_KEEP);
    }
    const unnamed = (ts.missed ?? []).slice((ts.missed ?? []).indexOf(ts.missed_told ?? "") + 1);
    const missed = unnamed.length ? ` (missed, not made up for: ${unnamed.join(", ")})` : "";
    const named = ts.missed?.at(-1);
    const since = t.last_at ? `since the last one (${iso(t.last_at)})` : "since following began";
    const wake = (key: string, what: string, urgent: boolean) => {
      if (ts.woke !== key) {
        wakes.push({ reason: `topics: ${t.thread} ${what}${missed}`, urgent, apply: (st) => withTopic(st, t.thread, { ...ts, woke: key, woke_at: slot, tries: 1, missed_told: named }) });
        return;
      }
      // Woken for it before: again only when an activation came after that and a later run still finds it undone.
      const acted = (ctx.last_inference_at_ms ?? 0) > (ts.woke_at ?? slot);
      const looked = last.ended_at_ms > (ctx.last_inference_at_ms ?? Infinity);
      const tries = ts.tries ?? 1;
      if (!acted || !looked || tries > RETRIES) return;
      wakes.push({
        reason: `topics: ${t.thread} ${what}; the activation woken for it did not finish it (try ${tries + 1})${missed}`,
        urgent,
        apply: (st) => withTopic(st, t.thread, { ...ts, woke_at: slot, tries: tries + 1, missed_told: named }),
      });
    };
    if (issue && !done(issue.key) && slot - issue.at <= ISSUE_LATE_MS) {
      wake(issue.key, `issue ${issue.key} (${t.template ?? "?"}) is due since ${iso(issue.at)}: ${t.new ?? "?"} new, ${t.unread ?? "?"} unread ${since}`, true);
    } else if (t.mode === "living" && t.key && !done(t.key)) {
      const fresh = t.new ?? 0;
      const quiet = t.last_at ? slot - t.last_at : Infinity;
      const first = !t.last_at && (t.items ?? 0) > 0;
      if (fresh >= LIVING_NEW || (fresh >= 1 && quiet >= LIVING_QUIET_MS) || first) {
        wake(t.key, first ? `living: first update (key ${t.key}), ${t.items} item(s) in the Thread` : `living: ${fresh} new ${since} (key ${t.key})`, false);
      }
    }
    if ((t.notes ?? 0) > 0 && (!ts.notes_at || slot - ts.notes_at >= NOTES_EVERY_MS)) {
      wakes.push({
        reason: `topics: ${t.thread} notes: ${t.notes} new note(s) on its paper ${since}${missed}`,
        urgent: false,
        apply: (st) => withTopic(st, t.thread, { ...(st.by?.[t.thread] ?? ts), notes_at: slot, missed_told: named }),
      });
    }
  }
  // Topics no longer followed are forgotten.
  next = { ...next, by };
  wakes.sort((a, b) => Number(b.urgent) - Number(a.urgent));
  return { wakes, state: next };
}

export default function check(ctx: Ctx, state: State | null) {
  const s: State = state ?? {};
  const sc = scan(ctx, s.scan ?? {});
  const tp = topics(ctx, s.topics ?? {});
  const wakes: (Wake & { scan?: true })[] = [
    ...tp.wakes.filter((w) => w.urgent),
    ...(sc.reason ? [{ reason: sc.reason, urgent: false, apply: (st: TopicsState) => st, scan: true as const }] : []),
    ...tp.wakes.filter((w) => !w.urgent),
  ];
  const pick = wakes.at(0);
  const next: State = { ...s, scan: pick?.scan ? sc.state : sc.quiet, topics: pick ? pick.apply(tp.state) : tp.state };
  return { run: !!pick, reason: pick?.reason ?? "", state: next };
}
