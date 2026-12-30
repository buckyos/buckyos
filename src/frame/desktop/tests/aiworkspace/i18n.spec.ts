/* The English UI (the Desktop's default language): AI Workspace shows no Chinese — the list, the workspace chrome,
 * menus, panels, dialogs, the insert catalog, data sources, presentation editing, the demo content it creates and the
 * wish card in English. The rest of the suite runs in zh-CN (fixtures.ts); the source-level guard is
 * tests/datamodel/aiworkspace-i18n.test.ts. */

import type { Page } from '@playwright/test'
import ja from '../../src/i18n/aiworkspace/locales/ja'
import ru from '../../src/i18n/aiworkspace/locales/ru'
import type { SupportedLocale } from '../../src/models/ui'
import { backToList, closePermissions, desktopLabel, expect, LOCALE_STORAGE_KEY, openApp, openPermissions, openSide, openStatus, setCanvasMode, test, wishThreeSteps } from './fixtures'
import { openFromAllApps } from '../e2e/fixtures/desktop'

const ALICE = 'tok-alice'
const CJK = /[\u3000-\u303f\u3400-\u4dbf\u4e00-\u9fff\uff00-\uffef]/

/** Content shown as is: workspace titles on the list (other specs name theirs in Chinese). */
const USER_CONTENT = 'script, style, .aiws-user-text'

/** Chinese text anywhere on the page: text nodes, accessible names, titles, placeholders, same-origin frames. */
async function chineseOnPage(page: Page): Promise<string[]> {
  const found: string[] = []
  for (const frame of page.frames()) {
    const texts = await frame.evaluate(([source, skip]: string[]) => {
      const cjk = new RegExp(source)
      const out = new Set<string>()
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const text = node.textContent ?? ''
        if (cjk.test(text) && node.parentElement?.closest(skip) == null) out.add(text.trim().slice(0, 80))
      }
      for (const el of document.querySelectorAll('[aria-label], [title], [placeholder], [alt], [aria-description]')) {
        for (const name of ['aria-label', 'title', 'placeholder', 'alt', 'aria-description']) {
          const value = el.getAttribute(name)
          if (value && cjk.test(value)) out.add(`${name}=${value.slice(0, 80)}`)
        }
      }
      return [...out]
    }, [CJK.source, USER_CONTENT]).catch(() => [] as string[])
    found.push(...texts)
  }
  return found
}

async function expectEnglish(page: Page, where: string) {
  expect(await chineseOnPage(page), `Chinese text on screen: ${where}`).toEqual([])
}

/** The Desktop's language setting, changed live while the workspace stays open: minimise the AI Workspace
 * window, Settings → Appearance → Language, close Settings, bring the workspace back. */
async function switchLanguage(page: Page, locale: SupportedLocale) {
  const workspace = page.getByTestId(/^window-aiws-/)
  const appId = (await workspace.getAttribute('data-testid'))!.slice('window-'.length)
  await workspace.getByRole('button', { name: desktopLabel('common.minimize') }).click()
  await openFromAllApps(page, 'settings')
  const settings = page.getByTestId('window-settings')
  await settings.getByRole('button', { name: desktopLabel('settings.nav.appearance'), exact: true }).click()
  await settings.getByTestId('settings-language').selectOption(locale)
  await settings.getByRole('button', { name: desktopLabel('common.close') }).first().click()
  await expect(settings).toHaveCount(0)
  await openFromAllApps(page, appId)
  await expect(workspace.getByTestId('aiws-workspace')).toBeVisible()
}

test.beforeEach(async ({ page }) => {
  // after the suite's zh-CN storage state: this spec is about the Desktop's default language
  await page.addInitScript((key) => window.localStorage.setItem(key, 'en'), LOCALE_STORAGE_KEY)
})

