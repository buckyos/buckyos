// agent-browser run page.mjs --arg url=<page> > page.json: a page as the browser has it, for
// `site capture <url> --file page.json` when a plain request gets no article text (goal skill topic_desk).
export default async ({ page, args }) => {
  await page.goto(args.url, { waitUntil: "domcontentloaded" });
  return { url: page.url(), html: await page.content() };
};
