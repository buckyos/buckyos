import { expect, test, type Page } from '@playwright/test'

/**
 * System Notify in MessageHub (mock): the System notifications entity with
 * its three category sessions, notification cards handled in place and read
 * by being shown, the `?notify=` link, copies in an Agent conversation, and
 * the Task Center leaving notification tasks to MessageHub.
 */

declare global {
  interface Window {
    __messageHubMock: import('../../../src/app/messagehub/mock/store').MessageHubMockStore
    __messageHubMockNotify: import('../../../src/app/messagehub/mock/notify').MockNotifyBackend
  }
}

const SELF = 'did:buckyos:user:self'
const OWN = { viewerDid: SELF, ownerDid: SELF, mode: 'self' as const }
const SENDER = 'did:web:zone.buckyos.mock'
const CODER = 'did:buckyos:agent:codeassistant'
const AGENT_SESSION = 'session-coder-notify'
const SHOTS = 'test-results/messagehub-notify'

const card = (page: Page, id: string) => page.locator(`[data-testid="notify-card"][data-notify-id="${id}"]`)
const cardIds = (page: Page) => page.getByTestId('notify-card').evaluateAll(cards => cards.map(item => item.getAttribute('data-notify-id')))
const unread = (page: Page, sessionId: string) => page.evaluate(([context, id]) => window.__messageHubMock.sessions(context).find(session => session.id === id)?.unreadCount, [OWN, sessionId] as const)
const status = (page: Page, id: string) => page.evaluate(id => window.__messageHubMockNotify.view(id).status, id)
/** Longer than a card has to stay shown to count as seen. */
const DWELL = 1_600

/** The window starts without the focus: nothing shown counts as seen until `focus(page)`. */
const unfocused = (page: Page) => page.addInitScript(() => { document.hasFocus = () => false })
/** Gives or takes the focus of the window, as a card learns of it. */
const focus = (page: Page, focused = true) => page.evaluate(focused => {
  document.hasFocus = () => focused
  window.dispatchEvent(new Event(focused ? 'focus' : 'blur'))
}, focused)

async function openSession(page: Page, sessionId: string, entityId = SENDER) {
  await page.goto(`/messagehub?entityId=${encodeURIComponent(entityId)}&sessionId=${encodeURIComponent(sessionId)}`)
  await expect(page.getByTestId('conversation-history')).toBeVisible()
}

async function sessionRows(page: Page) {
  const toggle = page.getByRole('button', { name: 'Sessions', exact: true })
  if (!(await page.getByTestId('session-sidebar').isVisible())) await toggle.click()
  return page.getByTestId('session-row').evaluateAll(rows => rows.map(row => row.getAttribute('data-session-id')))
}

