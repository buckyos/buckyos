/* Pictures of a rich text without the Zone (notepads/aiws-document-block-todo.md I3, I5): what was written is kept, a new
 * picture says that it is not saved yet and can be sent again, one that is not on this device keeps its place and says why. */

import { expect, openCard, prepareOffline, saveSummary, serviceWorkerReady, test } from './offline-fixtures'
import { backToList, openStatus } from './fixtures'

const ALICE = 'tok-alice'
const PNG = 'iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII='

// The backend's JSON results are inspected ad hoc.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

const lines = (doc: Json): string[] => ((doc?.content ?? []) as Json[]).map((node) => (node.type === 'image' ? `[图 ${node.attrs.ref.entity_id}]` : ((node.content ?? []) as Json[]).map((leaf) => leaf.text ?? '').join('')))

test('RP16 without the Zone: pictures of the replica are read, one that is not here keeps its place; words are kept, a pasted picture waits and goes in when the Zone is back', async ({ page, context, api, net }) => {
  const ws = await api.freeCanvas(ALICE, `rp16 ${Date.now()}`)
  const file = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(PNG, 'base64'))
  const p = (id: string, value: string) => ({ type: 'paragraph', attrs: { block_id: id }, content: [{ type: 'text', text: value }] })
  const picture = (id: string, entity: string, attrs: Json = {}) => ({ type: 'image', attrs: { block_id: id, ref: { entity_id: entity }, ...attrs } })
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'here', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'a', payload: { object_id: file.object_id, file_name: 'here.png', media_type: 'image/png', size: file.size } },
    { op: 'entity.create', entity_id: 'guide', type_id: 'buckyos.richtext', parent_id: 'free-content', order_key: 'b', payload: { content: { type: 'doc', content: [p('g-1', '甲乙'), picture('g-2', 'here'), p('g-3', '第二段')] } } },
    { op: 'entity.create', entity_id: 'card', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 60, y: 60, w: 460, h: 620 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'guide' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'surface:active': 'free', mode: 'canvas' } })
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  await page.keyboard.press('Escape')
  const card = page.getByTestId('aiws-canvas-block-card')
  await expect(card.getByTestId('aiws-picture-here').locator('img')).toBeVisible()

  // a picture of the text whose file this device cannot get: its bytes are refused while the change itself arrives
  const later = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.concat([Buffer.from(PNG, 'base64'), Buffer.from('later')]))
  await context.route('**/kapi/aiworkspace/asset/**', (route) => route.abort('connectionrefused'))
  const added = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'later', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'c', payload: { object_id: later.object_id, file_name: 'later.png', media_type: 'image/png', size: later.size } },
    { op: 'entity.create', entity_id: 'second', type_id: 'buckyos.richtext', parent_id: 'free-content', order_key: 'd', payload: { content: { type: 'doc', content: [p('s-1', '另一篇'), picture('s-2', 'later', { alt: '后来的图', caption: '山门' })] } } },
    { op: 'entity.create', entity_id: 'second-card', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'c', placement: { x: 560, y: 60, w: 400, h: 400 }, payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'second' } } },
  ])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  const second = page.getByTestId('aiws-canvas-block-second-card')
  await expect(second).toContainText('另一篇')

  const seq = await api.headSeq(ALICE, ws.workspace_id)
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  await page.goto(`${net.origin}/?scenario=normal`)
  await page.getByTestId('desktop-app-aiworkspace').click()
  await backToList(page)
  await openCard(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  const shown = card.getByTestId('aiws-picture-here').locator('img')
  await expect(shown).toBeVisible()
  expect(await shown.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBeGreaterThan(0)
  const missing = second.getByTestId('aiws-picture-later')
  await expect(missing).toHaveAttribute('data-state', 'unavailable')
  await expect(missing).toContainText('后来的图')
  await expect(missing).toContainText('本设备')
  await expect(second).toContainText('山门')

  // writing goes on; the picture says it is not saved, and the text does not pretend to be
  await card.locator('[data-block-id="g-1"]').dblclick()
  const editor = page.getByTestId('aiws-richtext-guide')
  await expect(editor).toBeFocused()
  await page.keyboard.press('End')
  await page.keyboard.type('写在路上')
  await page.evaluate((base64) => {
    const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))
    const data = new DataTransfer()
    data.items.add(new File([bytes, 'road'], 'road.png', { type: 'image/png' }))
    document.activeElement!.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  }, PNG)
  const waiting = page.getByTestId('aiws-picture-waiting')
  await expect(waiting).toHaveAttribute('data-state', 'failed')
  await expect(waiting).toContainText('没有网络')
  await page.keyboard.type('，再写几个字')
  await openStatus(page)
  await expect(page.locator('[data-testid="aiws-edit-entry"][data-edit-id="rt:guide"]')).toHaveAttribute('data-state', 'saved_locally')
  expect((await saveSummary(page)).pending).toBeGreaterThanOrEqual(1)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq)
  // the writer leaves the text: the picture is still counted as not saved
  await editor.click()
  await page.keyboard.press('Escape')
  await expect(editor).toHaveCount(0)
  expect((await saveSummary(page)).unsaved).toBe(1)

  await context.unrouteAll({ behavior: 'ignoreErrors' })
  await context.setOffline(false)
  await net.up()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await expect.poll(async () => lines(await api.ast(ALICE, ws.workspace_id, 'guide')).filter((line) => !line.startsWith('[图')).join('|'), { timeout: 30_000 }).toContain('甲乙写在路上')
  // back in the text it stands where it was put, between the same words
  await card.locator('[data-block-id="g-1"]').dblclick()
  await expect(waiting).toHaveCount(1)
  await waiting.getByTestId('aiws-picture-retry').click()
  await expect(waiting).toHaveCount(0)
  await expect.poll(async () => lines(await api.ast(ALICE, ws.workspace_id, 'guide')).map((line) => (line.startsWith('[图') && !line.includes('here') ? '[新图]' : line)), { timeout: 30_000 })
    .toEqual(['甲乙写在路上', '[新图]', '，再写几个字', '[图 here]', '第二段'])
  // the other one is read again
  await missing.getByTestId('aiws-picture-reload').click()
  await expect(missing).toHaveAttribute('data-state', 'ready')
})
