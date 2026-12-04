# www-eventbrite-com — the public events of one organizer on Eventbrite

A sample: the organizer (`/o/garden-club-00000000001`) and its event are made up; the markup follows Eventbrite's public pages (an organizer page that links each upcoming event, an event page with a schema.org `Event` in JSON-LD and the description in `.event-description`). Change `home_url` to the organizer to follow.

## How it is read

1. The organizer's page: every `a.event-card-link` (the query, `?aff=…`, is dropped). The page lists every upcoming event, so `sections` says `listing` is complete: an event that leaves it (cancelled, over) is removed.
2. Each event's page: its JSON-LD (`ctx.jsonld`) gives the time with its offset (kept as a zone, `Etc/GMT+8`), the place, the organizer, the tickets and the picture; `.event-description` becomes the event's body (`ctx.blocks`, stored as Markdown). An event page that is gone (404, 410) is skipped.

Requests: 1 + one per upcoming event, plus its picture the first time.

## What to check

- `site try . --fixtures --no-translate`: one event with a place, an organizer, two tickets, a picture and a body.
- An event that changed to cancelled (`fixtures/variants/event-cancelled.html`) is `changed` with `status: cancelled`.

## What goes wrong

- No `section.organizer-events`: the page was rebuilt, `program`.
- An event without JSON-LD: `program`; read it with the page's markup, or with `ctx.read("event", …)` when the markup is not steady.
