/* UI 框架 PRD §8.5: the permission editor turns narrow below 640 px. Switching layouts changes its height, and with it
 * the scrollbar of the pane it scrolls in, and so its width: near the threshold it must keep one layout, not take turns
 * every frame. Headless Chromium hides scrollbars; this file shows them, as on Windows and Linux (a launch option, hence a
 * file of its own). */

import { expect, openWorkspace, test } from './fixtures'

const ALICE = 'tok-alice'

test.use({ launchOptions: { ignoreDefaultArgs: ['--hide-scrollbars'] } })

test('§8.5 just above 640 px the editor keeps one layout, though each layout brings or takes away the scrollbar', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `acl-width ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await page.getByTestId('aiws-top-sources').click()
  await page.getByTestId('aiws-dm-perm-node').click()
  const editor = page.getByTestId('aiws-sources').getByTestId('aiws-permissions')
  await expect(editor).toHaveAttribute('data-complete', 'true')
  await expect(editor).toHaveAttribute('data-narrow', 'false')
  // the editor 8 px above the threshold without a scrollbar, in a window too short for the wide groups part: wide, it
  // scrolls and is below 640; narrow (the list of parts), it fits and is above
  const width = await editor.evaluate((el) => el.clientWidth)
  await page.setViewportSize({ width: 1600 - (width - 648), height: 560 })
  await page.waitForTimeout(300)
  const flips = await editor.evaluate(async (el) => {
    let n = 0
    const watch = new MutationObserver((records) => { n += records.filter((r) => r.attributeName === 'data-narrow').length })
    watch.observe(el, { attributes: true })
    await new Promise((done) => setTimeout(done, 1000))
    watch.disconnect()
    return n
  })
  expect(flips).toBe(0)
  // wide again in a wide window
  await page.setViewportSize({ width: 1600, height: 1000 })
  await expect(editor).toHaveAttribute('data-narrow', 'false')
})
