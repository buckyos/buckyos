import { placeFields, standardTableOp } from 'buckyos'
import { checkinSettings, splitText } from '../../src/app/aiworkspace/ui/table/checkin'
import { expect, openWorkspacePage, test } from './fixtures'

test('check-in settings inherit each readable colour, action and timezone independently', () => {
  const template = { palette: { ink: '#333333', stamp_inks: { classic: '#223344', ticket: '#332211' } }, tz: 'Asia/Tokyo',
    notes: { arrive: 'Hello', leave: 'Bye' } }
  const settings = checkinSettings({ checkin: {
    palette: { paper: '#FFFFFF', ink: '#EEE', stamp_inks: { classic: '#FFFEEE', ticket: '#824117' } },
    tz: 'Moon/Base', notes: { arrive: '' },
  } }, template)
  expect(settings).toMatchObject({ tz: 'Asia/Tokyo', notes: { arrive: '', leave: 'Bye' },
    palette: { paper: '#FFFFFF', ink: '#333333', stamp_inks: { classic: '#223344', ticket: '#824117' } } })
  expect(checkinSettings({ checkin: { palette: { paper: '#000000', accent: '#FFFFFF' } } })).toMatchObject({
    palette: { ink: '#FFFFFF', accent: '#FFFFFF' }, onAccent: '#000000',
  })
  expect(splitText('👩🏽‍🚀é')).toHaveLength(2)
})

