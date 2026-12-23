import type { Page } from '@playwright/test'
import type {} from '../../src/app/aiworkspace/api/testHooks'
import { expect, openWorkspace, test } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

type Entity = { entity_id: string; placement?: { x?: number }; lock_holder?: { principal: string } | null; struct_rev?: number }

const entity = (page: Page, id: string) => page.evaluate((id) => (window.__aiwsTestHooks!.outline!() as Entity[]).find((e) => e.entity_id === id) ?? null, id)

/** How often the page called a method from now on. */
function calls(page: Page) {
  const seen: Record<string, number> = {}
  page.on('request', (request) => {
    if (!request.url().includes('/kapi/aiworkspace')) return
    try {
      const method = (JSON.parse(request.postData() ?? '{}') as { method?: string }).method
      if (method) seen[method] = (seen[method] ?? 0) + 1
    } catch { /* an upload */ }
  })
  return { of: (method: string) => seen[method] ?? 0, reset: () => { for (const key of Object.keys(seen)) delete seen[key] } }
}

test('an outline read that is older than a change does not undo it', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `outline-race ${Date.now()}`)
  const block = (id: string, x: number) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: id, placement: { x, y: 0, w: 200, h: 80 }, payload: { view: { type: 'label' }, title: id } })
  expect((await api.commit(ALICE, ws, [block('a', 0), block('b', 300)])).status).toBe('accepted')
  await openWorkspace(page, ALICE, ws.workspace_id)
  await expect.poll(async () => (await entity(page, 'a'))?.placement?.x).toBe(0)

  // the next outline is answered with what it is now, but only after the page has heard of a later change
  let release = () => {}
  const held = new Promise<void>((resolve) => { release = resolve })
  let taken = false
  await page.route('**/kapi/aiworkspace', async (route) => {
    if (taken || !(route.request().postData() ?? '').includes('"doc.outline"')) return route.fallback()
    taken = true
    const response = await route.fetch()
    await held
    await route.fulfill({ response })
  })
  const life = (await api.read(ALICE, ws.workspace_id, 'b')).life_rev
  const gone = await api.commit(ALICE, ws, [{ op: 'entity.delete', entity_id: 'b', expect: { rev: life } }])
  await expect.poll(() => entity(page, 'b')).toBeNull()
  // a restore is not in the event: it asks for the outline
  expect((await api.commit(ALICE, ws, [{ op: 'entity.restore', entity_id: 'b', expect: { rev: gone.seq } }])).status).toBe('accepted')
  await expect.poll(() => taken).toBe(true)
  const moved = await api.commit(ALICE, ws, [{ op: 'tree.place', entity_id: 'a', placement: { x: 640, y: 0, w: 200, h: 80 } }, block('c', 900)])
  expect(moved.status, JSON.stringify(moved)).toBe('accepted')
  await expect.poll(async () => (await entity(page, 'a'))?.placement?.x).toBe(640)
  release()
  await expect.poll(async () => (await entity(page, 'b'))?.entity_id).toBe('b')
  expect((await entity(page, 'a'))?.placement?.x).toBe(640)
  expect((await entity(page, 'a'))?.struct_rev).toBe(moved.seq)
  expect((await entity(page, 'c'))?.entity_id).toBe('c')
})

test('who holds a lock is followed without reading the outline again', async ({ page, api }) => {
  const ws = await api.sample(ALICE, `lock-poll ${Date.now()}`)
  const id = { workspace_id: ws.workspace_id }
  expect((await api.rpc(ALICE, 'acl.set', { ...id, changes: [{ subject: 'bob', resource: '/', allow: ['read', 'update', 'structure'] }] })).ok).toBe(true)
  const meta = (await api.read(ALICE, ws.workspace_id, 'project-info')).meta_rev
  expect((await api.commit(ALICE, ws, [{ op: 'entity.set_write_policy', entity_id: 'project-info', policy: 'lock_required', expect: { rev: meta } }])).status).toBe('accepted')
  const seen = calls(page)
  await openWorkspace(page, ALICE, ws.workspace_id)
  await expect.poll(() => seen.of('lock.list'), { timeout: 15_000 }).toBeGreaterThan(0)
  seen.reset()
  const lock = await api.rpc(BOB, 'lock.acquire', { ...id, epoch: ws.epoch, entity_ids: ['project-info'], session_id: 'bob-window' })
  expect(lock.ok, JSON.stringify(lock)).not.toBe(false)
  await expect.poll(async () => (await entity(page, 'project-info'))?.lock_holder?.principal, { timeout: 15_000 }).toBe('bob')
  const lockId = (await api.rpc(BOB, 'lock.list', id)).locks[0].lock_id
  await api.rpc(BOB, 'lock.release', { ...id, lock_ids: [lockId], session_id: 'bob-window' })
  await expect.poll(async () => (await entity(page, 'project-info'))?.lock_holder ?? null, { timeout: 15_000 }).toBeNull()
  expect(seen.of('lock.list')).toBeGreaterThanOrEqual(2)
  expect(seen.of('doc.outline')).toBe(0)
})