test('the System notifications entity holds the three category sessions in order, with filters and no composer', async ({ page }) => {
  // Not focused: what is shown stays unread, so the counts are the seeded ones.
  await unfocused(page)
  await page.goto(`/messagehub?entityId=${encodeURIComponent(SENDER)}`)
  await expect(page.getByTestId('notify-filter')).toBeVisible()
  // It opens on the most important category; the sessions keep the category order whatever their activity.
  expect(await sessionRows(page)).toEqual(['sysnotify:todo', 'sysnotify:agent', 'sysnotify:app'])
  await expect(page.locator('[data-session-id="sysnotify:todo"] button[aria-current="true"]')).toBeVisible()
  await expect(page.locator('[data-session-id="sysnotify:agent"]')).toContainText('Agent')
  await expect(page.locator('[data-session-id="sysnotify:app"]')).toContainText('App notifications')
  // The unread counts: 1 + 1 + 2.
  const unread = await page.evaluate(context => window.__messageHubMock.sessions(context).filter(session => session.entityId === 'did:web:zone.buckyos.mock').map(session => [session.id, session.unreadCount]), OWN)
  expect(unread).toEqual([['sysnotify:todo', 1], ['sysnotify:agent', 1], ['sysnotify:app', 2]])
  expect(await page.evaluate(context => window.__messageHubMock.entities(context).find(entity => entity.systemNotify)?.unreadCount, OWN)).toBe(4)
  await expect(page.getByRole('button', { name: /^System notifications/ }).first()).toBeVisible()
  // Not a conversation: no composer, no read-only footer, no new session.
  await expect(page.getByTestId('message-composer')).toHaveCount(0)
  await expect(page.getByTestId('composer-readonly')).toHaveCount(0)

  await page.locator('[data-session-id="sysnotify:agent"] button').first().click()
  await expect(card(page, 'nt-agent-work')).toHaveAttribute('data-status', 'open')
  expect(await cardIds(page)).toEqual(['nt-agent-timeout', 'nt-agent-tests', 'nt-agent-goal', 'nt-agent-reminder', 'nt-agent-work'])
  const work = card(page, 'nt-agent-work')
  await expect(work.getByTestId('notify-source')).toHaveText('CodeAssistant · Work: Deploy the docs preview')
  await expect(work.getByTestId('notify-level')).toHaveText('Timely')
  await expect(work.getByTestId('notify-status')).toHaveText('Awaiting your answer')
  await expect(card(page, 'nt-agent-goal').getByTestId('notify-source')).toHaveText('CodeAssistant · Goal: Weekly project report')
  await expect(card(page, 'nt-agent-reminder').getByTestId('notify-status')).toHaveText('New')
  await expect(card(page, 'nt-agent-timeout').getByTestId('notify-result')).toContainText('Withdrawn by the sender · no answer in time')
  await expect(card(page, 'nt-agent-tests').getByTestId('notify-result')).toContainText('Answer: Full suite')
  await expect(card(page, 'nt-agent-tests').getByTestId('notify-result-meta')).toContainText('by CodeAssistant for You')

  // Pending is the questions without an answer, with their number; a notice not read yet is under "all" only.
  const filter = page.getByTestId('notify-filter')
  await expect(filter.getByTestId('notify-pending-count')).toHaveText('2')
  await filter.getByRole('button', { name: 'Pending' }).click()
  await expect.poll(() => cardIds(page)).toEqual(['nt-agent-goal', 'nt-agent-work'])
  await filter.getByRole('button', { name: 'Handled' }).click()
  await expect.poll(() => cardIds(page)).toEqual(['nt-agent-timeout', 'nt-agent-tests'])
  await expect(filter.getByRole('button', { name: 'Handled' })).toHaveAttribute('aria-pressed', 'true')
  // A card answered while "Pending" is shown leaves the pending list, and the number follows.
  await filter.getByRole('button', { name: 'Pending' }).click()
  await expect.poll(() => cardIds(page)).toHaveLength(2)
  await card(page, 'nt-agent-work').getByTestId('notify-option').filter({ hasText: 'main' }).click()
  await expect.poll(() => cardIds(page)).toEqual(['nt-agent-goal'])
  await expect(filter.getByTestId('notify-pending-count')).toHaveText('1')
  await filter.getByRole('button', { name: 'All' }).click()
  await expect(card(page, 'nt-agent-work')).toHaveAttribute('data-status', 'answered')
  // Seen, the reminder is handled; the question that was seen with it stays pending.
  await focus(page)
  await expect(card(page, 'nt-agent-reminder')).toHaveAttribute('data-status', 'read')
  await filter.getByRole('button', { name: 'Handled' }).click()
  await expect.poll(() => cardIds(page)).toEqual(['nt-agent-timeout', 'nt-agent-tests', 'nt-agent-reminder', 'nt-agent-work'])
  await expect(filter.getByTestId('notify-pending-count')).toHaveText('1')

  await page.locator('[data-session-id="sysnotify:todo"] button').first().click()
  await filter.getByRole('button', { name: 'Handled' }).click()
  await expect.poll(() => cardIds(page)).toEqual(['nt-todo-contract'])
  await filter.getByRole('button', { name: 'Pending' }).click()
  await expect.poll(() => cardIds(page)).toEqual(['nt-todo-budget'])
  await expect(filter.getByTestId('notify-pending-count')).toHaveText('1')
})

