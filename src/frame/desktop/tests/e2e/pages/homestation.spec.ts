import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'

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
  await expect(page.getByTestId('hs-info-panel')).toHaveCount(0)
}

const card = (page: Page, text: string) => page.getByTestId('hs-card').filter({ hasText: text })
/** Your own posts and reposts are in the feed too (F1): this one is someone else's. */
const othersCard = (page: Page, text: string) => card(page, text).filter({ hasNot: page.locator('[data-reason="own"]') })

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

async function openMenuItem(page: Page, cardText: string, item: RegExp) {
  const target = await scrollToCard(page, cardText)
  await target.getByTestId('hs-card-more').click()
  await page.getByRole('menuitem', { name: item }).click()
}

test.describe('HomeStation prototype (architecture v0.6)', () => {
  test.use({ viewport: { width: 1440, height: 900 } })

  test('people are found with the shared FindPeople and picked with the shared PeoplePicker', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await openFromMore(page, 'hs-nav-sources')
    const find = page.getByTestId('hs-follow-people')
    await find.getByLabel('Find people').fill('foodie')
    await find.getByTestId('find-people-result').filter({ hasText: 'Foodie Explorer' }).getByRole('button', { name: 'Follow' }).click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Following' })).toBeVisible()
    await expect(page.getByTestId('hs-source-row').filter({ hasText: 'Foodie Explorer' })).toBeVisible()
    await find.getByLabel('Find people').fill('david')
    const david = find.getByTestId('find-people-result').filter({ hasText: 'David Liu' })
    await expect(david).toBeVisible()
    await expect(david.getByRole('button', { name: 'Follow' })).toHaveCount(0)
    await find.getByLabel('Find people').fill('https://nina.buckyos.io/homestation/nina')
    await expect(find.getByTestId('find-people-section-homestation-url')).toContainText('nina')

    await openFromMore(page, 'hs-nav-prefs')
    await page.getByTestId('hs-mute-person').click()
    const picker = page.getByRole('dialog', { name: 'Hide a person' })
    await picker.getByRole('button', { name: 'Sarah Kim', exact: true }).click()
    await picker.getByRole('button', { name: 'Hide', exact: true }).click()
    await expect(page.getByTestId('hs-mute-list')).toContainText('Sarah Kim')

    const audience = page.getByTestId('hs-default-audience')
    await audience.getByRole('radio', { name: 'Specific DIDs' }).click()
    await audience.getByTestId('hs-default-audience-choose').click()
    const who = page.getByRole('dialog', { name: 'Who can see it' })
    await who.getByRole('button', { name: 'Foodie Explorer', exact: true }).click()
    await who.getByRole('button', { name: 'Use these people', exact: true }).click()
    await expect(audience.getByTestId('hs-default-audience-people')).toContainText('Foodie Explorer')
    expect(errors).toEqual([])
  })

  test('A06 video without ready resources is not offered as playable', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-filter-videos').click()
    const ready = card(page, 'Building a personal AI assistant')
    await expect(ready.getByTestId('hs-play')).toBeVisible()
    const preparing = card(page, 'Procedural world generation')
    await expect(preparing.getByTestId('hs-resource-state')).toHaveAttribute('data-state', 'preparing')
    await expect(preparing.getByTestId('hs-play')).toHaveCount(0)
    const unavailable = card(page, 'Boss fight preview')
    await expect(unavailable.getByTestId('hs-resource-state')).toHaveAttribute('data-state', 'unavailable')
    await expect(unavailable.getByTestId('hs-play')).toHaveCount(0)
    await expect(unavailable.getByRole('button', { name: 'Retry' })).toBeVisible()
    expect(errors).toEqual([])
  })

  test('A74 first like explains that likes are public; bookmarks stay private', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const target = othersCard(page, 'New design explorations')
    await target.getByTestId('hs-like').click()
    const notice = page.getByRole('dialog', { name: 'Likes are public' })
    await expect(notice).toBeVisible()
    await expect(notice).toContainText('Bookmarks stay private')
    await page.getByTestId('hs-like-confirm').click()
    await expect(target.getByTestId('hs-like')).toHaveAttribute('aria-pressed', 'true')
    await (await scrollToCard(page, 'Just shipped the new decentralized identity')).getByTestId('hs-like').click()
    await expect(page.getByRole('dialog', { name: 'Likes are public' })).toHaveCount(0)
    await openFromMore(page, 'hs-nav-published')
    await page.getByTestId('hs-published-kind-reactions').click()
    await expect(page.getByTestId('hs-card').filter({ hasText: 'New design explorations' })).toBeVisible()
    expect(errors).toEqual([])
  })

  test('A11 A43 bookmarks are private by default and never reach the visitor view', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const target = card(page, 'Building a personal AI assistant')
    await target.getByTestId('hs-bookmark').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Bookmarked privately' })).toBeVisible()
    await openFromMore(page, 'hs-nav-bookmarks')
    const saved = card(page, 'Building a personal AI assistant')
    await expect(saved.getByTestId('hs-saved-meta')).toContainText('Private bookmark')
    await openFromMore(page, 'hs-nav-published')
    await page.getByTestId('hs-published-kind-reactions').click()
    await expect(page.getByTestId('hs-published')).toBeVisible()
    await expect(card(page, 'Building a personal AI assistant')).toHaveCount(0)
    await page.getByTestId('hs-nav-profile').click()
    for (const reader of ['anonymous', 'friend']) {
      await page.getByTestId(`hs-preview-${reader}`).click()
      const list = page.getByTestId('hs-profile-list')
      await expect(list.getByTestId('hs-card').first()).toBeVisible()
      await expect(list).not.toContainText('Building a personal AI assistant')
      await expect(list.getByTestId('hs-reason')).toHaveCount(0)
      await expect(list.getByTestId('hs-like')).toHaveCount(0)
    }
    expect(errors).toEqual([])
  })

  test('A17 A29 comments on an old version are marked; a withdrawn post keeps its bookmark', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const updated = await scrollToCard(page, 'Just shipped the new decentralized identity')
    await updated.getByTestId('hs-updated-badge').click()
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    await expect(page.getByTestId('hs-older-comments')).toBeVisible()
    await expect(page.getByTestId('hs-old-version')).toHaveCount(2)
    await expect(page.locator('[data-testid="hs-comment-row"][data-old-version="false"]')).toHaveCount(1)
    await page.getByRole('button', { name: 'Back' }).click()
    const withdrawn = await scrollToCard(page, 'Bob Zhang withdrew this post')
    await expect(withdrawn).toHaveAttribute('data-state', 'withdrawn')
    await openFromMore(page, 'hs-nav-bookmarks')
    const saved = page.getByTestId('hs-card').filter({ hasText: 'withdrew this post' })
    await expect(saved.getByTestId('hs-saved-withdrawn')).toBeVisible()
    await expect(saved).toContainText('Only this placeholder and your bookmark record remain.')
    expect(errors).toEqual([])
  })

  test('A35 not showing a person hides them in the feed and catch-up but keeps the follow', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expect(page.getByTestId('hs-card-publisher').filter({ hasText: 'Bob Zhang' }).first()).toBeVisible()
    await openMenuItem(page, 'Building a personal AI assistant', /Don’t show Bob Zhang/)
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Following and friendship are unchanged' })).toBeVisible()
    await expect(page.getByTestId('hs-card-publisher').filter({ hasText: 'Bob Zhang' })).toHaveCount(0)
    await page.getByTestId('hs-nav-candidates').click()
    await expect(page.getByTestId('hs-candidate-footer').first()).toBeVisible()
    await expect(page.getByTestId('hs-candidates')).not.toContainText('Trail conditions update')
    await openFromMore(page, 'hs-nav-sources')
    const bob = page.locator('[data-testid="hs-source-row"][data-source="src-bob"]')
    await expect(bob).toContainText('From friendship')
    await expect(bob.getByTestId('hs-friend-derived')).toBeVisible()
    await openFromMore(page, 'hs-nav-prefs')
    await expect(page.getByTestId('hs-mute-list')).toContainText('Bob Zhang')
    expect(errors).toEqual([])
  })

  test('A37 A38 catch-up lists unselected candidates and drops one after it is read', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-filter-following').click()
    const entry = await scrollToCard(page, 'Reading list for the week')
    await expect(entry).toBeVisible()
    await page.getByTestId('hs-catchup-entry').click()
    for (const state of ['unscreened', 'not_selected', 'preparing']) {
      await expect(page.locator(`[data-testid="hs-candidate-footer"][data-selection="${state}"]`).first()).toBeVisible()
    }
    const coffee = card(page, 'Coffee chat notes')
    await coffee.getByTestId('hs-candidate-open').click()
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    await page.getByRole('button', { name: 'Back' }).click()
    await expect(page.getByTestId('hs-candidate-footer').first()).toBeVisible()
    await expect(card(page, 'Coffee chat notes')).toHaveCount(0)
    await page.getByTestId('hs-candidates-include-read').check()
    await expect(card(page, 'Coffee chat notes')).toBeVisible()
    expect(errors).toEqual([])
  })

  test('A41 a failed publish is not shown as success and a retry creates one post', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page, '?scenario=publish-fail')
    await page.getByTestId('hs-info-open').click()
    const text = 'Testing idempotent publishing from the quick panel'
    await page.getByTestId('hs-quick-text').fill(text)
    await page.getByTestId('hs-quick-submit').click()
    await expect(page.getByTestId('hs-quick-failed')).toBeVisible()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published' })).toHaveCount(0)
    await page.getByTestId('hs-quick-retry').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
    await expect(card(page, text)).toHaveCount(1)
    await expect(card(page, text).getByTestId('hs-reason')).toHaveAttribute('data-reason', 'own')
    await openFromMore(page, 'hs-nav-published')
    await expect(card(page, text)).toHaveCount(1)
    await expect(card(page, text).getByTestId('hs-publish-status')).toHaveAttribute('data-stage', 'published')
    expect(errors).toEqual([])
  })

  test('emoji can replace selected text in a post and be reused in a comment', async ({ page }) => {
    await openHomeStation(page)
    await page.getByTestId('hs-compose-open').click()
    const text = page.getByTestId('hs-publish-text')
    await text.fill('Hello world!')
    await text.evaluate((field: HTMLTextAreaElement) => field.setSelectionRange(6, 11))
    await page.getByTestId('hs-publish-emoji').click()
    const panel = page.getByTestId('emoji-panel')
    await panel.getByRole('searchbox').fill('fox')
    const fox = panel.getByRole('button', { name: 'fox', exact: true })
    await fox.click()
    await fox.click()
    await expect(text).toHaveValue('Hello 🦊🦊!')
    await page.keyboard.press('Escape')
    await expect(panel).toHaveCount(0)
    await page.getByTestId('hs-publish-submit').click()
    await expect(page.getByTestId('hs-toast')).toContainText('Published to your feed')

    await openFromMore(page, 'hs-nav-published')
    await card(page, 'Hello 🦊🦊!').getByText('Hello 🦊🦊!', { exact: true }).click()
    await page.getByTestId('hs-comment-emoji').click()
    await panel.getByRole('group', { name: 'Recently used' }).getByRole('button', { name: 'fox', exact: true }).click()
    await page.getByTestId('hs-comment-submit').click()
    await expect(page.getByTestId('hs-comment-row').getByText('🦊', { exact: true })).toBeVisible()
    await expect(page.getByTestId('hs-comment-form').getByRole('textbox')).toBeEmpty()
  })

  test('A69 anonymous, follower and friend readers get different home feeds', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-nav-profile').click()
    const list = page.getByTestId('hs-profile-list')
    const counts: Record<string, number> = {}
    for (const reader of ['anonymous', 'follower', 'friend']) {
      await page.getByTestId(`hs-preview-${reader}`).click()
      await expect(page.locator(`[data-testid="hs-profile"][data-reader="${reader}"]`)).toBeVisible()
      await expect(list.getByTestId('hs-card').first()).toBeVisible()
      await expect(list.getByTestId('hs-card')).toHaveCount(reader === 'anonymous' ? 4 : reader === 'follower' ? 5 : 7)
      counts[reader] = await list.getByTestId('hs-card').count()
    }
    expect(counts.anonymous).toBeLessThan(counts.follower)
    expect(counts.follower).toBeLessThan(counts.friend)
    // The public portal of the same home feed reads as an anonymous visitor.
    await page.goto('/homestation/leo')
    await expect(page.getByTestId('hs-portal')).toHaveAttribute('data-feed', 'leo')
    await expect(page.getByTestId('hs-portal-sign-in')).toBeVisible()
    await expect(page.getByTestId('hs-profile-list').getByTestId('hs-card').first()).toBeVisible()
    await expect(page.getByTestId('hs-profile-list').getByTestId('hs-card')).toHaveCount(4)
    await expect(page.getByTestId('hs-profile-list')).not.toContainText('Saturday trail plan')
    await expect(page.getByTestId('hs-profile-list')).not.toContainText('Notes for followers')
    await page.getByTestId('hs-portal-zone').click()
    await expect(page.getByTestId('hs-portal')).toHaveAttribute('data-feed', '~zone')
    await expect(page.getByTestId('hs-zone-list').getByTestId('hs-card')).toHaveCount(1)
    expect(errors).toEqual([])
  })

  test('A70 restricted posts cannot be reposted and stay invisible inside other wrappers', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const friendsOnly = await scrollToCard(page, 'Family BBQ this weekend')
    await expect(friendsOnly.getByTestId('hs-audience-badge')).toContainText('Friends only')
    await expect(friendsOnly.getByTestId('hs-repost')).toBeDisabled()
    const wrapper = await scrollToCard(page, 'This cave biome is gorgeous')
    await expect(wrapper.getByTestId('hs-embed-placeholder')).toHaveAttribute('data-visibility', 'not_visible')
    await expect(wrapper.getByTestId('hs-embed-placeholder')).toContainText('Original not visible')
    expect(errors).toEqual([])
  })

  test('A71 a comment on a restricted post goes to the author only and stays off the public homepage', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const friendsOnly = await scrollToCard(page, 'Family BBQ this weekend')
    await friendsOnly.getByTestId('hs-comment').click()
    await expect(page.getByTestId('hs-comment-restricted')).toBeVisible()
    const text = 'Count me in for the next one'
    await page.getByTestId('hs-comment-form').getByRole('textbox').fill(text)
    await page.getByTestId('hs-comment-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'to the author only' })).toBeVisible()
    await expect(page.getByTestId('hs-comment-row').filter({ hasText: text })).toBeVisible()
    await openFromMore(page, 'hs-nav-published')
    const mine = card(page, text)
    await expect(mine.getByTestId('hs-published-audience')).toContainText('Only Alice Chen')
    await expect(mine).toContainText('Not on your public homepage')
    await page.getByTestId('hs-nav-profile').click()
    for (const reader of ['anonymous', 'friend']) {
      await page.getByTestId(`hs-preview-${reader}`).click()
      await expect(page.getByTestId('hs-profile-list').getByTestId('hs-card').first()).toBeVisible()
      await expect(page.getByTestId('hs-profile-list')).not.toContainText(text)
    }
    expect(errors).toEqual([])
  })

  test('A72 SH2 a private capture goes out only as a quote repost with your own words', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expect(card(page, 'OpenAI announces GPT-5').getByTestId('hs-capture-line')).toContainText('Captured by your Spider')
    await openFromMore(page, 'hs-nav-published')
    await expect(page.getByTestId('hs-published-meta').first()).toBeVisible()
    await expect(card(page, 'OpenAI announces GPT-5')).toHaveCount(0)
    await page.getByTestId('hs-nav-feed').click()
    await openMenuItem(page, 'OpenAI announces GPT-5', /Quote repost to my homepage/)
    const dialog = page.getByTestId('hs-quote-share')
    await expect(dialog).toContainText('OpenAI announces GPT-5')
    await expect(page.getByTestId('hs-quote-share-submit')).toBeDisabled()
    await expect(dialog.getByTestId('hs-quote-share-full')).toContainText('Uses about')
    await page.getByTestId('hs-quote-share-text').fill('   ')
    await expect(page.getByTestId('hs-quote-share-submit')).toBeDisabled()
    await page.getByTestId('hs-quote-share-text').fill('Worth it for the benchmark table.')
    await page.getByTestId('hs-quote-share-submit').click()
    await expect(page.getByTestId('hs-toast').filter({ hasText: 'Quote repost published' })).toBeVisible()
    await openFromMore(page, 'hs-nav-published')
    const shared = card(page, 'OpenAI announces GPT-5')
    await expect(shared).toHaveCount(1)
    await expect(shared).toContainText('Worth it for the benchmark table.')
    await expect(shared.getByTestId('hs-capture-line')).toContainText('Shared by Leo Wang')

    // A link-only capture has no full text to add; the repost button opens the same quote repost.
    await page.getByTestId('hs-nav-feed').click()
    const soma = await scrollToCard(page, 'affordable housing project in SoMa')
    await soma.getByTestId('hs-repost').click()
    await expect(page.getByTestId('hs-quote-share')).toBeVisible()
    await expect(page.getByTestId('hs-quote-share')).toContainText('Others see your words and a card')
    await expect(page.getByTestId('hs-quote-share')).not.toContainText('Checking your storage settings')
    await expect(page.getByTestId('hs-quote-share-full')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('A56 filtered items can be shown on request and a rule change keeps the scroll anchor', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-info-open').click()
    await expect(card(page, 'Daily AI Digest')).toHaveCount(0)
    const anchor = await scrollToCard(page, 'Show HN: A 200-line static site generator')
    await anchor.evaluate(element => element.scrollIntoView({ block: 'center' }))
    await page.waitForTimeout(250)
    const before = (await anchor.boundingBox())!.y
    await page.getByTestId('hs-info-rule-rule-ai-full').uncheck()
    await expect(card(page, 'Daily AI Digest')).toHaveCount(1)
    await page.waitForTimeout(150)
    const after = (await anchor.boundingBox())!.y
    expect(Math.abs(after - before)).toBeLessThan(6)
    await page.getByTestId('hs-info-rule-rule-ai-full').check()
    await expect(card(page, 'Daily AI Digest')).toHaveCount(0)
    await page.getByTestId('hs-toggle-filtered').click()
    const filtered = card(page, 'Daily AI Digest')
    await expect(filtered.getByTestId('hs-filtered-badge')).toBeVisible()
    await expect(filtered.locator('[data-testid="hs-tag"][data-tag="ai_full"]')).toContainText('Possibly AI-generated')
    expect(errors).toEqual([])
  })

  test('A44 immersive mode keeps the current filter and topic', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await page.getByTestId('hs-filter-videos').click()
    await page.getByTestId('hs-topic-topic-tech').click()
    await expect(page.getByTestId('hs-view-scope')).toContainText('Tech')
    await expect(page.getByTestId('hs-card')).toHaveCount(2)
    await page.getByTestId('hs-mode-immersive').click()
    await expect(page.getByTestId('hs-immersive-scope')).toContainText('Videos')
    await expect(page.getByTestId('hs-immersive-scope')).toContainText('tech')
    await expect(page.getByTestId('hs-immersive-counter')).toHaveText('1 / 2')
    await page.keyboard.press('ArrowDown')
    await expect(page.getByTestId('hs-immersive-counter')).toHaveText('2 / 2')
    await page.getByTestId('hs-immersive-close').click()
    await expect(page.getByTestId('hs-filter-videos')).toHaveAttribute('aria-pressed', 'true')
    await expect(page.getByTestId('hs-topic-topic-tech')).toHaveAttribute('aria-pressed', 'true')
    expect(errors).toEqual([])
  })

  test('every view keeps its own scroll position', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const anchor = await scrollToCard(page, 'Reading list for the week')
    await anchor.evaluate(element => element.scrollIntoView({ block: 'start' }))
    await page.waitForTimeout(250)
    const scroll = page.getByTestId('hs-feed-scroll')
    const feedRight = await scroll.evaluate(element => element.getBoundingClientRect().right)
    const pageRight = await page.getByTestId('homestation').evaluate(element => element.getBoundingClientRect().right)
    expect(Math.abs(feedRight - pageRight)).toBeLessThanOrEqual(1)
    const allTop = await scroll.evaluate(element => element.scrollTop)
    expect(allTop).toBeGreaterThan(400)
    await page.getByTestId('hs-filter-images').click()
    await expect(page.getByTestId('hs-card').first()).toBeVisible()
    await expect.poll(() => scroll.evaluate(element => element.scrollTop)).toBeLessThan(50)
    await page.getByTestId('hs-filter-all').click()
    await expect(card(page, 'Reading list for the week')).toBeVisible()
    await expect.poll(() => scroll.evaluate(element => element.scrollTop)).toBeGreaterThan(allTop - 40)
    await card(page, 'Reading list for the week').getByText('Reading list for the week').click()
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    await page.getByRole('button', { name: 'Back' }).click()
    await expect(card(page, 'Reading list for the week')).toBeVisible()
    await expect.poll(() => page.getByTestId('hs-feed-scroll').evaluate(element => element.scrollTop)).toBeGreaterThan(allTop - 40)
    expect(errors).toEqual([])
  })

  test('error and empty states', async ({ page }) => {
    const errors = trackErrors(page)
    await page.goto('/homestation?scenario=error')
    await expect(page.getByTestId('hs-error')).toBeVisible()
    await page.getByTestId('hs-error').getByRole('button', { name: 'Retry' }).click()
    await expect(page.getByTestId('hs-card').first()).toBeVisible()
    await page.goto('/homestation?scenario=empty')
    await expect(page.getByTestId('hs-empty')).toContainText('Your reading list is empty')
    expect(errors).toEqual([])
  })
})

