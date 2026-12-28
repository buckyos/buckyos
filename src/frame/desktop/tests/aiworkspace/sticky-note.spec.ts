import { devices } from '@playwright/test'
import { openWorkspacePage, test, expect } from './fixtures'

const alice = 'tok-alice'
const { userAgent, viewport, deviceScaleFactor, hasTouch, isMobile } = devices['Pixel 7']

const PLACE_FIELDS = [
  { field_id: 'title', name: 'Name', type: 'text', required: true },
  { field_id: 'address', name: 'Address', type: 'text', nullable: true },
  { field_id: 'lat', name: 'Latitude', type: 'number', nullable: true },
  { field_id: 'lon', name: 'Longitude', type: 'number', nullable: true },
  { field_id: 'category', name: 'Category', type: 'select', nullable: true, options: ['sight', 'food', 'lodging', 'transport', 'shop', 'other'].map((id) => ({ option_id: id, label: id[0].toUpperCase() + id.slice(1) })) },
  { field_id: 'day', name: 'Day', type: 'number', nullable: true },
  { field_id: 'date', name: 'Date', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'note', name: 'Note', type: 'text', nullable: true },
  { field_id: 'url', name: 'Link', type: 'text', nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]

for (const phone of [false, true]) test.describe(phone ? 'phone' : 'desktop', () => {
  test.use(phone ? { userAgent, viewport, deviceScaleFactor, hasTouch, isMobile } : {})
  test('sticky note in flow, vote again, close the poll and publish the result', async ({ api, page }) => {
    const ws = await api.rpc(alice, 'ws.create', { title: 'Design review ' + Date.now() })
    const made = await api.commit(alice, ws, [
      { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Tips' } },
      { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Tips', content_folder_id: 'page-content' } },
    ])
    expect(made.status).toBe('accepted')
    await openWorkspacePage(page, alice, ws.workspace_id)
    await expect(page.getByTestId('aiws-flow')).toBeVisible()
    await expect(page.getByTestId('aiws-start-note')).toHaveCount(0)
    const configured = await api.commit(alice, ws, [
      { op: 'entity.set_props', entity_id: 'page', key: 'config', props: { toolbar: { zones: { quick: { items: [{ action: 'note' }] } } } } },
    ])
    expect(configured.status, JSON.stringify(configured)).toBe('accepted')
    await page.getByTestId('aiws-start-note').click()
    const draft = page.getByTestId('aiws-note-draft')
    await draft.locator('textarea').fill('哪天评审？\n请选时间')
    await expect(draft.getByRole('checkbox')).toBeChecked()
    await draft.getByRole('checkbox').uncheck()
    await draft.getByText('加投票').click()
    await draft.locator('input[required]').first().fill('周一')
    await draft.locator('input[required]').last().fill('周二')
    await page.getByTestId('aiws-note-draft-save').click()
    const thread = page.getByTestId('aiws-annotations-filter')
    await expect(thread).toContainText('哪天评审？')
    await expect(page.getByTestId('aiws-discussion')).toHaveAttribute('aria-modal', 'true')
    await expect(page.getByTestId('aiws-side-panel')).toHaveCount(0)
    await thread.getByRole('radio').first().check()
    await thread.locator('textarea').fill('上午更好')
    await page.getByTestId('aiws-annotation-save').click()
    await expect(thread.getByTestId('aiws-annotation')).toContainText('上午更好')
    await thread.getByRole('radio').last().check()
    await page.getByTestId('aiws-annotation-save').click()
    await expect(thread.getByTestId('aiws-annotation')).toHaveCount(2)
    await thread.getByText('结束投票').click()
    await expect(thread.getByRole('radio').first()).toBeDisabled()
    await thread.getByText('写成结论').click()
    await expect(thread.getByLabel('结论', { exact: true })).toHaveValue('周二')
    await thread.getByText('保存', { exact: true }).click()
    await expect(thread.locator('.aiws-note-result')).toContainText('周二')
    await openWorkspacePage(page, alice, ws.workspace_id)
    const paper = page.locator('.aiws-paper')
    await expect(paper.locator('.aiws-note-result')).toContainText('周二')
    await expect(paper.locator('.aiws-note-results b')).toHaveText(['0', '1'])
    await expect(paper.locator('.aiws-message-count')).toHaveText('1')
    await expect(paper.locator('time')).toHaveCount(1)
    await expect(paper).not.toContainText('@all')
  })
  test('T1 lunch in Tips and D1 shares the decision and navigates to P4', async ({ page, api }) => {
    const ws = await api.rpc(alice, 'ws.create', { title: 'T1 ' + Date.now() })
    const made = await api.commit(alice, ws, [
      ...['tips', 'd1'].flatMap((id, i) => [
        { op: 'entity.create', entity_id: id + '-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: i ? 'b' : 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: id, title: id } },
        { op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'surfaces', order_key: i ? 'b' : 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: id, content_folder_id: id + '-content' } },
      ]),
      { op: 'entity.create', entity_id: 'places', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: 'data', order_key: 'a', name: 'Places', payload: { title_field_id: 'title', fields: PLACE_FIELDS } },
      { op: 'table.insert_records', source_id: 'places', records: [
        { record_id: 'p3', values: { title: '原推荐店' } },
        { record_id: 'p4', values: { title: '车站东口寿司店', lat: 35.68, lon: 139.76 } },
      ] },
      { op: 'entity.set_props', entity_id: 'root', key: 'config', props: {
        theme: { note_look: 'sand', styles: { sand: { for: 'note', title: '沙色', background: '#fff6d8', color: '#3a3000' } } },
        toolbar: { zones: { quick: { items: [{ action: 'note', args: { surface: 'tips' } }] } } },
      } },
    ])
    expect(made.status, JSON.stringify(made)).toBe('accepted')
    await openWorkspacePage(page, alice, ws.workspace_id, 'd1')
    await page.getByTestId('aiws-start-note').click()
    const draft = page.getByTestId('aiws-note-draft')
    await draft.locator('textarea').fill('中午吃啥？\n原推荐店可能赶不上')
    await expect(draft.locator('.aiws-note-looks')).toHaveCount(0)
    await page.getByTestId('aiws-note-draft-save').click()
    const panel = page.getByTestId('aiws-annotations-filter')
    await expect(panel).toContainText('@all')
    await panel.getByText('放到这一页').click()
    const paper = page.locator('.aiws-paper')
    await expect(paper).toHaveAttribute('data-look', 'sand')
    await panel.getByText('写结论').click()
    await panel.getByLabel('结论', { exact: true }).fill('12:30 车站东口集合')
    await panel.getByText('选地点或记录').click()
    await panel.getByTestId('aiws-record-option').filter({ hasText: '车站东口寿司店' }).click()
    await panel.getByText('保存', { exact: true }).click()
    const navigation = paper.locator('a.aiws-navigate')
    await expect(navigation).toHaveAttribute('href', /google.*destination=35\.68%2C139\.76/)
    await openWorkspacePage(page, alice, ws.workspace_id, 'tips')
    await expect(navigation).toHaveAttribute('href', /google.*destination=35\.68%2C139\.76/)
    await expect(paper).toContainText('12:30 车站东口集合')
    const removed = await api.commit(alice, ws, [{ op: 'table.delete_records', source_id: 'places', records: [{ record_id: 'p4', expect: { rev: made.seq } }] }])
    expect(removed.status, JSON.stringify(removed)).toBe('accepted')
    await expect(paper).toContainText('已删除')
    await expect(navigation).toHaveCount(0)
    await expect(paper).toContainText('12:30 车站东口集合')
  })

})

test('sticky note details show the full note, peer messages and my multiline reply in a dialog', async ({ api, page }) => {
  const ws = await api.freeCanvas(alice, 'Discussion ' + Date.now())
  const body = '下周评审前请大家补齐材料。\n\n周一整理方案\n周二汇总反馈\n周三走查\n周四评审\n\n评审结束后在这里更新结论。'
  const made = await api.commit(alice, ws, [
    { op: 'entity.create', entity_id: 'agenda', type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: 'a', payload: { kind: 'note', body } },
    { op: 'entity.create', entity_id: 'card', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 120, y: 120, w: 220, h: 160 }, payload: { view: { type: 'note' }, source_ref: { entity_id: 'agenda' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(alice, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'comment'] }] })
  const peer = await api.commit('tok-bob', ws, [
    { op: 'entity.create', entity_id: 'feedback', type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: 'b',
      payload: { kind: 'note', target: { entity_id: 'agenda' }, body: '方案已经更新了，周四几点开始？' } },
  ])
  expect(peer.status, JSON.stringify(peer)).toBe('accepted')
  await openWorkspacePage(page, alice, ws.workspace_id)
  await page.getByTestId('aiws-note-replies-agenda').click()
  const dialog = page.getByRole('dialog', { name: '讨论' })
  const original = dialog.locator('.aiws-thread-origin .aiws-note-body')
  await expect(original).toHaveText(body)
  expect(await original.evaluate(el => el.scrollHeight <= el.clientHeight)).toBe(true)
  await expect(dialog.getByRole('log').locator('[data-self=false]')).toContainText('周四几点开始？')
  const input = dialog.getByLabel('评论内容')
  await input.fill('周四下午两点。')
  await input.press('Shift+Enter')
  await input.pressSequentially('14:00')
  await input.press('Enter')
  await expect(dialog.locator('[data-self=true] .aiws-note-body')).toHaveJSProperty('textContent', '周四下午两点。\n14:00')
  await expect(input).toBeFocused()
  await expect(input).toHaveValue('')
  await input.press('Escape')
  await expect(dialog).toHaveCount(0)
})

test('a record discussion respects table filters and retains a concurrent resolution draft', async ({ api, page }) => {
  const ws = await api.sample(alice, 'Record discussion ' + Date.now())
  const made = await api.commit(alice, ws, [{
    op: 'entity.create', entity_id: 'review', parent_id: 'surface-main-content', order_key: 'zz', type_id: 'buckyos.annotation',
    payload: { kind: 'note', body: '准备复核', target: { entity_id: 'tasks', selector: { kind: 'table_record', record_id: 'task-40' } } },
  }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openWorkspacePage(page, alice, ws.workspace_id, 'surface-main')
  const open = page.getByTestId('aiws-cell-frame-cell-open-tasks').getByTestId('aiws-table-cell-open-tasks')
  await expect(open).toBeVisible()
  await expect(open.locator('.aiws-record-notes')).toHaveCount(0)
  const all = page.getByTestId('aiws-table-cell-all-tasks')
  await all.locator('.aiws-record-notes').click()
  const panel = page.getByTestId('aiws-annotations-filter')
  await expect(panel).toContainText('准备复核')
  await panel.getByText('写结论').click()
  const input = panel.getByLabel('结论', { exact: true })
  await input.fill('稍后复核')
  const other = await api.commit(alice, ws, [{
    op: 'entity.set_keys', entity_id: 'review', keys: [{ key: 'resolution', value: { text: '已经复核' }, expect: { rev: 0 } }],
  }])
  expect(other.status).toBe('accepted')
  await expect(panel.getByRole('alert')).toContainText('已经复核')
  await expect(input).toHaveValue('稍后复核')
  await panel.getByText('确认保留我的输入').click()
  await panel.getByText('保存', { exact: true }).click()
  await expect(panel.locator('.aiws-note-result')).toContainText('稍后复核')
  await panel.getByTestId('aiws-annotations-filter-clear').click()
  await all.getByTestId('aiws-table-menu-cell-all-tasks').click()
  await page.getByTestId('aiws-ctl-menu-table-layout-cards').click()
  await expect(all.locator('.aiws-record-notes.is-card')).toContainText('稍后复核')
})

test('an image can stand alone, retries keep the draft and the note can be edited after posting', async ({ page, api }) => {
  const ws = await api.freeCanvas(alice, 'Photo note ' + Date.now())
  const cfg = await api.commit(alice, ws, [
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { toolbar: { zones: { quick: { items: [{ action: 'note' }] } } } } },
  ])
  expect(cfg.status).toBe('accepted')
  await openWorkspacePage(page, alice, ws.workspace_id)
  await page.getByTestId('aiws-start-note').click()
  const draft = page.getByTestId('aiws-note-draft')
  const editor = draft.locator('textarea')
  await expect(editor).toBeFocused()
  await expect(editor).toHaveAttribute('maxlength', '4000')
  const save = draft.getByTestId('aiws-note-draft-save')
  await expect(save).toBeDisabled()
  await draft.getByRole('button', { name: '薄荷绿' }).click()
  const file = draft.locator('input[type=file]')
  await editor.fill('先保留这句')
  await file.setInputFiles({ name: 'broken.png', mimeType: 'image/png', buffer: Buffer.from('invalid') })
  await save.click()
  await expect(draft.getByRole('alert')).toBeVisible()
  await expect(editor).toHaveValue('先保留这句')
  await editor.fill('')
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
  await file.setInputFiles({ name: 'view.png', mimeType: 'image/png', buffer: png })
  await save.click()
  const dialog = page.getByTestId('aiws-discussion')
  await expect(dialog.getByTestId('aiws-note-photo').locator('img')).toBeVisible()
  const notes = (await api.outline(alice, ws.workspace_id)).filter(e => e.view_type === 'note')
  expect(notes).toHaveLength(1)
  const id = notes[0].source_id
  const source = (await api.read(alice, ws.workspace_id, id)).content.payload
  expect(source).toMatchObject({ body: '', style: { color: '#c8efca' }, notify_all: true })
  const photo = await api.read(alice, ws.workspace_id, source.image_ref.entity_id)
  expect(photo.type_id).toBe('buckyos.asset-ref')
  expect(photo.content.payload).toMatchObject({ file_name: 'view.png', media_type: 'image/png' })
  await dialog.getByRole('button', { name: '编辑便签' }).click()
  await dialog.getByLabel('便签内容').fill('新照片')
  await dialog.getByRole('button', { name: '天空蓝' }).click()
  await dialog.getByText('保存', { exact: true }).click()
  await expect(dialog.locator('.aiws-thread-origin .aiws-note-body')).toHaveText('新照片')
  await dialog.getByTestId('aiws-annotations-filter-clear').click()
  const card = page.getByTestId('aiws-note-' + id)
  await expect(card.getByTestId('aiws-note-photo').locator('img')).toBeVisible()
  await expect(card).toHaveCSS('background-color', 'rgb(198, 231, 252)')

  await api.rpc(alice, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'comment'] }] })
  await openWorkspacePage(page, 'tok-bob', ws.workspace_id)
  await card.locator('.aiws-note-more').click()
  const attachment = dialog.getByTestId('aiws-note-photo')
  await expect(attachment.locator('img')).toBeVisible()
  await api.rpc(alice, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: source.image_ref.entity_id, deny: ['read'] }] })
  await expect(attachment).toHaveText('图片不可用')
  await expect(card.getByTestId('aiws-note-photo').locator('img')).toHaveCount(0)
  await expect(dialog.locator('.aiws-thread-origin .aiws-note-body')).toHaveText('新照片')
})

