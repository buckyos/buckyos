// The issue times of a Topic: `follow.schedule` of a HomeStation Thread is five numeric cron fields (`*`, `n`, `a-b`,
// each with an optional `/step`, and lists of them; what HomeStation accepts) on the wall clock of an IANA zone. As
// the host's Goal timetables count: a time the clock skips (summer time) does not come, a time it repeats comes at
// the earlier of the two. The zone comes from `Intl`; nothing else is needed.

export interface Cron {
  minute: Set<number>;
  hour: Set<number>;
  dom: Set<number>;
  month: Set<number>;
  dow: Set<number>;
  /** Day of month or of week given as `*`: the other one alone decides the day (else either one). */
  domAny: boolean;
  dowAny: boolean;
}

/** One issue: its wall-clock key (`yyyymmdd-hhmm` in the zone) and its time (ms). */
export interface Issue {
  key: string;
  at: number;
}

const RANGES: [number, number][] = [[0, 59], [0, 23], [1, 31], [1, 12], [0, 7]];
const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
/** How far an issue is looked for: a schedule with no time in this many days has none. */
const SEARCH_DAYS = 400;

const number = (s: string) => (/^\d{1,2}$/.test(s) ? Number(s) : null);

export function parseCron(expr: string): Cron | null {
  const fields = expr.trim().split(/\s+/);
  if (fields.length !== 5) return null;
  const sets: Set<number>[] = [];
  for (let i = 0; i < 5; i++) {
    const [lo, hi] = RANGES[i];
    const set = new Set<number>();
    for (const item of fields[i].split(",")) {
      const [range, stepText, extra] = item.split("/");
      const step = stepText === undefined ? 1 : number(stepText);
      if (extra !== undefined || !step) return null;
      let from: number | null;
      let to: number | null;
      if (range === "*") [from, to] = [lo, hi];
      else if (range.includes("-")) [from, to] = range.split("-").map(number) as [number | null, number | null];
      else [from, to] = [number(range), stepText === undefined ? number(range) : hi];
      if (from === null || to === null || from > to || from < lo || to > hi) return null;
      for (let v = from; v <= to; v += step) set.add(i === 4 && v === 7 ? 0 : v);
    }
    sets.push(set);
  }
  return { minute: sets[0], hour: sets[1], dom: sets[2], month: sets[3], dow: sets[4], domAny: fields[2].startsWith("*"), dowAny: fields[4].startsWith("*") };
}

const formats = new Map<string, Intl.DateTimeFormat>();

/** The wall clock of `tz` at `ms` (throws a RangeError for a zone `Intl` does not know). */
export function wallClock(ms: number, tz: string) {
  let f = formats.get(tz);
  if (!f) {
    f = new Intl.DateTimeFormat("en-US", { timeZone: tz, hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric" });
    formats.set(tz, f);
  }
  const p = Object.fromEntries(f.formatToParts(new Date(ms)).map((x) => [x.type, x.value]));
  return { y: Number(p.year), m: Number(p.month), d: Number(p.day), h: Number(p.hour), min: Number(p.minute) };
}

function offset(ms: number, tz: string): number {
  const w = wallClock(ms, tz);
  return Date.UTC(w.y, w.m - 1, w.d, w.h, w.min) - (ms - (((ms % MINUTE_MS) + MINUTE_MS) % MINUTE_MS));
}

/** The instant the wall clock of `tz` shows this time: the earlier one when it shows it twice, null when never. */
export function instant(y: number, m: number, d: number, h: number, min: number, tz: string): number | null {
  const guess = Date.UTC(y, m - 1, d, h, min);
  const found = [...new Set([guess - 14 * HOUR_MS, guess, guess + 14 * HOUR_MS].map((t) => offset(t, tz)))]
    .map((o) => guess - o)
    .filter((t) => {
      const w = wallClock(t, tz);
      return w.y === y && w.m === m && w.d === d && w.h === h && w.min === min;
    });
  return found.length ? Math.min(...found) : null;
}

const pad = (n: number) => String(n).padStart(2, "0");
const keyOf = (y: number, m: number, d: number, h: number, min: number) => `${y}${pad(m)}${pad(d)}-${pad(h)}${pad(min)}`;

function* days(cron: Cron, tz: string, from: number, direction: 1 | -1) {
  const w = wallClock(from, tz);
  for (let i = 0; i <= SEARCH_DAYS; i++) {
    const day = new Date(Date.UTC(w.y, w.m - 1, w.d + direction * i));
    const [y, m, d, dow] = [day.getUTCFullYear(), day.getUTCMonth() + 1, day.getUTCDate(), day.getUTCDay()];
    if (!cron.month.has(m)) continue;
    const byDom = cron.dom.has(d);
    const byDow = cron.dow.has(dow);
    if (cron.domAny || cron.dowAny ? byDom && byDow : byDom || byDow) yield { y, m, d };
  }
}

function times(cron: Cron, direction: 1 | -1): [number, number][] {
  const out: [number, number][] = [];
  for (const h of [...cron.hour].sort((a, b) => a - b)) for (const min of [...cron.minute].sort((a, b) => a - b)) out.push([h, min]);
  return direction === 1 ? out : out.reverse();
}

/** The first issue after `after`. */
export function nextIssue(cron: Cron, tz: string, after: number): Issue | null {
  const hm = times(cron, 1);
  for (const { y, m, d } of days(cron, tz, after, 1)) {
    for (const [h, min] of hm) {
      const at = instant(y, m, d, h, min, tz);
      if (at !== null && at > after) return { key: keyOf(y, m, d, h, min), at };
    }
  }
  return null;
}

/** The last issue at or before `at`. */
export function lastIssue(cron: Cron, tz: string, at: number): Issue | null {
  const hm = times(cron, -1);
  for (const { y, m, d } of days(cron, tz, at, -1)) {
    for (const [h, min] of hm) {
      const t = instant(y, m, d, h, min, tz);
      if (t !== null && t <= at) return { key: keyOf(y, m, d, h, min), at: t };
    }
  }
  return null;
}

/** `yyyymmdd-hhmm` of `ms` in UTC: the key of an update of a Topic that has no schedule. */
export function utcKey(ms: number): string {
  const t = new Date(ms);
  return keyOf(t.getUTCFullYear(), t.getUTCMonth() + 1, t.getUTCDate(), t.getUTCHours(), t.getUTCMinutes());
}
