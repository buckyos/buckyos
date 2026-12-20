/* AI Workspace on a phone (proposals/mobile-app-frame TODO T4.2): one title row per screen, the system's. The home at
 * `/workspace` puts its title, search and categories into the shared standalone page's row and its filters and refresh
 * into the row's menu; a workspace's own origin draws the row itself and the workspace draws no bar of its own: the row
 * names it, its list button opens the canvas picker, its "more" is the main menu. The Desktop runs on its mock runtime; the aiworkspace service is faked here at its kRPC path (the dev override of
 * src/app/aiworkspace/api/transport.ts), with just what the home and an empty workspace read. */

import { expect, test, type Page } from '@playwright/test'
import { PROTOCOL_VERSION } from '../../../src/app/aiworkspace/api/types'

const now = Date.now()
const workspaces = ['Quarterly review', 'Course: Physics 101', 'Travel plans', 'Team handbook', 'Product roadmap', 'Reading notes', 'Design system'].map((title, i) => ({
  workspace_id: `ws_2612phn${i}`, title, epoch: 'e1', head_seq: 3, capabilities: ['read', 'write', 'comment', 'structure', 'manage'], owner: true,
  owner_principal: 'alice', updated_at: new Date(now - i * 3_600_000).toISOString(), opened_at: null, public: false, live_sessions: 0, cover: null,
}))

async function fakeService(page: Page) {
  await page.addInitScript(() => window.localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })))
  // the person's preferences across Workspaces (the home's category among them), merged per top-level key
  let prefs: Record<string, unknown> = {}
  let revision = 1
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method, params } = JSON.parse(route.request().postData() ?? '{}') as { method?: string; params?: { merge?: Record<string, unknown> } }
    // the change stream waits for news that never comes
    if (method === 'doc.wait_changes') await new Promise((resolve) => setTimeout(resolve, 20_000))
    if (method === 'user.set_prefs') { prefs = { ...prefs, ...params?.merge }; revision += 1 }
    const result = method === 'ws.list' ? { ok: true, workspaces }
      : method === 'session.list_open' ? { ok: true, sessions: [] }
        : method === 'user.get_prefs' || method === 'user.set_prefs' ? { ok: true, prefs, revision }
          : method === 'ws.get_info' ? { ok: true, ...workspaces[0], format_version: '1', protocol_version: PROTOCOL_VERSION, head_commit_id: null, cloned_from: null, principal: 'alice' }
            : method === 'doc.outline' ? { ok: true, entities: [] }
              : method === 'doc.get_changes' ? { ok: true, changes: [], more: false, epoch: 'e1', head_seq: 3 }
                : method === 'ws.get_user_state' ? { ok: true, entries: {}, updated_at: {}, revisions: {} }
                  : { ok: true }
    await route.fulfill({ contentType: 'application/json', body: JSON.stringify({ result }) }).catch(() => undefined)
  })
}