test.describe('wall composer on a phone', () => {
  test.use({ userAgent, viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, hasTouch, isMobile })
  test('one text field, six paper colors, stable checklist, replies and a photo-only post', async ({ api, page }) => {
    const ws = await api.rpc(alice, 'ws.create', { title: '小组讨论' })
    const target = { entity_id: 'wall' }
    const seed = await api.rpc(alice, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch, protocol_version: '1.3', idempotency_key: 'wall-input', session_id: 'wall-input', operations: [
      { op: 'entity.create', entity_id: 'board-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'board', title: '便签' } },
      { op: 'entity.create', entity_id: 'board', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '便签', content_folder_id: 'board-content' } },
      { op: 'entity.create', entity_id: 'wall', type_id: 'buckyos.container', parent_id: 'board', order_key: 'a',
        placement: { x: 0, y: 0, w: 720, h: 580, viewport: { anchor: 'top-left', device: 'phone', w: 720, h: 580, fill: 'primary' } },
        payload: { kind: 'sticky-note-wall', layout: { mode: 'free' }, title: '便签墙' } },
      { op: 'entity.set_props', entity_id: 'board', key: 'config', props: { default_note_wall: target, extend_to_edges: target } },
    ] })
    expect(seed.status, JSON.stringify(seed)).toBe('accepted')
    await openWorkspacePage(page, alice, ws.workspace_id)
    await page.getByTestId('aiws-wall-add').tap()
    const draft = page.getByTestId('aiws-note-draft')
    const input = draft.locator('textarea')
    await expect(input).toBeFocused()
    await expect(draft.locator('.aiws-note-colors button')).toHaveCount(6)
    await input.fill('明早集合！\n七点半在楼下等。')
    await draft.getByRole('button', { name: '天空蓝' }).tap()
    await expect(draft.getByRole('checkbox')).toBeChecked()
    await page.screenshot({ path: 'test-results/trip-evidence/note-compose.png' })
    await draft.getByText('加清单').tap()
    await draft.getByPlaceholder('清单项 1').fill('带水杯')
    await draft.getByText('添加一项').tap()
    await draft.getByPlaceholder('清单项 2').fill('带帽子')
    await draft.getByRole('button', { name: '贴上墙' }).tap()
    await expect(draft).toHaveCount(0)
    const wall = page.getByTestId('aiws-note-wall-wall')
    const card = wall.locator('.aiws-paper').filter({ hasText: '明早集合！' })
    await expect(card.locator('.aiws-note-summary strong')).toHaveText('明早集合！')
    await expect(card).toHaveCSS('background-color', 'rgb(198, 231, 252)')
    await card.getByRole('checkbox', { name: '带帽子' }).tap()
    await expect(card.getByRole('checkbox', { name: '带帽子' })).toBeChecked()
    await card.getByRole('button', { name: '0 条回复' }).tap()
    const dialog = page.getByTestId('aiws-discussion')
    await expect(dialog.getByLabel('评论内容')).toBeFocused()
    await dialog.getByLabel('评论内容').fill('我会提前到。')
    await dialog.getByTestId('aiws-annotation-save').tap()
    await expect(dialog.getByRole('log')).toContainText('我会提前到。')
    await expect(dialog.getByTestId('aiws-wall-pin')).toBeVisible()
    await page.screenshot({ path: 'test-results/trip-evidence/note-discussion.png' })
    await dialog.getByRole('button', { name: '编辑便签' }).tap()
    await dialog.getByPlaceholder('清单项 2').fill('带遮阳帽')
    await dialog.getByText('保存', { exact: true }).tap()
    await expect(dialog.getByRole('checkbox', { name: '带遮阳帽' })).toBeChecked()
    await dialog.getByTestId('aiws-annotations-filter-clear').tap()
    await expect(card.getByRole('button', { name: '1 条回复' })).toBeVisible()
    await page.getByTestId('aiws-wall-add').tap()
    const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
    await draft.locator('input[type=file]').setInputFiles({ name: 'photo.png', mimeType: 'image/png', buffer: png })
    await draft.getByRole('button', { name: '贴上墙' }).tap()
    await expect(wall.getByTestId('aiws-note-photo').locator('img')).toBeVisible()
    await expect(wall.locator('.aiws-paper')).toHaveCount(2)
  })
})
