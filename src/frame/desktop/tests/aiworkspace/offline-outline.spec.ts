import type { Page } from '@playwright/test'
import type {} from '../../src/app/aiworkspace/api/testHooks'
import type { Operation } from '../../src/app/aiworkspace/api/types'
import { expect, prepareOffline, saveSummary, test } from './offline-fixtures'

const ALICE = 'tok-alice'

type Entity = Record<string, unknown> & { entity_id: string }

/** Where the outline the page keeps differs from the one its replica answers now. */
const differences = (page: Page) => page.evaluate(async () => {
  const hooks = window.__aiwsTestHooks!
  const shape = (entity: Entity) => JSON.stringify(Object.fromEntries(Object.entries(entity).filter(([, v]) => v !== null && v !== undefined).sort(([a], [b]) => (a < b ? -1 : 1)).map(([k, v]) => [k, k === 'capabilities' ? [...v as string[]].sort() : v])),
    (_, v: unknown) => (v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).filter(([, x]) => x !== null).sort(([a], [b]) => (a < b ? -1 : 1))) : v))
  const read = new Map(((await hooks.session!.outline()).entities as unknown as Entity[]).filter((e) => !e.deleted).map((e) => [e.entity_id, shape(e)]))
  const kept = new Map((hooks.outline!() as Entity[]).map((e) => [e.entity_id, shape(e)]))
  return [...new Set([...read.keys(), ...kept.keys()])].filter((id) => read.get(id) !== kept.get(id)).map((id) => ({ id, read: read.get(id), kept: kept.get(id) }))
})

const submit = async (page: Page, operations: unknown[]) => {
  const outcome = await page.evaluate((ops) => window.__aiwsTestHooks!.session!.commit(ops), operations as Operation[])
  expect(outcome.status, JSON.stringify(outcome)).toBe('saved_locally')
  return outcome as { idempotency_key: string; provisional_seq: number }
}

/** Counts how often the page reads the whole outline of its replica from now on. */
const countOutlines = (page: Page) => page.evaluate(() => {
  const session = window.__aiwsTestHooks!.session! as unknown as { outline: () => Promise<unknown>; outlines?: number }
  const read = Object.getPrototypeOf(session).outline as () => Promise<unknown>
  session.outlines = 0
  session.outline = () => { session.outlines! += 1; return read.call(session) }
})
const outlines = (page: Page) => page.evaluate(() => (window.__aiwsTestHooks!.session! as unknown as { outlines: number }).outlines)

