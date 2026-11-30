/* A workspace's own page (T4-8) as a window of the BuckyOS client: the client asks the page before closing the window,
 * and edits that would be lost keep it open until the user decides. The client's bridge is faked as in
 * tests/e2e/pages/standalone-apps.spec.ts: a host that answers the handshake and records what the page sends. */

import type { Page } from '@playwright/test'
import { expect, openWorkspacePage, test } from './fixtures'

const ALICE = 'tok-alice'

async function inClient(page: Page) {
  await page.addInitScript(() => {
    const handlers: Array<(message: unknown) => void> = []
    const sent: Array<{ type: string; id?: string; replyTo?: string; payload: unknown }> = []
    const post = (message: Record<string, unknown>) => handlers.forEach((handler) => handler({ protocol: 'buckyos.app-frame', version: 1, ...message }))
    Object.assign(window, {
      __frame: {
        sent,
        // the client's question; resolves with the page's answer
        ask: (type: string, payload: unknown) => new Promise((resolve) => {
          const id = crypto.randomUUID()
          const timer = setInterval(() => {
            const reply = sent.find((message) => message.replyTo === id)
            if (reply) { clearInterval(timer); resolve(reply.payload) }
          }, 20)
          post({ type, id, payload })
        }),
      },
      BuckyApi: {
        env: { container: 'desktop-app', formFactor: 'desktop', platform: 'macos', clientVersion: '1.0.0', capabilities: ['app.open'] },
        on: (event: string, handler: (message: unknown) => void) => { if (event === 'frame.message') handlers.push(handler); return () => {} },
        call: async (name: string, payload: { type: string; id?: string; payload: Record<string, unknown> }) => {
          if (name !== 'frame.post') throw Object.assign(new Error(name), { code: 'unsupported' })
          sent.push(payload)
          if (payload.type === 'frame.hello') setTimeout(() => post({ type: 'frame.init', payload: { nonce: payload.payload.nonce, windowId: 'zone|aiworkspace|', formFactor: 'desktop', theme: { mode: 'light' }, locale: 'zh-CN', shellCapabilities: ['app.open', 'beforeClose', 'back'], presentation: 'window', container: 'desktop-app' } }), 0)
          return null
        },
      },
    })
  })
}

type Frame = { __frame: { sent: Array<{ type: string; payload: unknown }>; ask: (type: string, payload: unknown) => Promise<unknown> } }
const sent = (page: Page, type: string) => page.evaluate((type) => (window as unknown as Frame).__frame.sent.filter((message) => message.type === type).map((message) => message.payload), type)
const askClose = (page: Page) => page.evaluate(() => (window as unknown as Frame).__frame.ask('frame.beforeClose', { reason: 'user' }))

test('in the client the workspace page is asked before its window closes, and unsaved edits keep the window until the user decides', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `client close ${Date.now()}`)
  await inClient(page)
  await openWorkspacePage(page, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  const all = page.getByTestId('aiws-table-cell-all-tasks')
  await expect(all.getByTestId('aiws-row')).toHaveCount(5)
  // the page joined the client's frame: nothing would be lost, so it may close at once
  await expect.poll(() => sent(page, 'frame.hello')).toHaveLength(1)
  const quick = Date.now()
  expect(await askClose(page)).toEqual({ decision: 'allow' })
  expect(Date.now() - quick).toBeLessThan(1000)
  await expect(page.getByTestId('aiws-leave-dialog')).toHaveCount(0)

  // an edit the backend cannot take (as in features.spec.ts: the backend goes away once the page's reads are over)
  let lastRead = Date.now()
  page.on('request', (request) => { if (request.url().includes('/kapi/aiworkspace') && !/"method":"(doc\.wait_changes|presence\.heartbeat|ws\.time)"/.test(request.postData() ?? '')) lastRead = Date.now() })
  await expect.poll(() => Date.now() - lastRead, { intervals: [100] }).toBeGreaterThan(500)
  await page.route('**/kapi/aiworkspace', (route) => route.abort('connectionrefused'))
  await all.getByTestId('aiws-cell-task-40-owner').getByRole('button').first().click()
  await page.getByLabel('负责人 task-40', { exact: true }).fill('关窗前的输入')
  await page.getByLabel('负责人 task-40', { exact: true }).press('Enter')
  await expect(all.getByTestId('aiws-cell-task-40-owner')).toHaveAttribute('data-state', 'unsaved')

  // the user is asked; the client is told to keep the window meanwhile, also when it asks again
  expect(await Promise.all([askClose(page), askClose(page)])).toEqual([{ decision: 'pending' }, { decision: 'pending' }])
  await expect(page.getByTestId('aiws-leave-dialog')).toHaveCount(1)
  await page.getByTestId('aiws-leave-stay').click()
  await expect(page.getByTestId('aiws-leave-dialog')).toHaveCount(0)
  await page.waitForTimeout(300)
  expect(await sent(page, 'window.requestClose')).toEqual([])
  await expect(all.getByTestId('aiws-cell-task-40-owner')).toContainText('关窗前的输入')

  // leaving anyway: the page closes the window itself, and the client's question that follows is answered yes
  expect(await askClose(page)).toEqual({ decision: 'pending' })
  await page.getByTestId('aiws-leave-anyway').click()
  await expect.poll(() => sent(page, 'window.requestClose')).toHaveLength(1)
  expect(await askClose(page)).toEqual({ decision: 'allow' })
  await expect(page.getByTestId('aiws-leave-dialog')).toHaveCount(0)
})
