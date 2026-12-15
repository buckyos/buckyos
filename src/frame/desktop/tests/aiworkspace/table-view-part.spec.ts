/* A table's view part (Table 内核与扩展 TODO P0.1, P0.2, P0.5): columns a table computes from the tables it is bound
 * to, a table whose rows are a query's result (read-only: its record reference leads to the record a row was made
 * from), and the same reads on both ends — the service's SQLite and the replica's own, which also reads this device's
 * unsaved changes, offline. */

import type { Page } from '@playwright/test'
import { openWorkspace } from './fixtures'
import { expect, prepareOffline, test, type Api } from './offline-fixtures'

const ALICE = 'tok-alice'

type Json = any // eslint-disable-line @typescript-eslint/no-explicit-any

const placeRef = (id: string) => ({ entity_id: 'places', selector: { kind: 'table_record', record_id: id } })
const insert = (table: string, rows: Record<string, Json>) => ({ op: 'table.insert_records', source_id: table, records: Object.entries(rows).map(([record_id, values]) => ({ record_id, values })) })

/** Places, the stops of a plan (with the address and the kind of each stop's place computed), and the visits per place. */
async function trip(api: Api, title: string) {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const table = (id: string, name: string, payload: Json) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'data', order_key: id, name, payload })
  const made = await api.commit(ALICE, ws, [
    table('places', '地点', { title_field_id: 'title', fields: [
      { field_id: 'title', name: '名称', type: 'text' },
      { field_id: 'address', name: '地址', type: 'text', nullable: true },
      { field_id: 'category', name: '分类', type: 'select', options: [{ option_id: 'food', label: '餐饮' }, { option_id: 'sight', label: '景点' }] }] }),
    table('plan', '行程', { title_field_id: 'title',
      fields: [
        { field_id: 'title', name: '标题', type: 'text' },
        { field_id: 'place', name: '地点', type: 'object_ref', ref_purpose: 'record', ref_table: 'places', nullable: true },
        { field_id: 'day', name: '第几天', type: 'number' },
        { field_id: 'place_address', name: '地点地址', type: 'text', nullable: true },
        { field_id: 'place_kind', name: '地点分类', type: 'select', options: [], nullable: true }],
      view: {
        tables: { places: { entity_id: 'places' } },
        columns: {
          place_address: '(SELECT l.address FROM places AS l WHERE l._id = self.place)',
          place_kind: '(SELECT l."category#raw" FROM places AS l WHERE l._id = self.place)' },
        options: { place_kind: { table: 'places', field_id: 'category' } } } }),
    table('visits', '到访次数', { data_mode: 'view',
      fields: [
        { field_id: 'place', name: '地点', type: 'object_ref', ref_purpose: 'record', ref_table: 'places' },
        { field_id: 'visits', name: '次数', type: 'number' }],
      view: { tables: { stops: { entity_id: 'plan' } }, row_key: ['place'],
        sql: 'SELECT min("place#raw") AS place, COUNT(*) AS visits FROM stops WHERE stops.place IS NOT NULL GROUP BY stops.place' } }),
    insert('places', { east: { title: '东山', address: '京都市东山区', category: 'sight' }, ramen: { title: '拉面店', category: 'food' }, lake: { title: '琵琶湖', address: '滋贺县', category: 'sight' } }),
    insert('plan', {
      p1: { title: '上午东山', place: placeRef('east'), day: 2 }, p2: { title: '午饭', place: placeRef('ramen'), day: 2 }, p3: { title: '傍晚东山', place: placeRef('east'), day: 4 },
      p4: { title: '自由活动', day: 3 }, p5: { title: '游湖', place: placeRef('lake'), day: 5 } }),
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}

/** The reads every check asks both ends for. */
const QUERIES: Json[] = [
  { source_id: 'plan', sorts: [{ field_id: 'day', direction: 'asc' }] },
  { source_id: 'plan', sorts: [{ field_id: 'place_address', direction: 'desc' }, { field_id: 'title', direction: 'asc' }] },
  { source_id: 'plan', filter: { op: 'cmp', field_id: 'place_kind', operator: 'eq', value: 'sight' }, sorts: [{ field_id: 'day', direction: 'desc' }] },
  { source_id: 'plan', filter: { op: 'cmp', field_id: 'place_address', operator: 'contains', value: '京都' } },
  { source_id: 'plan', group: 'place_kind', sorts: [{ field_id: 'title', direction: 'asc' }] },
  { source_id: 'visits', sorts: [{ field_id: 'visits', direction: 'desc' }] },
  { source_id: 'places', sorts: [{ field_id: 'title', direction: 'asc' }] },
]

const shape = (page: Json) => ({ total: page.total, groups: page.groups ?? null, rows: page.rows.map((row: Json) => [row.record_id, row.values]) })
const local = (page: Page, params: Json) => page.evaluate((p) => window.__aiwsTestHooks!.tables!.query(p), params) as Promise<Json>
const localSql = (page: Page, params: Json) => page.evaluate((p) => window.__aiwsTestHooks!.tables!.sql(p).then((result) => ({ result }), (error) => ({ error: { code: error.code, subCode: error.subCode, message: String(error.message) } })), params) as Promise<Json>

async function openTable(page: Page, id: string) {
  if (await page.getByTestId('aiws-top-sources').isVisible()) await page.getByTestId('aiws-top-sources').click()
  await page.getByTestId(`aiws-tree-${id}`).click()
}

async function edit(page: Page, record: string, field: string, label: string, value: string) {
  await page.getByTestId(`aiws-cell-${record}-${field}`).getByRole('button').first().click()
  await page.getByLabel(`${label} ${record}`, { exact: true }).fill(value)
  await page.getByLabel(`${label} ${record}`, { exact: true }).press('Enter')
}

test('TVP-1 a computed column follows the table it reads and is not edited; a query table is read-only and leads to the original record', async ({ page, api }) => {
  const ws = await trip(api, `tvp-1 ${Date.now()}`)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await openTable(page, 'plan')
  const address = page.getByTestId('aiws-cell-p1-place_address')
  await expect(address).toContainText('京都市东山区')
  await expect(address).toHaveAttribute('data-editable', 'false')
  await expect(page.getByTestId('aiws-cell-p1-place_kind')).toContainText('景点')
  await expect(page.getByTestId('aiws-cell-p1-title')).toHaveAttribute('data-editable', 'true')
  await expect(page.getByTestId('aiws-cell-p4-place_address')).not.toContainText('京都')

  // the place moves: the stop's computed address follows, with nothing written to the plan
  const before = (await api.read(ALICE, ws.workspace_id, 'plan')).content_rev
  const cell = await api.cell(ALICE, ws.workspace_id, 'places', 'east', 'address')
  await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'places', values: [{ record_id: 'east', field_id: 'address', value: '京都市东山区清水', expect: { rev: cell.rev } }] }])
  await expect(address).toContainText('京都市东山区清水')
  await expect(page.getByTestId('aiws-cell-p3-place_address')).toContainText('京都市东山区清水')
  expect((await api.read(ALICE, ws.workspace_id, 'plan')).content_rev).toBe(before)
  // a computed column takes no value
  const refused = await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'plan', values: [{ record_id: 'p1', field_id: 'place_address', value: '别处' }] }])
  expect(refused.status, JSON.stringify(refused)).toBe('rejected')

  // the visits per place: a query's result
  await openTable(page, 'visits')
  await expect(page.locator('[data-testid^="aiws-table-readonly-"]')).toBeVisible()
  const visits = await local(page, { source_id: 'visits', sorts: [{ field_id: 'visits', direction: 'desc' }] })
  expect(visits.rows.map((row: Json) => row.values.visits)).toEqual([2, 1, 1])
  const top = visits.rows[0].record_id as string
  await expect(page.getByTestId(`aiws-cell-${top}-visits`)).toHaveAttribute('data-editable', 'false')
  const refusedRow = await api.commit(ALICE, ws, [insert('visits', { x: { visits: 9 } })])
  expect(refusedRow.status, JSON.stringify(refusedRow)).toBe('rejected')
  await page.getByTestId(`aiws-cell-${top}-visits`).hover()
  await page.getByTestId(`aiws-row-handle-${top}`).click()
  await page.getByTestId(`aiws-row-menu-${top}`).click()
  await page.getByTestId('aiws-ctl-menu-open-record').click()
  await page.getByTestId('aiws-record-original').click()
  await expect(page.getByTestId('aiws-record-form-east')).toBeVisible()
})