test('a card answers by option and by text, dismisses an input; a notice is read by being shown and can be dismissed', async ({ page }) => {
  await openSession(page, 'sysnotify:agent')
  const work = card(page, 'nt-agent-work')
  await expect(work).toHaveAttribute('data-status', 'open')
  await work.getByTestId('notify-option').filter({ hasText: 'release-2.4' }).click()
  await expect(work).toHaveAttribute('data-status', 'answered')
  await expect(work.getByTestId('notify-answer')).toHaveText('Answer: release-2.4')
  await expect(work.getByTestId('notify-result-meta')).toContainText('by You')
  await expect(work.getByTestId('notify-controls')).toHaveCount(0)
  // The task result is exactly `NotifyAnswer::to_task_result`.
  const result = await page.evaluate(() => window.__messageHubMockNotify.view('nt-agent-work').result)
  expect(result).toMatchObject({ action: 'answer', values: { option: 'release' }, submitted_by: 'self' })

  const goal = card(page, 'nt-agent-goal')
  await expect(goal.getByTestId('notify-option')).toHaveCount(0)
  await expect(goal.getByTestId('notify-submit')).toBeDisabled()
  await goal.getByTestId('notify-text').fill('Monday morning, before standup')
  await goal.getByTestId('notify-submit').click()
  await expect(goal).toHaveAttribute('data-status', 'answered')
  await expect(goal.getByTestId('notify-answer')).toHaveText('Answer: Monday morning, before standup')
  expect(await page.evaluate(() => window.__messageHubMockNotify.view('nt-agent-goal').result?.values)).toEqual({ text: 'Monday morning, before standup' })

  // An input can be dismissed: the task closes with action `dismiss`.
  await openSession(page, 'sysnotify:todo')
  const todo = card(page, 'nt-todo-budget')
  page.once('dialog', dialog => void dialog.accept())
  await todo.getByTestId('notify-dismiss').click()
  await expect(todo).toHaveAttribute('data-status', 'dismissed')
  await expect(todo.getByTestId('notify-result')).toContainText('Dismissed')
  expect(await page.evaluate(() => window.__messageHubMockNotify.view('nt-todo-budget').result?.action)).toBe('dismiss')

  // A notice has no "Got it": shown for a second it is read, "Dismiss" closes it.
  await unfocused(page)
  await openSession(page, 'sysnotify:app')
  const backup = card(page, 'nt-app-backup')
  await expect(backup.getByTestId('notify-link')).toHaveAttribute('href', 'https://www.buckyos.ai/')
  await expect(backup).toHaveAttribute('data-status', 'open')
  await expect(backup.getByTestId('notify-ack')).toHaveCount(0)
  // A failed write keeps the card as it was and says so; it is tried again the next time the card is shown.
  await page.evaluate(() => window.__messageHubMockNotify.configure({ failNext: 'offline' }))
  await focus(page)
  await expect(backup.getByTestId('notify-error')).toHaveText('Could not submit. Try again.')
  await expect(backup).toHaveAttribute('data-status', 'open')
  await page.waitForTimeout(DWELL)
  expect(await status(page, 'nt-app-backup')).toBe('open')
  await focus(page, false)
  await focus(page)
  await expect(backup).toHaveAttribute('data-status', 'read')
  await expect(backup.getByTestId('notify-status')).toHaveText('Read')
  await expect(backup.getByTestId('notify-error')).toHaveCount(0)
  await backup.getByTestId('notify-dismiss').click()
  await expect(backup).toHaveAttribute('data-status', 'dismissed')
  await expect(backup.getByTestId('notify-result')).toContainText('Dismissed')
  await expect(card(page, 'nt-app-import').getByTestId('notify-result')).toContainText('Expired without an answer')
})

test.describe('mobile notification answers', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
  const id = 'nt-agent-work'

  test.beforeEach(async ({ page }) => {
    await openSession(page, 'sysnotify:agent')
    await expect(card(page, id)).toHaveAttribute('data-status', 'open')
  })

  test('a tap during foreground recovery waits for the shared login before reading or writing the task', async ({ page }) => {
    const work = card(page, id)
    const login = await page.evaluateHandle(() => {
      const backend = window.__messageHubMockNotify
      let resume!: () => void
      const pending = new Promise<string>(resolve => { resume = () => resolve('self') })
      let signIns = 0, taskReads = 0
      const getTask = backend.getTask.bind(backend)
      backend.submitter = () => { signIns++; return pending }
      backend.getTask = taskId => { taskReads++; return getTask(taskId) }
      document.dispatchEvent(new Event('visibilitychange'))
      document.dispatchEvent(new Event('visibilitychange'))
      return { resume, counts: () => [signIns, taskReads] }
    })
    await work.locator('[data-option="main"]').tap()
    await expect(work.getByTestId('notify-status')).toHaveText('Submitting…')
    await expect(work.locator('[data-option="release"]')).toBeDisabled()
    expect(await login.evaluate(l => l.counts())).toEqual([1, 0])
    await login.evaluate(l => l.resume())
    await expect(work.getByTestId('notify-answer')).toHaveText('Answer: main')
    expect(await login.evaluate(l => l.counts())).toEqual([1, 1])
  })

  test('the card shows progress and allows retry when the pre-submit task read fails', async ({ page }) => {
    const work = card(page, id)
    const option = work.locator('[data-option="main"]')
    const failRead = await page.evaluateHandle(() => {
      const backend = window.__messageHubMockNotify
      const getTask = backend.getTask
      let fail!: () => void
      const pending = new Promise<never>((_, reject) => { fail = () => reject(Error('timeout')) })
      backend.getTask = () => { backend.getTask = getTask; return pending }
      return fail
    })
    await option.tap()
    await expect(work.getByTestId('notify-status')).toHaveText('Submitting…')
    await expect(option).toBeDisabled()
    await failRead.evaluate(fail => fail())
    await expect(work.getByTestId('notify-error')).toBeVisible()
    expect(await page.evaluate(id => window.__messageHubMockNotify.view(id).status, id)).toBe('open')
    await expect(option).toBeEnabled()
    await option.tap()
    await expect(work.getByTestId('notify-answer')).toHaveText('Answer: main')
    await expect(work.getByTestId('notify-error')).toHaveCount(0)
  })

  for (const outcome of ['confirmed', 'confirmed without result', 'lost receipt', 'unknown until rechecked'] as const) {
    test(`answer with notify.get unavailable (${outcome})`, async ({ page }) => {
      const work = card(page, id)
      const control = await page.evaluateHandle(({ id, outcome }) => {
        const backend = window.__messageHubMockNotify
        const get = backend.get.bind(backend), getTask = backend.getTask, commit = backend.commitResult.bind(backend)
        let attempts = 0
        backend.commitResult = async (...args) => {
          attempts++
          backend.get = async key => {
            if (key === id) throw Error('notify.get timed out')
            return get(key)
          }
          if (outcome !== 'lost receipt') backend.getTask = async () => { throw Error('get_task timed out') }
          if (outcome === 'unknown until rechecked') backend.answerElsewhere(id, { option: 'release' })
          else {
            const receipt = await commit(...args)
            if (outcome === 'confirmed') return receipt
            if (outcome === 'confirmed without result') return { ...receipt, result: undefined }
          }
          throw Error('commit_result timed out')
        }
        return { restoreTaskReads: () => { backend.getTask = getTask }, attempts: () => attempts }
      }, { id, outcome })
      await work.locator('[data-option="main"]').tap()
      if (outcome === 'unknown until rechecked' || outcome === 'confirmed without result') {
        const recheck = work.getByTestId('notify-recheck')
        await expect(recheck).toBeEnabled()
        await expect(work.getByTestId('notify-status')).toHaveText(outcome === 'unknown until rechecked' ? 'Result unknown' : 'Submitted')
        await expect(work.getByTestId('notify-controls').locator(':enabled')).toHaveCount(0)
        await expect(work.getByTestId('notify-error')).toHaveCount(0)
        await control.evaluate(c => c.restoreTaskReads())
        await recheck.tap()
      }
      await expect(work).toHaveAttribute('data-status', 'answered')
      await expect(work.getByTestId('notify-answer')).toHaveText(outcome === 'unknown until rechecked' ? 'Answer: release-2.4' : 'Answer: main')
      await expect(work.getByTestId('notify-controls')).toHaveCount(0)
      await expect(work.getByTestId('notify-error')).toHaveCount(0)
      await expect(work.getByTestId('notify-recheck')).toHaveCount(0)
      expect(await control.evaluate(c => c.attempts())).toBe(1)
    })
  }
})

