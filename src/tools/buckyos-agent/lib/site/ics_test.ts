import { ndn } from "buckyos";
import { icsRecords, icsText } from "./ics.ts";
import { assertEquals } from "./testing.ts";

export const GOOGLE_ICS = [
  "BEGIN:VCALENDAR",
  "PRODID:-//Google Inc//Google Calendar 70.9054//EN",
  "VERSION:2.0",
  "X-WR-CALNAME:alice@example.com",
  "BEGIN:VEVENT",
  "DTSTART;TZID=America/Los_Angeles:20261212T183000",
  "DTEND;TZID=America/Los_Angeles:20261212T200000",
  "DTSTAMP:20261201T000000Z",
  "UID:plan-q1@google.com",
  "ORGANIZER;CN=Bob:mailto:bob@example.com",
  'ATTENDEE;CN="Alice";PARTSTAT=ACCEPTED:mailto:Alice@example.com',
  "ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:carol@example.com",
  "LOCATION:Blue Bottle Coffee\\, 1 Ferry Building\\, San Francisco",
  "DESCRIPTION:Talk about the plan.\\nJoin: https://meet.google.com/abc-defg-",
  " hij",
  "STATUS:CONFIRMED",
  "SEQUENCE:2",
  "SUMMARY:Planning\\, Q1",
  "CATEGORIES:Work,Plans",
  "BEGIN:VALARM",
  "ACTION:DISPLAY",
  "DESCRIPTION:Reminder",
  "TRIGGER:-PT10M",
  "END:VALARM",
  "END:VEVENT",
  "BEGIN:VEVENT",
  "DTSTART;VALUE=DATE:20261224",
  "DTEND;VALUE=DATE:20261227",
  "DTSTAMP:20261201T000000Z",
  "UID:holiday@google.com",
  "SUMMARY:Holiday",
  "END:VEVENT",
  "BEGIN:VEVENT",
  "DTSTART:20261215T170000Z",
  "DURATION:PT1H30M",
  "RRULE:FREQ=WEEKLY;BYDAY=TU",
  "EXDATE:20261229T170000Z,20270105T170000Z",
  "UID:weekly@google.com",
  "SUMMARY:Weekly sync",
  "END:VEVENT",
  "BEGIN:VEVENT",
  "RECURRENCE-ID:20261222T170000Z",
  "DTSTART:20261223T170000Z",
  "DTEND:20261223T180000Z",
  "UID:weekly@google.com",
  "SUMMARY:Weekly sync (moved)",
  "END:VEVENT",
  "BEGIN:VEVENT",
  "DTSTART;TZID=Pacific Standard Time:20261218T090000",
  "UID:outlook@example.com",
  "SUMMARY:From Outlook",
  "END:VEVENT",
  "END:VCALENDAR",
].join("\r\n");

Deno.test("icsText undoes the escapes of TEXT values", () => {
  assertEquals(icsText("a\\, b\\; c\\\\d\\ne\\Nf"), "a, b; c\\d\ne\nf");
});

Deno.test("the events of a Google calendar: zones, all-day days, recurrence, attendees, the meeting link", () => {
  const records = icsRecords(GOOGLE_ICS);
  assertEquals(records.map((r) => [r.type, r.via]), Array(5).fill(["event", "ics"]));
  const [plan, holiday, weekly, moved, outlook] = records.map((r) => r.data);
  assertEquals(plan, {
    uid: "plan-q1@google.com",
    sequence: 2,
    title: "Planning, Q1",
    summary: "Talk about the plan.\nJoin: https://meet.google.com/abc-defg-hij",
    start: "2026-12-12T18:30:00",
    end: "2026-12-12T20:00:00",
    tz: "America/Los_Angeles",
    status: "confirmed",
    attendance: "mixed",
    place: { address: "Blue Bottle Coffee, 1 Ferry Building, San Francisco" },
    online_url: "https://meet.google.com/abc-defg-hij",
    organizer: { name: "Bob", email: "bob@example.com" },
    attendees: [
      { name: "Alice", email: "alice@example.com", rsvp: "accepted", self: true },
      { email: "carol@example.com", rsvp: "needs_action" },
    ],
    categories: ["Work", "Plans"],
  });
  // DTEND of an all-day event is the day after its last day.
  assertEquals(holiday, { uid: "holiday@google.com", title: "Holiday", all_day: true, start_date: "2026-12-24", end_date: "2026-12-26" });
  assertEquals(weekly, {
    uid: "weekly@google.com",
    title: "Weekly sync",
    start: "2026-12-15T17:00:00",
    end: "2026-12-15T18:30:00",
    tz: "UTC",
    rrule: "FREQ=WEEKLY;BYDAY=TU",
    exdate: ["2026-12-29T17:00:00", "2027-01-05T17:00:00"],
  });
  assertEquals([moved.uid, moved.recurrence_id, moved.start], ["weekly@google.com", "2026-12-22T17:00:00", "2026-12-23T17:00:00"]);
  // A zone that is no IANA name stays out: the time is the file's wall clock.
  assertEquals([outlook.start, outlook.tz], ["2026-12-18T09:00:00", undefined]);
  for (const record of records) ndn.recordObjectFromJsonChecked("cyevent", ndn.pruneEmpty(record.data));
  assertEquals(
    [...new Set(records.map((r) => ndn.recordKey("cyevent", r.data)))],
    ["event:plan-q1@google.com", "event:holiday@google.com", "event:weekly@google.com", "event:weekly@google.com#2026-12-22T17:00:00", "event:outlook@example.com"],
  );
});

Deno.test("only DTSTAMP changed: the same event", () => {
  const again = icsRecords(GOOGLE_ICS.replaceAll("DTSTAMP:20261201T000000Z", "DTSTAMP:20261204T101010Z"));
  assertEquals(again, icsRecords(GOOGLE_ICS));
});

Deno.test("a long description is the summary's first 1000 characters and paragraphs of the body", () => {
  const long = `${"a".repeat(900)}\\n\\n${"b".repeat(300)}`;
  const [record] = icsRecords(["BEGIN:VEVENT", "UID:x", "DTSTART;VALUE=DATE:20261201", "SUMMARY:x", `DESCRIPTION:${long}`, "END:VEVENT"].join("\n"));
  assertEquals(Array.from(record.data.summary as string).length, 1000);
  assertEquals(record.body_blocks, [{ type: "p", text: "a".repeat(900) }, { type: "p", text: "b".repeat(300) }]);
  // Without an address, and with self given, the attendee who is the owner is marked.
  const [mine] = icsRecords(
    ["BEGIN:VEVENT", "UID:y", "DTSTART;VALUE=DATE:20261201", "ATTENDEE:mailto:me@example.com", "LOCATION:Room 4", "END:VEVENT"].join("\n"),
    { self: "ME@example.com" },
  );
  assertEquals([mine.data.title, mine.data.attendees, mine.data.place, mine.data.attendance], [
    "(no title)",
    [{ email: "me@example.com", rsvp: "needs_action", self: true }],
    { name: "Room 4" },
    "offline",
  ]);
});
