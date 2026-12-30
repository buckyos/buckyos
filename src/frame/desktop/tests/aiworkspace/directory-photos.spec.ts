import type { Page } from '@playwright/test'
import { expect, openWorkspacePage, phoneRow, test, workspacePage, type Api } from './fixtures'

const ALICE = 'tok-alice'
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')

async function album(api: Api) {
  const ws = await api.rpc(ALICE, 'ws.create', { title: `album ${Date.now()}` }) as { workspace_id: string; epoch: string }
  const photo = await api.uploadAsset(ALICE, ws.workspace_id, PNG)
  const config = {
    layout: 'photos', accept: 'media', wall: true, wall_group: 'day', mode: 'wall', target: 3,
    presets: [{ id: 'any', name: 'Everyone' }, { id: 'own', name: 'Mine', filter: { op: 'cmp', field_id: 'added_by', operator: 'eq', value: { $viewer: true } } }],
  }
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Trip', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'photos', type_id: 'buckyos.dir', parent_id: 'page-content', order_key: 'a', name: 'Photos', payload: { members: { 'a.png': { kind: 'file', object_id: photo.object_id } } } },
    { op: 'entity.create', entity_id: 'album', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', payload: { view: { type: 'directory' }, source_ref: { entity_id: 'photos' }, config } },
    { op: 'entity.create', entity_id: 'wall', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'b', payload: { view: { type: 'photo_wall' }, bindings: { directory: { entity_id: 'photos' } }, config: { source: { cell_id: 'album' } } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

test('Directory presets stay selected across modes and notes turn automatic picks into persistent manual picks', async ({ page, api }) => {
  const ws = await album(api)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const editor = page.getByTestId('aiws-cell-frame-album')
  const wall = editor.getByTestId('aiws-wall')
  const independent = page.getByTestId('aiws-cell-frame-wall')
  await expect(wall).toBeVisible()
  await expect(independent.getByTestId('aiws-wall')).toBeVisible()
  await expect(wall.locator('article')).toHaveCount(0)
  await editor.getByText('Mine', { exact: true }).click()
  const modes = editor.locator('.aiws-photo-switch').first().locator('button')
  await modes.last().click()
  await expect(editor.getByText('Mine', { exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(editor.getByTestId('aiws-directory-member')).toHaveCount(1)
  await modes.first().click()
  await editor.locator('.aiws-photo-bar > button.is-primary').click()
  await expect(wall.locator('article[data-manual=false]')).toHaveCount(1)
  await wall.locator('.aiws-wall-actions button').last().click()
  const note = page.getByTestId('aiws-wall-note')
  await note.locator('textarea').fill('A day to remember')
  await note.locator('button.is-primary').click()
  await expect(wall.locator('article[data-manual=true]')).toContainText('A day to remember')
  await editor.locator('.aiws-photo-bar > button.is-primary').click()
  await expect(independent.locator('article')).toHaveCount(0)
  await page.reload()
  await expect(wall.locator('article[data-manual=true]')).toContainText('A day to remember')
  await expect(editor.getByText('Mine', { exact: true })).toHaveAttribute('aria-pressed', 'true')
  await independent.locator('.aiws-wall-add').click()
  const chooser = page.waitForEvent('filechooser')
  await page.getByTestId('aiws-wall-picker').getByTestId('aiws-directory-device').click()
  await (await chooser).setFiles({ name: 'b.png', mimeType: 'image/png', buffer: Buffer.concat([PNG, Buffer.from('b')]) })
  await expect(independent.locator('article[data-manual=true]')).toHaveCount(1)
  const result = await api.rpc(ALICE, 'dir.query', { workspace_id: ws.workspace_id, entity_ids: ['photos'] })
  expect(result.items).toHaveLength(2)
})

// ---- photos dragged out of a directory (剪贴板规范 §3.4, §4)

/** A free canvas with a shape and a directory of three photos and a sub-folder, being edited. */
async function photosOnCanvas(page: Page, api: Api, more: Record<string, unknown> = {}) {
  const ws = await api.freeCanvas(ALICE, `photos ${Date.now()}`)
  const members: Record<string, unknown> = { 归档: { kind: 'folder' }, ...more }
  for (const name of ['a.png', 'b.png', 'c.png']) members[name] = { kind: 'file', object_id: (await api.uploadAsset(ALICE, ws.workspace_id, Buffer.concat([PNG, Buffer.from(name)]))).object_id }
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'goal', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 900, y: 60, w: 200, h: 110 }, payload: { view: { type: 'shape' }, title: 'Quarterly goals', config: { shape: 'rect' } } },
    { op: 'entity.create', entity_id: 'photos', type_id: 'buckyos.dir', parent_id: 'free-content', order_key: 'a', name: 'Photos', payload: { members } },
    { op: 'entity.create', entity_id: 'album', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 60, w: 560, h: 460 }, payload: { view: { type: 'directory' }, source_ref: { entity_id: 'photos' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
  const edit = async () => {
    await page.getByTestId('aiws-canvas-block-album').click({ position: { x: 20, y: 12 } })
    await page.keyboard.press('Enter')
    await expect(page.locator('[data-testid="aiws-directory"][data-variant="edit"]')).toBeVisible()
  }
  const member = (name: string) => page.locator(`[data-testid="aiws-directory"][data-variant="edit"] [data-testid="aiws-directory-member"][data-name="${name}"]`)
  const pick = async (...names: string[]) => {
    await member(names[0]).click({ button: 'right' })
    await page.getByTestId('aiws-directory-select').click()
    for (const name of names.slice(1)) await member(name).getByTestId('aiws-directory-open').click()
    for (const name of names) await expect(member(name)).toHaveAttribute('data-selected', 'true')
  }
  const cells = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: { type_id: string; parent_id: string; deleted?: boolean }) => e.type_id === 'buckyos.cell' && e.parent_id === 'free' && !e.deleted) as { entity_id: string; view_type: string; source_id: string; placement: { x: number; y: number } }[]
  const names = async (entity: string) => Object.keys((await api.read(ALICE, ws.workspace_id, entity)).content.payload.members)
  return { edit, member, pick, cells, names }
}
/** Drags to a point of the page with the real mouse. */
async function dragBy(page: Page, from: ReturnType<Page['locator']>, to: { x: number; y: number }) {
  const box = (await from.boundingBox())!
  await page.mouse.move(box.x + 60, box.y + box.height / 2)
  await page.mouse.down()
  await page.mouse.move(box.x + 90, box.y + box.height / 2 + 10, { steps: 4 })
  await page.mouse.move(to.x, to.y, { steps: 8 })
  await page.mouse.up()
}

test('DP-01 a photo dragged and given up leaves a cut on the canvas as it was: the shape is still moved', async ({ page, api }) => {
  const { edit, member, cells } = await photosOnCanvas(page, api)
  const before = (await cells()).find((e) => e.entity_id === 'goal')!.placement
  await page.getByTestId('aiws-canvas-block-goal').click()
  await page.keyboard.press('Control+x')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已剪切 1 个对象' })).toBeVisible()
  await edit()
  // over the directory itself nothing takes it
  const at = (await page.getByTestId('aiws-canvas-block-album').boundingBox())!
  await dragBy(page, member('a.png'), { x: at.x + 300, y: at.y + 30 })
  await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 760 } })
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await cells()).find((e) => e.entity_id === 'goal')?.placement).not.toEqual(before)
  expect((await cells()).map((e) => e.view_type).sort()).toEqual(['directory', 'shape'])
})