test('annotations are read again when they or what they are anchored to change, and only then', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `notes-reload ${Date.now()}`)
  const seen = calls(page)
  const commit = async (operations: unknown[]) => { const r = await api.commit(ALICE, ws, operations); expect(r.status, JSON.stringify(r)).toBe('accepted'); return r }
  const block = (id: string, x: number) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: id, placement: { x, y: 0, w: 200, h: 80 }, payload: { view: { type: 'label' }, title: id } })
  await commit([block('a', 0), block('b', 300)])
  await openWorkspace(page, ALICE, ws.workspace_id)
  await expect.poll(() => seen.of('doc.list_annotations')).toBeGreaterThan(0)
  const quiet = async () => { await page.waitForTimeout(1200); seen.reset() }
  const place = async (id: string, x: number) => {
    await commit([{ op: 'tree.place', entity_id: id, placement: { x, y: 0, w: 200, h: 80 } }])
    await expect.poll(async () => (await entity(page, id))?.placement?.x).toBe(x)
  }
  await quiet()
  await place('a', 10)
  await place('b', 310)
  await page.waitForTimeout(800)
  expect(seen.of('doc.list_annotations')).toBe(0)
  // a new one, then a change of what it is anchored to, and of something else
  await commit([{ op: 'entity.create', entity_id: 'n1', type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: 'n', payload: { kind: 'note', body: '看看这个', target: { entity_id: 'a' } } }])
  await expect.poll(() => seen.of('doc.list_annotations')).toBeGreaterThan(0)
  await quiet()
  await place('a', 20)
  await expect.poll(() => seen.of('doc.list_annotations')).toBeGreaterThan(0)
  await quiet()
  await place('b', 320)
  await page.waitForTimeout(800)
  expect(seen.of('doc.list_annotations')).toBe(0)
  const life = (await api.read(ALICE, ws.workspace_id, 'n1')).life_rev
  await commit([{ op: 'entity.delete', entity_id: 'n1', expect: { rev: life } }])
  await expect.poll(() => seen.of('doc.list_annotations')).toBeGreaterThan(0)
  await quiet()
  await place('a', 30)
  await page.waitForTimeout(800)
  expect(seen.of('doc.list_annotations')).toBe(0)
})

