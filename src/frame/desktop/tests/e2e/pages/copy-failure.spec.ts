import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'
import { seedWorkflow } from '../fixtures/workflow'

/* CP-01 A copy the browser refuses is said where it was asked for, never taken for done (剪贴板规范 §3.6). The terminal,
 * the mind map and a published table have theirs in terminal.spec.ts, aiworkspace/clipboard.spec.ts and
 * aiworkspace/sources.spec.ts. */

const FAILED = 'Could not copy: the browser did not allow writing to the clipboard.'

/** From here on neither the async clipboard nor the browser's copy command writes anything. */
async function refuseCopies(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: () => Promise.reject(new DOMException('refused', 'NotAllowedError')) } })
    document.execCommand = () => false
  })
  await page.setViewportSize({ width: 1440, height: 900 })
}

test('CP-01 a share’s link and content ID', async ({ page }) => {
  await refuseCopies(page)
  await page.goto('/?open-app=my-content')
  await page.getByTestId('mc-row').filter({ hasText: 'Link' }).filter({ hasText: 'Active' }).first().click()
  const detail = page.getByTestId('mc-detail')
  await detail.getByTestId('mc-detail-copy').click()
  await expect(detail.getByTestId('mc-detail-copy-failed')).toHaveText(FAILED)
  await expect(detail.getByTestId('mc-detail-copy')).toHaveText('Copy link')
  await detail.locator('details').filter({ has: page.getByTestId('mc-detail-objid') }).locator('summary').click()
  await detail.getByRole('button', { name: 'Copy ID', exact: true }).click()
  await expect(detail.getByTestId('mc-detail-copy-id-failed')).toHaveText(FAILED)
})

test('CP-01 a workflow node’s ID', async ({ page }) => {
  await refuseCopies(page)
  await page.goto('/?scenario=normal')
  await seedWorkflow(page)
  await openFromAllApps(page, 'workflow')
  const win = page.getByTestId('window-workflow')
  await win.getByRole('button', { name: /^Photo pipeline v3/ }).first().click()
  await win.locator('.react-flow__node').filter({ hasText: 'Scan' }).click()
  await win.getByTestId('workflow-copy-id').click()
  await expect(win.getByRole('alert').filter({ hasText: FAILED })).toBeVisible()
})

test('CP-01 my share link in Add Friend', async ({ page }) => {
  await refuseCopies(page)
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'my-network')
  const win = page.getByTestId('window-my-network')
  await win.getByTestId('my-network-add-friend').click()
  // offered when the other side cannot be reached
  await win.getByLabel('Find people').fill('did:bns:quinn')
  await win.getByRole('button', { name: /Quinn/ }).first().click()
  await win.getByTestId('copy-share-link').click()
  await expect(win.getByTestId('copy-share-link-failed')).toHaveText(FAILED)
  await expect(win.getByTestId('copy-share-link')).toHaveText('Copy my share link')
})

test('CP-01 a DID in Users and Agents', async ({ page }) => {
  await refuseCopies(page)
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'users-agents')
  const win = page.getByTestId('window-users-agents')
  await win.getByText('Carol').click()
  await win.getByRole('button', { name: 'Copy DID' }).first().click()
  await expect(win.getByRole('alert').filter({ hasText: FAILED })).toBeVisible()
})
