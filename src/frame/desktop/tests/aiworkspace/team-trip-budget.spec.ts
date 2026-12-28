import { expect, fitAll, openWorkspacePage, test } from './fixtures'

const alice = 'tok-alice'
const add = (source_id: string, record_id: string, values: object) =>
  ({ op: 'table.insert_records', source_id, records: [{ record_id, values }] })
const ref = (entity_id: string, record_id: string) => ({ entity_id, selector: { kind: 'table_record', record_id } })

test('Team trip · adopt a priced draft as an unpaid reservation with a linked booking task', async ({ api, page }) => {
  const { workspace_id } = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: '京都' }, month: '秋天', days: '5', team_size: '6', accounting: 'on', currency: 'CNY' },
  })
  const ws = await api.rpc(alice, 'ws.get_info', { workspace_id })
  const rows = async (source_id: string) => (await api.table(alice, workspace_id, { source_id })).rows
  const seed = await api.commit(alice, ws, [
    add('outlines', 'route', { title: '京都', places: [] }),
    add('drafts', 'draft', { title: '住两晚', outline: 'route', snapshot: { places: [] } }),
    add('draft_plan', 'stay', { title: '入住', draft: 'draft', date: 'D1', kind: 'lodging', sort_key: 'b' }),
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  await page.route('https://tile.openstreetmap.org/**', r => r.abort())
  await openWorkspacePage(page, alice, workspace_id)
  await page.getByTestId('aiws-block-organizer').frameLocator('iframe').getByTestId('trip-show-branches').click()
  const block = page.locator('[data-testid^="aiws-block-prep-draft-"]')
  await expect(block).toHaveCount(1)
  await fitAll(page)
  const draft = block.frameLocator('iframe')
  page.on('dialog', modal => modal.accept())
  await draft.getByTestId('trip-start-budget').locator('summary').click()
  await draft.getByTestId('trip-estimate-draft').click()
  await expect.poll(async () => (await rows('prep_jobs'))[0]?.values.state).toBe('sent')
  const [job] = await rows('prep_jobs')
  expect(job.values).toMatchObject({ kind: 'budget', target: 'draft' })
  const snapshot = JSON.parse(String(job.values.snapshot))
  expect(snapshot.plan).toMatchObject([{ record_id: 'stay' }])

  const result = await api.commit(alice, ws, [
    add('budgets', 'cost', { title: '秋季', request: job.record_id, draft: 'draft', version: snapshot.version, complete: true, people: 6, currency: 'CNY' }),
    add('quotes', 'room', { title: '双床房', budget: 'cost', items: ['stay'], kind: 'lodging', date: 'D1', nights: 2, needs_booking: true, quote: 1440, status: 'to-book' }),
    add('quotes', 'snack', { title: '零食', budget: 'cost', quote: 60, status: 'to-book' }),
    { op: 'table.set_values', source_id: 'prep_jobs', values: [{ record_id: job.record_id, field_id: 'state', value: 'done', expect: { rev: job.revs.state } }] },
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await expect(draft.getByTestId('trip-budget-cost')).toContainText('人均 250')
  expect(await rows('bookings')).toHaveLength(0)
  expect(await rows('plan')).toHaveLength(0)
  await draft.getByTestId('trip-adopt-draft').locator('summary').click()
  await draft.getByTestId('trip-adopt-start').fill('2027-11-06')
  await draft.getByTestId('trip-adopt-budget').selectOption('cost')
  await draft.getByTestId('trip-confirm-adopt').click()
  await expect.poll(() => rows('bookings')).toHaveLength(1)
  const [order] = await rows('bookings')
  const [activity] = await rows('plan')
  expect(activity.values).toMatchObject({ from_draft: 'stay', date: 'D1', needs_booking: true })
  expect(order.values).toMatchObject({ from_quote: 'room', status: 'to-book', date: '2027-11-07', end_date: '2027-11-09', currency: 'CNY', quote: 1440 })
  expect(order.values.paid).toBeUndefined()
  const link = { booking: ref('bookings', order.record_id), item: ref('plan', activity.record_id) }
  expect(await rows('booking-links')).toMatchObject([{ values: { ...link, nights: 2 } }])
  const tasks = (await rows('todos')).filter(r => r.values.booking)
  expect(tasks).toMatchObject([{ values: { ...link, parent: ref('todos', 'hotel'), due: 'D1', status: 'todo' } }])
})
