// Captures the source frames of the README GIFs from a running Zone.
// Usage: node capture.mjs [step ...]   (no step: all of them)
// The demo content this script expects is listed in README.md in this directory.
import { chromium } from '@playwright/test'
import { existsSync, mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { decks } from './decks.mjs'
import { agentApp, framesDir, password, user, zone } from './env.mjs'

// Demo content, by the names it has in the Zone.
const AGENT_NAME = 'Jarvis'
const WORKSPACE = 'Q4 business review'
const WISH_BLOCK = 'Wish block: quarterly business analysis'
const PDF = 'Team handbook.pdf'
const PROVIDER = 'DeepSeek'
const SITE = 'https://buckyos.ai/'
// MessageHub lists every account of the Zone. Rows named here are left out of the picture:
// "Name" hides every row with that name, "Name#2" only the second one.
const HIDE = (process.env.README_SHOTS_HIDE || '').split(',').map((name) => name.trim()).filter(Boolean)

const only = process.argv.slice(2)
const secret = password()
const failed = []
const log = (...parts) => console.error(parts.join(' '))
mkdirSync(framesDir, { recursive: true })
const browser = await chromium.launch({ args: ['--ignore-certificate-errors'] })

async function signIn(contextOptions, readyTestId) {
  const context = await browser.newContext({ ignoreHTTPSErrors: true, locale: 'en-US', ...contextOptions })
  context.setDefaultTimeout(20000)
  const page = await context.newPage()
  await page.goto(`https://${zone}/`, { waitUntil: 'domcontentloaded' })
  await page.locator('input').first().waitFor()
  await page.locator('input').nth(0).fill(user)
  await page.locator('input').nth(1).fill(secret)
  await page.locator('button[type=submit]').first().click()
  await page.getByTestId(readyTestId).waitFor({ timeout: 30000 })
  await page.waitForTimeout(2500)
  return { context, page }
}

function stepper(page, afterEach) {
  return async (name, run) => {
    if (only.length && !only.includes(name)) return
    try {
      await run()
    } catch (error) {
      failed.push(name)
      log('FAIL', name, String(error.message).split('\n')[0])
      await page.screenshot({ path: join(framesDir, `FAIL-${name}.png`) })
    }
    await afterEach?.()
  }
}

// ---- Desktop, 1280x800 ----
{
  const { context, page } = await signIn({ viewport: { width: 1280, height: 800 } }, 'desktop-taskbar-avatar')
  const shot = async (name) => {
    await page.mouse.move(640, 799) // off every hover target
    await page.waitForTimeout(400)
    await page.screenshot({ path: join(framesDir, `${name}.png`) })
    log('shot', name)
  }
  const openApp = async (app) => {
    const taskbar = page.getByTestId('desktop-taskbar')
    if ((await taskbar.getAttribute('aria-hidden')) === 'true') await page.getByTestId('desktop-taskbar-avatar').click()
    await page.getByTestId('taskbar-all-apps').click()
    await page.getByTestId(`all-apps-item-${app}`).click()
  }
  const maximize = async (windowId) => {
    await page.evaluate((id) => document.querySelector(`[data-testid="${id}"] button[aria-label="Maximize"]`)?.click(), windowId)
    await page.waitForTimeout(1200)
  }
  const closeWindow = (windowId) =>
    page.evaluate((id) => document.querySelector(`[data-testid="${id}"] button[aria-label="Close"]`)?.click(), windowId)
  const closeAll = async () => {
    await page.evaluate(() => {
      for (const button of document.querySelectorAll('[data-testid^="window-"] button[aria-label="Close"]')) button.click()
    })
    await page.waitForTimeout(600)
  }
  const hideContacts = () => page.evaluate((hide) => {
    const list = document.querySelector('[data-testid="window-messagehub"] [data-testid="entity-list-scroller"]')
    if (!list) return
    const seen = {}
    const rowOf = (el) => {
      let row = el
      while (row.parentElement && row.parentElement !== list && row.parentElement.children.length < 4) row = row.parentElement
      return row
    }
    for (const el of list.querySelectorAll('*')) {
      if (el.children.length) continue
      const name = (el.textContent || '').trim()
      if (!name) continue
      seen[name] = (seen[name] || 0) + 1
      if (hide.includes(name) || hide.includes(`${name}#${seen[name]}`)) rowOf(el).style.display = 'none'
    }
  }, HIDE)
  const step = stepper(page, closeAll)

  await step('desktop', async () => {
    await page.waitForTimeout(1500)
    await shot('desktop')
  })

  await step('chat', async () => {
    await openApp('messagehub')
    await page.waitForTimeout(3000)
    await maximize('window-messagehub')
    const win = page.locator('[data-testid="window-messagehub"]')
    await win.getByTestId('entity-list-scroller').getByText(AGENT_NAME, { exact: true }).first().click()
    await page.waitForTimeout(3000)
    await hideContacts()
    await shot('chat-result') // the end of the conversation
    const history = win.getByTestId('conversation-history')
    await history.evaluate((el) => {
      const scroller = [...el.querySelectorAll('*')].find((x) => x.scrollHeight > x.clientHeight + 50 && getComputedStyle(x).overflowY !== 'visible') || el
      scroller.scrollTop = 0
    })
    await page.waitForTimeout(1500)
    await hideContacts()
    await shot('chat-top')
    await history.getByTestId('notify-card').first().scrollIntoViewIfNeeded()
    await page.waitForTimeout(1000)
    await hideContacts()
    await shot('chat-ask')
  })

  await step('agent', async () => {
    await page.getByTestId('desktop-app-agent-guide').dblclick()
    await page.waitForTimeout(5000)
    await maximize(`window-${agentApp}`)
    await page.waitForTimeout(2500)
    await shot('agent-home')
    const frame = await (await page.locator(`[data-testid="window-${agentApp}"] iframe`).first().elementHandle()).contentFrame()
    await frame.evaluate(() => {
      const heading = [...document.querySelectorAll('h1,h2,h3,div,span')].find((el) => /^Goals/.test((el.textContent || '').trim()) && el.children.length < 3)
      heading?.scrollIntoView({ block: 'start' })
    })
    await page.waitForTimeout(1200)
    await shot('agent-goals')
  })

  await step('homestation', async () => {
    await openApp('homestation')
    await page.waitForTimeout(6000)
    await maximize('window-homestation')
    await page.waitForTimeout(1500)
    await shot('homestation')
  })

  await step('browser', async () => {
    await openApp('agent-browser')
    await page.waitForTimeout(4000)
    await maximize('window-agent-browser')
    if (await page.locator('[data-testid="window-agent-browser"]').getByText('cannot be reached').count()) {
      throw new Error('the Agent does not answer; start it with agent.mjs start')
    }
    await shot('browser-home')
    await page.getByTestId('ab-address-input').fill(SITE)
    await page.keyboard.press('Enter')
    await page.waitForTimeout(14000)
    await shot('browser-page')
  })

  await step('documents', async () => {
    await openApp('files')
    await page.waitForTimeout(3500)
    await maximize('window-files')
    const win = page.locator('[data-testid="window-files"]')
    await win.getByText('Documents', { exact: true }).first().dblclick()
    await page.waitForTimeout(3000)
    await shot('files-documents')
    await win.getByText(PDF).first().dblclick()
    await page.waitForTimeout(6000)
    await shot('preview-pdf')
  })

  await step('photos', async () => {
    await openApp('files')
    await page.waitForTimeout(3500)
    await maximize('window-files')
    const win = page.locator('[data-testid="window-files"]')
    await win.getByText('Photos', { exact: true }).first().dblclick()
    await page.waitForTimeout(2500)
    // The view mode is not kept between sessions.
    const viewMode = win.getByRole('button', { name: 'View mode' })
    await viewMode.click()
    await page.waitForTimeout(600)
    await page.getByText('Icon view', { exact: true }).click()
    await page.waitForTimeout(800)
    if (!(await page.getByText('Large icons', { exact: true }).isVisible().catch(() => false))) {
      await viewMode.click()
      await page.waitForTimeout(600)
    }
    await page.getByText('Large icons', { exact: true }).click()
    await page.waitForTimeout(600)
    await page.keyboard.press('Escape')
    await page.waitForTimeout(3500)
    await page.mouse.click(700, 740) // clear the selection
    await page.waitForTimeout(500)
    await shot('files-photos')
  })

  await step('workspace', async () => {
    await openApp('aiworkspace')
    await page.waitForTimeout(3500)
    await maximize('window-aiworkspace')
    const home = page.locator('[data-testid="window-aiworkspace"]')
    await home.getByRole('button', { name: /New…/ }).first().click()
    await page.waitForTimeout(2000)
    await page.getByRole('dialog').getByText('Demo', { exact: true }).first().click()
    await page.waitForTimeout(1200)
    await shot('aiws-templates-demo')
    await page.keyboard.press('Escape')
    await page.waitForTimeout(500)
    await page.evaluate(() => document.querySelector('[role=dialog] button[aria-label="Close"]')?.click())
    await home.getByText(WORKSPACE, { exact: true }).first().click()
    await page.waitForTimeout(6000)
    const id = await page.evaluate(() =>
      [...document.querySelectorAll('[data-testid^="window-aiws-"]')].map((el) => el.getAttribute('data-testid')).find((x) => !/drag|resize/.test(x)))
    if (!id) throw new Error(`workspace "${WORKSPACE}" did not open`)
    await closeWindow('window-aiworkspace')
    await maximize(id)
    const ws = page.locator(`[data-testid="${id}"]`)
    const zoomInput = page.locator('input[placeholder="5–400%"]')
    const openZoomMenu = async () => {
      if (await zoomInput.isVisible().catch(() => false)) return
      await ws.getByTestId('aiws-zoom-menu').click()
      await page.waitForTimeout(600)
    }
    await openZoomMenu()
    await page.getByText('Fit all', { exact: true }).click()
    await page.waitForTimeout(1500)
    await page.keyboard.press('Escape')
    await page.waitForTimeout(400)
    await shot('aiws-fit')
    await openZoomMenu()
    await zoomInput.fill('72')
    await page.getByRole('button', { name: 'Apply', exact: true }).click()
    await page.waitForTimeout(1500)
    await page.keyboard.press('Escape')
    await page.waitForTimeout(400)
    await page.mouse.click(640, 770) // clear the selection
    await page.waitForTimeout(300)
    // Bring the wish block and its results to the top left of the window.
    const rect = await ws.evaluate((el, title) => {
      const matches = [...el.querySelectorAll('*')].filter((x) => (x.textContent || '').trim().startsWith(title))
      const box = matches[matches.length - 1]?.getBoundingClientRect()
      return box ? { x: box.x, y: box.y } : null
    }, WISH_BLOCK)
    if (!rect) throw new Error(`no block titled "${WISH_BLOCK}" in the workspace`)
    await page.mouse.move(700, 500)
    await page.mouse.wheel(rect.x - 78, rect.y - 150)
    await page.waitForTimeout(1500)
    await shot('aiws-analysis')
  })

  await step('ai-center', async () => {
    await openApp('ai-center')
    await page.waitForTimeout(4000)
    await maximize('window-ai-center')
    const win = page.locator('[data-testid="window-ai-center"]')
    await win.getByText('Usage', { exact: true }).first().click()
    await page.waitForTimeout(4000)
    await shot('ai-center-usage')
    await win.getByText('Providers', { exact: true }).first().click()
    await page.waitForTimeout(2500)
    await win.getByText(PROVIDER, { exact: true }).first().click()
    await page.waitForTimeout(3000)
    await shot('ai-center-provider')
    await win.getByText('Routing management', { exact: true }).first().click()
    await page.waitForTimeout(3500)
    await shot('ai-center-routing')
  })

  await step('settings', async () => {
    await openApp('settings')
    await page.waitForTimeout(3000)
    await maximize('window-settings')
    const win = page.locator('[data-testid="window-settings"]')
    await win.getByText('Appearance', { exact: true }).first().click()
    await page.waitForTimeout(2500)
    await shot('settings-appearance')
    await win.getByText('Storage', { exact: true }).first().click()
    // Adding up what each app keeps can take a while.
    await page.waitForFunction(() => {
      const text = document.querySelector('[data-testid="window-settings"]')?.innerText || ''
      return text.includes('Storage by app') && !text.includes('Loading')
    }, null, { timeout: 90000 })
    await page.waitForTimeout(1000)
    await shot('settings-storage')
  })

  await context.close()
}

// ---- Phone, 390x844 at 2x ----
if (!only.length || only.includes('phone')) {
  const { context, page } = await signIn({
    viewport: { width: 390, height: 844 },
    deviceScaleFactor: 2,
    isMobile: true,
    hasTouch: true,
    userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1',
  }, 'mobile-home-header')
  const shot = async (name) => {
    await page.screenshot({ path: join(framesDir, `${name}.png`) })
    log('shot', name)
  }
  const home = async () => {
    await page.goto(`https://${zone}/`, { waitUntil: 'domcontentloaded' })
    await page.getByTestId('mobile-home-header').waitFor({ timeout: 30000 })
    await page.waitForTimeout(2500)
  }
  await stepper(page)('phone', async () => {
    await shot('m-home')
    await page.getByTestId('desktop-app-messagehub').tap()
    await page.waitForTimeout(4000)
    await page.getByText(AGENT_NAME, { exact: true }).first().tap()
    await page.waitForTimeout(4000)
    await shot('m-chat')
    await home()
    await page.getByTestId('desktop-app-homestation').tap()
    await page.waitForTimeout(6000)
    await shot('m-homestation')
  })
  await context.close()
}

await Promise.race([browser.close(), new Promise((done) => setTimeout(done, 5000))])
const wanted = [...new Set(Object.values(decks).flatMap((deck) => deck.frames.flatMap((frame) => frame.phones || [frame.file])))]
const missing = wanted.filter((name) => !existsSync(join(framesDir, name)))
log(`${wanted.length - missing.length} of ${wanted.length} frames are in ${framesDir}`)
if (missing.length) log('missing:', missing.join(' '))
process.exit(failed.length || (missing.length && !only.length) ? 1 : 0)
