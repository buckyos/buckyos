import { readFileSync } from 'node:fs'
import { basename } from 'node:path'
import { expect, openWorkspacePage, test } from './fixtures'

const owner = 'tok-alice', viewer = 'tok-bob'
const template = { pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip' }
const data = { destination: { name: 'Kyoto' }, dates: { start_date: '2027-03-24', end_date: '2027-03-26' }, members: [{ name: 'Alice', user_id: 'alice' }] }

test('Explicit definition upgrade and an independent booking rule change on one host', async ({ api, page }) => {
  const { AIWS_TEST_PIKG: first, AIWS_UPDATE_PIKG: second, AIWS_RULE_PIKG: third } = process.env
  if (!first || !second || !third) throw new Error('Set AIWS_TEST_PIKG (distribution), AIWS_UPDATE_PIKG (updated label), AIWS_RULE_PIKG (timed stops require bookings)')
  const install = async (path: string) => {
    const pikg = await api.bind(owner, 'exports', basename(path), readFileSync(path))
    const result = await api.rpc('tok-alice-cli', 'ext.install', { mode: 'dev', pikg })
    expect(result.pkg_id, JSON.stringify(result)).toBe(template.pkg_id)
    expect(result.version).toBeTruthy()
    return String(result.version)
  }
  const create = () => api.rpc(owner, 'ext.create_from_template', { ...template, data })
  expect((await create()).error.code).toBe('NOT_FOUND')
  const from = await install(first)
  const ws = await create()
  expect(ws.workspace_id, JSON.stringify(ws)).toBeTruthy()
  const { workspace_id } = ws
  const read = async (id: string) => (await api.read(owner, workspace_id, id)).content.payload
  const bar = await read('trip-bar')
  const def = bar.def_ref.entity_id
  expect((await read(def)).provenance).toMatchObject({ pkg_id: template.pkg_id, version: from })
  const frame = page.getByTestId('aiws-block-trip-bar').locator('iframe.aiws-html-frame')
  const now = frame.contentFrame().getByTestId('aiws-schedule-now')
  await openWorkspacePage(page, owner, workspace_id)
  await expect(now).toHaveText('当前行程')
  await expect(frame).toHaveAttribute('sandbox', 'allow-scripts')
  const head = await api.headSeq(owner, workspace_id)
  const add = (seed: string, source: string) => api.rpc(owner, 'ext.add_from_template', {
    workspace_id, parent_id: 'surfaces', instance_id: 'trip-bar', id_seed: seed,
    page: { seed, title: 'Collision', layout: 'flow', blocks: [{ id: 'table', payload: { view: { type: 'table' }, source_ref: { entity_id: source } } }] },
  })
  expect((await add('page-itinerary', 'plan')).ok).toBe(false)
  expect((await add('unbound', 'tips')).ok).toBe(false)
  expect(await api.headSeq(owner, workspace_id)).toBe(head)
  expect(await now.evaluate(async () => {
    const host = (window as unknown as { aiws: { params: { set: (p: object) => Promise<void> } } }).aiws
    let isolated = false
    try { void window.parent.document } catch { isolated = true }
    const rejected = await host.params.set({ undeclared: 'invalid' }).then(() => false, () => true)
    return { isolated, rejected }
  })).toEqual({ isolated: true, rejected: true })
  const to = await install(second)
  expect(await api.headSeq(owner, workspace_id)).toBe(head)
  await page.reload()
  await expect(now).toHaveText('当前行程')
  const fresh = await create()
  expect(fresh.workspace_id, JSON.stringify(fresh)).toBeTruthy()
  await openWorkspacePage(page, owner, fresh.workspace_id)
  await expect(now).toHaveText('此刻行程')
  const upgrade = (dry_run: boolean) => api.rpc(owner, 'ext.upgrade', { workspace_id, items: [{ def_entity_id: def }], dry_run })
  const preview = await upgrade(true)
  expect(preview.ok, JSON.stringify(preview)).not.toBe(false)
  expect(await api.headSeq(owner, workspace_id)).toBe(head)
  const result = await upgrade(false)
  expect(result.controls?.[0], JSON.stringify(result)).toMatchObject({ action: 'upgraded', from, to })
  expect(await read('trip-bar')).toEqual(bar)
  expect(await api.headSeq(owner, workspace_id)).toBe(head + 1)
  expect((await upgrade(false)).controls[0].action).toBe('unchanged')
  await openWorkspacePage(page, owner, workspace_id)
  await expect(now).toHaveText('此刻行程')
  const seed = async (workspace_id: string) => api.commit(owner, { workspace_id, epoch: (await api.rpc(owner, 'ws.get_info', { workspace_id })).epoch }, [
    { op: 'table.insert_records', source_id: 'plan', records: [{ record_id: 'r', values: { title: 'Private route', date: 'D1', time: '15:40', audience: 'all' } }] },
  ])
  const seeded = await seed(workspace_id)
  expect(seeded.status, JSON.stringify(seeded)).toBe('accepted')
  await openWorkspacePage(page, owner, workspace_id, 'page-bookings')
  const orders = page.getByTestId('aiws-block-coverage').frameLocator('iframe.aiws-html-frame')
  await expect(orders.getByText('在 Plan 勾选需要预订的行程。')).toBeVisible()
  await install(third)
  await page.reload()
  await expect(orders.getByText('在 Plan 勾选需要预订的行程。')).toBeVisible()
  const changed = await create()
  expect((await seed(changed.workspace_id)).status).toBe('accepted')
  await openWorkspacePage(page, owner, changed.workspace_id, 'page-bookings')
  await expect(orders.getByTestId('trip-need-r')).toHaveAttribute('data-state', 'missing')
  const grant = (changes: object[]) => api.rpc(owner, 'acl.set', { workspace_id, changes })
  expect((await grant([{ subject: 'bob', allow: ['read'] }])).ok).toBe(true)
  await api.rpc(viewer, 'ws.set_user_state', { workspace_id, entries: { 'canvas:mode': 'view' } })
  const beforeRead = await api.headSeq(owner, workspace_id)
  await openWorkspacePage(page, viewer, workspace_id)
  const day = frame.contentFrame().getByTestId('aiws-schedule-day')
  await day.selectOption('D1')
  const overview = page.getByTestId('aiws-block-overview-table').frameLocator('iframe.aiws-html-frame')
  const activity = overview.getByTestId('trip-itinerary').locator('.item[data-id="r"]')
  await expect(activity).toContainText('Private route')
  await expect.poll(async () => (await api.rpc(viewer, 'ws.get_user_state', { workspace_id })).entries['surface:page-itinerary/params']?.day).toBe('D1')
  await page.reload()
  await expect(day).toHaveValue('D1')
  await expect(activity).toContainText('Private route')
  expect(await api.headSeq(owner, workspace_id)).toBe(beforeRead)
  const revoked = await grant([{ subject: 'bob', resource: 'plan', deny: ['read'] }])
  expect(revoked.ok, JSON.stringify(revoked)).toBe(true)
  await expect(activity).toBeHidden()
  await expect.poll(async () => {
    if (!await frame.count()) return true
    return frame.contentFrame().locator('body').evaluate(async () => {
      const host = (window as unknown as { aiws: { input: (name: string) => { records: () => Promise<unknown[]> } } }).aiws
      return host.input('stops').records().then(rows => rows.length === 0, () => true)
    }).catch(() => false)
  }).toBe(true)
})
