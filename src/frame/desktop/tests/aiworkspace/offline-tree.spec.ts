import { expect, openCard, openDesktop, prepareOffline, serviceWorkerReady, test } from './offline-fixtures'

test('A1 the replica keeps a dated tree ordered by date and manual keys at a cold start', async ({ api, page, context, net }) => {
  const token = 'tok-alice'
  const ws = await api.rpc(token, 'ws.create', { title: 'Offline dates ' + Date.now() })
  const result = await api.commit(token, ws, [
    { op: 'entity.create', entity_id: 'content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Dates', content_folder_id: 'content' } },
    { op: 'entity.create', entity_id: 'items', type_id: 'buckyos.table-source', parent_id: 'content', order_key: 'a', name: 'Items', payload: {
      base_date: { date: null, name: 'Start' }, title_field_id: 'title', tree: { parent_field: 'parent', order_field: 'rank' }, fields: [
        { field_id: 'title', name: 'Title', type: 'text' }, { field_id: 'rank', name: 'Rank', type: 'text' },
        { field_id: 'day', name: 'Day', type: 'date', nullable: true },
        { field_id: 'parent', name: 'Parent', type: 'object_ref', ref_purpose: 'record', ref_table: 'items', nullable: true },
      ],
    } },
    { op: 'entity.create', entity_id: 'view', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a',
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'items' }, config: { tree_date_field: 'day' }, sorts: [{ field_id: 'day', direction: 'asc' }] } },
    { op: 'table.insert_records', source_id: 'items', records: [
      { record_id: 'nine', values: { title: '09:00', day: 'D1', rank: 'd' } },
      { record_id: 'fifteen', values: { title: '15:00', day: 'D1', rank: 'c' } },
      { record_id: 'child', values: { title: '35 min', day: 'D1', rank: 'b', parent: 'fifteen' } },
      { record_id: 'later', values: { title: 'Later', day: 'D10', rank: 'a' } },
    ] },
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await prepareOffline(page, net, token, ws.workspace_id)
  await serviceWorkerReady(page)
  const ids = (p: typeof page) => p.getByTestId('aiws-table-view').getByTestId('aiws-row').evaluateAll(els => els.map(el => el.getAttribute('data-record-id')))
  const expected = ['fifteen', 'child', 'nine', 'later']
  await expect.poll(() => ids(page)).toEqual(expected)
  await net.down()
  await context.setOffline(true)
  await page.close()
  const cold = await context.newPage()
  await openDesktop(cold, net, token)
  await openCard(cold, ws.workspace_id)
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect.poll(() => ids(cold)).toEqual(expected)
})
