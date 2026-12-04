// The owner's Google Calendar read from its week pages, for when the secret iCal address is not there (an
// administrator turned it off): the way any calendar on the web can be read. A model reads each event (ctx.read), so
// this costs tokens: an event whose text did not change since the last run is not read again. The id Google gives an
// event on the page is the event's iCal UID, so an event is the same record whichever way it was read. This week and
// the next are listed completely: an event in them that is no longer there is removed.

// deno-lint-ignore-file no-explicit-any
const DAY = 86_400_000;
const WEEKS = 2;

export default async function extract(ctx: any) {
  const kept: Record<string, any> = ctx.state?.read ?? {};
  const read: Record<string, any> = {};
  const records: any[] = [];
  const monday = (() => {
    const d = new Date();
    d.setUTCHours(0, 0, 0, 0);
    return d.getTime() - ((d.getUTCDay() + 6) % 7) * DAY;
  })();
  const day = (ms: number) => new Date(ms).toISOString().slice(0, 10);
  const got = await ctx.browser("https://calendar.google.com/calendar/u/0/r/week", "week.mjs", {
    event: "[data-eventid]",
    next: '[aria-label="Next week"]',
    weeks: WEEKS,
  });
  for (const event of got.events) {
    if (!event.id || !event.text) continue;
    // `data-eventid` is base64 of "<event id> <calendar>"; the iCal UID is "<event id>@google.com". One time of a
    // repeating event is "<series id>_<its start>": the series' UID and that start, as iCal says it (RECURRENCE-ID).
    const [id] = atob(event.id.replace(/-/g, "+").replace(/_/g, "/")).split(" ");
    const [series, time] = id.split("_");
    const at = /^(\d{4})(\d{2})(\d{2})(?:T(\d{2})(\d{2})(\d{2})Z?)?$/.exec(time ?? "");
    const recurrence_id = at ? (at[4] ? `${at[1]}-${at[2]}-${at[3]}T${at[4]}:${at[5]}:${at[6]}` : `${at[1]}-${at[2]}-${at[3]}`) : undefined;
    const text = `Time zone of the times below: ${got.zone}\n${event.text}`;
    const draft = read[text] ?? kept[text] ?? await ctx.read("event", text);
    read[text] = draft;
    const data = { ...draft.data, uid: `${at ? series : id}@google.com`, ...(recurrence_id ? { recurrence_id } : {}) };
    records.push({ ...draft, data, section: "calendar" });
  }
  const window = { from: day(monday), to: day(monday + WEEKS * 7 * DAY - DAY) };
  return { list: [], items: [], records, sections: [{ section: "calendar", complete: true, window }], state: { read } };
}
