// Check of the goal that keeps the owner's Spider sources (goal skill spider_ops). The hand-over copies this file
// into the workspace as check.ts, fills in the two constants below and installs it; the goal may rewrite it.
//
// The host runs it every 5 minutes, before any model call. It wakes the goal only for
// - a source whose job failed PROGRAM_FAILURES times in a row with kind `program` (the original site changed or
//   the package is broken): at once for each installed version of the job, so a repair that does not work wakes it
//   again; while the same version keeps failing, the job is on and no work session of the goal runs, again after
//   PROGRAM_AGAIN_MS (an activation that ran out of budget before it repaired or handed the repair on), then never
//   until another version is installed or the source syncs: the hard guarantee looks after it;
// - a source without a successful sync for STALE_PERIODS of its periods for any other reason (unreachable, timing
//   out, not run at all): once, until it syncs again;
// - a source that is `active` in spider.json (the Spider library in the owner's HomeStation bucket) but has no job
//   here, or whose package in the library is newer than the one its job was installed with — a package another goal
//   put into the library (`added_by: goal:<id>`) is installed by this goal: once per package version;
// - a source of HomeStation's own (job hs-sources, `site hs-sources`) that has failed for more than HS_WAKE_DAYS:
//   once per outage, to ask the owner whether the Agent should fetch it instead;
// - a changed reading profile (which topics and sources the owner spent most time on in the last 7 days): once a
//   week at most, and only when at least MIN_OPENS articles were opened;
// - the source that read most with the model (`metrics.read_tokens`: `ctx.read`) in a week, when that was at least
//   READ_WAKE_TOKENS: once a week at most, to look for a way without the model (JSON-LD, a file, an interface);
// - another job of the goal (the reading summary, hs-sources, site-things) that failed OTHER_FAILURES times in a row:
//   once per version.
// Three things wake nobody; the check tells the owner itself, once per episode:
// - a source that needs the owner's sign-in (kind `auth`), until it syncs again;
// - a Zone without a model for translation (a sync's `metrics.pending_reason` is `translate_config`: articles are
//   fetched and none can be published), until a sync publishes again;
// - a source of HomeStation's that has failed for more than 6 hours (hs-sources lists it), once per outage, linking
//   to HomeStation.
// Articles waiting for another reason (`translate_budget`: today's limit is used up; `time`; `images`) are normal.
// A job that is switched off (a source the owner paused, or one stopped for an upgrade request) is left alone.

// Filled in when the goal is set up.
const AGENT = ""; // the Agent's DID ($OPENDAN_AGENT_DID): whose Agent Browser the notification opens
const TEXT = { // in the owner's language, short enough for a lock screen
  login_title: (source: string) => `${source}: sign-in needed`,
  login_message: "This source can only be read while you are signed in. Sign in on its website; it updates again by itself.",
  model_title: "Reading sources: no model for translation",
  model_message: "New articles are fetched but cannot be translated, so none are published. The Zone needs a model for translation (llm.translate): ask its administrator.",
  hs_title: (source: string, reason: string) => `HomeStation cannot fetch ${source}: ${reason}`,
  hs_message: "HomeStation keeps trying by itself. Its sources page shows the address and the error.",
};

const PROGRAM_FAILURES = 2;
const PROGRAM_AGAIN_MS = [6 * 3600 * 1000, 24 * 3600 * 1000]; // after the first wake, after the second
const STALE_PERIODS = 3;
const OTHER_FAILURES = 3;
const MIN_OPENS = 5;
const HS_WAKE_DAYS = 3;
const READ_WAKE_TOKENS = 100_000;
const DAY_MS = 24 * 3600 * 1000;
const READING_EVERY_MS = 7 * DAY_MS;
const UNKNOWN_PERIOD_SECS = 8 * 3600; // a job on a cron timetable: stale after a day
const SPIDER_EVERY_MS = 30 * 60 * 1000; // how often spider.json is read
const HS_SOURCES_URL = "/homestation";

