import { asUser, expect, fitAll, test, workspacePage } from './fixtures'

test('session parameters are personal, links win for one window and late results do not change the grid', async ({ page, api }) => {
  const token = 'tok-alice'
  const ws = await api.freeCanvas(token, 'Session parameters')
  const seed = await api.commit(token, ws, [
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { params: {
      definitions: [{ id: 'session', title: '场次', type: 'number', options: [1, 2], default: 1 }], defaults: { session: 2 },
    } } },
    { op: 'entity.create', entity_id: 'sessions', type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: 'a', payload: {
      fields: [{ field_id: 'label', name: '活动', type: 'text' }, { field_id: 'session', name: '场次', type: 'number' }],
    } },
    { op: 'table.insert_records', source_id: 'sessions', records: [
      { record_id: 'early', values: { session: 1, label: '早场圆桌' } }, { record_id: 'late', values: { session: 2, label: '晚场交流' } },
    ] },
    { op: 'entity.create', entity_id: 'activities', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 120, y: 100, w: 580, h: 300 },
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'sessions' }, filter: { op: 'cmp', field_id: 'session', operator: 'eq', value: { $param: 'session' } } } },
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  const shared = () => api.table(token, ws.workspace_id, { view_id: 'activities' })
  expect((await shared()).rows.map(r => r.record_id)).toEqual(['late'])
  await asUser(page, token)
  await page.goto(workspacePage(ws.workspace_id, 'free') + '&p.session=1')
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 30_000 })
  await fitAll(page)
  const select = page.getByTestId('aiws-param-session')
  const rows = page.getByTestId('aiws-canvas-block-activities').getByRole('grid').getByTestId('aiws-row')
  await expect(select).toHaveValue('1')
  await expect(rows).toHaveCount(1)
  await expect(rows).toContainText('早场圆桌')
  await select.selectOption('')
  await expect(rows).toHaveCount(2)
  let release!: () => void
  const paused = new Promise<void>(resolve => { release = resolve })
  let held = false
  let delivered = false
  await page.route('**/kapi/aiworkspace', async route => {
    const request = route.request()
    const rpc = request.method() === 'POST' ? request.postDataJSON() : null
    if (!held && rpc?.method === 'doc.read' && rpc.params.selector?.cell_id === 'activities' && rpc.params.selector.params?.session === 2) {
      const response = await route.fetch()
      held = true
      await paused
      await route.fulfill({ response })
      delivered = true
    } else await route.continue()
  })
  try {
    await select.selectOption('2')
    await expect.poll(() => held).toBe(true)
    for (const session of ['1', '2', '1', '2', '1']) await select.selectOption(session)
    await expect(rows).toHaveCount(1)
    await expect(rows).toContainText('早场圆桌')
  } finally { release() }
  await expect.poll(() => delivered).toBe(true)
  await expect(rows).toHaveCount(1)
  await expect(rows).toContainText('早场圆桌')
  await expect.poll(async () => (await api.rpc(token, 'ws.get_user_state', { workspace_id: ws.workspace_id })).entries['surface:free/params']?.session).toBe(1)
  expect((await shared()).rows.map(r => r.record_id)).toEqual(['late'])
  await page.goto(workspacePage(ws.workspace_id, 'free'))
  await expect(select).toHaveValue('1')
  await expect(rows).toContainText('早场圆桌')
})

