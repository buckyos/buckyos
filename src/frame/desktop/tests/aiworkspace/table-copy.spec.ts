import type { Page } from '@playwright/test'
import { expect, openWorkspacePage, test, type Api } from './fixtures'

const owner = 'tok-alice'

async function sharedTable(api: Api, page: Page, layout: string, subject: string) {
  const ws = await api.rpc(owner, 'ws.create', { title: `Shared table ${Date.now()}` })
  const { workspace_id } = ws
  const seed = await api.commit(owner, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a',
      payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'People' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a',
      payload: { kind: 'surface', layout: { mode: layout }, title: 'People', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'people', type_id: 'buckyos.table-source', parent_id: 'page-content', order_key: 'a', payload: { fields: [
      { field_id: 'name', name: '姓名', type: 'text' }, { field_id: 'team', name: '部门', type: 'text' }, { field_id: 'city', name: '城市', type: 'text' },
    ] } },
    { op: 'table.insert_records', source_id: 'people', records: [
      { record_id: 'r1', values: { name: '小李', team: '销售', city: '上海' } },
      { record_id: 'r2', values: { name: '小王', team: '研发', city: '北京' } },
    ] },
    { op: 'entity.create', entity_id: 'grid', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', placement: { x: 30, y: 30, w: 800, h: 340 },
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'people' } } },
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  const guest = subject === '@guest'
  if (guest) await api.rpc(owner, 'acl.set_anonymous', { workspace_id, enabled: true })
  await api.rpc(owner, 'acl.set', { workspace_id, changes: [{ subject, resource: '/', allow: ['read'] }] })
  const head = await api.headSeq(owner, workspace_id)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await openWorkspacePage(page, guest ? { guest: true } : 'tok-bob', workspace_id, 'page')
  const table = page.getByTestId('aiws-table-grid')
  const copy = page.getByTestId('aiws-ctl-menu-copy-columns')
  const clipboard = () => page.evaluate(async () => (await navigator.clipboard.readText()).replace(/\r\n/g, '\n'))
  await expect(table.getByTestId('aiws-cell-r1-name')).toHaveAttribute('data-editable', 'false')
  await page.evaluate(() => navigator.clipboard.writeText(''))
  return { table, copy, clipboard, head, workspace_id }
}

for (const layout of ['free', 'flow']) for (const subject of ['@guest', 'bob']) {
  test(`read-only ${subject} copies selected columns from a shared ${layout} canvas`, async ({ api, page }) => {
    const { table, copy, clipboard, head, workspace_id } = await sharedTable(api, page, layout, subject)
    const pick = async (field: string, modifiers: ('ControlOrMeta' | 'Shift')[] = []) => {
      await table.getByTestId(`aiws-th-${field}`).hover()
      await table.getByTestId(`aiws-col-handle-${field}`).click({ modifiers })
    }
    await pick('city')
    await table.getByTestId('aiws-col-menu-city').click()
    await expect(copy).toBeVisible()
    await expect(page.getByTestId('aiws-ctl-menu-delete-columns')).toHaveCount(0)
    await expect(page.getByTestId('aiws-ctl-menu-insert-column-before')).toHaveCount(0)
    await copy.click()
    await expect.poll(clipboard).toBe('城市\n上海\n北京\n')

    await pick('city')
    await pick('name', ['ControlOrMeta'])
    await table.getByTestId('aiws-th-name').click({ button: 'right' })
    await copy.click()
    await expect.poll(clipboard).toBe('姓名\t城市\n小李\t上海\n小王\t北京\n')

    const htmlRows = await page.evaluate(async () => {
      const [item] = await navigator.clipboard.read()
      const html = await (await item.getType('text/html')).text()
      const doc = new DOMParser().parseFromString(html, 'text/html')
      return [...doc.querySelectorAll('tr')].map(row => [...row.cells].map(cell => cell.textContent))
    })
    expect(htmlRows).toEqual([['姓名', '城市'], ['小李', '上海'], ['小王', '北京']])

    await pick('name')
    await pick('team', ['Shift'])
    await page.keyboard.press('ControlOrMeta+c')
    await expect.poll(clipboard).toBe('姓名\t部门\n小李\t销售\n小王\t研发\n')

    // TC-02 a cell: its value alone, whoever may only read
    await page.evaluate(() => navigator.clipboard.writeText('OLD'))
    // on a free canvas the first press selects the Block, the next one is the cell's
    const cell = table.getByTestId('aiws-cell-r2-city')
    await expect(async () => { await cell.click(); await expect(cell.locator('.aiws-cell-value')).toBeFocused({ timeout: 1000 }) }).toPass({ timeout: 15_000 })
    await page.keyboard.press('ControlOrMeta+c')
    await expect.poll(clipboard).toBe('北京')
    expect(await api.headSeq(owner, workspace_id)).toBe(head)
  })
}

test.describe('shared table on a touchscreen', () => {
  test.use({ hasTouch: true })

  test('a guest taps column handles to add and remove columns before copying', async ({ api, page }) => {
    const { table, copy, clipboard, head, workspace_id } = await sharedTable(api, page, 'free', '@guest')
    for (const field of ['name', 'team', 'city', 'team']) await table.getByTestId(`aiws-col-handle-${field}`).tap()
    await table.getByTestId('aiws-col-menu-city').tap()
    await copy.tap()
    await expect.poll(clipboard).toBe('姓名\t城市\n小李\t上海\n小王\t北京\n')
    expect(await api.headSeq(owner, workspace_id)).toBe(head)
  })
})