test('DP-02 one of three selected photos dragged onto the canvas brings all three; inside the directory it moves all three', async ({ page, api }) => {
  const { edit, member, pick, cells, names } = await photosOnCanvas(page, api)
  await edit()
  await pick('a.png', 'b.png', 'c.png')
  await dragBy(page, member('b.png'), { x: 1000, y: 700 })
  await expect.poll(async () => (await cells()).filter((e) => e.view_type === 'asset').length).toBe(3)
  expect((await cells()).filter((e) => e.view_type === 'richtext')).toHaveLength(0)
  expect((await names('photos')).sort()).toEqual(['a.png', 'b.png', 'c.png', '归档'].sort())
  await page.reload()
  await edit()
  await pick('a.png', 'b.png', 'c.png')
  await member('b.png').dragTo(member('归档'))
  await expect.poll(async () => (await names('photos')).sort()).toEqual(['归档', '归档/a.png', '归档/b.png', '归档/c.png'].sort())
})

test('DP-03 a selection with a sub-folder moves inside the directory and makes nothing on the canvas', async ({ page, api }) => {
  const { edit, member, pick, cells, names } = await photosOnCanvas(page, api, { 收件: { kind: 'folder' } })
  await edit()
  await pick('a.png', '收件')
  const before = (await cells()).length
  await dragBy(page, member('a.png'), { x: 1000, y: 700 })
  await member('a.png').dragTo(member('归档'))
  await expect.poll(async () => (await names('photos')).sort()).toEqual(['b.png', 'c.png', '归档', '归档/a.png', '归档/收件'].sort())
  expect((await cells()).length).toBe(before)
})

