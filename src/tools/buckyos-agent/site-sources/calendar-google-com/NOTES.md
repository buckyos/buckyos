# calendar-google-com — the owner's Google Calendar through its secret iCal address

No page is rendered and no model is used: the calendar's file (`text/calendar`) is read with `ctx.ics`.

## How it is read

1. The secret address of the primary calendar ("Secret address in iCal format"), taken once from the calendar's settings in the Agent's browser (`ical-url.mjs`) and kept in the job's state. **It is a key to the calendar: it never goes into a record, a FeedObject, a log line or a note.** `site try --record` would write it into `fixtures/index.json`: record against a test account, then replace it with a made-up one as these fixtures do.
2. The file, fetched conditionally every 30 minutes. 401, 403 or 404: the owner reset the address (or an administrator turned it off); it is dropped from the state and taken again next time, and nothing is judged gone.
3. Events from 30 days back to 365 days ahead, and every repeating one; the window is declared complete, so an event in it that left the file is removed. Outside the window nothing is judged.

`DTSTAMP`, `LAST-MODIFIED` and `CREATED` are left out: they change with every export, and would make every event a change.

## What to check

- `site try . --fixtures --no-translate`: 4 events (a meeting with a zone, an all-day holiday over three days, a weekly meeting with its Meet link, a dinner).
- `fixtures/variants/`: the same file exported again (only `DTSTAMP` changed: nothing), the meeting moved (`changed`), the dinner deleted (`removed`).

## What goes wrong

- `ical-url.mjs` finds no address: the company's administrator turned it off. Read the calendar's pages instead: `calendar-google-com-week`.
- An event moved out of the window reads as removed: widen the window rather than shorten the job.
