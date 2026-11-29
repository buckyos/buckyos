/* “发布到 HomeStation…” and the long-read template (notepads/homestation-ui-improve-todo.md P3, P8): the workspace or the
 * canvas shown goes to HomeStation's composer as a work card — a HomeStation window from a Desktop window, HomeStation's
 * page on the Zone host from a workspace's own origin. HomeStation (the Desktop's mock runtime) makes the card from the
 * reference against this real backend. */

import { longReadCommits } from '../../src/app/aiworkspace/api/demos'
import type { Json } from '../../src/app/aiworkspace/api/types'
import { expect, mainMenu, openApp, openWorkspacePage, test } from './fixtures'

const ALICE = 'tok-alice'

test('HS-01 the long-read template from a Desktop window, then 发布到 HomeStation opens the composer with its card', async ({ page }) => {
  const title = `长文 ${Date.now()}`
  await openApp(page, ALICE)
  await page.getByTestId('aiws-new-template').click()
  await page.getByTestId('aiws-template-longread').click()
  await page.getByLabel('工作区标题', { exact: true }).fill(title)
  await page.getByTestId('aiws-create-template').click()
  await expect(page.getByTestId('aiws-workspace')).toBeVisible({ timeout: 30_000 })
  if (await page.getByTestId('aiws-top-canvas').isVisible()) await page.getByTestId('aiws-top-canvas').click()
  // one flow page, its rich text headed by the title
  await expect(page.locator('[data-testid^="aiws-cell-frame-"]')).toHaveCount(1)
  await expect(page.locator('[data-cell-id="blk-longread"]')).toContainText(title)

  await mainMenu(page, 'aiws-menu-collab', 'aiws-menu-homestation')
  const link = page.getByTestId('window-homestation').getByTestId('hs-publish-link')
  await expect(link.locator('input').first()).toHaveValue(title, { timeout: 30_000 })
  await expect(link).toContainText('?id=sf-longread')
})

test('HS-02 from a workspace page of its own: the share panel opens HomeStation’s page on the Zone host with the card', async ({ page, context, api }) => {
  const title = `京都 ${Date.now()}`
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  for (const [index, commit] of longReadCommits(title).entries()) {
    expect((await api.commit(ALICE, ws, commit.operations as Json[], `longread/${index + 1}`)).status).toBe('accepted')
  }
  // HomeStation on the Zone host reaches the same backend
  await context.addInitScript(() => { if (!window.localStorage.getItem('aiworkspace.dev')) window.localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })) })
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'sf-longread')
  await page.getByTestId('aiws-share').click()
  await expect(page.getByTestId('aiws-share-homestation')).toBeVisible()
  const opened = context.waitForEvent('page')
  await page.getByTestId('aiws-share-homestation-publish').click()
  const hs = await opened
  expect(new URL(hs.url()).hostname).toBe('localhost')
  const link = hs.getByTestId('hs-publish-link')
  await expect(link.locator('input').first()).toHaveValue(title, { timeout: 30_000 })
  await expect(link).toContainText('?id=sf-longread')
})