test('two cards of one notification submitted at once: one answer wins, the other card shows the final result', async ({ context }) => {
  // Two tabs of one browser stand for two devices: they share the scripted msg-center / TaskMgr.
  const home = await context.newPage()
  // The home tab never has the focus: what it shows is read on the other one.
  await unfocused(home)
  await openSession(home, 'sysnotify:agent')
  const copy = await context.newPage()
  await openSession(copy, AGENT_SESSION, CODER)
  const homeCard = card(home, 'nt-agent-work'), copyCard = card(copy, 'nt-agent-work')
  await expect(homeCard).toHaveAttribute('data-home', 'true')
  await expect(copyCard).toHaveAttribute('data-home', 'false')
  await expect(homeCard).toHaveAttribute('data-status', 'open')
  await expect(copyCard).toHaveAttribute('data-status', 'open')
  // Both read the task before either commits; the home card commits first.
  await home.evaluate(() => window.__messageHubMockNotify.configure({ commitDelayMs: 300 }))
  await copy.evaluate(() => window.__messageHubMockNotify.configure({ commitDelayMs: 1_200 }))
  await Promise.all([
    homeCard.getByTestId('notify-option').filter({ hasText: 'main' }).click(),
    copyCard.getByTestId('notify-option').filter({ hasText: 'release-2.4' }).click(),
  ])
  for (const item of [homeCard, copyCard]) {
    await expect(item).toHaveAttribute('data-status', 'answered')
    await expect(item.getByTestId('notify-answer')).toHaveText('Answer: main')
  }
  await expect(copyCard.getByTestId('notify-conflict')).toBeVisible()
  await expect(homeCard.getByTestId('notify-conflict')).toHaveCount(0)
  expect(await copy.evaluate(() => window.__messageHubMockNotify.view('nt-agent-work').result?.values)).toEqual({ option: 'main' })

  // A notice seen on one device is read on the other: the copy was shown in the Agent conversation.
  await expect(card(copy, 'nt-agent-reminder')).toHaveAttribute('data-status', 'read')
  await expect(card(home, 'nt-agent-reminder')).toHaveAttribute('data-status', 'read')
})

