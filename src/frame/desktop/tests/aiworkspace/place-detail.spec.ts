import { standardTableOp } from 'buckyos'
import { expect, openWorkspacePage, test, workspacePage } from './fixtures'

const owner = 'tok-alice'
const reader = 'tok-bob'

test('an inspection map uses a trusted desktop presenter, isolates records and falls back on timeout and revocation', async ({ page, api }) => {
  const { control } = await api.rpc(owner, 'control.describe', { kind: 'map' })
  expect(control.contract.version).toBeGreaterThanOrEqual(9)
  expect(control.contract.config_schema.properties.place_detail.type).toBe('object')
  expect(control.contract.bindings.photos.accepts).toContain('buckyos.dir')
  const ws = await api.freeCanvas(owner, '巡检地图')
  const built = await api.build(owner, ws.workspace_id, {
    'component.json': {
      manifest_version: 7, ident: { author_did: 'did:bns:alice', name: 'inspection' }, kind: 'html', host_api: 8,
      title: '巡检', allow_no_source: true, bindings: { sites: { accepts: ['buckyos.table-source'], required: true } },
      default_size: { w: 280, h: 120 }, entry: { html: 'view.html', js: 'behavior.js' },
    },
    'view.html': '<output></output>',
    'behavior.js': `
      const output = document.querySelector('output')
      let reports = 0
      async function describe({ place, canCommit }) {
        output.dataset.commit = String(canCommit)
        const id = place.selector.record_id
        output.dataset.request = place.entity_id + '/' + id
        if (id === 'timeout') return new Promise(() => {})
        if (id === 'late') {
          await new Promise(resolve => { window.finish = resolve })
          output.dataset.done = 'yes'
          return { titleLines: ['迟到的详情'] }
        }
        const row = (await aiws.input('sites').records()).find(row => row.record_id === id)
        return {
          titleLines: ['负责人 · ' + row.values.ext.owner],
          actions: [
            { id: 'report', icon: 'clipboard', label: '上报', targets: [{ label: row.values.title, record: place }] },
            { id: 'unlisted', icon: 'check', label: '未声明' },
            { id: 'spoof', icon: 'send', label: '跨表', targets: [{ label: '错误地点', record: { ...place, entity_id: 'other-sites' } }] }
          ],
          tabs: [{ id: 'log', title: '巡检记录', rows: [{ title: row.values.ext.job, time: '09:00' }] }],
          html: '<iframe id="injected"></iframe>'
        }
      }
      async function start() {
        await aiws.placeDetail('site-map', describe, ({ place, action, target }) => {
          output.textContent = [++reports, action, place.entity_id, target.selector.record_id].join('/')
        })
        const denied = await Promise.all(['foreign-map', 'inspector'].map(id =>
          aiws.placeDetail(id, describe).then(() => false, () => true)))
        output.textContent = denied.join('/')
        aiws.ready()
      }
      start()
    `,
  })
  const ref = (entity_id: string) => ({ entity_id })
  const bindings = { places: [ref('sites'), ref('other-sites')] }
  const config = { place_detail: { presenter: ref('inspector'), actions: ['report', 'spoof'] } }
  const map = { kind: 'map', layout: { mode: 'data' }, title: '巡检', bindings, config }
  const site = (record_id: string, title: string) => ({ record_id, values: {
    title, lat: 34, lon: 135, note: '设备编号 ' + record_id, ext: { owner: '陈工', job: '例行检查' },
  } })
  const result = await api.rpc(owner, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch, protocol_version: '1.3', idempotency_key: 'inspection', operations: [
    { op: 'entity.create', entity_id: 'other-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'b', payload: { kind: 'folder', system: 'surface_content', surface_id: 'other', title: 'Other' } },
    { op: 'entity.create', entity_id: 'other', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'b', payload: { kind: 'surface', layout: { mode: 'free' }, title: 'Other', content_folder_id: 'other-content' } },
    { ...standardTableOp('place', { entity_id: 'sites', parent_id: 'data', order_key: 'a' }), name: 'Sites' },
    { ...standardTableOp('place', { entity_id: 'other-sites', parent_id: 'data', order_key: 'b' }), name: 'Other sites' },
    { op: 'table.insert_records', source_id: 'sites', records: [site('gate', '北门'), site('late', '南门'), site('timeout', '东门')] },
    { op: 'table.insert_records', source_id: 'other-sites', records: [site('gate', '西门')] },
    { op: 'entity.create', entity_id: 'site-map', type_id: 'buckyos.container', parent_id: 'free', order_key: 'a', placement: { x: 20, y: 20, w: 800, h: 560 }, payload: map },
    { op: 'entity.create', entity_id: 'foreign-map', type_id: 'buckyos.container', parent_id: 'other', order_key: 'a', placement: { x: 20, y: 20, w: 800, h: 560 }, payload: map },
    { op: 'entity.create', entity_id: 'inspector', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 840, y: 20, w: 280, h: 120 },
      payload: { view: { type: 'html' }, def_ref: ref(built.def_entity_id), bindings: { sites: ref('sites') } } },
    { op: 'entity.set_keys', entity_id: 'free', keys: [{ key: 'config', value: { interactive: true }, expect: { rev: 0 } }] },
  ] })
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  const share = (rule: object) => api.rpc(owner, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', ...rule }] })
  await share({ resource: '/', allow: ['read'] })
  await api.rpc(reader, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'canvas:mode': 'view' } })
  await page.route('https://tile.openstreetmap.org/**', route => route.fulfill({ status: 204 }))
  await openWorkspacePage(page, reader, ws.workspace_id, 'free')
  const output = page.frameLocator('.aiws-html-frame').locator('output')
  await expect(output).toHaveText('true/true')
  const head = await api.headSeq(owner, ws.workspace_id)
  await page.locator('[data-proj^="site-map~num~"]').last().click({ timeout: 8000 })
  const detail = page.getByTestId('aiws-map-detail')
  const choose = (id: string) => detail.getByTestId('aiws-map-place-' + id).click()
  await choose('sites/gate')
  await expect(detail).toContainText('负责人 · 陈工')
  await expect(output).toHaveAttribute('data-commit', 'false')
  await expect(detail.getByTestId('aiws-map-action-unlisted')).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-action-spoof')).toHaveCount(0)
  await expect(detail.locator('#injected')).toHaveCount(0)
  const report = detail.getByRole('button', { name: '上报' })
  await report.evaluate(button => (button as HTMLButtonElement).click())
  await report.press('Enter')
  await expect(output).toHaveText('1/report/sites/gate')
  await page.getByTestId('aiws-panel-expand').click()
  await expect(detail.getByTestId('aiws-map-tab-edit')).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-tab-style')).toHaveCount(0)
  const log = detail.getByRole('tab', { name: '巡检记录' })
  await log.click()
  await expect(detail.getByRole('tabpanel')).toContainText('例行检查')
  await choose('sites/late')
  await expect(output).toHaveAttribute('data-request', 'sites/late')
  await choose('other-sites/gate')
  await output.evaluate(() => (window as unknown as { finish: () => void }).finish())
  await expect(output).toHaveAttribute('data-done', 'yes')
  await expect(output).toHaveAttribute('data-request', 'sites/late')
  await expect(detail).not.toContainText('迟到的详情')
  await expect(detail).not.toContainText('陈工')
  await expect(report).toHaveCount(0)
  await choose('sites/timeout')
  await expect(detail.getByTestId('aiws-map-overview')).toContainText('设备编号 timeout')
  await expect(detail.getByRole('tabpanel').getByRole('status')).toContainText('暂')
  await choose('sites/gate')
  await expect(report).toBeVisible()
  await expect(output).toHaveText('1/report/sites/gate')
  expect(await api.headSeq(owner, ws.workspace_id)).toBe(head)
  const gate = (await api.table(owner, ws.workspace_id, { source_id: 'sites' })).rows.find(row => row.record_id === 'gate')!
  const update = await api.commit(owner, ws, [{ op: 'table.set_values', source_id: 'sites', values: [
    { record_id: 'gate', field_id: 'ext', value: { owner: '周工', job: '复核' }, expect: { rev: gate.revs.ext } },
  ] }])
  expect(update.status).toBe('accepted')
  await expect(detail).toContainText('负责人 · 周工')
  const standalone = (surface: string, map: string) =>
    page.goto(workspacePage(ws.workspace_id, surface) + '&page=control&block=' + map + '&record=gate&occ=place%3Asites')
  await standalone('other', 'foreign-map')
  await expect(detail).toHaveAttribute('data-record-id', 'gate')
  await expect(output).toHaveCount(0)
  await standalone('free', 'site-map')
  await expect(page.getByTestId('aiws-control-page-site-map')).toBeVisible()
  await expect(detail).toContainText('负责人 · 周工')
  await expect(output).toHaveAttribute('data-commit', 'false')
  await expect(report).toBeVisible()
  await share({ resource: 'inspector', deny: ['read'] })
  await expect(output).toHaveCount(0)
  await expect(report).toHaveCount(0)
  await expect(log).toHaveCount(0)
  await expect(detail).not.toContainText('负责人')
})
