import { execFileSync } from 'node:child_process'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { defineConfig, devices } from '@playwright/test'

/**
 * AI Workspace end-to-end suite against the REAL backend (no mock):
 *
 *   pnpm exec playwright test --config=playwright.aiworkspace.config.ts
 *
 * It builds `aiworkspace` (cargo build -p aiworkspace), starts it standalone on a free port with a
 * temporary data folder and two test identities (tok-alice / tok-bob), and starts Vite with
 * AIWS_BACKEND pointing at it. The Desktop shell itself stays on its mock runtime; only the AI
 * Workspace app talks to the backend, through the dev override of src/app/aiworkspace/api/transport.ts.
 * For the offline specs it also makes a production build and serves it with `vite preview` (same
 * backend forward): the service worker exists only there.
 *
 * Environment: AIWS_BIN=<path> skips the cargo build and uses that binary;
 * cargo must be on PATH otherwise (e.g. PATH=/tmp/dev-cache-root/cargo/bin:$PATH).
 * AIWS_E2E_TAG=<name> gives the run its own production build and results folder (`test-results/aiworkspace-<name>`),
 * so two runs at the same time do not clear each other's.
 */

function freePort(): string {
  return execFileSync(process.execPath, ['-e', 'const s=require("net").createServer().listen(0,"127.0.0.1",()=>{console.log(s.address().port);s.close()})'], { encoding: 'utf8' }).trim()
}

// Chosen once in the runner process; workers inherit the environment.
process.env.AIWS_E2E_BACKEND_PORT ??= freePort()
process.env.AIWS_E2E_NDM_PORT ??= freePort()
process.env.AIWS_E2E_WEB_PORT ??= freePort()
process.env.AIWS_E2E_PREVIEW_PORT ??= freePort()
process.env.AIWS_E2E_LLM_PORT ??= freePort()
process.env.AIWS_E2E_AGENT_PORT ??= freePort()
// the Zone's files (`<zone>/home/<user>/…`): a spec puts a folder there for a mounted directory
process.env.AIWS_E2E_ZONE ??= join(tmpdir(), `aiws-e2e-zone-${process.env.AIWS_E2E_BACKEND_PORT}`)
// the service's data folder: a spec truncates a Workspace's history there as the hourly sweep does after 30 days
process.env.AIWS_E2E_DATA ??= join(tmpdir(), `aiws-e2e-data-${process.env.AIWS_E2E_BACKEND_PORT}`)
// the static identities: a spec switches developer mode there (`devMode` of commandMacros.ts)
process.env.AIWS_E2E_AUTH ??= join(tmpdir(), `aiws-e2e-auth-${process.env.AIWS_E2E_BACKEND_PORT}.json`)
const backend = `http://127.0.0.1:${process.env.AIWS_E2E_BACKEND_PORT}`
const ndmBackend = `http://127.0.0.1:${process.env.AIWS_E2E_NDM_PORT}`
const preview = `http://127.0.0.1:${process.env.AIWS_E2E_PREVIEW_PORT}`
const tag = process.env.AIWS_E2E_TAG ? `-${process.env.AIWS_E2E_TAG.replace(/[^\w-]/g, '')}` : ''
const built = process.env.AIWS_E2E_WEB
const previewDir = built || `test-results/aiworkspace-dist${tag}`
const serve = built ? 'node node_modules/vite/bin/vite.js preview --outDir "$AIWS_E2E_WEB"' : 'pnpm exec vite'
// the Zone host of the specs is `localhost`: a workspace's own origin `aiws-<label>.localhost:<port>` (its page, T4-8)
// then has it as parent, as `aiws-<id>.<zone>` has the Zone host (Chromium resolves `*.localhost` to loopback)
const web = `http://localhost:${process.env.AIWS_E2E_WEB_PORT}`
process.env.AIWS_E2E_BACKEND = backend
process.env.AIWS_E2E_PUBLIC_BASE = `http://aiws-{workspace_id}.localhost:${process.env.AIWS_E2E_WEB_PORT}`
// a show's lease (第三期规划 §8.1) is shortened so that a crashed stage loses its show within the test's patience
process.env.AIWS_SHOW_LEASE_MS ??= '6000'

export default defineConfig({
  testDir: './tests/aiworkspace',
  // app modules the tests import resolve the shared draw.io module through its `@drawio/*` path mapping
  tsconfig: './tsconfig.app.json',
  outputDir: `./test-results/aiworkspace${tag}`,
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  use: {
    baseURL: web,
    viewport: { width: 1600, height: 1000 },
    screenshot: 'only-on-failure',
    trace: 'retain-on-failure',
  },
  webServer: [
    {
      command: 'node tests/aiworkspace/start-backend.mjs',
      url: `${backend}/kapi/aiworkspace/healthz`,
      env: { AIWS_E2E_WEB: process.env.AIWS_E2E_WEB ?? resolve(previewDir) },
      reuseExistingServer: false,
      timeout: 900_000,
      stdout: 'pipe',
      stderr: 'pipe',
      gracefulShutdown: { signal: 'SIGTERM', timeout: 5000 },
    },
    {
      command: `${serve} --host 127.0.0.1 --port ${process.env.AIWS_E2E_WEB_PORT} --strictPort`,
      url: web,
      reuseExistingServer: false,
      timeout: 120_000,
      env: { AIWS_BACKEND: backend, VITE_NFS_PROXY: ndmBackend },
    },
    {
      // The offline specs (offline*.spec.ts) need the service worker, which only a production build
      // has: build once (mock-runtime shell, like the dev server of the other specs) and serve it
      // with `vite preview`. Those specs reach it through a TCP relay they can cut (offline-fixtures.ts).
      // Its own mode: Vite takes two previews of one project in one mode for a second start by mistake.
      command: `${built ? serve : `pnpm exec vite build --outDir ${previewDir} --emptyOutDir --logLevel warn && pnpm exec vite preview --outDir ${previewDir}`} --mode offline --host 127.0.0.1 --port ${process.env.AIWS_E2E_PREVIEW_PORT} --strictPort`,
      url: `${preview}/sw.js`,
      reuseExistingServer: false,
      timeout: 300_000,
      env: { AIWS_BACKEND: backend, VITE_NFS_PROXY: ndmBackend, VITE_CP_USE_MOCK: 'true' },
    },
  ],
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'], viewport: { width: 1600, height: 1000 } } }],
})
