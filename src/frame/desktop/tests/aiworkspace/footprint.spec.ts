import type { MessageHubMockStore } from '../../src/app/messagehub/mock/store'
import { generateKeyPairSync, sign } from 'node:crypto'
import { footprintFields, importFootprint, ndn, placeFields, recordRef, readPersonalFootprints, standardTableOp } from 'buckyos'
import { itemStyles, tableAppearance } from '../../src/app/aiworkspace/ui/table/appearance'
import { expect, openWorkspace, openWorkspacePage, test, workspaceOrigin } from './fixtures'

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
  // Navigation replaces the page. Wait until the timeline preference has reached the server.
  await expect.poll(async () => (await api.rpc(token, 'ws.get_user_state', { workspace_id: ws.workspace_id })).entries['block:timeline/table']?.layout?.desktop).toBe('cards')
  await page.goto(arrivalUrl)
  await expect(form.getByTestId('footprint-place')).toHaveValue('樱花公园')
  await expect(form.locator('select').first()).toHaveValue('arrive')
  page.once('dialog', dialog => dialog.accept())
  await form.getByRole('button', { name: '撤回这条足迹？' }).click()
  await expect(form).toBeHidden()
  await expect(timeline.getByTestId('aiws-table-card')).toHaveCount(1)
  await expect(timeline).not.toContainText('停留')
})

function signedVisit(source: string) {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const actor = 'did:dev:' + publicKey.export({ format: 'jwk' }).x
  const origin = { url: 'https://travel.example/trips/42?day=2#visit-7' }
  const [object, id] = ndn.footprintObjectFromJsonChecked({ v: 1, actor, origin, visit_id: 'a'.repeat(32), kind: 'checkin', occurred_at_ms: 1, place: { name: 'Kyoto' } })
  const encode = (data: unknown) => Buffer.from(JSON.stringify(data)).toString('base64url')
  const text = encode({ alg: 'EdDSA', kid: actor + '#key' }) + '.' + encode(object)
  const jwt = text + '.' + sign(null, Buffer.from(text), privateKey).toString('base64url')
  const op = importFootprint(source, object, id.toString(), { jwt })
  return { actor, origin, id, text, op }
}

