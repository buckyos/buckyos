/* Away for longer than the history is kept (内核性能 H1): the change stream no longer reaches what this window has
 * (`BASE_TOO_OLD`). An online window reads everything again and goes on; the replica's confirmed layer is downloaded
 * again and what this device has not sent is replayed on it. */

import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { editCell, expect, openCard, openDesktop, prepareOffline, saveSummary, serviceWorkerReady, test } from './offline-fixtures'
import { backToList, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

/** What the hourly sweep does once every Commit there is now is older than the retention period. */
function truncateHistory(workspaceId: string): number {
  const doc = new DatabaseSync(join(process.env.AIWS_E2E_DATA!, 'workspaces', workspaceId, 'doc.sqlite'))
  try {
    doc.exec('PRAGMA busy_timeout = 5000')
    const { head } = doc.prepare('SELECT MAX(seq) AS head FROM commits').get() as { head: number }
    doc.exec(`BEGIN IMMEDIATE; DELETE FROM commit_ops WHERE seq <= ${head}; DELETE FROM commit_deltas WHERE seq <= ${head}; UPDATE workspace_meta SET value = '${head}' WHERE key = 'base_seq'; COMMIT`)
    return head
  } finally { doc.close() }
}

/** Bob meanwhile: a cell, a record, a paragraph, a new page and a page that goes. */
async function meanwhile(api: Api, ws: { workspace_id: string; epoch: string }) {
  const accepted = async (operations: Record<string, unknown>[]) => {
    const made = await api.commit(BOB, ws, operations as never)
    expect(made.status, JSON.stringify(made)).toBe('accepted')
  }
  const cell = await api.cell(BOB, ws.workspace_id, 'tasks', 'task-44', 'budget')
  await accepted([{ op: 'table.set_values', source_id: 'tasks', values: [{ record_id: 'task-44', field_id: 'budget', value: '99', expect: { rev: cell.rev } }] }])
  await accepted([{ op: 'table.insert_records', source_id: 'tasks', records: [{ record_id: 'task-new', values: { title: '别人加的任务' } }] }])
  await accepted([{ op: 'richtext.insert_blocks', entity_id: 'notes', position: { after: 'n-end' }, blocks: [{ type: 'paragraph', attrs: { block_id: 'n-bob' }, content: [{ type: 'text', text: '别人写的一段' }] }] }])
}

const all = (page: Page) => page.getByTestId('aiws-table-cell-all-tasks')
const block = (page: Page, id: string) => page.getByTestId('aiws-richtext-notes').locator(`[data-block-id="${id}"]`)

async function type(page: Page, text: string) {
  await block(page, 'n-end').click()
  await page.keyboard.press('End')
  await page.keyboard.type(text)
}

async function shared(api: Api, title: string) {
  const ws = await api.sample(ALICE, `${title} ${Date.now()}`)
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'append', 'update', 'delete', 'structure'] }] })
  return ws
}