/** Phone: the shell draws the one title row; nothing in the page draws a header of its own. */
async function expectOneTitleRow(page: Page) {
  await expect(page.getByTestId('mobile-app-header')).toHaveCount(1)
  await expect(page.getByTestId('homestation').locator('header, [role="banner"], .hs-column-head')).toHaveCount(0)
}

const tabBar = (page: Page) => page.getByTestId('floating-tab-bar')
const hiddenTabBar = (page: Page) => page.locator('[data-testid="floating-tab-bar"][data-hidden]')

/**
 * Chromium shows no soft keyboard, so its visual viewport never shrinks when a field takes focus. This stands in for
 * one: while an input or a text area has focus, `visualViewport.height` is 320px less than `innerHeight` and the
 * viewport fires `resize`, as a phone's browser does when its keyboard opens.
 */
/** One finger across the middle of `target` by `dx`, in 10 moves `msPerMove` apart (0: a flick). */
async function swipeAcross(page: Page, target: Locator, dx: number, msPerMove = 0) {
  const box = (await target.boundingBox())!
  const x = box.x + box.width / 2
  const y = box.y + box.height / 2
  const cdp = await page.context().newCDPSession(page)
  try {
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, id: 1 }] })
    for (let step = 1; step <= 10; step++) {
      if (msPerMove) await page.waitForTimeout(msPerMove)
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: x + (dx * step) / 10, y, id: 1 }] })
    }
    if (msPerMove) await page.waitForTimeout(msPerMove)
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
  } finally {
    await cdp.detach()
  }
}

