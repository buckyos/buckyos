import { test, expect } from '@playwright/test'
import { selectGoto } from '../fixtures/selectDialog'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'en'))
})

test('save is explicit, keeps the source untrusted and opens the resulting folder', async ({ page }) => {
  const query = new URLSearchParams({ url: 'http://192.168.2.15/path/sample.txt', page_url: 'https://source.example/view' })
  await page.goto('/sysdlg/saveas?' + query)
  await expect(page.getByRole('alert')).toContainText('private network')
  await expect(page.getByRole('textbox')).toHaveValue('sample.txt')
  await expect(page.getByText('Source page', { exact: false })).toContainText('unverified')
  await expect(page.getByRole('link', { name: 'Change Zone' })).toHaveAttribute('href', /go\/file.saveas#v=1&.*choose=1/)
  await page.reload()
  await page.getByRole('textbox').fill('new.txt')
  expect(await page.evaluate(() => localStorage.getItem('buckyos.desktop.mock-downloads.v1'))).toBeNull()
  await page.getByRole('button', { name: 'Save file' }).click()
  await expect(page.getByRole('progressbar')).toBeVisible()
  await expect(page.getByRole('link', { name: 'Open in Files' })).toHaveAttribute('href', /\/app\/files\?path=.*Downloads/, { timeout: 15000 })
  await expect(page.getByRole('link', { name: 'Return to source page' })).toHaveAttribute('href', 'https://source.example/view')
  await expect(page.getByRole('status')).toContainText('new.txt')
  await page.reload()
  await expect(page.getByRole('button', { name: 'Save file' })).toBeEnabled()
  expect(await page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.desktop.mock-downloads.v1')!).length)).toBe(1)
})

test('no arbitrary redirect or duplicate business parameters', async ({ page }) => {
  for (const key of ['url', 'redirect_url', 'zone', 'dir']) {
    await page.goto('/sysdlg/saveas?url=https://example.org/file&' + key + '=x')
    await expect(page.getByRole('alert')).toContainText('invalid')
    await expect(page.getByRole('button', { name: 'Save file' })).toHaveCount(0)
  }
})

test('password help only supplies a bound navigation', async ({ page }) => {
  await page.goto('/login#forgot-password')
  await expect(page.getByTestId('login-forgot-password-help')).toBeVisible()
  await expect(page.getByRole('link', { name: 'Open in the BuckyOS App' })).toHaveAttribute('href', 'buckyos://owner.reset?v=1&zone=127.0.0.1')
  await expect(page.locator('canvas[aria-label]')).toBeVisible()
})

test('save passes the chosen writable directory to download.create', async ({ page }) => {
  await page.goto('/sysdlg/saveas?url=https://example.org/document.pdf')
  await page.getByRole('button', { name: 'Downloads' }).click()
  const picker = page.getByTestId('select-dialog')
  await expect(picker).toHaveAttribute('data-mode', 'folder')
  await selectGoto(picker, '/home/Documents')
  await picker.getByTestId('select-confirm').click()
  await expect(page.getByRole('button', { name: '/home/Documents' })).toBeVisible()
  await page.getByRole('button', { name: 'Save file' }).click()
  await expect(page.getByRole('progressbar')).toBeVisible()
  await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem('buckyos.desktop.mock-downloads.v1') || '[]')[0]?.dir)).toBe('/home/Documents')
})

test('the configured app receives the intent, an explicit system page bypasses it', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({
    intentHandlers: { 'file.saveas': { app: 'notes', path: '/import' } },
  })))
  await page.route('https://127.0.0.1/app/notes/import*', route => route.fulfill({ body: 'Import' }))
  const query = new URLSearchParams({ url: 'https://example.org/file?a=1&b=2#p', name: 'My note' })
  await page.goto('/sysdlg/saveas?' + query + '#direct')
  await expect(page.getByRole('button', { name: 'Save file' })).toBeEnabled()
  await page.goto('/sysdlg/saveas?' + query)
  await expect(page).toHaveURL('https://127.0.0.1/app/notes/import?' + query)
})

test('login returns to the original confirmation without starting a task', async ({ page }) => {
  await page.addInitScript(() => {
    if (!localStorage.getItem('buckyos.mock.control-panel.v1')) {
      localStorage.setItem('buckyos.mock.control-panel.v1', JSON.stringify({ session: { kind: 'anonymous' } }))
    }
  })
  const destination = '/sysdlg/saveas?url=https%3A%2F%2Fexample.org%2Freport.pdf#direct'
  await page.goto(destination)
  await page.getByLabel('Username').fill('bob')
  await page.getByLabel('Password').fill('a-password')
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page).toHaveURL(destination)
  await expect(page.getByRole('textbox')).toHaveValue('report.pdf')
  expect(await page.evaluate(() => localStorage.getItem('buckyos.desktop.mock-downloads.v1'))).toBeNull()
})
