import { devices, type Page } from '@playwright/test'
import { test, expect, fitAll, openWorkspacePage, setCanvasMode, type Api } from './fixtures'

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
const alice = 'tok-alice', bob = 'tok-bob'
const members = ['alice', 'bob', 'foot', 'dave', 'eve', ''].map((user_id, i) => ({ name: '甲乙丙丁戊己'[i], ...(user_id ? { user_id } : {}) }))
const ref = (entity_id: string, record_id: string) => ({ entity_id, version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } })
const places = ['河边', '展览', '原推荐店', '车站东口寿司店'].map((title, i) => ({
  record_id: 'p' + (i + 1), values: { title, lat: 35 + i * 0.01, lon: 135.78 - i * 0.019, category: i > 1 ? 'food' : 'sight', tags: i ? '市区' : '河畔' },
}))
const item = (i: number, title: string, date: string, values: object) => ({ record_id: 'i' + i, values: { title, date, order: i, audience: 'all', ...values } })
const plan = [
  item(0, '飞往目的地', 'D0', { time: '09:15', needs_booking: true }),
  item(1, '入住酒店', 'D0', { period: 'evening', needs_booking: true }),
  item(2, '河边赏樱', 'D1', { period: 'morning', duration_min: 180, place: ref('places', 'p1'), route: 'A', audience: 'members', members: ['alice', 'bob'] }),
  item(3, '参观展览', 'D1', { period: 'morning', place: ref('places', 'p2'), route: 'B', audience: 'members', members: ['foot', 'dave'], needs_booking: true }),
  item(4, '商店街', 'D1', { period: 'morning', location_text: '京都商店街', route: 'C', audience: 'members', members: ['eve'], member_names: '己' }),
  item(5, '原推荐店', 'D1', { period: 'noon', place: ref('places', 'p3'), choice: ref('choices', 'g1') }),
  item(6, '车站东口寿司店', 'D1', { period: 'noon', place: ref('places', 'p4'), choice: ref('choices', 'g1') }),
  item(7, '再去河边集合', 'D1', { time: '15:00', place: ref('places', 'p1') }),
  item(8, '远足', 'D2', { period: 'morning', duration_min: 180, choice: ref('choices', 'g2') }),
  item(9, '参观庭园', 'D2', { period: 'morning', duration_min: 180, choice: ref('choices', 'g2') }),
]
async function create(api: Api, empty = false) {
  const trip = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip', title: 'T1 ' + Date.now(),
    data: { destination: { name: 'Kyoto' }, members, ...(empty ? {} : { dates: { start_date: '2027-03-24', end_date: '2027-03-26' } }) },
  })
  expect(trip.workspace_id, JSON.stringify(trip)).toBeTruthy()
  const info = await api.rpc(alice, 'ws.get_info', { workspace_id: trip.workspace_id })
  expect(info.settings.default_surface).toBe('page-itinerary')
  expect(info.settings.tags).toEqual(['旅游'])
  const ws = { workspace_id: String(trip.workspace_id), epoch: String(info.epoch) }
  if (empty) return ws
  const insert = (source_id: string, records: unknown[]) => ({ op: 'table.insert_records', source_id, records })
  const result = await api.commit(alice, ws, [
    insert('places', places), insert('choices', [{ record_id: 'g1', values: { title: '午餐' } }, { record_id: 'g2', values: { title: '游览' } }]),
    insert('plan', plan),
    insert('bookings', [{ record_id: 'flight', values: { title: '机票', status: 'partial', date: '2027-03-24', members: ['alice', 'bob', 'foot', 'dave'], assignee: ['bob'] } },
      { record_id: 'hotel', values: { title: '酒店', status: 'booked', date: '2027-03-24', currency: 'JPY', paid: 60000, members: ['alice', 'bob', 'foot', 'dave', 'eve'], member_names: '己' } }]),
    insert('booking-links', ['flight', 'hotel'].map((order, i) => ({ record_id: 'link' + i, values: { title: order, booking: ref('bookings', order), item: ref('plan', 'i' + i), nights: i + 1 } }))),
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  console.log('T1', JSON.stringify({ ...ws, plan: plan.map(r => r.record_id), places: places.map(r => r.record_id) }))
  return ws
}
const day = (page: Page) => page.getByTestId('aiws-schedule-day')
const pin = (page: Page, id: string) => page.locator('[data-proj="places-map~pin~places/' + id + '"]')
const picture = (page: Page, name: string) => page.screenshot({ path: 'test-results/trip-evidence/' + name + '.png' })

test.describe.configure({ mode: 'parallel' })

test('TR00–04, O01, B01, C07 · real template, isolated sources, projected visits and stable pages', async ({ api, page }) => {
  test.setTimeout(110000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const ws = await create(api)
  const blank = await create(api, true)
  expect((await api.table(alice, blank.workspace_id, { source_id: 'plan' })).rows).toHaveLength(0)
  const info = () => api.rpc(alice, 'ws.get_info', { workspace_id: ws.workspace_id })
  const count = (await info()).head_seq
  await page.clock.setFixedTime(new Date('2027-03-25T14:50:00+09:00'))
  await openWorkspacePage(page, alice, ws.workspace_id)
  await expect(day(page)).toBeVisible()
  await day(page).selectOption('D1')
  await expect(pin(page, 'p1')).toHaveCount(1)
  await expect(pin(page, 'p2')).toHaveCount(1)
  const table = page.getByTestId('aiws-block-overview-table')
  await expect(table).toContainText('再去河边集合')
  await expect(table).not.toContainText('飞往目的地')
  await picture(page, 'overview')
  await page.getByTestId('aiws-schedule-now').click()
  await expect(page.getByTestId('aiws-schedule-go-i7')).toContainText('15:00')
  await page.getByTestId('aiws-schedule-go-i7').click()
  await day(page).selectOption('D2')
  await expect(table).toContainText('远足')
  await expect(pin(page, 'p2')).toHaveCount(0)
  await day(page).selectOption('D1')
  await expect(table).toContainText('再去河边集合')
  expect((await info()).head_seq).toBe(count)
  page.on('dialog', d => d.accept())
  await page.getByTestId('aiws-schedule-open').click()
  await expect(page.getByTestId('trip-day')).toContainText('2027-03-25')
  await expect(page.getByTestId('aiws-block-trip-day-1-plan')).toContainText('河边赏樱')
  await picture(page, 'day-1')
  await page.getByTestId('trip-day').getByText('Overview').click()
  await expect(day(page)).toHaveValue('D1')
  await page.getByTestId('aiws-schedule-open').click()
  await expect(page.getByTestId('trip-day')).toBeVisible()
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-prep')
  await expect(page.getByTestId('trip-start')).toHaveValue('2027-03-24')
  await picture(page, 'prepare')
  await fitAll(page)
  await expect(page.getByTestId('aiws-cal-itinerary-1')).toContainText('再去河边集合')
  const cal = await page.getByTestId('aiws-cal-head-itinerary-1').boundingBox()
  if (!cal) throw new Error('Missing calendar')
  await page.mouse.click(cal.x + cal.width / 3, cal.y + cal.height / 2)
  await expect(page.getByTestId('aiws-data-body-itinerary-1')).toHaveAttribute('data-active', 'true')
  await picture(page, 'calendar')
  await expect(page.getByTestId('trip-calendar-day')).toContainText('D0')
  await page.getByTestId('trip-calendar-day').click()
  await expect(day(page)).toHaveValue('D0')
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-prep')
  await page.getByTestId('trip-start').fill('2027-03-26')
  await page.getByTestId('trip-save').click()
  await expect.poll(async () => (await api.table(alice, ws.workspace_id, { source_id: 'trip' })).rows[0].values.start_date).toBe('2027-03-26')
  expect((await api.table(alice, ws.workspace_id, { source_id: 'bookings' })).rows[0].values.date).toBe('2027-03-24')
  await page.getByTestId('trip-memory').click()
  await expect(page.getByTestId('trip-publish')).toBeVisible()
  await picture(page, 'memory')
  expect((await info()).settings.default_surface).toBe('page-itinerary')
  const pages = (await api.rpc(alice, 'doc.outline', { workspace_id: ws.workspace_id })).entities.filter((e: { kind: string }) => e.kind === 'surface')
  expect(pages).toHaveLength(7)
  const cover = await api.uploadAsset(alice, ws.workspace_id, PNG)
  const saved = await api.commit(alice, ws, [{ op: 'entity.set_props', entity_id: 'root', key: 'config', props: { cover: { object_id: cover.object_id } } }])
  expect(saved.status).toBe('accepted')
  await page.getByTestId('trip-publish-home').click()
  await expect.poll(async () => (await info()).settings.default_surface).toBe('page-memory')
  await expect.poll(async () => (await api.table(alice, ws.workspace_id, { source_id: 'todos' })).rows.find(r => r.record_id === 'memory')?.values.status).toBe('done')
  const home = (await api.rpc(bob, 'ws.list', {})).workspaces.find((w: { workspace_id: string }) => w.workspace_id === ws.workspace_id)
  expect(home.tags).toEqual(['旅游'])
  expect(home.cover.object_id).toBe(cover.object_id)
  await openWorkspacePage(page, bob, ws.workspace_id)
  await expect(page.getByTestId('trip-publish')).toBeVisible()
  await openWorkspacePage(page, bob, ws.workspace_id, 'trip-day-1')
  await expect(page.getByTestId('trip-day')).toContainText('2027-03-27')
})

test.describe('M01–02', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })
  test('phone companion changes views on D1 without changing the shared document', async ({ api, page }) => {
    const ws = await create(api)
    const before = (await api.rpc(bob, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq
    await openWorkspacePage(page, bob, ws.workspace_id)
    await day(page).selectOption('D1')
    await expect(pin(page, 'p1')).toHaveCount(1)
    await page.waitForTimeout(500)
    await picture(page, 'phone')
    await page.locator('[data-proj="places-map~num~places/p1"]').tap()
    await expect(page.getByTestId('aiws-stop-i2')).toBeVisible()
    const visible = await api.table(bob, ws.workspace_id, { source_id: 'places' })
    expect(visible.rows.map((row: { record_id: string }) => row.record_id).sort()).toEqual(places.map(row => row.record_id))
    await page.getByTestId('aiws-stop-i7').tap()
    await expect(page.getByTestId('aiws-table-card').filter({ hasText: '再去河边集合' })).toBeVisible()
    await expect(day(page)).toHaveValue('D1')
    await picture(page, 'phone-plan')
    expect((await api.rpc(bob, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq).toBe(before)
    await page.getByTestId('aiws-schedule-switch').tap()
    for (const [width, height] of [[320, 640], [844, 390]]) {
      await page.setViewportSize({ width, height })
      await expect(day(page)).toHaveValue('D1')
      await expect(page.getByTestId('aiws-schedule-switch')).toBeInViewport()
      await picture(page, 'phone-' + width)
    }
  })
})


test('TR12 · clone and package round trip retain local references', async ({ api }) => {
  const { workspace_id } = await create(api)
  const clone = await api.rpc(alice, 'ws.clone', { workspace_id })
  const exported = await api.rpc(alice, 'doc.export', { workspace_id, mode: 'share', self_contained: true })
  const imported = await api.importPackage(alice, await api.download(exported.download), 'new')
  for (const copy of [clone, imported]) {
    expect(copy.workspace_id, JSON.stringify(copy)).toBeTruthy()
    expect(copy.workspace_id).not.toBe(workspace_id)
    const read = async (id: string) => (await api.read(alice, copy.workspace_id, id)).content.payload
    expect((await api.rpc(alice, 'ws.get_info', { workspace_id: copy.workspace_id })).settings.default_surface).toBe('page-itinerary')
    expect((await read('overview-table')).source_ref.entity_id).toBe('plan')
    expect((await read('photos')).bindings.items.entity_id).toBe('plan')
    expect((await read('plan')).base_date.ref.entity_id).toBe('trip')
    expect((await read('page-itinerary')).config.toolbar.zones.quick.items[0].target.entity_id).toBe('photos-d')
    expect((await api.table(alice, copy.workspace_id, { source_id: 'plan' })).rows).toHaveLength(10)
  }
})

async function resolveLunch(api: Api, page: Page, ws: { workspace_id: string }, photo: string) {
  await page.getByTestId('trip-quick').click()
  await page.getByTestId('trip-quick-record').selectOption('i5')
  await page.getByTestId('trip-quick-note').click()
  await page.getByTestId('aiws-note-draft').locator('textarea').fill('中午吃啥？')
  await page.getByTestId('aiws-note-draft-save').click()
  const panel = page.getByTestId('aiws-annotations-filter')
  await expect(panel).toContainText('中午吃啥')
  await panel.getByText('写结论').click()
  await panel.getByLabel('结论', { exact: true }).fill('12:30 车站东口集合')
  await panel.getByText('选地点或记录').click()
  await panel.getByTestId('aiws-record-option').filter({ hasText: '车站东口寿司店' }).first().click()
  await panel.getByText('保存', { exact: true }).click()
  await expect(page.locator('.aiws-paper')).toContainText('12:30 车站东口集合')
  const choice = async () => (await api.table(alice, ws.workspace_id, { source_id: 'choices' })).rows.find(r => r.record_id === 'g1')?.values.selected
  expect(await choice()).toBeFalsy()
  await panel.getByTestId('trip-adopt-i6').click()
  await expect.poll(choice).toMatchObject({ selector: { record_id: 'i6' } })
  await picture(page, photo)
}

test('B04–06 · lunch lives in one Notes thread, changes choice only with confirmation', async ({ api, page }) => {
  const ws = await create(api)
  page.on('dialog', d => d.accept())
  await openWorkspacePage(page, alice, ws.workspace_id)
  await day(page).selectOption('D1')
  await page.getByTestId('aiws-schedule-open').click()
  await expect(page.getByTestId('trip-day')).toBeVisible()
  await resolveLunch(api, page, ws, 'lunch')
  await openWorkspacePage(page, bob, ws.workspace_id, 'page-tips')
  await expect(page.locator('.aiws-paper')).toContainText('12:30 车站东口集合')
  await expect(page.locator('.aiws-paper a.aiws-navigate')).toHaveAttribute('href', /destination=35.03/)
})

async function dropMemory(page: Page, name: string, x: number) {
  const transfer = await page.evaluateHandle(async fileName => {
    const files = new DataTransfer()
    if (fileName.endsWith('.wav')) {
      const samples = Int16Array.from({ length: 16_000 }, (_, i) => Math.sin(i * Math.PI * 440 / 4000) * 6000)
      const parts = ['RIFF', new Uint32Array([36 + samples.byteLength]), 'WAVEfmt ', new Uint32Array([16]),
        new Uint16Array([1, 1]), new Uint32Array([8000, 16000]), new Uint16Array([2, 16]),
        'data', new Uint32Array([samples.byteLength]), samples]
      files.items.add(new File(parts, fileName, { type: 'audio/wav' }))
    } else {
      const canvas = document.createElement('canvas')
      canvas.width = 320
      canvas.height = 180
      const ctx = canvas.getContext('2d')!
      const stream = canvas.captureStream(20)
      const recorder = new MediaRecorder(stream, { mimeType: 'video/webm;codecs=vp8' })
      const chunks: Blob[] = []
      recorder.ondataavailable = e => chunks.push(e.data)
      const stopped = new Promise<void>(resolve => { recorder.onstop = () => resolve() })
      recorder.start()
      for (let frame = 0; frame < 30; frame++) {
        ctx.fillStyle = '#164349'
        ctx.fillRect(0, 0, 320, 180)
        ctx.fillStyle = '#ffffff'
        ctx.font = '24px sans-serif'
        ctx.fillText(fileName, 30 + frame, 90)
        await new Promise(resolve => setTimeout(resolve, 50))
      }
      recorder.stop()
      await stopped
      stream.getTracks().forEach(track => track.stop())
      files.items.add(new File(chunks, fileName, { type: 'video/webm' }))
    }
    return files
  }, name)
  for (const event of ['dragover', 'drop']) {
    await page.locator('.aiws-canvas-main').dispatchEvent(event, { dataTransfer: transfer, clientX: x, clientY: 1120 })
  }
  await transfer.dispose()
}

test('TR07, TR11 · only the linked to-do opens memories, shared audio and videos play after reopening before publication', async ({ api, page }) => {
  test.setTimeout(165000)
  await page.setViewportSize({ width: 2200, height: 1630 })
  const ws = await create(api, true)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-prep')
  const head = await page.getByTestId('aiws-todo-head-todos-1').boundingBox()
  if (!head) throw new Error('Missing to-do control')
  await page.mouse.click(head.x + head.width / 3, head.y + head.height / 2)
  await expect(page.getByTestId('aiws-data-body-todos-1')).toHaveAttribute('data-active', 'true')
  const detail = page.getByTestId('aiws-todo-detail-todos-1')
  await expect(page.locator('[data-proj="todos-1~title~tickets"]')).toBeVisible()
  await page.getByTestId('aiws-todo-scroll-todos-1').evaluate(el => { el.scrollTop = el.scrollHeight })
  const open = async (id: string) => {
    await page.locator(`[data-proj="todos-1~title~${id}"]`).click({ button: 'right' })
    await page.getByTestId('aiws-todo-itemmenu-todos-1').getByTestId('aiws-ctl-menu-detail').click()
    await expect(detail.getByTestId('aiws-todo-form-' + id)).toBeVisible()
  }
  await open('collect')
  await expect(detail.getByTestId('trip-memory')).toHaveCount(0)
  await detail.getByTestId('aiws-ctl-panel-close').click()
  await open('memory')
  await detail.getByTestId('trip-memory').click()
  await expect(page.getByTestId('trip-publish')).toBeVisible()
  expect((await api.rpc(alice, 'ws.get_info', { workspace_id: ws.workspace_id })).settings.default_surface).toBe('page-itinerary')
  expect((await api.table(alice, ws.workspace_id, { source_id: 'todos' })).rows.find(r => r.record_id === 'memory')?.values.status).toBe('todo')
  const media = [
    { name: 'river.wav', by: bob, x: 450, type: 'audio' },
    { name: 'group.webm', by: 'tok-foot', x: 1000, type: 'video' },
    { name: 'walk.webm', by: 'tok-foot', x: 1550, type: 'video' },
  ]
  const placed = async (name: string) => {
    const items = await api.outline(alice, ws.workspace_id)
    const asset = items.find(e => e.type_id === 'buckyos.asset-ref' && !e.deleted && e.name === name)
    return asset && items.find(e => e.parent_id === 'page-memory' && !e.deleted && e.source_id === asset.entity_id)
  }
  for (const [i, m] of media.entries()) {
    if (m.by !== media[i - 1]?.by) {
      await openWorkspacePage(page, m.by, ws.workspace_id, 'page-memory')
      await expect(page.getByTestId('trip-publish')).toBeVisible()
      await setCanvasMode(page, 'edit')
    }
    await dropMemory(page, m.name, m.x)
    await expect.poll(async () => (await placed(m.name))?.entity_id, { timeout: 45000, message: m.name }).toBeTruthy()
  }
  const blocks = await Promise.all(media.map(m => placed(m.name)))
  const video = (await api.read(alice, ws.workspace_id, blocks[1].source_id)).content.payload
  expect((await api.rpc(alice, 'asset.rate', { workspace_id: ws.workspace_id, object_id: video.object_id, value: 5 })).ok).toBe(true)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-memory')
  await expect(page.getByTestId('trip-publish')).toBeVisible()
  await setCanvasMode(page, 'view')
  await fitAll(page)
  for (const [i, m] of media.entries()) {
    const { entity_id, placement } = blocks[i]
    expect(await placed(m.name)).toMatchObject({ entity_id, placement })
    const block = page.getByTestId('aiws-canvas-block-' + entity_id)
    await block.dblclick()
    const inline = block.getByTestId('aiws-media-inline')
    await expect(inline).toHaveAttribute('data-renderer', m.type)
    await expect.poll(() => inline.locator(m.type).evaluate((el: HTMLMediaElement) => el.currentTime)).toBeGreaterThan(0)
    await block.getByTestId('aiws-media-stop').click()
  }
})

test('B01–03, C01–08 · two members share a day, a check-in, one original and stable highlights', async ({ api, page, browser }) => {
  test.setTimeout(155000)
  const ws = await create(api)
  const peer = await browser.newPage({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 }, timezoneId: 'Asia/Tokyo' })
  for (const p of [page, peer]) p.on('dialog', d => d.accept())
  try {
    await Promise.all([openWorkspacePage(page, alice, ws.workspace_id), openWorkspacePage(peer, 'tok-foot', ws.workspace_id)])
    const head = async () => (await api.rpc(alice, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq
    const before = await head()
    await day(page).selectOption('D2')
    await day(peer).selectOption('D1')
    await expect(pin(peer, 'p1')).toBeVisible()
    await expect(page.getByTestId('aiws-block-overview-table')).toContainText('远足')
    await expect(day(page)).toHaveValue('D2')
    await picture(page, 'owner-d2')
    await picture(peer, 'companion-d1')
    expect(await head()).toBe(before)
    await peer.getByTestId('trip-quick').tap()
    await peer.getByTestId('trip-quick-record').selectOption('i7')
    const input = peer.getByTestId('trip-quick-files')
    const listing = () => api.rpc(alice, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos-d', places: 'places', items: 'plan', footprints: 'footprints' })
    await input.setInputFiles({ name: 'bridge.png', buffer: PNG, mimeType: 'image/png' })
    await expect.poll(async () => (await listing()).members?.['bridge.png']?.item).toBe('i7')
    await input.setInputFiles({ name: 'again.png', buffer: PNG, mimeType: 'image/png' })
    await expect(peer.locator('.aiws-trip-menu')).toContainText('again.png · done')
    const { members } = await listing()
    expect(Object.keys(members)).toEqual(['bridge.png'])
    expect(members['bridge.png'].place).toBe('p1')
    await peer.getByTestId('aiws-notice').filter({ hasText: '已在目录里' }).getByText('关闭').tap()
    await peer.getByTestId('trip-quick-footprint').tap()
    const form = peer.getByTestId('trip-footprint')
    await expect(form.getByTestId('footprint-place')).toHaveValue('河边')
    await form.locator('select').first().selectOption('checkin')
    await form.locator('input[type=datetime-local]').fill('2027-03-25T15:05')
    await form.getByTestId('footprint-save').tap()
    await expect(form).toBeHidden()
    const visits = (await api.table(alice, ws.workspace_id, { source_id: 'footprints' })).rows
    expect(visits).toHaveLength(1)
    expect(visits[0].values).toMatchObject({ attribution: 'self', added_by: 'foot', item: { selector: { record_id: 'i7' } } })
    await day(page).selectOption('D1')
    await expect(page.getByTestId('aiws-map-sticker-places/p1')).toBeVisible()
    await picture(page, 'bridge')
    const together = async (id: string, result: string) => Promise.all([page, peer].map(async p => {
      await p.getByTestId(id).click()
      await expect(p.getByTestId(result)).toBeVisible({ timeout: 20000 })
      await expect(p.getByTestId('aiws-status-detail')).toBeHidden()
    }))
    await peer.getByTestId('aiws-schedule-filters').tap()
    await together('aiws-schedule-open', 'trip-day')
    const pages = async () => (await api.rpc(alice, 'doc.outline', { workspace_id: ws.workspace_id })).entities.filter((e: { kind: string }) => e.kind === 'surface')
    expect(await pages()).toHaveLength(6)
    await resolveLunch(api, page, ws, 'shared-lunch')
    await openWorkspacePage(peer, 'tok-foot', ws.workspace_id, 'page-tips')
    await expect(peer.locator('.aiws-paper')).toContainText('12:30 车站东口集合')
    await picture(peer, 'shared-notes')
    const beforeTime = (await api.table(bob, ws.workspace_id, { source_id: 'plan' })).rows.find(r => r.record_id === 'i7')!
    const edit = await api.commit(bob, ws, [
      { op: 'entity.create', entity_id: 'bridge-note', type_id: 'buckyos.richtext', name: '集合', parent_id: 'trip-day-1-content', order_key: 'f',
        payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'bridge' }, content: [{ type: 'text', text: '靠桥集合' }] }] } } },
      { op: 'entity.create', entity_id: 'bridge-view', type_id: 'buckyos.cell', parent_id: 'trip-day-1', order_key: 'f', payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'bridge-note' } } },
      { op: 'table.set_values', source_id: 'plan', values: [{ record_id: 'i7', field_id: 'time', value: '15:10', expect: { rev: beforeTime.revs.time } }] },
    ])
    expect(edit.status, JSON.stringify(edit)).toBe('accepted')
    await openWorkspacePage(page, alice, ws.workspace_id)
    await day(page).selectOption('D1')
    await page.getByTestId('aiws-schedule-open').click()
    await expect(page.getByTestId('aiws-block-bridge-view')).toContainText('靠桥集合')
    await expect(page.getByTestId('aiws-block-trip-day-1-plan')).toContainText('15:10')
    await expect(page.getByTestId('aiws-block-trip-day-1-photos').getByRole('button', { name: 'bridge.png', exact: true })).toBeVisible()
    await expect(page.locator('.aiws-paper')).toContainText('12:30 车站东口集合')
    await picture(page, 'day-reused')
    await peer.setViewportSize({ width: 1440, height: 900 })
    await Promise.all([openWorkspacePage(page, alice, ws.workspace_id, 'page-prep'), openWorkspacePage(peer, 'tok-foot', ws.workspace_id, 'page-prep')])
    await expect(page.getByTestId('trip-start')).toHaveValue('2027-03-24')
    if (await page.getByTestId('aiws-side-close').isVisible()) await page.getByTestId('aiws-side-close').click()
    await picture(page, 'shared-prep')
    await page.getByTestId('trip-start').fill('2027-03-26')
    await page.getByTestId('trip-save').click()
    await expect.poll(async () => (await api.table(alice, ws.workspace_id, { source_id: 'trip' })).rows[0].values.start_date).toBe('2027-03-26')
    expect((await api.table(alice, ws.workspace_id, { source_id: 'bookings' })).rows[0].values.date).toBe('2027-03-24')
    expect((await api.table(alice, ws.workspace_id, { source_id: 'footprints' })).rows[0].values.occurred_at).toBe(visits[0].values.occurred_at)
    expect((await api.table(alice, ws.workspace_id, { source_id: 'todos' })).rows.filter(r => r.record_id.startsWith('review-'))).toHaveLength(2)
    await together('trip-memory', 'trip-publish')
    expect(await pages()).toHaveLength(7)
    await page.getByTestId('trip-suggest').click()
    await expect(page.getByTestId('trip-review')).toContainText('bridge.png')
    await page.getByTestId('trip-add-picks').click()
    await expect(page.getByRole('button', { name: 'bridge.png' })).toBeVisible()
    await picture(page, 'selected')
    const picks = async () => (await api.read(alice, ws.workspace_id, 'page-memory-highlights')).content.payload.config.picks
    const saved = await picks()
    expect((await api.rpc(bob, 'asset.rate', { workspace_id: ws.workspace_id, object_id: members['bridge.png'].object_id, value: 5 })).ok).toBe(true)
    expect(saved).toEqual([{ object_id: members['bridge.png'].object_id, group: 'p1', manual: true }])
    const cover = await api.uploadAsset(alice, ws.workspace_id, Buffer.concat([PNG, Buffer.from('cover-' + ws.workspace_id)]))
    const published = await api.commit(alice, ws, [{ op: 'entity.set_props', entity_id: 'root', key: 'config', props: { cover: { object_id: cover.object_id } } }])
    expect(published.status).toBe('accepted')
    await page.getByTestId('trip-publish-home').click()
    await expect.poll(async () => (await api.rpc(bob, 'ws.get_info', { workspace_id: ws.workspace_id })).settings.default_surface).toBe('page-memory')
    await openWorkspacePage(peer, bob, ws.workspace_id)
    await expect(peer.getByRole('button', { name: 'bridge.png', exact: true })).toBeVisible()
    await picture(peer, 'revisit')
    await openWorkspacePage(page, bob, ws.workspace_id, 'page-prep')
    await page.getByTestId('trip-memory').click()
    await expect(page.getByTestId('trip-publish')).toBeVisible()
    expect(await picks()).toEqual(saved)
    console.log('Day & Memory', JSON.stringify({ id: ws.workspace_id, before, original: members['bridge.png'].object_id, visit: visits[0].record_id, picks: saved.length }))
  } finally { await peer.close() }
})

