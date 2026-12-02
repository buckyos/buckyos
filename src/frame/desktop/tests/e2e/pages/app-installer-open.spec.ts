import { expect, test } from '@playwright/test'

/**
 * Opening a `.pikg` (PIKG freeze U3): Files names it an App package and installs it as its built-in handler, as
 * Preview is for other files. Mock runtime: the prototype store inspects the mock package read from the Zone.
 */

const envelope = JSON.stringify({ format: 'buckyos-pikg-mock-v1', app: 'paperless', content_available: true })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (!sessionStorage.getItem('pikg-open-test')) {
      localStorage.clear()
      sessionStorage.setItem('pikg-open-test', '1')
    }
    localStorage.setItem('buckyos.prototype.locale.v1', 'en')
  })
})

test('Files shows a .pikg as an App package; opening it opens the installer, and so does Install… in its menu', async ({ page }) => {
  await page.goto('/?scenario=normal')
  await page.waitForFunction(() => !!window.__mockZoneFiles)
  await page.evaluate((body) => window.__mockZoneFiles!.put('/home/Downloads/paperless-2.9.0.pikg', btoa(body)), envelope)
  await page.getByTestId('desktop-app-files').click()
  const files = page.getByTestId('window-files')
  await files.getByRole('cell', { name: 'Downloads', exact: true }).dblclick()
  const row = files.getByRole('row').filter({ hasText: 'paperless-2.9.0.pikg' })
  await expect(row).toContainText('App package')
  await expect(row.locator('[data-file-visual="pikg"]')).toHaveCount(1)
  await files.getByRole('cell', { name: /^paperless-2\.9\.0\.pikg/ }).first().dblclick()
  const dialog = page.getByTestId('app-installer-dialog')
  await expect(dialog.getByTestId('app-installer-install-readiness')).toBeVisible()
  await expect(dialog).toContainText('Paperless')
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(dialog).toHaveCount(0)

  await files.getByRole('cell', { name: /^paperless-2\.9\.0\.pikg/ }).first().click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Install…' }).click()
  await expect(page.getByTestId('app-installer-dialog').getByTestId('app-installer-install-readiness')).toBeVisible()
})