test('what the events say of an entity is what a read says of it', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `outline-extras ${Date.now()}`)
  const commit = async (operations: unknown[]) => { const r = await api.commit(ALICE, ws, operations); expect(r.status, JSON.stringify(r)).toBe('accepted'); return r }
  const source = (id: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: id, payload: { title_field_id: 'title', fields: [{ field_id: 'title', name: 'title', type: 'text', nullable: true }] } })
  const place = (x: number) => ({ x, y: 0, w: 300, h: 200 })
  const cards = (id: string, x: number) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: id, placement: place(x), payload: { view: { type: 'table' }, source_ref: { entity_id: 'agenda' }, fields: [{ field_id: 'title' }] } })
  const stops = (cell_id: string) => ({ places: [{ entity_id: 'places' }], stops: { entity_id: 'agenda', selector: { kind: 'table_view', cell_id } } })
  await commit([source('agenda'), source('places'),
  cards('v1', 0), cards('v2', 400),
  { op: 'entity.create', entity_id: 'map', type_id: 'buckyos.container', parent_id: 'free', order_key: 'z', placement: place(800), payload: { kind: 'map', layout: { mode: 'data' }, bindings: stops('v1'), config: { stop_fields: { title: 'title' } } } },
  { op: 'entity.create', entity_id: 'board', type_id: 'buckyos.block-def', parent_id: 'data', order_key: 'z', name: 'alice#board', payload: { def_id: 'board', kind: 'composite', title: 'board', ident: { author_did: 'did:bns:alice', name: 'board' }, manifest_version: 4,
    composition: { layout: { algorithm: 'stack', direction: 'column' }, slots: { cards: {} } }, config_schema: { type: 'object', properties: { gap: { type: 'number', default: 4 } } },
    actions: [{ id: 'tidy', label: 'Tidy', steps: [] }] } },
  { op: 'entity.create', entity_id: 'line', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'y', placement: place(1200), payload: { view: { type: 'connector' }, start: { entity_id: 'v1', anchor: { kind: 'named', id: 'e' } }, end: { entity_id: 'v2', anchor: { kind: 'named', id: 'w' } }, title: 'line' } },
  { op: 'entity.create', entity_id: 'word', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'x', placement: place(1600), payload: { view: { type: 'label' }, title: 'word', config: { color: '#112233', font_size: 20 } } },
  ])
  await openWorkspace(page, ALICE, ws.workspace_id)
  const ids = ['v1', 'map', 'board', 'line', 'word']
  await expect.poll(async () => (await entity(page, 'map'))?.entity_id).toBe('map')
  const strip = (e: Record<string, unknown>) => Object.fromEntries(Object.entries(e).filter(([, value]) => value !== null && value !== undefined).sort(([a], [b]) => (a < b ? -1 : 1)))
  const same = async (seen: () => Promise<boolean>) => {
    await expect.poll(seen).toBe(true)
    const read = await api.outline(ALICE, ws.workspace_id) as unknown as Record<string, unknown>[]
    for (const id of ids) await expect.poll(async () => strip((await entity(page, id)) as unknown as Record<string, unknown>), { message: id }).toEqual(strip(read.find((e) => e.entity_id === id)!))
  }
  const key = async (id: string, name: string, value: unknown) => ({ op: 'entity.set_keys', entity_id: id, keys: [{ key: name, value, expect: { rev: (await api.read(ALICE, ws.workspace_id, id)).content.key_revs?.[name] ?? 0 } }] })
  const field = async (id: string, name: string) => ((await entity(page, id)) as unknown as Record<string, unknown> | null)?.[name]
  await same(async () => (await field('board', 'def_actions')) !== undefined)
  const asked = calls(page)
  // every kind keeps what a change does not name
  await commit([await key('map', 'title', 'Map'), await key('board', 'title', 'Board'), await key('line', 'title', 'Line'), await key('word', 'title', 'Word'), await key('v1', 'title', 'Cards')])
  await same(async () => (await field('v1', 'title')) === 'Cards' && (await field('map', 'title')) === 'Map')
  // and follows what it does: the view a binding goes by, a control's actions, a line's end
  await commit([await key('map', 'bindings', stops('v2')), await key('board', 'actions', [{ id: 'sort', label: 'Sort', steps: [] }]), await key('line', 'end', { entity_id: 'v2', anchor: { kind: 'named', id: 'n' } }), await key('word', 'config', { font_size: 24 })])
  await same(async () => (await field('map', 'binding_selectors') as { agenda?: { cell_id?: string } } | undefined)?.agenda?.cell_id === 'v2')
  // a key taken away is gone from the projection
  await commit([{ op: 'entity.unset_keys', entity_id: 'board', keys: [{ key: 'actions', expect: { rev: (await api.read(ALICE, ws.workspace_id, 'board')).content.key_revs.actions } }] }])
  await same(async () => (await field('board', 'def_actions')) === undefined)
  expect(asked.of('doc.outline')).toBe(0)
})

test('a move the service refuses goes back to where the Block is', async ({ page, api }) => {
  const ws = await api.freeCanvas(ALICE, `refused-move ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'a', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 100, y: 100, w: 200, h: 80 }, payload: { view: { type: 'label' }, title: 'a' } }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspace(page, ALICE, ws.workspace_id)
  // what the page asks for is about a Block the Workspace does not have
  let refused = 0
  await page.route('**/kapi/aiworkspace', async (route) => {
    const body = route.request().postData() ?? ''
    if (!body.includes('"tree.place"')) return route.fallback()
    refused += 1
    await route.continue({ postData: body.replace('"entity_id":"a"', '"entity_id":"gone"') })
  })
  const block = page.getByTestId('aiws-canvas-block-a')
  const at = async () => { const box = (await block.boundingBox())!; return { x: Math.round(box.x), y: Math.round(box.y) } }
  await block.click()
  const before = await at()
  const box = (await block.boundingBox())!
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2 + 40, { steps: 6 })
  await page.mouse.move(box.x + box.width / 2 + 120, box.y + box.height / 2 + 80, { steps: 6 })
  await page.mouse.up()
  await expect.poll(() => refused).toBeGreaterThan(0)
  await expect.poll(async () => (await entity(page, 'a'))?.placement?.x).toBe(100)
  await expect.poll(at).toEqual(before)
})