test('a question in chat stays answerable after reading and is absent from the notification center', async ({ page }) => {
  await openSession(page, AGENT_SESSION, CODER)
  await expect(card(page, 'nt-agent-work')).toBeVisible()
  const id = await page.evaluate(([owner, session]) => {
    const { id, chat } = window.__messageHubMockNotify.askInChat('When should the preview be published?')
    window.__messageHubMock.injectMessage(owner, session, chat)
    return id
  }, [SELF, AGENT_SESSION])
  const question = card(page, id)
  await expect(question).toHaveAttribute('data-status', 'open')
  expect(await page.evaluate(async id => (await window.__messageHubMockNotify.list({})).some(item => item.notify_id === id), id)).toBe(false)
  await question.getByTestId('notify-text').fill('Tomorrow morning')
  await question.getByTestId('notify-submit').click()
  await expect(question).toHaveAttribute('data-status', 'answered')
  expect(await page.evaluate(id => window.__messageHubMockNotify.view(id).result?.values, id)).toEqual({ text: 'Tomorrow morning' })
})

test('two notices and a question: unread 3 and pending 1, then 1/1, 0/1 and 0/0, the same after a reload', async ({ page }) => {
  // Low enough that the two notices at the end fill the list and the question above them is off screen.
  await page.setViewportSize({ width: 1280, height: 520 })
  await unfocused(page)
  await openSession(page, 'sysnotify:app')
  const published = await page.evaluate(owner => {
    const { id, home } = window.__messageHubMockNotify.tell('Site published', { message: 'Flux published 42 pages of your site.' })
    void window.__messageHubMock.injectMessage(owner, 'sysnotify:app', home)
    return id
  }, SELF)
  const counts = async () => [await unread(page, 'sysnotify:app'), Number(await page.getByTestId('notify-pending-count').textContent().catch(() => '0'))]
  const pendingCount = page.getByTestId('notify-pending-count')
  await expect(card(page, published)).toHaveAttribute('data-status', 'open')
  await expect(pendingCount).toHaveText('1')
  await expect.poll(counts).toEqual([3, 1])
  await expect(card(page, 'nt-app-backup')).toBeInViewport({ ratio: 0.6 })
  await expect(card(page, published)).toBeInViewport({ ratio: 0.6 })
  await expect(card(page, 'nt-app-sync')).not.toBeInViewport({ ratio: 0.45 })

  // The two notices stay shown for a second: read. The question was not shown.
  await focus(page)
  await expect(card(page, 'nt-app-backup')).toHaveAttribute('data-status', 'read')
  await expect(card(page, published)).toHaveAttribute('data-status', 'read')
  await page.waitForTimeout(DWELL)
  await expect.poll(counts).toEqual([1, 1])
  await page.reload()
  await expect(page.getByTestId('notify-pending-count')).toHaveText('1')
  expect(await counts()).toEqual([1, 1])
  expect([await status(page, 'nt-app-backup'), await status(page, published), await status(page, 'nt-app-sync')]).toEqual(['read', 'read', 'open'])

  // The question is shown: its unread goes, the question stays pending and is neither answered nor dismissed.
  await focus(page)
  await card(page, 'nt-app-sync').scrollIntoViewIfNeeded()
  await expect.poll(counts).toEqual([0, 1])
  expect(await status(page, 'nt-app-sync')).toBe('open')
  await page.reload()
  await expect(page.getByTestId('notify-pending-count')).toHaveText('1')
  expect(await counts()).toEqual([0, 1])

  await card(page, 'nt-app-sync').getByTestId('notify-option').filter({ hasText: 'Keep both' }).click()
  await expect(card(page, 'nt-app-sync')).toHaveAttribute('data-status', 'answered')
  await expect(page.getByTestId('notify-pending-count')).toHaveCount(0)
  expect(await unread(page, 'sysnotify:app')).toBe(0)
  await page.reload()
  await expect(card(page, 'nt-app-sync')).toHaveAttribute('data-status', 'answered')
  await expect(page.getByTestId('notify-pending-count')).toHaveCount(0)
})

test('a notice is not read in a background tab, off screen, scrolled past within a second, or under a dialog', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 520 })
  await openSession(page, 'sysnotify:app')
  const backup = card(page, 'nt-app-backup')
  const hide = (hidden: boolean) => page.evaluate(hidden => {
    Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => hidden ? 'hidden' : 'visible' })
    document.dispatchEvent(new Event('visibilitychange'))
  }, hidden)
  const stillUnread = async () => {
    await page.waitForTimeout(DWELL)
    expect([await status(page, 'nt-app-backup'), await unread(page, 'sysnotify:app')]).toEqual(['open', 2])
  }

  // The tab goes to the background before the second is over.
  await expect(backup).toHaveAttribute('data-status', 'open')
  await hide(true)
  await stillUnread()

  // Off screen: scrolled away while in the background, then back in front.
  await card(page, 'nt-app-import').scrollIntoViewIfNeeded()
  await expect(backup).not.toBeInViewport()
  await hide(false)
  await stillUnread()

  // Scrolled past: on screen for less than a second.
  await backup.scrollIntoViewIfNeeded()
  await page.waitForTimeout(300)
  await card(page, 'nt-app-import').scrollIntoViewIfNeeded()
  await expect(backup).not.toBeInViewport()
  await stillUnread()

  // Under a dialog: on screen, its middle covered.
  await page.evaluate(() => {
    const cover = document.createElement('div')
    cover.id = 'cover'
    cover.setAttribute('role', 'dialog')
    cover.style.cssText = 'position:fixed;inset:0;z-index:2147483647;background:rgba(0,0,0,.4)'
    document.body.append(cover)
  })
  await backup.evaluate(node => node.scrollIntoView({ block: 'center' }))
  await expect(backup).toBeInViewport({ ratio: 0.6 })
  await stillUnread()

  // The dialog closes: the card is shown, and read.
  await page.evaluate(() => document.getElementById('cover')!.remove())
  await expect(backup).toHaveAttribute('data-status', 'read')
  await expect.poll(() => unread(page, 'sysnotify:app')).toBeLessThan(2)
})

