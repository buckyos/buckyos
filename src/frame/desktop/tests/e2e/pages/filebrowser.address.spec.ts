import { test, expect, type Locator } from '@playwright/test'

async function go(pane: Locator, address: string) {
  await pane.page().keyboard.press('Control+l')
  await pane.getByRole('textbox', { name: 'Path', exact: true }).fill(address)
  await pane.page().keyboard.press('Enter')
}

test('An address Files cannot open leaves both panes where they are', async ({ page }) => {
  const logs: string[] = []
  page.on('console', (message) => logs.push(message.text()))
  page.on('pageerror', (error) => logs.push(error.message))
  await page.setViewportSize({ width: 1600, height: 1000 })
  await page.goto('/?scenario=normal&fbData=mock')
  await page.getByTestId('desktop-app-files').click()
  const win = page.getByTestId('window-files')
  await win.getByRole('tab').first().waitFor()
  await win.getByRole('cell', { name: 'Documents', exact: true }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: /right/i }).click()

  const addresses = {
    left: ['https://share.example/s/secret-token', 'ftp://user:secret-token@example/a', 'cyfs://other-zone/home', 'asdf qwer'],
    right: ['https://share.example/s/secret-token', 'mailto:a@b'],
  }
  for (const side of ['left', 'right'] as const) {
    const pane = win.locator(`[data-pane="${side}"]`)
    const row = pane.getByRole('row').nth(1)
    await row.click()
    const before = await pane.getByRole('row').allTextContents()
    for (const address of addresses[side]) {
      await go(pane, address)
      const toast = win.locator('.files-toast')
      await expect(toast).toHaveText('Files cannot open this address. Enter the path of a folder.')
      await expect(row).toHaveAttribute('aria-selected', 'true')
      expect(await pane.getByRole('row').allTextContents()).toEqual(before)
      await expect(toast).toHaveCount(0)
    }
  }
  expect(logs.join('\n')).not.toContain('secret-token')
})

test('A folder path opens in every form it is shown or copied in', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.goto('/?scenario=normal&fbData=mock')
  await page.getByTestId('desktop-app-files').click()
  const win = page.getByTestId('window-files')
  await win.getByRole('cell', { name: 'Documents', exact: true }).dblclick()
  const inside = win.getByRole('cell', { name: 'Kyoto Trip Plan.md', exact: true })
  await inside.waitFor()
  await win.getByRole('button', { name: 'Copy path', exact: true }).first().click()
  const copied = await page.evaluate(() => navigator.clipboard.readText())
  expect(copied).toMatch(/^cyfs:\/\/\/home\/.*Documents$/)
  const path = copied.slice('cyfs://'.length)
  for (const address of [copied, path, path.slice(1)]) {
    await go(win, '/')
    await expect(inside).toHaveCount(0)
    await go(win, address)
    await expect(inside).toBeVisible()
  }
})
