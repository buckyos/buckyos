/**
 * Files over 64 MiB on a real Zone: HomeStation uploads and publishes one and serves it back (also by Range);
 * MessageHub sends one and both sides read it in full.
 *
 *   BUCKYOS_TEST_ZONE_HOST=test.buckyos.io npx playwright test --config=playwright.dv.config.ts tests/dv/large-files.spec.ts
 *
 * Signs in as `devtest` (HomeStation) and as `bob` / `alice` (MessageHub), with the passwords of the other DV specs.
 */

import { createHash, randomBytes } from 'node:crypto'
import { writeFile } from 'node:fs/promises'
import { expect, test, type Browser, type BrowserContext, type Page, type TestInfo } from '@playwright/test'
import { attachLocalFiles } from '../e2e/fixtures/messagehub'

const zone = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
const origin = `https://${zone}`
const adminUser = process.env.BUCKYOS_TEST_ADMIN_USER || 'devtest'
const adminPassword = process.env.BUCKYOS_TEST_ADMIN_PASSWORD || 'bucky2025'
const sender = process.env.BUCKYOS_TEST_LARGE_USER || 'bob'
const peer = process.env.BUCKYOS_TEST_LARGE_PEER || 'alice'
const userPassword = process.env.BUCKYOS_TEST_USER_PASSWORD || 'buckyos2026'
const SIZE = Number(process.env.BUCKYOS_TEST_LARGE_BYTES || 100 * 1024 * 1024)
const didOf = (user: string) => `did:web:${user}.${zone}`

async function bigFile(testInfo: TestInfo, name: string): Promise<{ path: string; sha256: string }> {
  const data = randomBytes(SIZE)
  const path = testInfo.outputPath(name)
  await writeFile(path, data)
  return { path, sha256: createHash('sha256').update(data).digest('hex') }
}

async function login(browser: Browser, userId: string, password: string): Promise<{ context: BrowserContext; page: Page; token: string }> {
  const context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1280, height: 900 } })
  const page = await context.newPage()
  await page.goto(`${origin}/`)
  await page.getByLabel('Username', { exact: true }).fill(userId)
  await page.getByLabel('Password', { exact: true }).fill(password)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByRole('button', { name: 'BuckyOS', exact: true }).first()).toBeVisible({ timeout: 30_000 })
  const token = (await context.cookies()).find(cookie => cookie.name === 'buckyos_session_token')?.value
  if (!token) throw new Error('real login returned no session cookie')
  return { context, page, token }
}

/** Status, length and SHA-256 of what `url` serves to `token`, read by the page. */
async function digestOf(page: Page, url: string, token: string, range?: string) {
  return page.evaluate(async ({ url, token, range }) => {
    const headers: Record<string, string> = { Authorization: `Bearer ${token}` }
    if (range) headers.Range = range
    const response = await fetch(url, { headers, credentials: 'omit' })
    if (!response.ok) return { status: response.status, bytes: 0, sha256: (await response.text()).slice(0, 300), head: '' }
    const data = await response.arrayBuffer()
    const hash = await crypto.subtle.digest('SHA-256', data)
    const hex = (bytes: Uint8Array) => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('')
    return { status: response.status, bytes: data.byteLength, sha256: hex(new Uint8Array(hash)), head: hex(new Uint8Array(data.slice(0, 16))) }
  }, { url, token, range })
}

