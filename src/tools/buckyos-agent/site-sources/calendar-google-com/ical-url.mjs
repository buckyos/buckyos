// The secret address of the owner's primary calendar in iCal format, from the calendar's settings page; null when
// the page has none (an administrator turned it off). A page that sends the reader to sign in ends the run as auth.
export default async ({ page, args }) => {
  await page.goto(args.settings);
  if (/accounts\.google\.com/.test(page.url())) {
    throw Object.assign(new Error("Google asks to sign in"), { code: "auth" });
  }
  await page.locator(args.ready).first().waitFor({ timeout: 15000 }).catch(() => {});
  const found = (await page.content()).match(/https:\/\/calendar\.google\.com\/calendar\/ical\/[^"'<>\s]+\/private-[0-9a-f]+\/basic\.ics/);
  return { url: found ? found[0].replaceAll("&amp;", "&") : null };
};
