import { generateKeyPairSync, sign } from 'node:crypto'
import { footprintFields, importFootprint, ndn, readPersonalFootprints, standardTableOp } from 'buckyos'
import { itemStyles, tableAppearance } from '../../src/app/aiworkspace/ui/table/appearance'
import { expect, openWorkspace, test, workspaceOrigin } from './fixtures'

test('footprints share one table across two layouts and pair only visible visits', async ({ page, api }) => {
  const token = 'tok-foot'
  const ws = await api.sample(token, 'Footprints ' + Date.now())
  const made = await api.commit(token, ws, [
    standardTableOp('footprint', { entity_id: 'visits', parent_id: 'surface-main-content', order_key: 'u' }),
    ...['passport', 'timeline'].map((name, i) => ({
      op: 'entity.create', entity_id: name, parent_id: 'surface-main', order_key: i ? 'v' : 'u', type_id: 'buckyos.cell',
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'visits' }, config: { layout: 'cards', item_style: 'footprint.' + name } },
    })),
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspace(page, token, ws.workspace_id)
  const passport = page.getByTestId('aiws-table-passport')
  const timeline = page.getByTestId('aiws-table-timeline')
  const form = page.getByTestId('aiws-table-record-panel')
  const time = form.locator('input[type=datetime-local]')
  const save = form.getByTestId('footprint-save')
  await expect(passport).toHaveAttribute('data-layout', 'cards')
  await page.getByTestId('aiws-add-footprint').first().click()
  await form.locator('select').first().selectOption('arrive')
  await form.getByTestId('footprint-place').fill('樱花园')
  await time.fill('2026-04-01T09:40')
  await form.locator('input[type=file]').first().setInputFiles({
    name: 'stamp.png', mimeType: 'image/png',
    buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=', 'base64'),
  })
  await form.getByTestId('footprint-place').press('Escape')
  await expect(form).toBeHidden()
  await page.getByTestId('aiws-add-footprint').first().click()
  await expect(form.getByTestId('footprint-place')).toHaveValue('樱花园')
  await expect(form).toContainText('stamp.png')
  await save.click()
  await expect(form).toBeHidden()
  await expect(passport.locator('[data-style="footprint.passport"]')).toContainText('樱花园')
  await expect(passport.locator('.aiws-foot-stamp img')).toBeVisible()
  await passport.getByTestId('aiws-table-card').click()
  await form.getByRole('button', { name: '离开', exact: true }).click()
  await time.fill('2026-04-01T11:25')
  await save.click()
  await expect(form).toBeHidden()
  await expect(timeline.locator('[data-style="footprint.timeline"]')).toHaveCount(2)
  await expect(timeline).toContainText('停留 1 小时 45 分')
  await page.getByTestId('aiws-table-toggle-layout').filter({ visible: true }).last().click()
  await expect(timeline).toHaveAttribute('data-layout', 'grid')
  await expect(passport).toHaveAttribute('data-layout', 'cards')
  const { rows } = await api.table(token, ws.workspace_id, { source_id: 'visits' })
  expect(rows).toHaveLength(2)
  expect(rows[0].values.visit_id).toBe(rows[1].values.visit_id)
  expect(rows[0].values.added_by).toBe('foot')
  let arrivalUrl = ''
  for (const { record_id, values } of rows) {
    const { content } = await api.rpc(token, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'visits', selector: { kind: 'table_record', record_id } })
    const origin = content.meta.footprint_id.origin
    expect(origin).toMatchObject({ app_id: 'aiworkspace', workspace_id: ws.workspace_id, source_id: 'visits', record_id })
    const url = new URL(origin.url)
    expect(url.origin).toBe(workspaceOrigin(ws.workspace_id))
    expect(Object.fromEntries(url.searchParams)).toEqual({ id: 'surface-main', block: 'passport', record: record_id })
    if (values.kind === 'arrive') arrivalUrl = origin.url
  }
  const scope = { workspace_id: ws.workspace_id, source_id: 'visits' }
  const personal = await readPersonalFootprints({ call: (method, params) => api.rpc(token, method, params) }, [scope, scope])
  expect(personal).toHaveLength(2)
  await passport.getByTestId('aiws-table-card').first().click()
  await form.getByTestId('footprint-place').fill('  樱花公园  ')
  page.once('dialog', dialog => dialog.accept())
  await save.click()
  await expect(form).toBeHidden()
  await expect(passport.getByTestId('aiws-table-card').filter({ hasText: '樱花公园' })).toHaveCount(2)
  await page.getByTestId('aiws-table-toggle-layout').filter({ visible: true }).last().click()
  await expect(timeline).toContainText('停留 1 小时 45 分')
  await page.goto(arrivalUrl)
  await expect(form.getByTestId('footprint-place')).toHaveValue('樱花公园')
  await expect(form.locator('select').first()).toHaveValue('arrive')
  page.once('dialog', dialog => dialog.accept())
  await form.getByRole('button', { name: '撤回这条足迹？' }).click()
  await expect(form).toBeHidden()
  await expect(timeline.getByTestId('aiws-table-card')).toHaveCount(1)
  await expect(timeline).not.toContainText('停留')
})