test('TVP-2 the replica answers the same reads as the service, and offline it reads this device\'s unsaved changes', async ({ page, api, net }) => {
  test.setTimeout(180_000)
  const ws = await trip(api, `tvp-2 ${Date.now()}`)
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  if (await page.getByTestId('aiws-status-detail').isVisible()) await page.getByTestId('aiws-status').click()
  const same = async () => {
    for (const query of QUERIES) {
      expect(shape(await local(page, query)), JSON.stringify(query)).toEqual(shape(await api.table(ALICE, ws.workspace_id, query)))
    }
  }
  await same()
  // SQL over the logical tables, as `doc.query` answers it
  const counted = { sql: 'SELECT s."标题", s."地点地址" FROM stops AS s WHERE s."地点地址" IS NOT NULL ORDER BY s."第几天", s."标题"', tables: { stops: 'plan' } }
  const service = await api.rpc(ALICE, 'doc.query', { workspace_id: ws.workspace_id, ...counted })
  expect(service.rows?.length, JSON.stringify(service)).toBeGreaterThan(0)
  const first = await localSql(page, counted)
  expect(first.error ?? null, JSON.stringify(first.error)).toBeNull()
  expect(first.result.rows).toEqual(service.rows)

  await net.down()
  await expect(page.getByTestId('aiws-conn')).not.toHaveAttribute('data-status', 'live', { timeout: 30_000 })
  await openTable(page, 'places')
  await edit(page, 'east', 'address', '地址', '京都市东山区清水')
  await expect(page.getByTestId('aiws-save-summary')).toHaveAttribute('data-local', '1')
  // the stops read the address this device has not saved yet
  const offline = await local(page, { source_id: 'plan', sorts: [{ field_id: 'day', direction: 'asc' }] })
  expect(offline.rows.filter((row: Json) => row.values.place_address === '京都市东山区清水').map((row: Json) => row.record_id).sort()).toEqual(['p1', 'p3'])
  expect((await localSql(page, counted)).result.rows[0]).toEqual(['上午东山', '京都市东山区清水'])
  await openTable(page, 'plan')
  await expect(page.getByTestId('aiws-cell-p1-place_address')).toContainText('京都市东山区清水')
  // …and a stop moved to another place shows that place's address at once
  await edit(page, 'p4', 'title', '标题', '自由活动（改）')
  expect((await local(page, { source_id: 'plan', filter: { op: 'cmp', field_id: 'title', operator: 'contains', value: '改' } })).rows.map((row: Json) => row.record_id)).toEqual(['p4'])
  // who created a record is not in the copy on this device: said so, not answered wrongly
  const creation = await localSql(page, { sql: 'SELECT _created_by FROM stops', tables: { stops: 'plan' } })
  expect(creation.error?.code, JSON.stringify(creation)).toBe('DEPENDENCY_UNAVAILABLE')
  // a statement may read the logical tables only
  const raw = await localSql(page, { sql: 'SELECT COUNT(*) FROM table_records' })
  expect(raw.error?.code, JSON.stringify(raw)).toBe('INVALID_OPERATION')

  await net.up()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 60_000 })
  await expect(page.getByTestId('aiws-save-summary')).toHaveAttribute('data-local', '0', { timeout: 60_000 })
  expect((await api.cell(ALICE, ws.workspace_id, 'places', 'east', 'address')).value).toBe('京都市东山区清水')
  await same()
})

