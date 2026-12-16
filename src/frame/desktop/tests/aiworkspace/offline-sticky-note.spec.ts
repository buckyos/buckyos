import { expect, prepareOffline, saveSummary, serviceWorkerReady, test } from './offline-fixtures'
import { openStatus } from './fixtures'

test('offline note photos remain readable and reactions replay exactly once', async ({ page, context, api, net }) => {
  const alice = 'tok-alice'
  const ws = await api.freeCanvas(alice, 'Offline note ' + Date.now())
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
  const photo = await api.uploadAsset(alice, ws.workspace_id, png)
  const made = await api.commit(alice, ws, [
    { op: 'entity.create', entity_id: 'photo', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'a', payload: { object_id: photo.object_id, file_name: 'photo.png' } },
    { op: 'entity.create', entity_id: 'note', type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: 'b', payload: {
      kind: 'note', body: '', image_ref: { entity_id: 'photo' }, checklist: [{ id: 'a', text: '打印' }],
    } },
    { op: 'entity.create', entity_id: 'card', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 80, y: 80, w: 240, h: 220 },
      payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'note' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(alice, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'surface:active': 'free', mode: 'canvas' } })
  await prepareOffline(page, net, alice, ws.workspace_id)
  await serviceWorkerReady(page)
  const seq = await api.headSeq(alice, ws.workspace_id)
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-note-replies-note').click()
  const dialog = page.getByTestId('aiws-discussion')
  await expect(dialog.getByTestId('aiws-note-photo').locator('img')).toBeVisible()
  await dialog.getByRole('button', { name: '喜欢' }).click()
  await expect(dialog.locator('.aiws-note-like')).toHaveText('1')
  await dialog.getByRole('checkbox', { name: '打印' }).click()
  await expect(dialog.getByRole('checkbox', { name: '打印' })).toBeChecked()
  await dialog.getByTestId('aiws-annotations-filter-clear').click()
  await openStatus(page)
  await expect.poll(async () => (await saveSummary(page)).pending).toBe(2)
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(seq)
  await context.setOffline(false)
  await net.up()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await expect.poll(async () => (await saveSummary(page)).pending, { timeout: 30_000 }).toBe(0)
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(seq + 2)
  const list = await api.rpc(alice, 'doc.list_annotations', { workspace_id: ws.workspace_id, target_ids: ['note'] })
  expect(list.annotations).toHaveLength(2)
  expect(list.annotations).toEqual(expect.arrayContaining([
    expect.objectContaining({ content: expect.objectContaining({ payload: expect.objectContaining({ like: true }) }) }),
    expect.objectContaining({ content: expect.objectContaining({ payload: expect.objectContaining({ check: { id: 'a', checked: true } }) }) }),
  ]))
})

test('a wall post and its pin replay once when the browser reconnects', async ({ page, context, api, net }) => {
  const alice = 'tok-alice'
  const ws = await api.rpc(alice, 'ws.create', { title: 'Offline wall ' + Date.now() })
  const made = await api.commit(alice, ws, [
    { op: 'entity.create', entity_id: 'content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a',
      payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Notes' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a',
      payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Notes', content_folder_id: 'content' } },
    { op: 'entity.create', entity_id: 'wall', type_id: 'buckyos.container', parent_id: 'page', order_key: 'a',
      payload: { kind: 'sticky-note-wall', layout: { mode: 'free' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(alice, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'surface:active': 'page', mode: 'canvas' } })
  await prepareOffline(page, net, alice, ws.workspace_id)
  await serviceWorkerReady(page)
  const seq = await api.headSeq(alice, ws.workspace_id)
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-wall-add').click()
  await page.getByTestId('aiws-note-draft').locator('textarea').fill('晚一点见')
  await page.getByTestId('aiws-note-draft-save').click()
  const note = page.locator('[data-wall-cell]')
  await expect(note).toHaveAttribute('data-slot', 's0')
  await note.press('ArrowRight')
  await expect(note).toHaveAttribute('data-pinned', 'true')
  await openStatus(page)
  await expect.poll(async () => (await saveSummary(page)).pending).toBe(2)
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(seq)
  await context.setOffline(false)
  await net.up()
  await expect.poll(async () => (await saveSummary(page)).pending, { timeout: 30_000 }).toBe(0)
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(seq + 2)
  const cells = (await api.outline(alice, ws.workspace_id)).filter(e => e.parent_id === 'wall' && !e.deleted)
  expect(cells).toHaveLength(1)
  expect(cells[0].placement).toMatchObject({ x: expect.any(Number), y: expect.any(Number), slot_hint: 's0' })
  expect(await api.children(alice, ws.workspace_id, 'content')).toHaveLength(1)
})