test('a notice seen in the notification session is read in the Agent conversation too; mark all as read leaves the questions pending', async ({ page }) => {
  await unfocused(page)
  await openSession(page, 'sysnotify:agent')
  expect([await unread(page, 'sysnotify:agent'), await unread(page, AGENT_SESSION)]).toEqual([1, 2])
  await focus(page)
  await expect(card(page, 'nt-agent-reminder')).toHaveAttribute('data-status', 'read')
  // The copy of the reminder is read with it; the copy of the question keeps its unread until it is shown there.
  await expect.poll(() => unread(page, AGENT_SESSION)).toBe(1)
  await card(page, 'nt-agent-goal').evaluate(node => node.scrollIntoView({ block: 'center' }))
  await expect.poll(() => unread(page, 'sysnotify:agent')).toBe(0)

  // Mark all as read: the notices elsewhere are acknowledged, no question is answered or dismissed.
  expect(await status(page, 'nt-app-backup')).toBe('open')
  await page.getByTestId('hub-more-menu').click()
  await page.getByTestId('mark-all-read').click()
  await expect.poll(() => status(page, 'nt-app-backup')).toBe('read')
  expect(await Promise.all(['nt-todo-budget', 'nt-agent-goal', 'nt-agent-work', 'nt-app-sync'].map(id => status(page, id)))).toEqual(['open', 'open', 'open', 'open'])
  await expect(page.getByTestId('notify-pending-count')).toHaveText('2')
  await page.getByTestId('notify-filter').getByRole('button', { name: 'Pending' }).click()
  await expect.poll(() => cardIds(page)).toEqual(['nt-agent-goal', 'nt-agent-work'])
})

test('a notice the sender withdraws as resolved says so, is handled, and no longer counts', async ({ page }) => {
  await unfocused(page)
  await openSession(page, 'sysnotify:app')
  const low = await page.evaluate(owner => {
    const { id, home } = window.__messageHubMockNotify.tell('The balance of your AI provider is used up', { level: 'timely', source: { app_id: 'aicc', operation: 'Provider balance' } })
    void window.__messageHubMock.injectMessage(owner, 'sysnotify:app', home)
    return id
  }, SELF)
  await expect(card(page, low)).toHaveAttribute('data-status', 'open')
  expect(await unread(page, 'sysnotify:app')).toBe(3)
  // The balance is back: the sender withdraws its notice. Nobody has to read it any more.
  await page.evaluate(id => window.__messageHubMockNotify.withdraw(id, 'resolved'), low)
  await expect(card(page, low)).toHaveAttribute('data-status', 'canceled')
  await expect(card(page, low).getByTestId('notify-status')).toHaveText('Resolved')
  await expect(card(page, low).getByTestId('notify-result')).toHaveText(/^Resolved · /)
  await expect(card(page, low).getByTestId('notify-dismiss')).toHaveCount(0)
  await expect.poll(() => unread(page, 'sysnotify:app')).toBe(2)
  expect((await page.evaluate(() => window.__messageHubMockNotify.list({ status: ['open'] }))).map(view => view.notify_id)).not.toContain(low)
  // Another reason keeps the usual wording.
  await page.evaluate(() => window.__messageHubMockNotify.withdraw('nt-app-backup', 'goal_dropped'))
  await expect(card(page, 'nt-app-backup').getByTestId('notify-result')).toContainText('Withdrawn by the sender · no longer needed')
  await page.getByTestId('notify-filter').getByRole('button', { name: 'Handled' }).click()
  await expect.poll(() => cardIds(page)).toEqual(expect.arrayContaining([low, 'nt-app-backup']))
})

