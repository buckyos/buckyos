// `ctx.ics`: the VEVENTs of an iCalendar file (RFC 5545) as `cyevent` data (CYFS 标准对象 §22). Hand-written
// (Agent browser capture TODO Q14): unfolding, escapes, TZID, VALUE=DATE, RECURRENCE-ID, EXDATE, ATTENDEE with
// PARTSTAT, STATUS, SEQUENCE. DTSTAMP, LAST-MODIFIED and CREATED stay out: they change with every export.

import { ndn } from "buckyos";
import type { RawBlock, RecordDraft } from "./types.ts";

interface Line {
  name: string;
  params: Record<string, string>;
  value: string;
}

const STATUS: Record<string, string> = { CONFIRMED: "confirmed", TENTATIVE: "tentative", CANCELLED: "cancelled" };
const RSVP: Record<string, string> = {
  ACCEPTED: "accepted",
  DECLINED: "declined",
  TENTATIVE: "tentative",
  "NEEDS-ACTION": "needs_action",
};
const MEETING = /https:\/\/(?:meet\.google\.com|[\w-]+\.zoom\.us|teams\.microsoft\.com|teams\.live\.com)\/[^\s"<>]+/;
const SUMMARY_CHARS = 1000;

/** Content lines, unfolded (RFC 5545 §3.1). */
function contentLines(text: string): Line[] {
  const out: Line[] = [];
  for (const raw of text.replace(/\r\n?/g, "\n").replace(/\n[ \t]/g, "").split("\n")) {
    if (!raw.trim()) continue;
    let i = 0;
    let quoted = false;
    for (; i < raw.length; i++) {
      const c = raw[i];
      if (c === '"') quoted = !quoted;
      else if (c === ":" && !quoted) break;
    }
    if (i >= raw.length) continue;
    const head = raw.slice(0, i);
    const parts: string[] = [];
    let part = "";
    quoted = false;
    for (const c of head) {
      if (c === '"') quoted = !quoted;
      if (c === ";" && !quoted) {
        parts.push(part);
        part = "";
      } else part += c;
    }
    parts.push(part);
    const params: Record<string, string> = {};
    for (const param of parts.slice(1)) {
      const eq = param.indexOf("=");
      if (eq > 0) params[param.slice(0, eq).toUpperCase()] = param.slice(eq + 1).replace(/^"|"$/g, "");
    }
    out.push({ name: parts[0].toUpperCase(), params, value: raw.slice(i + 1) });
  }
  return out;
}

/** A TEXT value without its escapes. */
export function icsText(value: string): string {
  return value.replace(/\\([\\;,nN])/g, (_, c: string) => (c === "n" || c === "N" ? "\n" : c));
}

const isIana = (tz: string) => /^(?:UTC|[A-Za-z]+(?:\/[A-Za-z0-9_+-]+)+)$/.test(tz);

/** A DATE-TIME or DATE property: the wall clock and its zone, or a date. */
function when(line: Line | undefined): { date: string } | { local: string; tz?: string } | null {
  if (!line) return null;
  const v = line.value.trim();
  const date = /^(\d{4})(\d{2})(\d{2})$/.exec(v);
  if (date || line.params.VALUE === "DATE") {
    if (!date) return null;
    const d = `${date[1]}-${date[2]}-${date[3]}`;
    return ndn.isRecordDate(d) ? { date: d } : null;
  }
  const m = /^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})(Z?)$/.exec(v);
  if (!m) return null;
  const local = `${m[1]}-${m[2]}-${m[3]}T${m[4]}:${m[5]}:${m[6]}`;
  if (!ndn.isLocalDatetime(local)) return null;
  if (m[7]) return { local, tz: "UTC" };
  const tzid = line.params.TZID?.replace(/^\//, "");
  // A zone that is no IANA name (`Pacific Standard Time`) is left out: the time stays as the file wrote it.
  return tzid && isIana(tzid) ? { local, tz: tzid } : { local };
}

const shiftDays = (date: string, days: number) =>
  new Date(Date.parse(`${date}T00:00:00Z`) + days * 86_400_000).toISOString().slice(0, 10);

/** `local + duration` for DTSTART with DURATION instead of DTEND. */
function plusDuration(start: { date: string } | { local: string; tz?: string }, duration: string) {
  const m = /^([+-])?P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/.exec(duration.trim());
  if (!m || m[1] === "-") return null;
  const seconds = ((Number(m[2] ?? 0) * 7 + Number(m[3] ?? 0)) * 24 + Number(m[4] ?? 0)) * 3600 +
    Number(m[5] ?? 0) * 60 + Number(m[6] ?? 0);
  if ("date" in start) return { date: shiftDays(start.date, Math.max(1, Math.round(seconds / 86_400))) };
  return { ...start, local: new Date(Date.parse(`${start.local}Z`) + seconds * 1000).toISOString().slice(0, 19) };
}

function address(value: string): string | undefined {
  const v = value.replace(/^mailto:/i, "").trim().toLowerCase();
  return v.includes("@") ? ndn.cleanLine(v, 254) : undefined;
}

