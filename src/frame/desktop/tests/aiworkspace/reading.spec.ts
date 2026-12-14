import { expect, openWorkspacePage, test } from './fixtures'

const owner = 'tok-alice'

test('Reading regions use the agenda’s table and parameter control, keep layout and reject stale theme edits', async ({ api, page }) => {
  const ws = await api.freeCanvas(owner, 'Agenda')
  const { workspace_id } = ws
  const ref = (entity_id: string) => ({ entity_id })
  const theme = { tokens: { paper: '#ffffef', primary: '#135135' }, styles: { agenda: { for: 'table', tokens: { primary: '#234234', ink: '#102030' } } } }
  const placement = { x: 4500, y: -1200, w: 500, h: 300 }
  const seed = await api.commit(owner, ws, [
    { op: 'entity.set_props', entity_id: 'root', key: 'config', props: { theme } },
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: {
      params: { definitions: [{ id: 'slot', title: '场次', type: 'number', options: [1, 2], default: 1 }] },
      theme: { tokens: { primary: '#345345' } },
      reading: { header: { title: '开放日议程' }, regions: [{ items: [ref('selector')] }, { items: [ref('program')] }] },
    } },
    { op: 'entity.create', entity_id: 'sessions', type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: 'a', payload: {
      fields: [{ field_id: 'subject', name: '活动', type: 'text' }, { field_id: 'slot', name: '场次', type: 'number' }, { field_id: 'starts', name: '开始', type: 'text' }],
    } },
    { op: 'table.insert_records', source_id: 'sessions', records: [
      { record_id: 'am', values: { subject: '上午场', starts: '09:00', slot: 1 } },
      { record_id: 'pm', values: { subject: '下午场', starts: '14:00', slot: 2 } },
    ] },
    { op: 'entity.create', entity_id: 'selector', type_id: 'buckyos.container', parent_id: 'free', order_key: 'a',
      placement: { ...placement, y: -1300, h: 60 }, payload: { kind: 'params', title: '场次', layout: { mode: 'data' } } },
    { op: 'entity.create', entity_id: 'program', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement,
      payload: { view: { type: 'table' }, source_ref: ref('sessions'), filter: { op: 'cmp', field_id: 'slot', operator: 'eq', value: { $param: 'slot' } },
        config: { card: { mode: 'timeline', title: 'subject', time: 'starts', action: 'open' }, look: 'agenda', tokens: { primary: '#436543' } } } },
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  const head = async () => (await api.rpc(owner, 'ws.get_info', { workspace_id })).head_seq
  const before = await head()
  await page.emulateMedia({ colorScheme: 'dark' })
  await openWorkspacePage(page, owner, workspace_id)
  const reading = page.getByTestId('aiws-reading')
  const cards = reading.getByTestId('aiws-table-card')
  await expect(reading.getByRole('heading', { name: '开放日议程' })).toBeInViewport()
  await expect(reading).toHaveCSS('--read-paper', '#ffffef')
  await expect(reading).toHaveCSS('--read-primary', '#345345')
  await expect(cards).toHaveCSS('--read-primary', '#436543')
  await expect(cards).toHaveCSS('--read-ink', '#102030')
  await expect(cards).toHaveCount(1)
  await expect(cards).toContainText('09:00')
  await expect(page.getByTestId('aiws-param-slot')).toHaveCount(1)
  await page.getByTestId('aiws-param-slot').selectOption('2')
  await expect(cards).toContainText('下午场')
  await cards.focus()
  await expect(cards).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.getByTestId('aiws-table-record-title')).toContainText('下午场')
  await page.getByTestId('aiws-table-record-close').press('Enter')
  await expect(page.getByTestId('aiws-table-record-title')).toHaveCount(0)
  await page.getByTestId('aiws-reading-style').focus()
  await page.keyboard.press('Tab')
  await expect(page.getByTestId('aiws-reading-canvas')).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.getByTestId('aiws-param-slot')).toHaveCount(1)
  await page.getByTestId('aiws-reading-enter').click()
  await expect(cards).toContainText('下午场')
  expect(await head()).toBe(before)
  const program = (await api.outline(owner, workspace_id)).find((e: { entity_id: string }) => e.entity_id === 'program')
  expect(program.placement).toEqual(placement)
  await page.getByTestId('aiws-reading-style').click()
  await page.getByTestId('aiws-theme-variant').selectOption('plain')
  const concurrent = { tokens: { primary: '#333333' } }
  expect((await api.commit(owner, ws, [{ op: 'entity.set_props', entity_id: 'root', key: 'config', props: { theme: concurrent } }])).status).toBe('accepted')
  await page.getByTestId('aiws-reading-save').click()
  await expect(page.getByTestId('aiws-reading-settings').getByRole('alert')).toBeVisible()
  expect((await api.rpc(owner, 'ws.get_info', { workspace_id })).settings.theme).toEqual(concurrent)
})
