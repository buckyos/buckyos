import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

/**
 * Who can use an App, on the App Service detail page on a phone (mock control panel): the installing account picks
 * one of three presets of the App availability policy, and for "specific people or groups" adds and removes users and
 * system user groups. Every change is one `apps.availability.set` against the policy's revision.
 */

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

const MOCK_KEY = 'buckyos.mock.control-panel.v1'
const ALICE_APP = 'home-assistant.buckyos.bns.did@alice'
const BOB_APP = 'nostr-relay.buckyos.bns.did@bob'

interface Policy { group_rules: Array<{ group_id: string; effect: string }>; user_rules: Array<{ user_id: string; effect: string }>; revision: number; updated_by: string }
const policy = (page: Page) => page.evaluate(([key, app]) => (JSON.parse(window.localStorage.getItem(key) ?? '{}') as { app_availability?: Record<string, Policy> }).app_availability?.[app] ?? null, [MOCK_KEY, ALICE_APP] as const)

async function openDetail(page: Page, app: string) {
  await page.goto('/?scenario=normal')
  await expect(page.getByTestId('mobile-taskbar')).toBeAttached()
  await openFromAllApps(page, 'app-service')
  await page.getByTestId(`app-service-card-${app}`).click()
  await expect(page.getByText('Docker Engine')).toBeVisible()
}

test('the installing account chooses who can use its App: only me, specific people or groups, everyone with visitors', async ({ page }, testInfo) => {
  // A system user group of the Zone, for the owner to let in.
  await page.addInitScript((key) => {
    if (window.localStorage.getItem(key)) return
    window.localStorage.setItem(key, JSON.stringify({ user_groups: [{ group_id: 'family', name: 'Family', updated_by: 'alice', created_at: 1, updated_at: 1, members: ['bob'] }] }))
  }, MOCK_KEY)
  await openDetail(page, ALICE_APP)
  const section = page.getByTestId('app-service-availability')
  await section.scrollIntoViewIfNeeded()
  await expect(section.getByRole('heading')).toHaveText('Who can use it')
  await expect(section.getByRole('radio')).toHaveText([/Only me/, /Specific people or groups/, /Everyone, including visitors/])
  await expect(page.getByTestId('app-service-availability-preset-owner')).toHaveAttribute('aria-checked', 'true')
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)

  // Specific people: nobody yet, nothing written; then a person and a group, one change each.
  await page.getByTestId('app-service-availability-preset-selected').click()
  await expect(page.getByTestId('app-service-availability-empty')).toBeVisible()
  expect(await policy(page)).toBeNull()
  const add = page.getByTestId('app-service-availability-add')
  await expect(add.locator('option')).toHaveText(['Add a person or group…', 'bob', 'dave', 'Family'])
  await add.selectOption('user:bob')
  const entries = page.getByTestId('app-service-availability-entry')
  await expect(entries).toHaveCount(1)
  await expect(entries.first()).toContainText('bob')
  await expect(entries.first()).toContainText('Person')
  await add.selectOption('group:family')
  await expect(entries).toHaveCount(2)
  await expect(entries.nth(1)).toHaveAttribute('data-id', 'group:family')
  await expect(entries.nth(1)).toContainText('Family')
  expect(await policy(page)).toMatchObject({ user_rules: [{ user_id: 'bob', effect: 'allow' }], group_rules: [{ group_id: 'group:family', effect: 'allow' }], revision: 2, updated_by: 'alice' })
  await section.screenshot({ path: testInfo.outputPath('availability-selected.png') })

  // Removing one keeps the other.
  await entries.first().getByTestId('app-service-availability-remove').click()
  await expect(entries).toHaveCount(1)
  expect((await policy(page))?.user_rules).toEqual([])

  // Everyone, with visitors: the anonymous group and every account type are let in; the group stays for later.
  await page.getByTestId('app-service-availability-preset-public').click()
  await expect(section).toHaveAttribute('data-preset', 'public')
  await expect(entries).toHaveCount(0)
  await expect.poll(async () => (await policy(page))?.group_rules.map((rule) => `${rule.group_id}:${rule.effect}`)).toEqual(['group:family:allow', 'guest:allow', 'admins:allow', 'users:allow', 'limited:allow'])
  // It is read back as it was left.
  await openDetail(page, ALICE_APP)
  await expect(page.getByTestId('app-service-availability-preset-public')).toHaveAttribute('aria-checked', 'true')

  // Only me: no one but the owner.
  await page.getByTestId('app-service-availability-preset-owner').click()
  await expect.poll(async () => policy(page)).toMatchObject({ group_rules: [], user_rules: [], revision: 5 })
})

test('a change on a revision that moved on says so and shows the policy as it is', async ({ page }) => {
  await openDetail(page, ALICE_APP)
  await page.getByTestId('app-service-availability-preset-selected').click()
  // Somebody else changed the policy meanwhile.
  await page.evaluate(([key, app]) => {
    const state = JSON.parse(window.localStorage.getItem(key) ?? '{}') as Record<string, unknown> & { app_availability?: Record<string, unknown> }
    state.app_availability = { ...state.app_availability, [app]: { schema_version: 1, app_instance_id: app, default_effect: 'deny', group_rules: [{ group_id: 'guest', effect: 'allow' }], user_rules: [], revision: 3, updated_by: 'alice', updated_at: 1 } }
    window.localStorage.setItem(key, JSON.stringify(state))
  }, [MOCK_KEY, ALICE_APP] as const)
  await page.getByTestId('app-service-availability-add').selectOption('user:bob')
  await expect(page.getByTestId('app-service-availability-failed')).toContainText('revision conflict')
  await expect(page.getByTestId('app-service-availability-preset-public')).toHaveAttribute('aria-checked', 'true')
})

test('only the installing account sees it', async ({ page }) => {
  await openDetail(page, BOB_APP)
  await expect(page.getByTestId('app-service-availability')).toHaveCount(0)
})

test('it follows the language', async ({ page }) => {
  await page.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await page.goto('/?scenario=normal')
  await expect(page.getByTestId('mobile-taskbar')).toBeAttached()
  await openFromAllApps(page, 'app-service')
  await page.getByTestId(`app-service-card-${ALICE_APP}`).click()
  await expect(page.getByTestId('app-service-availability')).toBeVisible()
  const section = page.getByTestId('app-service-availability')
  await expect(section.getByRole('heading')).toHaveText('访问范围')
  await expect(section.getByRole('radio')).toHaveText([/只有我/, /指定的人或组/, /所有人含访客/])
})