test('a footprint import must verify the signed claims against the actor and the hash', async ({ api }) => {
  const token = 'tok-foot'
  const ws = await api.sample(token, 'Import ' + Date.now())
  const source = 'visits'
  const made = await api.commit(token, ws, [standardTableOp('footprint', { entity_id: source, parent_id: 'surface-main-content', order_key: 'u' })])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const actor = 'did:dev:' + publicKey.export({ format: 'jwk' }).x
  const origin = { url: 'https://travel.example/trips/42?day=2#visit-7' }
  const [object, id] = ndn.footprintObjectFromJsonChecked({ v: 1, actor, origin, visit_id: 'a'.repeat(32), kind: 'checkin', occurred_at_ms: 1, place: { name: 'Kyoto' } })
  const encode = (data: unknown) => Buffer.from(JSON.stringify(data)).toString('base64url')
  const text = encode({ alg: 'EdDSA', kid: actor + '#key' }) + '.' + encode(object)
  const jwt = text + '.' + sign(null, Buffer.from(text), privateKey).toString('base64url')
  const op = importFootprint(source, object, id.toString(), { jwt })
  expect((await api.commit(token, ws, [{ ...op, jwt: text + '.' + 'A'.repeat(86) }])).status).toBe('rejected')
  const saved = await api.commit(token, ws, [op])
  expect(saved.status, JSON.stringify(saved)).toBe('accepted')
  const { rows } = await api.table(token, ws.workspace_id, { source_id: source })
  expect(rows[0].values).toMatchObject({ actor, added_by: 'foot', attribution: 'signed', footprint_id: id.toString() })
  const { content } = await api.rpc(token, 'doc.read', { workspace_id: ws.workspace_id, entity_id: source, selector: { kind: 'table_record', record_id: rows[0].record_id } })
  expect(content.meta.footprint_id.origin).toEqual(origin)
})

test('item styles need a compatible visible schema and never override tree layout', () => {
  const columns = footprintFields().map(field => ({ field }))
  const schema = 'buckyos.footprint@1'
  expect(itemStyles(schema, columns, false).map(s => s.id)).toEqual(['footprint.passport', 'footprint.timeline'])
  expect(itemStyles(schema, columns, true)).toEqual([])
  expect(itemStyles(null, columns, false)).toEqual([])
  expect(itemStyles('buckyos.footprint@2', columns, false)).toEqual([])
  expect(itemStyles(schema, columns.filter(c => c.field.field_id !== 'actor'), false)).toEqual([])
  expect(itemStyles(schema, columns.filter(c => c.field.field_id !== 'stamp'), false)).toHaveLength(2)
  expect(itemStyles('buckyos.place@1', columns, false).map(s => s.id)).toEqual(['place.compact'])
  expect(tableAppearance({ layout: 'grid', item_style: 'future' })).toMatchObject({ layout: 'grid', itemStyle: 'future' })
  expect(tableAppearance({ layout: 'unknown' }).layout).toBeUndefined()
})