test('structure edited on this device reaches the outline without reading it again', async ({ page, api, net }) => {
  const ws = await api.freeCanvas(ALICE, `local-outline ${Date.now()}`)
  const block = (id: string, x: number, extra: object = {}) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'free', order_key: id, placement: { x, y: 0, w: 200, h: 80 }, payload: { view: { type: 'label' }, title: id }, ...extra })
  expect((await api.commit(ALICE, ws, [block('a', 0), block('b', 300), block('c', 600), { op: 'entity.create', entity_id: 'g', type_id: 'buckyos.container', parent_id: 'free', order_key: 'g', placement: { x: 0, y: 200, w: 500, h: 300 }, payload: { kind: 'group', layout: { mode: 'free' }, title: 'G' } }])).status).toBe('accepted')
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await net.down()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  expect(await differences(page)).toEqual([])
  await countOutlines(page)
  const rev = (id: string, key: string) => page.evaluate(([id, key]) => (window.__aiwsTestHooks!.outline!() as Entity[]).find((e) => e.entity_id === id)?.[key], [id, key])
  const steps: (() => Promise<unknown[]>)[] = [
    async () => [block('d', 900), block('e', 1200, { parent_id: 'g', placement: { x: 10, y: 10, w: 100, h: 60 } })],
    async () => [{ op: 'tree.place', entity_id: 'a', placement: { x: 40, y: 50, w: 210, h: 90 }, expect: { rev: await rev('a', 'struct_rev') } }],
    async () => [{ op: 'tree.place', entity_id: 'a', order_key: 'z', expect: { rev: await rev('a', 'struct_rev') } }],
    async () => [{ op: 'tree.move', entity_id: 'b', new_parent_id: 'g', order_key: 'b', placement: { x: 20, y: 90, w: 100, h: 60 }, expect: { rev: await rev('b', 'struct_rev') } }],
    async () => [{ op: 'entity.rename', entity_id: 'c', name: 'renamed', expect: { rev: await rev('c', 'meta_rev') } }],
    async () => [{ op: 'entity.set_props', entity_id: 'c', key: 'config', props: { size: 20 } }],
    async () => [{ op: 'tree.clone', source_id: 'g', parent_id: 'free', order_key: 'gz', placement: { x: 700, y: 200, w: 500, h: 300 } }],
    async () => [{ op: 'entity.delete', entity_id: 'd', expect: { rev: await rev('d', 'life_rev') } }],
    async () => [{ op: 'entity.delete', entity_id: 'g', subtree: { delete: ['b', 'e'] }, expect: { rev: await rev('g', 'life_rev') } }],
  ]
  const read: number[] = []
  let last = { idempotency_key: '', provisional_seq: 0 }
  for (const step of steps) {
    const before = await outlines(page)
    last = await submit(page, await step())
    await page.waitForTimeout(400) // what is read back of a new entity is read after 80 ms
    read.push(await outlines(page) - before)
    expect(await differences(page)).toEqual([])
  }
  // only the copies `tree.clone` made up are not in its operation
  expect(read.map((n, i) => (n > 0 ? i : -1)).filter((i) => i >= 0)).toEqual([6])

  // one taken back: nothing says what was there before, the outline is read again
  await page.evaluate((key) => window.__aiwsTestHooks!.session!.offline!.discardPending(key), last.idempotency_key)
  await expect.poll(() => differences(page)).toEqual([])

  // back online behind somebody else's change: what still waits gets other versions, and an edit can still build on them
  const theirs = await api.commit(ALICE, ws, [block('theirs', 1500)])
  expect(theirs.status).toBe('accepted')
  let send = () => {}
  const held = new Promise<void>((resolve) => { send = resolve })
  await page.route('**/kapi/aiworkspace', async (route) => {
    if ((route.request().postData() ?? '').includes('"doc.commit"')) await held
    return route.fallback()
  })
  await net.up()
  await expect.poll(() => rev('theirs', 'entity_id'), { timeout: 40_000 }).toBe('theirs')
  await expect.poll(() => differences(page)).toEqual([])
  expect(await rev('a', 'struct_rev')).toBeGreaterThan(theirs.seq as number)
  await submit(page, [{ op: 'tree.place', entity_id: 'a', placement: { x: 77, y: 50, w: 210, h: 90 }, expect: { rev: await rev('a', 'struct_rev') } }])
  send()
  await expect.poll(async () => (await saveSummary(page)).pending, { timeout: 40_000 }).toBe(0)
  await expect.poll(() => differences(page)).toEqual([])
  expect((await api.outline(ALICE, ws.workspace_id)).find((e: Entity) => e.entity_id === 'a').placement.x).toBe(77)
  expect((await saveSummary(page)).attention).toBe(0)
})

test('an operation waiting behind a long one is not taken for a Worker that stopped answering', async ({ page, api, net }) => {
  test.setTimeout(120_000)
  const ws = await api.freeCanvas(ALICE, `slow-worker ${Date.now()}`)
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await page.evaluate(() => window.__aiwsTestHooks!.replica!.stall('applyRemote', 15_000))
  const made = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'late', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'l', placement: { x: 0, y: 0, w: 200, h: 80 }, payload: { view: { type: 'label' }, title: 'late' } }])
  expect(made.status).toBe('accepted')
  await page.waitForTimeout(1000)
  const waited = await page.evaluate(async () => {
    const from = performance.now()
    const read = await window.__aiwsTestHooks!.session!.read('free')
    return { ms: performance.now() - from, id: read.entity_id }
  })
  expect(waited.id).toBe('free')
  expect(waited.ms).toBeGreaterThan(10_000)
  await expect.poll(() => page.evaluate(() => (window.__aiwsTestHooks!.outline!() as Entity[]).some((e) => e.entity_id === 'late'))).toBe(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  expect(await page.evaluate(() => window.__aiwsTestHooks!.session!.offline!.storageProblem())).toBeNull()
  // one that does stop is still found, by the operation it is at
  await page.evaluate(() => window.__aiwsTestHooks!.replica!.stall('read', 60_000))
  const answers = await page.evaluate(() => Promise.all(['free', 'late'].map((id) => window.__aiwsTestHooks!.session!.read(id).then(() => 'answered', (e: Error) => e.name))))
  expect(answers).toEqual(['StorageFailure', 'StorageFailure'])
  expect(await page.evaluate(() => window.__aiwsTestHooks!.session!.offline!.storageProblem())).not.toBeNull()
})