test('a footprint import must verify the signed claims against the actor and the hash', async ({ api }) => {
  const token = 'tok-foot'
  const ws = await api.sample(token, 'Import ' + Date.now())
  const source = 'visits'
  const made = await api.commit(token, ws, [standardTableOp('footprint', { entity_id: source, parent_id: 'surface-main-content', order_key: 'u' })])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const { actor, origin, id, text, op } = signedVisit(source)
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

test('activity visits keep distinct drafts, snapshot a place and share uploaded photos only on request', async ({ api, page }) => {
  const token = 'tok-foot'
  const ws = await api.rpc(token, 'ws.create', { title: 'Visits ' + Date.now() })
  const ref = (entity_id: string) => ({ entity_id })
  const point = (suffix: string) => ({ editor: 'map-point', fields: { lat: suffix + 'lat', lon: suffix + 'lon' } })
  const bindings = { footprints: ref('visits'), places: ref('venues'), stamps: ref('seals'), photos: ref('album') }
  const config = { layout: 'cards', card: { mode: 'summary', title: 'title', place: 'place' },
    item_fields: { checkin: true, mine: true, place: 'place', origin: 'from', destination: 'to', stamp: 'badge' } }
  const place = recordRef('venues', 'park')
  const made = await api.commit(token, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Activities', content_folder_id: 'page-content' } },
    ...['seals', 'album'].map((entity_id, i) => ({ op: 'entity.create', entity_id, type_id: 'buckyos.dir', name: entity_id, parent_id: 'data', order_key: i ? 'q' : 'r', payload: { members: {}, meta: { footprint_stamps: i === 0 } } })),
    { ...standardTableOp('place', { entity_id: 'venues', parent_id: 'data', order_key: 's' }), payload: {
      title_field_id: 'title', fields: [...placeFields(), { field_id: 'badge', name: 'Seal', type: 'text', nullable: true },
        ...['end_lat','end_lon'].map(field_id => ({ field_id, name: field_id, type: 'number', nullable: true }))],
      config: { form: 'address', layout: 'cards', forms: [{ id: 'address', fields: ['title', point(''), point('end_')],
        stamp: { directory: ref('seals'), field: 'badge', prompt: '{{title}} / {{category}} / {{features}}' } }] } } },
    { op: 'table.insert_records', source_id: 'venues', records: [
      { record_id: 'park', values: { title: '公园', category: 'sight', lat: 0, lon: 0, address: '东大街' } },
      { record_id: 'lunch', values: { title: '餐厅', category: 'food' } },
    ] },
    { op: 'entity.create', entity_id: 'events', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 't', name: 'Activities',
      payload: { title_field_id: 'title', config: { form: 'event', forms: [{ id: 'event', fields: ['title', 'place'], prefill_title_from: 'place' }] }, fields: [
        { field_id: 'title', type: 'text', name: '标题', required: true },
        ...['place', 'from', 'to'].map(field_id => ({ field_id, name: field_id, type: 'object_ref', ref_purpose: 'record', ref_table: 'venues', nullable: true })),
      ] } },
    { op: 'table.insert_records', source_id: 'events', records: [
      { record_id: 'first', values: { place, title: '到达' } }, { record_id: 'second', values: { place, title: '再次到访' } },
      { record_id: 'transfer', values: { title: '午饭路上', from: place, to: recordRef('venues', 'lunch') } },
    ] },
    { ...standardTableOp('footprint', { entity_id: 'visits', parent_id: 'data', order_key: 'u' }), payload: { title_field_id: 'title', fields: footprintFields('zh', { item: 'events', place: 'venues' }) } },
    ...['venues', 'events'].map((source, i) => ({ op: 'entity.create', entity_id: 'view-' + source, parent_id: 'page', order_key: i ? 'e' : 'a', type_id: 'buckyos.cell',
      payload: { view: { type: 'table' }, source_ref: ref(source), ...(i ? { bindings, config } : {}) } })),
    { op: 'entity.set_props', entity_id: 'root', key: 'config', props: { theme: { note_looks: { 'buckyos.place@1': 'guide' }, styles: {
      guide: { for: 'note', title: '位置便签', background: '#fff6d8', color: '#3a3000' },
    } } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspacePage(page, token, ws.workspace_id, 'page')
  await page.getByTestId('aiws-status-row').getByRole('button', { name: '与 Agent 对话' }).click()
  await expect(page.getByTestId('aiws-jarvis-conversation')).toBeVisible()
  const agentSession = await page.getByTestId('aiws-jarvis').getAttribute('data-session')
  await page.getByTestId('aiws-jarvis-close').click()
  const png = (name: string) => ({ name, mimeType: 'image/png', buffer: Buffer.concat([
    Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=', 'base64'), Buffer.from(name),
  ]) })
  const card = (id: string) => page.locator('[data-testid="aiws-table-card"][data-record-id="' + id + '"]')
  const detail = page.getByTestId('aiws-table-record-panel')
  await page.getByTestId('aiws-table-menu-view-events').click()
  await page.getByTestId('aiws-ctl-menu-table-add').click()
  const title = detail.getByLabel('新记录 标题')
  await detail.getByTestId('aiws-field-record').click()
  await page.getByTestId('aiws-record-option').filter({ hasText: '公园' }).click()
  await expect(title).toHaveValue('公园')
  await title.fill('北门集合')
  await detail.getByTestId('aiws-field-record').click()
  await page.getByTestId('aiws-record-option').filter({ hasText: '餐厅' }).click()
  await expect(title).toHaveValue('北门集合')
  await detail.getByTestId('aiws-table-record-close').click()
  await card('park').click()
  await expect(detail).toContainText('位置便签')
  await detail.locator('.aiws-record-discussions > .aiws-link').click()
  const draft = page.locator('.aiws-annotation-draft')
  await expect(draft.locator('select')).toHaveValue('guide')
  await draft.locator('select').selectOption('sticky')
  await draft.locator('select').selectOption('guide')
  await draft.locator('textarea').fill('从北门出发，沿园路向南。')
  await draft.getByTestId('aiws-annotation-save').click()
  await expect(detail.locator('[data-look=guide]')).toContainText('从北门出发')
  const exit = detail.getByTestId('aiws-record-point-end_lat')
  await exit.getByTestId('aiws-record-point-end_lat-lat').fill('1')
  await exit.getByTestId('aiws-record-point-save').click()
  await expect(exit.getByRole('alert')).toBeVisible()
  await exit.getByTestId('aiws-record-point-end_lat-lon').fill('0')
  await exit.getByTestId('aiws-record-point-save').click()
  await expect(exit.getByTestId('aiws-record-point-save')).toHaveCount(0)
  const seal = page.getByTestId('aiws-stamp')
  await seal.locator('summary').click()
  await seal.getByLabel('地点特征').fill('海棠')
  await expect(seal.getByLabel('生图提示词')).toHaveValue('公园 / sight / 海棠')
  await seal.getByLabel('生图提示词').fill('一树海棠')
  // Only the development host exposes the mock. Never send a request to a live Agent.
  if (await page.evaluate(() => '__messageHubMock' in window)) {
    await seal.getByRole('button', { name: '发送给我的 Agent 生成' }).click()
    await seal.getByLabel('Agent 返回的图片对象 ID').fill('unusable')
    await seal.getByRole('button', { name: '预览', exact: true }).click()
    await expect(seal.getByRole('alert')).toBeVisible()
    const { object_id } = await api.uploadAsset(token, ws.workspace_id, png('candidate.png').buffer)
    const sent = await page.evaluate(async ({ session, file }) => {
      const hub = (window as unknown as { __messageHubMock: MessageHubMockStore }).__messageHubMock
      const self = 'did:buckyos:user:self'
      const reader = hub.reader({ ownerDid: self, viewerDid: self, mode: 'self' }, session)
      const request = reader.timeline?.findLast(m => m.from === self)?.content.content
      const tag = request?.match(/[a-f0-9]{8}-[a-f0-9-]{27}/)?.[0]
      if (!tag) throw Error('Missing request tag')
      await hub.injectMessage(self, session, {
        from: 'did:buckyos:agent:codeassistant', to: [self], kind: 'chat', created_at_ms: hub.now(), ui_message_id: 'candidate',
        content: { format: 'text/plain', content: tag, refs: [{ role: 'input', label: 'candidate.png', target: { type: 'data_obj', obj_id: file } }] },
      })
      return request
    }, { session: agentSession!, file: object_id })
    expect(sent).toContain('gen_image')
    expect(sent).toContain('一树海棠')
    await seal.getByRole('button', { name: '预览 1' }).click()
  } else await seal.locator('input[type=file]').setInputFiles(png('seal.png'))
  await seal.getByTestId('aiws-stamp-choose').click()
  const library = async () => (await api.rpc(token, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'seals' })).members
  await expect.poll(async () => Object.keys(await library())).toHaveLength(1)
  const stamp = (await library())[Object.keys(await library())[0]].object_id
  await detail.getByTestId('aiws-table-record-close').click()
  const panel = page.getByTestId('aiws-visit-panel')
  const checkin = async (id: string) => card(id).getByTestId('aiws-card-checkin').click()
  const close = async () => panel.getByRole('button', { name: '关闭', exact: true }).click()
  await checkin('transfer')
  await panel.getByRole('button', { name: '终点 · 餐厅' }).click()
  await expect(panel.getByTestId('footprint-place')).toHaveValue('餐厅')
  await close()
  await checkin('first')
  await panel.getByTestId('footprint-place').fill('第一场的草稿')
  await close()
  await checkin('second')
  await expect(panel.getByTestId('footprint-place')).toHaveValue('公园')
  await expect(panel.getByLabel('行程').last()).toHaveValue('second')
  await panel.locator('input[type=file][multiple]').setInputFiles([png('a.png'), png('b.png')])
  await panel.getByTestId('footprint-share').check()
  let uploaded = 0
  await page.route('**/kapi/aiworkspace', async route => {
    const req = route.request()
    if (req.method() === 'POST' && req.postDataJSON().method === 'asset.import_object' && ++uploaded === 2) return route.abort('connectionreset')
    return route.continue()
  })
  await panel.getByTestId('footprint-save').click()
  await expect(panel.getByRole('alert')).toBeVisible()
  await close()
  await checkin('second')
  await expect(panel.getByTestId('footprint-share')).toBeChecked()
  await panel.getByTestId('footprint-save').click()
  await expect(panel).toBeHidden()
  expect(uploaded).toBe(3)
  const { rows } = await api.table(token, ws.workspace_id, { source_id: 'visits' })
  expect(rows).toHaveLength(1)
  const values = rows[0].values
  expect(values).toMatchObject({ actor: 'did:bns:foot', attribution: 'self', place_name: '公园', item: recordRef('events', 'second'), place, stamp })
  expect(values.attachments).toHaveLength(2)
  const { members } = await api.rpc(token, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'album' })
  expect(Object.keys(members)).toHaveLength(2)
  for (const name in members) {
    expect(values.attachments).toContain(members[name].object_id)
    expect(members[name].link).toMatchObject({
      item: { entity_id: 'events', selector: { record_id: 'second' } },
      place: { entity_id: 'venues', selector: { record_id: 'park' } },
    })
  }
  // A verified visit imported by this principal on behalf of a different DID belongs to that person.
  expect((await api.commit(token, ws, [signedVisit('visits').op])).status).toBe('accepted')
  await page.getByTestId('aiws-foot-mine').click()
  await expect(panel.locator('article')).toHaveCount(1)
  await expect(panel.locator('article')).toContainText('再次到访')
  await expect(panel.locator('article img')).toHaveCount(2)
  await close()
  await checkin('first')
  await expect(panel.getByTestId('footprint-place')).toHaveValue('第一场的草稿')
  await close()
  await card('park').click()
  await seal.locator('summary').click()
  await seal.locator('input[type=file]').setInputFiles(png('replacement.png'))
  await seal.getByTestId('aiws-stamp-choose').click()
  await expect.poll(async () => Object.keys(await library())).toHaveLength(2)
  const stored = await api.table(token, ws.workspace_id, { source_id: 'visits' })
  expect(stored.rows).toHaveLength(2)
  expect(stored.rows.map((row: { values: unknown }) => row.values)).toContainEqual(values)
})
