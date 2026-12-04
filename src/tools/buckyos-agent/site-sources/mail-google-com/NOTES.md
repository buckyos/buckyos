# mail-google-com — the owner's new mails in Gmail, from their originals

Every field comes from the original (RFC 5322) by `ctx.mail`: no model, and the same mail is the same object whoever fetched it.

## How it is read

1. The inbox in the Agent's browser (`originals.mjs`): the rows' message ids (`tr.zA`, `data-legacy-message-id`); for each one not seen yet, at most 20 a run, Gmail's "Show original" page with the owner's cookies, and the original from its `#raw_message_text`.
2. Each original into a record (`section: inbox`): the original itself, the HTML, the whole text when it is long, and the attachments up to 8 MiB each are stored as files. Pictures the HTML loads from the web are never fetched: that tells the sender the mail was opened.
3. Seen ids are kept in the job's state (the last 500); a mail is never fetched again. The inbox is not judged: a mail moved out of it is not gone.

## What to check

- `site try . --fixtures --no-translate`: 2 mails; the shipping notice with its inline logo (`cid`) and a PDF attachment, and no request to `track.shop.example`.

## What goes wrong

- The selectors of the inbox and of "Show original" are Gmail's own and change: no ids, or no `#raw_message_text`, gives no mails. Check against the live page.
- Mails and orders stay in the library: they are not handed to HomeStation, and a source with them is never granted to a garden.