async function emulateSoftKeyboard(page: Page) {
  await page.evaluate(() => {
    const viewport = window.visualViewport!
    let open = false
    Object.defineProperty(viewport, 'height', { configurable: true, get: () => window.innerHeight - (open ? 320 : 0) })
    const set = (next: boolean) => {
      if (open === next) return
      open = next
      viewport.dispatchEvent(new Event('resize'))
    }
    document.addEventListener('focusin', event => set((event.target as Element).matches('input, textarea, [contenteditable="true"]')))
    document.addEventListener('focusout', () => set(false))
  })
}

test.describe('HomeStation on a phone', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test('a folder occupies one tile and its nested file opens in Preview by touch', async ({ page }, testInfo) => {
    const folder = testInfo.outputPath('review')
    await mkdir(join(folder, 'reports'), { recursive: true })
    await writeFile(join(folder, 'reports', 'notes.txt'), 'nested notes')
    await openHomeStation(page)
    await page.getByTestId('floating-tab-publish').tap()
    await page.getByTestId('hs-publish-folder').setInputFiles(folder)
    await page.getByTestId('hs-publish-submit').tap()
    await page.getByTestId('hs-toast').getByRole('button', { name: 'View', exact: true }).tap()

    const post = page.getByTestId('hs-card').filter({ has: page.getByRole('button', { name: 'review', exact: true }) })
    await expect(post.getByTestId('hs-object-attachment')).toHaveCount(1)
    await post.getByRole('button', { name: 'review', exact: true }).tap()
    await post.getByRole('button', { name: 'reports', exact: true }).tap()
    const file = post.locator('[data-testid="hs-object-attachment"][data-name="notes.txt"]')
    await file.getByRole('button', { name: 'notes.txt', exact: true }).tap()
    await expect(page.getByTestId('content-preview-text')).toHaveText('nested notes')
    // A page over the whole window: the title row names the file and its Back closes it.
    await expect(page.locator('[data-testid="window-dialog"][data-presentation="page"]')).toBeVisible()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('notes.txt')
    await expect(page.getByRole('button', { name: 'Close dialog' })).toHaveCount(0)
    await page.getByTestId('mobile-header-back').tap()
    await expect(page.getByTestId('content-preview-text')).toHaveCount(0)
    await expect(file.getByRole('button', { name: 'notes.txt', exact: true })).toBeVisible()
    // Open it, and save it to my files (TODO #798 A).
    await expect(file.getByRole('button')).toHaveCount(2)
    await expect(file.getByRole('button', { name: 'Save notes.txt to My Files…', exact: true })).toBeVisible()
  })

  test('a picture opens over the whole window: the title row names it and its Back closes it', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const post = card(page, 'New design explorations')
    await post.getByTestId('hs-strip-item').nth(1).tap()

    const viewer = page.locator('[data-testid="window-dialog"][data-presentation="page"]')
    const preview = page.getByTestId('hs-image-preview')
    await expect(preview).toHaveAttribute('data-status', 'ready')
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Feed card design v2')
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('2 of 3')
    // The feed's search, menu and tab bar are not the viewer's; no dialog card or close button of its own.
    await expect(page.getByTestId('mobile-header-search-button')).toHaveCount(0)
    await expect(page.getByTestId('mobile-header-more')).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Close dialog' })).toHaveCount(0)

    // From the top edge, under the title row, on one ground; the picture starts below the row.
    expect(await viewer.boundingBox()).toMatchObject({ x: 0, y: 0, width: 375 })
    const row = (await page.getByTestId('mobile-header-title-block').boundingBox())!
    expect((await preview.boundingBox())!.y).toBeGreaterThanOrEqual(row.y + row.height)
    const ground = await viewer.evaluate(element => getComputedStyle(element).backgroundColor)
    await expect(preview).toHaveCSS('background-color', ground)

    await page.keyboard.press('ArrowRight')
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('3 of 3')
    await page.getByTestId('mobile-header-back').tap()
    await expect(viewer).toHaveCount(0)
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Standard')

    // A post's page shows its pictures as the feed does and opens them the same way.
    await post.locator('.hs-post-text').tap()
    await expect(page.getByTestId('hs-detail').getByTestId('hs-image-preview')).toHaveCount(0)
    await page.getByTestId('hs-detail').getByTestId('hs-strip-item').first().tap()
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('1 of 3')
    await page.getByTestId('mobile-header-back').tap()
    await expect(viewer).toHaveCount(0)
    await expect(page.getByTestId('hs-detail')).toBeVisible()
    expect(errors).toEqual([])
  })

  test('a swipe on a picture goes to the next or the previous one; a short slow one and one past the ends go back', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await card(page, 'New design explorations').getByTestId('hs-strip-item').first().tap()
    const stage = page.getByTestId('content-preview-image-stage')
    const image = page.getByTestId('content-preview-image')
    const counter = page.getByTestId('mobile-header-subtitle')
    const centre = () => image.evaluate(element => { const rect = element.getBoundingClientRect(); return Math.round(rect.left + rect.width / 2) })
    await expect(page.getByTestId('hs-image-preview')).toHaveAttribute('data-status', 'ready')
    await expect(counter).toHaveText('1 of 3')

    // Nothing before the first; a short slow drag toward the next. Both ease back to the middle.
    await swipeAcross(page, stage, 150)
    await expect(counter).toHaveText('1 of 3')
    await swipeAcross(page, stage, -40, 40)
    await expect(counter).toHaveText('1 of 3')
    await expect.poll(centre).toBe(188)

    // A flick, or far enough: the neighbour comes in from the side the finger came from and settles in the middle.
    await swipeAcross(page, stage, -50)
    await expect(counter).toHaveText('2 of 3')
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Feed card design v2')
    await expect.poll(centre).toBe(188)
    await swipeAcross(page, stage, 160)
    await expect(counter).toHaveText('1 of 3')

    // Two swipes in quick succession land on two pictures; nothing after the last.
    await swipeAcross(page, stage, -160)
    await page.waitForTimeout(150)
    await swipeAcross(page, stage, -160)
    await expect(counter).toHaveText('3 of 3')
    await swipeAcross(page, stage, -160)
    await expect(counter).toHaveText('3 of 3')
    await expect.poll(centre).toBe(188)
    expect(errors).toEqual([])
  })

  test('the strip under a phone window takes the colour of the App at its bottom edge', async ({ page }) => {
    await page.goto('/?open-app=homestation')
    const app = page.getByTestId('homestation')
    await expect(app.getByTestId('hs-card').first()).toBeVisible()
    // The window keeps its bottom clear of the home indicator and the dead zone; that strip is the App's colour, not the
    // window's own grey.
    const ground = page.getByTestId('mobile-window-bottom-ground')
    const column = await app.evaluate(element => getComputedStyle(element).backgroundColor)
    await expect(ground).toHaveCSS('background-color', column)
    expect((await ground.boundingBox())!.y + (await ground.boundingBox())!.height).toBe(812)

    // It follows what is at the bottom: the picture viewer's ground, then the feed again.
    await app.getByTestId('hs-strip-item').first().tap()
    const viewer = page.locator('[data-testid="window-dialog"][data-presentation="page"]')
    const viewerGround = await viewer.evaluate(element => getComputedStyle(element).backgroundColor)
    expect(viewerGround).not.toBe(column)
    await expect(ground).toHaveCSS('background-color', viewerGround)
    await page.getByTestId('mobile-header-back').tap()
    await expect(ground).toHaveCSS('background-color', column)
  })

  test('main flow at 375px without horizontal scrolling', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expectOneTitleRow(page)
    await expect(page.getByTestId('mobile-header-title')).toHaveText('HomeStation')
    await expect(page.getByTestId('mobile-header-avatar')).toBeVisible()
    const noOverflow = async () => {
      const width = await page.evaluate(() => Math.max(document.documentElement.scrollWidth, document.body.scrollWidth))
      expect(width).toBeLessThanOrEqual(375)
    }
    await noOverflow()
    const target = othersCard(page, 'New design explorations')
    await target.getByTestId('hs-like').tap()
    await page.getByTestId('hs-like-confirm').tap()
    await expect(target.getByTestId('hs-like')).toHaveAttribute('aria-pressed', 'true')
    await target.getByTestId('hs-comment').tap()
    await expect(page.getByTestId('hs-comments')).toBeVisible()
    await expectOneTitleRow(page)
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Images')
    await expect(page.getByTestId('mobile-header-back')).toBeVisible()
    // A detail has the whole screen: the tabs are only on a tab's own page.
    await expect(tabBar(page)).toHaveCount(0)
    await noOverflow()
    await page.getByTestId('mobile-header-back').tap()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('HomeStation')
    await expect(tabBar(page)).toBeVisible()
    await page.getByTestId('floating-tab-me').tap()
    await expect(page.getByTestId('floating-tab-me')).toHaveAttribute('aria-current', 'page')
    await expect(page.getByTestId('mobile-header-title')).toHaveText('Me')
    // A tab is a root: the avatar, not Back.
    await expect(page.getByTestId('mobile-header-back')).toHaveCount(0)
    for (const entry of ['hs-me-profile', 'hs-me-published', 'hs-me-candidates', 'hs-me-bookmarks', 'hs-me-read-later', 'hs-me-sources', 'hs-me-prefs']) {
      await expect(page.getByTestId(entry)).toBeVisible()
    }
    await page.getByTestId('hs-me-published').tap()
    await expect(page.getByTestId('hs-published-meta').first()).toBeVisible()
    await expectOneTitleRow(page)
    await expect(page.getByTestId('mobile-header-title')).toHaveText('My publications')
    // The kinds of publication are the title row's second row.
    await page.getByTestId('mobile-header-tabs').getByRole('tab', { name: 'Comments' }).tap()
    await expect(page.getByTestId('mobile-header-tabs').getByRole('tab', { name: 'Comments' })).toHaveAttribute('aria-selected', 'true')
    await noOverflow()
    await page.getByTestId('mobile-header-back').tap()
    await expect(page.getByTestId('hs-me')).toBeVisible()
    await page.getByTestId('hs-me-sources').tap()
    await expect(page.getByTestId('hs-source-row').first()).toBeVisible()
    await noOverflow()
    await page.getByTestId('mobile-header-back').tap()
    await page.getByTestId('floating-tab-feed').tap()
    await expect(page.getByTestId('hs-feed-scroll')).toBeVisible()
    await page.getByTestId('floating-tab-publish').tap()
    await expect(page.getByTestId('mobile-header-title')).toHaveText('New post')
    await page.getByTestId('hs-publish-text').fill('Posting from my phone')
    await expect(page.getByTestId('hs-publish-audience')).toBeVisible()
    await page.getByTestId('hs-publish-submit').tap()
    const toast = page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })
    await expect(toast).toBeVisible()
    // The composer keeps its guarded Back action while the publication confirmation is shown.
    await expect(tabBar(page)).toHaveCount(0)
    await noOverflow()
    expect(errors).toEqual([])
  })

  test('the title row has the reading mode, the search and the list button; the kind of item is in its drawer', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Standard')
    await page.getByTestId('mobile-header-title-button').tap()
    await page.getByRole('menuitem', { name: 'Long-form' }).tap()
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Long-form')

    // No second row and no row of AI Threads and topics above the feed: they are in the list button's drawer.
    await expect(page.getByTestId('mobile-header-tabs')).toHaveCount(0)
    await expect(page.getByTestId('hs-topic-row')).toHaveCount(0)
    await page.getByTestId('mobile-header-list').tap()
    const drawer = page.getByTestId('hs-feed-drawer')
    await expect(drawer.locator('[data-testid^="hs-filter-"]')).toHaveText(['All', 'Following', 'News', 'Images', 'Videos', 'Long-form'])
    await expect(drawer.getByTestId('hs-thread-new')).toBeVisible()
    await drawer.getByTestId('hs-filter-videos').tap()
    await expect(drawer).toHaveCount(0)
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Videos · Long-form')
    await expect(card(page, 'Building a personal AI assistant')).toBeVisible()
    await expect(othersCard(page, 'New design explorations')).toHaveCount(0)
    await page.getByTestId('mobile-header-list').tap()
    await expect(drawer.getByTestId('hs-filter-videos')).toHaveAttribute('aria-pressed', 'true')
    // Back closes the drawer first.
    await page.getByTestId('mobile-header-back').tap()
    await expect(drawer).toHaveCount(0)
    await page.getByTestId('mobile-header-list').tap()
    await drawer.getByTestId('hs-filter-all').tap()
    await expect(othersCard(page, 'New design explorations')).toBeVisible()
    await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Long-form')

    await page.getByTestId('mobile-header-search-button').tap()
    await page.getByTestId('mobile-header-search').getByRole('searchbox').fill('design')
    await expect(page.getByTestId('hs-view-scope')).toContainText('Searching this view for “design”')
    await expect(othersCard(page, 'New design explorations')).toBeVisible()
    await page.getByTestId('mobile-header-search').getByRole('button', { name: 'Cancel' }).tap()
    await expect(page.getByTestId('hs-view-scope')).toHaveCount(0)
    // No search row of the page's own any more.
    await expect(page.getByTestId('hs-search-input')).toHaveCount(0)

    await page.getByTestId('mobile-header-title-button').tap()
    await page.getByRole('menuitem', { name: 'Immersive' }).tap()
    await expect(page.getByTestId('hs-immersive')).toBeVisible()
    // Its scope row starts below the title row, whose Back leaves; no close button of its own.
    const row = (await page.getByTestId('mobile-header-title-button').boundingBox())!
    expect((await page.getByTestId('hs-immersive-scope').boundingBox())!.y).toBeGreaterThanOrEqual(row.y + row.height)
    await expect(page.getByTestId('hs-immersive-close')).toHaveCount(0)
    await page.getByTestId('mobile-header-back').tap()
    await expect(page.getByTestId('hs-immersive')).toHaveCount(0)
    expect(errors).toEqual([])
  })

  test('the floating tab bar steps aside while the feed scrolls on and never covers its end', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    const bar = tabBar(page)
    await expect(bar).toBeVisible()
    await expect(bar.getByRole('button')).toHaveCount(4)
    for (const [id, label] of [['feed', 'Reading feed'], ['candidates', 'Catch up'], ['me', 'Me']]) {
      await expect(bar.getByTestId(`floating-tab-${id}`)).toContainText(label)
      await expect(bar.getByTestId(`floating-tab-${id}`)).toHaveAccessibleName(label)
    }
    await expect(bar.getByTestId('floating-tab-publish')).toHaveAccessibleName('New post')
    // No search tab: search is the title row's.
    await expect(bar.getByRole('button', { name: 'Search' })).toHaveCount(0)
    await expect(bar.getByTestId('floating-tab-feed')).toHaveAttribute('aria-current', 'page')
    await expect(hiddenTabBar(page)).toHaveCount(0)

    const scroll = page.getByTestId('hs-feed-scroll')
    // On: the content moves up, the bar steps aside.
    for (let step = 0; step < 4; step += 1) {
      await scroll.evaluate(element => element.scrollBy(0, 120))
      await page.waitForTimeout(50)
    }
    await expect(hiddenTabBar(page)).toHaveCount(1)
    // Back: the bar returns.
    await scroll.evaluate(element => element.scrollBy(0, -60))
    await expect(hiddenTabBar(page)).toHaveCount(0)

    // At the very end of the feed the last item is clear of the bar.
    await expect.poll(async () => {
      await scroll.evaluate(element => element.scrollTo(0, element.scrollHeight))
      return page.getByText(/End of this view/).count()
    }, { timeout: 20_000, intervals: [300] }).toBe(1)
    await page.waitForTimeout(250)
    await expect(hiddenTabBar(page)).toHaveCount(0)
    const barTop = (await bar.boundingBox())!.y
    const last = (await page.getByTestId('hs-card').last().boundingBox())!
    expect(last.y + last.height).toBeLessThanOrEqual(barTop)
    const end = (await page.getByText(/End of this view/).boundingBox())!
    expect(end.y + end.height).toBeLessThanOrEqual(barTop)
    expect(errors).toEqual([])
  })

  test('the floating tab bar is hidden while the soft keyboard is up', async ({ page }) => {
    const errors = trackErrors(page)
    await openHomeStation(page)
    await emulateSoftKeyboard(page)
    await page.getByTestId('mobile-header-search-button').tap()
    const text = page.getByTestId('mobile-header-search').getByRole('searchbox')
    await text.tap()
    await expect(text).toBeFocused()
    await expect(hiddenTabBar(page)).toHaveCount(1)
    await text.blur()
    await expect(hiddenTabBar(page)).toHaveCount(0)
    expect(errors).toEqual([])
  })
})