test('style edits on ordinary places preserve other extensions, isolate drafts and respect read-only access', async ({ page, api }) => {
  const token = 'tok-foot'
  const ws = await api.rpc(token, 'ws.create', { title: 'Postcards ' + Date.now() })
  const ref = (entity_id: string) => ({ entity_id })
  const config = { layout: 'cards', card: { mode: 'summary', title: 'title' },
    checkin: { media: ref('scenes'), palette: { stamp_inks: { ticket: '#113355' } }, notes: { arrive: '出发。' } } }
  const ext = { misc: 'kept', checkin: { version: 1, tz: 'Asia/Tokyo', palette: { stamp_inks: { classic: '#443311' } } } }
  const made = await api.commit(token, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Places', content_folder_id: 'page-content' } },
    { ...standardTableOp('place', { entity_id: 'venues', parent_id: 'data', order_key: 's' }), payload: { title_field_id: 'title', fields: placeFields(), config } },
    { op: 'table.insert_records', source_id: 'venues', records: [
      { record_id: 'park', values: { title: '公园', category: 'sight', ext } },
      { record_id: 'lunch', values: { title: '餐厅', category: 'food' } },
    ] },
    { op: 'entity.create', entity_id: 'scenes', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 't', payload: {
      title_field_id: 'title', fields: [
        { field_id: 'title', type: 'text', name: 'Title', required: true },
        { field_id: 'place', type: 'object_ref', name: 'Place', ref_purpose: 'record', ref_table: 'venues', required: true },
        { field_id: 'image', type: 'object_ref', name: 'Image', ref_purpose: 'image', nullable: true },
        { field_id: 'role', type: 'text', name: 'Role', nullable: true },
      ] } },
    { op: 'entity.create', entity_id: 'view-venues', parent_id: 'page', order_key: 'a', type_id: 'buckyos.cell', payload: { view: { type: 'table' }, source_ref: ref('venues') } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspacePage(page, token, ws.workspace_id, 'page')
  const card = (id: string) => page.locator('[data-testid="aiws-table-card"][data-record-id="' + id + '"]')
  const style = page.getByTestId('aiws-place-style')
  const open = () => style.locator('summary').click()
  const field = (name: string) => style.getByTestId('place-style-' + name)
  const save = field('save')
  const read = async () => (await api.rpc(token, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'venues',
    selector: { kind: 'table_record', record_id: 'park' } })).content.values.ext
  await card('park').click()
  await open()
  await expect(field('ticket')).toHaveValue('#113355')
  await expect(field('classic')).toHaveValue('#443311')
  await expect(style.locator('canvas')).toHaveCount(4)
  await expect(style.locator('canvas').first()).toHaveJSProperty('width', 1200)
  await expect(style.locator('canvas').first()).toHaveJSProperty('height', 1280)
  await style.getByRole('button', { name: '竹青' }).click()
  await expect(field('accent')).toHaveValue('#26684F')
  await style.getByRole('button', { name: '取消' }).click()
  await expect(save).toBeHidden()
  expect(await read()).toEqual(ext)
  await open()
  const petal = await field('petal').inputValue()
  await field('ticket').fill('#ZZ11FF')
  await expect(style.getByRole('alert')).toContainText('#RRGGBB')
  await expect(save).toBeDisabled()
  await field('ticket').fill('#FFFFFF')
  await expect(style.getByRole('alert')).toContainText('4.5')
  await expect(save).toBeDisabled()
  await field('ticket').fill('#243758')
  await expect(field('classic')).toHaveValue('#443311')
  await expect(field('petal')).toHaveValue(petal)
  await field('note-arrive').fill('👩🏽‍🚀'.repeat(33))
  await expect(field('note-arrive')).toHaveValue('👩🏽‍🚀'.repeat(32))
  await field('note-leave').fill('下次再来。')
  await field('cover').selectOption('-')
  await save.click()
  await expect(save).toBeHidden()
  expect(await read()).toEqual({ misc: 'kept', checkin: { version: 1, tz: 'Asia/Tokyo',
    palette: { stamp_inks: { classic: '#443311', ticket: '#243758' } }, cover: null,
    notes: { arrive: '👩🏽‍🚀'.repeat(32), leave: '下次再来。' } } })
  await page.getByTestId('aiws-table-record-close').click()
  await card('lunch').click()
  await open()
  await expect(field('ticket')).toHaveValue('#113355')
  await expect(field('note-arrive')).toHaveValue('出发。')
  await page.getByTestId('aiws-table-record-close').click()
  await card('park').click()
  await open()
  await expect(field('ticket')).toHaveValue('#243758')
  await field('reset').click()
  await expect(field('ticket')).toHaveValue('#113355')
  await save.click()
  await expect(save).toBeHidden()
  const reset = await read()
  expect(reset.checkin.palette).toBeUndefined()
  expect(reset.checkin.notes.leave).toEqual('下次再来。')
  expect(reset.checkin.cover).toBeNull()
  await open()
  const color = async (name: string, fillStyle: string) => {
    const uri = await page.evaluate(fillStyle => {
      const canvas = document.createElement('canvas')
      canvas.width = canvas.height = 8
      const context = canvas.getContext('2d')!
      context.fillStyle = fillStyle
      context.fillRect(0, 0, 8, 8)
      return canvas.toDataURL()
    }, fillStyle)
    return { name, mimeType: 'image/png', buffer: Buffer.from(uri.split(',')[1], 'base64') }
  }
  const pixel = (index: number, x: number, y: number) => style.locator('canvas').nth(index)
    .evaluate((c, [x, y]) => [...(c as HTMLCanvasElement).getContext('2d')!.getImageData(x, y, 1, 1).data], [x, y])
  const pictures = style.locator('input[type=file]')
  await pictures.first().setInputFiles(await color('fern.png', '#9AA223'))
  await expect.poll(() => pixel(0, 160, 160)).toEqual([154, 162, 35, 255])
  await pictures.last().setInputFiles(await color('lake.png', '#349DEA'))
  await expect.poll(() => pixel(1, 300, 230)).toEqual([52, 157, 234, 255])
  await save.click()
  await expect(save).toBeHidden()
  const assets = (await read()).checkin
  expect(assets.cover.entity_id).toBeTruthy()
  expect(assets.motif.entity_id).toBeTruthy()
  const media = await api.table(token, ws.workspace_id, { source_id: 'scenes' })
  expect(media.rows[0].values).toMatchObject({ role: 'gallery', image: assets.cover })
  await open()
  await expect.poll(() => pixel(0, 160, 160)).toEqual([154, 162, 35, 255])
  await expect.poll(() => pixel(1, 300, 230)).toEqual([52, 157, 234, 255])
  await field('motif').selectOption('-')
  await expect.poll(() => pixel(1, 300, 230)).not.toEqual([52, 157, 234, 255])
  const park = (await api.table(token, ws.workspace_id, { source_id: 'venues' })).rows.find(r => r.record_id === 'park')!
  const concurrent = await api.commit(token, ws, [{ op: 'table.set_values', source_id: 'venues', values: [
    { record_id: 'park', field_id: 'ext', value: { checkin: assets, misc: 'new' }, expect: { rev: park.revs.ext } },
  ] }])
  expect(concurrent.status, JSON.stringify(concurrent)).toBe('accepted')
  await save.click()
  await expect(style.getByRole('alert')).toBeVisible()
  expect((await read()).misc).toBe('new')
  await api.rpc(token, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
  await card('park').click()
  await expect(page.getByTestId('aiws-table-record-panel')).toContainText('公园')
  await expect(style).toHaveCount(0)
})
