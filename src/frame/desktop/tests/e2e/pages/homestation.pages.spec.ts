import { expect, test, type Page } from '@playwright/test'

/** Desktop: these pages live under the rail's "More" menu. */
async function openFromMore(page: Page, testId: string) {
  await page.getByTestId('hs-nav-more').click()
  await page.getByTestId(testId).click()
}

function trackErrors(page: Page) {
  const errors: string[] = []
  page.on('console', message => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', error => errors.push(error.message))
  return errors
}

async function openHomeStation(page: Page, search = '') {
  await page.goto(`/homestation${search}`)
  await expect(page.getByTestId('hs-card').first()).toBeVisible()
}

const card = (page: Page, text: string) => page.getByTestId('hs-card').filter({ hasText: text })

async function scrollToCard(page: Page, text: string) {
  const target = card(page, text)
  const scroll = page.getByTestId('hs-feed-scroll')
  await expect.poll(async () => {
    if ((await target.count()) > 0) return true
    await scroll.evaluate(element => element.scrollTo(0, element.scrollHeight))
    return false
  }, { timeout: 15_000, intervals: [250] }).toBe(true)
  await target.first().scrollIntoViewIfNeeded()
  return target.first()
}

test.describe('HomeStation pages: agreement, drafts, mentions, edit history (desktop)', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('L2 the agreement is asked on arrival; browsing goes on, a like asks again and works once agreed', async ({ page }) => {
    const errors = trackErrors(page)
    await page.goto('/homestation?scenario=terms')
    const gate = page.getByTestId('hs-terms-gate')
    await expect(gate).toBeVisible()
    await expect(gate).toHaveAttribute('data-mode', 'visit')
    await expect(gate).toHaveClass(/is-dialog/)
    await expect(gate).toContainText('BuckyOS HomeStation Publishing Agreement')
    await expect(gate).toContainText('Delete when notified')
    await gate.getByTestId('hs-terms-later').click()
    await expect(gate).toHaveCount(0)

    const target = await scrollToCard(page, 'Building a personal AI assistant')
    await target.getByTestId('hs-like').click()
    await expect(gate).toBeVisible()
    await expect(gate).toHaveAttribute('data-mode', 'publish')
    await page.keyboard.press('Escape')
    await expect(gate).toHaveCount(0)
    await expect(target.getByTestId('hs-like')).toHaveAttribute('aria-pressed', 'false')

    await target.getByTestId('hs-like').click()
    await gate.getByTestId('hs-terms-agree').click()
    await expect(gate).toHaveCount(0)
    await page.getByTestId('hs-like-confirm').click()
    await expect(target.getByTestId('hs-like')).toHaveAttribute('aria-pressed', 'true')

    await openFromMore(page, 'hs-nav-prefs')
    await expect(page.getByTestId('hs-prefs-terms')).toContainText('Agreed on')
    expect(errors).toEqual([])
  })

  test('L3 L5 the agreement is readable from the More menu, the preferences and a visitor page footer', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expect(page.getByTestId('hs-terms-gate')).toHaveCount(0)
    await openFromMore(page, 'hs-nav-prefs')
    await page.getByTestId('hs-prefs-terms').click()
    const terms = page.getByTestId('hs-terms')
    await expect(terms).toContainText('BuckyOS HomeStation Publishing Agreement')
    await expect(terms).toContainText('Your content is yours')
    await expect(page.getByTestId('hs-terms-status')).toHaveAttribute('data-accepted', 'true')
    await terms.getByRole('button', { name: 'Back' }).click()
    await expect(page.getByTestId('hs-prefs')).toBeVisible()
    await openFromMore(page, 'hs-nav-terms')
    await expect(page.getByTestId('hs-terms')).toBeVisible()

    await page.goto('/homestation/leo')
    const footer = page.getByTestId('hs-portal-terms-footer')
    await expect(footer).toContainText('Content © its authors')
    await footer.getByTestId('hs-portal-terms').click()
    await expect(page.getByTestId('hs-terms')).toContainText('Publishing means allowing download')
    await expect(page.getByTestId('hs-terms-agree')).toHaveCount(0)
    await page.getByTestId('hs-terms').getByRole('button', { name: 'Back' }).click()
    await expect(page.getByTestId('hs-profile-list')).toBeVisible()
    expect(errors).toEqual([])
  })

  test('P4 P5 the drafts box lists, schedules, unschedules, publishes and deletes drafts', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await openFromMore(page, 'hs-nav-drafts')
    const drafts = page.getByTestId('hs-draft')
    await expect(drafts).toHaveCount(2)
    const packing = drafts.filter({ hasText: 'Packing list for the ridge hike' })
    const meetup = drafts.filter({ hasText: 'Monday reminder' })
    await expect(meetup).toHaveAttribute('data-state', 'scheduled')
    await expect(meetup.getByTestId('hs-draft-state')).toContainText('Scheduled ·')
    await expect(packing.getByTestId('hs-draft-state')).toHaveText('Draft')

    await meetup.getByTestId('hs-draft-unschedule').click()
    await expect(meetup).toHaveAttribute('data-state', 'draft')
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Schedule cancelled' })).toBeVisible()

    await packing.getByTestId('hs-draft-schedule').click()
    const dialog = page.getByRole('dialog', { name: 'Schedule this post' })
    await dialog.getByTestId('hs-draft-schedule-input').fill('2020-01-01T09:00')
    await dialog.getByTestId('hs-draft-schedule-save').click()
    await expect(dialog.getByRole('alert')).toContainText('Pick a time in the future')
    await dialog.getByTestId('hs-draft-schedule-input').fill(`${new Date().getFullYear() + 1}-06-01T09:30`)
    await dialog.getByTestId('hs-draft-schedule-save').click()
    await expect(dialog).toHaveCount(0)
    await expect(packing).toHaveAttribute('data-state', 'scheduled')
    await expect(packing.getByTestId('hs-draft-state')).toContainText('Jun 1')

    await packing.getByTestId('hs-draft-publish').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published.' })).toBeVisible()
    await expect(drafts).toHaveCount(1)

    await meetup.getByTestId('hs-draft-delete').click()
    await page.getByTestId('hs-draft-delete-confirm').click()
    await expect(drafts).toHaveCount(0)
    await expect(page.getByTestId('hs-empty')).toContainText('No drafts')

    await openFromMore(page, 'hs-nav-published')
    await expect(card(page, 'Packing list for the ridge hike')).toHaveCount(1)
    expect(errors).toEqual([])
  })

  test('P10 mentions list the posts that mention you', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await openFromMore(page, 'hs-nav-mentions')
    const list = page.getByTestId('hs-mentions')
    await expect(list.getByTestId('hs-card')).toHaveCount(1)
    await expect(list.getByTestId('hs-mention-meta')).toContainText('Mentioned you')
    await expect(list.getByTestId('hs-like')).toBeVisible()
    expect(errors).toEqual([])
  })

  test('E1 own posts offer Edit in the feed, on My homepage and in the detail view', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const own = await scrollToCard(page, 'Spent the weekend wiring HomeStation into my OOD')
    await own.getByTestId('hs-card-more').click()
    await expect(page.getByRole('menuitem', { name: /Edit \(publish a new version\)/ })).toBeVisible()
    await page.keyboard.press('Escape')
    await page.getByTestId('hs-nav-profile').click()
    const mine = page.getByTestId('hs-profile-list').getByTestId('hs-card').filter({ hasText: 'Spent the weekend wiring HomeStation' })
    await mine.getByTestId('hs-card-more').click()
    await expect(page.getByRole('menuitem', { name: /Edit \(publish a new version\)/ })).toBeVisible()
    await page.keyboard.press('Escape')
    await mine.getByText('Spent the weekend wiring HomeStation').click()
    await page.getByTestId('hs-detail').getByTestId('hs-card-more').click()
    await expect(page.getByRole('menuitem', { name: /Edit \(publish a new version\)/ })).toBeVisible()
    expect(errors).toEqual([])
  })

  test('E4 editing a comment adds a version; the edit history lists and compares versions', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await openFromMore(page, 'hs-nav-published')
    await page.getByTestId('hs-published-kind-comments').click()
    const comment = card(page, 'Great essay — the cost curve argument')
    await comment.getByTestId('hs-card-more').click()
    await expect(page.getByTestId('hs-menu-versions')).toHaveCount(0)
    await page.getByRole('menuitem', { name: /Edit \(publish a new version\)/ }).click()
    const editor = page.getByRole('dialog', { name: 'Edit post' })
    await editor.getByRole('textbox').fill('Great essay — the cost curve argument convinced me to move all my photos and mail home.')
    await editor.getByTestId('hs-edit-submit').click()
    await expect(editor).toHaveCount(0)

    await card(page, 'move all my photos and mail home').getByTestId('hs-card-more').click()
    await page.getByTestId('hs-menu-versions').click()
    const history = page.getByTestId('hs-versions')
    await expect(history.getByTestId('hs-version-row')).toHaveCount(2)
    await expect(history.getByTestId('hs-version-row').first()).toHaveAttribute('data-current', 'true')
    const diff = history.getByTestId('hs-diff-text')
    await expect(diff.locator('ins')).toContainText(['all'])
    await expect(diff.locator('ins').last()).toContainText('and mail')
    await history.getByTestId('hs-version-row').last().click()
    await expect(page.getByTestId('hs-version-banner')).toHaveAttribute('data-state', 'outdated')
    await page.getByTestId('hs-open-versions').click()
    await expect(page.getByTestId('hs-versions')).toBeVisible()
    expect(errors).toEqual([])
  })

  test('E4 comments on an earlier version open that version', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const updated = await scrollToCard(page, 'Just shipped the new decentralized identity')
    await updated.getByTestId('hs-updated-badge').click()
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    const older = page.getByTestId('hs-older-comments')
    await expect(older.getByTestId('hs-old-version').first()).toHaveAttribute('data-openable', 'true')
    await expect(older.getByTestId('hs-old-version').first()).toHaveText('On version 1')
    await older.getByTestId('hs-old-version').first().click()
    await expect(page.getByTestId('hs-version-banner')).toHaveAttribute('data-state', 'outdated')
    await expect(page.getByTestId('hs-detail')).toContainText('under 200ms')
    await page.getByTestId('hs-open-versions').click()
    const history = page.getByTestId('hs-versions')
    await expect(history.getByTestId('hs-diff-text').locator('del')).not.toHaveCount(0)
    await expect(history.getByTestId('hs-diff-text').locator('ins').first()).toBeVisible()
    await expect(history).toContainText('Kept on your HomeStation')
    expect(errors).toEqual([])
  })
})