test('a published file opens its contents from the card and from post details', async ({ page }) => {
  await openHomeStation(page)
  await page.getByTestId('hs-publish-open').click()
  await page.getByTestId('hs-publish-generic-file').setInputFiles({ name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('original attachment bytes') })
  await page.getByTestId('hs-publish-text').fill('File attachment test')
  await expect(page.getByTestId('hs-publish-submit')).toBeEnabled()
  await page.getByTestId('hs-publish-submit').click()
  await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
  await openFromMore(page, 'hs-nav-published')
  const post = card(page, 'File attachment test')
  await expect(post.getByTestId('hs-attachment-more')).toHaveCount(0)
  const tile = post.getByTestId('hs-object-attachment')
  await tile.hover()
  // Open it, and save it to my files (TODO #798 A).
  await expect(tile.getByRole('button')).toHaveCount(2)
  await expect(tile.getByTestId('hs-attachment-save')).toHaveAccessibleName('Save notes.txt to My Files…')
  await tile.getByRole('button', { name: 'notes.txt', exact: true }).click()
  await expect(page.getByTestId('content-preview-text')).toHaveText('original attachment bytes')
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('content-preview-text')).toHaveCount(0)
  await expect(tile.getByRole('button', { name: 'notes.txt', exact: true })).toBeFocused()
  await expect(post.getByRole('link', { name: 'Download notes.txt' })).toHaveCount(0)
  await post.getByText('File attachment test', { exact: true }).click()
  await page.getByTestId('hs-detail').getByRole('button', { name: 'notes.txt', exact: true }).click()
  await expect(page.getByTestId('content-preview-text')).toHaveText('original attachment bytes')
})

