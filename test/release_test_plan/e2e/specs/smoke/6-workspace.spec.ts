/**
 * SMOKE-6：新建 Workspace，写几行字，刷新后还在（cases/smoke.md）。
 *
 * 桌面浏览器：新建空白工作区，建第一张自由画布，用「富文本」在画布上放一段文字、写三行。
 * 手机：产品不在手机上新建自由画布（新建对话框里自由画布不可选，并写明原因），建的是流式页，在页尾写三行；
 * “位置”指它在页面上的先后顺序。
 */
import { expect, test } from '../../lib/rt.ts'
import { addText, blockRect, canvasBlocks, createFirstCanvas, createWorkspace, fitAll, flowBlocks, isPhoneView, openWorkspace, openWorkspaceApp } from '../../lib/ws.ts'

test('SMOKE-6 新建 Workspace，写几行字，刷新后还在', async ({ rt }) => {
  rt.covers('WS-01')
  const { page } = await rt.signIn('owner')
  const name = rt.name('Smoke workspace')
  const lines = [`First line ${rt.tag}`, 'Second line: English, 中文 and 日本語 mixed', 'Third line 12345']
  const phone = isPhoneView(page)

  await openWorkspaceApp(page)
  const started = Date.now()
  const id = await createWorkspace(page, name)
  await createFirstCanvas(page, phone ? 'flow' : 'free')
  const block = await addText(page, lines)
  rt.timing('新建工作区到文字保存', Date.now() - started)
  const before = phone ? await flowBlocks(page).evaluateAll((els, first) => els.findIndex((el) => el.textContent?.includes(first)), lines[0]) : await blockRect(block)
  await rt.shot(page, '刷新前')

  await page.reload()
  await expect(page.getByRole('button', { name: 'BuckyOS' }).first()).toBeVisible({ timeout: 60_000 })
  await openWorkspace(page, name, id)
  let after: unknown
  if (phone) {
    await expect(flowBlocks(page).filter({ hasText: lines[0] })).toHaveCount(1, { timeout: 30_000 })
    after = await flowBlocks(page).evaluateAll((els, first) => els.findIndex((el) => el.textContent?.includes(first)), lines[0])
  } else {
    await fitAll(page)
    after = await blockRect(canvasBlocks(page).filter({ hasText: lines[0] }))
  }
  const reopened = phone ? flowBlocks(page).filter({ hasText: lines[0] }) : canvasBlocks(page).filter({ hasText: lines[0] })
  for (const line of lines) await expect(reopened).toContainText(line)
  expect(after, '刷新后的位置').toEqual(before)
  await rt.shot(page, '刷新后')
  await rt.note('位置', JSON.stringify({ before, after }))
})
