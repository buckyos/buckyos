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
// It reads only `ctx.jobs`.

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

type Run = { run_id?: string; status: string; kind?: string; summary?: string; metrics?: Record<string, unknown> | null; ended_at_ms: number };
type Job = { job_id: string; version: number; enabled: boolean; failures: number; last_run?: Run | null };
type Ctx = { slot_ms: number; jobs?: Job[] };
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
type State = { scan?: ScanState };

const utcDay = (ms: number) => new Date(ms).toISOString().slice(0, 10);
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

function scan(ctx: Ctx, s: ScanState): { reason?: string; state: ScanState } {
  const job = ctx.jobs?.find((j) => j.job_id === JOB);
  if (!job || !job.enabled) return { state: s };
  const slot = ctx.slot_ms;
  const next: ScanState = { ...s };
  const reasons: string[] = [];
  const last = job.last_run ?? null;

  if (job.failures < FAILURES) next.told_failing = undefined;
  else if (s.told_failing !== job.version) {
    next.told_failing = job.version;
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
    next.told_backlog_at = slot;
    reasons.push(`backlog: ${backlog.join("; ")}`);
  }
  return { ...(reasons.length ? { reason: `scan: ${reasons.join("; ")}` } : {}), state: next };
}

export default function check(ctx: Ctx, state: State | null) {
  const s: State = state ?? {};
  const reasons: string[] = [];
  const next: State = { ...s };
  const sc = scan(ctx, s.scan ?? {});
  next.scan = sc.state;
  if (sc.reason) reasons.push(sc.reason);
  return { run: reasons.length > 0, reason: reasons.join("\n"), state: next };
}