test('A queued photo survives a reload and a second upload under another name skips the bytes', async ({ page, api }) => {
  const ws = await album(api)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const editor = page.getByTestId('aiws-cell-frame-album')
  const file = { name: 'recover.png', mimeType: 'image/png', buffer: Buffer.concat([PNG, Buffer.from('recover')]) }
  const choose = async (name: string) => {
    const chooser = page.waitForEvent('filechooser')
    await editor.locator('.aiws-dir-head').getByTestId('aiws-directory-device').click()
    await (await chooser).setFiles({ ...file, name })
  }
  const route = /\/ndm\/v1\/uploads/
  await page.route(route, (request) => request.abort('internetdisconnected'))
  await choose(file.name)
  const job = editor.getByTestId('aiws-directory-upload-job').first()
  await expect(job).toHaveAttribute('data-state', 'failed', { timeout: 35000 })
  await page.unroute(route)
  await page.reload()
  await expect(job).toHaveAttribute('data-state', 'paused')
  await editor.locator('.aiws-photo-jobs summary').click()
  await job.locator('button').first().click()
  await expect(job).toHaveAttribute('data-state', 'done')
  let uploads = 0
  page.on('request', (r) => { if (route.test(r.url())) uploads++ })
  await choose('another.png')
  await expect(editor.locator('[data-name="another.png"][data-state="done"]')).toHaveCount(1)
  expect(uploads).toBe(0)
  const result = await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos' })
  expect(Object.keys(result.members).sort()).toEqual(['a.png', 'recover.png'])
})

test('A companion can upload on a phone without permission to edit the album or curate its wall', async ({ page, api }) => {
  const ws = await album(api)
  const at = { workspace_id: ws.workspace_id, group_id: 'companions' }
  await api.rpc(ALICE, 'acl.set_group', { ...at, title: 'Companions' })
  await api.rpc(ALICE, 'acl.members', { ...at, add: ['did:bns:carol'] })
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [
    { subject: '@companions', resource: '/', allow: ['read'] },
    { subject: '@companions', resource: 'photos', allow: ['read', 'append', 'comment', 'export'] },
  ] })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addInitScript(() => window.localStorage.setItem('aiworkspace.dev', JSON.stringify({
    token: 'tok-ext', principal: 'did:bns:carol', restricted: true,
  })))
  await page.goto(workspacePage(ws.workspace_id, 'page'))
  const editor = page.getByTestId('aiws-cell-frame-album')
  await expect(editor.locator('.aiws-photo-bar > button.is-primary')).toHaveCount(0)
  const head = editor.locator('.aiws-dir-head')
  await expect(head.locator('.aiws-photo-upload button')).toHaveCount(2)
  await head.getByTestId('aiws-directory-upload').click()
  await expect(page.getByTestId('aiws-directory-add-device')).toBeVisible()
  await expect(page.getByTestId('aiws-directory-add-zone')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await editor.locator('.aiws-photo-switch').first().locator('button').last().click()
  const chooser = page.waitForEvent('filechooser')
  await head.getByTestId('aiws-directory-device').click()
  await (await chooser).setFiles({ name: 'carol.png', mimeType: 'image/png', buffer: Buffer.concat([PNG, Buffer.from('new')]) })
  await expect(editor.locator('[data-testid="aiws-directory-member"][data-name="carol.png"]')).toBeVisible()
  await expect(editor.locator('[data-testid="aiws-directory-member"]')).toHaveCount(2)
})