for (const total of [17, 64]) {
  test(`${total} notices with slow reads: the two on screen are read first, and a read notice is not asked for again`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 640 })
    await unfocused(page)
    await page.goto(`/messagehub?entityId=${encodeURIComponent(SENDER)}`)
    await expect(card(page, 'nt-todo-budget')).toHaveAttribute('data-status', 'open')
    expect(await sessionRows(page)).toContain('sysnotify:app')
    const ids = await page.evaluate(async ([owner, total]) => {
      const backend = window.__messageHubMockNotify
      const ids: string[] = []
      for (let index = 0; index < total; index++) {
        const { id, home } = backend.tell(`Published build ${index + 1}`, { read: index < total - 2, minutesAgo: total - index, message: index % 2 ? 'Every page of the site was rebuilt and uploaded. '.repeat(6) : 'Done.' })
        await window.__messageHubMock.injectMessage(owner, 'sysnotify:app', home)
        ids.push(id)
      }
      backend.configure({ getDelayMs: 250 })
      backend.getLog.length = 0
      return ids
    }, [SELF, total] as const)
    const newest = ids.slice(-2)
    const started = Date.now()
    await page.locator('[data-session-id="sysnotify:app"] button').first().click()
    for (const id of newest) await expect(card(page, id)).toHaveAttribute('data-status', 'open')
    const shownAfter = Date.now() - started
    const log = await page.evaluate(() => [...window.__messageHubMockNotify.getLog])
    // Four reads run at a time: the two cards on screen are in the first batch.
    expect(log.slice(0, 4)).toEqual(expect.arrayContaining(newest))
    // Cards far from the screen take no read at all.
    expect(new Set(log).size).toBeLessThan(12)
    test.info().annotations.push({ type: 'visible cards ready after', description: `${shownAfter} ms (${total} cards, 250 ms per notify.get, ${new Set(log).size} cards read)` })

    // Stays open past several polls: the read notices were asked for once, only the open ones are polled.
    await page.waitForTimeout(9_000)
    const later = await page.evaluate(() => [...window.__messageHubMockNotify.getLog])
    const reads = (id: string) => later.filter(item => item === id).length
    for (const id of ids.slice(0, -2)) expect(reads(id)).toBeLessThanOrEqual(1)
    for (const id of newest) expect(reads(id)).toBeGreaterThan(1)
  })
}

test('an Agent conversation with notification copies keeps its composer typeable', async ({ page }) => {
  await openSession(page, AGENT_SESSION, CODER)
  await expect(card(page, 'nt-agent-work')).toBeVisible()
  await expect(card(page, 'nt-agent-reminder')).toBeVisible()
  const composer = page.getByTestId('message-composer')
  await expect(composer).toBeVisible()
  await expect(page.getByTestId('composer-answer')).toHaveCount(0)
  const input = composer.locator('textarea')
  await expect(input).toBeEditable()
  // Answering the card leaves the composer alone, and the conversation still takes messages.
  await card(page, 'nt-agent-work').getByTestId('notify-option').filter({ hasText: 'main' }).click()
  await expect(card(page, 'nt-agent-work')).toHaveAttribute('data-status', 'answered')
  await expect(page.getByTestId('composer-answer')).toHaveCount(0)
  await input.fill('Thanks, go ahead.')
  await input.press('Enter')
  await expect(page.getByTestId('conversation-history')).toContainText('Thanks, go ahead.')
  await expect(input).toBeEditable()
})