test.describe('HomeStation pages on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true })

  test('L2 the agreement is a full page on a phone and the Me page leads to drafts, mentions and the agreement', async ({ page }) => {
    const errors = trackErrors(page)
    await page.goto('/homestation?scenario=terms')
    const gate = page.getByTestId('hs-terms-gate')
    await expect(gate).toBeVisible()
    await expect(gate).toHaveClass(/is-page/)
    const box = await gate.locator('.hs-terms-panel').boundingBox()
    expect(box?.width).toBe(390)
    await gate.getByTestId('hs-terms-agree').click()
    await expect(gate).toHaveCount(0)

    // No tab bar: Me is in the title row's "more" menu.
    await page.getByTestId('mobile-header-more').click()
    await page.locator('[data-menu-source="app"][data-menu-id="me"]').click()
    await page.getByTestId('hs-me-terms').click()
    await expect(page.getByTestId('hs-terms-status')).toHaveAttribute('data-accepted', 'true')
    await page.getByRole('button', { name: 'Back' }).click()
    await page.getByTestId('hs-me-drafts').click()
    await expect(page.getByTestId('hs-draft')).toHaveCount(2)
    await page.getByRole('button', { name: 'Back' }).click()
    await page.getByTestId('hs-me-mentions').click()
    await expect(page.getByTestId('hs-mentions').getByTestId('hs-card')).toHaveCount(1)
    expect(errors).toEqual([])
  })
})