test('an image published as a generic file opens its original image in Preview', async ({ page }) => {
  await openHomeStation(page)
  await page.getByTestId('hs-info-open').click()
  const image = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAMAAAACCAIAAAASFvFNAAAAEElEQVR4nGOQSGiAIAY4CwA3xAXR9dQuOAAAAABJRU5ErkJggg==', 'base64')
  await page.getByTestId('hs-quick-generic-file').setInputFiles({ name: 'sample.png', mimeType: 'image/png', buffer: image })
  await page.getByTestId('hs-quick-text').fill('Image attachment test')
  await page.getByTestId('hs-quick-submit').click()
  await expect(page.getByTestId('hs-toast').filter({ hasText: 'Published to your feed' })).toBeVisible()
  await openFromMore(page, 'hs-nav-published')
  const tile = card(page, 'Image attachment test').getByTestId('hs-object-attachment')
  await tile.locator('img').click()
  const preview = page.getByTestId('content-preview-image')
  await expect(preview).toBeVisible()
  expect(await preview.evaluate(async (img: HTMLImageElement) => {
    await img.decode()
    return [img.naturalWidth, img.naturalHeight]
  })).toEqual([3, 2])
})

test('the file gallery fits one row, counts overflow on resize, and opens the focused file', async ({ page }) => {
  const names = ['RESULT.md', 'verification-summary.json', 'new-canvas-resolve.json', 'commit-result.json', 'translations.json', 'entity-map.json', 'page-access-check.txt']
  await openHomeStation(page)
  await page.getByTestId('hs-publish-open').click()
  await page.getByTestId('hs-publish-generic-file').setInputFiles(names.map(name => ({ name, mimeType: 'text/plain', buffer: Buffer.from(name) })))
  await page.getByTestId('hs-publish-submit').click()
  await page.getByTestId('hs-toast').getByRole('button', { name: 'View', exact: true }).click()

  const gallery = page.getByTestId('hs-attachment-gallery').first()
  const tiles = gallery.getByTestId('hs-object-attachment')
  const more = gallery.getByTestId('hs-attachment-more')
  await page.setViewportSize({ width: 480, height: 800 })
  await expect(more).toBeVisible()
  const wideCount = await tiles.count()
  await expect(more).toHaveText('+' + (names.length - wideCount))
  await page.setViewportSize({ width: 350, height: 800 })
  await expect.poll(() => tiles.count()).toBeLessThan(wideCount)
  const narrowCount = await tiles.count()
  await expect(more).toHaveText('+' + (names.length - narrowCount))
  const rowTops = await tiles.evaluateAll(items => items.map(el => el.getBoundingClientRect().top))
  expect(new Set(rowTops).size).toBe(1)
  await more.click()
  await expect(tiles).toHaveCount(names.length)
  expect(await tiles.evaluateAll(items => items.map(el => el.getAttribute('data-name')))).toEqual(names)
  await gallery.getByTestId('hs-attachment-collapse').click()
  await expect(tiles).toHaveCount(narrowCount)

  // Widen the gallery again so both keyboard targets are visible in its collapsed row.
  await page.setViewportSize({ width: 480, height: 800 })
  await expect(tiles.nth(1)).toBeVisible()
  await tiles.nth(0).getByRole('button', { name: names[0], exact: true }).focus()
  // Each tile's own "save to my files" comes right after it, shown while focused.
  await page.keyboard.press('Tab')
  await expect(tiles.nth(0).getByTestId('hs-attachment-save')).toBeFocused()
  await expect(tiles.nth(0).getByTestId('hs-attachment-save')).toHaveCSS('opacity', '1')
  await page.keyboard.press('Tab')
  await expect(tiles.nth(1).getByRole('button', { name: names[1], exact: true })).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.getByTestId('content-preview-text')).toHaveText(names[1])
})
