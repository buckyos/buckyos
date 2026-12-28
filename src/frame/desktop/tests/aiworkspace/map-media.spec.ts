import { devices, type Page } from '@playwright/test'
import { placeFields } from 'buckyos'
import { expect, openCanvas, openWorkspacePage, test, type Api } from './fixtures'

const owner = 'tok-alice'
const longTag = '展览预约须知'.repeat(14)
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')

async function workspace(api: Api, flow = false) {
  const ws = await api.freeCanvas(owner, 'Place media ' + Date.now())
  const upload = async (suffix: string) => (await api.uploadAsset(owner, ws.workspace_id, Buffer.concat([png, Buffer.from(suffix)]))).object_id
  const cover = await upload('cover')
  const guide = await api.uploadAsset(owner, ws.workspace_id, Buffer.from('Visitor guide'))
  const venue = (entity_id: string, order_key: string) => ({
    op: 'entity.create', entity_id, type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: 'free-content',
    order_key, name: entity_id, payload: { title_field_id: 'title', fields: [...placeFields(),
      { field_id: 'tags', name: 'Tags', type: 'text', nullable: true },
      { field_id: 'picture', name: 'Picture', type: 'object_ref', ref_purpose: 'image', nullable: true },
      { field_id: 'guide', name: 'Guide', type: 'object_ref', target_types: ['buckyos.asset-ref'], nullable: true },
    ] },
  })
  const position = { lat: 35, lon: 135 }
  const made = await api.commit(owner, ws, [
    venue('venues', 'a'), venue('shops', 'b'),
    { op: 'entity.create', entity_id: 'cover', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'c', payload: { object_id: cover, file_name: 'front.png' } },
    { op: 'entity.create', entity_id: 'guide', type_id: 'buckyos.asset-ref', parent_id: 'free-content', order_key: 'd', payload: { object_id: guide.object_id, file_name: 'guide.txt' } },
    { op: 'entity.create', entity_id: 'photos', type_id: 'buckyos.dir', parent_id: 'free-content', order_key: 'e', payload: { members: {
      'also-front.png': { kind: 'file', object_id: cover },
      'gallery.png': { kind: 'file', object_id: await upload('gallery') },
      'shop.png': { kind: 'file', object_id: await upload('shop') },
      'guide.txt': { kind: 'file', object_id: guide.object_id },
    } } },
    { op: 'table.insert_records', source_id: 'venues', records: [
      { record_id: 'one', values: { title: '博物馆', ...position, category: 'sight', tags: '展览，#亲子、展览 ' + longTag,
        picture: { entity_id: 'cover' }, guide: { entity_id: 'guide' } } },
      { record_id: 'two', values: { title: '游客中心', ...position } },
    ] },
    { op: 'table.insert_records', source_id: 'shops', records: [{ record_id: 'one', values: { title: '书店', tags: '阅读', ...position } }] },
    ...flow ? [
      { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'b', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page' } },
      { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'b', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Map', content_folder_id: 'page-content' } },
    ] : [],
    { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: flow ? 'page' : 'free', order_key: 'b', placement: flow ? undefined : { x: 20, y: 20, w: 900, h: 620 },
      payload: { kind: 'map', layout: { mode: 'data' }, title: 'Venues', config: { place_detail: { cover: 'picture', overview: { attachments: ['guide', 'title'] } } },
        bindings: { places: [{ entity_id: 'venues' }, { entity_id: 'shops' }], photos: { entity_id: 'photos' } } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const { members } = await api.rpc(owner, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos' })
  const linked = await api.commit(owner, ws, Object.keys(members).map(name => ({
    op: 'dir.link', entity_id: 'photos', name, expect: { rev: members[name].rev },
    link: { place: { entity_id: name === 'shop.png' ? 'shops' : 'venues', selector: { kind: 'table_record', record_id: 'one' } } },
  })))
  expect(linked.status, JSON.stringify(linked)).toBe('accepted')
  return ws
}

async function openPin(page: Page, phone = false, count = 3) {
  const pins = page.locator('[data-proj^="map~num~"]')
  await expect(pins).toHaveCount(count)
  await pins.first().scrollIntoViewIfNeeded()
  const pin = (await pins.first().boundingBox())!
  const x = pin.x + pin.width / 2, y = pin.y + pin.height / 2
  if (phone) await page.touchscreen.tap(x, y)
  else await page.mouse.click(x, y)
  const detail = page.getByTestId('aiws-map-detail')
  await expect(detail).toBeVisible()
  return detail
}

async function openMap(page: Page, token: string, workspaceId: string, count = 3) {
  await page.route('https://tile.openstreetmap.org/**', route => route.fulfill({ contentType: 'image/png', body: png }))
  await openCanvas(page, token, workspaceId)
  const view = page.getByTestId('aiws-map-view-map')
  await expect(view).toBeVisible()
  const box = (await view.boundingBox())!
  await page.mouse.click(box.x + box.width / 2, box.y - 20)
  return openPin(page, false, count)
}

test('A single place shows the configured tag labels in its header without a category badge', async ({ page, api }) => {
  const ws = await api.freeCanvas(owner, 'Place labels')
  const made = await api.commit(owner, ws, [
    { op: 'entity.create', entity_id: 'venues', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: 'free-content',
      order_key: 'a', name: 'Venues', payload: { title_field_id: 'title', fields: [...placeFields('en'),
        { field_id: 'topics', name: 'Topics', type: 'multi_select', options: [{ option_id: 'art', label: '艺术', color: 'blue' }] },
      ] } },
    { op: 'table.insert_records', source_id: 'venues', records: [
      { record_id: 'one', values: { title: '艺术馆', category: 'sight', topics: ['art'], lat: 35, lon: 135 } },
    ] },
    { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 20, y: 20, w: 900, h: 620 },
      payload: { kind: 'map', layout: { mode: 'data' }, config: { stop_fields: { tags: 'topics' } }, bindings: { places: [{ entity_id: 'venues' }] } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const detail = await openMap(page, owner, ws.workspace_id, 1)
  await expect(detail.locator('header h2')).toHaveText('艺术馆')
  const tag = detail.locator('header').getByTestId('aiws-map-place-tags').getByRole('listitem')
  await expect(tag).toHaveText('#艺术')
  await expect(tag).toHaveAttribute('data-color', 'blue')
  await page.getByTestId('aiws-panel-expand').click()
  await expect(tag).toBeVisible()
  await expect(detail).not.toContainText('Sight')
  await expect(detail.getByTestId('aiws-map-overview')).not.toContainText('艺术')
})

test('Map place media needs no activity table, scopes duplicate IDs and returns through preview and album', async ({ page, api }) => {
  const ws = await workspace(api)
  const detail = await openMap(page, owner, ws.workspace_id)
  const choose = (key: string) => detail.getByTestId('aiws-map-place-' + key).click()
  await choose('venues/one')
  const strip = detail.getByTestId('aiws-map-place-photos')
  const preview = page.getByTestId('aiws-directory-preview')
  const gallery = page.getByTestId('aiws-map-place-album')
  await expect(strip.locator('img')).toHaveCount(2)
  await expect(strip.getByTestId('aiws-map-place-photo')).toHaveAttribute('data-name', 'front.png')
  await expect(strip.getByTestId('aiws-map-place-more')).toHaveAttribute('data-name', 'gallery.png')
  await strip.getByTestId('aiws-map-place-photo').click()
  await expect(preview).toHaveAttribute('data-name', 'front.png')
  await page.keyboard.press('Escape')
  await expect(preview).toHaveCount(0)
  await expect(strip.getByTestId('aiws-map-place-photo')).toBeFocused()
  await strip.getByTestId('aiws-map-place-more').click()
  await expect(gallery.getByTestId('aiws-directory')).toHaveAttribute('data-place-table', 'venues')
  await expect(gallery.getByTestId('aiws-directory-member')).toHaveCount(2)
  await gallery.getByRole('button', { name: 'gallery.png' }).click()
  await expect(preview).toHaveAttribute('data-name', 'gallery.png')
  await page.keyboard.press('Escape')
  await expect(preview).toHaveCount(0)
  await expect(gallery).toBeVisible()
  await expect(gallery.getByRole('button', { name: 'gallery.png' })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(gallery).toHaveCount(0)
  await expect(strip.getByTestId('aiws-map-place-more')).toBeFocused()
  await page.getByTestId('aiws-panel-expand').click()
  const attachments = detail.getByTestId('aiws-map-place-attachments')
  await attachments.getByRole('button', { name: /guide.txt/ }).click()
  await expect(preview).toHaveAttribute('data-name', 'guide.txt')
  await page.keyboard.press('Escape')
  await expect(attachments.getByRole('button', { name: /guide.txt/ })).toBeFocused()
  await choose('shops/one')
  await expect(strip.locator('img')).toHaveCount(1)
  await expect(strip.getByTestId('aiws-map-place-photo')).toHaveAttribute('data-name', 'shop.png')
  await expect(attachments).toHaveCount(0)
  await choose('venues/two')
  await expect(detail.getByTestId('aiws-map-overview')).toBeVisible()
  await expect(strip).toHaveCount(0)
})

test('Revoking place media removes the open preview, thumbnails and attachments for a read-only viewer', async ({ page, api }) => {
  const ws = await workspace(api)
  const acl = (changes: object[]) => api.rpc(owner, 'acl.set', { workspace_id: ws.workspace_id, changes: changes.map(c => ({ subject: 'bob', ...c })) })
  await acl([{ resource: '/', allow: ['read'] }])
  const detail = await openMap(page, 'tok-bob', ws.workspace_id)
  await detail.getByTestId('aiws-map-place-venues/one').click()
  await page.getByTestId('aiws-panel-expand').click()
  const attachments = detail.getByTestId('aiws-map-place-attachments')
  await expect(attachments).toContainText('guide.txt')
  await expect(attachments.getByRole('button')).toHaveCount(1)
  await expect(detail.getByTestId('aiws-map-tab-edit')).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-tab-style')).toHaveCount(0)
  await detail.getByTestId('aiws-map-place-photo').click()
  const preview = page.getByTestId('aiws-directory-preview')
  await expect(preview).toBeVisible()
  await acl(['photos', 'cover', 'guide'].map(resource => ({ resource, deny: ['read'] })))
  await expect(preview).toHaveCount(0)
  await expect(attachments).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-place-photos')).toHaveCount(0)
})

test.describe('Map media on a narrow phone', () => {
  test.use({ userAgent: devices['Pixel 7'].userAgent, hasTouch: true, isMobile: true, viewport: { width: 320, height: 700 } })

  test('Header tags stay on one line and follow the selected place across tables', async ({ page, api }) => {
    const ws = await workspace(api, true)
    await page.route('https://tile.openstreetmap.org/**', route => route.fulfill({ contentType: 'image/png', body: png }))
    await openWorkspacePage(page, owner, ws.workspace_id, 'page')
    const detail = await openPin(page, true)
    const tags = detail.locator('header').getByTestId('aiws-map-place-tags')
    await detail.getByTestId('aiws-map-place-venues/one').tap()
    await expect(tags).toBeInViewport()
    await expect(tags.getByRole('listitem')).toHaveText(['#展览', '#亲子', '#' + longTag])
    expect(await tags.evaluate(el => el.scrollWidth > el.clientWidth && el.clientHeight <= 24)).toBe(true)
    expect(await detail.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    await page.getByTestId('aiws-panel-expand').tap()
    await expect(tags).toBeInViewport()
    await expect(detail.getByTestId('aiws-map-overview')).not.toContainText('展览')
    await detail.getByTestId('aiws-map-place-shops/one').tap()
    await expect(tags.getByRole('listitem')).toHaveText(['#阅读'])
    await detail.getByTestId('aiws-map-place-venues/two').tap()
    await expect(tags).toHaveCount(0)
  })

  test('Editing a place name and an empty description updates Overview together on the selected table', async ({ page, api }) => {
    const ws = await workspace(api, true)
    await page.route('https://tile.openstreetmap.org/**', route => route.fulfill({ contentType: 'image/png', body: png }))
    await openWorkspacePage(page, owner, ws.workspace_id, 'page')
    const detail = await openPin(page, true)
    const venue = detail.getByTestId('aiws-map-place-venues/one')
    const edit = detail.getByTestId('aiws-map-tab-edit')
    const title = detail.getByTestId('aiws-map-edit-title')
    const description = detail.getByTestId('aiws-map-edit-description')
    const save = detail.getByTestId('aiws-map-edit-save')
    await venue.tap()
    await page.getByTestId('aiws-panel-expand').tap()
    await edit.tap()
    await expect(title).toHaveValue('博物馆')
    await expect(description).toHaveValue('')
    const before = await api.headSeq(owner, ws.workspace_id)
    await title.fill('  ')
    await expect(save).toBeDisabled()
    await title.fill('城市博物馆')
    await description.fill('东门入馆，周一闭馆。')
    await save.tap()
    await expect(venue).toContainText('城市博物馆')
    await detail.getByTestId('aiws-map-tab-overview').tap()
    await expect(detail.getByTestId('aiws-map-overview')).toContainText('东门入馆，周一闭馆。')
    const record = async (source_id: string) => (await api.table(owner, ws.workspace_id, { source_id })).rows.find(row => row.record_id === 'one')!
    const saved = await record('venues')
    expect(saved.values).toMatchObject({ title: '城市博物馆', note: '东门入馆，周一闭馆。' })
    expect(saved.revs).toMatchObject({ title: before + 1, note: before + 1 })

    await edit.tap()
    await description.fill('尚未保存')
    await detail.getByTestId('aiws-map-place-shops/one').tap()
    await edit.tap()
    await expect(title).toHaveValue('书店')
    await expect(description).toHaveValue('')
    await expect(save).toBeDisabled()
    expect((await record('shops')).values.title).toBe('书店')
    expect((await record('venues')).values.note).toBe('东门入馆，周一闭馆。')
    expect(await api.headSeq(owner, ws.workspace_id)).toBe(before + 1)
  })

  test('A place album keeps the sheet and current place on return after rotation', async ({ page, api }) => {
    const ws = await workspace(api, true)
    await page.route('https://tile.openstreetmap.org/**', route => route.fulfill({ contentType: 'image/png', body: png }))
    await openWorkspacePage(page, owner, ws.workspace_id, 'page')
    const detail = await openPin(page, true)
    await detail.getByTestId('aiws-map-place-venues/one').tap()
    const photos = detail.getByTestId('aiws-map-place-photos')
    await expect(photos.locator('img')).toHaveCount(2)
    const strip = (await photos.boundingBox())!
    expect(strip.height).toBeGreaterThan(90)
    expect(page.viewportSize()!.height - strip.y - strip.height).toBeLessThan(24)
    const share = (await page.getByTestId('aiws-map-detail-link').boundingBox())!
    const close = (await page.getByTestId('aiws-sheet-close').boundingBox())!
    expect(share.x).toBeLessThan(close.x)
    expect(share.y).toBeCloseTo(close.y, 0)
    await detail.getByTestId('aiws-map-place-more').tap()
    const album = page.getByTestId('aiws-map-place-album')
    await expect(album.getByTestId('aiws-directory-member')).toHaveCount(2)
    await page.setViewportSize({ width: 700, height: 320 })
    await album.getByTestId('aiws-directory-close').tap()
    await expect(album).toHaveCount(0)
    await expect(detail.getByTestId('aiws-map-place-photo')).toHaveAttribute('data-name', 'front.png')
    await expect(detail.getByTestId('aiws-map-place-venues/one')).toBeInViewport()
  })
})
