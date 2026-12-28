// The public events of one organizer on Eventbrite. The organizer's page lists every upcoming event, so an event
// that leaves it is removed (cancelled, or over); each event's page gives its JSON-LD (time, place, organizer,
// tickets) and its description, kept as the event's body.

// deno-lint-ignore-file no-explicit-any
export default async function extract(ctx: any) {
  const home = ctx.source.home_url;
  const listing = await ctx.fetch(home);
  if (listing.status !== 200) throw new SiteError("transient", `${home} answered HTTP ${listing.status}`);
  const cards = [...ctx.html(listing.text).querySelectorAll("a.event-card-link")];
  if (!ctx.html(listing.text).querySelector("section.organizer-events")) {
    throw new SiteError("program", `${home}: no "section.organizer-events" in the page`);
  }
  const records: any[] = [];
  for (const card of [...new Set(cards.map((a: Element) => new URL(a.getAttribute("href")!, home).href))]) {
    const url = (card as string).split("?")[0];
    const page = await ctx.fetch(url);
    if (page.status === 404 || page.status === 410) continue;
    if (page.status !== 200) throw new SiteError("transient", `${url} answered HTTP ${page.status}`);
    const doc = ctx.html(page.text);
    const event = ctx.jsonld(doc, url).find((r: any) => r.type === "event");
    if (!event) throw new SiteError("program", `${url}: no schema.org Event in the page`);
    const description = doc.querySelector(".event-description");
    if (description) event.body_blocks = ctx.blocks(description, url).blocks.filter((b: any) => b.type !== "img");
    records.push({ ...event, section: "listing" });
  }
  return { list: [], items: [], records, sections: [{ section: "listing", complete: true }] };
}