type Run = { status: string; kind?: string; summary?: string; metrics?: Record<string, unknown> | null; ended_at_ms: number };
type Job = { job_id: string; version: number; enabled: boolean; failures: number; last_run?: Run | null };
type Ctx = { goal_id: string; agent_root?: string | null; slot_ms: number; jobs?: Job[]; active_works?: string[] };
/** `program`: the version failing as `program`, when the goal was first and last woken for it, and how often. */
type Source = { seen_at: number; ok_at?: number; told?: string; program?: { v: number; first: number; at: number; n: number } };
type Failing = { id: string; title: string; kind: string; since: number; error: string };
/** A source of spider.json as the check last saw it: its package version, and its job's version then. */
type Library = { v: string | null; job: number | null; told?: string };
type State = {
  sources?: Record<string, Source>;
  jobs?: Record<string, number>;
  reading?: { profile: string; at: number };
  no_model_told?: boolean;
  hs?: Record<string, { since: number; told?: boolean; woke?: boolean }>;
  library?: Record<string, Library>;
  spider_at?: number;
  spider_error?: string;
  /** What the sources' syncs spent on the model this week, by source: `ctx.read` and all, and the last run counted. */
  spend?: { from: number; by: Record<string, { read: number; tokens: number; last: number }> };
};
type Notify = { title: string; message: string; url: string; level: string };
type SpiderSource = { id: string; title?: string; state?: string; job?: string; version?: string | null; added_by?: string };

// deno-lint-ignore no-explicit-any
async function readJson(path: string): Promise<any> {
  try {
    return JSON.parse(await Deno.readTextFile(path));
  } catch {
    return null;
  }
}

// `tags:b,a;sources:y,x` and `tags:a,b;sources:x,y` are the same reading: only who is among the first three counts.
const sameReading = (profile: string) =>
  profile.split(";").map((part) => {
    const [name, list = ""] = part.split(":");
    return `${name}:${list.split(",").filter(Boolean).sort().join(",")}`;
  }).join(";");

const cut = (text: string | undefined, max = 300) => (text ?? "").replace(/\s+/g, " ").trim().slice(0, max);

/**
 * The sources of spider.json, read as this Agent with the buckyos-agent commands' runtime (`lib/runtime.ts`), which
 * the host's `deno.json` for checks makes loadable; an error when that cannot be done here.
 */
async function spiderSources(): Promise<{ sources: SpiderSource[] } | { error: string }> {
  const root = Deno.env.get("BUCKYOS_ROOT") || (Deno.build.os === "windows" ? "C:/buckyos" : "/opt/buckyos");
  for (const dir of [`${root}/bin/opendan/buckyos-agent`, `${root}/libexec/buckyos-agent`]) {
    try {
      if (!(await Deno.stat(`${dir}/lib/runtime.ts`)).isFile) continue;
    } catch {
      continue;
    }
    try {
      const { initRuntime } = await import(`file://${dir.startsWith("/") ? "" : "/"}${dir}/lib/runtime.ts`);
      const runtime = await initRuntime();
      const response = await runtime.buckyos.getBucketClient().fetchObject(`user/homestation/${runtime.ownerUserId}/spider`, "_data/spider.json");
      const spider = await response.json();
      return { sources: Array.isArray(spider?.sources) ? spider.sources : [] };
    } catch (err) {
      if ((err as { code?: string } | null)?.code === "no_such_key") return { sources: [] };
      return { error: `spider.json: ${cut((err as Error)?.message ?? String(err), 200)}` };
    }
  }
  return { error: "spider.json: no buckyos-agent commands on this machine" };
}