test('i18n: in English, the list, a demo created from a template, its chrome, panels and wish output show no Chinese', async ({ page, api }) => {
  test.setTimeout(240_000)
  await openApp(page, ALICE)
  await expectEnglish(page, 'workspace list')

  // the template dialog, then the quarterly demo created in English
  await page.getByTestId('aiws-new-template').click()
  await page.getByTestId('aiws-template-quarterly').click()
  await expectEnglish(page, 'template dialog')
  await page.getByLabel('Workspace title', { exact: true }).fill(`i18n quarterly ${Date.now()}`)
  await page.getByTestId('aiws-create-template').click()
  await expect(page.getByTestId('aiws-workspace')).toBeVisible({ timeout: 60_000 })
  await expect(page.getByTestId('aiws-canvas-block-blk-wish')).toBeVisible({ timeout: 30_000 })
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await page.locator('[data-testid^="window-aiws-"]').getByRole('button', { name: desktopLabel('common.maximize') }).click()
  await expectEnglish(page, 'quarterly demo canvas')

  // the main menu and its submenus
  await page.getByTestId('aiws-main-menu').click()
  await expectEnglish(page, 'main menu')
  for (const path of [['aiws-menu-workspace', 'aiws-menu-offline'], ['aiws-menu-surface', 'aiws-menu-canvas-mode'], ['aiws-menu-insert', 'aiws-menu-import-file'], ['aiws-menu-edit'], ['aiws-menu-view', 'aiws-menu-panels'], ['aiws-menu-collab'], ['aiws-menu-help']]) {
    for (const submenu of path) await page.getByTestId(submenu).click()
    await expectEnglish(page, `main menu → ${path.join(' → ')}`)
  }
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')

  // the side drawer's tabs, members and permissions, and the status panel
  for (const tab of ['inspector', 'relations', 'annotations'] as const) {
    await openSide(page, tab)
    await expectEnglish(page, `side panel: ${tab}`)
  }
  await page.getByTestId('aiws-side-close').click()
  await openPermissions(page)
  await expectEnglish(page, 'members and permissions')
  await closePermissions(page)
  await openStatus(page)
  await expectEnglish(page, 'status area')
  await page.getByTestId('aiws-status').click()

  // the insert catalog, every tab
  await page.getByTestId('aiws-tool-catalog').click()
  await expect(page.getByTestId('aiws-catalog')).toBeVisible()
  const tabs = page.locator('[data-testid^="aiws-catalog-tab-"]')
  for (let i = 0; i < await tabs.count(); i += 1) {
    await tabs.nth(i).click()
    await expectEnglish(page, `insert catalog tab ${i}`)
  }
  await page.keyboard.press('Escape')

  // the wish card (the scripted model answers an English request in English): its tabs, records and buttons through the
  // three stages, each written as it ends
  const workspaceId = (await page.getByTestId('aiws-workspace').getAttribute('data-workspace-id'))!
  await wishThreeSteps(page, api, ALICE, workspaceId, 'wish-analysis')
  await expect(page.getByTestId('aiws-wish-card-wish-analysis')).toHaveAttribute('data-tab', 'results')
  await expectEnglish(page, 'wish card after its run')
  await page.getByTestId('aiws-wish-card-wish-analysis').getByTestId('aiws-wish-tab-analysis').click()
  await expectEnglish(page, 'wish records')

  // presentation path editing and view mode
  await setCanvasMode(page, 'presentation_edit')
  await expectEnglish(page, 'presentation path editor')
  await setCanvasMode(page, 'view')
  await expectEnglish(page, 'view mode')
  await setCanvasMode(page, 'edit')

  // the data sources mode
  await page.getByTestId('aiws-top-sources').click()
  await expectEnglish(page, 'data sources')
})

test('i18n: the film demo in English; a live language switch re-renders the open workspace both ways; the choice persists', async ({ page }) => {
  test.setTimeout(180_000)
  await openApp(page, ALICE)
  await page.getByTestId('aiws-new-template').click()
  await page.getByTestId('aiws-template-film').click()
  await page.getByLabel('Workspace title', { exact: true }).fill(`i18n film ${Date.now()}`)
  await page.getByTestId('aiws-create-template').click()
  await expect(page.getByTestId('aiws-canvas-block-blk-wish-1')).toBeVisible({ timeout: 60_000 })
  await expectEnglish(page, 'film demo canvas')

  // a live switch in Settings → Appearance re-renders the open (minimised) workspace, both ways
  await switchLanguage(page, 'zh-CN')
  await expect(page.getByRole('toolbar', { name: '主工具栏' })).toBeVisible()
  await expect(page.getByTestId('aiws-status')).toHaveAccessibleName('工作区状态：提交、连接与离线')
  await switchLanguage(page, 'en')
  await expect(page.getByRole('toolbar', { name: 'Main toolbar' })).toBeVisible()
  await expectEnglish(page, 'after switching back to English without a reload')

  // the choice is the account's (AccountAppearanceSync): made in Settings, it comes back after a reload whatever this page
  // stored (the spec's English init script runs again)
  await switchLanguage(page, 'zh-CN')
  // saved to the account before the page goes (nothing left pending, AppearanceSync)
  await expect.poll(() => page.evaluate(() => window.localStorage.getItem('buckyos.desktop.appearance-pending.v1'))).toBeNull()
  await page.reload()
  await page.getByTestId('desktop-app-aiworkspace').click()
  await backToList(page)
  await expect(page.getByTestId('aiws-new-template')).toContainText(CJK)
  await expect(page.getByTestId('aiws-list')).toContainText(/i18n film/)
})

test('i18n: the other product languages — a workspace made in Japanese, a live switch loads Russian without a reload', async ({ page }) => {
  test.setTimeout(180_000)
  // after the English init script of beforeEach: the page starts in Japanese
  await page.addInitScript((key) => window.localStorage.setItem(key, 'ja'), LOCALE_STORAGE_KEY)
  await openApp(page, ALICE)
  await expect(page.getByTestId('aiws-new-template')).toHaveText(ja['aiworkspace.core.list.newFromTemplate'])
  await page.getByTestId('aiws-new-template').click()
  await page.getByTestId('aiws-template-film').click()
  await page.getByLabel(ja['aiworkspace.shell.new.workspace.titleInput'], { exact: true }).fill(`i18n ja ${Date.now()}`)
  await page.getByTestId('aiws-create-template').click()
  await expect(page.getByTestId('aiws-canvas-block-blk-wish-1')).toBeVisible({ timeout: 60_000 })
  await expect(page.getByRole('toolbar', { name: ja['aiworkspace.shell.toolbar.main'] })).toBeVisible()
  await expect(page.getByTestId('aiws-status')).toHaveAccessibleName(ja['aiworkspace.shell.status.label'])

  // Russian's table is not loaded yet: the open workspace re-renders in it once it arrives
  await switchLanguage(page, 'ru')
  await expect(page.getByRole('toolbar', { name: ru['aiworkspace.shell.toolbar.main'] })).toBeVisible()
  await expect(page.getByTestId('aiws-status')).toHaveAccessibleName(ru['aiworkspace.shell.status.label'])
  expect(await page.evaluate(() => document.documentElement.lang)).toBe('ru')
})