test('C01 a lost upload receipt, a missing member and a denied original stay retryable until both reads succeed', async ({ page, api }) => {
  const ws = await album(api)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const editor = page.getByTestId('aiws-cell-frame-album')
  const job = editor.getByTestId('aiws-directory-upload-job').first()
  const name = 'recheck.png'
  const content = Buffer.concat([PNG, Buffer.alloc(70 * 1024, 7)])
  let commits = 0
  let missing = true
  let checks = 0
  await page.route('**/kapi/aiworkspace', async route => {
    const request = route.request()
    if (request.method() !== 'POST') return route.continue()
    const { method, params } = request.postDataJSON()
    if (method === 'asset.finish_upload') {
      const result = await (await route.fetch()).json()
      expect(result.result.name).toBe(name)
      commits++
      return route.abort('connectionreset')
    }
    if (missing && method === 'dir.list' && params.names?.includes(name)) {
      return route.fulfill({ json: { result: { ok: true, members: {} } } })
    }
    return route.continue()
  })
  await page.route(`**/kapi/aiworkspace/asset/${ws.workspace_id}/*`, async route => {
    const range = route.request().headers().range
    if (!range) return route.continue()
    expect(range).toBe('bytes=0-65535')
    if (++checks === 1) return route.fulfill({ status: 403 })
    return route.continue()
  })
  const chooser = page.waitForEvent('filechooser')
  await editor.locator('.aiws-dir-head').getByTestId('aiws-directory-device').click()
  await (await chooser).setFiles({ name, mimeType: 'image/png', buffer: content })
  await expect(job).toHaveAttribute('data-state', 'failed')
  expect(commits).toBe(1)
  const members = async () => (await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos' })).members
  const before = await members()
  expect(before[name].size).toBe(content.length)
  await editor.locator('.aiws-photo-jobs summary').click()
  const retry = job.locator('button').first()
  await retry.click()
  await expect(job.getByRole('alert')).toContainText('未能确认目录成员和原件')
  expect(checks).toBe(0)
  missing = false
  await retry.click()
  await expect(job.getByRole('alert')).toContainText('403')
  await retry.click()
  await expect(job).toHaveAttribute('data-state', 'done')
  expect(checks).toBe(2)
  expect(commits).toBe(1)
  const after = await members()
  expect(Object.keys(after).sort()).toEqual(['a.png', name])
  expect(after[name].object_id).toBe(before[name].object_id)
})

test('V06 A fixed day with no map uses explicit visit links, never just the order of photos, and responds to revocation', async ({ api, page }) => {
  const ws = await album(api)
  const second = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.concat([PNG, Buffer.from('second')]))
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'events', type_id: 'buckyos.table-source', parent_id: 'page-content', order_key: 'b', name: 'Events',
      payload: { title_field_id: 'title', base_date: { name: 'Opening', date: '2026-12-01' }, fields: [
        { field_id: 'title', name: 'Title', type: 'text' },
        { field_id: 'date', name: 'Day', type: 'date', nullable: true },
      ] } },
    { op: 'table.insert_records', source_id: 'events', records: [
      { record_id: 'first', values: { title: 'Coffee', date: 'D1' } },
      { record_id: 'second', values: { title: 'Debrief', date: 'D1' } },
      { record_id: 'third', values: { title: 'Airport', date: 'D2' } },
    ] },
    { op: 'entity.create', entity_id: 'daily', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'aa',
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'events' },
        bindings: { photos: { entity_id: 'photos' } }, config: { layout: 'cards', fixed_day: 1, card: { mode: 'timeline', title: 'title', date: 'date' } } } },
    { op: 'dir.set_member', entity_id: 'photos', name: 'b.png', member: { kind: 'file', object_id: second.object_id }, expect: { rev: 0 } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const listed = await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos' })
  const linked = await api.commit(ALICE, ws, [
    { op: 'dir.link', entity_id: 'photos', name: 'a.png', expect: { rev: listed.members['a.png'].rev }, link: { date: '2026-12-02' } },
    { op: 'dir.link', entity_id: 'photos', name: 'b.png', expect: { rev: listed.members['b.png'].rev },
      link: { item: { entity_id: 'events', selector: { kind: 'table_record', record_id: 'second' } }, date: '2026-12-02' } },
  ])
  expect(linked.status, JSON.stringify(linked)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  await openWorkspacePage(page, 'tok-bob', ws.workspace_id, 'page')
  const cards = page.getByTestId('aiws-table-daily').getByTestId('aiws-table-card')
  await expect(cards).toHaveCount(2)
  await cards.filter({ hasText: 'Debrief' }).scrollIntoViewIfNeeded()
  await expect(cards.filter({ hasText: 'Debrief' }).locator('.aiws-dir-thumb')).toHaveAttribute('data-thumb', 'ready')
  await expect(cards.filter({ hasText: 'Coffee' }).locator('.aiws-dir-thumb')).toHaveCount(0)
  await cards.filter({ hasText: 'Debrief' }).click()
  const panel = page.getByTestId('aiws-table-record-panel')
  await expect(panel.getByRole('button', { name: 'b.png' })).toBeVisible()
  await page.getByTestId('aiws-table-record-close').click()
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: 'photos', deny: ['read'] }] })
  await expect(cards.locator('.aiws-dir-thumb')).toHaveCount(0)
  await expect(cards).toHaveCount(2)
})