test.describe('AI Workspace on a phone', () => {
  test.use({ viewport: { width: 375, height: 812 } })

  for (const colorScheme of ['light', 'dark'] as const) {
    test(`the home has one title row: its title, search and categories, filters and refresh in the row's menu (${colorScheme})`, async ({ page }) => {
      await page.emulateMedia({ colorScheme })
      await fakeService(page)
      await page.goto('/workspace')
      const list = page.getByTestId('aiws-list')
      await expect(list).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })

      // one title row, the page's; nothing of the home's own phone header is left in the content
      const header = page.getByTestId('mobile-app-header')
      await expect(header).toHaveCount(1)
      await expect(header).toHaveAttribute('data-kind', 'immersive')
      await expect(header.getByTestId('mobile-header-title')).toHaveText('AI Workspace')
      await expect(page.getByTestId('standalone-aiworkspace').locator('header')).toHaveCount(1)
      await expect(list.locator('header')).toHaveCount(0)
      for (const gone of ['aiws-home-tabs', 'aiws-home-search', 'aiws-home-search-toggle', 'aiws-home-filter', 'aiws-home-refresh']) await expect(page.getByTestId(gone), gone).toHaveCount(0)

      // the categories are the row's second row
      const tabs = header.getByTestId('mobile-header-tabs')
      await expect(tabs.getByRole('tab')).toHaveText(['Recent', 'All', 'My', 'Shared with me', 'Presentation'])
      await expect(tabs.getByRole('tab', { name: 'All', exact: true })).toHaveAttribute('aria-selected', 'true')
      await expect(list).toHaveAttribute('data-category', 'all')
      await tabs.getByRole('tab', { name: 'Recent' }).click()
      await expect(list).toHaveAttribute('data-category', 'recent')
      await tabs.getByRole('tab', { name: 'Presentation' }).click()
      await expect(list).toHaveAttribute('data-category', 'sessions')
      await tabs.getByRole('tab', { name: 'My' }).click()
      await expect(list).toHaveAttribute('data-category', 'mine')
      await tabs.getByRole('tab', { name: 'Shared with me' }).click()
      await expect(list).toHaveAttribute('data-category', 'shared')
      await expect(page.getByTestId('aiws-home-empty')).toContainText('Remember this choice')
      await expect(page.getByTestId('aiws-home-new-card')).toHaveCount(0)
      await tabs.getByRole('tab', { name: 'All', exact: true }).click()
      const cards = page.getByTestId('aiws-workspace-card')
      await expect(cards).toHaveCount(workspaces.length)

      // the cards start below the row (immersive: they scroll under it), New and Import float above the bottom
      const row = (await header.boundingBox())!
      const second = (await page.getByTestId('mobile-header-second-row').boundingBox())!
      expect(row.y).toBe(0)
      const first = (await list.locator('.aiws-home-grid > *').first().boundingBox())!
      expect(first.y).toBeGreaterThanOrEqual(second.y + second.height)
      const fab = (await page.getByTestId('aiws-new').boundingBox())!
      expect(fab.y + fab.height).toBeLessThanOrEqual(812 - 16)
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)

      // search: the row turns into the search box, and the cards follow what is typed
      await header.getByTestId('mobile-header-search-button').click()
      await header.getByRole('searchbox').fill('Physics')
      await expect(cards).toHaveCount(1)
      await header.getByRole('button', { name: 'Cancel' }).click()
      await expect(cards).toHaveCount(workspaces.length)

      // filters and refresh: the row's "more" menu
      await header.getByTestId('mobile-header-more').click()
      await expect(page.getByRole('menuitem')).toHaveText(['Filters and sorting', 'Refresh'])
      await page.getByRole('menuitem', { name: 'Filters and sorting' }).click()
      await expect(page.getByTestId('aiws-home-filter-sheet')).toBeVisible()
    })
  }

  test('a workspace’s own page has one title row: the workspace’s name, Back to the list, the canvas picker and the main menu', async ({ page, baseURL }) => {
    await fakeService(page)
    const port = new URL(baseURL!).port
    await page.goto(`http://aiws-2612phn0.localhost:${port}/quarterly-review`)
    await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true', { timeout: 30_000 })

    const header = page.getByTestId('mobile-app-header')
    await expect(header).toHaveCount(1)
    await expect(header.getByTestId('mobile-header-title')).toHaveText('Quarterly review')
    await expect(page.locator('header')).toHaveCount(1)
    await expect(page.getByTestId('aiws-main-toolbar')).toHaveCount(0)
    for (const gone of ['aiws-phone-tools', 'aiws-main-menu', 'aiws-surface-switch']) await expect(page.getByTestId(gone), gone).toHaveCount(0)
    await header.getByTestId('mobile-header-title-button').click()
    await expect(page.getByTestId('aiws-surface-list')).toBeVisible()
    await expect(header.getByTestId('mobile-header-title-button')).toHaveAttribute('aria-expanded', 'true')
    await header.getByTestId('mobile-header-title-button').click()
    await expect(page.getByTestId('aiws-surface-list')).toHaveCount(0)
    await header.getByTestId('mobile-header-more').click()
    await page.locator('[data-menu-source="app"][data-menu-id="workspace"]').click()
    await expect(page.getByTestId('aiws-main-menu-list')).toBeVisible()
    await expect(page.getByTestId('aiws-menu-add-desktop')).toHaveCount(0)
    await page.getByTestId('aiws-menu-close').click()
    await expect(page.getByTestId('aiws-main-menu-list')).toHaveCount(0)
    // the status dock stays above the bottom edge
    const dock = (await page.getByTestId('aiws-status-row').boundingBox())!
    expect(dock.y + dock.height).toBeLessThanOrEqual(812)

    // Back leaves the workspace for the list on the Zone host
    await header.getByTestId('mobile-header-back').click()
    await expect(page).toHaveURL(`http://localhost:${port}/workspace`)
  })

  test('without a service the message stays below the title row', async ({ page }) => {
    await page.goto('/workspace')
    const message = page.getByTestId('aiws-unavailable')
    await expect(message).toBeVisible({ timeout: 30_000 })
    await expect(page.getByTestId('mobile-app-header')).toHaveCount(1)
    const row = (await page.getByTestId('mobile-app-header').boundingBox())!
    expect((await message.boundingBox())!.y).toBeGreaterThanOrEqual(row.y + row.height)
  })
})