test('one parameter feeds to-do and HTML through a table view, calendar and composite through a table query', async ({ page, api }) => {
  const token = 'tok-alice'
  const ws = await api.freeCanvas(token, 'Task views')
  const fields = [
    { field_id: 'title', name: 'Title', type: 'text', required: true },
    { field_id: 'status', name: 'Status', type: 'select', required: true, options: [
      { option_id: 'todo', label: 'To do' }, { option_id: 'doing', label: 'In progress' }, { option_id: 'done', label: 'Done' },
    ] },
    { field_id: 'due', name: 'Due', type: 'date', nullable: true },
    { field_id: 'order', name: 'Order', type: 'text', nullable: true },
    { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true },
    { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
  ]
  const filter = { op: 'cmp', field_id: 'status', operator: 'eq', value: { $param: 'phase' } }
  const view = { entity_id: 'tasks', selector: { kind: 'table_view', cell_id: 'tasks-view' } }
  const query = { entity_id: 'tasks', selector: { kind: 'table_query', filter } }
  const js = `
    async function render() {
      const rows = await aiws.input('items').rows({ sort: 'Order' })
      document.getElementById('out').textContent = rows.map(r => r.Title).join('/')
    }
    aiws.watch('items', render)
    render()
    aiws.ready()
  `
  const seed = await api.commit(token, ws, [
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { params: {
      definitions: [{ id: 'phase', title: '阶段', type: 'select', from: { table: 'tasks', field: 'status' }, default: 'todo' }],
    } } },
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1',
      parent_id: 'free-content', order_key: 'a', payload: { title_field_id: 'title', fields } },
    { op: 'table.insert_records', source_id: 'tasks', records: [
      { record_id: 'pack', values: { title: 'Pack bags', status: 'todo', order: 'b', due: '2026-11-18' } },
      { record_id: 'book', values: { title: 'Book hotel', status: 'doing', order: 'd', due: '2026-11-19' } },
    ] },
    { op: 'entity.create', entity_id: 'tasks-view', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 40, y: 350, w: 600, h: 280 },
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'tasks' }, filter } },
    { op: 'entity.create', entity_id: 'list', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 40, w: 420, h: 280 },
      payload: { kind: 'todo', layout: { mode: 'data' }, title: 'List', bindings: { items: view } } },
    { op: 'entity.create', entity_id: 'board-def', type_id: 'buckyos.block-def', parent_id: 'data', order_key: 'zac', payload: {
      def_id: 'agenda-board', kind: 'composite', title: 'Agenda', composition: { layout: { algorithm: 'stack' }, slots: {}, projections: { tasks: {
        source: { kind: 'records', binding: 'items', sort: 'order' }, layout: { algorithm: 'list', item: { h: 40, w: 280 } },
        template: { nodes: [{ id: 'task', view: 'label', config: { text: '{{item.title}}' } }] },
      } } },
    } },
    { op: 'entity.create', entity_id: 'board', type_id: 'buckyos.container', parent_id: 'free', order_key: 'c', placement: { x: 510, y: 40, w: 330, h: 220 },
      payload: { kind: 'composite', def_ref: { entity_id: 'board-def' }, bindings: { items: query } } },
    { op: 'entity.create', entity_id: 'html-def', type_id: 'buckyos.block-def', parent_id: 'data', order_key: 'zad', payload: {
      def_id: 'agenda-html', kind: 'html', title: 'Agenda HTML', allow_no_source: true, html: { html: '<div id="out">init</div>', js, api_version: 2 },
    } },
    { op: 'entity.create', entity_id: 'summary', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'd', placement: { x: 700, y: 360, w: 300, h: 200 },
      payload: { view: { type: 'html' }, def_ref: { entity_id: 'html-def' }, bindings: { items: view } } },
    { op: 'entity.create', entity_id: 'events', type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: 'b',
      schema_id: 'buckyos.calendar@1', payload: { title_field_id: 'title', fields: [
        { field_id: 'title', name: 'Title', type: 'text', required: true },
        { field_id: 'all_day', name: 'All day', type: 'boolean', nullable: true },
        { field_id: 'start', name: 'Start', type: 'datetime', nullable: true },
        { field_id: 'end', name: 'End', type: 'datetime', nullable: true },
        { field_id: 'start_date', name: 'Start date', type: 'date', nullable: true },
        { field_id: 'end_date', name: 'End date', type: 'date', nullable: true },
        { field_id: 'status', name: 'Status', type: 'select', nullable: true, options: [
          { option_id: 'confirmed', label: 'Confirmed' }, { option_id: 'tentative', label: 'Tentative' }, { option_id: 'cancelled', label: 'Cancelled' },
        ] },
        { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
      ] } },
    { op: 'entity.create', entity_id: 'cal', type_id: 'buckyos.container', parent_id: 'free', order_key: 'e', placement: { x: 1050, y: 40, w: 540, h: 580 },
      payload: { kind: 'calendar', layout: { mode: 'data' }, title: 'Agenda', bindings: { events: { entity_id: 'events' }, todo: [query] } } },
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  await api.rpc(token, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'block:cal/view': { view: 'agenda', date: '2026-11-16', show_todo: true } } })
  await asUser(page, token)
  await page.goto(workspacePage(ws.workspace_id, 'free'))
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 30_000 })
  await fitAll(page)
  const select = page.getByTestId('aiws-param-phase')
  const list = page.getByTestId('aiws-data-body-list')
  const board = page.getByTestId('aiws-composite-projections-board')
  const calendar = page.getByTestId('aiws-data-body-cal')
  await expect(select).toHaveValue('todo')
  await expect(list).toContainText('Pack bags')
  await expect(list).not.toContainText('Book hotel')
  await expect(board).toHaveText('Pack bags')
  await expect(calendar).toContainText('Pack bags')
  await expect(calendar).not.toContainText('Book hotel')
  await page.getByTestId('aiws-canvas-block-summary').click()
  await page.getByTestId('aiws-near-run').click()
  const out = page.frameLocator('.aiws-html-frame').locator('#out')
  await expect(out).toHaveText('Pack bags')
  await select.selectOption('doing')
  await expect(list).toContainText('Book hotel')
  await expect(list).not.toContainText('Pack bags')
  await expect(board).toHaveText('Book hotel')
  await expect(calendar).toContainText('Book hotel')
  await expect(calendar).not.toContainText('Pack bags')
  await expect(out).toHaveText('Book hotel')
  await select.selectOption('')
  await expect(list).toContainText('Pack bags')
  await expect(board).toHaveText('Pack bagsBook hotel')
  await expect(calendar).toContainText('Pack bags')
  await expect(calendar).toContainText('Book hotel')
  await expect(out).toHaveText('Pack bags/Book hotel')
})
