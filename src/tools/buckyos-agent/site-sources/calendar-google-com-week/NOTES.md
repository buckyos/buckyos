# calendar-google-com-week — the owner's Google Calendar read from its week pages

For when the secret iCal address is not there (`calendar-google-com`): the way any calendar on the web can be read, by the Agent's browser and a model (`ctx.read`). It costs tokens, so it runs every 2 hours.

## How it is read

1. The current week's page and the next (`week.mjs`, one browser run, the page's "Next week" button): each event's `aria-label` and its `data-eventid`, and the zone the page shows times in.
2. Each event read by the model (`ctx.read("event", text)`), with the zone in the text. An event whose text did not change since the last run is not read again: the answer is kept in the job's state.
3. The id is not left to the model: `data-eventid` is base64 of `<event id> <calendar>`, and Google's iCal UID is `<event id>@google.com`; one time of a repeating event is `<series id>_<its start>`, which is the series' UID with that start as `recurrence_id`. So an event is the same record whichever way it was read.
4. The two weeks are declared complete: an event in them that is no longer there is removed.

## What to check

- `site try . --fixtures --no-translate`: 3 events, the answers from `fixtures/read/`. The meeting and the dinner are the same records as `calendar-google-com` gives for them.
- `site try . --record` with a model: the answers are written to `fixtures/read/`; look at each one against the page.

## What goes wrong

- The model's day budget (`limits.model_tokens_per_day`) is used up: the run ends as `budget`, nothing of it is published, and the next day goes on.
- Google changes the week page: no `[data-eventid]` gives no events, and the two weeks would read as emptied. Check the count in the log before trusting a run that removes everything.