test.describe('Native phone album', () => {
  test.use({ isMobile: true, hasTouch: true, viewport: { width: 390, height: 844 } })

  test('An empty album handles live date corrections without a base date and preserves extra manual picks', async ({ page, api }) => {
    const ws = await api.freeCanvas(ALICE, 'Field trip')
    const made = await api.rpc(ALICE, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch,
      protocol_version: '1.3', idempotency_key: 'create', operations: [
        { op: 'entity.create', entity_id: 'media', type_id: 'buckyos.dir', parent_id: 'free-content', order_key: 'a', payload: { members: {} } },
        { op: 'entity.create', entity_id: 'album', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a',
          placement: { x: 0, y: 0, w: 390, h: 600, viewport: { anchor: 'top-left', w: 390, h: 600, device: 'phone', fill: 'primary' } },
          payload: { view: { type: 'directory' }, source_ref: { entity_id: 'media' },
            config: { layout: 'photos', wall: true, mode: 'wall', mobile_album: {}, target: 3 } } },
        { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { extend_to_edges: { entity_id: 'album' } } },
      ] })
    expect(made.status, JSON.stringify(made)).toBe('accepted')
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
    const wall = page.getByTestId('aiws-wall')
    const grid = page.getByTestId('aiws-album-grid')
    const toggle = page.getByTestId('aiws-album-switch')
    await expect(wall.getByTestId('aiws-directory-empty')).toBeVisible()
    await expect(wall.locator('header')).toHaveCount(0)
    await toggle.tap()
    await expect(grid.getByTestId('aiws-directory-empty')).toBeVisible()
    await expect(page.getByTestId('aiws-directory-device')).toBeVisible()
    const ids = await Promise.all([0, 1, 2, 3, 4].map(async i =>
      (await api.uploadAsset(ALICE, ws.workspace_id, Buffer.concat([PNG, Buffer.from([i])]))).object_id))
    const picks = ids.slice(0, 4).map((object_id, i) => ({ object_id, group: '', manual: true, frame: 'dark', note: '记忆' + i }))
    const added = await api.commit(ALICE, ws, [
      ...ids.map((object_id, i) => ({ op: 'dir.set_member', entity_id: 'media', name: i + '.png', member: { kind: 'file', object_id }, expect: { rev: 0 } })),
      { op: 'entity.set_props', entity_id: 'album', key: 'config', props: { picks } },
    ])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
    const titles = grid.locator('section h3')
    await expect(titles).toHaveText([/没有日期.*5 张/])
    for (const date of ['2027-01-11', '2027-01-10']) {
      const { members } = await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'media' })
      const linked = await api.commit(ALICE, ws, [{ op: 'dir.link', entity_id: 'media', name: '0.png', expect: { rev: members['0.png'].rev }, link: { date } }])
      expect(linked.status, JSON.stringify(linked)).toBe('accepted')
      await expect(titles).toHaveText([new RegExp('^' + date + '.*1 张'), /没有日期.*4 张/])
    }
    const seq = await api.headSeq(ALICE, ws.workspace_id)
    await toggle.tap()
    await expect(wall.locator('.aiws-album-frame.is-dark')).toHaveText(picks.map(p => p.note))
    await expect(wall.getByTestId('aiws-album-station')).toContainText('5 张')
    await toggle.tap()
    await expect(grid.getByTestId('aiws-directory-member')).toHaveCount(5)
    expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq)
  })

  test('Wall, filtered grid and the full screen viewer share photos, personal settings and object discussions', async ({ page, api }) => {
    const ws = await api.freeCanvas(ALICE, '摄影课')
    const ids = await Promise.all(['first', 'next', 'unknown', 'early'].map(async name =>
      (await api.uploadAsset(ALICE, ws.workspace_id, Buffer.concat([PNG, Buffer.from(name)]))).object_id))
    const config = { layout:'photos', accept:'media', mode:'wall', wall:true, mobile_album:{}, base_date:'2026-12-19', tz:'Asia/Tokyo',
      place_fields:{title:'title',day:'day',order:'order'}, picks:[{object_id:ids[0], manual:true, group:'p1', note:'拾光', frame:'instant'}] }
    const made = await api.rpc(ALICE, 'doc.commit', { workspace_id:ws.workspace_id,epoch:ws.epoch,protocol_version:'1.3',idempotency_key:'create',operations:[
      { op:'entity.create', entity_id:'places', type_id:'buckyos.table-source', parent_id:'free-content', order_key:'a', name:'Places',
        payload:{ title_field_id:'title',fields:[{field_id:'title',name:'Title',type:'text'},{field_id:'day',name:'Day',type:'number'},{field_id:'order',name:'Order',type:'text'}] } },
      { op:'table.insert_records', source_id:'places', records:[
        {record_id:'p2',values:{title:'岚山',day:1,order:'a'}},{record_id:'p1',values:{title:'岚山',day:0,order:'b'}},
      ] },
      { op:'entity.create',entity_id:'media',type_id:'buckyos.dir',parent_id:'free-content',order_key:'b',name:'Media',
        payload:{members:Object.fromEntries(ids.map((object_id,i) => [i + '.png',{kind:'file',object_id}]))} },
      { op:'entity.create',entity_id:'album',type_id:'buckyos.cell',parent_id:'free',order_key:'a',
        placement:{x:0,y:0,w:600,h:500,viewport:{anchor:'top-left',w:320,h:560,device:'phone',fill:'primary'}},
        payload:{view:{type:'directory'},source_ref:{entity_id:'media'},bindings:{places:{entity_id:'places'}},config} },
      { op:'entity.set_props',entity_id:'free',key:'config',props:{extend_to_edges:{entity_id:'album'}} },
    ] })
    expect(made.status, JSON.stringify(made)).toBe('accepted')
    const members = (await api.rpc(ALICE,'dir.list',{workspace_id:ws.workspace_id,entity_id:'media'})).members
    const linked = await api.commit(ALICE, ws, [0,1,3].map(i => ({op:'dir.link',entity_id:'media',name:i+'.png',expect:{rev:members[i+'.png'].rev},
      link:{date:i === 3 ? '2026-11-25' : '2026-12-19',place:{entity_id:'places',selector:{kind:'table_record',record_id:i===3?'p2':'p1'}}}})))
    expect(linked.status, JSON.stringify(linked)).toBe('accepted')
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
    const seq = await api.headSeq(ALICE, ws.workspace_id)
    const album = page.getByTestId('aiws-mobile-album')
    const wall = album.getByTestId('aiws-wall')
    const detail = page.getByTestId('aiws-album-detail')
    const toggle = album.getByTestId('aiws-album-switch')
    const drawer = page.getByTestId('mobile-header-list')
    const thread = detail.getByTestId('aiws-album-comments')
    const draft = thread.locator('textarea')
    const viewer = page.getByTestId('aiws-directory-preview')
    const grid = album.getByTestId('aiws-album-grid')
    const capture = (name: string) => page.screenshot({path:'test-results/album-native/'+name+'.png',scale:'css'})
    await expect(wall.locator('section h3')).toHaveText([/岚山.*2 张/,/岚山.*1 张/,/没有地点.*1 张/])
    await expect(wall.getByRole('button',{name:'0.png'})).toContainText('拾光')
    await expect(page.getByTestId('aiws-directory-device')).toBeVisible()
    await expect(wall.locator('[data-thumb]').first()).toHaveAttribute('data-thumb','ready')
    await capture('wall')
    await drawer.tap()
    await page.getByTestId('aiws-phone-tree-search').fill('岚山')
    await page.getByTestId('aiws-phone-outline-group-p1').tap()
    await wall.getByTestId('aiws-album-station').first().tap()
    await expect(grid.getByTestId('aiws-directory-member')).toHaveCount(2)
    await grid.getByRole('button',{name:'0.png'}).tap()
    await draft.fill('只属于第一张')
    await detail.getByTestId('aiws-album-favorite').tap()
    await capture('discussion')
    await detail.getByTestId('aiws-album-expand').tap()
    await expect(viewer).toHaveAttribute('data-name','0.png')
    await viewer.getByTestId('content-preview-next').click()
    await expect(viewer).toHaveAttribute('data-name','1.png')
    await phoneRow(page).getByTestId('mobile-header-back').tap()
    await expect(draft).toHaveValue('')
    await detail.getByTestId('aiws-album-expand').tap()
    await viewer.getByTestId('content-preview-prev').click()
    await expect(viewer).toHaveAttribute('data-name','0.png')
    await phoneRow(page).getByTestId('mobile-header-back').tap()
    await expect(draft).toHaveValue('只属于第一张')
    expect(await api.headSeq(ALICE,ws.workspace_id)).toBe(seq)
    await thread.getByTestId('aiws-annotation-save').tap()
    await expect(thread.getByTestId('aiws-annotation')).toContainText('只属于第一张')
    await detail.getByTestId('aiws-album-close').tap()
    await toggle.tap()
    await wall.getByRole('button',{name:'0.png'}).tap()
    await expect(thread.getByTestId('aiws-annotation')).toContainText('只属于第一张')
    await detail.getByTestId('aiws-album-close').tap()
    await toggle.tap()
    await expect(grid.locator('section h3')).toHaveText([/第 -24 天 · 2026-11-25.*1 张/,/第 0 天 · 2026-12-19.*2 张/,/没有日期.*1 张/])
    await capture('all')
    await drawer.tap()
    await page.getByTestId('aiws-outline-group-place').tap()
    await page.getByTestId('aiws-outline-filter-favorites').tap()
    await expect(grid.getByTestId('aiws-directory-member')).toHaveCount(1)
    await page.getByTestId('aiws-phone-outline-group-p1').tap()
    await toggle.tap()
    await expect(wall.locator('.aiws-album-frame')).toHaveCount(4)
    await toggle.tap()
    await expect(grid.getByTestId('aiws-directory-member')).toHaveCount(1)
    await drawer.tap()
    await page.getByTestId('aiws-outline-clear').tap()
    await expect(grid.getByTestId('aiws-directory-member')).toHaveCount(4)
    await page.getByTestId('aiws-phone-outline-group-p1').tap()
    await grid.getByRole('button',{name:'0.png'}).tap()
    await detail.getByTestId('aiws-album-actions').tap()
    await detail.getByTestId('aiws-album-unpin').tap()
    await expect(detail).toBeVisible()
    const rating = detail.getByTestId('aiws-album-rating')
    await rating.tap()
    await detail.getByTestId('aiws-directory-star').nth(3).tap()
    await expect(rating).toHaveText(/×\s*4$/)
    await rating.tap()
    await expect(detail.getByTestId('aiws-directory-stars')).toHaveAttribute('data-mine','4')
    await detail.getByTestId('aiws-directory-star').nth(3).tap()
    await expect(rating).toHaveText(/×\s*0$/)
    await detail.getByTestId('aiws-album-actions').tap()
    await detail.getByTestId('aiws-directory-row-menu').tap()
    await page.getByTestId('aiws-directory-photo-place').tap()
    const form = page.getByTestId('aiws-photo-links')
    await form.locator('select').first().selectOption('p2')
    await form.locator('button.is-primary').tap()
    await expect(grid.locator('[data-group=p2] [data-name="0.png"]')).toHaveCount(1)
    await expect(thread.getByTestId('aiws-annotation')).toContainText('只属于第一张')
    await detail.getByTestId('aiws-album-actions').tap()
    await detail.getByTestId('aiws-album-pin').tap()
    await detail.getByTestId('aiws-album-close').tap()
    await toggle.tap()
    await expect(wall.locator('[data-group=p2] button[data-manual=true]')).toHaveAccessibleName('0.png')
  })
})
