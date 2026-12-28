// The owner's new mails in Gmail, from their originals (RFC 5322): every field, attachment and inline picture comes
// from the original, so the same mail is the same object whoever fetched it, and nothing is read by a model. Only
// new mails are fetched, never again: the inbox is not judged (a mail moved out of it is not gone). Pictures the
// mail's HTML loads from the web are never fetched: that would tell the sender the mail was opened.

// deno-lint-ignore-file no-explicit-any
const MAX = 20;

export default async function extract(ctx: any) {
  const seen: string[] = ctx.state?.seen ?? [];
  const got = await ctx.browser("https://mail.google.com/mail/u/0/#inbox", "originals.mjs", {
    row: "tr.zA",
    id: "data-legacy-message-id",
    original: "https://mail.google.com/mail/u/0/?view=om&permmsgid=msg-f%3A",
    seen,
    max: MAX,
  });
  const records = [];
  for (const message of got.messages) records.push({ ...await ctx.mail(message.raw), section: "inbox" });
  return {
    list: [],
    items: [],
    records,
    state: { seen: [...seen, ...got.messages.map((m: any) => m.id)].slice(-500) },
  };
}
