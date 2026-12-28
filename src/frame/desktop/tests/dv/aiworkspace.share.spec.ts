/* Sharing one canvas on a real Zone: the owner makes the canvas shown public from the share panel, somebody without an
 * account opens the link and finds that canvas and what it shows, nothing else; the whole Workspace is the other choice
 * and is taken back. An entry link for the canvas, registered with the Control Panel, lets a guest and another account
 * of the Zone into that canvas only. */

import type { Browser, Locator, Page } from '@playwright/test'
import type { AclEntry, EntityEnvelope, ShareEntry, WorkspaceInfo } from '../../src/app/aiworkspace/api/types'
import { createTemplate, expect, openWorkspace, screenshot, test, type Actor } from './aiworkspace.fixtures'

type Ws = Pick<WorkspaceInfo, 'workspace_id' | 'epoch'>

test.use({ viewport: { width: 1600, height: 1000 } })

/** The canvas shown, and one more that must stay closed. */
const SHARED = 'sf-analysis'
const OTHER = 'sf-detail'

async function openShared(owner: Actor): Promise<{ ws: Ws; panel: Locator; state: Locator }> {
  const ws = await createTemplate(owner, 'quarterly')
  const { page } = owner
  await openWorkspace(owner, ws)
  if (await page.getByTestId('aiws-top-canvas').isVisible()) await page.getByTestId('aiws-top-canvas').click()
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', SHARED)
  await page.getByTestId('aiws-share').click()
  const state = page.getByTestId('aiws-share-public-state')
  await expect(state).toHaveAttribute('data-public', 'false')
  return { ws, panel: page.getByTestId('aiws-share-panel'), state }
}

async function rules(owner: Actor, ws: Ws, subject: string): Promise<Map<string, string[]>> {
  const { entries } = await owner.client.ok<{ entries: AclEntry[] }>('acl.query', { workspace_id: ws.workspace_id, by: 'all' })
  return new Map(entries.filter((e) => e.subject === subject && e.allow.length).map((e) => [e.resource.entity_id ?? '/', e.allow]))
}

async function shown(owner: Actor, ws: Ws): Promise<string[]> {
  const parts = await owner.client.ok<{ shown: { entity_id: string }[] }>('acl.query', { workspace_id: ws.workspace_id, by: 'canvas', resource: SHARED })
  return parts.shown.map((r) => r.entity_id)
}

/** The canvases a visitor's own page offers. */
async function canvases(page: Page): Promise<string[]> {
  await page.getByTestId('aiws-surface-switch').click()
  const rows = page.getByTestId('aiws-surface-rows').locator('[data-testid^="aiws-surface-item-"]')
  await expect(rows.first()).toBeVisible()
  const ids = await rows.evaluateAll((all) => [...new Set(all.map((row) => row.getAttribute('data-entity-id') ?? ''))])
  await page.keyboard.press('Escape')
  return ids.sort()
}

async function nobody(browser: Browser, baseURL: string | undefined): Promise<Page> {
  return (await browser.newContext({ baseURL, ignoreHTTPSErrors: true, viewport: { width: 1600, height: 1000 } })).newPage()
}

async function expectCanvas(page: Page, ws: Ws) {
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 45_000 })
  await expect(page.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', SHARED)
  await expect(page.locator('[data-testid^="aiws-canvas-block-"]').first()).toBeVisible()
}

