import { expect, openWorkspacePage, test, type Api } from './fixtures'

const token = 'tok-alice'

const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
const photo = (name: string) => ({ name, mimeType: 'image/png', buffer: Buffer.concat([png, Buffer.from(name)]) })

async function workspace(api: Api, camera = false) {
  const ws = await api.rpc(token, 'ws.create', { title: 'Quick entry ' + Date.now() })
  const field = (field_id: string, type = 'text') => ({ field_id, name: field_id, type })
  const item = {
    action: 'form', target: { entity_id: 'entries' }, title: 'Observation',
    defaults: { author: { $viewer: true }, at: { $now: true }, session: { $param: 'session' }, kind: 'field' },
    ask: ['session', 'at'], location: { lat: 'lat', lon: 'lon', place: 'place' },
  }
  const config = {
    params: { definitions: [{ id: 'session', type: 'text', options: ['Morning', 'Afternoon'], default: 'Morning' }] },
    toolbar: { zones: { quick: { items: [
      item, { ...item, title: 'Evidence', upload: { entity_id: 'photos', field: 'files' } },
    ] } } },
  }
  const made = await api.rpc(token, 'doc.commit', { protocol_version: '1.3', workspace_id: ws.workspace_id, epoch: ws.epoch, session_id: 'quick', idempotency_key: 'qb', operations: [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Observations', content_folder_id: 'page-content', config } },
    { op: 'entity.create', entity_id: 'photos', type_id: 'buckyos.dir', parent_id: 'data', order_key: 'a', name: 'Photos', payload: { members: {} } },
    { op: 'entity.create', entity_id: 'places', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'b', name: 'Places',
      payload: { fields: [field('title'), field('lat', 'number'), field('lon', 'number')], title_field_id: 'title' } },
    { op: 'table.insert_records', source_id: 'places', records: [
      { record_id: 'p1', values: { title: 'Hill', lat: 34, lon: 130 } }, { record_id: 'p2', values: { title: 'River', lat: 34, lon: 131 } },
    ] },
    { op: 'entity.create', entity_id: 'entries', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'c', name: 'Entries',
      payload: { fields: [{ ...field('title'), required: true }, field('session'), field('kind'), field('author', 'person'), field('at', 'datetime'),
        field('lat', 'number'), field('lon', 'number'), { ...field('place', 'object_ref'), ref_purpose: 'record', ref_table: 'places' }, field('files', 'json')] } },
    ...(camera ? [{ op: 'entity.create', entity_id: 'gallery', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a',
      payload: { view: { type: 'directory' }, source_ref: { entity_id: 'photos' }, config: { accept: 'media', layout: 'photos' } } }] : []),
    { op: 'entity.create', entity_id: 'view', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'b', payload: { view: { type: 'table' }, source_ref: { entity_id: 'entries' } } },
  ] })
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return String(ws.workspace_id)
}

test('the floating shortcut centers both the add and close icons on a phone', async ({ page, api }) => {
  await page.setViewportSize({ width: 393, height: 850 })
  await openWorkspacePage(page, token, await workspace(api), 'page')
  const shortcut = page.getByTestId('aiws-quick')
  for (const expanded of ['false', 'true']) {
    await expect(shortcut).toHaveAttribute('aria-expanded', expanded)
    const button = (await shortcut.boundingBox())!
    const icon = (await shortcut.locator('svg').boundingBox())!
    expect(icon.x + icon.width / 2).toBeCloseTo(button.x + button.width / 2, 0)
    expect(icon.y + icon.height / 2).toBeCloseTo(button.y + button.height / 2, 0)
    await shortcut.click()
  }
  await expect(shortcut).toHaveAttribute('aria-expanded', 'false')
})