test('TVP-3 a thousand stops read a thousand pictures inside the query limit, on the service and in the replica', async ({ page, api, net }) => {
  test.setTimeout(240_000)
  const ws = await api.rpc(ALICE, 'ws.create', { title: `tvp-3 ${Date.now()}` }) as { workspace_id: string; epoch: string }
  const table = (id: string, name: string, payload: Json) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'data', order_key: id, name, payload })
  const made = await api.commit(ALICE, ws, [
    table('places', '地点', { title_field_id: 'title', fields: [
      { field_id: 'title', name: '名称', type: 'text' },
      { field_id: 'address', name: '地址', type: 'text', nullable: true }] }),
    table('media', '地点素材', { title_field_id: 'title', fields: [
      { field_id: 'title', name: '标题', type: 'text' },
      { field_id: 'place', name: '地点', type: 'object_ref', ref_purpose: 'record', ref_table: 'places' },
      { field_id: 'role', name: '用途', type: 'select', options: [{ option_id: 'cover', label: '封面' }, { option_id: 'gallery', label: '相册' }] },
      { field_id: 'priority', name: '优先级', type: 'number', nullable: true }] }),
    table('plan', '行程', { title_field_id: 'title',
      fields: [
        { field_id: 'title', name: '标题', type: 'text' },
        { field_id: 'place', name: '地点', type: 'object_ref', ref_purpose: 'record', ref_table: 'places', nullable: true },
        { field_id: 'day', name: '第几天', type: 'number' },
        { field_id: 'place_address', name: '地点地址', type: 'text', nullable: true },
        { field_id: 'place_cover', name: '地点封面', type: 'text', nullable: true }],
      view: {
        tables: { places: { entity_id: 'places' }, media: { entity_id: 'media' } },
        columns: {
          place_address: '(SELECT l.address FROM places AS l WHERE l._id = self.place)',
          place_cover: '(SELECT m.title FROM media AS m WHERE m.place = self.place AND m."role#raw" = \'cover\' ORDER BY m.priority DESC NULLS LAST, m._id ASC LIMIT 1)' } } }),
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const id = (prefix: string, i: number) => `${prefix}${String(i).padStart(4, '0')}`
  const rows = (from: number, make: (i: number) => [string, Json]) => Object.fromEntries(Array.from({ length: 100 }, (_, k) => make(from + k)))
  for (let from = 0; from < 200; from += 100) {
    const added = await api.commit(ALICE, ws, [insert('places', rows(from, (i) => [id('pl', i), { title: `地点 ${i}`, address: `第 ${i} 街` }]))])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
  }
  for (let from = 0; from < 1000; from += 100) {
    const added = await api.commit(ALICE, ws, [
      insert('media', rows(from, (i) => [id('md', i), { title: `图 ${i}`, place: placeRef(id('pl', i % 200)), role: i % 3 === 0 ? 'gallery' : 'cover', priority: i % 7 }])),
      insert('plan', rows(from, (i) => [id('st', i), { title: `行程 ${i}`, place: placeRef(id('pl', (i * 7) % 200)), day: i % 9 + 1 }])),
    ])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
  }
  const counted = { sql: 'SELECT COUNT(*), COUNT(s."地点地址"), COUNT(s."地点封面") FROM stops AS s', tables: { stops: 'plan' } }
  const paged: Json = { source_id: 'plan', filter: { op: 'cmp', field_id: 'place_cover', operator: 'contains', value: '图' }, sorts: [{ field_id: 'place_address', direction: 'desc' }, { field_id: 'title', direction: 'asc' }], limit: 200 }
  const LIMIT_MS = 2000

  let at = Date.now()
  const service = await api.rpc(ALICE, 'doc.query', { workspace_id: ws.workspace_id, ...counted })
  const serviceCount = Date.now() - at
  expect(service.rows, JSON.stringify(service)).toEqual([[1000, 1000, 1000]])
  at = Date.now()
  const servicePage = await api.table(ALICE, ws.workspace_id, paged)
  const servicePaged = Date.now() - at
  expect(servicePage.rows.length).toBe(200)

  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  const timed = (kind: 'sql' | 'query', params: Json) => page.evaluate(async ([k, p]) => {
    const started = performance.now()
    const result = await (k === 'sql' ? window.__aiwsTestHooks!.tables!.sql(p) : window.__aiwsTestHooks!.tables!.query(p))
    return { result: result as Json, ms: performance.now() - started }
  }, [kind, params] as const)
  // the first read creates the tables of the statement; the second is what a person waits for after that
  await timed('sql', counted)
  const replicaCount = await timed('sql', counted)
  expect(replicaCount.result.rows).toEqual(service.rows)
  const replicaPaged = await timed('query', paged)
  expect(shape(replicaPaged.result)).toEqual(shape(servicePage))

  const times = { service_count_ms: serviceCount, service_page_ms: servicePaged, replica_count_ms: Math.round(replicaCount.ms), replica_page_ms: Math.round(replicaPaged.ms) }
  test.info().annotations.push({ type: 'timing', description: JSON.stringify(times) })
  console.log('TVP-3 timing', JSON.stringify(times))
  for (const [name, ms] of Object.entries(times)) expect(ms, name).toBeLessThan(LIMIT_MS)
})
