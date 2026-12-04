// The owner's Google Calendar through its secret iCal address: no page rendered, no model. The address is taken once
// from the calendar's settings page in the Agent's browser and kept in this job's state only — it is a key to the
// calendar, so it never goes into a record, a FeedObject or a log. The calendar is listed completely from 30 days
// back to 365 days ahead: an event in that window that is no longer in the file is removed.

// deno-lint-ignore-file no-explicit-any
const DAY = 86_400_000;
const SETTINGS = "https://calendar.google.com/calendar/u/0/r/settings";

export default async function extract(ctx: any) {
  let address: string | null = ctx.state?.ical ?? null;
  if (!address) {
    const got = await ctx.browser(null, "ical-url.mjs", { settings: SETTINGS, ready: "main" });
    address = got.url;
    if (!address) {
      throw new SiteError("program", "the calendar's settings show no secret address in iCal format: read the calendar's pages instead (calendar-google-com-week)");
    }
  }
  const file = await ctx.fetch(address, { conditional: true });
  if (file.status === 401 || file.status === 403 || file.status === 404) {
    // The owner reset the address: it is taken again from the settings next time; nothing is judged gone now.
    ctx.log(`the secret iCal address answered HTTP ${file.status}; it is taken again from the settings next time`);
    return { list: [], items: [], state: { ical: null } };
  }
  const state = { ical: address };
  if (file.notModified) return { list: [], items: [], state };
  if (file.status !== 200) throw new SiteError("transient", `the iCal file answered HTTP ${file.status}`);
  if (!/BEGIN:VCALENDAR/.test(file.text)) throw new SiteError("program", "the secret address did not give an iCalendar file");
  const now = Date.now();
  const day = (ms: number) => new Date(ms).toISOString().slice(0, 10);
  const window = { from: day(now - 30 * DAY), to: day(now + 365 * DAY) };
  const records = ctx.ics(file.text)
    .filter((r: any) => {
      const start = (r.data.start_date ?? r.data.start ?? "").slice(0, 10);
      return r.data.rrule || (start >= window.from && start <= window.to);
    })
    .map((r: any) => ({ ...r, section: "calendar" }));
  return { list: [], items: [], records, sections: [{ section: "calendar", complete: true, window }], state };
}