export default async function check(ctx: Ctx, state: State | null) {
  const slot = ctx.slot_ms;
  const next: State = {
    sources: {},
    jobs: {},
    reading: state?.reading,
    no_model_told: state?.no_model_told,
    hs: {},
    library: state?.library,
    spider_at: state?.spider_at,
    spider_error: state?.spider_error,
    spend: { from: state?.spend?.from ?? slot, by: { ...state?.spend?.by } },
  };
  let noModel = false; // a sync fetched articles that no model could translate
  let published = false; // a sync published something: translation works
  const wake: { reason: string; mark: () => void }[] = [];
  let notify: { notify: Notify; mark: () => void } | null = null;
  // Where the host keeps a job: its timetable (job.json) and the installed package (versions/<n>/source.json).
  const jobDir = (job: Job) => `${ctx.agent_root}/state/goals/${ctx.goal_id}/jobs/${job.job_id}`;

  for (const job of ctx.jobs ?? []) {
    const last = job.last_run ?? null;
    if (!job.job_id.startsWith("src-")) {
      const told = state?.jobs?.[job.job_id];
      if (told !== undefined) next.jobs![job.job_id] = told;
      if (job.enabled && job.failures >= OTHER_FAILURES && told !== job.version) {
        wake.push({
          reason: `job ${job.job_id} v${job.version} failed ${job.failures} times in a row: ${last?.kind ?? last?.status} ${cut(last?.summary)}`,
          mark: () => next.jobs![job.job_id] = job.version,
        });
      }
      continue;
    }
    const id = job.job_id.slice("src-".length);
    const spent = next.spend!.by[id] ??= { read: 0, tokens: 0, last: 0 };
    if (last && last.ended_at_ms > spent.last) {
      spent.read += Number(last.metrics?.read_tokens) || 0;
      spent.tokens += Number(last.metrics?.tokens) || 0;
      spent.last = last.ended_at_ms;
    }
    if (!job.enabled) {
      next.sources![id] = { seen_at: slot };
      continue;
    }
    const before = state?.sources?.[id];
    const source: Source = { seen_at: before?.seen_at ?? slot, ok_at: before?.ok_at, told: before?.told, program: before?.program };
    // A state of the check before PROGRAM_AGAIN_MS: woken once for that version, now.
    if (source.told?.startsWith("program:")) {
      source.program = { v: Number(source.told.slice("program:".length)), first: slot, at: slot, n: 1 };
      source.told = undefined;
    }
    next.sources![id] = source;
    if (last?.status === "ok") {
      source.ok_at = last.ended_at_ms;
      source.told = undefined;
      source.program = undefined;
      if (last.metrics?.pending_reason === "translate_config") noModel = true;
      if (Number(last.metrics?.published) > 0) published = true;
      continue;
    }
    if (last?.kind === "auth") {
      if (source.told !== "auth" && !notify) {
        const def = await readJson(`${jobDir(job)}/versions/${job.version}/source.json`);
        const url = typeof def?.home_url === "string" ? `&mode=page&url=${encodeURIComponent(def.home_url)}` : "";
        notify = {
          notify: {
            title: TEXT.login_title(typeof def?.title === "string" ? def.title : id),
            message: TEXT.login_message,
            url: `/?agent_browser=${encodeURIComponent(AGENT)}${url}`,
            level: "normal",
          },
          mark: () => source.told = "auth",
        };
      }
      continue;
    }
    if (last?.kind === "program" && job.failures >= PROGRAM_FAILURES) {
      const woken = source.program?.v === job.version ? source.program : undefined;
      const wait = woken ? PROGRAM_AGAIN_MS[woken.n - 1] : 0;
      if (!woken) {
        wake.push({
          reason: `source ${id}: job ${job.job_id} v${job.version} failed ${job.failures} times in a row (program): ${cut(last.summary)}`,
          mark: () => source.program = { v: job.version, first: slot, at: slot, n: 1 },
        });
      } else if (wait !== undefined && slot - woken.at >= wait && !ctx.active_works?.length) {
        wake.push({
          reason: `source ${id}: job ${job.job_id} v${job.version} still fails (program, ${job.failures} times in a row) since you were first woken for it at ${new Date(woken.first).toISOString()}; woken ${woken.n} time(s) for this version, no work session of yours runs, the job is still on: repair it, hand the repair to a work session, or ask for an upgrade: ${cut(last.summary)}`,
          mark: () => source.program = { ...woken, at: slot, n: woken.n + 1 },
        });
      }
      continue;
    }
    if (source.told) continue;
    const every = (await readJson(`${jobDir(job)}/job.json`))?.every_secs;
    const period = (typeof every === "number" && every > 0 ? every : UNKNOWN_PERIOD_SECS) * 1000;
    const since = source.ok_at ?? source.seen_at;
    if (slot - since > STALE_PERIODS * period) {
      wake.push({
        reason: `source ${id}: no successful sync for ${Math.round((slot - since) / 60000)} min (its period is ${Math.round(period / 60000)} min); last run ${last ? `${last.status}${last.kind ? ` (${last.kind})` : ""}: ${cut(last.summary)}` : "none yet"}`,
        mark: () => source.told = "stale",
      });
    }
  }

  // Sources of spider.json that are active and not (or no longer) what their job runs.
  if (!state?.spider_at || slot - state.spider_at >= SPIDER_EVERY_MS) {
    next.spider_at = slot;
    const read = await spiderSources();
    if ("error" in read) {
      if (read.error !== state?.spider_error) console.error(read.error);
      next.spider_error = read.error;
    } else {
      next.spider_error = undefined;
      const library: Record<string, Library> = {};
      for (const source of read.sources) {
        if (typeof source?.id !== "string") continue;
        const jobId = source.job || `src-${source.id}`;
        const job = (ctx.jobs ?? []).find((j) => j.job_id === jobId);
        const before = state?.library?.[source.id];
        const now: Library = { v: source.version ?? null, job: job?.version ?? null, told: before?.told };
        library[source.id] = now;
        if (source.state !== "active" || (job && !job.enabled)) continue;
        const by = source.added_by ? `, added by ${source.added_by}` : "";
        const name = `source ${source.id} (${cut(source.title, 80) || source.id})`;
        if (!job) {
          const key = `nojob:${now.v}`;
          if (now.told !== key) {
            wake.push({
              reason: `${name}: active in spider.json (package ${now.v ?? "none"}${by}) but no job ${jobId} is installed: install it from _src/`,
              mark: () => library[source.id].told = key,
            });
          }
          continue;
        }
        // The library has a newer package than when the job was last installed.
        const lags = before && before.job === now.job && before.v !== now.v && now.v !== null;
        if (lags) {
          const key = `lag:${now.v}`;
          library[source.id] = { ...now, v: before.v };
          if (now.told !== key) {
            wake.push({
              reason: `${name}: the library has package ${now.v}${by}, newer than ${before.v ?? "none"}, which job ${jobId} v${job.version} was installed with`,
              mark: () => library[source.id].told = key,
            });
          }
        }
      }
      next.library = library;
    }
  }

  // HomeStation's own sources (job hs-sources: `site hs-sources`).
  const hsRun = ctx.jobs?.find((job) => job.job_id === "hs-sources")?.last_run;
  const hsMetrics = hsRun?.status === "ok" ? hsRun.metrics : null;
  if (hsMetrics && Array.isArray(hsMetrics.failing)) {
    const failing = hsMetrics.failing as Failing[];
    // More fail than the job lists: keep what was seen of the others.
    if (Number(hsMetrics.failing_6h) > failing.length) Object.assign(next.hs!, state?.hs ?? {});
    for (const source of failing) {
      const before = state?.hs?.[source.id];
      const entry = before?.since === source.since ? { ...before } : { since: source.since };
      next.hs![source.id] = entry;
      if (!entry.told && !notify) {
        notify = {
          notify: {
            title: cut(TEXT.hs_title(source.title || source.id, cut(source.error, 120) || source.kind), 200),
            message: TEXT.hs_message,
            url: HS_SOURCES_URL,
            level: "normal",
          },
          mark: () => entry.told = true,
        };
      }
      if (!entry.woke && slot - source.since > HS_WAKE_DAYS * DAY_MS) {
        wake.push({
          reason: `HomeStation source ${source.id} (${source.title}, ${source.kind}) has failed since ${new Date(source.since).toISOString()}: ${cut(source.error)}`,
          mark: () => entry.woke = true,
        });
      }
    }
  } else {
    next.hs = state?.hs;
  }

  // Once a week: the source that read most with the model.
  if (slot - next.spend!.from >= 7 * DAY_MS) {
    const newWeek = () =>
      next.spend = { from: slot, by: Object.fromEntries(Object.entries(next.spend!.by).map(([id, entry]) => [id, { read: 0, tokens: 0, last: entry.last }])) };
    const [top, spent] = Object.entries(next.spend!.by).sort((a, b) => b[1].read - a[1].read)[0] ?? [];
    if (top && spent.read >= READ_WAKE_TOKENS) {
      const all = Object.values(next.spend!.by).reduce((sum, entry) => sum + entry.tokens, 0);
      wake.push({
        reason: `source ${top} read with the model (ctx.read) for ${spent.read} tokens in 7 days, of ${all} the syncs used: look for a way without the model`,
        mark: newWeek,
      });
    } else {
      newWeek();
    }
  }

  const reading = ctx.jobs?.find((job) => job.job_id === "site-reading")?.last_run;
  const metrics = reading?.status === "ok" ? reading.metrics : null;
  if (metrics && typeof metrics.profile === "string" && Number(metrics.opens_7d) >= MIN_OPENS) {
    const profile = sameReading(metrics.profile);
    const before = state?.reading;
    if (profile !== before?.profile && slot - (before?.at ?? 0) >= READING_EVERY_MS) {
      wake.push({
        reason: `what the owner reads changed: ${profile} (it was ${before?.profile ?? "not looked at yet"}), ${metrics.opens_7d} article(s) opened in 7 days`,
        mark: () => next.reading = { profile, at: slot },
      });
    }
  }

  if (!noModel && published) next.no_model_told = undefined;
  if (noModel && !next.no_model_told && !notify) {
    notify = {
      notify: { title: TEXT.model_title, message: TEXT.model_message, url: `/?agent_browser=${encodeURIComponent(AGENT)}`, level: "normal" },
      mark: () => next.no_model_told = true,
    };
  }

  // A notification goes out at once and alone: a `run: true` result may be set aside while the goal is held.
  if (notify) {
    notify.mark();
    return { run: false, notify: notify.notify, state: next };
  }
  if (!wake.length) return { run: false, state: next };
  for (const entry of wake) entry.mark();
  return { run: true, reason: wake.map((entry) => entry.reason).join("; "), state: next };
}
