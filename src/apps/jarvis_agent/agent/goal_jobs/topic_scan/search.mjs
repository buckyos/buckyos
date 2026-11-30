// agent-browser run search.mjs --arg url=<a search engine's results page>: the result links on it (goal skill
// topic_desk). `text` is the start of the page when it shows none: a captcha, "unusual traffic", nothing found.
export default async ({ page, args }) => {
  await page.goto(args.url, { waitUntil: "domcontentloaded" });
  const engine = new URL(page.url()).hostname.replace(/^(www|html|lite)\./, "");
  const links = await page.$$eval("a[href^='http']", (as) => as.map((a) => ({ url: a.href, title: (a.innerText || "").trim() })));
  const real = (u) => {
    try {
      return new URL(u).searchParams.get("uddg") || u;
    } catch {
      return u;
    }
  };
  const seen = new Set();
  const results = [];
  for (const link of links) {
    const url = real(link.url);
    let host = "";
    try {
      host = new URL(url).hostname;
    } catch {
      continue;
    }
    if (link.title.length < 15 || host.endsWith(engine) || seen.has(url)) continue;
    seen.add(url);
    results.push({ url, title: link.title.replace(/\s+/g, " ").slice(0, 200) });
  }
  return {
    url: page.url(),
    title: await page.title(),
    results: results.slice(0, 10),
    ...(results.length ? {} : { text: (await page.innerText("body")).replace(/\s+/g, " ").slice(0, 300) }),
  };
};