test('a quick form captures the page parameter and insert defaults, permits manual place selection when location is denied and checks append rights', async ({ page, api, context }) => {
  const ws = await workspace(api)
  await context.grantPermissions([])
  await openWorkspacePage(page, token, ws, 'page')
  await page.getByTestId('aiws-param-session').selectOption('Afternoon')
  await page.getByTestId('aiws-quick').click()
  await page.getByRole('button', { name: 'Observation', exact: true }).click()
  const dialog = page.getByTestId('quick-form')
  await expect(dialog.getByTestId('aiws-record-field-session').locator('input')).toHaveValue('Afternoon')
  await expect(dialog.getByTestId('aiws-record-field-kind')).toHaveCount(0)
  await dialog.getByTestId('quick-form-submit').click()
  await expect(dialog.getByTestId('aiws-record-field-title')).toHaveAttribute('data-invalid', 'true')
  await dialog.getByTestId('quick-form-locate').click()
  await expect(dialog.getByRole('status')).toBeVisible()
  await dialog.getByTestId('quick-form-place').selectOption('p1')
  await dialog.getByTestId('aiws-record-field-title').locator('input').fill('First')
  await dialog.getByTestId('quick-form-submit').click()
  await expect(dialog).toBeHidden()
  const { rows } = await api.table(token, ws, { source_id: 'entries' })
  expect(rows).toHaveLength(1)
  expect(rows[0].values).toMatchObject({ title: 'First', author: 'alice', session: 'Afternoon', kind: 'field', lat: 34, lon: 130,
    place: { entity_id: 'places', selector: { record_id: 'p1' } } })
  expect(Math.abs(Date.parse(String(rows[0].values.at)) - Date.now())).toBeLessThan(90000)
  await api.rpc(token, 'acl.set', { workspace_id: ws, changes: [
    { subject: 'bob', resource: '/', allow: ['read'] }, { subject: 'bob', resource: 'entries', allow: ['append'] },
  ] })
  await openWorkspacePage(page, 'tok-bob', ws, 'page')
  await page.getByTestId('aiws-quick').click()
  await expect(page.getByTestId('aiws-quick-form')).toHaveCount(1)
  await expect(page.getByTestId('aiws-quick-form')).toHaveText('Observation')
  await api.rpc(token, 'acl.set', { workspace_id: ws, changes: [{ subject: 'bob', resource: 'entries', deny: ['append'] }] })
  await expect(page.getByTestId('aiws-quick')).toBeHidden()
})

test('multiple verified files lead to one explicit confirmation and location sorts the choices by distance', async ({ page, api, context }) => {
  const ws = await workspace(api)
  await context.grantPermissions(['geolocation'])
  await context.setGeolocation({ latitude: 34.001, longitude: 131 })
  await page.setViewportSize({ width: 390, height: 844 })
  await openWorkspacePage(page, token, ws, 'page')
  await page.getByTestId('aiws-quick').click()
  await page.getByRole('button', { name: 'Evidence', exact: true }).click()
  const dialog = page.getByTestId('quick-form')
  await dialog.getByTestId('quick-form-upload').setInputFiles([photo('first.png'), photo('second.png')])
  await expect(dialog.getByTestId('quick-form-submit')).toBeVisible()
  expect((await api.table(token, ws, { source_id: 'entries' })).rows).toHaveLength(0)
  await dialog.getByTestId('quick-form-locate').click()
  await expect(dialog.getByTestId('quick-form-place').locator('option').nth(1)).toContainText('River')
  await dialog.getByTestId('aiws-record-field-title').locator('input').fill('Photographs')
  await dialog.getByTestId('quick-form-submit').click()
  await expect(dialog).toBeHidden()
  const { rows } = await api.table(token, ws, { source_id: 'entries' })
  expect(rows).toHaveLength(1)
  expect(rows[0].values).toMatchObject({ session: 'Morning', lat: 34.001, lon: 131, files: [
    { entity_id: 'photos', name: 'first.png', object_id: expect.any(String) },
    { entity_id: 'photos', name: 'second.png', object_id: expect.any(String) },
  ] })
})

test('the direct camera picker uploads one picture without starting a quick form', async ({ api, page, context }) => {
  const ws = await workspace(api, true)
  await context.grantPermissions(['geolocation'])
  await context.setGeolocation({ latitude: 34, longitude: 131 })
  await page.setViewportSize({ width: 390, height: 844 })
  await openWorkspacePage(page, token, ws, 'page')
  const gallery = page.getByTestId('aiws-cell-frame-gallery')
  const chooser = page.waitForEvent('filechooser')
  await gallery.locator('.aiws-photo-upload .is-primary').first().click()
  const capture = await chooser
  expect(capture.isMultiple()).toBe(false)
  expect(await capture.element().getAttribute('capture')).toBe('environment')
  await capture.setFiles(photo('capture.png'))
  await expect.poll(async () => (await api.rpc(token, 'dir.list', { workspace_id: ws, entity_id: 'photos' })).members['capture.png']?.added_by).toBe('alice')
  await expect(page.getByTestId('quick-form')).toHaveCount(0)
  expect((await api.table(token, ws, { source_id: 'entries' })).rows).toHaveLength(0)
})
