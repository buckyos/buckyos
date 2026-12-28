// The originals (RFC 5322) of the newest mails in the inbox that are not in args.seen, at most args.max: the ids from
// the inbox's rows (args.row, args.id), each original from Gmail's "Show original" page with the browser's cookies.
// A page that sends the reader to sign in ends the run as auth.
export default async ({ page, request, args }) => {
  if (/accounts\.google\.com/.test(page.url())) throw Object.assign(new Error("Google asks to sign in"), { code: "auth" });
  await page.locator(args.row).first().waitFor({ timeout: 15000 }).catch(() => {});
  const ids = await page.locator(args.row).evaluateAll((rows, attr) => rows.map((r) => r.querySelector(`[${attr}]`)?.getAttribute(attr)), args.id);
  const seen = new Set(args.seen);
  const messages = [];
  for (const id of ids.filter(Boolean)) {
    if (seen.has(id) || messages.length >= args.max) continue;
    const response = await request.get(`${args.original}${encodeURIComponent(id)}`);
    if (response.status() !== 200) continue;
    const html = await response.text();
    const raw = /<pre[^>]*id="raw_message_text"[^>]*>([\s\S]*?)<\/pre>/.exec(html)?.[1];
    if (!raw) continue;
    messages.push({ id, raw: raw.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&") });
  }
  return { messages };
};
