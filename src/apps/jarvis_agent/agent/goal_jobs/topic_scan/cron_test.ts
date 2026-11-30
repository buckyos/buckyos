// The issue times of cron.ts on the wall clocks of real zones. Run: deno test -A --no-config <this directory>

import { instant, lastIssue, nextIssue, parseCron, utcKey } from "./cron.ts";

function assertEquals(actual: unknown, expected: unknown, message = "") {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${message}\n  actual:   ${a}\n  expected: ${e}`);
}

const at = (iso: string) => Date.parse(iso);
const issue = (key: string, iso: string) => ({ key, at: at(iso) });

Deno.test("five numeric fields as HomeStation takes them; anything else is no schedule", () => {
  const c = parseCron("*/20 7-8 1,15 */6 1-5")!;
  assertEquals([[...c.minute], [...c.hour], [...c.dom], [...c.month], [...c.dow]], [[0, 20, 40], [7, 8], [1, 15], [1, 7], [1, 2, 3, 4, 5]]);
  assertEquals([...parseCron("5/20 0 * * 7")!.minute], [5, 25, 45], "n/step runs to the end of the field");
  assertEquals([...parseCron("0 0 * * 7")!.dow], [0], "7 is Sunday");
  for (const bad of ["0 7 * *", "60 7 * * *", "0 7 * * MON", "@daily", "0 7-5 * * *", "0 7 * * */0", "0 7/2/3 * * *", ""]) {
    assertEquals(parseCron(bad), null, bad);
  }
});

Deno.test("a daily issue in a zone: the next and the last one, the key on its wall clock", () => {
  const c = parseCron("0 7 * * *")!;
  const tz = "America/Los_Angeles";
  const night = at("2026-11-30T10:00:00Z"); // 02:00 there
  assertEquals(nextIssue(c, tz, night), issue("20261130-0700", "2026-11-30T15:00:00Z"));
  assertEquals(lastIssue(c, tz, night), issue("20261129-0700", "2026-11-29T15:00:00Z"));
  assertEquals(lastIssue(c, tz, at("2026-11-30T15:00:00Z")), issue("20261130-0700", "2026-11-30T15:00:00Z"), "at its time it is the last one");
  assertEquals(nextIssue(c, tz, at("2026-11-30T15:00:00Z")), issue("20261201-0700", "2026-12-01T15:00:00Z"), "and not the next");
  assertEquals(nextIssue(c, "Asia/Shanghai", night), issue("20261201-0700", "2026-11-30T23:00:00Z"), "18:00 there: tomorrow morning");
});

Deno.test("summer time: a skipped time does not come, a repeated one comes at the earlier", () => {
  const tz = "America/Los_Angeles";
  const skipped = parseCron("30 2 * * *")!;
  assertEquals(instant(2026, 3, 8, 2, 30, tz), null, "02:30 does not exist on 8 March 2026");
  assertEquals(nextIssue(skipped, tz, at("2026-03-08T08:00:00Z")), issue("20260309-0230", "2026-03-09T09:30:00Z"));
  const repeated = parseCron("30 1 * * *")!;
  assertEquals(nextIssue(repeated, tz, at("2026-11-01T07:00:00Z")), issue("20261101-0130", "2026-11-01T08:30:00Z"), "PDT, the first 01:30");
  assertEquals(nextIssue(repeated, tz, at("2026-11-01T08:30:00Z")), issue("20261102-0130", "2026-11-02T09:30:00Z"), "the second 01:30 is no issue");
});

Deno.test("days: day of month or of week when both are given, either alone otherwise", () => {
  const tz = "UTC";
  const either = parseCron("0 9 1 * 1")!; // the 1st, and Mondays
  assertEquals(nextIssue(either, tz, at("2026-11-26T00:00:00Z")), issue("20261130-0900", "2026-11-30T09:00:00Z"), "Monday 30 Nov");
  assertEquals(nextIssue(either, tz, at("2026-11-30T10:00:00Z")), issue("20261201-0900", "2026-12-01T09:00:00Z"), "Tuesday the 1st");
  const weekdays = parseCron("0 8 * * 1-5")!;
  assertEquals(lastIssue(weekdays, tz, at("2026-11-29T12:00:00Z")), issue("20261127-0800", "2026-11-27T08:00:00Z"), "Sunday: Friday's");
  assertEquals(nextIssue(parseCron("0 0 31 2 *")!, tz, at("2026-01-01T00:00:00Z")), null, "31 February never comes");
});

Deno.test("an update's key is the UTC minute", () => {
  assertEquals(utcKey(at("2026-11-30T15:12:59Z")), "20261130-1512");
});