test('HomeStation uploads and publishes a file over 64 MiB and serves it back', async ({ browser }, testInfo) => {
  test.setTimeout(900_000)
  const file = await bigFile(testInfo, 'hs-large.bin')
  const me = await login(browser, adminUser, adminPassword)
  const registered = me.page.waitForResponse(
    response => response.url().includes('/kapi/homestation') && (response.request().postData() ?? '').includes('"object.register"'),
    { timeout: 840_000 },
  )
  await me.page.goto(`${origin}/homestation`)
  await expect(me.page.getByTestId('homestation')).toBeVisible({ timeout: 30_000 })
  await me.page.getByTestId('hs-publish-open').click()
  const started = Date.now()
  await me.page.getByTestId('hs-publish-generic-file').setInputFiles(file.path)
  const row = me.page.locator('[data-testid="hs-publish-attachment"][data-name="hs-large.bin"]')
  await expect(row).toBeVisible()
  await expect(row).toHaveAttribute('data-status', 'uploaded', { timeout: 840_000 })
  console.log(`homestation upload of ${SIZE} bytes: ${((Date.now() - started) / 1000).toFixed(1)} s`)
  const body = await (await registered).json() as { result?: { objId?: string; obj_id?: string } }
  const objId = body.result?.objId ?? body.result?.obj_id
  expect(objId).toMatch(/^cyfile:/)

  const text = `HomeStation DV large file ${Date.now().toString(36)}`
  await me.page.getByTestId('hs-publish-text').fill(text)
  await me.page.getByTestId('hs-publish-submit').click()
  await expect(me.page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible({ timeout: 60_000 })

  const contentUrl = `${origin}/home/${adminUser}/objects/${encodeURIComponent(objId!)}/content`
  const whole = await digestOf(me.page, contentUrl, me.token)
  console.log(`homestation reads ${objId}: ${JSON.stringify(whole)}`)
  expect(whole).toMatchObject({ status: 200, bytes: SIZE, sha256: file.sha256 })
  const tail = await digestOf(me.page, contentUrl, me.token, `bytes=${SIZE - 1024}-`)
  expect(tail).toMatchObject({ status: 206, bytes: 1024 })
  await me.context.close()
})

test('MessageHub sends a file over 64 MiB and both sides read it in full', async ({ browser }, testInfo) => {
  test.setTimeout(900_000)
  const file = await bigFile(testInfo, 'mh-large.bin')
  const me = await login(browser, sender, userPassword)
  await me.page.goto(`${origin}/messagehub?entityId=${encodeURIComponent(didOf(peer))}`)
  await expect(me.page.getByTestId('message-composer')).toBeVisible({ timeout: 30_000 })
  const history = me.page.getByTestId('conversation-history')

  await attachLocalFiles(me.page, file.path)
  await expect(me.page.getByTestId('message-composer').getByRole('button', { name: 'Remove mh-large.bin', exact: true })).toBeVisible()
  const caption = `large file ${Date.now().toString(36)}`
  await me.page.locator('textarea').fill(caption)
  const started = Date.now()
  await me.page.locator('textarea').press('Enter')
  const bubble = history.getByTestId('message-attachments').filter({ hasText: caption })
  await expect(bubble).toBeVisible({ timeout: 60_000 })
  await expect(bubble).toHaveAttribute('data-message-id', /^cymsg:/, { timeout: 840_000 })
  const msgId = (await bubble.getAttribute('data-message-id'))!
  console.log(`messagehub send of ${SIZE} bytes: ${((Date.now() - started) / 1000).toFixed(1)} s`)

  const message = await me.page.evaluate(async ({ origin, token, owner, msgId }) => {
    const response = await fetch(`${origin}/kapi/msg-center`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', Authorization: `Bearer ${token}` },
      body: JSON.stringify({ method: 'msg.list_sessions', params: { owner, limit: 50, with_object: true, order_by: 'activity' }, sys: [1, token] }),
    })
    const body = await response.json() as { result?: { items?: Array<{ last_record?: { record: { msg_id: string }; msg?: unknown } }> }; error?: unknown }
    if (!body.result) throw new Error(`msg.list_sessions: ${JSON.stringify(body.error ?? body)}`)
    return body.result.items?.find(item => item.last_record?.record.msg_id === msgId)?.last_record?.msg ?? null
  }, { origin, token: me.token, owner: didOf(sender), msgId }) as { content: { refs: Array<{ label: string; target: { obj_id: string } }> } } | null
  if (!message) throw new Error(`${msgId} is not the last record of any of ${sender}'s sessions`)
  const ref = message.content.refs.find(item => item.label === 'mh-large.bin')
  expect(ref?.target.obj_id).toMatch(/^cyfile:/)
  const contentUrl = `${origin}/kapi/msg-center/objects/${encodeURIComponent(ref!.target.obj_id)}/content?context_path=${encodeURIComponent(msgId)}`

  const mine = await digestOf(me.page, contentUrl, me.token)
  console.log(`${sender} reads ${ref!.target.obj_id}: ${JSON.stringify(mine)}`)
  expect(mine).toMatchObject({ status: 200, bytes: SIZE, sha256: file.sha256 })
  await me.context.close()

  const them = await login(browser, peer, userPassword)
  const theirs = await digestOf(them.page, contentUrl, them.token)
  console.log(`${peer} reads it: ${JSON.stringify(theirs)}`)
  expect(theirs).toMatchObject({ status: 200, bytes: SIZE, sha256: file.sha256 })
  await them.page.goto(`${origin}/messagehub?entityId=${encodeURIComponent(didOf(sender))}`)
  const received = them.page.getByTestId('conversation-history').locator(`[data-testid="message-attachments"][data-message-id="${msgId}"]`)
  await expect(received).toBeVisible({ timeout: 30_000 })
  await expect(received).toContainText('mh-large.bin')
  await them.page.screenshot({ path: testInfo.outputPath('messagehub-large-received.png') })
  await them.context.close()
})
