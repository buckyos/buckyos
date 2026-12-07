import { expect, test, type Page } from '@playwright/test'

/**
 * "Send a copy…" (TODO #798 §3 D) where the browser can share files: the system share sheet, stubbed here, gets the
 * file itself. On a phone it takes the place of "Download to this device" (B); a computer keeps both. Without file
 * sharing (Linux Chrome, desktop Firefox) there is no D and B stays.
 */

type Shared = { name: string; type: string; size: number }

async function stubShareSheet(page: Page) {
  await page.addInitScript(() => {
    const shared: Array<{ name: string; type: string; size: number }> = []
    Object.assign(window, { __shared: shared })
    Object.defineProperty(navigator, 'canShare', { configurable: true, value: (data?: { files?: File[] }) => !!data?.files?.length })
    Object.defineProperty(navigator, 'share', {
      configurable: true,
      value: async (data: { files?: File[] }) => { for (const file of data.files ?? []) shared.push({ name: file.name, type: file.type, size: file.size }) },
    })
  })
}

const sharedFiles = (page: Page) => page.evaluate(() => (window as unknown as { __shared: Shared[] }).__shared)

/** The alias picture of /home/Documents in Preview: on a phone it opens with a tap, on a computer with a double click. */
async function openKyotoPicture(page: Page, phone: boolean) {
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-app-files').click()
  const files = page.getByTestId('filebrowser')
  const row = (name: string) => files.locator('[data-item-key]').filter({ hasText: name }).first()
  if (phone) {
    await row('Documents').click()
    await row('kyoto-temple-0412 (alias).jpg').click()
  } else {
    await row('Documents').dblclick()
    await row('kyoto-temple-0412 (alias).jpg').dblclick()
  }
  const preview = page.getByTestId('content-preview').last()
  await expect(preview).toHaveAttribute('data-renderer', 'image', { timeout: 15_000 })
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  return preview
}

test.describe('on a phone', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test('Preview: Send a copy… replaces Download to this device and hands over the file', async ({ page }) => {
    await stubShareSheet(page)
    const preview = await openKyotoPicture(page, true)
    await preview.tap()
    await page.getByTestId('content-preview-more').click()
    const send = page.getByTestId('content-preview-menu-send-copy')
    await expect(send).toHaveAttribute('data-state', 'ready')
    await expect(send).toHaveText('Send a copy…')
    await expect(page.getByTestId('content-preview-menu-download')).toHaveCount(0)
    await expect(page.getByTestId('content-preview-menu-copy-image')).toBeVisible()
    await send.click()
    await expect.poll(() => sharedFiles(page)).toEqual([expect.objectContaining({ name: 'kyoto-temple-0412.jpg' })])
    expect((await sharedFiles(page))[0].size).toBeGreaterThan(0)
  })

  test('Preview without file sharing keeps Download to this device', async ({ page }) => {
    const preview = await openKyotoPicture(page, true)
    await preview.tap()
    await page.getByTestId('content-preview-more').click()
    await expect(page.getByTestId('content-preview-menu-download')).toHaveText(/Download to this device/)
    await expect(page.getByTestId('content-preview-menu-send-copy')).toHaveCount(0)
  })

  test('Files: one selected file sends a copy instead of downloading', async ({ page }) => {
    await stubShareSheet(page)
    await page.goto('/?scenario=normal')
    await page.getByTestId('desktop-app-files').click()
    const files = page.getByTestId('filebrowser')
    await files.locator('[data-item-key]').filter({ hasText: 'Documents' }).first().click()
    const row = files.getByRole('button', { name: /Kyoto Trip Plan\.md/ }).first()
    const box = (await row.boundingBox())!
    const at = { pointerId: 1, pointerType: 'touch', clientX: box.x + 40, clientY: box.y + box.height / 2 }
    await row.dispatchEvent('pointerdown', at)
    await page.waitForTimeout(500)
    await row.dispatchEvent('pointerup', at)
    await expect(page.getByTestId('mobile-header-title')).toHaveText('1 selected')
    await page.getByTestId('mobile-header-more').click()
    const menu = page.getByRole('menu', { name: 'App menu' })
    const send = menu.getByRole('menuitem', { name: 'Send a copy…', exact: true })
    await expect(send).toBeEnabled()
    await expect(menu.getByRole('menuitem', { name: 'Download to this device', exact: true })).toHaveCount(0)
    await expect(menu.getByRole('menuitem', { name: 'Copy', exact: true })).toBeVisible()
    await send.click()
    await expect.poll(() => sharedFiles(page)).toEqual([expect.objectContaining({ name: 'Kyoto Trip Plan.md' })])
  })

  test('chat: a received file sends a copy where a computer downloads it', async ({ page }) => {
    await stubShareSheet(page)
    await page.goto(`/messagehub?entityId=${encodeURIComponent('did:buckyos:person:alice')}`)
    const card = page.getByTestId('conversation-history').getByTestId('attachment-file').filter({ hasText: 'design-brief.pdf' })
    await expect(card).toBeVisible({ timeout: 15_000 })
    await card.scrollIntoViewIfNeeded()
    await expect(card.getByTestId('attachment-download')).toHaveCount(0)
    const send = card.getByTestId('attachment-send-copy')
    await expect(send).toHaveAccessibleName('Send a copy of design-brief.pdf…')
    await send.tap()
    await expect.poll(() => sharedFiles(page), { timeout: 10_000 }).toEqual([expect.objectContaining({ name: 'design-brief.pdf' })])
  })
})

test('a computer that can share files keeps Download to this device and adds Send a copy…', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await stubShareSheet(page)
  const preview = await openKyotoPicture(page, false)
  await preview.hover()
  await page.getByTestId('content-preview-more').click()
  await expect(page.getByTestId('content-preview-menu-download')).toBeVisible()
  const send = page.getByTestId('content-preview-menu-send-copy')
  await expect(send).toHaveAttribute('data-state', 'ready')
  await send.click()
  await expect.poll(() => sharedFiles(page)).toEqual([expect.objectContaining({ name: 'kyoto-temple-0412.jpg' })])
})
