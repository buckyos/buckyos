# A garden's pages

A garden is the copy `gardens/<name>/` of the default template: `dapp_meta/` (AppDoc and package), `web/` (the pages, packed as they are: no build step), `test/` (Playwright, against `site preview`). `web/garden.json` defines it; `app.js`, `article.js` and `session.js` draw it from HomeStation's read API. The template's `README.md` names every file and convention: read it before changing code. A feed lists articles (`type: "article"`) and may also list records — products and events a source follows; a garden shows articles only, so code of your own that reads `items` keeps that filter.

#### Look at a page

`site preview <garden>` serves the garden's `web/` on this machine and, under `/home/<user>/garden/<app>/`, the data the read API would give it: with `--data <the --out of site try>` that trial's articles, without `--data` the library's, for the sources its columns name (there are no events then: they are HomeStation's). It serves until stopped, so the command goes on as a task: stop that task when you have looked (`cancel_task`, or `agent-session task cancel <task_id>`), or the work cannot end.

```sh
site preview gardens/<name> --port 8765
agent-browser run look.mjs --arg url=http://127.0.0.1:8765/ --arg shot=home.png
agent-browser run look.mjs --arg "url=http://127.0.0.1:8765/?a=<article>" --arg shot=article.png --arg height=2400
llm_understand_media article.png --goal "A phone page of a translated article: is it one readable column with title, source, date, text and pictures in order, and is anything cut off or overlapping?"
```

`look.mjs`, in the session directory, shows one page 390 pixels wide in a tab of its own and leaves the owner's tabs and viewport alone:

```js
export default async ({ context, args }) => {
  const page = await context.newPage();
  try {
    if (args.theme) await page.emulateMedia({ colorScheme: args.theme });
    await page.setContent('<body style="margin:0"><iframe id="phone" style="display:block;border:0"></iframe>');
    await page.locator('#phone').evaluate((frame, { url, width, height }) => {
      frame.style.width = `${width}px`;
      frame.style.height = `${height}px`;
      frame.src = url;
    }, { url: args.url, width: Number(args.width ?? 390), height: Number(args.height ?? 844) });
    const garden = page.frameLocator('#phone');
    await garden.locator('#app h1, #boot').first().waitFor({ timeout: 20000 })
      .catch(() => { throw new Error(`${args.url} drew no page within 20 seconds`); });
    await page.waitForTimeout(500);
    const sideways = await garden.locator('html').evaluate((html) => html.scrollWidth > html.clientWidth);
    const text = await garden.locator('body').innerText();
    await page.bringToFront();
    await page.locator('#phone').screenshot({ path: args.shot, scale: 'css' });
    return { url: args.url, sideways, screenshot: args.shot, text };
  } finally {
    await page.close();
  }
};
```

The routes are the query string: `/` home, `?s=<source>`, `?a=<article>` (the ids `site try` printed, or the `id`s in the library's feeds), `?e=<event>`. Read the returned `text` first: the title, the columns in order, the translated paragraphs, no leftovers of the original site's furniture; `#boot` in it means the page failed to load; `sideways` must be false. Then the screenshot for what text cannot tell. `--arg theme=dark` shows the dark side.

#### Parameters, not code

What the owner usually wants is `web/garden.json`:

```json
{ "columns": [ { "id": "jp", "title": "日本", "sources": ["news-yahoo-co-jp", "news-web-nhk"] } ],
  "params": { "home_order": "time", "per_column": 20, "hide_topics": [], "collapsed": [] } }
```

`columns` are the home page's columns in order (a granted source in none comes last; one not granted is not shown); `home_order` is `time`, `source` or `events`; `per_column` 1–100; `hide_topics` the library's topics (`site config get topics`) this garden does not show; `collapsed` the column ids folded at first. `language` is the interface's; the articles are in the library's language. Every change of `garden.json` is a new version of the App.

#### Code

Change the copy only for what the owner asked and the parameters cannot do, and keep what the README lays down: data only from the read API; text from websites set as text (`textContent`), links http(s) only and opened in a new tab; the session renewed at the App's own `/sso_refresh` and sent as `Authorization: Bearer`, anonymous when there is none; the reading report only for the owner's session and only while `sources.json` says `reading`; every state with a face (a source being set up, failed, needing sign-in, needing an upgrade, paused; articles waiting; a missing picture; a garden without sources); one column on a phone without sideways scrolling at 375 pixels, light and dark, a first screen under 100 KB without pictures; every interface word in every language of `web/lang/`.

Then run its tests, and change them with what you changed. Playwright's version and browser are as the Page tests of `buckyos_app_dev` say (`$OPENDAN_AGENT_ROOT/cmd_skills/buckyos_app_dev/references/page-tests.md`):

```sh
cd gardens/<name> && npm i -D "@playwright/test@${PLAYWRIGHT_VERSION:?set the reported playwright-core version}"
cd gardens/<name> && PLAYWRIGHT_CHANNEL=chromium npx playwright test -c test/playwright.config.ts
```
