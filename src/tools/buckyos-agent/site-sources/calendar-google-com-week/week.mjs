// The owner's calendar as its week pages show it, from the current week on (args.weeks of them, args.next steps to
// the next): the text of each event (args.event) with its id, and the zone the page shows times in. A page that sends
// the reader to sign in ends the run as auth.
export default async ({ page, args }) => {
  if (/accounts\.google\.com/.test(page.url())) throw Object.assign(new Error("Google asks to sign in"), { code: "auth" });
  const events = [];
  for (let week = 0; week < args.weeks; week++) {
    if (week > 0) await page.locator(args.next).first().click();
    await page.locator(args.event).first().waitFor({ timeout: 15000 }).catch(() => {});
    events.push(...await page.locator(args.event).evaluateAll((all) =>
      all.map((e) => ({ id: e.getAttribute("data-eventid"), text: (e.getAttribute("aria-label") || e.innerText || "").trim() }))
    ));
  }
  return { url: page.url(), zone: await page.evaluate(() => Intl.DateTimeFormat().resolvedOptions().timeZone), events };
};