/** The table of a workspace of one's own, optionally a tree, on a free canvas. */
async function ownTable(api: Api, page: Page, tree = false) {
  const ws = await api.freeCanvas(owner, `Own table ${Date.now()}`)
  const text = (id: string, name: string) => ({ field_id: id, name, type: 'text' })
  const made = await api.commit(owner, ws, [
    { op: 'entity.create', entity_id: 'people', type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: 'a', payload: {
      title_field_id: 'name', fields: [text('name', '姓名'), text('team', '部门'), { ...text('up', '上级'), type: 'object_ref', ref_purpose: 'record', ref_table: 'people', nullable: true }],
      ...(tree ? { tree: { parent_field: 'up' } } : {}) } },
    { op: 'table.insert_records', source_id: 'people', records: [
      { record_id: 'r1', values: { name: '小李', team: '销售' } },
      { record_id: 'r2', values: { name: '小王', team: '研发', ...(tree ? { up: { entity_id: 'people', selector: { kind: 'table_record', record_id: 'r1' } } } : {}) } },
      { record_id: 'r3', values: { name: '小张', team: '客服' } },
    ] },
    { op: 'entity.create', entity_id: 'grid', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 30, y: 30, w: 800, h: 340 },
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'people' }, fields: [{ field_id: 'name' }, { field_id: 'team' }] } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await openWorkspacePage(page, owner, ws.workspace_id, 'free')
  const table = page.getByTestId('aiws-table-grid')
  const clipboard = () => page.evaluate(async () => (await navigator.clipboard.readText()).replace(/\r\n/g, '\n'))
  const reset = () => page.evaluate(() => navigator.clipboard.writeText('OLD'))
  await expect(table.getByTestId('aiws-cell-r1-name')).toBeVisible()
  // a first press selects the Block
  await page.getByTestId('aiws-canvas-block-grid').click({ position: { x: 20, y: 12 } })
  return { table, clipboard, reset, ws }
}
const grip = async (table: ReturnType<Page['getByTestId']>, id: string, modifiers: ('Shift' | 'ControlOrMeta')[] = []) => {
  await table.getByTestId(`aiws-cell-${id}-name`).hover()
  await table.getByTestId(`aiws-row-handle-${id}`).click({ modifiers })
}

test('TC-01 the shortcut copies the selected rows as the menu does; a tree stays an indented list', async ({ api, page }) => {
  const { table, clipboard, reset } = await ownTable(api, page)
  for (const [ids, text] of [[['r1'], '姓名\t部门\n小李\t销售\n'], [['r1', 'r2', 'r3'], '姓名\t部门\n小李\t销售\n小王\t研发\n小张\t客服\n']] as const) {
    await reset()
    await grip(table, ids[0])
    if (ids.length > 1) await grip(table, ids.at(-1)!, ['Shift'])
    await page.keyboard.press('ControlOrMeta+c')
    await expect.poll(clipboard).toBe(text)
    await reset()
    await page.getByTestId(`aiws-row-menu-${ids.at(-1)}`).click()
    await page.getByTestId('aiws-ctl-menu-copy-rows').click()
    await expect.poll(clipboard).toBe(text)
  }
})

test('TC-01 rows of a tree copied by the shortcut and by the menu are the same indented list', async ({ api, page }) => {
  const { table, clipboard, reset } = await ownTable(api, page, true)
  await reset()
  await grip(table, 'r1')
  await grip(table, 'r2', ['Shift'])
  await page.keyboard.press('ControlOrMeta+c')
  await expect.poll(clipboard).not.toBe('OLD')
  const text = await clipboard()
  expect(text).toMatch(/小李[\s\S]*\n(\t| {2,}).*小王/)
  await reset()
  await page.getByTestId('aiws-row-menu-r2').click()
  await page.getByTestId('aiws-ctl-menu-copy-rows').click()
  await expect.poll(clipboard).toBe(text)
})

test('TC-02 TC-03 a cell copies its value alone by the shortcut and the menu; while it is edited the selected words', async ({ api, page }) => {
  const { table, clipboard, reset } = await ownTable(api, page)
  const cell = table.getByTestId('aiws-cell-r2-team')
  await reset()
  // Escape leaves the text field; the cell keeps the focus
  await cell.click()
  await page.keyboard.press('Escape')
  await expect(cell.locator('.aiws-cell-value')).toBeFocused()
  await page.keyboard.press('ControlOrMeta+c')
  await expect.poll(clipboard).toBe('研发')
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '已复制单元格' })).toBeVisible()
  await reset()
  await cell.click({ button: 'right' })
  await page.getByTestId('aiws-ctl-menu-copy-cell').click()
  await expect.poll(clipboard).toBe('研发')
  // edited: the browser copies what is selected in the field
  await reset()
  await cell.click()
  const input = cell.locator('input, textarea, [contenteditable="true"]').first()
  await expect(input).toBeFocused()
  await page.keyboard.press('Home')
  await page.keyboard.press('Shift+ArrowRight')
  await page.keyboard.press('ControlOrMeta+c')
  await expect.poll(clipboard).toBe('研')
})