test('H1 an online window back after the history went reads everything again; text typed meanwhile is kept, and it follows on', async ({ page, api, net }) => {
  const ws = await shared(api, 'h1-online')
  await openDesktop(page, net, ALICE)
  await openCard(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await expect(all(page).getByTestId('aiws-row')).toHaveCount(5)
  await expect(block(page, 'n-end')).toBeVisible()

  await net.down()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  await type(page, ' 断网时写的')
  await meanwhile(api, ws)
  const floor = truncateHistory(ws.workspace_id)
  expect((await api.rpc(ALICE, 'doc.get_changes', { workspace_id: ws.workspace_id, epoch: ws.epoch, after_seq: 1 })).error.code).toBe('BASE_TOO_OLD')

  await net.up()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await expect(all(page).getByTestId('aiws-row')).toHaveCount(6)
  await expect(all(page).getByTestId('aiws-cell-task-44-budget')).toContainText('99.00')
  await expect(block(page, 'n-bob')).toContainText('别人写的一段')
  await expect(block(page, 'n-end')).toContainText('断网时写的')
  await expect.poll(async () => JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes')), { timeout: 30_000 }).toContain('断网时写的')
  expect(JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes')).split('别人写的一段')).toHaveLength(2)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBeGreaterThan(floor)

  // and on from there like before
  const cell = await api.cell(BOB, ws.workspace_id, 'tasks', 'task-44', 'budget')
  await api.commit(BOB, ws, [{ op: 'table.set_values', source_id: 'tasks', values: [{ record_id: 'task-44', field_id: 'budget', value: '101', expect: { rev: cell.rev } }] }])
  await expect(all(page).getByTestId('aiws-cell-task-44-budget')).toContainText('101.00')
})

test('H1 a replica back after the history went is prepared again by itself: what applies is sent once, a conflict waits for the user, nothing is lost', async ({ page, context, api, net }) => {
  test.setTimeout(150_000)
  const ws = await shared(api, 'h1-replica')
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)

  // the last thing sent before the network went: accepted, and the answer never came
  let lost = false
  await page.route('**/kapi/aiworkspace', async (route) => {
    const body = route.request().postDataJSON() as { method: string }
    if (body.method !== 'doc.commit' || lost) { await route.continue(); return }
    lost = true
    await route.fetch()
    await net.down()
    await route.abort('connectionreset')
  })
  await editCell(page, 'task-40', '负责人', 'owner', '应答丢失')
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  // on top of it, and beside it
  await editCell(page, 'task-40', '负责人', 'owner', '接着又改')
  await editCell(page, 'task-42', '负责人', 'owner', '不受影响的修改')
  await editCell(page, 'task-44', '预算', 'budget', '20')
  await type(page, ' 断网时写的')
  await expect.poll(async () => (await saveSummary(page)).unsaved).toBe(0)
  const waiting = (await saveSummary(page)).pending
  expect(waiting).toBeGreaterThanOrEqual(5)
  expect((await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-40', 'owner')).value).toBe('应答丢失')

  await meanwhile(api, ws)
  const head = truncateHistory(ws.workspace_id)
  await net.up()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect.poll(async () => { const s = await saveSummary(page); return [s.pending, s.attention, s.local] }, { timeout: 30_000 }).toEqual([1, 1, 0])
  // the one accepted before is not sent again, the refused one stays here: the others were sent once each
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + waiting - 2)
  expect((await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-40', 'owner')).value).toBe('接着又改')
  expect((await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-42', 'owner')).value).toBe('不受影响的修改')
  expect((await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-44', 'budget')).value).toBe('99.00')
  const text = JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes'))
  expect([text.split('断网时写的').length, text.split('别人写的一段').length]).toEqual([2, 2])
  await expect(all(page).getByTestId('aiws-row')).toHaveCount(6)
  await expect(block(page, 'n-bob')).toContainText('别人写的一段')
  await expect(block(page, 'n-end')).toContainText('断网时写的')
  const conflict = page.locator('[data-testid="aiws-edit-entry"][data-code="REVISION_CONFLICT"]')
  await expect(conflict.getByTestId('aiws-edit-mine')).toHaveText('20')

  // it follows on, and what it holds on this device is the new state: a cold start without the network shows it
  const cell = await api.cell(BOB, ws.workspace_id, 'tasks', 'task-43', 'owner')
  await api.commit(BOB, ws, [{ op: 'table.set_values', source_id: 'tasks', values: [{ record_id: 'task-43', field_id: 'owner', value: '之后又改', expect: { rev: cell.rev } }] }])
  await expect(all(page).getByTestId('aiws-cell-task-43-owner')).toContainText('之后又改')
  await net.down()
  await page.close()
  const cold = await context.newPage()
  await cold.goto(`${net.origin}/?scenario=normal`)
  await cold.getByTestId('desktop-app-aiworkspace').click()
  await backToList(cold)
  await openCard(cold, ws.workspace_id)
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect(all(cold).getByTestId('aiws-row')).toHaveCount(6)
  await expect(all(cold).getByTestId('aiws-cell-task-40-owner')).toContainText('接着又改')
  await expect(all(cold).getByTestId('aiws-cell-task-43-owner')).toContainText('之后又改')
  await expect(block(cold, 'n-bob')).toContainText('别人写的一段')
  expect((await saveSummary(cold)).pending).toBe(1)
})