test('?notify= opens the card on the desktop and on a phone; an unknown notification says so', async ({ page }) => {
  await page.goto('/messagehub?notify=nt-agent-goal')
  await expect(card(page, 'nt-agent-goal')).toBeVisible()
  expect(await sessionRows(page)).toContain('sysnotify:agent')
  await expect(page.locator('[data-session-id="sysnotify:agent"] button[aria-current="true"]')).toBeVisible()
  // The card is handled in place: the message details do not open.
  await expect(page.getByTestId('message-details-pane')).toHaveCount(0)
  await expect(page.getByTestId('notify-link-failed')).toHaveCount(0)

  await page.goto('/messagehub?notify=nt-does-not-exist')
  await expect(page.getByTestId('notify-link-failed')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sessions', exact: true })).toBeVisible()

  // A phone (a Telegram link): straight into the conversation, card ready to answer.
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/messagehub?notify=nt-app-sync')
  const sync = card(page, 'nt-app-sync')
  await expect(sync).toBeVisible()
  // The filters are in the title's menu on a phone.
  await expect(page.getByTestId('notify-filter')).toHaveCount(0)
  await expect(page.getByTestId('mobile-header-tabs')).toHaveCount(0)
  await page.getByTestId('mobile-header-title-button').click()
  await expect(page.getByRole('menu').getByRole('menuitem')).toHaveText(['All', 'Pending (1)', 'Handled'])
  await page.keyboard.press('Escape')
  await expect(page.getByRole('menu')).toHaveCount(0)
  await expect(page.getByTestId('message-composer')).toHaveCount(0)
  await sync.getByTestId('notify-option').filter({ hasText: 'Keep both' }).click()
  await expect(sync).toHaveAttribute('data-status', 'answered')
  await page.screenshot({ path: `${SHOTS}/phone-light.png` })
})

test('Task Center: no approve / reject card for a notification task; list and detail link to its MessageHub card', async ({ page }) => {
  await page.goto('/taskcenter')
  const notifications = page.locator('section', { has: page.getByRole('heading', { name: /System notifications/ }) })
  await expect(notifications).toContainText('Remove 3.2 GB of temporary files?')
  await expect(notifications).not.toContainText('Which branch should I deploy the docs preview from?')

  await page.goto('/taskcenter?taskid=task-nt-agent-work')
  const hint = page.getByTestId('task-notify')
  await expect(hint).toBeVisible()
  await expect(hint.getByTestId('task-notify-link')).toHaveAttribute('href', '/messagehub?notify=nt-agent-work')
  await expect(page.getByTestId('task-notify')).toHaveCount(1)
  await page.goto('/taskcenter?taskid=task-input-cleanup')
  await expect(page.getByRole('heading', { name: 'Confirm the temp file cleanup' })).toBeVisible()
  await expect(page.getByTestId('task-notify')).toHaveCount(0)

  await page.getByRole('button', { name: 'Close details' }).click()
  const link = page.getByTestId('task-notify-link')
  await expect(link).toHaveCount(1)
  await expect(link).toHaveAttribute('href', '/messagehub?notify=nt-agent-work')
  await link.click()
  await expect(card(page, 'nt-agent-work')).toBeVisible()
  await expect(page).toHaveURL(/\/messagehub\?notify=nt-agent-work$/)
})

for (const theme of ['light', 'dark'] as const) {
  test(`notification cards in the ${theme} theme`, async ({ page }) => {
    await page.addInitScript(value => window.localStorage.setItem('buckyos.prototype.theme.v1', value), theme)
    await page.setViewportSize({ width: 1400, height: 900 })
    await openSession(page, 'sysnotify:agent')
    await expect(card(page, 'nt-agent-work')).toHaveAttribute('data-status', 'open')
    await expect(card(page, 'nt-agent-tests')).toHaveAttribute('data-status', 'answered')
    await page.getByTestId('notify-filter').getByRole('button', { name: 'Pending' }).hover()
    await page.screenshot({ path: `${SHOTS}/agent-${theme}.png` })
    await openSession(page, AGENT_SESSION, CODER)
    await expect(card(page, 'nt-agent-work')).toBeVisible()
    await page.screenshot({ path: `${SHOTS}/copy-${theme}.png` })
    await openSession(page, 'sysnotify:app')
    await expect(card(page, 'nt-app-sync')).toHaveAttribute('data-status', 'open')
    await page.screenshot({ path: `${SHOTS}/app-${theme}.png` })
    await page.goto('/taskcenter?taskid=task-nt-agent-work')
    await expect(page.getByTestId('task-notify')).toBeVisible()
    await page.screenshot({ path: `${SHOTS}/taskcenter-${theme}.png` })
  })
}

test('Chinese labels: 系统通知, the category sessions, filters and card actions', async ({ page }) => {
  await unfocused(page)
  await page.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await page.setViewportSize({ width: 1400, height: 900 })
  await openSession(page, 'sysnotify:app')
  await expect(page.getByRole('button', { name: /^系统通知/ }).first()).toBeVisible()
  const filter = page.getByTestId('notify-filter')
  await expect(filter.getByRole('button')).toHaveText(['全部', '待处理1', '已处理'])
  const backup = card(page, 'nt-app-backup')
  await expect(backup.getByTestId('notify-ack')).toHaveCount(0)
  await expect(backup.getByTestId('notify-dismiss')).toHaveText('忽略')
  await expect(backup.getByTestId('notify-status')).toHaveText('新通知')
  await expect(card(page, 'nt-app-sync').getByTestId('notify-status')).toHaveText('待回答')
  await expect(card(page, 'nt-app-import').getByTestId('notify-result')).toContainText('已过期，未回答')
  await page.getByRole('button', { name: '会话列表', exact: true }).click()
  await expect(page.getByTestId('session-row').locator('button[aria-current]')).toBeVisible()
  expect(await page.getByTestId('session-row').evaluateAll(rows => rows.map(row => row.querySelector('button span span')?.textContent))).toEqual(['待办', '智能体', '应用通知'])
  await page.screenshot({ path: `${SHOTS}/app-zh-light.png` })
  await page.evaluate(() => window.__messageHubMockNotify.withdraw('nt-app-backup', 'resolved'))
  await expect(backup.getByTestId('notify-status')).toHaveText('已解决')
})
