# Page tests with Playwright

The full Chromium is the ext-core online item `chromium`, downloaded on a node the first time it is used. In a fresh session after download, `PLAYWRIGHT_BROWSERS_PATH` selects the installed browser. Run `agent-browser version` and set `PLAYWRIGHT_VERSION` to its reported playwright-core version.

```sh
npm i -D "@playwright/test@${PLAYWRIGHT_VERSION:?set the reported playwright-core version}"
npx playwright test
```

Set `use: { channel: 'chromium' }` globally or in each Chromium project. A missing chromium_headless_shell means the config requested the headless shell; use the included full Chromium.

On a node without the browser, `chromium --version` downloads it first (about 200 MB): it waits and prints progress. If it exits 127, the download failed: tell the user the reason it printed; the next run requests it again. Start a fresh session after download so that PLAYWRIGHT_BROWSERS_PATH is set.

If the project deliberately pins a different Playwright revision, give its browser the package libraries/fonts in a subshell:

```sh
( eval "$(agent-browser env)"; npx playwright install chromium && npx playwright test )
```

Historical checks: ext-core 1.3.0 in ubuntu:24.04 with Playwright 1.65.1/1.63.0 (2026-11-15); online layout tested with playwright-core 1.65.1, full browser placed in tools/online/chromium and pre-download command. Live node download and Agent session were unverified.
