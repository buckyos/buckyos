import { expect, openWorkspacePage, test, workspacePage, type Api } from './fixtures'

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