function partyOf(line: Line, self?: string) {
  const email = address(line.value);
  const cn = ndn.cleanLine(line.params.CN, 200);
  return {
    name: cn && cn.toLowerCase() !== email ? cn : undefined,
    email,
    ...(line.name === "ATTENDEE" ? { rsvp: RSVP[(line.params.PARTSTAT ?? "NEEDS-ACTION").toUpperCase()] } : {}),
    ...(line.name === "ATTENDEE" && self && email === self ? { self: true } : {}),
  };
}

/** A LOCATION as a place: a line with a number and a comma is an address, anything else the place's name. */
function placeOf(location: string | undefined) {
  const text = ndn.cleanLine(location, 500);
  if (!text || MEETING.test(text)) return undefined;
  return /\d/.test(text) && text.includes(",") ? { address: text } : { name: ndn.cleanLine(text, 300) };
}

function paragraphs(text: string): RawBlock[] {
  return text.split(/\n{2,}/).map((p) => p.trim()).filter(Boolean).map((p) => ({ type: "p" as const, text: p }));
}

function event(lines: Line[], self?: string): RecordDraft | null {
  const one = (name: string) => lines.find((l) => l.name === name);
  const all = (name: string) => lines.filter((l) => l.name === name);
  const text = (name: string) => {
    const line = one(name);
    return line ? icsText(line.value) : undefined;
  };
  const uid = ndn.cleanLine(one("UID")?.value, 512);
  const start = when(one("DTSTART"));
  if (!uid || !start) return null;
  const endLine = one("DTEND");
  const duration = one("DURATION");
  const end = endLine ? when(endLine) : duration ? plusDuration(start, duration.value) : null;

  let times: Record<string, unknown>;
  if ("date" in start) {
    // DTEND of an all-day event is the day after its last day.
    const last = end && "date" in end ? shiftDays(end.date, -1) : start.date;
    times = { all_day: true, start_date: start.date, end_date: last > start.date ? last : undefined };
  } else {
    const sameZone = end && "local" in end && end.tz === start.tz;
    times = { start: start.local, end: sameZone && end.local >= start.local ? end.local : undefined, tz: start.tz };
  }
  const recurrence = when(one("RECURRENCE-ID"));
  const exdate = all("EXDATE").flatMap((line) =>
    line.value.split(",").map((value) => when({ ...line, value })).flatMap((d) => d ? ["date" in d ? d.date : d.local] : [])
  );
  const description = ndn.cleanPara(text("DESCRIPTION"), 100_000);
  const location = text("LOCATION");
  const online = one("X-GOOGLE-CONFERENCE")?.value.trim() ?? MEETING.exec(`${location ?? ""}\n${description ?? ""}`)?.[0];
  const place = placeOf(location);
  const status = STATUS[(one("STATUS")?.value ?? "").trim().toUpperCase()];
  const sequence = Number(one("SEQUENCE")?.value);
  const url = one("URL")?.value.trim();
  const data = ndn.pruneEmpty({
    uid,
    recurrence_id: recurrence ? ("date" in recurrence ? recurrence.date : recurrence.local) : undefined,
    sequence: Number.isSafeInteger(sequence) && sequence > 0 ? sequence : undefined,
    url: url && /^https?:\/\//i.test(url) ? url : undefined,
    title: ndn.cleanLine(text("SUMMARY"), 300) ?? "(no title)",
    summary: description ? ndn.cleanPara(description, SUMMARY_CHARS) : undefined,
    ...times,
    rrule: ndn.cleanLine(one("RRULE")?.value, 1024),
    exdate: exdate.length ? exdate : undefined,
    status,
    attendance: online && place ? "mixed" : online ? "online" : place ? "offline" : undefined,
    place,
    online_url: online,
    organizer: one("ORGANIZER") ? partyOf(one("ORGANIZER")!) : undefined,
    attendees: all("ATTENDEE").slice(0, 200).map((line) => partyOf(line, self)),
    categories: all("CATEGORIES").flatMap((line) => icsText(line.value).split(","))
      .map((c) => ndn.cleanLine(c, 120)).filter(Boolean).slice(0, 8),
  });
  const long = description && Array.from(description).length > SUMMARY_CHARS;
  return { type: "event", data, ...(long ? { body_blocks: paragraphs(description!) } : {}), via: "ics" };
}

/**
 * The events of an iCalendar file. `self` is the owner's address (attendee `self: true`); the calendar's own
 * name (`X-WR-CALNAME`, an address for Google's primary calendars) when absent.
 */
export function icsRecords(text: string, options: { self?: string } = {}): RecordDraft[] {
  const lines = contentLines(text);
  const calname = lines.find((l) => l.name === "X-WR-CALNAME");
  const self = options.self?.toLowerCase() ?? (calname ? address(icsText(calname.value)) : undefined);
  const out: RecordDraft[] = [];
  let current: Line[] | null = null;
  let depth = 0;
  for (const line of lines) {
    if (line.name === "BEGIN") {
      if (line.value.toUpperCase() === "VEVENT" && !current) {
        current = [];
        depth = 0;
      } else if (current) depth += 1;
      continue;
    }
    if (line.name === "END") {
      if (current && depth === 0 && line.value.toUpperCase() === "VEVENT") {
        const record = event(current, self);
        if (record) out.push(record);
        current = null;
      } else if (current) depth -= 1;
      continue;
    }
    // Lines of a VALARM inside the event are not the event's.
    if (current && depth === 0) current.push(line);
  }
  return out;
}
