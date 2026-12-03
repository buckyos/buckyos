import { expect, test, type Page } from '@playwright/test'
import type { HeaderState } from 'buckyos/app-frame'

/** The phone's title row as the shell draws it (`header.v3`): a title that pulls down the App's own panel, and a button
 * at the end of the address row. Drawn alone from `tests/e2e/fixtures/mobileHeaderHarness.tsx`, with two parts of an
 * App registering into it. */

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

type Part = 'base' | 'top'
type HarnessWindow = { __header: { set(part: Part, header: HeaderState): void; events: unknown[] } }

async function mount(page: Page) {
  await page.goto('/?scenario=normal')
  await expect(page.getByTestId('desktop-pages')).toBeVisible()
  await page.evaluate(async () => {
    const harness = '/tests/e2e/fixtures/mobileHeaderHarness.tsx'
    const { mountHeaderHarness } = await import(harness)
    ;(window as unknown as HarnessWindow).__header = mountHeaderHarness()
  })
  await expect(page.getByTestId('header-harness').getByTestId('mobile-app-header')).toBeVisible()
}
const set = (page: Page, part: Part, header: HeaderState) =>
  page.evaluate(([part, header]) => (window as unknown as HarnessWindow).__header.set(part, header), [part, header] as const)
const events = (page: Page) => page.evaluate(() => (window as unknown as HarnessWindow).__header.events)

test('the title only tells the part that set the panel; the address row ends with the App’s button', async ({ page }) => {
  await mount(page)
  const row = page.getByTestId('header-harness')
  // One part has a title menu; a later one pulls its own panel down from the title and owns the address row.
  await set(page, 'base', { title: 'Agent', title_menu: [{ id: 'home', label: 'Home' }] })
  await set(page, 'top', { title_panel: {}, second_row: { kind: 'address', value: 'a.example', action: { id: 'add', label: 'Give a task', icon: 'plus' } } })
  const title = row.getByTestId('mobile-header-title-button')
  await expect(title).toHaveAttribute('data-panel', 'closed')
  await expect(title).toHaveAttribute('aria-expanded', 'false')
  await title.tap()
  await expect(page.getByRole('menu')).toHaveCount(0)
  await expect.poll(() => events(page)).toEqual([{ part: 'top', event: { kind: 'title' } }])
  await set(page, 'top', { title_panel: { open: true }, second_row: { kind: 'address', value: 'a.example', action: { id: 'add', label: 'Give a task', icon: 'plus' } } })
  await expect(title).toHaveAttribute('data-panel', 'open')
  await expect(title).toHaveAttribute('aria-expanded', 'true')

  const action = row.getByTestId('mobile-header-address-action')
  await expect(action).toHaveAccessibleName('Give a task')
  await expect(action).toHaveText('')
  await action.tap()
  await expect.poll(() => events(page)).toEqual([{ part: 'top', event: { kind: 'title' } }, { part: 'top', event: { kind: 'address_action', id: 'add' } }])
  // The button is not the form's: the address is not submitted.
  await expect(row.getByTestId('mobile-header-address').locator('input')).toHaveValue('a.example')

  // An icon the shell does not have: the label shows. Without the panel the first part's title menu is back.
  await set(page, 'top', { title_panel: null, second_row: { kind: 'address', value: 'a.example', action: { id: 'add', label: 'Add', icon: 'no-such-icon' } } })
  await expect(action).toHaveText('Add')
  await expect(title).not.toHaveAttribute('data-panel')
  await title.tap()
  await page.getByRole('menuitem', { name: 'Home' }).tap()
  await expect.poll(async () => (await events(page)).slice(2)).toEqual([{ part: 'base', event: { kind: 'title', id: 'home' } }])
  await set(page, 'top', { title_panel: null, second_row: { kind: 'address', value: 'a.example' } })
  await expect(action).toHaveCount(0)
})