test('A02, B07–09 · partial ticket coverage, a shared hotel bill and an isolated voucher', async ({ api, page }) => {
  const ws = await create(api)
  const { workspace_id } = ws
  const voucher = await api.uploadAsset(alice, workspace_id, Buffer.concat([PNG, Buffer.from('private-' + workspace_id)]))
  const made = await api.commit(alice, ws, [
    { op: 'entity.create', entity_id: 'private-dir', type_id: 'buckyos.container', parent_id: 'data', order_key: 'p', name: 'Private', payload: { kind: 'folder', title: 'Private' } },
    { op: 'table.insert_records', source_id: 'expenses', records: [{ record_id: 'lodging', values: { title: '两晚房费', booking: ref('bookings', 'hotel'), currency: 'JPY', paid: 60000, budget: 65000 } }] },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const acl = await api.rpc(alice, 'acl.set', { workspace_id, changes: [{ subject: '@companions', resource: 'private-dir',
    deny: ['read', 'append', 'update', 'delete', 'export', 'structure', 'comment'] }] })
  expect(acl.ok, JSON.stringify(acl)).toBe(true)
  const added = await api.commit(alice, ws, [{ op: 'entity.create', entity_id: 'proof', type_id: 'buckyos.dir', parent_id: 'private-dir', order_key: 'q', name: 'Sealed',
    payload: { members: { 'private.png': { kind: 'file', object_id: voucher.object_id } } } }])
  expect(added.status).toBe('accepted')
  const get = (who: string, route: string) => fetch(api.base + '/' + route + '/' + workspace_id + '/' + voucher.object_id, { headers: { authorization: 'Bearer ' + who } })
  expect((await get(alice, 'asset')).ok).toBe(true)
  for (const route of ['asset', 'repr']) expect([403, 404]).toContain((await get(bob, route)).status)
  expect((await api.rpc(bob, 'dir.list', { workspace_id, entity_id: 'proof' })).ok).toBe(false)
  const transfer = async () => (await api.table(alice, workspace_id, { source_id: 'bookings' })).rows.find(r => r.record_id === 'flight')!
  const flight = await transfer()
  expect((await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'bookings', values: [
    { record_id: 'flight', field_id: 'assignee', value: ['foot'], expect: { rev: flight.revs.assignee } },
  ] }])).status).toBe('accepted')
  await openWorkspacePage(page, bob, workspace_id, 'page-bookings')
  await expect(page.getByTestId('trip-need-i0')).toContainText('戊, 己')
  await expect(page.getByTestId('trip-need-i0')).toContainText('foot')
  await expect(page.getByTestId('trip-need-i1')).toContainText('已订齐')
  await expect(page.getByTestId('trip-need-i3')).toContainText('未预订')
  await expect(page.getByTestId('trip-orders')).toContainText('预算 65000 · 实付 60000')
  await picture(page, 'bookings')
  await openWorkspacePage(page, alice, workspace_id)
  await day(page).selectOption('D1')
  const table = page.getByTestId('aiws-block-overview-table')
  await expect(table).toContainText('参观展览')
  const move = (await api.table(alice, workspace_id, { source_id: 'plan' })).rows.find(r => r.record_id === 'i3')!
  expect((await api.commit(bob, ws, [{ op: 'table.set_values', source_id: 'plan', values: [
    { record_id: 'i3', field_id: 'date', value: 'D2', expect: { rev: move.revs.date } },
  ] }])).status).toBe('accepted')
  await expect(table).not.toContainText('参观展览')
  await expect(pin(page, 'p2')).toHaveCount(0)
  await day(page).selectOption('D2')
  await expect(table).toContainText('参观展览')
  await expect(pin(page, 'p2')).toHaveCount(1)
  expect((await api.table(alice, workspace_id, { source_id: 'itinerary-events' })).rows).toHaveLength(0)
})
