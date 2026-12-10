import { expect, type Locator, type Page } from '@playwright/test'
import { pickLocal, selectDialog } from './selectDialog'

/** The page, or the desktop window MessageHub runs in. */
type Scope = Page | Locator

/** Opens the composer's + menu and picks "Choose file" or "Choose folder", which opens the system picker. */
export async function openAttachPicker(scope: Scope, item: 'Choose file' | 'Choose folder' = 'Choose file') {
  const composer = scope.getByTestId('message-composer')
  await composer.getByRole('button', { name: 'Add attachment', exact: true }).click()
  await composer.getByRole('menuitem', { name: item, exact: true }).click()
}

/** Adds local files to the current draft through the system picker's device chooser. */
export async function attachLocalFiles(page: Page, files: Parameters<typeof pickLocal>[1]) {
  await openAttachPicker(page)
  await pickLocal(page, files)
  await expect(selectDialog(page)).toHaveCount(0)
}

/**
 * "New Session" lives in the session list. Opens the list when it is closed and
 * clicks the entry; the returned function puts the list back as it was (a
 * created session closes the phone's drawer by itself).
 */
/** The button that opens the session list: the conversation's own, or on a phone the title row's list button. */
async function sessionsButton(page: Scope) {
  const root = 'page' in page ? page.page() : page
  const list = root.getByTestId('mobile-header-list')
  return await list.count() ? list : page.getByRole('button', { name: 'Sessions', exact: true })
}

export async function openNewSession(page: Scope) {
  const sidebar = page.getByTestId('session-sidebar')
  const wasOpen = await sidebar.isVisible()
  if (!wasOpen) await (await sessionsButton(page)).click()
  await sidebar.getByRole('button', { name: 'New Session', exact: true }).click()
  return async () => {
    if (wasOpen || !await sidebar.isVisible()) return
    const close = sidebar.getByRole('button', { name: 'Close', exact: true })
    if (await close.count()) await close.click()
    else await (await sessionsButton(page)).click()
    await expect(sidebar).toHaveCount(0)
  }
}

/** The session list's "New Session" entry itself (the list is opened for it and stays open). */
export async function newSessionButton(page: Scope) {
  const sidebar = page.getByTestId('session-sidebar')
  if (!await sidebar.isVisible()) await page.getByRole('button', { name: 'Sessions', exact: true }).click()
  return sidebar.getByRole('button', { name: 'New Session', exact: true })
}

/** Creates a session of the open entity over its default (native) connection. */
export async function createNamedSession(page: Scope, name: string, options: { description?: string; setDefault?: boolean } = {}) {
  const restore = await openNewSession(page)
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Session name', { exact: true }).fill(name)
  if (options.description) await dialog.getByLabel('Description (optional)', { exact: true }).fill(options.description)
  await expect(dialog.getByRole('combobox', { name: 'Connection', exact: true })).toHaveValue('native')
  if (options.setDefault) await dialog.getByLabel('Set as default session', { exact: true }).check()
  await dialog.getByRole('button', { name: 'Create', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await restore()
}

/** Session details open from the conversation's ⋮ menu ("Edit info"). */
export async function openSessionDetails(page: Scope) {
  // A phone has the conversation's menu in the shell's title row ("more").
  const root = 'page' in page ? page.page() : page
  const more = root.getByTestId('mobile-header-more')
  if (await more.count()) {
    await more.click()
    await root.getByRole('menuitem', { name: /^(Edit info|编辑信息)$/ }).click()
  } else {
    await page.getByTestId('session-menu').click()
    await page.getByTestId('session-menu-edit-info').click()
  }
  const panel = page.getByTestId('session-details')
  await expect(panel).toBeVisible()
  return panel
}

/** The list's "New chat": finds an entity by a fuzzy query and opens it. */
export async function openChatWith(page: Scope, query: string, name: string | RegExp) {
  await page.getByTestId('hub-create-menu').click()
  await page.getByTestId('new-chat').click()
  const dialog = page.getByRole('dialog', { name: 'New chat' })
  await dialog.getByTestId('new-chat-search').fill(query)
  await expect(dialog.getByRole('option', { selected: true })).toContainText(name)
  await dialog.getByTestId('new-chat-enter').click()
  await expect(dialog).toHaveCount(0)
}

export async function closeSessionList(page: Scope) {
  const sidebar = page.getByTestId('session-sidebar')
  if (!await sidebar.isVisible()) return
  const close = sidebar.getByRole('button', { name: 'Close', exact: true })
  if (await close.count()) await close.click()
  else await page.getByRole('button', { name: 'Sessions', exact: true }).click()
  await expect(sidebar).toHaveCount(0)
}