test('[share] a public canvas is open to somebody without an account, the rest of the Workspace only when the owner says so', async ({ owner, browser, baseURL }, info) => {
  test.setTimeout(300_000)
  const { ws, state } = await openShared(owner)
  const { page } = owner
  const link = await page.getByTestId('aiws-share-link').inputValue()
  await page.getByTestId('aiws-share-publish').click()
  await expect(state).toHaveAttribute('data-scope', 'canvas')
  await screenshot(page, info, 'owner-canvas-public')
  const open = await rules(owner, ws, '@guest')
  expect(open.get(SHARED)).toEqual(['read', 'comment'])
  expect(open.has('/')).toBe(false)
  for (const id of await shown(owner, ws)) expect(open.get(id), id).toEqual(['read'])

  const guest = await nobody(browser, baseURL)
  await guest.goto(link)
  await expectCanvas(guest, ws)
  await expect(guest.getByTestId('aiws-principal')).toHaveAttribute('data-guest', 'true')
  expect(await canvases(guest)).toEqual([SHARED])
  await screenshot(guest, info, 'guest-canvas')
  // what is closed is closed to a direct question too
  const ask = (method: string, params: Record<string, unknown>) => guest.evaluate(async ({ method, params }) => {
    const token = window.localStorage.getItem('aiworkspace.guest')
    const response = await fetch('/kapi/aiworkspace', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ method, params, sys: [1, token] }) })
    return (await response.json()).result
  }, { method, params })
  const outline = (await ask('doc.outline', { workspace_id: ws.workspace_id })).entities as EntityEnvelope[]
  expect(outline.some((e) => e.entity_id === SHARED)).toBe(true)
  expect(outline.some((e) => e.entity_id === OTHER)).toBe(false)
  expect((await ask('doc.read', { workspace_id: ws.workspace_id, entity_id: OTHER })).ok).toBe(false)

  // the whole Workspace, and back to the canvas
  await page.getByTestId('aiws-share-scope-workspace').check()
  await expect(state).toHaveAttribute('data-public', 'false')
  await page.getByTestId('aiws-share-publish').click()
  await expect(state).toHaveAttribute('data-scope', 'workspace')
  await guest.reload()
  await expectCanvas(guest, ws)
  expect(await canvases(guest)).toEqual(expect.arrayContaining([SHARED, OTHER]))
  await page.getByTestId('aiws-share-scope-canvas').check()
  await page.getByTestId('aiws-share-publish').click()
  await expect(state).toHaveAttribute('data-scope', 'canvas')
  await guest.reload()
  await expectCanvas(guest, ws)
  expect(await canvases(guest)).toEqual([SHARED])

  await page.getByTestId('aiws-share-unpublish').click()
  await expect(state).toHaveAttribute('data-public', 'false')
  expect([...await rules(owner, ws, '@guest')]).toEqual([])
  await guest.goto(link)
  await expect(guest).toHaveURL(/\/login\?/, { timeout: 45_000 })
  await guest.context().close()
})

test('[share] an entry link for a canvas lets a guest and another account of the Zone into that canvas only', async ({ owner, peer, browser, baseURL }, info) => {
  test.setTimeout(300_000)
  const { ws } = await openShared(owner)
  const { page } = owner
  await page.getByTestId('aiws-share-tab-entries').click()
  const entries = page.getByTestId('aiws-share-entries')
  await entries.getByTestId('aiws-share-entry-guest').check()
  await entries.getByTestId('aiws-share-audience').selectOption('open')
  await entries.getByTestId('aiws-share-entry-guest').check()
  await entries.getByTestId('aiws-share-entry-preset').selectOption('commenter')
  await entries.getByTestId('aiws-share-entry-create').click()
  const link = entries.getByTestId('aiws-share-entry-link')
  await expect(link).toHaveValue(/\/sso\/(share|entry)/, { timeout: 30_000 })
  await screenshot(page, info, 'owner-entry')
  const [entry] = (await owner.client.ok<{ entries: ShareEntry[] }>('ws.list_entries', { workspace_id: ws.workspace_id })).entries
  expect(entry.group_id).toBe(`canvas-commenter-${SHARED}`)
  const given = await rules(owner, ws, `@${entry.group_id}`)
  expect(given.get(SHARED)).toEqual(['read', 'comment'])
  expect(given.has('/')).toBe(false)
  const url = await link.inputValue()

  // another account of this Zone opens it in a browser of its own, signs in there and accepts
  const invited = await nobody(browser, baseURL)
  await invited.goto(url)
  await invited.getByTestId('sso-share-password').click()
  await peer.signIn(invited)
  await invited.getByTestId('sso-share-accept').click()
  await expectCanvas(invited, ws)
  await expect(invited.getByTestId('aiws-principal')).toHaveAttribute('data-principal', peer.userId)
  expect(await canvases(invited)).toEqual([SHARED])
  await screenshot(invited, info, 'invited-canvas')
  await invited.context().close()

  // a guest: the entry's page asks once more
  const guest = await nobody(browser, baseURL)
  await guest.goto(url)
  await guest.getByTestId('sso-share-guest').click()
  await expect(guest).toHaveURL(/\/sso\/entry\?/)
  await guest.getByRole('button', { name: 'Continue as a guest', exact: true }).click()
  await expectCanvas(guest, ws)
  await expect(guest.getByTestId('aiws-principal')).toHaveAttribute('data-guest', 'true')
  expect(await canvases(guest)).toEqual([SHARED])
  await guest.context().close()
})
