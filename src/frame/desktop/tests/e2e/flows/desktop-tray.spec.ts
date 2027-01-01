import { expect, test, type Page } from '@playwright/test'

/**
 * What tells a desktop browser that something arrived while MessageHub is
 * closed: the number on the MessageHub icon (desktop and taskbar), the bell
 * in the taskbar, the number before the tab's title, and a hint for what is
 * timely.
 */

declare global {
  interface Window {
    __messageHubMock: import('../../../src/app/messagehub/mock/store').MessageHubMockStore
    __messageHubMockNotify: import('../../../src/app/messagehub/mock/notify').MockNotifyBackend
  }
}

test.use({ viewport: { width: 1440, height: 900 } })

const SELF = 'did:buckyos:user:self'
const OWN = { viewerDid: SELF, ownerDid: SELF, mode: 'self' as const }
const counts = (page: Page) => page.getByTestId('app-count-messagehub')
const hints = (page: Page) => page.locator('aside[role=status]').filter({ has: page.getByTestId('tray-notify-row') })
/** The number before the tab's title; 0 without one. */
const titleCount = async (page: Page) => Number(/^\((\d+)\) /.exec(await page.title())?.[1] ?? 0)
const incoming = (page: Page, text: string) => page.evaluate(text => window.__messageHubMock.simulateIncoming('session-coder-2', { content: { format: 'text/plain', content: text } }), text)
const tell = (page: Page, title: string, level: 'quiet' | 'normal' | 'timely') => page.evaluate(async ([owner, title, level]) => {
  const { id, home } = window.__messageHubMockNotify.tell(title, { level })
  await window.__messageHubMock.injectMessage(owner, 'sysnotify:app', home)
  return id
}, [SELF, title, level] as const)

/** The desktop with its counts read; returns the unread messages and what the bell counts. */
async function desktop(page: Page) {
  // Not focused: nothing is read by being shown.
  await page.addInitScript(() => { document.hasFocus = () => false })
  await page.goto('/?scenario=normal')
  await expect(counts(page)).toHaveCount(2)
  const messages = Number(await counts(page).first().textContent())
  await expect.poll(() => titleCount(page)).toBeGreaterThan(messages)
  return { messages, bell: await titleCount(page) - messages }
}

async function openTaskbar(page: Page) {
  if (await page.getByTestId('desktop-taskbar').getAttribute('aria-hidden') === 'true') await page.getByTestId('desktop-taskbar-avatar').click()
  await expect(page.getByTestId('taskbar-notifications-button')).toBeVisible()
}

test('a message counts on the MessageHub icon, the taskbar and the tab title, in a background tab too; read, the numbers go', async ({ page }) => {
  const { messages, bell } = await desktop(page)
  // The icon on the desktop and the one in the taskbar show the same number; no window of MessageHub is open.
  await expect(counts(page)).toHaveText([String(messages), String(messages)])
  await expect(page.locator('[data-window-id*="|messagehub|"]')).toHaveCount(0)

  await incoming(page, 'Are you there?')
  await expect(counts(page)).toHaveText([String(messages + 1), String(messages + 1)])
  await expect.poll(() => titleCount(page)).toBe(messages + 1 + bell)

  // Another tab is in front: the title still follows.
  await page.evaluate(() => {
    Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true })
    document.dispatchEvent(new Event('visibilitychange'))
  })
  await incoming(page, 'Ping me when you are back.')
  await expect.poll(() => titleCount(page)).toBe(messages + 2 + bell)
  await expect(page).toHaveTitle(/^\(\d+\) \S/)

  // Everything read (the question in the CodeAssistant conversation too, as its card does once shown): no number
  // on the icons; the title keeps what the bell still counts, the questions without an answer.
  const questions = await page.evaluate(async context => {
    const store = window.__messageHubMock
    await store.markAllRead(context)
    const copy = (await store.reader(context, 'session-coder-notify').readRange(0, 50)).find(message => message.kind === 'notify' && (message.ui_record as { recipientState?: string } | undefined)?.recipientState === 'UNREAD')
    if (copy) await store.markRead(context, 'session-coder-notify', [(copy.ui_record as { recordId: string }).recordId], true)
    return (await window.__messageHubMockNotify.list({ status: ['open'] })).length
  }, OWN)
  await expect(counts(page)).toHaveCount(0)
  await expect.poll(() => titleCount(page)).toBe(questions)
  expect(questions).toBeLessThan(bell)
})

test('the taskbar has the bell: a normal notice is counted without a hint, a timely one shows a hint, a quiet one neither', async ({ page }) => {
  const { messages, bell } = await desktop(page)
  await openTaskbar(page)
  const badge = page.getByTestId('taskbar-notifications-badge')
  await expect(badge).toHaveText(String(bell))

  await tell(page, 'Carol followed you', 'quiet')
  await tell(page, 'Export finished', 'normal')
  await expect(badge).toHaveText(String(bell + 1))
  await expect.poll(() => titleCount(page)).toBe(messages + bell + 1)
  await expect(hints(page)).toHaveCount(0)

  await tell(page, 'Disk almost full', 'timely')
  await expect(hints(page)).toContainText('Disk almost full')
  await expect.poll(() => titleCount(page)).toBe(messages + bell + 2)

  // The hint closed by its ×: still unread, still counted.
  await hints(page).getByRole('button', { name: 'Close', exact: true }).click()
  await expect(hints(page)).toHaveCount(0)
  await openTaskbar(page)
  await expect(badge).toHaveText(String(bell + 2))

  // The same panel as the phone's bell, beside the taskbar; using it does not hide the taskbar.
  await page.getByTestId('taskbar-notifications-button').click()
  const panel = page.getByTestId('taskbar-notifications-panel')
  await expect(panel.getByTestId('tray-notify-row').first()).toContainText('Disk almost full')
  await expect(panel.getByText('Carol followed you')).toHaveCount(0)
  const taskbar = await page.getByTestId('desktop-taskbar').boundingBox()
  const box = await panel.boundingBox()
  expect(box!.x).toBeGreaterThanOrEqual(taskbar!.x + taskbar!.width)
  expect(box!.y + box!.height).toBeLessThanOrEqual(900)
  const exported = panel.getByTestId('tray-notify-row').filter({ hasText: 'Export finished' })
  await exported.locator('..').getByRole('button', { name: 'Got it' }).click()
  await expect(exported).toHaveCount(0)
  await expect(page.getByTestId('desktop-taskbar')).toHaveAttribute('aria-hidden', 'false')
  await expect(badge).toHaveText(String(bell + 1))

  // A row opens its card, and a notice opened is read.
  await panel.getByTestId('tray-notify-row').filter({ hasText: 'Disk almost full' }).click()
  await expect(page.locator('[data-window-id*="|messagehub|"]').getByText('Disk almost full').first()).toBeVisible()
  await expect.poll(() => titleCount(page)).toBe(messages + bell)
})

test('a tab of MessageHub alone counts in its title too', async ({ page }) => {
  await page.addInitScript(() => { document.hasFocus = () => false })
  await page.goto('/messagehub')
  await expect(page.getByTestId('hub-unread-total')).toBeVisible()
  await expect.poll(() => titleCount(page)).toBeGreaterThan(0)
  const before = await titleCount(page)
  await incoming(page, 'One more.')
  await expect.poll(() => titleCount(page)).toBe(before + 1)
})
