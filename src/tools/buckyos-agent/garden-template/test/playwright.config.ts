import { execFileSync } from 'node:child_process'
import { existsSync, mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { defineConfig } from '@playwright/test'

/**
 * The garden's pages against `site preview` (buckyos-agent lib/site/preview.ts) with the fixture data of ./data, on a
 * phone. In the BuckyOS repository Playwright is the Desktop's (run `pnpm install` in src/frame/desktop once); from the
 * repository root:
 *
 *   pnpm --dir src/frame/desktop exec playwright test -c ../../tools/buckyos-agent/garden-template/test/playwright.config.ts
 *
 * A copy of the template elsewhere (an Agent's gardens/<name>/) finds the preview in BUCKYOS_AGENT_DIR, by default the
 * Agent image's /opt/buckyos/bin/opendan/buckyos-agent; set PLAYWRIGHT_CHANNEL=chromium on the extended runtime
 * (buckyos_app_dev "Page tests"). Deno is `deno` on PATH, or DENO.
 *
 * serve.ts starts the previews on consecutive free ports, with their copies in GARDEN_TEST_ROOT. Screenshots of every
 * page land in ./screenshots.
 */

function freePorts(count: number): number {
  const script = `
const net = require('net')
const take = (port) => new Promise((done) => { const s = net.createServer().once('error', () => done(null)).listen(port, '127.0.0.1', () => done(s)) })
;(async () => {
  for (;;) {
    const first = 20000 + Math.floor(Math.random() * 30000)
    const held = []
    for (let i = 0; i < ${count}; i++) { const s = await take(first + i); if (!s) break; held.push(s) }
    held.forEach((s) => s.close())
    if (held.length === ${count}) { console.log(first); return }
  }
})()`
  return Number(execFileSync(process.execPath, ['-e', script], { encoding: 'utf8' }).trim())
}

const inRepository = resolve(__dirname, '../..')
const agent = process.env.BUCKYOS_AGENT_DIR
  ?? (existsSync(resolve(inRepository, 'lib/site/preview.ts')) ? inRepository : '/opt/buckyos/bin/opendan/buckyos-agent')
const CASES = 13
process.env.GARDEN_TEST_PORT ??= String(freePorts(CASES))
process.env.GARDEN_TEST_ROOT ??= mkdtempSync(join(tmpdir(), 'garden-test-'))
const port = Number(process.env.GARDEN_TEST_PORT)

export default defineConfig({
  testDir: __dirname,
  testMatch: '*.spec.ts',
  outputDir: resolve(__dirname, 'test-results'),
  fullyParallel: true,
  retries: 0,
  reporter: 'list',
  timeout: 30_000,
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    browserName: 'chromium',
    ...(process.env.PLAYWRIGHT_CHANNEL ? { channel: process.env.PLAYWRIGHT_CHANNEL } : {}),
    // the Zone's hosts in miniature: <app>.localhost is the App, localhost the Zone
    launchOptions: { args: ['--host-resolver-rules=MAP localhost 127.0.0.1, MAP *.localhost 127.0.0.1'] },
    viewport: { width: 390, height: 844 },
    deviceScaleFactor: 2,
    isMobile: true,
    hasTouch: true,
    locale: 'en-US',
    timezoneId: 'Asia/Tokyo',
    screenshot: 'only-on-failure',
  },
  webServer: {
    command: `"${process.env.DENO ?? 'deno'}" run -A "${resolve(__dirname, 'serve.ts')}" --agent "${agent}" --port ${port} --root "${process.env.GARDEN_TEST_ROOT}"`,
    url: `http://127.0.0.1:${port + CASES - 1}/garden.json`,
    reuseExistingServer: false,
    // serve.ts removes its copies on SIGTERM
    gracefulShutdown: { signal: 'SIGTERM', timeout: 3000 },
    stdout: 'pipe',
  },
})
