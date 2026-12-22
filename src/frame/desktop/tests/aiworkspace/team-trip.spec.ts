import { addFootprint, ndn } from 'buckyos'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { renderPackage } from './print-package'
import { devices, type Page } from '@playwright/test'
import { test, expect, asUser, expectAllCommitted, postPhoneComment, fitAll, mainMenu, openPhoneMenu, openWorkspacePage, phoneRow, setCanvasMode, workspacePage, Api } from './fixtures'

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
const alice = 'tok-alice', bob = 'tok-bob'
const members = ['alice', 'bob', 'foot', 'dave', 'eve', ''].map((user_id, i) => ({ name: '甲乙丙丁戊己'[i], ...(user_id ? { user_id } : {}) }))
const ref = (entity_id: string, record_id: string) => ({ entity_id, version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } })
const places = ['河边', '展览', '原推荐店', '车站东口寿司店'].map((title, i) => ({
  record_id: 'p' + (i + 1), values: { title, lat: 35 + i * 0.01, lon: 135.78 - i * 0.019, category: i > 1 ? 'food' : 'sight', tags: i ? '市区' : '河畔' },
}))
const item = (i: number, title: string, date: string, values: object) => ({ record_id: 'i' + i, values: { title, date, sort_key: (i + 11).toString(36), order: i, audience: 'all', ...values } })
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
async function create(api: Api, empty = false, dates?: { start_date: string; end_date: string }, roster = members) {
  const trip = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip', title: 'T1 ' + Date.now(),
    data: { destination: { name: dates ? 'México' : 'Kyoto' }, members: roster, ...(dates ? { dates } : empty ? {} : { dates: { start_date: '2027-03-24', end_date: '2027-03-26' } }) },
  })
  expect(trip.workspace_id, JSON.stringify(trip)).toBeTruthy()
  const info = await api.rpc(alice, 'ws.get_info', { workspace_id: trip.workspace_id })
  expect(info.settings.default_surface).toBe('page-prep')
  expect(info.settings.tags).toEqual(['旅游'])
  const ws = { workspace_id: String(trip.workspace_id), epoch: String(info.epoch) }
  if (empty) return ws
  const insert = (source_id: string, records: unknown[]) => ({ op: 'table.insert_records', source_id, records })
  const result = await api.commit(alice, ws, [
    insert('places', places), insert('choices', [{ record_id: 'g1', values: { title: '午餐' } }, { record_id: 'g2', values: { title: '游览' } }]),
    insert('plan', plan),
    { op: 'table.set_values', source_id: 'choices', values: [{ record_id: 'g2', field_id: 'selected', value: ref('plan', 'i8'), expect: { rev: 0 } }] },
    insert('bookings', [{ record_id: 'flight', values: { title: '机票', status: 'partial', date: '2027-03-24', members: ['alice', 'bob', 'foot', 'dave'], assignee: ['bob'] } },
      { record_id: 'hotel', values: { title: '酒店', status: 'booked', date: '2027-03-24', currency: 'JPY', paid: 60000, members: ['alice', 'bob', 'foot', 'dave', 'eve'], member_names: '己' } }]),
    insert('booking-links', ['flight', 'hotel'].map((order, i) => ({ record_id: 'link' + i, values: { title: order, booking: ref('bookings', order), item: ref('plan', 'i' + i), nights: i + 1 } }))),
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  console.log('T1', JSON.stringify({ ...ws, plan: plan.map(r => r.record_id), places: places.map(r => r.record_id) }))
  return ws
}
const control = (page: Page, id: string) => page.getByTestId('aiws-block-' + id).frameLocator('iframe.aiws-html-frame')
const bar = (page: Page) => control(page, 'trip-bar')
const day = (page: Page) => bar(page).getByTestId('aiws-schedule-day')
const schedule = (page: Page, name: string) => bar(page).getByTestId('aiws-schedule-' + name)
const notesWall = (page: Page) => page.getByTestId('aiws-note-wall-notes-wall')
const openPhoneFilters = async (page: Page) => {
  await schedule(page, 'members').tap()
  await expect(schedule(page, 'filters')).toBeInViewport({ ratio: 0.99 })
  await schedule(page, 'filters').tap()
}
const outlineItem = (page: Page, id: string) => page.getByTestId('aiws-phone-outline-' + id)
const openOutline = async (page: Page) => {
  await phoneRow(page).getByTestId('mobile-header-list').tap()
  await expect(page.getByTestId('aiws-phone-tree')).toHaveAttribute('data-custom', 'true')
}
const selectRange = async (page: Page, key: string, current?: string) => {
  await openOutline(page)
  if (current) await expect(outlineItem(page, current)).toHaveAttribute('aria-current', 'location')
  await outlineItem(page, key).tap()
  await expect(page.getByTestId('aiws-phone-tree')).toHaveCount(0)
}
const controller = (page: Page) => control(page, 'overview-table')
const itinerary = (page: Page) => controller(page).getByTestId('trip-itinerary')
const stations = (page: Page) => itinerary(page).locator('.plan-route .item[data-id]')
const planDay = (page: Page) => controller(page).getByTestId('trip-choose-day')
const choosePlanDay = async (page: Page, key: string) => {
  await planDay(page).tap()
  const banner = (await controller(page).locator('header').boundingBox())!
  const picker = (await controller(page).getByRole('dialog').boundingBox())!
  expect(picker.y).toBeCloseTo(banner.y + banner.height, 0)
  await controller(page).getByTestId('trip-day-' + key).tap()
  await expect(planDay(page)).toContainText(key)
}
const pick = async (page: Page, id: string, phone = false) => {
  if (phone) await phoneRow(page).getByTestId('mobile-header-title-button').tap()
  else await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-item-' + id).getByRole('menuitem').click()
  await expect(page.getByTestId('aiws-surface-list')).toHaveCount(0)
}
const showBlock = async (page: Page, id: string) => {
  await phoneRow(page).getByTestId('mobile-header-list').tap()
  const objects = page.getByTestId('aiws-phone-tree-objects')
  if (await objects.isVisible()) await objects.tap()
  await page.getByTestId('aiws-phone-object-' + id).tap()
  await expect(page.getByTestId('aiws-floating-' + id)).toBeVisible()
}
const pin = (page: Page, id: string) => page.locator('[data-proj="places-map~pin~places/' + id + '"]')
const picture = (page: Page, name: string) => page.screenshot({ animations: 'disabled', path: (manual ? 'test-results/trip-manual/' : 'test-results/trip-evidence/') + name + '.png' })

const manual = process.env.AIWS_MANUAL_PIKG
test.describe.configure({ mode: manual ? 'default' : 'parallel' })
test.beforeAll(async () => {
  const api = new Api()
  const pkg_id = 'team-trip.buckyos.bns.did'
  const library = async (token: string) => (await api.rpc(token, 'ext.list_library', {})).packages
  const version = manual ? process.env.AIWS_MANUAL_VERSION : process.env.AIWS_E2E_PACKAGE_VERSION
  if (!version) throw new Error('Set AIWS_E2E_PIKG and AIWS_E2E_PACKAGE_VERSION or AIWS_MANUAL_PIKG and AIWS_MANUAL_VERSION')
  if (manual) {
    expect(await library(alice)).toEqual([])
    const pikg = await api.bind(alice, 'exports', 'install.pikg', readFileSync(manual))
    const result = await api.rpc('tok-alice-cli', 'ext.install', { pikg })
    expect(result.pkg_id, JSON.stringify(result)).toBe(pkg_id)
    expect(await library(bob)).toEqual([])
  }
  expect(await library(alice)).toContainEqual(expect.objectContaining({ pkg_id, version }))
})

const sceneInput = (page: Page, id: string) => page.getByTestId('aiws-scene-input-' + id)
const nextStep = (page: Page) => page.getByTestId('aiws-scene-next').click()
const previousStep = (page: Page) => page.getByTestId('aiws-scene-back').click()
async function startBrief(page: Page, destination: string) {
  await asUser(page, alice)
  await page.goto('/workspace')
  await page.getByTestId('aiws-new').click()
  await page.getByTestId('aiws-template-category-travel').click()
  await expect(page.getByTestId('aiws-template-sample')).toHaveCount(0)
  await page.getByTestId('aiws-template-lib-team-trip.buckyos.bns.did-team-trip').click()
  await expect(page.getByTestId('aiws-scene-progress')).toHaveText('第 1 步，共 4 步')
  await sceneInput(page, 'destination').fill(destination)
  await sceneInput(page, 'month').fill('2027-04')
  await sceneInput(page, 'days').fill('0')
  await nextStep(page)
  await expect(page.getByTestId('aiws-scene-problem-days')).toBeVisible()
  await sceneInput(page, 'days').fill('5')
  const capture = destination === '京都和大阪' || page.viewportSize()?.width === 320
  if (capture) await picture(page, 'wizard-destination-' + page.viewportSize()?.width)
  await nextStep(page)
  await sceneInput(page, 'team_size').fill('四大一小，可能再加一人')
  await sceneInput(page, 'team_type').fill('家庭游，有老人和婴儿，少走台阶')
  if (capture) await picture(page, 'wizard-team-' + page.viewportSize()?.width)
  await nextStep(page)
  await expect(page.getByTestId('aiws-scene-progress')).toHaveText('第 3 步，共 4 步')
}

async function creationRequests(page: Page) {
  const zone = await page.context().newPage()
  await zone.goto('/workspace')
  const messages = await zone.evaluate(async () => {
    if (!(await indexedDB.databases()).some(db => db.name === 'messagehub-prototype-v1')) return []
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const req = indexedDB.open('messagehub-prototype-v1')
      req.onsuccess = () => resolve(req.result)
      req.onerror = () => reject(req.error)
    })
    return new Promise<string[]>((resolve, reject) => {
      const read = db.transaction('state').objectStore('state').get('snapshot')
      read.onsuccess = () => {
        const groups: { content: { content?: string } }[][] = Object.values(read.result.messages)
        resolve(groups.flat().map(m => m.content.content || '').filter(text => text.includes('[aiworkspace context]')))
      }
      read.onerror = () => reject(read.error)
    })
  })
  await zone.close()
  return messages
}

test('Team trip wizard · direct creation preserves the brief, manual currency and booking defaults', async ({ page, api }) => {
  await startBrief(page, '京都和大阪')
  const currency = sceneInput(page, 'currency')
  await expect(currency).toHaveCount(0)
  await sceneInput(page, 'accounting-on').check()
  await expect(currency).toHaveValue('JPY')
  await picture(page, 'wizard-accounting')
  await currency.selectOption('CNY')
  await nextStep(page)
  await expect(page.getByTestId('aiws-scene-progress')).toHaveText('第 4 步，共 4 步')
  await sceneInput(page, 'note').fill('中午留出午睡时间')
  await previousStep(page)
  await expect(currency).toHaveValue('CNY')
  await nextStep(page)
  await expect(sceneInput(page, 'note')).toHaveValue('中午留出午睡时间')
  for (const text of ['京都和大阪', '2027-04', '5', '四大一小', '有老人和婴儿', '需要记账', 'CNY']) {
    await expect(page.getByTestId('aiws-scene-review')).toContainText(text)
  }
  await page.getByTestId('aiws-template-workspace-title').fill('Kyoto trip')
  await picture(page, 'wizard-review')
  await page.getByTestId('aiws-scene-create').click()
  await expect(page.getByTestId('aiws-workspace')).toBeVisible({ timeout: 30_000 })
  const workspace_id = await page.getByTestId('aiws-workspace').getAttribute('data-workspace-id')
  const info = await api.rpc(alice, 'ws.get_info', { workspace_id })
  expect(info.title).toBe('Kyoto trip')
  expect(info.settings.default_surface).toBe('page-prep')
  expect(info.template_data.schema).toBe('https://ndn.buckyos.org/schemas/team-trip/v0.json')
  const trip = (await api.table(alice, workspace_id!, { source_id: 'trip' })).rows[0].values
  expect(trip).toMatchObject({ accounting: 'on', currency: 'CNY', note: '中午留出午睡时间', month: '2027-04', days: '5', start_date: '', end_date: '' })
  expect((await api.table(alice, workspace_id!, { source_id: 'roster' })).rows).toHaveLength(0)
  for (const id of ['bookings', 'expenses']) {
    const table = (await api.read(alice, workspace_id!, id)).content
    expect(table.fields.find((f: { field_id: string }) => f.field_id === 'currency').default).toBe('CNY')
  }
  await expect(page.getByTestId('aiws-jarvis')).toHaveCount(0)
  expect(await creationRequests(page)).toEqual([])
  await pick(page, 'page-bookings')
  await expect(page.getByTestId('aiws-flow-open-expenses-1')).toBeVisible()
  await page.getByTestId('aiws-flow-open-coverage').click()
  await expect(control(page, 'coverage').getByTestId('trip-currency')).toContainText('CNY')
})

test('Team trip wizard · Agent receives the actual workspace, all requirements and no stale currency', async ({ page, api }) => {
  await startBrief(page, 'Tokyo')
  await sceneInput(page, 'accounting-on').check()
  await expect(sceneInput(page, 'currency')).toHaveValue('JPY')
  await previousStep(page)
  await previousStep(page)
  await sceneInput(page, 'destination').fill('巴黎')
  await nextStep(page)
  await nextStep(page)
  await expect(sceneInput(page, 'currency')).toHaveValue('EUR')
  await sceneInput(page, 'accounting-off').check()
  await nextStep(page)
  await sceneInput(page, 'note').fill('喜欢蓝色的水彩插画')
  const seed = page.getByTestId('aiws-scene-seed')
  await page.getByText('查看给 Agent 的任务').click()
  await expect(seed).toBeVisible()
  for (const text of ['巴黎', '2027-04', '"days": "5"', '四大一小', '家庭游', '"accounting": "off"', '蓝色的水彩插画', 'places', 'plan', '路线素材', '视觉风格']) {
    await expect(seed).toContainText(text)
  }
  await expect(seed).not.toContainText('currency')
  const preview = await seed.innerText()
  await page.getByTestId('aiws-scene-agent').click()
  const workspace = page.getByTestId('aiws-workspace')
  await expect(workspace).toBeVisible({ timeout: 30_000 })
  const id = (await workspace.getAttribute('data-workspace-id'))!
  await expect(page.getByTestId('aiws-jarvis-conversation')).toBeVisible()
  expect(page.url()).not.toContain('conversation=')
  const messages = await creationRequests(page)
  expect(messages).toHaveLength(1)
  expect(messages[0]).toContain(preview)
  expect(messages[0]).toContain('obj://aiworkspace/' + id)
  const jobs = (await api.table(alice, id, { source_id: 'prep_jobs' })).rows
  expect(jobs).toHaveLength(1)
  expect(jobs[0].values).toMatchObject({ kind: 'full', state: 'sent', author: 'alice' })
  expect(messages[0]).toContain('request: ' + jobs[0].record_id)
  expect((await api.table(alice, id, { source_id: 'plan' })).rows).toHaveLength(0)
  expect((await api.rpc(alice, 'ws.get_info', { workspace_id: id })).title).toBe('巴黎之旅')
  const bookings = (await api.read(alice, id, 'bookings')).content
  expect(bookings.fields.map((f: { field_id: string }) => f.field_id)).not.toContain('currency')
  expect(JSON.stringify(bookings.payload.config)).not.toMatch(/"(currency|paid|quote)"/)
  expect((await api.table(alice, id, { source_id: 'trip' })).rows[0].values).toMatchObject({ accounting: 'off', currency: '' })
  await page.getByTestId('aiws-jarvis-close').click()
  await pick(page, 'page-bookings')
  await expect(page.getByTestId('aiws-cell-frame-bookings-1')).toBeAttached()
  await expect(page.getByTestId('aiws-flow-open-expenses-1')).toHaveCount(0)
  await expect(page.getByTestId('aiws-block-expenses-1')).toHaveCount(0)
  await page.getByTestId('aiws-card-add').click()
  const draft = page.getByTestId('aiws-table-new-form')
  await draft.getByTestId('aiws-record-field-title').locator('input').fill('巴黎旅馆')
  await page.getByTestId('aiws-table-record-add').click()
  await expect(draft).toHaveCount(0)
  await page.locator('.aiws-table-card').getByText('巴黎旅馆').click()
  const order = page.getByTestId('aiws-order-source')
  await expect(page.getByTestId('aiws-record-field-paid')).toHaveCount(0)
  await order.getByTestId('aiws-link-order').click()
  await order.getByTestId('aiws-order-json').fill(JSON.stringify({
    site: 'hotel.example.org', order_id: 'ROOM-42', placed_on: '2027-02-03', status: 'placed',
    items: [{ name: 'Chambre', quantity: 1 }], total: { currency: 'EUR', amount: 61005 },
  }))
  await order.getByTestId('aiws-order-preview').click()
  await expect(order.getByTestId('aiws-order-confirm')).toBeVisible()
  await expect(order.getByTestId('aiws-order-paid')).toHaveCount(0)
  await expect(order).not.toContainText(/total|EUR|61005/)
  await order.getByTestId('aiws-order-confirm').click()
  await expect(order.locator(':scope > details > summary')).toContainText('placed')
  await order.locator(':scope > details > summary').click()
  await expect(order.locator('pre')).not.toContainText(/total|EUR|61005/)
  expect((await api.table(alice, id, { source_id: 'bookings' })).rows[0].values).not.toHaveProperty('paid')
})

test('Team trip wizard · retrying a failed Agent message reuses the workspace', async ({ page }) => {
  await startBrief(page, '京都')
  await nextStep(page)
  let creations = 0
  page.on('request', request => {
    if (request.postData()?.includes('ext.create_from_template')) creations++
  })
  await page.evaluate(() => {
    const put = IDBObjectStore.prototype.put
    IDBObjectStore.prototype.put = function (snapshot, key) {
      const request = put.call(this, snapshot, key)
      if (this.transaction.db.name === 'messagehub-prototype-v1' && key === 'snapshot'
          && JSON.stringify(snapshot.messages).includes('[aiworkspace context]')) {
        IDBObjectStore.prototype.put = put
        this.transaction.abort()
      }
      return request
    }
  })
  await page.getByTestId('aiws-scene-agent').click()
  await expect(page.getByTestId('aiws-scene-pending')).toBeVisible()
  await page.getByRole('button', { name: '重新发送' }).click()
  const workspace = page.getByTestId('aiws-workspace')
  await expect(workspace).toBeVisible({ timeout: 30_000 })
  expect(creations).toBe(1)
  const messages = await creationRequests(page)
  expect(messages).toHaveLength(1)
  expect(messages[0]).toContain('obj://aiworkspace/' + await workspace.getAttribute('data-workspace-id'))
})

test.describe('Team trip wizard · phone', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 320, height: 700 } })
  test('ambiguous destinations need a currency, both actions fit', async ({ page }) => {
    await startBrief(page, '新加坡、吉隆坡')
    await sceneInput(page, 'accounting-on').check()
    await expect(sceneInput(page, 'currency')).toHaveValue('')
    await nextStep(page)
    await expect(page.getByTestId('aiws-scene-problem-currency')).toBeVisible()
    await sceneInput(page, 'currency').selectOption('SGD')
    await nextStep(page)
    for (const id of ['aiws-scene-agent', 'aiws-scene-create']) {
      const button = page.getByTestId(id)
      await expect(button).toBeInViewport({ ratio: 1 })
      expect((await button.boundingBox())!.height).toBeGreaterThanOrEqual(44)
    }
    await picture(page, 'wizard-phone')
  })
})

test('TR00–04, O01, B01, C07 · real template, isolated sources, projected visits and stable pages', async ({ api, page }) => {
  test.setTimeout(110000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const ws = await create(api)
  const blank = await create(api, true)
  expect((await api.table(alice, blank.workspace_id, { source_id: 'plan' })).rows).toHaveLength(0)
  const info = () => api.rpc(alice, 'ws.get_info', { workspace_id: ws.workspace_id })
  const count = (await info()).head_seq
  await page.clock.setFixedTime(new Date('2027-03-25T14:50:00+09:00'))
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
  await expect(day(page)).toBeVisible()
  await day(page).selectOption('D1')
  await expect(pin(page, 'p1')).toHaveCount(1)
  await expect(pin(page, 'p2')).toHaveCount(1)
  await expect(itinerary(page)).toContainText('再去河边集合')
  await expect(itinerary(page)).not.toContainText('飞往目的地')
  await picture(page, 'overview')
  await bar(page).getByTestId('aiws-schedule-now').click()
  await expect(bar(page).getByTestId('aiws-schedule-go-i7')).toContainText('15:00')
  await bar(page).getByTestId('aiws-schedule-go-i7').click()
  await day(page).selectOption('D2')
  await expect(itinerary(page)).toContainText('远足')
  await expect(itinerary(page)).not.toContainText('参观庭园')
  await expect(pin(page, 'p2')).toHaveCount(0)
  await day(page).selectOption('D1')
  await expect(itinerary(page)).toContainText('再去河边集合')
  expect((await info()).head_seq).toBe(count)
  page.on('dialog', d => d.accept())
  await bar(page).getByTestId('aiws-schedule-open').click()
  await expect(control(page, 'trip-day-1-nav').getByTestId('trip-day')).toContainText('2027-03-25')
  await expect(page.getByTestId('aiws-block-trip-day-1-plan')).toContainText('河边赏樱')
  expect((await info()).head_seq).toBe(count + 1)
  await picture(page, 'day-1')
  await pick(page, 'page-itinerary')
  await expect(day(page)).toHaveValue('D1')
  await bar(page).getByTestId('aiws-schedule-open').click()
  await expect(control(page, 'trip-day-1-nav').getByTestId('trip-day')).toBeVisible()
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-prep')
  await expect(control(page, 'organizer').getByTestId('trip-start')).toHaveValue('2027-03-24')
  expect((await info()).head_seq).toBe(count + 1)
  await picture(page, 'prepare')
  await fitAll(page)
  await expect(page.getByTestId('aiws-cal-itinerary-1')).toContainText('再去河边集合')
  const cal = await page.getByTestId('aiws-cal-head-itinerary-1').boundingBox()
  if (!cal) throw new Error('Missing calendar')
  await page.mouse.click(cal.x + cal.width / 3, cal.y + cal.height / 2)
  await expect(page.getByTestId('aiws-data-body-itinerary-1')).toHaveAttribute('data-active', 'true')
  await picture(page, 'calendar')
  await expect(page.getByTestId('aiws-cal-head-itinerary-1').frameLocator('.aiws-context-action iframe').getByTestId('trip-calendar-day')).toContainText('D0')
  await page.getByTestId('aiws-cal-head-itinerary-1').frameLocator('.aiws-context-action iframe').getByTestId('trip-calendar-day').click()
  await expect(day(page)).toHaveValue('D0')
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-prep')
  await control(page, 'organizer').getByTestId('trip-start').fill('2027-03-26')
  await control(page, 'organizer').getByTestId('trip-save').click()
  await expect.poll(async () => (await api.table(alice, ws.workspace_id, { source_id: 'trip' })).rows[0].values.start_date).toBe('2027-03-26')
  expect((await api.table(alice, ws.workspace_id, { source_id: 'bookings' })).rows[0].values.date).toBe('2027-03-24')
  await control(page, 'finish-trip').getByTestId('trip-memory').click()
  await expect(control(page, 'page-memory-nav').getByTestId('trip-publish')).toBeVisible()
  expect((await info()).head_seq).toBe(count + 3)
  await picture(page, 'memory')
  expect((await info()).settings.default_surface).toBe('page-prep')
  const pages = (await api.rpc(alice, 'doc.outline', { workspace_id: ws.workspace_id })).entities.filter((e: { kind: string }) => e.kind === 'surface')
  expect(pages).toHaveLength(7)
  const cover = await api.uploadAsset(alice, ws.workspace_id, PNG)
  const saved = await api.commit(alice, ws, [{ op: 'entity.set_props', entity_id: 'root', key: 'config', props: { cover: { object_id: cover.object_id } } }])
  expect(saved.status).toBe('accepted')
  await control(page, 'page-memory-nav').getByTestId('trip-publish-home').click()
  await expect.poll(async () => (await info()).settings.default_surface).toBe('page-memory')
  await expect.poll(async () => (await api.table(alice, ws.workspace_id, { source_id: 'todos' })).rows.find(r => r.record_id === 'memory')?.values.status).toBe('done')
  expect((await info()).head_seq).toBe(count + 5)
  const home = (await api.rpc(bob, 'ws.list', {})).workspaces.find((w: { workspace_id: string }) => w.workspace_id === ws.workspace_id)
  expect(home.tags).toEqual(['旅游'])
  expect(home.cover.object_id).toBe(cover.object_id)
  await openWorkspacePage(page, bob, ws.workspace_id)
  await expect(control(page, 'page-memory-nav').getByTestId('trip-publish')).toBeVisible()
  await openWorkspacePage(page, bob, ws.workspace_id, 'trip-day-1')
  await expect(control(page, 'trip-day-1-nav').getByTestId('trip-day')).toContainText('2027-03-27')
})

test.describe('M01–02', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })

  test('phone safe areas keep the itinerary full height and the shortcut above the status row', async ({ api, page }) => {
    const ws = await create(api)
    await openWorkspacePage(page, bob, ws.workspace_id, 'page-itinerary')
    const list = itinerary(page)
    const quick = page.getByTestId('aiws-quick')
    const toolbar = page.getByTestId('aiws-floating-trip-bar')
    const status = page.getByTestId('aiws-status-row')
    await expect(list).toBeVisible()
    for (const bottom of [34, 0]) {
      await page.getByTestId('aiws-tab').evaluate((el, inset) => {
        el.style.setProperty('--buckyos-inset-top', '114px')
        el.style.setProperty('--buckyos-inset-bottom', inset + 'px')
      }, bottom)
      await expect(async () => {
        const row = (await status.boundingBox())!
        const plus = (await quick.boundingBox())!
        const bar = (await toolbar.boundingBox())!
        expect(row.y + row.height).toBeCloseTo(844 - bottom - 8, 0)
        expect(plus.y + plus.height).toBeLessThan(row.y)
        expect(bar.y + bar.height).toBeLessThanOrEqual(844 - bottom)
        const bounds = (await list.boundingBox())!
        expect(bounds.y + bounds.height).toBeCloseTo(844, 0)
        const css = await list.evaluate(el => getComputedStyle(el).getPropertyValue('--aiws-bottom-toolbar-inset'))
        expect(parseFloat(css)).toBeCloseTo(844 - bar.y, 0)
      }).toPass({ timeout: 5000 })
      await quick.tap()
      const menu = (await page.locator('.aiws-quick-menu').boundingBox())!
      expect(menu.y).toBeGreaterThanOrEqual(114)
      expect(menu.y + menu.height).toBeLessThan((await quick.boundingBox())!.y)
      await quick.tap()
    }
  })
  const mapTool = (page: Page, id: string) => page.getByTestId('aiws-map-' + id + '-places-map')
  test('a phone place link opens the fullscreen map with its actions and visits', async ({ api, page }) => {
    const ws = await create(api)
    const head = await api.headSeq(alice, ws.workspace_id)
    const viewer = 'tok-foot'
    await asUser(page, viewer)
    await page.goto(workspacePage(ws.workspace_id, 'page-itinerary') + '&block=places-map&record=p2&occ=place%3Aplaces')
    const detail = page.getByTestId('aiws-map-detail')
    await expect(page.getByTestId('aiws-control-page-places-map')).toBeVisible()
    await expect(detail).toHaveAttribute('data-record-id', 'p2')
    await expect(mapTool(page, 'add')).toHaveCount(0)
    await expect(page.getByTestId('aiws-html-active-trip-bar')).toHaveCount(1)
    await expect(page.getByTestId('aiws-html-active-overview-table')).toHaveCount(0)
    await expect(detail.getByTestId('aiws-map-action-set')).toBeVisible()
    await expect(detail.getByTestId('aiws-map-set-current')).toHaveCount(0)
    await page.getByTestId('aiws-panel-expand').tap()
    await detail.getByTestId('aiws-map-tab-itinerary').tap()
    await expect(detail.getByTestId('aiws-stop-i3')).toBeVisible()
    expect(await api.headSeq(alice, ws.workspace_id)).toBe(head)
    await detail.getByTestId('aiws-map-action-set').tap()
    await expect(detail.getByTestId('aiws-map-action-clear')).toBeVisible()
    const current = await api.table(viewer, ws.workspace_id, { source_id: 'current_activities' })
    expect(current.rows.map(row => row.values.item)).toMatchObject([{ selector: { record_id: 'i3' } }])
    expect(await api.headSeq(alice, ws.workspace_id)).toBe(head + 1)
    const revoked = await api.rpc(alice, 'acl.set', { workspace_id: ws.workspace_id, changes: [
      { subject: 'foot', resource: 'trip-bar', deny: ['read'] },
    ] })
    expect(revoked.ok, JSON.stringify(revoked)).toBe(true)
    await expect(page.getByTestId('aiws-html-active-trip-bar')).toHaveCount(0)
    await expect(detail.getByTestId('aiws-map-action-clear')).toHaveCount(0)
    await expect(detail).toHaveAttribute('data-record-id', 'p2')
  })
  for (const [width, height] of [[390, 844], [320, 700], [844, 390]]) {
    test(`phone companion opens the map and follows a stop at ${width} × ${height}`, async ({ api, page, browserName }) => {
      const rotate = browserName === 'webkit' && width > height
      if (!rotate) await page.setViewportSize({ width, height })
      if (width !== 390) {
        await page.emulateMedia({ colorScheme: 'dark' })
        await page.addInitScript(() => { if (window === top) localStorage.setItem('buckyos.prototype.theme.v1', 'dark') })
      }
      const ws = await create(api)
      const before = await api.headSeq(bob, ws.workspace_id)
      await openWorkspacePage(page, bob, ws.workspace_id, 'page-itinerary')
      if (rotate) await page.setViewportSize({ width, height })
      const map = page.getByTestId('aiws-floating-places-map')
      const toolbar = page.getByTestId('aiws-floating-trip-bar')
      const mode = schedule(page, 'switch')
      await expect(itinerary(page)).toBeVisible()
      const row = (await phoneRow(page).boundingBox())!
      const banner = controller(page).locator('header')
      await expect.poll(async () => (await banner.boundingBox())?.y).toBe(0)
      expect((await planDay(page).boundingBox())!.y).toBeGreaterThanOrEqual(row.y + row.height)
      await expect(mode).toHaveAccessibleName('地图')
      await expect(mode).toHaveText('')
      await expect(bar(page).locator('main')).toHaveCSS('box-shadow', 'none')
      await expect(bar(page).locator('main')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
      await expect(schedule(page, 'bar').locator(':scope > button')).toHaveCount(2)
      await expect(schedule(page, 'members')).toHaveCSS('border-width', '0px')
      await expect(mode).toHaveCSS('border-width', '0px')
      const glyph = mode.locator('svg path')
      await expect(glyph).toHaveCSS('stroke', 'rgb(255, 255, 255)')
      await expect(glyph).toHaveCSS('fill', await mode.evaluate(el => getComputedStyle(el).color))
      const list = itinerary(page)
      // Content reaches the bottom. The fade starts at the bot's center, even if the avatars move up.
      const bounds = (await list.boundingBox())!
      const bot = (await page.getByTestId('aiws-collab-jarvis').boundingBox())!
      expect(bounds.y + bounds.height).toBeCloseTo(height, 0)
      await expect(list).toHaveCSS('margin-bottom', '0px')
      const fade = height - (bot.y + bot.height / 2)
      await expect(list).toHaveCSS('mask-image', new RegExp(' ' + fade + 'px\\)$'))
      await expect(async () => {
        const inset = await list.evaluate(el => parseFloat(getComputedStyle(el).getPropertyValue('--aiws-bottom-toolbar-inset')))
        expect(inset).toBeCloseTo(height - (await toolbar.boundingBox())!.y, 0)
      }).toPass({ timeout: 5000 })
      // At the end of the list the last stop clears both floating controls.
      const plus = (await page.getByTestId('aiws-quick').boundingBox())!
      const end = await list.evaluate(el => {
        const top = el.scrollTop
        el.scrollTop = el.scrollHeight
        const bottom = el.lastElementChild!.getBoundingClientRect().bottom - el.getBoundingClientRect().top
        el.scrollTop = top
        return bottom
      })
      expect(bounds.y + end).toBeLessThanOrEqual(Math.min((await toolbar.boundingBox())!.y, plus.y))
      const mapIcon = await glyph.getAttribute('d')
      expect(mapIcon).toBeTruthy()
      await mode.tap()
      await expect(map).toBeVisible()
      const view = page.getByTestId('aiws-map-view-places-map')
      await expect.poll(() => view.boundingBox()).toEqual({ x: 0, y: 0, width, height })
      await expect(view.locator('.aiws-map-go')).toHaveCount(0)
      await expect(page.getByTestId('aiws-map-credit-places-map')).toBeInViewport()
      await expect(schedule(page, 'dates')).toHaveCount(0)
      await expect(toolbar).toHaveAttribute('data-anchor', 'bottom-left')
      await expect(mode).toHaveAccessibleName('行程路线')
      await expect(mode).toHaveText('')
      await expect(mode.locator('svg path')).toHaveCount(1)
      expect(await mode.locator('svg path').getAttribute('d')).not.toBe(mapIcon)
      await expect(day(page)).toHaveCount(0)
      await expect(page.locator('.aiws-reading-nav')).toHaveCount(0)
      await selectRange(page, 'D1', 'all')
      await openPhoneFilters(page)
      await schedule(page, 'member').selectOption('bob')
      await schedule(page, 'close').tap()
      await expect(pin(page, 'p1')).toBeVisible()
      const boxes = []
      for (const id of ['aiws-floating-trip-bar', 'aiws-quick', 'aiws-status-row']) {
        const el = page.getByTestId(id)
        await expect(el).toBeInViewport({ ratio: 0.99 })
        const box = (await el.boundingBox())!
        for (const other of boxes) expect(box.x + box.width <= other.x || other.x + other.width <= box.x ||
          box.y + box.height <= other.y || other.y + other.height <= box.y, id).toBe(true)
        boxes.push(box)
      }
      const [left, add, right] = boxes
      expect(left.width).toBeLessThan(160)
      expect(left.height).toBe(44)
      expect(left.y + left.height / 2).toBeCloseTo(right.y + right.height / 2, 0)
      expect(add.y + add.height).toBeLessThan(right.y)
      for (const id of ['zoomin', 'zoomout', 'fit', 'show-location']) {
        const button = mapTool(page, id)
        await expect(button).toBeInViewport({ ratio: 0.99 })
        await button.tap({ trial: true })
        const box = (await button.boundingBox())!
        expect(box.y, id).toBeGreaterThanOrEqual(row.y + row.height)
        expect(box.y + box.height <= add.y || box.x + box.width <= add.x || add.x + add.width <= box.x, id).toBe(true)
      }
      await expect(page.locator('.aiws-map-visit')).toHaveCount(2)
      const zoom = async () => Number(await page.getByTestId('aiws-map-places-map').getAttribute('data-zoom'))
      const fitted = await zoom()
      await mapTool(page, 'zoomin').tap()
      await expect.poll(zoom).toBeGreaterThan(fitted)
      await mapTool(page, 'zoomout').tap()
      await expect.poll(zoom).toBe(fitted)
      await picture(page, 'phone-' + width)
      await page.locator('[data-proj="places-map~num~places/p1"]').tap()
      await page.getByTestId('aiws-panel-expand').tap()
      await page.getByTestId('aiws-map-tab-itinerary').tap()
      await expect(page.getByTestId('aiws-stop-i2')).toBeVisible()
      const visible = await api.table(bob, ws.workspace_id, { source_id: 'places' })
      expect(visible.rows.map((row: { record_id: string }) => row.record_id).sort()).toEqual(places.map(row => row.record_id))
      await page.getByTestId('aiws-stop-i7').tap()
      const visit = stations(page).filter({ hasText: '再去河边集合' })
      await expect(visit.locator('.main-button')).toHaveAttribute('aria-expanded', 'true')
      await expect(visit.getByTestId('trip-map')).toBeInViewport()
      await expect(mode).toHaveAccessibleName('地图')
      await expect(page.getByTestId('aiws-table-chip')).toHaveCount(0)
      await expect(planDay(page)).toContainText('D1')
      await picture(page, 'phone-plan-' + width)
      await mode.tap()
      await expect(map).toBeVisible()
      await expect(mode).toHaveAccessibleName('行程路线')
      await selectRange(page, 'D1', 'D1')
      await phoneRow(page).getByTestId('mobile-header-back').tap()
      await expect(mode).toHaveAccessibleName('地图')
      await expect(planDay(page)).toContainText('D1')
      expect(await api.headSeq(bob, ws.workspace_id)).toBe(before)
    })
  }

  test('phone location waits for a tap, retries after denial and fits the trip again', async ({ api, page, context }) => {
    const ws = await create(api)
    const before = await api.headSeq(bob, ws.workspace_id)
    await context.grantPermissions([])
    await page.route('https://tile.openstreetmap.org/**', route => route.fulfill({ contentType: 'image/png', body: PNG }))
    await page.addInitScript(() => {
      if (window !== top) return
      const geo = navigator.geolocation
      const locate = geo.getCurrentPosition.bind(geo)
      geo.getCurrentPosition = (...args) => {
        performance.mark('getCurrentPosition')
        locate(...args)
      }
    })
    const requests = () => page.evaluate(() => performance.getEntriesByName('getCurrentPosition').length)
    await openWorkspacePage(page, bob, ws.workspace_id, 'page-itinerary')
    await schedule(page, 'switch').tap()
    const map = page.getByTestId('aiws-map-places-map')
    const locate = mapTool(page, 'show-location')
    const marker = mapTool(page, 'location')
    const error = map.getByRole('alert')
    await expect(pin(page, 'p2')).toBeVisible()
    const center = (await map.getAttribute('data-center'))!
    const zoom = (await map.getAttribute('data-zoom'))!
    expect(await requests()).toBe(0)
    await expect(marker).toHaveCount(0)
    await locate.tap()
    await expect(error).toContainText('请允许此网站使用位置')
    await expect(error).toBeInViewport({ ratio: 0.99 })
    expect((await error.boundingBox())!.y).toBeGreaterThanOrEqual((await phoneRow(page).boundingBox())!.height)
    await expect(marker).toHaveCount(0)
    await expect(map).toHaveAttribute('data-center', center)
    await context.grantPermissions(['geolocation'])
    await context.setGeolocation({ latitude: 35.001, longitude: 135.761 })
    await locate.tap()
    await expect(marker).toBeInViewport({ ratio: 0.99 })
    await expect(map).toHaveAttribute('data-center', '35.00100,135.76100')
    await expect(page.getByTestId('aiws-map-consent')).toHaveCount(0)
    await expect(error).toHaveCount(0)
    expect(await requests()).toBe(2)
    await mapTool(page, 'fit').tap()
    await expect(map).toHaveAttribute('data-center', center)
    await expect(map).toHaveAttribute('data-zoom', zoom)
    await page.setViewportSize({ width: 568, height: 320 })
    await expect(async () => {
      const location = (await locate.boundingBox())!
      const quick = (await page.getByTestId('aiws-quick').boundingBox())!
      expect(location.y + location.height).toBeLessThanOrEqual(quick.y)
    }).toPass({ timeout: 5000 })
    await locate.tap()
    await expect(map).toHaveAttribute('data-center', '35.00100,135.76100')
    expect(await api.headSeq(bob, ws.workspace_id)).toBe(before)
  })

  test('the places tab filters photo cards and centers the map without changing the daily route or fit', async ({ api, page }) => {
    const ws = await create(api, true)
    const place = (id: string) => ref('places', id)
    const photo = await api.read(alice, ws.workspace_id, 'art-arashiyama-cover')
    const rows = [
      { record_id: 'station', values: { title: '中央车站', category: 'transport', address: '站前广场北口', tags: '换乘，餐饮', lat: 35.006, lon: 135.752 } },
      { record_id: 'park', values: { title: '河畔公园', category: 'sight', address: '滨河路 12 号', tags: '赏樱、散步', lat: 35, lon: 135.74 } },
      { record_id: 'gallery', values: { title: '画廊', category: 'sight', address: '河街 8 号', tags: '散步,艺术', lat: 35.013, lon: 135.748 } },
      { record_id: 'temple', values: { title: '古寺', category: 'sight', address: '东山路 6 号', tags: '祈福 摄影', lat: 35.02, lon: 135.77 } },
      { record_id: 'cafe', values: { title: '茶馆', category: 'food', address: '河街 3 号', tags: '抹茶;河景，抹茶', note: '周一休息', lat: 35.003, lon: 135.764 } },
      { record_id: 'far', values: { title: '远郊小镇', category: 'sight', lat: 34, lon: 133,
        address: '奈良县东大寺参道南侧的游客服务中心', url: 'https://maps.app.goo.gl/trip', tags: '赏樱、摄影、艺术、河景、祈福' } },
      { record_id: 'unknown', values: { title: '待定民宿' } },
    ]
    const inserted = await api.commit(alice, ws, [
      { op: 'table.insert_records', source_id: 'places', records: rows },
      { op: 'table.insert_records', source_id: 'place_media', records: [
        { record_id: 'cover', values: { title: '车站封面', role: 'cover', place: place('station'), image: { entity_id: 'art-kyoto-hero' } } },
        { record_id: 'nara', values: { title: '小镇封面', role: 'cover', place: place('far'), image: { entity_id: 'art-nara-cover' } } },
        { record_id: 'inari', values: { title: '古寺封面', role: 'cover', place: place('temple'), image: { entity_id: 'art-inari-cover' } } },
      ] },
      { op: 'dir.set_member', entity_id: 'photos-d', name: 'tea.webp', member: { kind: 'file', object_id: photo.content.payload.object_id }, expect: { rev: 0 } },
      { op: 'table.insert_records', source_id: 'plan', records: [
        item(0, '抵达', 'D0', { place: place('station') }),
        item(1, '散步', 'D1', { place: place('park') }),
        item(2, '参观', 'D1', { parent: ref('plan', 'i1'), place: place('gallery') }),
        item(3, '登山', 'D1', { place: place('temple') }),
      ] },
    ])
    expect(inserted.status, JSON.stringify(inserted)).toBe('accepted')
    const { members } = await api.rpc(alice, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos-d' })
    const linked = await api.commit(alice, ws, [{ op: 'dir.link', entity_id: 'photos-d', name: 'tea.webp',
      expect: { rev: members['tea.webp'].rev }, link: { place: photoTarget('places', 'cafe') } }])
    expect(linked.status, JSON.stringify(linked)).toBe('accepted')
    const head = await api.headSeq(alice, ws.workspace_id)
    await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
    await expect(itinerary(page).locator('.visit-number')).toHaveText(['1', '1', '2'])
    await selectRange(page, 'D1', 'all')
    const cards = async () => {
      await openOutline(page)
      await expect(outlineItem(page, 'D1')).toHaveAttribute('aria-current', 'location')
      await expect(outlineItem(page, 'visit-i2-start')).toHaveCount(0)
      await expect(outlineItem(page, 'visit-i3-start').locator('b')).toHaveText('2')
      await page.getByRole('tab', { name: '地点列表' }).tap()
    }
    await cards()
    const cafe = outlineItem(page, 'place-cafe')
    const tree = page.getByTestId('aiws-phone-tree')
    const photos = tree.locator('[data-photo="true"]')
    const gallery = outlineItem(page, 'place-gallery')
    const park = outlineItem(page, 'place-park')
    const station = outlineItem(page, 'place-station')
    const candidates = tree.getByRole('button', { name: '候选', exact: true })
    const category = tree.getByRole('combobox', { name: '全部分类' })
    const date = tree.getByRole('combobox', { name: '全部日期' })
    await expect(photos).toHaveCount(rows.length)
    await expect(cafe.locator('strong')).toHaveText('茶馆')
    await expect(cafe.locator('.aiws-phone-card-caption')).not.toContainText(/候选|餐饮/)
    await expect(cafe.locator('.aiws-phone-card-badges [title="候选"]')).toBeVisible()
    await expect(cafe.locator('.aiws-phone-card-badges [title="餐饮"] svg')).toBeVisible()
    await expect(cafe).toHaveAccessibleName(/候选/)
    await expect(cafe).toHaveAccessibleName(/餐饮/)
    await expect(cafe.getByText('河街 3 号')).toBeVisible()
    await expect(cafe).toHaveAccessibleName(/河街 3 号/)
    await expect(cafe.getByText('#抹茶')).toBeVisible()
    await expect(cafe.getByText('#河景')).toBeVisible()
    expect((await category.locator('option[value^="tag-"]').allTextContents()).sort()).toEqual(
      ['#换乘', '#餐饮', '#赏樱', '#散步', '#艺术', '#祈福', '#摄影', '#抹茶', '#河景'].sort())
    await expect(gallery.locator('.aiws-phone-card-caption')).not.toContainText(/子活动|景点/)
    await expect(gallery.locator('.aiws-phone-card-badges [title="子活动"]')).toBeVisible()
    await expect(gallery).toHaveAccessibleName(/子活动/)
    await expect(gallery.locator('.aiws-phone-card-mark')).toHaveText('D1')
    await expect(gallery.locator('.aiws-phone-card-mark')).toHaveCSS('background-color', 'rgb(235, 138, 57)')
    await expect(station.locator('.aiws-phone-card-mark')).toHaveText('D0-1')
    const d1Stops = ['park', 'temple']
    for (const [i, id] of d1Stops.entries()) {
      await expect(outlineItem(page, 'place-' + id).locator('.aiws-phone-card-mark')).toHaveText('D1-' + (i + 1))
    }
    await expect(cafe.locator('.aiws-phone-card-mark')).toHaveCount(0)
    const far = outlineItem(page, 'place-far')
    for (const card of [station, cafe, far]) {
      await expect.poll(() => card.locator('img').evaluateAll(images => (images[0] as HTMLImageElement)?.naturalWidth ?? 0)).toBeGreaterThan(0)
    }
    await expect(far.getByText('maps.app.goo.gl')).toBeVisible()
    await expect(far.locator('.aiws-phone-card-labels > *')).toHaveText(['#赏樱', '#摄影', '#艺术', '#河景', '#祈福'])
    await expect(far).toHaveAccessibleName(/#祈福/)
    const box = (await far.boundingBox())!
    expect(box.y + box.height).toBeLessThan((await gallery.boundingBox())!.y)
    await expect(park.locator('.aiws-phone-card-photo > svg')).toBeVisible()
    await picture(page, 'map-place-list')
    await category.selectOption('tag-餐饮')
    await expect(photos).toHaveCount(1)
    await expect(station).toBeVisible()
    await category.selectOption('category-food')
    await expect(photos).toHaveCount(1)
    await expect(cafe).toBeVisible()
    await category.selectOption('')
    await tree.getByRole('button', { name: '行程中', exact: true }).tap()
    await expect(photos).toHaveCount(3)
    await picture(page, 'map-place-planned')
    await date.selectOption('day-D1')
    await expect(photos).toHaveCount(2)
    await category.selectOption('tag-散步')
    await expect(photos).toHaveCount(1)
    await expect(park).toBeVisible()
    await candidates.tap()
    await expect(photos).toHaveCount(1)
    await expect(gallery).toBeVisible()
    await category.selectOption('category-food')
    await expect(photos).toHaveCount(0)
    await expect(tree.getByRole('status')).toBeVisible()
    await date.selectOption('')
    await expect(photos).toHaveCount(1)
    await tree.getByRole('tab', { name: '行程大纲' }).tap()
    await expect(outlineItem(page, 'D1')).toHaveAttribute('aria-current', 'location')
    await tree.getByRole('tab', { name: '地点列表' }).tap()
    await expect(category).toHaveValue('category-food')
    await cafe.tap()
    const detail = page.getByTestId('aiws-map-detail')
    const map = page.getByTestId('aiws-map-places-map')
    await expect(tree).toHaveCount(0)
    await expect(mapTool(page, 'fit')).toHaveAccessibleName('适配当前行程')
    await expect(map).toHaveAttribute('data-center', '35.00300,135.76400')
    await expect(detail).toHaveCount(0)
    await expect(page.getByTestId('aiws-map-action-set')).toHaveCount(0)
    await expect(schedule(page, 'switch')).toHaveAccessibleName('行程路线')
    await expect(page.getByTestId('aiws-quick')).toBeInViewport()
    await mapTool(page, 'fit').tap()
    await expect(map).not.toHaveAttribute('data-center', '35.00300,135.76400')
    for (const [i, id] of d1Stops.entries()) {
      await expect(pin(page, id).locator('.aiws-map-visit-number')).toHaveText(String(i + 1))
    }
    await expect(page.locator('g[data-arrival]')).toHaveCount(1)
    const center = (await map.getAttribute('data-center'))!
    const zoom = (await map.getAttribute('data-zoom'))!
    expect(Number(zoom)).toBeGreaterThan(12)
    const candidate = (id: string) => page.locator('.aiws-map-candidate[data-place="' + id + '"]')
    await expect(candidate('station')).toHaveCount(0)
    await expect(candidate('gallery')).toBeInViewport()
    await expect(candidate('cafe')).toBeInViewport()
    await picture(page, 'map-place-pins')
    await candidate('cafe').tap()
    await expect(detail).toContainText('茶馆')
    await page.keyboard.press('Escape')
    await cards()
    await expect(candidates).toHaveAttribute('aria-pressed', 'true')
    await expect(category).toHaveValue('category-food')
    await category.selectOption('')
    await far.tap()
    await expect(map).toHaveAttribute('data-center', '34.00000,133.00000')
    await expect(map).toHaveAttribute('data-zoom', zoom)
    await expect(candidate('far')).toBeInViewport()
    await expect(detail).toHaveCount(0)
    await mapTool(page, 'fit').tap()
    await expect(map).toHaveAttribute('data-center', center)
    await expect(map).toHaveAttribute('data-zoom', zoom)
    await cards()
    await expect(outlineItem(page, 'place-unknown')).toBeDisabled()
    await expect(outlineItem(page, 'place-unknown')).toHaveAccessibleName(/暂无坐标/)
    await expect(outlineItem(page, 'place-unknown').locator('.aiws-phone-card-badges [title="未分类"]')).toHaveText('未分类')
    await expect(map).toHaveAttribute('data-center', center)
    await tree.getByRole('button', { name: '全部', exact: true }).tap()
    await station.tap()
    await expect(map).toHaveAttribute('data-center', '35.00600,135.75200')
    await expect(map).toHaveAttribute('data-zoom', zoom)
    await expect(detail).toHaveCount(0)
    await mapTool(page, 'fit').tap()
    await expect(candidate('station')).toHaveCount(0)
    await expect(map).toHaveAttribute('data-center', center)
    await schedule(page, 'switch').tap()
    await expect(planDay(page)).toContainText('D1')
    await schedule(page, 'switch').tap()
    await expect(page.locator('.aiws-map-visit-number')).toHaveText(['1', '2'])
    await expect(detail).toHaveCount(0)
    expect(await api.headSeq(alice, ws.workspace_id)).toBe(head)
  })

  test('place cards keep their filters and drop the thumbnail when album access ends', async ({ api, page }) => {
    await page.setViewportSize({ width: 320, height: 700 })
    await page.addInitScript(() => { if (window === top) localStorage.setItem('buckyos.prototype.theme.v1', 'dark') })
    const ws = await create(api)
    const { workspace_id } = ws
    const photo = await api.uploadAsset(alice, workspace_id, PNG)
    const file = { entity_id: 'photos-d', name: 'river.png' }
    const added = await api.commit(alice, ws, [
      { op: 'dir.set_member', ...file, member: { kind: 'file', object_id: photo.object_id }, expect: { rev: 0 } },
    ])
    expect(added.status).toBe('accepted')
    const { members } = await api.rpc(alice, 'dir.list', { workspace_id, entity_id: file.entity_id })
    const linked = await api.commit(alice, ws, [
      { op: 'dir.link', ...file, expect: { rev: members[file.name].rev }, link: { item: photoTarget('plan', 'i2') } },
    ])
    expect(linked.status, JSON.stringify(linked)).toBe('accepted')
    const open = async () => {
      await openWorkspacePage(page, bob, workspace_id, 'page-itinerary')
      await expect(itinerary(page)).toBeVisible()
      await openOutline(page)
      await page.getByRole('tab', { name: '地点列表' }).tap()
    }
    await open()
    const category = page.getByRole('combobox', { name: '全部分类' })
    await category.selectOption('category-sight')
    const card = outlineItem(page, 'place-p1')
    await expect(card.locator('img')).toBeVisible()
    const photoBox = (await card.locator('.aiws-phone-card-photo').boundingBox())!
    const captionBox = (await card.locator('.aiws-phone-card-caption').boundingBox())!
    const cardBox = (await card.boundingBox())!
    expect(photoBox.x + photoBox.width).toBeLessThanOrEqual(captionBox.x + 1)
    expect(captionBox.x + captionBox.width).toBeLessThanOrEqual(cardBox.x + cardBox.width + 1)
    const sight = card.locator('.aiws-phone-card-badges [title="景点"]')
    await expect(sight.locator('svg')).toBeVisible()
    await expect(card).toHaveAccessibleName(/景点/)
    const numbers = card.locator('.aiws-phone-card-mark')
    await expect(numbers).toHaveText(['D1-1', 'D1-3'])
    const lastNumber = (await numbers.last().boundingBox())!
    const badge = (await sight.boundingBox())!
    expect(lastNumber.y + lastNumber.height).toBeLessThan(badge.y)
    expect(lastNumber.x + lastNumber.width).toBeLessThanOrEqual(photoBox.x + photoBox.width)
    expect(badge.x).toBeGreaterThanOrEqual(photoBox.x)
    expect(badge.x + badge.width / 2).toBeLessThan(photoBox.x + photoBox.width / 2)
    expect(badge.y).toBeGreaterThan(photoBox.y + photoBox.height / 2)
    expect(badge.y + badge.height).toBeLessThanOrEqual(photoBox.y + photoBox.height + 1)
    await expect(card.getByText('#河畔')).toBeInViewport()
    await picture(page, 'map-place-narrow')
    await page.setViewportSize({ width: 844, height: 390 })
    await expect(category).toHaveValue('category-sight')
    await expect(card).toBeInViewport({ ratio: 0.98 })
    await picture(page, 'map-place-landscape')
    const acl = await api.rpc(alice, 'acl.set', { workspace_id, changes: [
      { subject: '@companions', resource: 'photos-d', deny: ['read', 'append', 'update', 'delete', 'export', 'structure', 'comment'] },
    ] })
    expect(acl.ok, JSON.stringify(acl)).toBe(true)
    await expect(card.locator('img')).toHaveCount(0)
    await open()
    await expect(card).toBeVisible()
    await expect(card.locator('.aiws-phone-card-photo > svg')).toBeVisible()
    await expect(card.locator('img')).toHaveCount(0)
    await card.tap()
    await expect(page.getByTestId('aiws-map-places-map')).toHaveAttribute('data-center', '35.00000,135.78000')
    await expect(page.getByTestId('aiws-map-detail')).toHaveCount(0)
  })

  test('station 4 and hotel 5 share a pin but keep their own stamp, photos, topics, visits and flag targets', async ({ api, page }) => {
    const ws = await create(api, true, { start_date: '2027-12-19', end_date: '2027-12-20' }, [...members, { name: '同行者', user_id: 'hiker' }])
    const { workspace_id } = ws
    const viewer = 'tok-foot'
    const place = (i: number) => ref('places', 'p' + i)
    const points = [[34.985, 135.758], [34.99, 135.773], [34.998, 135.762], [34.995, 135.785], [34.9951, 135.7851]]
    const titles = ['京都站', '三十三间堂', '鸭川', '清水寺', '东山酒店']
    const photos = ['kiyomizu', 'arashiyama', 'inari', 'nara']
    const files = await Promise.all(photos.map(async name => {
      const asset = await api.read(alice, workspace_id, 'art-' + name + '-cover')
      return { name: name + '.webp', id: asset.content.payload.object_id }
    }))
    const summary = (await api.table(alice, workspace_id, { source_id: 'trip' })).rows.find(row => row.record_id === 'summary')!
    const added = await api.commit(alice, ws, [
      { op: 'table.set_values', source_id: 'trip', values: [{ record_id: 'summary', field_id: 'status', value: 'travel', expect: { rev: summary.revs.status ?? 0 } }] },
      { op: 'table.insert_records', source_id: 'places', records: titles.map((title, i) => ({
        record_id: 'p' + (i + 1), values: { title, category: i === 4 ? 'lodging' : 'sight', lat: points[i][0], lon: points[i][1],
          ...(i >= 3 && { ext: { local_name: i === 3 ? 'Kiyomizu-dera' : 'Higashiyama Hotel' } }) },
      })) },
      { op: 'table.insert_records', source_id: 'place_media', records: [
        { record_id: 'cover', values: { title: '清水寺', place: place(4), role: 'cover', image: { entity_id: 'art-kiyomizu-cover' } } },
      ] },
      { op: 'table.insert_records', source_id: 'plan', records: [
        ...titles.slice(0, 4).map((title, i) => item(i + 1, i === 3 ? '参观清水寺' : title, 'D0', { place: place(i + 1), time: (10 + i) + ':00' })),
        item(5, '步行至酒店', 'D0', { kind: 'transport', origin: place(4), destination: place(5), method: 'walking', time: '16:15', walk: {
          input: JSON.stringify(['i5', 'walking', 'places', 'p4', 'places', 'p5', points.slice(3)]), metres: 82, seconds: 65,
          points: [points[3], [34.9953, 135.785], points[4]].map(([lat, lon]) => ({ lat, lon })),
        } }),
        item(6, '酒店入住', 'D0', { place: place(5), time: '16:30' }),
        item(7, '退房', 'D1', { place: place(5), time: '09:00' }),
      ] },
      ...files.map(({ name, id }) => ({ op: 'dir.set_member', entity_id: 'photos-d', name, member: { kind: 'file', object_id: id }, expect: { rev: 0 } })),
    ])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
    const listing = await api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'photos-d' })
    const links = await api.commit(alice, ws, files.map(({ name }, i) => ({
      op: 'dir.link', entity_id: 'photos-d', name, expect: { rev: listing.members[name].rev },
      link: i === 0 ? { place: photoTarget('places', 'p4') } : { item: photoTarget('plan', ['','i6','i5','i4'][i]) },
    })))
    expect(links.status, JSON.stringify(links)).toBe('accepted')
    const peer = await api.commit('tok-hiker', ws, [addFootprint('footprints', ndn.buildFootprint({
      actor: 'did:bns:hiker', kind: 'checkin', stamp: (await api.uploadAsset('tok-hiker', workspace_id, PNG)).object_id, place: { name: titles[4] },
    }), { place: place(5) })])
    expect(peer.status, JSON.stringify(peer)).toBe('accepted')
    await openWorkspacePage(page, viewer, workspace_id, 'page-itinerary')
    const visit = stations(page).filter({ hasText: '参观清水寺' })
    await visit.locator('.main-button').tap()
    await visit.getByTestId('trip-checkin').tap()
    await page.getByTestId('footprint-save').tap()
    await expect(page.getByTestId('footprint-original')).toBeVisible()
    await page.locator('.aiws-checkin-close').tap()
    await schedule(page, 'switch').tap()
    await selectRange(page, 'D0', 'all')
    await page.locator('[data-visit="i4"]').tap()
    const map = page.getByTestId('aiws-map-places-map')
    const detail = page.getByTestId('aiws-map-detail')
    const stamp = detail.getByTestId('aiws-map-place-corner')
    const flag = detail.getByTestId('aiws-map-action-set')
    const photosOf = () => detail.getByTestId('aiws-map-place-photos').locator('button[data-name]').evaluateAll(els => els.map(e => e.getAttribute('data-name')))
    await expect(detail).toContainText('Kiyomizu-dera')
    await expect(detail).toContainText('D0 · 12月19日')
    await expect(stamp).toBeVisible()
    await expect.poll(photosOf).toContain('nara.webp')
    await expect(detail.getByRole('tab')).toHaveCount(2)
    await detail.getByTestId('aiws-map-discussion').tap()
    await postPhoneComment(detail, '傍晚的光线特别美！')
    await expect(detail.locator('.aiws-record-discussions')).toContainText('傍晚的光线')
    await page.getByTestId('aiws-panel-back').tap()
    await expect(detail.getByTestId('aiws-map-discussion')).toContainText('1 条讨论')
    await expect(stamp).toBeVisible()
    await picture(page, 'place-station')
    const head = await api.headSeq(alice, workspace_id)
    const before = await map.getAttribute('data-center')
    const zoom = await map.getAttribute('data-zoom')
    await detail.getByTestId('aiws-map-place-places/p5').tap()
    await expect(detail).toContainText('Higashiyama Hotel')
    await expect(stamp).toHaveCount(0)
    await expect(detail).not.toContainText('傍晚的光线')
    await expect.poll(photosOf).toEqual(['arashiyama.webp'])
    await expect(detail.getByTestId('aiws-map-place-photo').locator('img')).toBeVisible()
    await picture(page, 'place-switch')
    await detail.getByTestId('aiws-map-place-more').tap()
    const album = page.getByTestId('aiws-map-place-album')
    await expect(album).toHaveAttribute('data-page-id', 'page-photos')
    await expect(album).toHaveAttribute('data-cell-id', 'all-photos')
    await expect(album.getByTestId('aiws-directory-member')).toHaveCount(1)
    await page.keyboard.press('Escape')
    await expect(album).toHaveCount(0)
    await expect(detail).toHaveAttribute('data-record-id', 'p5')
    await page.getByTestId('aiws-panel-expand').tap()
    await detail.getByTestId('aiws-map-tab-itinerary').tap()
    await expect(detail.getByRole('tabpanel')).toContainText('82 米')
    await expect(detail.getByRole('tabpanel')).not.toContainText('参观清水寺')
    await expect(detail.getByRole('tabpanel')).not.toContainText('退房')
    await picture(page, 'place-itinerary')
    await flag.tap()
    await expect(detail.getByRole('menuitem')).toHaveText(['步行至酒店', '酒店入住'])
    await page.keyboard.press('Escape')
    await expect(detail.getByTestId('aiws-map-tab-itinerary')).toHaveAttribute('aria-selected', 'true')
    await expect(map).toHaveAttribute('data-center', before!)
    await expect(map).toHaveAttribute('data-zoom', zoom!)
    expect(await api.headSeq(alice, workspace_id)).toBe(head)
    await flag.tap()
    await detail.getByTestId('aiws-map-target-i6').tap()
    const mine = async () => (await api.table(viewer, workspace_id, { source_id: 'current_activities' })).rows.filter(row => row.values.scope_id === 'did:bns:foot')
    await expect.poll(async () => (await mine()).map(r => r.values.item)).toMatchObject([{ selector: { record_id: 'i6' } }])
    expect(await api.headSeq(alice, workspace_id)).toBe(head + 1)
    await expect(map.locator('[data-visit="i6"]')).toHaveAttribute('data-current', 'true')
    await page.getByTestId('aiws-sheet-close').tap()
    await selectRange(page, 'all', 'D0')
    await expect(map.locator('.aiws-map-visit > small')).toHaveText('+1')
    await selectRange(page, 'visit-i7-start', 'all')
    await expect(detail).toHaveAttribute('data-record-id', 'p5')
    await expect(detail.getByTestId('aiws-map-place-places/p5')).toHaveCount(1)
    await page.getByTestId('aiws-panel-expand').tap()
    await detail.getByTestId('aiws-map-tab-itinerary').tap()
    await expect(detail.getByRole('tabpanel')).toContainText('酒店入住')
    await expect(detail.getByRole('tabpanel')).toContainText('退房')
    await expect(detail.locator('li[aria-current=true]')).toContainText('退房')
    await flag.tap()
    await expect(detail.getByRole('menuitem').first()).toContainText('退房')
    expect(await api.headSeq(alice, workspace_id)).toBe(head + 1)
    await page.keyboard.press('Escape')
    await page.getByTestId('aiws-sheet-close').tap()
    await selectRange(page, 'D1')
    await page.locator('[data-visit="i7"]').tap()
    await expect(detail.getByRole('heading')).toContainText('东山酒店')
    await expect(detail).toContainText('D1 · 12月20日')
    await expect(detail.getByRole('tab')).toHaveCount(0)
    await expect(stamp).toHaveCount(0)
    await expect(detail.getByTestId('aiws-map-place-photo').locator('img')).toBeVisible()
    await picture(page, 'place-single')
    await expect(flag).toBeVisible()
    const revoke = await api.rpc(alice, 'acl.set', { workspace_id, changes: [{
      subject: '@companions', resource: 'trip-bar', deny: ['append', 'update', 'delete'],
    }] })
    expect(revoke.ok, JSON.stringify(revoke)).toBe(true)
    await expect(flag).toHaveCount(0)
    await expect(detail).toContainText('Higashiyama Hotel')
    await page.getByTestId('aiws-sheet-close').tap()
    await selectRange(page, 'D0', 'D1')
    await page.locator('[data-visit="i4"]').tap()
    await expect(stamp).toBeVisible()
    const privacy = await api.rpc(alice, 'acl.set', { workspace_id, changes: [{
      subject: '@companions', resource: 'footprints', deny: ['read', 'append', 'update', 'delete', 'export', 'structure', 'comment'],
    }] })
    expect(privacy.ok, JSON.stringify(privacy)).toBe(true)
    await expect(stamp).toHaveCount(0)
    await expect(detail).toContainText('清水寺')
  })

  test('seven visits keep daily numbering, walking geometry and personal progress across days', async ({ api, page }) => {
    const ws = await create(api, true, { start_date: '2027-12-19', end_date: '2027-12-21' })
    const { workspace_id } = ws
    const viewer = 'tok-foot'
    const names = ['索玛亚博物馆', '林肯公园', '国家人类学博物馆', '查普尔特佩克城堡', '湖畔餐厅', '水园博物馆', '博拉故居']
    const points = [[19.441, -99.205], [19.431, -99.196], [19.426, -99.185], [19.42, -99.18],
      [19.418, -99.199], [19.411, -99.196], [19.404, -99.186]]
    const stops = names.map((title, i) => item(i, title, i < 2 ? 'D0' : i < 4 ? 'D1' : 'D2', { place: ref('places', 'p' + i), time: '10:00' }))
    const transfer = (i: number, method: string) => ({
      record_id: 't' + i, values: {
        date: stops[i].values.date, title: method, sort_key: stops[i].values.sort_key + 'a', kind: 'transport', method,
        origin: ref('places', 'p' + i), destination: ref('places', 'p' + (i + 1)),
      },
    })
    const walking = transfer(2, 'walking')
    const walk = {
      input: JSON.stringify(['t2', 'walking', 'places', 'p2', 'places', 'p3', points.slice(2, 4)]), metres: 840, seconds: 720,
      points: [points[2], [19.425, -99.183], [19.421, -99.182], points[3]].map(([lat, lon]) => ({ lat, lon })),
    }
    const add = await api.commit(alice, ws, [
      { op: 'table.insert_records', source_id: 'places', records: names.map((title, i) => ({
        record_id: 'p' + i, values: { title, category: i === 4 ? 'food' : 'sight', lat: points[i][0], lon: points[i][1] },
      })) },
      { op: 'table.insert_records', source_id: 'plan', records: [...stops, transfer(0, 'driving'), transfer(4, 'transit'),
        { ...walking, values: { ...walking.values, walk } }] },
      { op: 'table.insert_records', source_id: 'current_activities', records: [{ record_id: 'group', values: {
        title: '全团', scope_type: 'all', scope_id: 'all', item: ref('plan', 'i1'),
      } }] },
    ])
    expect(add.status, JSON.stringify(add)).toBe('accepted')
    const set = async (source_id: string, record_id: string, field_id: string, value: string | number) => {
      const row = (await api.table(alice, workspace_id, { source_id })).rows.find(r => r.record_id === record_id)!
      const result = await api.commit(alice, ws, [{ op: 'table.set_values', source_id,
        values: [{ record_id, field_id, value, expect: { rev: row.revs[field_id] ?? 0 } }] }])
      expect(result.status, JSON.stringify(result)).toBe('accepted')
    }
    await set('trip', 'summary', 'status', 'travel')
    const before = await api.headSeq(alice, workspace_id)
    await openWorkspacePage(page, viewer, workspace_id, 'page-itinerary')
    const daily = ['1', '2', '1', '2', '1', '2', '3']
    await expect(itinerary(page).locator('.visit-number')).toHaveText(daily)
    await schedule(page, 'switch').tap()
    const marks = page.locator('.aiws-map-visit')
    const lines = page.locator('g[data-arrival]')
    const progress = async (n: number) => {
      await expect(lines).toHaveCount(6)
      const current = marks.filter({ has: page.locator('b', { hasText: '当前' }) })
      await expect(current).toHaveAttribute('data-visit', 'i' + (n - 1))
      await expect(current).toHaveAttribute('data-number', daily[n - 1])
      for (let i = 2; i <= 7; i++) {
        await expect(page.locator('g[data-arrival="' + i + '"]')).toHaveAttribute('opacity', i <= n ? '0.23' : '1')
      }
    }
    await expect(marks).toHaveCount(7)
    await expect(marks.locator('.aiws-map-visit-number')).toHaveText(daily)
    await progress(2)
    await expect(page.locator('.aiws-map-arrow[data-arrival]')).toHaveCount(6)
    const colors = await marks.evaluateAll(nodes => nodes.map(n => getComputedStyle(n).color))
    expect(new Set(colors).size).toBe(3)
    await picture(page, 'map-seven')
    await openOutline(page)
    await expect(outlineItem(page, 'all')).toContainText('3 天 · 7 个地点')
    await expect(outlineItem(page, 'visit-i1-start')).toContainText('当前')
    await expect(outlineItem(page, 'D1')).toContainText('12/20')
    await picture(page, 'map-outline')
    await outlineItem(page, 'D1').tap()
    await expect(marks).toHaveCount(2)
    await expect(marks.locator('.aiws-map-visit-number')).toHaveText(['1', '2'])
    await expect(marks.first()).toHaveCSS('color', colors[2])
    await expect(lines).toHaveCount(1)
    await expect(lines).toHaveAttribute('stroke-dasharray', '6 8')
    await expect(lines.locator('polyline').first()).toHaveAttribute('points', /^(\S+ ){3}\S+$/)
    await page.locator('.aiws-map-tiles img').evaluateAll(tiles => Promise.race([
      Promise.allSettled(tiles.map(img => (img as HTMLImageElement).decode())), new Promise(resolve => setTimeout(resolve, 3000)),
    ]))
    await picture(page, 'map-walk')
    await page.getByTestId('aiws-quick').tap()
    await expect(page.getByTestId('aiws-quick-record').locator('option')).toHaveCount(4)
    for (const id of ['upload', 'footprint', 'note']) await expect(page.getByTestId('aiws-quick-' + id)).toBeInViewport()
    await page.getByTestId('aiws-quick').tap()
    await page.getByTestId('aiws-status').tap()
    await expect(page.getByTestId('aiws-status-detail')).toBeVisible()
    await page.getByTestId('aiws-status').tap()
    await page.getByTestId('aiws-status-online').tap()
    await page.getByTestId('aiws-members-sheet-close').tap()
    await page.getByTestId('aiws-collab-jarvis').tap()
    await page.getByTestId('aiws-jarvis-close').tap()
    await selectRange(page, 'visit-i4-start', 'D1')
    await expect(page.getByTestId('aiws-map-detail')).toContainText(names[4])
    await expect(marks.locator('.aiws-map-visit-number')).toHaveText(['1', '2', '3'])
    await page.keyboard.press('Escape')
    await selectRange(page, 'all', 'D2')
    await progress(2)
    await page.locator('[data-visit="i4"]').tap()
    await expect(page.getByTestId('aiws-map-detail')).toContainText(names[4])
    expect(await api.headSeq(alice, workspace_id)).toBe(before)
    await page.getByTestId('aiws-map-action-set').tap()
    await progress(5)
    await page.keyboard.press('Escape')
    await page.emulateMedia({ colorScheme: 'dark' })
    await picture(page, 'map-progress')
    await selectRange(page, 'D1', 'all')
    await expect(lines).toHaveCount(1)
    await expect(lines).toHaveAttribute('opacity', '0.23')
    await selectRange(page, 'all', 'D1')
    await page.locator('[data-visit="i4"]').tap()
    await page.getByTestId('aiws-map-action-clear').tap()
    await progress(2)
    await page.keyboard.press('Escape')
    await set('trip', 'summary', 'status', 'preparing')
    await expect(page.locator('g[data-arrival][opacity="1"]')).toHaveCount(6)
    await expect(page.locator('.aiws-map-visit[data-current]')).toHaveCount(0)
    await set('places', 'p2', 'end_lat', 19.424)
    await set('places', 'p2', 'end_lon', -99.184)
    await expect(lines).toHaveCount(5)
    await expect(page.locator('g[data-arrival="4"]')).toHaveCount(0)
    await page.locator('[data-visit="i3"]').tap()
    await page.getByTestId('aiws-panel-expand').tap()
    await page.getByTestId('aiws-map-tab-itinerary').tap()
    await expect(page.getByTestId('aiws-prepare-walks-places-map')).toBeVisible()
    await page.keyboard.press('Escape')
    await page.keyboard.press('Escape')
    expect((await api.rpc(alice, 'acl.set', { workspace_id, changes: [{
      subject: '@companions', resource: 'current_activities', deny: ['append', 'update', 'delete'],
    }] })).ok).toBe(true)
    await page.reload()
    await schedule(page, 'switch').tap()
    await page.locator('[data-visit="i4"]').tap()
    await expect(page.getByTestId('aiws-map-detail')).toBeVisible()
    await expect(page.getByTestId('aiws-map-action-set')).toHaveCount(0)
  })

  test('an undated empty trip opens in Prepare, switches to the itinerary and map and can start a memory from preparation', async ({ api, page }) => {
    const { workspace_id } = await create(api, true)
    await openWorkspacePage(page, alice, workspace_id)
    await expect(control(page, 'organizer').getByTestId('trip-generate')).toBeVisible()
    await pick(page, 'page-itinerary', true)
    await expect(itinerary(page)).toContainText('当天没有安排')
    await choosePlanDay(page, 'D0')
    await schedule(page, 'switch').tap()
    await expect(page.getByTestId('aiws-floating-places-map')).toBeVisible()
    await selectRange(page, 'all', 'D0')
    await expect(schedule(page, 'switch')).toHaveAccessibleName('行程路线')
    await pick(page, 'page-prep', true)
    await control(page, 'organizer').getByTestId('trip-show-tools').tap()
    await expect(page.getByTestId('aiws-floating-plan-1')).toBeVisible()
    await showBlock(page, 'finish-trip')
    page.on('dialog', dialog => dialog.accept())
    await control(page, 'finish-trip').getByTestId('trip-memory').tap()
    await expect(page.getByTestId('aiws-floating-page-memory-highlights')).toBeVisible()
    await showBlock(page, 'page-memory-nav')
    await expect(control(page, 'page-memory-nav').getByTestId('trip-publish')).toBeVisible()
    await expect(page.locator('.aiws-reading-nav, [data-floating-id=trip-bar]')).toHaveCount(0)
  })

  test('TR renderer · one booking block across settings, previews and a renderer from the workspace', async ({ page, api }) => {
    const ws = await create(api)
    const { workspace_id } = ws
    const source_id = 'bookings'
    const data = async () => (await api.table(alice, workspace_id, { source_id, tree: false })).rows
    const initial = await data()
    const change = (record_id: string, values: object) => Object.entries(values).map(([field_id, value]) => ({
      field_id, record_id, value, expect: { rev: initial.find(r => r.record_id === record_id)!.revs[field_id] ?? 0 },
    }))
    const photo = await api.uploadAsset(alice, workspace_id, PNG)
    const cover = { entity_id: 'hotel-cover', version: { mode: 'live_head' } }
    const file = { entity_id: 'booking-files', name: 'voucher.png', expect: { rev: 0 } }
    const seeded = await api.commit(alice, ws, [
      { op: 'dir.set_member', ...file, member: { kind: 'file', object_id: photo.object_id } },
      { op: 'dir.link', ...file, link: { item: { entity_id: source_id, selector: { kind: 'table_record', record_id: 'hotel' } } } },
      { op: 'entity.create', entity_id: cover.entity_id, type_id: 'buckyos.asset-ref', parent_id: 'data', order_key: 'q', payload: { object_id: photo.object_id, file_name: 'Hotel.png' } },
      { op: 'table.set_values', source_id, values: [
        ...change('hotel', { kind: 'lodging', order: 'b', cover }),
        ...change('flight', { kind: 'transport', order: 'd', paid: 0, quote: 1122 }),
      ] },
      { op: 'table.insert_records', source_id, records: [
        { record_id: 'room', values: { title: '第二间房', kind: 'lodging', parent: ref(source_id, 'hotel'), order: 'b', cover, billing: 'included', quote: 2100 } },
        { record_id: 'ticket', values: { title: '剧院门票', kind: 'ticket', order: 'e' } },
        { record_id: 'misc', values: { title: '快递', kind: 'other', order: 'f' } },
      ] },
    ])
    expect(seeded.status, JSON.stringify(seeded)).toBe('accepted')
    const before = await data()
    await openWorkspacePage(page, alice, workspace_id, 'page-bookings')
    const card = (id: string) => page.locator('.aiws-table-card[data-record-id="' + id + '"]')
    const hotel = card('hotel')
    await expect(hotel.getByTestId('aiws-card-amount')).toContainText('60,000')
    const settings = async () => {
      await page.getByTestId('aiws-table-properties').tap()
      await page.getByTestId('aiws-setup-cards').tap()
    }
    const save = async () => {
      await page.getByTestId('aiws-card-save').tap()
      await expect(page.getByTestId('aiws-card-setup-panel')).toHaveCount(0)
      await expectAllCommitted(page)
    }
    await settings()
    await page.getByTestId('aiws-card-actions-menu').check()
    await page.getByTestId('aiws-card-amount-status').check()
    await expect(page.getByTestId('aiws-card-scope')).toHaveValue('block')
    await save()
    const config = async () => (await api.read(alice, workspace_id, 'bookings-1')).content.payload.config.card
    const cardDefaults = await config()
    expect(cardDefaults).toMatchObject({ actions: 'menu', amount_position: 'status', paid: 'paid', thumbnail: 'cover' })
    const def = await api.build(alice, workspace_id, 'card-renderer/')
    const head = await api.headSeq(alice, workspace_id)
    await settings()
    const renderer = page.getByTestId('aiws-card-renderer')
    const sample = page.getByTestId('aiws-card-example')
    const source = page.getByTestId('aiws-card-source')
    await renderer.selectOption('new')
    await expect(source).toHaveValue(/Field name="title"/)
    await source.fill('function render({ Field }) { return <article className="demo">试排 <Field name="title" /></article> }')
    await page.getByTestId('aiws-card-css').fill('.demo { color: #123456; }')
    await expect(sample.locator('article')).toContainText('试排')
    await expect(sample.locator('article')).toHaveCSS('color', 'rgb(18, 52, 86)')
    await expect(sample.locator('button')).toHaveCount(0)
    await expect(hotel.getByTestId('aiws-card-rendered')).toHaveCount(0)
    await renderer.selectOption(def.def_entity_id)
    await page.getByTestId('aiws-card-bind-billing').selectOption('billing')
    await page.getByTestId('aiws-card-sample').selectOption({ label: '酒店' })
    await expect(sample.locator('article')).toContainText('60,000')
    expect(await api.headSeq(alice, workspace_id)).toBe(head)
    await save()
    const installed = await config()
    expect(installed).toMatchObject({ ...cardDefaults, renderer: { entity_id: def.def_entity_id, version: 1, fields: { billing: 'billing' } } })
    await expect(hotel.locator('.aiws-r-stay')).toHaveCSS('display', 'grid')
    await expect(hotel.locator('img')).toBeVisible()
    await expect(card('flight').locator('.aiws-r-pass').getByTestId('aiws-card-amount')).toContainText(/实付.*0/)
    await expect(card('flight')).not.toContainText('1,122')
    await expect(card('ticket').locator('.aiws-r-stub')).toBeVisible()
    await expect(card('ticket').getByTestId('aiws-card-amount')).toHaveCount(0)
    await expect(card('misc').locator('.aiws-card-main')).toContainText('快递')
    const room = card('room')
    for (const width of [320, 390]) {
      await page.setViewportSize({ width, height: 844 })
      const fold = hotel.getByTestId('aiws-tree-fold-hotel')
      await fold.tap()
      await expect(room.getByTestId('aiws-card-amount')).toContainText(/分摊\s*2100/)
      await expect(room.locator('img')).toHaveCount(0)
      await expect(hotel.getByTestId('aiws-card-menu')).toBeInViewport()
      const body = room.getByTestId('aiws-card-rendered')
      expect(await body.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1)
      await fold.tap()
      await expect(room).toHaveCount(0)
    }
    expect(await data()).toEqual(before)
    await hotel.getByTestId('aiws-card-menu').tap()
    const menu = page.getByTestId('aiws-tree-row-menu')
    await expect(menu.getByTestId('aiws-ctl-menu-files')).toContainText('附件 1')
    await expect(menu.getByTestId('aiws-ctl-menu-add-task')).toBeVisible()
    await expect(menu.getByTestId('aiws-ctl-menu-tree-add-child')).toBeVisible()
    await menu.getByTestId('aiws-ctl-menu-tree-select').tap()
    await expect(hotel).toHaveAttribute('aria-pressed', 'true')
    await hotel.press('Space')
    await expect(hotel).toHaveAttribute('aria-pressed', 'false')
    await page.getByTestId('aiws-table-selection-cancel').tap()
    await hotel.getByTestId('aiws-card-status').tap()
    await page.getByTestId('aiws-card-quick').getByRole('option', { name: /复核/ }).tap()
    await expect(hotel.getByTestId('aiws-card-status')).toContainText('复核')
    await expectAllCommitted(page)
    await settings()
    await renderer.selectOption('')
    await expect(sample.locator('.aiws-card-main')).toBeVisible()
    await save()
    await expect(hotel.getByTestId('aiws-card-rendered')).toHaveCount(0)
    expect(await config()).toEqual(cardDefaults)
    await page.getByTestId('aiws-flow-open-coverage').tap()
    await expect(control(page, 'coverage').getByTestId('trip-orders')).toContainText('实付 60000')
  })

  test('TR07 · save the booking card menu on the block, dismiss it and add a linked task and a child', async ({ page, api }) => {
    const { workspace_id } = await create(api)
    await openWorkspacePage(page, alice, workspace_id, 'page-bookings')
    const hotel = page.locator('.aiws-table-card[data-record-id="hotel"]')
    await expect(hotel.getByTestId('aiws-card-amount')).toContainText('60,000')
    await page.getByTestId('aiws-table-properties').tap()
    await page.getByTestId('aiws-setup-cards').tap()
    await page.getByTestId('aiws-card-actions-menu').check()
    await page.getByTestId('aiws-card-amount-status').check()
    await page.getByTestId('aiws-card-scope').selectOption('block')
    await page.getByTestId('aiws-card-save').tap()
    await expect(page.getByTestId('aiws-card-setup-panel')).toHaveCount(0)
    await expectAllCommitted(page)
    const config = (await api.read(alice, workspace_id, 'bookings-1')).content.payload.config
    expect(config.card).toMatchObject({ actions: 'menu', amount_position: 'status', paid: 'paid' })
    expect((await api.read(alice, workspace_id, 'bookings')).content.payload.config.card.actions).toBeUndefined()

    const more = hotel.getByTestId('aiws-card-menu')
    const menu = page.getByTestId('aiws-tree-row-menu')
    await more.tap()
    await expect(menu).toBeVisible()
    await page.locator('.aiws-sheet-layer').filter({ has: menu }).tap({ position: { x: 12, y: 120 } })
    await expect(menu).toHaveCount(0)
    await expect(page.getByTestId('aiws-table-record-panel')).toHaveCount(0)

    await more.tap()
    await menu.getByTestId('aiws-ctl-menu-add-task').tap()
    const task = page.getByTestId('aiws-linked-todo-title')
    await task.fill('确认酒店入住时间')
    await task.press('Enter')
    await expect(task).toHaveCount(0)
    const find = async (source_id: string, title: string) => (await api.table(alice, workspace_id, { source_id, tree: false })).rows.find(r => r.values.title === title)?.values
    await expect.poll(() => find('todos', '确认酒店入住时间')).toMatchObject({ category: 'booking', booking: ref('bookings', 'hotel') })
    await more.tap()
    page.once('dialog', dialog => dialog.accept())
    await menu.getByTestId('aiws-ctl-menu-tree-add-child').tap()
    await page.getByTestId('aiws-table-new-form').getByTestId('aiws-record-field-title').locator('input').fill('第二间客房')
    await page.getByTestId('aiws-table-record-add').tap()
    await expect.poll(() => find('bookings', '第二间客房')).toMatchObject({ parent: ref('bookings', 'hotel') })
  })

  test('TR07 · link a CYFS order in place, restrict attachments and return from its task', async ({ page, api }) => {
    const ws = await create(api)
    const { workspace_id } = ws
    const source_id = 'bookings'
    const main = (await api.table(alice, workspace_id, { source_id })).rows.find(r => r.record_id === 'flight')!
    const children = ['去程', '返程'].map((title, i) => ({ record_id: 'leg' + i, values: {
      title, date: i ? '2027-04-16' : '2027-04-12', kind: 'transport', status: 'booked', billing: 'included', currency: 'CNY',
      paid: i ? 4320 : 4160, order: i ? 'e' : 'd', parent: ref(source_id, 'flight'),
    } }))
    const initial = await api.commit(alice, ws, [
      { op: 'table.set_values', source_id, values: Object.entries({
        title: '关西往返机票', date: '2027-04-12', end_date: '2027-04-16', kind: 'transport', order: 'b',
        tips: '提前两小时到达机场，带好护照。', assignee: ['alice', 'bob'],
      }).map(([field_id, value]) => ({ field_id, record_id: 'flight', value, expect: { rev: main.revs[field_id] ?? 0 } })) },
      { op: 'table.insert_records', source_id, records: children },
    ])
    expect(initial.status, JSON.stringify(initial)).toBe('accepted')
    await page.setContent('<h1>Kansai · 04.12</h1><p>PRIVATE-2048</p>')
    const pdf = await page.pdf({ format: 'A5' })
    await openWorkspacePage(page, alice, workspace_id, 'page-bookings')
    const flow = page.getByTestId('aiws-flow-host')
    const card = (id: string) => flow.locator('[data-record-id="' + id + '"]')
    const panel = page.getByTestId('aiws-table-record-panel')
    const close = () => page.getByTestId('aiws-table-record-close').tap()
    const fold = page.getByTestId('aiws-tree-fold-flight')
    const todos = page.getByTestId('aiws-todo-bookings-todos')
    const add = page.getByTestId('aiws-todo-add-bookings-todos')
    await expect(card('flight')).toContainText('关西往返机票')
    await expect(card('leg0')).toHaveCount(0)
    const before = await api.headSeq(alice, workspace_id)
    await fold.tap()
    await expect(card('leg0')).toContainText('2027-04-12')
    await expect(card('leg1')).toContainText('2027-04-16')
    expect(await api.headSeq(alice, workspace_id)).toEqual(before)
    await card('flight').getByText('关西往返机票').tap()
    const order = { site: 'air.example.org', order_id: 'PRIVATE-2048', placed_on: '2027-02-03', status: 'placed',
      items: [{ name: 'KIX outbound', quantity: 2 }, { name: 'KIX return', quantity: 2 }], total: { currency: 'CNY', amount: 848000 } }
    await expect(panel.getByTestId('aiws-link-order')).toBeVisible()
    const propose = async (value: object) => {
      await panel.getByTestId('aiws-link-order').tap()
      await panel.getByTestId('aiws-order-json').fill(JSON.stringify(value))
      await panel.getByTestId('aiws-order-preview').tap()
    }
    await propose(order)
    await expect(panel.getByTestId('aiws-order-paid')).not.toBeChecked()
    await panel.getByTestId('aiws-order-paid').check()
    await picture(page, 'bookings-confirm')
    await panel.getByTestId('aiws-order-confirm').tap()
    await expect(panel.getByTestId('aiws-order-source').locator(':scope > details > summary')).toContainText('placed')
    const sources = () => api.table(alice, workspace_id, { source_id: 'order-sources' })
    expect((await sources()).rows).toHaveLength(1)
    await propose(order)
    await expect(panel.getByTestId('aiws-order-source')).toContainText('此版本已关联')
    await panel.getByTestId('aiws-order-source').getByText('取消', { exact: true }).tap()
    await panel.getByTestId('aiws-private-file').setInputFiles({ name: 'personal.pdf', mimeType: 'application/pdf', buffer: pdf })
    await expect(panel.getByText('personal.pdf')).toBeVisible()
    const original = (await api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'private-files' })).members['personal.pdf']
    const documents = [{ kind: 'receipt', name: 'personal.pdf', object: original.object_id }]
    await propose({ ...order, status: 'refunded', documents })
    await expect(panel.getByTestId('aiws-order-source')).toContainText('变更字段')
    await panel.getByTestId('aiws-order-confirm').tap()
    await expect(panel.getByTestId('aiws-order-source').locator(':scope > details > summary')).toContainText('refunded')
    await expect(panel.getByTestId('aiws-order-source')).toContainText('请核对')
    await propose(order)
    await expect(panel.getByTestId('aiws-order-source')).toContainText('旧版本')
    await panel.getByTestId('aiws-order-source').getByText('取消', { exact: true }).tap()
    const versions = (await sources()).rows
    expect(versions).toHaveLength(2)
    expect(versions.map(r => JSON.parse(String(r.values.object)))).toContainEqual({ ...order, status: 'refunded', documents })
    const actual = await api.table(alice, workspace_id, { source_id, tree: false })
    expect(actual.rows).toHaveLength(4)
    expect(actual.rows.find(r => r.record_id === 'flight')!.values).toMatchObject({ title: '关西往返机票', currency: 'CNY', paid: 8480, status: 'partial' })
    expect(JSON.stringify(actual.rows)).not.toContain('PRIVATE-2048')
    await panel.getByRole('button', { name: /personal\.pdf/ }).tap()
    const preview = page.getByTestId('aiws-directory-preview')
    await expect(preview).toHaveAttribute('data-name', 'personal.pdf')
    await expect(preview.locator('canvas').first()).toBeVisible()
    await picture(page, 'bookings-private')
    await phoneRow(page).getByTestId('mobile-header-back').tap()
    await close()
    await expect(card('flight').getByTestId('aiws-card-amount')).toContainText('8,480')
    await picture(page, 'bookings-open')
    await card('leg1').getByTestId('aiws-card-assignee').tap()
    await page.getByTestId('aiws-people-picker').locator('[data-principal="bob"]').tap()
    await page.getByTestId('aiws-card-quick').getByRole('button', { name: '保存' }).tap()
    await expect.poll(async () => (await api.table(alice, workspace_id, { source_id, tree: false })).rows.find(r => r.record_id === 'leg1')?.values.assignee).toEqual(['bob'])
    await card('leg1').getByTestId('aiws-card-status').tap()
    const quick = page.getByTestId('aiws-card-quick')
    await expect(quick).toBeVisible()
    await picture(page, 'bookings-status')
    await quick.getByRole('option', { name: /复核/ }).tap()
    await expect(card('leg1').getByTestId('aiws-card-status')).toContainText('复核')
    await expect(card('leg0').getByTestId('aiws-card-status')).toContainText('已预订')
    await card('leg1').locator('..').getByText('添加待办').tap()
    const input = page.getByTestId('aiws-linked-todo-title')
    await input.fill('核对返程机票')
    await input.press('Enter')
    await expect(input).toHaveCount(0)
    await fold.tap()
    await expect(card('leg1')).toHaveCount(0)
    await add.scrollIntoViewIfNeeded()
    await expect(todos).toContainText('买票')
    await expect(todos).not.toContainText('整理照片')
    await add.fill('打印登机牌')
    await add.press('Enter')
    const tasks = () => api.table(alice, workspace_id, { source_id: 'todos', tree: false })
    await expect.poll(async () => (await tasks()).rows.find(r => r.values.title === '打印登机牌')?.values.category).toBe('booking')
    const task = (await tasks()).rows.find(r => r.values.title === '核对返程机票')!
    expect(task.values.booking).toMatchObject(ref('bookings', 'leg1'))
    const linked = page.getByTestId('aiws-todo-link-' + task.record_id)
    await flow.evaluate(el => { el.scrollTop = el.scrollHeight })
    await expect(linked).toBeVisible()
    await picture(page, 'bookings-tasks')
    await linked.tap()
    await expect(card('leg1')).toBeInViewport()
    expect((await api.read(bob, workspace_id, 'order-sources')).ok).toBe(false)
    expect((await api.rpc(bob, 'dir.list', { workspace_id, entity_id: 'private-files' })).ok).toBe(false)
    await openWorkspacePage(page, bob, workspace_id, 'page-bookings')
    await expect(card('flight')).toContainText('关西往返机票')
    await expect(card('flight').locator('..')).not.toContainText('附件')
    await card('flight').getByText('关西往返机票').tap()
    await expect(panel.getByTestId('aiws-share-file')).toBeAttached()
    await expect(panel.getByTestId('aiws-private-file')).toHaveCount(0)
    await expect(panel.getByTestId('aiws-order-source')).toHaveCount(0)
    await expect(panel).not.toContainText('personal.pdf')
    await close()
    await flow.evaluate(el => { el.scrollTop = el.scrollHeight })
    await linked.tap()
    await expect(card('leg1')).toBeInViewport()
    await expect(card('leg1')).toContainText('复核')
    await flow.evaluate(el => { el.scrollTop = el.scrollHeight })
    await todos.locator('[data-proj="bookings-todos~check~' + task.record_id + '"]').tap()
    await expect.poll(async () => (await tasks()).rows.find(r => r.record_id === task.record_id)?.values.done_at).toBeTruthy()
  })

  test('TR07 · reattach a private file, share a separate document and keep individual row links', async ({ page, api }) => {
    const { workspace_id } = await create(api)
    await openWorkspacePage(page, alice, workspace_id, 'page-bookings')
    const row = (id: string) => page.locator('.aiws-table-card[data-record-id="' + id + '"]')
    const open = (id: string) => row(id).locator('strong').first().tap()
    const close = () => page.getByTestId('aiws-table-record-close').tap()
    const panel = page.getByTestId('aiws-table-record-panel')
    const secret = { name: 'tickets.png', mimeType: 'image/png', buffer: Buffer.concat([PNG, Buffer.from(workspace_id)]) }
    const share = { ...secret, name: 'guide.png', buffer: PNG }
    const file = panel.getByText(secret.name, { exact: true })
    const privateInput = panel.getByTestId('aiws-private-file')
    await open('hotel')
    await privateInput.setInputFiles(secret)
    await expect(file).toBeVisible()
    page.on('dialog', dialog => dialog.accept())
    await panel.getByRole('button', { name: '解除关联' }).tap()
    await expect(file).toHaveCount(0)
    await privateInput.setInputFiles(secret)
    await expect(file).toBeVisible()
    await panel.getByTestId('aiws-share-file').setInputFiles(share)
    await expect(panel.getByText(share.name)).toBeVisible()
    await close()
    await expect(row('hotel').locator('..')).toContainText('附件 2')
    await open('flight')
    await privateInput.setInputFiles(secret)
    await expect(panel.locator('.aiws-relation-files')).toContainText('tickets')
    await close()
    await expect(row('hotel').locator('..')).toContainText('附件 2')
    await expect(row('flight').locator('..')).toContainText('附件 1')
    await openWorkspacePage(page, bob, workspace_id, 'page-bookings')
    await expect(row('hotel').locator('..')).toContainText('附件 1')
    await expect(row('flight').locator('..')).not.toContainText('附件')
    await open('hotel')
    await expect(panel.getByText(share.name)).toBeVisible()
    await expect(panel).not.toContainText('tickets')
  })

  test('TR07 · co-edit a booking and invalidate an authorized read-only source without giving access to files', async ({ api, page, browser }) => {
    const ws = await create(api)
    const { workspace_id } = ws
    const rows = async () => (await api.table(alice, workspace_id, { source_id: 'bookings' })).rows
    const flight = (await rows()).find(r => r.record_id === 'flight')!
    const change = (actor: string, field_id: string, value: string, rev = flight.revs[field_id]) => api.commit(actor, ws, [
      { op: 'table.set_values', source_id: 'bookings', values: [{ record_id: 'flight', field_id, value, expect: { rev: rev ?? 0 } }] },
    ])
    const edits = await Promise.all([change(alice, 'tips', '请提前值机'), change(bob, 'date', '2027-04-12')])
    expect(edits.map(e => e.status)).toEqual(['accepted', 'accepted'])
    expect((await change(bob, 'tips', '晚点值机')).status).toBe('conflict')
    const next = (await rows()).find(r => r.record_id === 'flight')!
    expect(next.values).toMatchObject({ tips: '请提前值机', date: '2027-04-12' })
    expect((await change(bob, 'tips', '起飞前两小时值机', next.revs.tips)).status).toBe('accepted')
    const grant = async (read: boolean) => {
      const result = await api.rpc(alice, 'acl.set', { workspace_id, changes: [
        { subject: 'bob', resource: 'order-sources', ...(read ? { allow: ['read'] } : {}) },
      ] })
      expect(result.ok, JSON.stringify(result)).toBe(true)
    }
    await grant(true)
    const peer = await browser.newPage({ ...devices['Pixel 7'], locale: 'zh-CN' })
    try {
      await Promise.all([openWorkspacePage(page, alice, workspace_id, 'page-bookings'), openWorkspacePage(peer, bob, workspace_id, 'page-bookings')])
      const open = (p: Page) => p.locator('.aiws-table-card[data-record-id="flight"] strong').tap()
      await Promise.all([open(page), open(peer)])
      const remote = peer.getByTestId('aiws-order-source')
      await expect(remote).toBeAttached()
      await expect(peer.getByTestId('aiws-link-order')).toHaveCount(0)
      await expect(peer.getByTestId('aiws-private-file')).toHaveCount(0)
      const propose = async () => {
        await page.getByTestId('aiws-link-order').tap()
        await page.getByTestId('aiws-order-json').fill(JSON.stringify({ site: 'air.example.org', order_id: 'HIDDEN-001',
          placed_on: '2027-03-10', status: 'placed', items: [{ name: '机票原单', quantity: 1 }] }))
        await page.getByTestId('aiws-order-preview').tap()
      }
      await propose()
      await page.getByTestId('aiws-order-source').getByRole('checkbox').check()
      expect((await change(bob, 'title', '四人机票')).status).toBe('accepted')
      await page.getByTestId('aiws-order-confirm').tap()
      await expect(page.getByTestId('aiws-order-source').getByRole('alert')).toBeVisible()
      expect((await api.table(alice, workspace_id, { source_id: 'order-sources' })).rows).toHaveLength(0)
      await expect(page.getByTestId('aiws-record-field-title').locator('input')).toHaveValue('四人机票')
      await page.getByTestId('aiws-order-preview').tap()
      await expect(page.getByTestId('aiws-order-source').getByRole('checkbox')).not.toBeChecked()
      await page.getByTestId('aiws-order-confirm').tap()
      await expect(remote.locator('summary')).toContainText('placed')
      await remote.locator('summary').tap()
      await expect(remote.locator('pre')).toContainText('HIDDEN-001')
      expect((await rows()).find(r => r.record_id === 'flight')!.values.title).toBe('四人机票')
      await grant(false)
      await expect(remote).toHaveCount(0)
      await expect(peer.getByTestId('aiws-table-record-panel')).not.toContainText('HIDDEN-001')
    } finally { await peer.close() }
  })

  test('TR07 · a child starts clean, task links survive parent-only deletion and private preview closes on revocation', async ({ api, page }) => {
    const ws = await create(api)
    const { workspace_id } = ws
    const acl = async (grant: boolean) => {
      const answer = await api.rpc(alice, 'acl.set', { workspace_id, changes: [
        { subject: 'bob', resource: 'private-files', ...(grant ? { allow: ['read'] } : {}) },
      ] })
      expect(answer.ok, JSON.stringify(answer)).toBe(true)
    }
    const { object_id } = await api.uploadAsset(alice, workspace_id, Buffer.concat([PNG, Buffer.from(workspace_id)]))
    const member = { entity_id: 'private-files', name: 'flight-2048.png', expect: { rev: 0 } }
    const created = await api.commit(alice, ws, [
      { op: 'dir.set_member', ...member, member: { kind: 'file', object_id } },
      { op: 'dir.link', ...member, link: { item: { entity_id: 'bookings', selector: { kind: 'table_record', record_id: 'hotel' } } } },
      { op: 'table.insert_records', source_id: 'todos', records: [{ record_id: 'voucher-check', values: {
        title: '确认入住凭证', status: 'doing', booking: ref('bookings', 'hotel'), due: 'D-2', parent: ref('todos', 'hotel'),
      } }] },
    ])
    expect(created.status, JSON.stringify(created)).toBe('accepted')
    await acl(true)
    await openWorkspacePage(page, bob, workspace_id, 'page-bookings')
    const row = (id: string) => page.locator('.aiws-table-card[data-record-id="' + id + '"]').locator('..')
    await row('hotel').getByText('附件 1').tap()
    await page.getByText(member.name, { exact: true }).tap()
    const preview = page.getByTestId('aiws-directory-preview')
    await expect(preview).toBeVisible()
    await acl(false)
    await expect(preview).toHaveCount(0)
    await expect(row('hotel')).not.toContainText('附件')
    const url = api.base + '/asset/' + workspace_id + '/' + object_id
    expect([403, 404]).toContain((await fetch(url, { headers: { authorization: 'Bearer ' + bob } })).status)
    await openWorkspacePage(page, alice, workspace_id, 'page-bookings')
    page.on('dialog', dialog => dialog.accept())
    await row('hotel').getByTestId('aiws-card-child').tap()
    const draft = page.getByTestId('aiws-table-new-form')
    await draft.getByTestId('aiws-record-field-title').locator('input').fill('第二晚')
    await expect(draft.getByTestId('aiws-record-field-paid').locator('input')).toHaveValue('')
    await page.getByTestId('aiws-table-record-add').tap()
    const orders = async () => (await api.table(alice, workspace_id, { source_id: 'bookings', tree: false })).rows
    await expect.poll(async () => (await orders()).length).toBe(3)
    const child = (await orders()).find(r => r.values.title === '第二晚')!
    expect(child.values.parent).toMatchObject(ref('bookings', 'hotel'))
    expect(child.values.paid).toBeUndefined()
    await row('hotel').getByTestId('aiws-card-menu').tap()
    await page.getByTestId('aiws-ctl-menu-tree-delete').tap()
    await page.getByTestId('aiws-tree-delete-only').tap()
    await expect.poll(async () => (await orders()).length).toBe(2)
    expect((await orders()).find(r => r.record_id === child.record_id)!.values.parent).toBeUndefined()
    const tasks = (await api.table(alice, workspace_id, { source_id: 'todos', tree: false })).rows
    const task = tasks.find(r => r.record_id === 'voucher-check')!
    expect(task.values).toMatchObject({ category: 'booking', status: 'doing', due: 'D-2', parent: ref('todos', 'hotel') })
    expect(task.values.booking).toBeUndefined()
    expect((await api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'private-files' })).members[member.name].object_id).toBe(object_id)
  })

  test('TR07 · shared multiline note and mobile scrolling over a long title, 45 orders and pasted tasks', async ({ page, api }) => {
    const ws = await create(api, true)
    const { workspace_id } = ws
    await openWorkspacePage(page, alice, workspace_id, 'page-bookings')
    const flow = page.getByTestId('aiws-flow-host')
    const note = flow.getByTestId('aiws-cell-frame-booking-notes-1')
    await expect(flow.getByTestId('aiws-card-add')).toBeVisible()
    await note.locator('.aiws-cell-body').tap()
    await page.keyboard.insertText('接送由领队确认')
    await page.keyboard.press('Enter')
    await page.keyboard.insertText('记得核对人数')
    await expect(note).toContainText('记得核对人数')
    await expectAllCommitted(page)
    await openWorkspacePage(page, bob, workspace_id, 'page-bookings')
    await expect(note).toContainText('接送由领队确认')
    await expect(note).toContainText('记得核对人数')
    const entries = Array.from({ length: 45 }, (_, index) => ({ record_id: 'order-' + index, values: {
      title: index ? '交通 ' + index : '关西机场往返大阪及京都站的接送专车与全员行李托运安排',
      status: 'to-book', kind: 'transport', assignee: ['alice', 'bob', 'foot'], order: 'b' + String(index).padStart(2, '0') + 'a',
    } }))
    const inserted = await api.commit(alice, ws, [{ op: 'table.insert_records', source_id: 'bookings', records: entries }])
    expect(inserted.status, JSON.stringify(inserted)).toBe('accepted')
    const first = flow.locator('[data-record-id="order-0"]')
    const last = flow.locator('[data-record-id="order-44"]')
    const add = page.getByTestId('aiws-todo-add-bookings-todos')
    for (const [width, height] of [[320, 568], [844, 390], [390, 844]]) {
      await page.setViewportSize({ width, height })
      await flow.evaluate(el => { el.scrollTop = 0 })
      await expect(first).toBeInViewport()
      await picture(page, 'bookings-' + width)
      await expect.poll(async () => {
        await flow.evaluate(el => { el.scrollTop = el.scrollHeight })
        return last.count()
      }).toBe(1)
      await last.scrollIntoViewIfNeeded()
      await expect(last).toBeInViewport()
      await add.scrollIntoViewIfNeeded()
      await expect(add).toBeInViewport()
      expect(await flow.evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThan(3)
    }
    await add.evaluate(el => {
      const data = new DataTransfer()
      data.setData('text/plain', '准备签证\n  核对有效期')
      el.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: data }))
    })
    const tasks = () => api.table(alice, workspace_id, { source_id: 'todos', tree: false })
    await expect.poll(async () => (await tasks()).rows.filter(r => ['准备签证', '核对有效期'].includes(String(r.values.title)) && r.values.category === 'booking').length).toBe(2)
    const pasted = (await tasks()).rows.filter(r => ['准备签证', '核对有效期'].includes(String(r.values.title)))
    expect(pasted.find(r => r.values.title === '核对有效期')?.values.parent).toMatchObject(ref('todos', pasted.find(r => r.values.title === '准备签证')!.record_id))
  })

  test('a coverage link opens the matching order from the bookings flow', async ({ api, page }) => {
    const { workspace_id } = await create(api)
    const before = await api.headSeq(bob, workspace_id)
    await openWorkspacePage(page, bob, workspace_id)
    await pick(page, 'page-bookings', true)
    await expect(page.getByTestId('aiws-cell-frame-bookings-1')).toContainText('机票')
    await picture(page, 'booking-026')
    await page.getByTestId('aiws-flow-open-coverage').tap()
    await control(page, 'coverage').getByTestId('trip-need-i0').getByRole('button', { name: '机票', exact: true }).tap()
    await expect(page.getByTestId('aiws-table-record-title')).toContainText('机票')
    expect(await api.headSeq(bob, workspace_id)).toBe(before)
  })
})

const uncachedWorkerTest = test.extend({ serviceWorkers: 'block' })
uncachedWorkerTest('TR renderer · a card built in settings keeps amounts hidden with accounting off', async ({ page, api }) => {
  const { workspace_id } = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip', title: 'Without accounting ' + Date.now(),
    data: { destination: { name: 'Kyoto' }, accounting: 'off', members },
  })
  const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
  const inserted = await api.commit(alice, { workspace_id, epoch }, [{ op: 'table.insert_records', source_id: 'bookings',
    records: [{ record_id: 'stay', values: { title: 'Hotel', kind: 'lodging' } }] }])
  expect(inserted.status, JSON.stringify(inserted)).toBe('accepted')
  await openWorkspacePage(page, alice, workspace_id, 'page-bookings')
  const stay = page.locator('.aiws-table-card[data-record-id="stay"]')
  await expect(stay).toContainText('Hotel')
  await expect(stay.locator('.aiws-card-price')).toHaveCount(0)
  const head = await api.headSeq(alice, workspace_id)
  await page.getByTestId('aiws-table-properties').click()
  await page.getByTestId('aiws-setup-cards').click()
  await page.route('**/*card.worker*', route => route.fulfill({
    contentType: 'text/javascript', body: 'self.postMessage({ ready: true })',
  }), { times: 1 })
  await page.getByTestId('aiws-card-renderer').selectOption('new')
  const source = page.getByTestId('aiws-card-source')
  await expect(source).not.toHaveValue(/<Amount/)
  await expect(page.getByTestId('aiws-card-renderer-error')).toContainText('timed out', { timeout: 15000 })
  await expect(page.getByTestId('aiws-card-example').locator('.aiws-card-main')).toContainText('Hotel')
  await expect(page.getByTestId('aiws-card-save')).toBeDisabled()
  await source.fill('function render() { return <img /> }')
  await expect(page.getByTestId('aiws-card-renderer-error')).toContainText('render.jsx:1:')
  const save = page.getByTestId('aiws-card-save')
  await expect(save).toBeDisabled()
  const jsx = 'function render({ Field, Amount }) { return <article><Field name="title" /><Amount prefix="分摊" /></article> }'
  await source.fill(jsx)
  await page.getByTestId('aiws-card-renderer-title').fill('Plan')
  const preview = page.getByTestId('aiws-card-example')
  await expect(preview.locator('article')).toHaveText('Hotel')
  expect(await api.headSeq(alice, workspace_id)).toBe(head)
  await save.click()
  await expect(page.getByTestId('aiws-card-setup-panel')).toHaveCount(0)
  await expect(stay.locator('article')).toHaveText('Hotel')
  await expectAllCommitted(page)
  const read = async (id: string, entity: string) => (await api.read(alice, id, entity)).content.payload
  const card = (await read(workspace_id, 'bookings-1')).config.card
  expect(card.paid).toBeUndefined()
  expect(card.quote).toBeUndefined()
  const def = await read(workspace_id, card.renderer.entity_id)
  expect(def).toMatchObject({ title: 'Plan', trusted: { by: 'alice' }, html: { js: jsx } })
  expect(JSON.parse(def.html.html).program).toMatchObject({ version: 1, sourceHash: expect.stringMatching(/^[0-9a-f]{64}$/), ops: expect.any(Array) })
  const exported = await api.rpc(alice, 'doc.export', { workspace_id, mode: 'share', self_contained: true })
  const imported = await api.importPackage(alice, await api.download(exported.download), 'new')
  expect((await read(imported.workspace_id, 'bookings-1')).config.card).toEqual(card)
  expect((await read(imported.workspace_id, card.renderer.entity_id)).html).toEqual(def.html)
  const unavailable = page.waitForEvent('requestfailed', request => request.url().includes('card.worker'))
  await page.route('**/*card.worker*', route => route.abort('failed'))
  await page.reload()
  await unavailable
  await expect(stay.locator('.aiws-card-main')).toContainText('Hotel')
  await stay.press('Enter')
  await expect(page.getByTestId('aiws-table-record-panel')).toHaveAttribute('data-record-id', 'stay')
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
    expect((await api.rpc(alice, 'ws.get_info', { workspace_id: copy.workspace_id })).settings.default_surface).toBe('page-prep')
    expect(await read('overview-table')).toMatchObject({
      view: { type: 'html' }, config: { mode: 'plan' }, source_ref: { entity_id: 'plan' }, bindings: { stops: { entity_id: 'plan' } },
    })
    expect(await read('places-map')).toMatchObject({
      config: { list: { entity_id: 'overview-table' } },
      bindings: { stops: { entity_id: 'plan', selector: { kind: 'table_query', tree: true, sorts: [{ field_id: 'date', direction: 'asc' }] } } },
    })
    expect((await read('photos')).bindings.items.entity_id).toBe('plan')
    expect((await read('page-tips')).config.default_note_wall).toEqual({ entity_id: 'notes-wall' })
    expect((await read('notes-wall')).kind).toBe('sticky-note-wall')
    expect((await read('tips-1')).source_ref.entity_id).toBe('tips')
    expect((await read('all-photos')).config.mobile_album.wall).toEqual({ entity_id: 'photos' })
    expect((await read('page-photos')).config.extend_to_edges).toEqual([{ entity_id: 'photos' }, { entity_id: 'all-photos' }])
    for (const [id, dir] of [['materials-1', 'materials-d'], ['stamps', 'stamps-d']]) {
      const fileBrowser = await read(id)
      expect(fileBrowser.source_ref.entity_id).toBe(dir)
      expect(fileBrowser.config?.mobile_album).toBeUndefined()
    }
    expect((await read('organizer')).bindings).toMatchObject({
      prep_jobs: { entity_id: 'prep_jobs' }, draft_plan: { entity_id: 'draft_plan' },
      materials: { entity_id: 'materials-d' }, photos: { entity_id: 'photos-d' },
    })
    expect((await read('plan')).base_date.ref.entity_id).toBe('trip')
    expect((await read('page-itinerary')).config.toolbar.zones.quick.items[0].target.entity_id).toBe('photos-d')
    expect((await api.table(alice, copy.workspace_id, { source_id: 'plan' })).rows).toHaveLength(10)
  }
})

async function resolveLunch(api: Api, page: Page, ws: { workspace_id: string }, photo: string) {
  const before = await api.headSeq(alice, ws.workspace_id)
  await page.getByTestId('aiws-quick').click()
  await page.getByTestId('aiws-quick-record').selectOption('i5')
  await page.getByTestId('aiws-quick-note').click()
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
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(before + 2)
  await panel.frameLocator('.aiws-context-action iframe').getByTestId('trip-adopt-i6').click()
  await expect.poll(choice).toMatchObject({ selector: { record_id: 'i6' } })
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(before + 3)
  await picture(page, photo)
}

test('B04–06 · lunch lives in one Notes thread, changes choice only with confirmation', async ({ api, page }) => {
  const ws = await create(api)
  page.on('dialog', d => d.accept())
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
  await day(page).selectOption('D1')
  await bar(page).getByTestId('aiws-schedule-open').click()
  await expect(control(page, 'trip-day-1-nav').getByTestId('trip-day')).toBeVisible()
  await resolveLunch(api, page, ws, 'lunch')
  const outline = await api.outline(alice, ws.workspace_id)
  const posted = outline.filter(e => e.parent_id === 'notes-wall')
  expect(posted).toMatchObject([{ view_type: 'note', slot: 's0' }])
  expect(outline.filter(e => e.source_id === posted[0].source_id).map(e => e.parent_id).sort()).toEqual(['notes-wall', 'trip-day-1'])
  expect((await api.read(alice, ws.workspace_id, posted[0].source_id)).content.payload.target).toMatchObject({
    entity_id: 'plan', selector: { kind: 'table_record', record_id: 'i5' },
  })
  await openWorkspacePage(page, bob, ws.workspace_id, 'page-tips')
  await expect(notesWall(page)).toContainText('12:30 车站东口集合')
  await notesWall(page).getByTestId('aiws-note-' + posted[0].source_id).click()
  await expect(page.getByTestId('aiws-annotations-filter').locator('.aiws-note-result a.aiws-navigate')).toHaveAttribute('href', /destination=35.03/)
})

test('A wall post linked in the editor appears on its existing Day in the same commit', async ({ api, page }) => {
  const { workspace_id } = await create(api)
  page.on('dialog', d => d.accept())
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await day(page).selectOption('D1')
  await schedule(page, 'open').click()
  await expect(control(page, 'trip-day-1-nav').getByTestId('trip-day')).toBeVisible()
  await pick(page, 'page-tips')
  const head = await api.headSeq(alice, workspace_id)
  await page.getByTestId('aiws-wall-add').click()
  const draft = page.getByTestId('aiws-note-draft')
  await draft.locator('textarea').fill('赏樱集合点\n在桥南头等大家')
  await draft.getByText('选地点或记录').click()
  await draft.locator('.aiws-note-picker select').selectOption('plan')
  await draft.getByTestId('aiws-record-option').filter({ hasText: '河边赏樱' }).click()
  await page.getByTestId('aiws-note-draft-save').click()
  await expect(notesWall(page)).toContainText('在桥南头等大家')
  expect(await api.headSeq(alice, workspace_id)).toBe(head + 1)
  const outline = await api.outline(alice, workspace_id)
  const posted = outline.filter(e => e.parent_id === 'notes-wall')
  expect(posted).toHaveLength(1)
  const { source_id } = posted[0]
  expect(outline.filter(e => e.source_id === source_id).map(e => e.parent_id).sort()).toEqual(['notes-wall', 'trip-day-1'])
  expect((await api.read(alice, workspace_id, source_id)).content.payload.target).toMatchObject({
    entity_id: 'plan', selector: { kind: 'table_record', record_id: 'i2' },
  })
  await pick(page, 'trip-day-1')
  await expect(page.getByTestId('aiws-note-' + source_id)).toContainText('在桥南头等大家')
})

test('An Overview post keeps one record link when its Day is created later and another member replies from Notes', async ({ api, page, browser }) => {
  const ws = await create(api)
  page.on('dialog', d => d.accept())
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
  await day(page).selectOption('D1')
  await page.getByTestId('aiws-quick').click()
  await page.getByTestId('aiws-quick-record').selectOption('i2')
  await page.getByTestId('aiws-quick-note').click()
  await page.getByTestId('aiws-note-draft').locator('textarea').fill('赏樱\n从哪一边上桥？')
  await page.getByTestId('aiws-note-draft-save').click()
  await expect(page.getByTestId('aiws-annotations-filter')).toContainText('从哪一边上桥')
  await page.getByTestId('aiws-annotations-filter-clear').click()
  const list = () => api.outline(alice, ws.workspace_id)
  const [cell] = (await list()).filter(e => e.parent_id === 'notes-wall')
  const source = await api.read(alice, ws.workspace_id, cell.source_id)
  expect(source.parent_id).toBe('page-tips-content')
  expect(source.content.payload.target).toMatchObject({ entity_id: 'plan', selector: { kind: 'table_record', record_id: 'i2' } })
  expect((await list()).some(e => e.entity_id === 'trip-day-1')).toBeFalsy()
  await schedule(page, 'open').click()
  await expect(page.getByTestId('aiws-flow-host')).toBeVisible()
  const dayCard = page.getByTestId('aiws-note-' + cell.source_id)
  await expect(dayCard).toContainText('从哪一边上桥')
  expect((await list()).filter(e => e.source_id === cell.source_id).map(e => e.parent_id).sort()).toEqual(['notes-wall', 'trip-day-1'])
  const peer = await browser.newPage({ ...devices['Pixel 7'], locale: 'zh-CN' })
  try {
    await openWorkspacePage(peer, bob, ws.workspace_id, 'page-tips')
    await notesWall(peer).getByTestId('aiws-note-replies-' + cell.source_id).tap()
    const thread = peer.getByTestId('aiws-annotations-filter')
    await thread.locator('.aiws-reply textarea').fill('从东边上桥')
    await thread.getByTestId('aiws-annotation-save').tap()
    await expect(thread.getByRole('log')).toContainText('从东边上桥')
    await dayCard.getByTestId('aiws-note-replies-' + cell.source_id).click()
    await expect(page.getByTestId('aiws-annotations-filter').getByRole('log')).toContainText('从东边上桥')
    expect((await list()).filter(e => e.parent_id === 'notes-wall')).toHaveLength(1)
  } finally { await peer.close() }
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
  await control(page, 'organizer').getByTestId('trip-show-tools').click()
  await expect(page.getByTestId('aiws-table-plan-1')).toBeVisible()
  await fitAll(page)
  const todo = page.getByTestId('aiws-todo-head-todos-1')
  await expect(todo).toBeInViewport()
  const head = (await todo.boundingBox())!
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
  await expect(detail.frameLocator('.aiws-context-action iframe').getByTestId('trip-memory')).toHaveCount(0)
  await detail.getByTestId('aiws-ctl-panel-close').click()
  await open('memory')
  await detail.frameLocator('.aiws-context-action iframe').getByTestId('trip-memory').click()
  await expect(control(page, 'page-memory-nav').getByTestId('trip-publish')).toBeVisible()
  expect((await api.rpc(alice, 'ws.get_info', { workspace_id: ws.workspace_id })).settings.default_surface).toBe('page-prep')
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
      await expect(control(page, 'page-memory-nav').getByTestId('trip-publish')).toBeVisible()
      await setCanvasMode(page, 'edit')
    }
    await dropMemory(page, m.name, m.x)
    await expect.poll(async () => (await placed(m.name))?.entity_id, { timeout: 45000, message: m.name }).toBeTruthy()
  }
  const blocks = await Promise.all(media.map(m => placed(m.name)))
  const video = (await api.read(alice, ws.workspace_id, blocks[1].source_id)).content.payload
  expect((await api.rpc(alice, 'asset.rate', { workspace_id: ws.workspace_id, object_id: video.object_id, value: 5 })).ok).toBe(true)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-memory')
  await expect(control(page, 'page-memory-nav').getByTestId('trip-publish')).toBeVisible()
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
    await Promise.all([openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary'), openWorkspacePage(peer, 'tok-foot', ws.workspace_id, 'page-itinerary')])
    const head = async () => (await api.rpc(alice, 'ws.get_info', { workspace_id: ws.workspace_id })).head_seq
    const before = await head()
    await day(page).selectOption('D2')
    await choosePlanDay(peer, 'D1')
    await schedule(peer, 'switch').tap()
    await expect(pin(peer, 'p1')).toBeVisible()
    await expect(itinerary(page)).toContainText('远足')
    await expect(day(page)).toHaveValue('D2')
    await picture(page, 'owner-d2')
    await picture(peer, 'companion-d1')
    expect(await head()).toBe(before)
    await peer.getByTestId('aiws-quick').tap()
    await peer.getByTestId('aiws-quick-record').selectOption('i7')
    const input = peer.getByTestId('aiws-quick-files')
    const listing = () => api.rpc(alice, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos-d', places: 'places', items: 'plan', item_fields: { date: 'date', time: 'time', duration: 'duration_min', place: 'place', timezone: 'start_tz', title: 'title' }, footprints: 'footprints' })
    await input.setInputFiles({ name: 'bridge.png', buffer: PNG, mimeType: 'image/png' })
    await expect.poll(async () => (await listing()).members?.['bridge.png']?.item).toBe('i7')
    await input.setInputFiles({ name: 'again.png', buffer: PNG, mimeType: 'image/png' })
    await expect(peer.locator('.aiws-quick-menu')).toContainText('again.png · done')
    const { members } = await listing()
    expect(Object.keys(members)).toEqual(['bridge.png'])
    expect(members['bridge.png'].place).toBe('p1')
    await peer.getByTestId('aiws-notice').filter({ hasText: '已在目录里' }).getByText('关闭').tap()
    await peer.getByTestId('aiws-quick-footprint').tap()
    const form = peer.getByTestId('aiws-quick-visit')
    await expect(form.getByTestId('footprint-place')).toHaveValue('p1')
    const checkin = (await form.boundingBox())!
    expect(checkin.width).toBeLessThan(390)
    expect(checkin.height).toBeLessThanOrEqual(600)
    await picture(peer, 'phone-checkin')
    await form.getByTestId('footprint-full').tap()
    await expect(form.getByTestId('footprint-place')).toHaveValue('河边')
    await form.locator('select').first().selectOption('checkin')
    await form.locator('input[type=datetime-local]').fill('2027-03-25T15:05')
    await form.getByTestId('footprint-save').tap()
    await expect(form).toBeHidden()
    const visits = (await api.table(alice, ws.workspace_id, { source_id: 'footprints' })).rows
    expect(visits).toHaveLength(1)
    expect(visits[0].values).toMatchObject({ attribution: 'self', added_by: 'foot', item: { selector: { record_id: 'i7' } } })
    const visit = await api.rpc('tok-foot', 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'footprints', selector: { kind: 'table_record', record_id: visits[0].record_id } })
    const origin = new URL(visit.content.meta.footprint_id.origin.url)
    expect(origin.origin).toBe(new URL(peer.url()).origin)
    expect(Object.fromEntries(origin.searchParams)).toEqual({ id: 'page-itinerary' })
    await day(page).selectOption('D1')
    await expect(page.getByTestId('aiws-map-sticker-places/p1')).toBeVisible()
    await picture(page, 'bridge')
    const together = async (id: string, result: string) => Promise.all([page, peer].map(async p => {
      await (id === 'trip-memory' ? control(p, 'finish-trip') : bar(p)).getByTestId(id).click()
      await expect(control(p, result === 'trip-day' ? 'trip-day-1-nav' : 'page-memory-nav').getByTestId(result)).toBeVisible({ timeout: 20000 })
      await expect(p.getByTestId('aiws-status-detail')).toBeHidden()
    }))
    await schedule(peer, 'members').tap()
    const beforeDay = await head()
    await together('aiws-schedule-open', 'trip-day')
    expect(await head()).toBe(beforeDay + 1)
    const pages = async () => (await api.rpc(alice, 'doc.outline', { workspace_id: ws.workspace_id })).entities.filter((e: { kind: string }) => e.kind === 'surface')
    expect(await pages()).toHaveLength(6)
    await resolveLunch(api, page, ws, 'shared-lunch')
    await openWorkspacePage(peer, 'tok-foot', ws.workspace_id, 'page-tips')
    await expect(notesWall(peer)).toContainText('12:30 车站东口集合')
    await picture(peer, 'shared-notes')
    const beforeTime = (await api.table(bob, ws.workspace_id, { source_id: 'plan' })).rows.find(r => r.record_id === 'i7')!
    const edit = await api.commit(bob, ws, [
      { op: 'entity.create', entity_id: 'bridge-note', type_id: 'buckyos.richtext', name: '集合', parent_id: 'trip-day-1-content', order_key: 'f',
        payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'bridge' }, content: [{ type: 'text', text: '靠桥集合' }] }] } } },
      { op: 'entity.create', entity_id: 'bridge-view', type_id: 'buckyos.cell', parent_id: 'trip-day-1', order_key: 'f', payload: { view: { type: 'richtext' }, source_ref: { entity_id: 'bridge-note' } } },
      { op: 'table.set_values', source_id: 'plan', values: [{ record_id: 'i7', field_id: 'time', value: '15:10', expect: { rev: beforeTime.revs.time } }] },
    ])
    expect(edit.status, JSON.stringify(edit)).toBe('accepted')
    await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
    await day(page).selectOption('D1')
    await bar(page).getByTestId('aiws-schedule-open').click()
    await expect(page.getByTestId('aiws-block-bridge-view')).toContainText('靠桥集合')
    await expect(page.getByTestId('aiws-block-trip-day-1-plan')).toContainText('15:10')
    await expect(page.getByTestId('aiws-block-trip-day-1-photos').getByRole('button', { name: 'bridge.png', exact: true })).toBeVisible()
    await expect(page.locator('.aiws-paper')).toContainText('12:30 车站东口集合')
    await picture(page, 'day-reused')
    await peer.setViewportSize({ width: 1440, height: 900 })
    await Promise.all([openWorkspacePage(page, alice, ws.workspace_id, 'page-prep'), openWorkspacePage(peer, 'tok-foot', ws.workspace_id, 'page-prep')])
    await expect(control(page, 'organizer').getByTestId('trip-start')).toHaveValue('2027-03-24')
    if (await page.getByTestId('aiws-side-close').isVisible()) await page.getByTestId('aiws-side-close').click()
    await picture(page, 'shared-prep')
    await control(page, 'organizer').getByTestId('trip-start').fill('2027-03-26')
    await control(page, 'organizer').getByTestId('trip-save').click()
    await expect.poll(async () => (await api.table(alice, ws.workspace_id, { source_id: 'trip' })).rows[0].values.start_date).toBe('2027-03-26')
    expect((await api.table(alice, ws.workspace_id, { source_id: 'bookings' })).rows[0].values.date).toBe('2027-03-24')
    expect((await api.table(alice, ws.workspace_id, { source_id: 'footprints' })).rows[0].values.occurred_at).toBe(visits[0].values.occurred_at)
    expect((await api.table(alice, ws.workspace_id, { source_id: 'todos' })).rows.filter(r => r.record_id.startsWith('review-'))).toHaveLength(2)
    const beforeMemory = await head()
    await together('trip-memory', 'trip-publish')
    expect(await head()).toBe(beforeMemory + 1)
    expect(await pages()).toHaveLength(7)
    await control(page, 'page-memory-nav').getByTestId('trip-suggest').click()
    await expect(control(page, 'page-memory-nav').getByTestId('trip-review')).toContainText('bridge.png')
    expect(await head()).toBe(beforeMemory + 1)
    await control(page, 'page-memory-nav').getByTestId('trip-add-picks').click()
    await expect(page.getByRole('button', { name: 'bridge.png' })).toBeVisible()
    expect(await head()).toBe(beforeMemory + 2)
    await picture(page, 'selected')
    const picks = async () => (await api.read(alice, ws.workspace_id, 'page-memory-highlights')).content.payload.config.picks
    const saved = await picks()
    expect((await api.rpc(bob, 'asset.rate', { workspace_id: ws.workspace_id, object_id: members['bridge.png'].object_id, value: 5 })).ok).toBe(true)
    expect(saved).toEqual([{ object_id: members['bridge.png'].object_id, group: 'p1', manual: true }])
    const cover = await api.uploadAsset(alice, ws.workspace_id, Buffer.concat([PNG, Buffer.from('cover-' + ws.workspace_id)]))
    const published = await api.commit(alice, ws, [{ op: 'entity.set_props', entity_id: 'root', key: 'config', props: { cover: { object_id: cover.object_id } } }])
    expect(published.status).toBe('accepted')
    await control(page, 'page-memory-nav').getByTestId('trip-publish-home').click()
    await expect.poll(async () => (await api.rpc(bob, 'ws.get_info', { workspace_id: ws.workspace_id })).settings.default_surface).toBe('page-memory')
    await openWorkspacePage(peer, bob, ws.workspace_id)
    await expect(peer.getByRole('button', { name: 'bridge.png', exact: true })).toBeVisible()
    await picture(peer, 'revisit')
    await openWorkspacePage(page, bob, ws.workspace_id, 'page-prep')
    await control(page, 'finish-trip').getByTestId('trip-memory').click()
    await expect(control(page, 'page-memory-nav').getByTestId('trip-publish')).toBeVisible()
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
  await page.getByTestId('aiws-flow-open-coverage').click()
  await expect(control(page, 'coverage').getByTestId('trip-need-i0')).toContainText('戊, 己')
  await expect(control(page, 'coverage').getByTestId('trip-need-i0')).toContainText('foot')
  await expect(control(page, 'coverage').getByTestId('trip-need-i1')).toContainText('已订齐')
  await expect(control(page, 'coverage').getByTestId('trip-need-i3')).toContainText('未预订')
  await expect(control(page, 'coverage').getByTestId('trip-orders')).toContainText('预算 65000 · 实付 60000')
  await picture(page, 'bookings')
  await control(page, 'coverage').getByTestId('trip-need-i0').getByRole('button', { name: '机票', exact: true }).click()
  await expect(page.getByTestId('aiws-table-record-title')).toContainText('机票')
  await page.getByTestId('aiws-table-record-close').click()
  const initial = (await api.table(alice, workspace_id, { source_id: 'plan' })).rows.find(r => r.record_id === 'i0')!
  expect((await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'plan', values: [
    { record_id: 'i0', field_id: 'date', value: 'D1', expect: { rev: initial.revs.date } },
  ] }])).status).toBe('accepted')
  if (!await page.getByTestId('aiws-floating-coverage').isVisible()) await page.getByTestId('aiws-flow-open-coverage').click()
  await expect(control(page, 'coverage').getByTestId('trip-need-i0')).toHaveAttribute('data-state', 'review')
  expect((await transfer()).values.date).toBe('2027-03-24')
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await day(page).selectOption('D1')
  await expect(itinerary(page)).toContainText('参观展览')
  const move = (await api.table(alice, workspace_id, { source_id: 'plan' })).rows.find(r => r.record_id === 'i3')!
  expect((await api.commit(bob, ws, [{ op: 'table.set_values', source_id: 'plan', values: [
    { record_id: 'i3', field_id: 'date', value: 'D2', expect: { rev: move.revs.date } },
  ] }])).status).toBe('accepted')
  await expect(itinerary(page)).not.toContainText('参观展览')
  await expect(pin(page, 'p2')).toHaveCount(0)
  await day(page).selectOption('D2')
  await expect(itinerary(page)).toContainText('参观展览')
  await expect(pin(page, 'p2')).toHaveCount(1)
  expect((await api.table(alice, workspace_id, { source_id: 'itinerary-events' })).rows).toHaveLength(0)
})

async function branchGroups(api: Api, ws: { workspace_id: string; epoch: string }) {
  for (const [group_id, title] of [['family-a', '兜兜家'], ['family-b', '我们家']]) {
    const at = { workspace_id: ws.workspace_id, group_id }
    expect((await api.rpc(alice, 'acl.set_group', { ...at, title })).ok).toBe(true)
    expect((await api.rpc(alice, 'acl.members', { ...at, add: ['bob'] })).ok).toBe(true)
    const { fields } = (await api.read(alice, ws.workspace_id, 'plan')).content
    const field = fields.find((f: { field_id: string }) => f.field_id === 'group_ids')
    const added = await api.commit(alice, ws, [{ op: 'table.add_option', source_id: 'plan', field_id: field.field_id,
      option: { option_id: group_id, label: group_id }, expect: { rev: field.def_rev } }])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
  }
}

async function splitDay(api: Api) {
  const ws = await create(api, true, { start_date: '2026-12-19', end_date: '2026-12-26' })
  await branchGroups(api, ws)
  const records = [
    item(11, '新波兰科', 'D5', { audience: 'members', group_ids: ['family-a'], period: 'morning' }),
    item(12, 'Las Estacas', 'D5', { audience: 'members', group_ids: ['family-b'], period: 'morning', note: '当天返回' }),
    item(13, 'Roma · 里约热内卢广场', 'D5', { audience: 'members', group_ids: ['family-a'], period: 'afternoon', route: 'Roma' }),
    item(14, 'Condesa · 墨西哥公园', 'D5', { audience: 'members', group_ids: ['family-a'], period: 'afternoon', route: 'Roma' }),
    item(15, '圣诞大餐', 'D5', { period: 'evening', location_text: '墨西哥城', note: '餐厅待定' }),
    item(16, '机场', 'D7', { audience: 'members', group_ids: ['family-b'], time: '08:00' }),
  ]
  const points = [[19.44, -99.20], [18.73, -99.12], [19.42, -99.16], [19.41, -99.17]]
  const result = await api.commit(alice, ws, [
    { op: 'table.insert_records', source_id: 'places', records: points.map(([lat, lon], i) => ({
      record_id: 'place' + i, values: { title: records[i].values.title, lat, lon, category: 'sight' },
    })) },
    { op: 'table.insert_records', source_id: 'plan', records: records.map((r, i) => i < points.length ?
      { ...r, values: { ...r.values, place: ref('places', 'place' + i) } } : r) },
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  return ws
}

test('V01–V06 · desktop map and itinerary stay side by side on the original canvas', async ({ api, page }) => {
  const ws = await splitDay(api)
  const positions = async () => (await api.outline(alice, ws.workspace_id))
    .filter(e => ['places-map', 'overview-table', 'trip-bar'].includes(e.entity_id)).map(e => e.placement)
  const layout = await positions()
  await page.setViewportSize({ width: 844, height: 390 })
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
  await expect(page.getByTestId('aiws-surface-switch')).toBeVisible()
  await expect(page.getByTestId('aiws-floating-places-map')).toHaveCount(0)
  await day(page).selectOption('D5')
  for (const width of [1440, 1024]) {
    await page.setViewportSize({ width, height: width === 1440 ? 960 : 764 })
    await fitAll(page)
    await expect(stations(page)).toHaveCount(5)
    await expect(page.getByTestId('aiws-map-places-map')).toBeInViewport()
    await expect(page.getByTestId('aiws-block-overview-table')).toBeInViewport()
    await expect(pin(page, 'place2')).toHaveCount(1)
    await expect(pin(page, 'place3')).toHaveCount(1)
    await picture(page, 'overview-' + width)
  }
  expect(await positions()).toEqual(layout)
  await pick(page, 'page-tips')
  await expect(notesWall(page)).toBeInViewport()
  await expect(page.getByTestId('aiws-flow-creator')).toHaveCount(0)
  await expect(page.getByTestId('aiws-wall-add')).toHaveCount(1)
  await expect(page.getByTestId('aiws-block-tips-1')).toBeVisible()
})

test.describe('V01–V04 mobile', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })
  test('the phone picker can make the itinerary the default for companions', async ({ api, page, browser }) => {
    const { workspace_id } = await create(api)
    await openWorkspacePage(page, alice, workspace_id)
    await phoneRow(page).getByTestId('mobile-header-title-button').tap()
    const list = page.getByTestId('aiws-surface-list')
    await expect(list.getByTestId('aiws-surface-item-page-prep').getByTestId('aiws-surface-default-badge')).toBeVisible()
    await list.getByTestId('aiws-surface-more-page-itinerary').tap()
    await page.getByTestId('aiws-surface-default-page-itinerary').tap()
    await expect(list.getByTestId('aiws-surface-item-page-itinerary').getByTestId('aiws-surface-default-badge')).toBeVisible()
    await expect(list.getByTestId('aiws-surface-default-badge')).toHaveCount(1)
    const peer = await browser.newPage({ ...devices['iPhone 13'] })
    try {
      await openWorkspacePage(peer, bob, workspace_id)
      await expect(peer.getByTestId('aiws-floating-overview-table')).toBeVisible()
    } finally { await peer.close() }
  })

  test('Back from the map restores the itinerary, then returns to the phone workspace list', async ({ api, page }) => {
    const { workspace_id } = await create(api)
    const before = await api.headSeq(alice, workspace_id)
    await page.route('https://tile.openstreetmap.org/**', route => route.fulfill({ contentType: 'image/png', body: PNG }))
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    const back = phoneRow(page).getByTestId('mobile-header-back')
    const plan = page.getByTestId('aiws-floating-overview-table')
    await expect(plan).toBeVisible()
    await schedule(page, 'switch').tap()
    await expect(page.getByTestId('aiws-floating-places-map')).toBeVisible()
    await back.tap()
    await expect(plan).toBeVisible()
    await page.setViewportSize({ width: 844, height: 390 })
    await back.tap()
    await expect(page.getByTestId('aiws-list')).toHaveClass(/is-phone/)
    await expect(phoneRow(page)).toBeVisible()
    await page.addInitScript(() => Object.defineProperty(screen, 'orientation', { value: undefined }))
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    await expect(plan).toBeVisible()
    await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true')
    expect(await api.headSeq(alice, workspace_id)).toBe(before)
  })

  test('a hidden phone view returns on re-entry and nested alternate views return to the primary', async ({ api, page }) => {
    const { workspace_id } = await create(api)
    const before = await api.headSeq(alice, workspace_id)
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    const plan = page.getByTestId('aiws-floating-overview-table')
    await expect(plan).toBeVisible()
    await openPhoneMenu(page, ['aiws-menu-view', 'aiws-menu-floating'])
    await page.getByTestId('aiws-hide-overview-table').tap()
    await expect(plan).toBeHidden()
    await page.keyboard.press('Escape')
    await pick(page, 'page-photos', true)
    const album = page.getByTestId('aiws-mobile-album')
    await expect(album).toBeVisible()
    await showBlock(page, 'footprints-passport')
    await showBlock(page, 'stamps')
    const back = phoneRow(page).getByTestId('mobile-header-back')
    await back.tap()
    await expect(page.getByTestId('aiws-floating-footprints-passport')).toBeVisible()
    await back.tap()
    await expect(album).toBeVisible()
    await pick(page, 'page-itinerary', true)
    await expect(plan).toBeVisible()
    expect(await api.headSeq(alice, workspace_id)).toBe(before)
  })

  test('sandboxed itinerary and toolbar fit their phone slots across zoom, resize and map switches', async ({ api, page, browserName }) => {
    test.skip(browserName !== 'chromium', 'Chromium device emulation with independent frame zoom')
    const ws = await create(api)
    const before = await api.headSeq(alice, ws.workspace_id)
    await page.setViewportSize({ width: 393, height: 852 })
    // Reproduce a zoomed subframe with a shrunken paint area, leaving the shell at its normal size.
    await page.addInitScript(() => {
      if (window === top) window.addEventListener('DOMContentLoaded', () => {
        const style = document.createElement('style')
        style.textContent = '.aiws-floating-frame .aiws-html-frame { width: 66.6667%; height: 66.6667%; zoom: 1.25 }'
        document.head.append(style)
      })
    })
    await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
    const check = async (width: number, height: number) => {
      await expect(itinerary(page)).toBeVisible()
      await expect(schedule(page, 'switch')).toBeInViewport()
      for (const [id, w, h] of [['overview-table', width, height], ['trip-bar', 132, 44]] as const) {
        const slot = page.getByTestId('aiws-block-' + id)
        await expect.poll(() => slot.locator('iframe').evaluate(el => {
          const rect = el.getBoundingClientRect()
          return [Math.round(rect.width), Math.round(rect.height)]
        })).toEqual([w, h])
        await expect.poll(() => control(page, id).locator('body').evaluate(() => [innerWidth, innerHeight])).toEqual([w, h])
      }
    }
    await check(393, 852)
    await page.setViewportSize({ width: 375, height: 790 })
    await check(375, 790)
    await schedule(page, 'switch').tap()
    await expect(page.getByTestId('aiws-map-places-map')).toBeVisible()
    await schedule(page, 'switch').tap()
    await check(375, 790)
    expect(await api.headSeq(alice, ws.workspace_id)).toBe(before)
  })

  test('Notes opens on the wall and keeps wizard preferences accessible without creating discussions', async ({ api, page }) => {
    const { workspace_id } = await api.rpc(alice, 'ext.create_from_template', {
      pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip', title: 'Notes ' + Date.now(),
      data: { destination: { name: 'Kyoto' }, members, notes: [{ member: '乙', kind: 'diet', text: '午饭不要花生' }] },
    })
    expect(workspace_id).toBeTruthy()
    const rows = async () => (await api.table(alice, workspace_id, { source_id: 'tips' })).rows
    const before = await rows()
    expect(before).toMatchObject([{ values: { who: '乙', kind: 'diet', text: '午饭不要花生' } }])
    const head = await api.headSeq(alice, workspace_id)
    await openWorkspacePage(page, alice, workspace_id, 'page-tips')
    const wall = notesWall(page)
    const add = page.getByTestId('aiws-wall-add')
    await expect(wall).toBeInViewport()
    await expect(wall.locator('.aiws-paper')).toHaveCount(0)
    await expect(add).toHaveCount(1)
    await expect(page.getByTestId('aiws-start-note')).toHaveCount(0)
    await openOutline(page)
    await page.getByTestId('aiws-phone-tree-objects').tap()
    await page.getByTestId('aiws-phone-object-tips-1').tap()
    const preference = page.getByTestId('aiws-block-tips-1').getByTestId('aiws-table-card')
    await expect(preference).toContainText('午饭不要花生')
    expect(await api.headSeq(alice, workspace_id)).toBe(head)
    await preference.tap()
    const tip = page.getByTestId('aiws-record-field-text').getByRole('textbox')
    await tip.fill('午饭不要花生和坚果')
    await tip.blur()
    await expect.poll(async () => (await rows())[0].values.text).toBe('午饭不要花生和坚果')
    await page.getByTestId('aiws-table-record-close').tap()
    const edited = await rows()
    await page.getByTestId('aiws-wall-expand').tap()
    await expect(page.getByTestId('aiws-floating-notes-wall')).toBeVisible()
    await expect(wall.locator('.aiws-paper')).toHaveCount(0)
    expect(await api.headSeq(alice, workspace_id)).toBe(head + 1)
    await add.tap()
    await page.getByTestId('aiws-note-draft').locator('textarea').fill('集合时间\n明早八点见')
    await page.getByTestId('aiws-note-draft-save').tap()
    await expect(page.getByTestId('aiws-note-draft')).toHaveCount(0)
    await expect(page.getByTestId('aiws-annotations-filter')).toHaveCount(0)
    await expect(wall.locator('.aiws-paper')).toContainText('明早八点见')
    await picture(page, 'notes-wall')
    expect(await rows()).toEqual(edited)
    expect(await api.headSeq(alice, workspace_id)).toBe(head + 2)
    await openWorkspacePage(page, bob, workspace_id, 'page-tips')
    await expect(notesWall(page).locator('.aiws-paper')).toContainText('明早八点见')
    await openOutline(page)
    const [cell] = (await api.outline(bob, workspace_id)).filter(e => e.parent_id === 'notes-wall')
    await expect(outlineItem(page, cell.entity_id)).toContainText('集合时间')
    await outlineItem(page, cell.entity_id).tap()
    await expect(wall.getByTestId('aiws-wall-cell-' + cell.entity_id)).toBeInViewport({ ratio: .99 })
    expect(await api.headSeq(alice, workspace_id)).toBe(head + 2)
  })
  test('two viewers select different days and groups on the same map', async ({ api, page, browser }) => {
    const ws = await splitDay(api)
    const before = await api.headSeq(bob, ws.workspace_id)
    const peer = await browser.newPage({ ...devices['Pixel 7'], locale: 'zh-CN' })
    try {
      for (const [viewer, token, group] of [[page, bob, 'family-a'], [peer, alice, 'family-b']] as const) {
        await openWorkspacePage(viewer, token, ws.workspace_id, 'page-itinerary')
        await schedule(viewer, 'switch').tap()
        await selectRange(viewer, 'D5', 'all')
        await openPhoneFilters(viewer)
        await schedule(viewer, 'group-' + group).tap()
      }
      await expect(pin(peer, 'place1')).toBeVisible()
      await expect(pin(page, 'place1')).toHaveCount(0)
      await selectRange(page, 'D7', 'D5')
      await expect(page.locator('.aiws-map-visit')).toHaveCount(0)
      await expect(pin(peer, 'place1')).toBeVisible()
      await schedule(peer, 'switch').tap()
      await expect(planDay(peer)).toContainText('D5')
      await expect(stations(peer)).toHaveCount(2)
      await expect(schedule(page, 'members')).toHaveAccessibleName(/兜兜家/)
      expect(await api.headSeq(bob, ws.workspace_id)).toBe(before)
    } finally {
      await peer.close()
    }
  })

  test('A shared day title updates the phone outline and leaves the split itinerary intact', async ({ api, page }) => {
    const { workspace_id } = await splitDay(api)
    const plan = async () => (await api.table(alice, workspace_id, { source_id: 'plan' })).rows
    const before = await plan()
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    await choosePlanDay(page, 'D5')
    await expect(planDay(page)).toContainText('分组出游')
    for (const [value, expected] of [['圣诞夜漫步', '圣诞夜漫步'], ['', '分组出游']]) {
      await planDay(page).tap()
      await controller(page).getByTestId('trip-edit-day-title').tap()
      await controller(page).getByTestId('trip-art-title').fill(value)
      if (value) await picture(page, 'day-title-editor')
      await controller(page).getByTestId('trip-save-title').tap()
      await expect(planDay(page)).toContainText(expected)
      await expect(itinerary(page).locator('.split .join')).toHaveCount(1)
      await openOutline(page)
      await expect(outlineItem(page, 'D5')).toContainText(expected)
      await outlineItem(page, 'D5').tap()
    }
    expect(await plan()).toEqual(before)
  })

  test('D5 shares the selected family across the map and itinerary, with one dinner and a reset on D7', async ({ api, page }) => {
    const ws = await splitDay(api)
    const before = await api.headSeq(bob, ws.workspace_id)
    await openWorkspacePage(page, bob, ws.workspace_id, 'page-itinerary')
    const chip = (key: string) => schedule(page, key)
    const mode = chip('switch')
    const items = stations(page)
    await expect(mode).toHaveAccessibleName('地图')
    await choosePlanDay(page, 'D5')
    await expect(itinerary(page).locator('.split .join')).toHaveCount(1)
    await expect(itinerary(page).locator('.split .tracks path').first()).toHaveAttribute('d', /^M/)
    await expect(items).toHaveCount(5)
    await picture(page, 'd5-plan')
    await mode.tap()
    await expect(mode).toHaveAccessibleName('行程路线')
    await openOutline(page)
    await expect(outlineItem(page, 'D5')).toContainText('12/24')
    await outlineItem(page, 'D5').tap()
    for (const [group, own, other, count] of [['兜兜家', 0, 1, 4], ['我们家', 1, 0, 2]] as const) {
      await openPhoneFilters(page)
      await expect(chip('panel-filters')).toBeInViewport()
      await expect(chip('panel-filters')).toHaveCSS('width', '242px')
      if (!own) await picture(page, 'd5-filters')
      await chip(own ? 'group-family-b' : 'group-family-a').tap()
      await expect(chip('members')).toHaveAccessibleName(new RegExp(group))
      await expect(pin(page, 'place' + own)).toBeVisible()
      await expect(pin(page, 'place' + other)).toHaveCount(0)
      await picture(page, 'd5-map-' + group)
      await mode.tap()
      await expect(mode).toHaveAccessibleName('地图')
      await expect(items).toHaveCount(count)
      await picture(page, 'd5-plan-' + group)
      await expect(items.filter({ hasText: '圣诞大餐' })).toHaveCount(1)
      await expect(items.filter({ hasText: own ? 'Las Estacas' : '新波兰科' })).toHaveCount(1)
      if (!own) {
        const roma = items.filter({ hasText: 'Roma' })
        await expect(roma.getByText(/Roma/)).toHaveCount(1)
        await roma.locator('.main-button').tap()
        await expect(roma.locator('.main-button')).toHaveAttribute('aria-expanded', 'true')
        await roma.getByTestId('trip-map').tap()
        await expect(pin(page, 'place2')).toHaveClass(/is-selected/)
        await expect(page.getByTestId('aiws-map-navigate-here')).toHaveAttribute('href', /destination=19.42%2C-99.16/)
        await page.keyboard.press('Escape')
      } else await mode.tap()
      await expect(mode).toHaveAccessibleName('行程路线')
      await expect(chip('members')).toHaveAccessibleName(new RegExp(group))
      await selectRange(page, 'D5', 'D5')
      await expect(pin(page, own ? 'place1' : 'place2')).toBeVisible()
    }
    await page.setViewportSize({ width: 320, height: 700 })
    await openPhoneFilters(page)
    await chip('group-family-a').tap()
    await expect(chip('members')).toHaveAccessibleName(/兜兜家/)
    await mode.tap()
    await expect(mode).toHaveAccessibleName('地图')
    await expect(items).toHaveCount(4)
    await choosePlanDay(page, 'D7')
    await expect(items).toHaveCount(0)
    await expect(itinerary(page)).toContainText('当天没有安排')
    await mode.tap()
    await expect(page.getByTestId('aiws-map-view-places-map')).toBeVisible()
    await expect(page.locator('.aiws-map-visit')).toHaveCount(0)
    await selectRange(page, 'D7', 'D7')
    await mode.tap()
    await expect(mode).toHaveAccessibleName('地图')
    await expect(planDay(page)).toContainText('D7')
    await openPhoneFilters(page)
    await chip('group-all').tap()
    await expect(items).toHaveCount(1)
    await expect(items).toContainText('机场')
    await page.setViewportSize({ width: 844, height: 390 })
    await choosePlanDay(page, 'D5')
    await expect(items).toHaveCount(5)
    const dinner = items.filter({ hasText: '圣诞大餐' })
    await dinner.scrollIntoViewIfNeeded()
    await picture(page, 'd5-landscape')
    await dinner.locator('.main-button').tap()
    await expect(dinner.getByTestId('trip-more')).toBeVisible()
    await dinner.locator('.main-button').tap()
    await expect(dinner.locator('.main-button')).toHaveAttribute('aria-expanded', 'false')
    expect(await api.headSeq(bob, ws.workspace_id)).toBe(before)
  })

  test('the title picker opens bookings flow, photos and a fixed Day without losing personal filters', async ({ api, page }) => {
    const { workspace_id } = await splitDay(api)
    page.on('dialog', dialog => dialog.accept())
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    await choosePlanDay(page, 'D5')
    await schedule(page, 'members').tap()
    await schedule(page, 'open').tap()
    const dayPlan = page.getByTestId('aiws-block-trip-day-5-plan')
    await expect(dayPlan).toContainText('圣诞大餐')
    const before = await api.headSeq(alice, workspace_id)
    await pick(page, 'page-itinerary', true)
    await openPhoneFilters(page)
    await schedule(page, 'group-family-b').tap()
    await pick(page, 'page-bookings', true)
    const flow = page.getByTestId('aiws-flow-host')
    for (const id of ['aiws-cell-frame-booking-notes-1', 'aiws-cell-frame-bookings-1', 'aiws-todo-bookings-todos']) {
      await expect(flow.getByTestId(id)).toBeAttached()
    }
    await expect(page.getByTestId('aiws-floating-bookings-1')).toHaveCount(0)
    await flow.getByTestId('aiws-flow-open-expenses-1').tap()
    await expect(page.getByTestId('aiws-floating-expenses-1')).toBeVisible()
    for (const [id, first, other] of [['page-photos', 'photos', 'all-photos'], ['page-prep', 'organizer', 'plan-1']]) {
      await pick(page, id, true)
      await expect(page.getByTestId('aiws-floating-' + first)).toBeVisible()
      await expect(page.locator('.aiws-reading-nav, [data-floating-id=trip-bar]')).toHaveCount(0)
      if (id === 'page-photos') await expect(page.getByTestId('aiws-mobile-album')).toHaveAttribute('data-mode', 'wall')
      await showBlock(page, other)
      if (id === 'page-photos') {
        await expect(page.getByTestId('aiws-mobile-album')).toHaveAttribute('data-mode', 'all')
        await expect(page.getByTestId('aiws-directory-device')).toHaveCount(1)
        await page.getByTestId('aiws-album-switch').tap()
        await expect(page.getByTestId('aiws-mobile-album')).toHaveAttribute('data-mode', 'wall')
        await showBlock(page, 'footprints-passport')
        await expect(page.getByTestId('aiws-passport-empty')).toContainText('0')
        await expect(page.getByTestId('aiws-mobile-album')).toHaveCount(0)
        await showBlock(page, 'footprints-timeline')
        await showBlock(page, 'stamps')
        await expect(page.getByTestId('aiws-mobile-album')).toHaveCount(0)
      }
    }
    await pick(page, 'page-tips', true)
    await expect(page.getByTestId('aiws-floating-notes-wall')).toBeVisible()
    await expect(notesWall(page)).toHaveCount(1)
    await expect(page.getByTestId('aiws-wall-add')).toBeInViewport({ ratio: .99 })
    await expect(page.locator('.aiws-reading-nav, [data-floating-id=trip-bar]')).toHaveCount(0)
    await pick(page, 'trip-day-5', true)
    await expect(page.getByTestId('aiws-flow-host')).toBeVisible()
    await expect(page.locator('.aiws-reading-nav, [data-floating-id=trip-bar]')).toHaveCount(0)
    await expect(dayPlan).toContainText('新波兰科')
    await expect(dayPlan).toContainText('Las Estacas')
    await expect(dayPlan).not.toContainText('机场')
    await expect(control(page, 'trip-day-5-nav').getByTestId('trip-day')).toContainText('2026-12-24')
    await pick(page, 'page-itinerary', true)
    await expect(planDay(page)).toContainText('D5')
    await expect(stations(page)).toHaveCount(2)
    await schedule(page, 'switch').tap()
    await selectRange(page, 'D5', 'D5')
    await expect(schedule(page, 'members')).toHaveAccessibleName(/我们家/)
    await expect(pin(page, 'place1')).toBeVisible()
    await expect(pin(page, 'place0')).toHaveCount(0)
    expect(await api.headSeq(alice, workspace_id)).toBe(before)
  })
})

test('V05 · a heading font loads on demand, round trips by URL and falls back offline', async ({ page, api }) => {
  const ws = await splitDay(api)
  const reading = { header: { title: 'México' }, regions: [{ items: [{ entity_id: 'overview-table' }] }] }
  const configured = await api.commit(alice, ws, [{ op: 'entity.set_props', entity_id: 'page-itinerary', key: 'config', props: { reading } }])
  expect(configured.status).toBe('accepted')
  const url = 'https://fonts.example.invalid/trip.ttf'
  const headers = { 'access-control-allow-origin': '*' }
  let downloads = 0
  await page.route(url, async route => {
    downloads++
    await route.fulfill({ path: 'node_modules/pdfjs-dist/standard_fonts/LiberationSans-Regular.ttf', contentType: 'font/ttf', headers })
  })
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
  const title = page.locator('.aiws-read-header h1')
  await expect(title).toContainText('México')
  for (const key of ['mexico', 'kyoto', 'plain']) {
    await page.getByTestId('aiws-reading-style').click()
    await page.getByTestId('aiws-theme-variant').selectOption(key)
    await page.getByTestId('aiws-reading-save').click()
    await expect(page.getByTestId('aiws-reading-settings')).toHaveCount(0)
    await expect(page.locator('.aiws-read-header')).toHaveAttribute('data-art', String(key !== 'plain'))
    await picture(page, 'read-' + key)
  }
  expect(downloads).toBe(0)
  await page.getByTestId('aiws-reading-style').click()
  const dialog = page.getByTestId('aiws-reading-settings')
  await dialog.locator('details').filter({ has: page.getByTestId('aiws-font-heading') }).locator('summary').click()
  await page.getByTestId('aiws-font-heading').fill('Test Serif')
  await dialog.getByLabel('heading URL').fill('javascript:alert(1)')
  await expect(page.getByTestId('aiws-reading-save')).toBeDisabled()
  await dialog.getByLabel('heading URL').fill(url)
  await page.getByTestId('aiws-reading-save').click()
  await expect(dialog).toHaveCount(0)
  const loaded = () => title.evaluate(el => Array.from(document.fonts).find(f => getComputedStyle(el).fontFamily.includes(f.family))?.status)
  await expect.poll(loaded).toBe('loaded')
  expect(downloads).toBeGreaterThan(0)
  const clone = await api.rpc(alice, 'ws.clone', { workspace_id: ws.workspace_id })
  const exported = await api.rpc(alice, 'doc.export', { workspace_id: ws.workspace_id, mode: 'share', self_contained: true })
  const imported = await api.importPackage(alice, await api.download(exported.download), 'new')
  for (const copy of [clone, imported]) {
    const info = await api.rpc(alice, 'ws.get_info', { workspace_id: copy.workspace_id })
    expect(info.settings.theme.fonts.heading).toEqual({ family: 'Test Serif', url })
  }
  await page.unroute(url)
  await page.route(url, route => route.abort('internetdisconnected'))
  await openWorkspacePage(page, alice, imported.workspace_id, 'page-itinerary')
  await expect.poll(loaded).toBe('error')
  await expect(title).toContainText('México')
  await expect(title).toBeVisible()
  await expect(title).toHaveCSS('font-family', /serif/)
})

test('T02 · an existing trip previews artwork and keeps its custom reading layout during upgrade', async ({ api, page }) => {
  const ws = await splitDay(api)
  const { workspace_id } = ws
  const original = async (id: string) => (await api.read(alice, workspace_id, id)).content.payload
  const placement = async () => (await api.outline(alice, workspace_id)).find(e => e.entity_id === 'overview-table')?.placement
  const layout = await placement()
  expect(layout).toBeTruthy()
  const presets = (await original('overview-table')).config.filter_presets
  expect(presets).toMatchObject({ source: { entity_id: 'trip_routes' }, param: 'route' })
  const custom = { variant: 'plain', tokens: { ink: '#302020' }, styles: { sand: { for: 'note', background: '#ffffff' } } }
  const reading = { header: { title: 'México' }, nav: [{ label: '日程', entity_id: 'page-itinerary' }],
    regions: [{ items: [{ entity_id: 'trip-bar' }] }, { items: [{ entity_id: 'overview-table' }] }] }
  const setup = await api.commit(alice, ws, [
    { op: 'entity.set_props', entity_id: 'root', key: 'config', props: { theme: custom } },
    { op: 'entity.set_props', entity_id: 'page-itinerary', key: 'config', props: { reading } },
    { op: 'entity.set_props', entity_id: 'overview-table', key: 'config', props: { filter_presets: null } },
  ])
  expect(setup.status, JSON.stringify(setup)).toBe('accepted')
  const info = () => api.rpc(alice, 'ws.get_info', { workspace_id })
  const before = (await info()).head_seq
  const beforePlan = (await api.table(alice, workspace_id, { source_id: 'plan' })).rows
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await expect(page.getByTestId('aiws-block-overview-table')).toBeVisible()
  await mainMenu(page, 'aiws-menu-surface', 'aiws-menu-reading-style')
  const source = page.getByTestId('aiws-reading-template')
  await source.selectOption('team-trip.buckyos.bns.did/team-trip')
  await page.getByTestId('aiws-preview-theme').click()
  await page.getByTestId('aiws-template-variant').selectOption('mexico')
  await expect(page.locator('.aiws-read-preview img')).toBeVisible()
  expect((await info()).head_seq).toBe(before)
  await page.getByTestId('aiws-import-theme').click()
  await expect(page.getByTestId('aiws-preview-theme')).toHaveCount(0)
  await expect.poll(async () => (await info()).settings.theme.variant).toBe('mexico')
  const theme = (await info()).settings.theme
  expect(theme.tokens.ink).toBe(custom.tokens.ink)
  expect(theme.styles.sand).toEqual(custom.styles.sand)
  expect((await original('page-itinerary')).config.reading).toEqual(reading)
  const themed = (await info()).head_seq
  await source.selectOption('team-trip.buckyos.bns.did/team-trip')
  await page.getByTestId('aiws-preview-migration').click()
  await expect(page.getByTestId('aiws-template-changes')).toBeVisible()
  await page.getByTestId('aiws-cancel-migration').click()
  expect((await info()).head_seq).toBe(themed)
  await page.getByTestId('aiws-preview-migration').click()
  await page.getByTestId('aiws-confirm-migration').click()
  await expect.poll(async () => (await info()).head_seq).toBe(themed + 1)
  await expect(page.getByTestId('aiws-reading')).toBeVisible()
  await expect(page.locator('.aiws-read-header')).toHaveAttribute('data-art', 'true')
  expect((await original('page-itinerary')).config.reading).toEqual(reading)
  await day(page).selectOption('D5')
  await expect(stations(page)).toHaveCount(5)
  expect((await original('overview-table')).config.filter_presets).toEqual(presets)
  expect(await placement()).toEqual(layout)
  expect((await api.table(alice, workspace_id, { source_id: 'plan' })).rows).toEqual(beforePlan)
  await picture(page, 'upgraded-mexico')
})

const photoTarget = (entity_id: string, record_id: string) => ({ entity_id, selector: { kind: 'table_record', record_id } })

async function springAlbum(api: Api) {
  const { workspace_id } = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: '京都' }, members: [{ user_id: 'alice', name: '小满' }, { user_id: 'bob', name: '阿哲' }, { user_id: 'foot', name: 'Maya' }],
      dates: { start_date: '2027-04-12', end_date: '2027-04-15' } },
  })
  const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
  const ws = { workspace_id, epoch }
  const trip = [
    ['清水寺', 0, [16, 4, 7, 6, 17, 5], [16, 7, 6]],
    ['二年坂', 1, [18, 20, 19, 9, 21, 8], [8, 9, 20]],
    ['祇园', 1, [1, 11, 10, 22], [11, 22, 10]],
    ['鸭川', 1, [23, 3, 2], [23, 3, 2]],
    ['岚山', 2, [24, 0, 12, 26, 13, 27, 25], [0, 12, 25]],
    ['伏见稻荷大社', 3, [29, 28, 14], [14, 28, 29]],
    ['奈良公园', 3, [15, 30, 31], [15, 31, 30]],
  ] as const
  const captions = ['开往春天', '窗外的小院', '灯亮了', '鸭川的夜', '清水舞台', '朱红色的门', '一枝樱花', '我们俩',
    '夕阳下的八坂塔', '抹茶时间', '开饭啦', '祇园夜色', '竹林深处', '庭院里的春天', '千本鸟居', '小鹿，你好',
    '春日限定', '许个愿', '咔嚓！', '团子', '两个人的散步', '橘猫午睡', '干杯！', '日落时分',
    '樱花列车', '河上小船', '抬头一片绿', '抹茶一碗', '石狐狸', '朱红鸟居', '第一口仙贝', '樱花树下']
  const samples = process.env.AIWS_E2E_ALBUM_SAMPLES
  const files = trip.flatMap(([, day, ids], index) => ids.map((id, i) => ({
    id, name: String(index) + i + (samples ? '.webp' : '.png'), date: '2027-04-' + (12 + day), place: 'p' + index,
    token: [3, 7, 10, 15, 17, 21, 22, 27, 31].includes(id) ? alice : id % 2 ? bob : 'tok-foot',
  })))
  const object = new Map<number, string>()
  const entity_id = 'photos-d'
  for (const token of [alice, bob, 'tok-foot']) {
    const uploads = files.filter(f => f.token === token)
    for (const { id } of uploads) {
      const bytes = samples ? readFileSync(samples + '/' + id + '.webp') : Buffer.concat([PNG, Buffer.from('spring-' + id)])
      object.set(id, (await api.uploadAsset(token, workspace_id, bytes)).object_id)
    }
    const saved = await api.commit(token, ws, uploads.map(({ name, id }) => ({
      op: 'dir.set_member', entity_id, name, member: { kind: 'file', object_id: object.get(id) }, expect: { rev: 0 },
    })))
    expect(saved.status, JSON.stringify(saved)).toBe('accepted')
  }
  const { members } = await api.rpc(alice, 'dir.list', { workspace_id, entity_id })
  const picks = trip.flatMap(([, , , ids], index) => ids.map(id => ({ object_id: object.get(id), group: 'p' + index, manual: true, note: captions[id] })))
  const linked = await api.commit(alice, ws, [
    { op: 'table.insert_records', source_id: 'places', records: trip.map(([title, day], index) => ({
      record_id: 'p' + index, values: { title, day: day + 1, order: String.fromCharCode(98 + index) },
    })) },
    { op: 'entity.set_props', entity_id: 'page-photos', key: 'config', props: { theme: { variant: 'kyoto' } } },
    { op: 'entity.set_props', entity_id: 'photos', key: 'config', props: { picks } },
    ...files.map(({ name, place, date }) => ({ op: 'dir.link', entity_id, name, expect: { rev: members[name].rev },
      link: { place: photoTarget('places', place), date } })),
  ])
  expect(linked.status, JSON.stringify(linked)).toBe('accepted')
  return workspace_id
}

test.describe('Phone album', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['iPhone 13'].userAgent, viewport: { width: 390, height: 844 } })

  test('a companion can download the original from photo details on a phone with file sharing', async ({ api, page }) => {
    const ws = await create(api, true)
    const { object_id } = await api.uploadAsset(alice, ws.workspace_id, PNG)
    const result = await api.commit(alice, ws, [
      { op: 'dir.set_member', entity_id: 'photos-d', name: '京都.png', member: { kind: 'file', object_id }, expect: { rev: 0 } },
    ])
    expect(result.status).toBe('accepted')
    await page.addInitScript(() => {
      Object.defineProperty(navigator, 'canShare', { value: () => true })
      Object.defineProperty(navigator, 'share', { value: async () => {} })
    })
    await openWorkspacePage(page, bob, ws.workspace_id, 'page-photos')
    await page.getByTestId('aiws-album-switch').tap()
    await page.getByTestId('aiws-album-grid').getByRole('button', { name: '京都.png' }).tap()
    const detail = page.getByTestId('aiws-album-detail')
    await detail.getByTestId('aiws-album-actions').tap()
    const button = detail.getByTestId('aiws-album-download')
    await expect(button).toHaveAccessibleName('下载到本机')
    const download = page.waitForEvent('download')
    await button.tap()
    const saved = await download
    expect(saved.suggestedFilename()).toBe('京都.png')
    expect(readFileSync(await saved.path())).toEqual(PNG)
    await expect(detail).toBeVisible()
    await expect(button).toHaveCount(0)
  })

  test('the album cover reaches the top and scrolling photos stay below the phone title', async ({ api, page }) => {
    const id = await springAlbum(api)
    await openWorkspacePage(page, alice, id, 'page-photos')
    const wall = page.getByTestId('aiws-wall')
    await page.getByTestId('aiws-tab').evaluate(el => el.style.setProperty('--buckyos-inset-top', '114px'))
    await expect(wall).toHaveCSS('padding-top', '114px')
    await expect(wall.locator('header')).toContainText('京都')
    expect((await wall.locator('header').boundingBox())!.y).toBeCloseTo(0, 0)
    expect((await wall.locator('header strong').boundingBox())!.y).toBeGreaterThanOrEqual(114)
    const photo = wall.locator('.aiws-album-frame').first()
    await wall.evaluate(el => {
      const frame = el.querySelector('.aiws-album-frame')!.getBoundingClientRect()
      el.scrollTop += frame.top + frame.height / 2 - 114
    })
    await expect.poll(() => photo.evaluate(el => {
      const rect = el.getBoundingClientRect()
      return [100, 130].map(y => el.contains(document.elementFromPoint(rect.left + rect.width / 2, y)))
    })).toEqual([false, true])
  })

  test('32 photos share one full-screen canvas, personal filters and stable place anchors', async ({ api, page, browserName }) => {
    test.setTimeout(120_000)
    const id = await springAlbum(api)
    const head = await api.headSeq(alice, id)
    await openWorkspacePage(page, alice, id, 'page-photos')
    const album = page.getByTestId('aiws-mobile-album')
    const wall = page.getByTestId('aiws-wall')
    const grid = page.getByTestId('aiws-album-grid')
    const groups = grid.locator('section[data-group]')
    const cards = grid.getByTestId('aiws-directory-member')
    const counts = () => groups.evaluateAll(sections => sections.map(s => s.querySelectorAll('[data-member]').length))
    const capture = async (name: string) => {
      await expect.poll(() => page.locator('.aiws-album .aiws-dir-thumb, .aiws-phone-tree .aiws-dir-thumb').evaluateAll(thumbs =>
        thumbs.filter(el => {
          const r = el.getBoundingClientRect()
          return r.width > 0 && r.top < innerHeight && r.bottom > 0
        }).every(el => !!el.querySelector('img')?.naturalWidth))).toBe(true)
      await expect(page.getByTestId('aiws-status-row')).not.toContainText('待同步')
      await picture(page, 'album-' + (browserName === 'chromium' ? '' : browserName + '-') + name)
    }
    const checkFrame = async (width: number, height: number) => {
      await expect.poll(() => album.boundingBox()).toEqual({ x: 0, y: 0, width, height })
      await expect(album.getByTestId('aiws-directory-device')).toHaveCount(1)
      for (const button of await album.locator('.aiws-album-pill button, .aiws-album-upload').all()) {
        await expect(button).toBeInViewport({ ratio: .99 })
        await expect.poll(() => button.evaluate(el => {
          const { x, y, width, height } = el.getBoundingClientRect()
          return el.contains(document.elementFromPoint(x + width / 2, y + height / 2))
        })).toBe(true)
      }
    }
    await expect(album).toHaveAttribute('data-mode', 'wall')
    await expect(wall.locator('header')).toContainText('京都')
    await expect(wall.locator('header')).toContainText('2027-04-12')
    await expect(wall.locator('button.aiws-album-frame')).toHaveCount(21)
    await expect(wall.getByTestId('aiws-album-station')).toHaveCount(7)
    await expect(wall.locator('button.aiws-album-frame').first().locator('img').first()).toBeVisible()
    for (const [width, height] of [[320, 568], [844, 390], [390, 844]]) {
      await page.setViewportSize({ width, height })
      await checkFrame(width, height)
      const upload = await album.getByTestId('aiws-directory-device').boundingBox()
      await capture('wall-' + width)
      await page.getByTestId('aiws-album-switch').tap()
      await expect(cards).toHaveCount(32)
      await expect.poll(counts).toEqual([6, 13, 7, 6])
      await checkFrame(width, height)
      await expect.poll(() => album.getByTestId('aiws-directory-device').boundingBox()).toEqual(upload)
      await expect(cards.first().locator('img').first()).toBeVisible()
      await capture('all-' + width)
      await page.getByTestId('aiws-album-switch').tap()
    }
    await openOutline(page)
    await expect(outlineItem(page, 'group-p0')).toBeVisible()
    await expect(outlineItem(page, 'group-p0').locator('img')).toBeVisible()
    await capture('outline')
    const jump = async () => {
      await page.getByTestId('aiws-phone-tree-search').fill('岚山')
      await expect(outlineItem(page, 'group-p0')).toHaveCount(0)
      await outlineItem(page, 'group-p4').tap()
    }
    await jump()
    const station = wall.locator('[data-group="p4"] h3')
    await expect(station).toBeInViewport({ ratio: .99 })
    const y = (await station.boundingBox())!.y
    await station.getByTestId('aiws-album-station').tap()
    await expect(cards).toHaveCount(7)
    await cards.nth(1).tap()
    await expect(page.getByTestId('aiws-album-detail')).toContainText('岚山')
    await expect(page.locator('.aiws-album-print img')).toBeVisible()
    await expect(page.getByTestId('aiws-annotation-save')).toBeVisible()
    const draft = page.getByTestId('aiws-album-comments').locator('textarea')
    await draft.fill('这张是从桥上拍的吗？')
    await capture('discuss')
    await page.getByTestId('aiws-album-expand').tap()
    const preview = page.getByTestId('aiws-directory-preview')
    await expect(preview.getByTestId('content-preview-image-stage').locator('img').first()).toBeVisible()
    await capture('big')
    const screen = browserName === 'chromium' ? await page.context().newCDPSession(page) : null
    const swipe = async (x: number, dx: number, dy = 0) => {
      if (!screen) return dy ? phoneRow(page).getByTestId('mobile-header-back').tap()
        : page.getByTestId('content-preview-' + (dx < 0 ? 'next' : 'prev')).tap()
      for (let i = 0; i < 6; i++) {
        await screen.send('Input.dispatchTouchEvent', { type: i === 0 ? 'touchStart' : 'touchMove',
          touchPoints: [{ x: x + i * dx, y: 400 + i * dy }] })
      }
      await screen.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    }
    const shown = async (index: number) => {
      const image = preview.getByTestId('content-preview-image')
      await expect(image).toHaveAttribute('alt', (await cards.nth(index).getAttribute('data-name'))!)
      await expect.poll(() => image.evaluate(el => {
        const r = el.getBoundingClientRect()
        return r.left + r.width / 2
      })).toBeCloseTo(195, 0)
    }
    await swipe(300, -45)
    await shown(2)
    await phoneRow(page).getByTestId('mobile-header-back').tap()
    await expect(preview).toHaveCount(0)
    await expect(draft).toHaveValue('')
    await page.getByTestId('aiws-album-expand').tap()
    await shown(2)
    await swipe(90, 45)
    await shown(1)
    await swipe(190, 0, 30)
    await expect(preview).toHaveCount(0)
    await expect(draft).toHaveValue('这张是从桥上拍的吗？')
    await screen?.detach()
    await page.getByTestId('aiws-album-close').tap()
    await page.getByTestId('aiws-album-switch').tap()
    await expect.poll(async () => (await station.boundingBox())?.y).toBeCloseTo(y, 0)
    await openPhoneMenu(page, ['aiws-menu-album-background', 'aiws-menu-album-linen'])
    await expect(wall).toHaveClass(/is-linen/)
    await openPhoneMenu(page, ['aiws-menu-album-banner'])
    await expect(wall.locator('header')).toHaveCount(0)
    await openOutline(page)
    await expect(outlineItem(page, 'group-p4')).toHaveAttribute('aria-current', 'location')
    await outlineItem(page, 'group-p0').tap()
    await expect(wall.locator('[data-group="p0"] h3')).toBeInViewport({ ratio: .99 })
    await openOutline(page)
    await jump()
    await expect.poll(async () => Math.abs((await station.boundingBox())!.y - y)).toBeLessThanOrEqual(1)
    await capture('linen')
    await page.getByTestId('aiws-album-switch').tap()
    await expect(cards).toHaveCount(32)
    await openOutline(page)
    await page.getByTestId('aiws-outline-group-place').tap()
    await expect.poll(counts).toEqual([6, 6, 4, 3, 7, 3, 3])
    await page.getByTestId('aiws-outline-filter-mine').tap()
    await expect.poll(counts).toEqual([2, 1, 2, 1, 1, 2])
    await expect(cards).toHaveCount(9)
    await capture('filters')
    await page.getByTestId('aiws-outline-filter-favorites').tap()
    await expect(cards).toHaveCount(0)
    await page.getByTestId('aiws-outline-clear').tap()
    await expect.poll(counts).toEqual([6, 6, 4, 3, 7, 3, 3])
    await expect(cards).toHaveCount(32)
    expect(await api.headSeq(alice, id)).toBe(head)
  })
})

test('V09 · the wall groups readable photos by local day or place and leaves the passport empty', async ({ api, page }) => {
  const ws = await create(api)
  const { workspace_id } = ws
  const files = await Promise.all([1, 2, 3, 4].map(i => api.uploadAsset(alice, workspace_id, Buffer.concat([PNG, Buffer.from('wall-' + i)]))))
  const save = await api.commit(alice, ws, files.map(({ object_id }, i) => ({
    op: 'dir.set_member', entity_id: 'photos-d', name: 'wall-' + i + '.png', member: { kind: 'file', object_id }, expect: { rev: 0 },
  })))
  expect(save.status, JSON.stringify(save)).toBe('accepted')
  const { members } = await api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'photos-d' })
  const attach = await api.commit(alice, ws, Object.keys(members).map((name, i) => ({
    op: 'dir.link', entity_id: 'photos-d', name, expect: { rev: members[name].rev },
    link: { place: photoTarget('places', i < 2 ? 'p1' : 'p2'), date: '2027-03-25' },
  })))
  expect(attach.status, JSON.stringify(attach)).toBe('accepted')
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await pick(page, 'page-photos')
  await fitAll(page)
  const wall = page.getByTestId('aiws-wall')
  const groups = wall.locator('section[data-group]')
  await expect(page.getByTestId('aiws-block-footprints-passport')).toBeVisible()
  await expect(groups).toHaveCount(2)
  await expect(wall.locator('article')).toHaveCount(4)
  await setCanvasMode(page, 'view')
  await wall.locator('.aiws-wall-actions button').first().click()
  await expect(wall.locator('article[data-manual=true]')).toHaveCount(1)
  const picks = async () => (await api.read(alice, workspace_id, 'photos')).content.payload.config.picks
  const pinned = await picks()
  await mainMenu(page, 'aiws-menu-surface', 'aiws-menu-reading-style')
  await page.getByTestId('aiws-theme-variant').selectOption('mexico')
  await page.getByTestId('aiws-reading-save').click()
  await expect(groups).toHaveCount(1)
  await expect(wall.locator('article')).toHaveCount(3)
  await expect(wall.locator('article[data-manual=true]')).toHaveCount(1)
  expect(await picks()).toEqual(pinned)
  expect((await api.table(alice, workspace_id, { source_id: 'footprints' })).rows).toHaveLength(0)
  await picture(page, 'photos-wall')
})

test('B15 · map photo stickers remain personal across zoom and reopen, and disappear when photo access ends', async ({ api, page }) => {
  const ws = await create(api)
  const { workspace_id } = ws
  const file = await api.uploadAsset(alice, workspace_id, PNG)
  const set = await api.commit(alice, ws, [
    { op: 'dir.set_member', entity_id: 'photos-d', name: 'river.png', member: { kind: 'file', object_id: file.object_id }, expect: { rev: 0 } },
  ])
  expect(set.status).toBe('accepted')
  const listing = await api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'photos-d' })
  const link = await api.commit(alice, ws, [
    { op: 'dir.link', entity_id: 'photos-d', name: 'river.png', expect: { rev: listing.members['river.png'].rev },
      link: { item: photoTarget('plan', 'i7'), place: photoTarget('places', 'p1') } },
  ])
  expect(link.status, JSON.stringify(link)).toBe('accepted')
  const head = async () => (await api.rpc(alice, 'ws.get_info', { workspace_id })).head_seq
  const before = await head()
  await openWorkspacePage(page, bob, workspace_id, 'page-itinerary')
  await day(page).selectOption('D1')
  const sticker = page.getByTestId('aiws-map-sticker-places/p1')
  await expect(sticker).toBeVisible()
  const view = (await page.getByTestId('aiws-map-view-places-map').boundingBox())!
  await page.mouse.click(view.x + view.width / 2, view.y - 16)
  await expect(page.getByTestId('aiws-data-body-places-map')).toHaveAttribute('data-active', 'true')
  await page.getByTestId('aiws-map-zoomout-places-map').click()
  await expect(sticker).toBeVisible()
  const handle = sticker.locator('.aiws-sticker-grip')
  await handle.scrollIntoViewIfNeeded()
  const box = (await handle.boundingBox())!
  await page.mouse.move(box.x + 4, box.y + 4)
  await page.mouse.down()
  await page.mouse.move(box.x + 44, box.y + 18, { steps: 5 })
  await page.mouse.up()
  await expect(sticker).toBeVisible()
  await pick(page, 'page-tips')
  await pick(page, 'page-itinerary')
  await expect(sticker).toBeVisible()
  expect(await head()).toBe(before)
  const acl = await api.rpc(alice, 'acl.set', { workspace_id, changes: [
    { subject: '@companions', resource: 'photos-d', deny: ['read', 'append', 'update', 'delete', 'export', 'structure', 'comment'] },
  ] })
  expect(acl.ok, JSON.stringify(acl)).toBe(true)
  await expect(sticker).toHaveCount(0)
  await openWorkspacePage(page, bob, workspace_id, 'page-itinerary')
  await expect(pin(page, 'p1')).toHaveCount(1)
  await expect(sticker).toHaveCount(0)
})

test('Prepare · a pasted restaurant is saved once and reused for dinner on two days', async ({ api, page }) => {
  const dates = { start_date: '2027-03-24', end_date: '2027-03-25' }
  const { workspace_id } = await create(api, true, dates)
  const rows = async (source_id: string) => (await api.table(alice, workspace_id, { source_id })).rows
  await page.route('https://tile.openstreetmap.org/**', route => route.abort())
  await page.setViewportSize({ width: 2700, height: 1500 })
  await openWorkspacePage(page, alice, workspace_id, 'page-prep')
  await control(page, 'organizer').getByTestId('trip-show-tools').click()
  await expect(page.getByTestId('aiws-table-plan-1')).toBeVisible()
  await fitAll(page)
  const panel = page.getByTestId('aiws-table-record-panel')
  const field = (id: string) => panel.getByTestId('aiws-record-field-' + id)
  const start = async (source: string) => {
    await page.getByTestId('aiws-table-heading-menu-' + source + '-1').click()
    await page.getByTestId('aiws-ctl-menu-table-add').click()
  }
  const add = async () => {
    await panel.getByTestId('aiws-table-record-add').click()
    await expect(panel).toHaveCount(0)
  }

  const restaurant = '晚餐集合的餐厅'
  await start('places')
  await expect(panel.getByTestId('aiws-place-paste')).toBeVisible()
  const paste = (id: string, value: string) => panel.getByTestId('aiws-record-point-' + id).evaluate((input, text) => {
    const data = new DataTransfer()
    data.setData('text/plain', text)
    input.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: data }))
  }, value)
  await paste('lat', '19.516899, -99.172532')
  await expect(panel.getByTestId('aiws-record-point-end_lat-lat')).toHaveValue('')
  await paste('end_lat-lon', '19.516912，-99.172545')
  await expect(panel.getByTestId('aiws-record-point-preview')).toHaveAttribute('data-point', '19.516899,-99.172532')
  await expect(panel.getByTestId('aiws-record-point-end_lat-preview')).toHaveAttribute('data-point', '19.516912,-99.172545')
  await expect(field('title').locator('input')).toHaveValue('')
  await field('title').locator('input').fill(restaurant)
  await field('category').locator('select').selectOption('food')
  await add()
  await page.getByTestId('aiws-notice-action').filter({ hasText: '查看地点' }).click()
  await expect(panel.getByTestId('aiws-record-point-lon')).toHaveValue('-99.172532')
  await expect(panel.getByTestId('aiws-record-point-end_lat-lon')).toHaveValue('-99.172545')
  await panel.getByTestId('aiws-table-record-close').click()
  await expect(page.getByTestId('aiws-table-places-1')).toContainText(restaurant)
  const saved = await rows('places')
  expect(saved).toHaveLength(1)
  expect(saved[0].values).toMatchObject({ title: restaurant, category: 'food', lat: 19.516899, lon: -99.172532, end_lat: 19.516912, end_lon: -99.172545 })
  expect(await rows('plan')).toHaveLength(0)

  await start('plan')
  for (const date of Object.values(dates)) {
    await field('place').getByTestId('aiws-field-record').click()
    await page.getByTestId('aiws-record-option').filter({ hasText: restaurant }).click()
    await expect(field('title').locator('input')).toHaveValue(restaurant)
    await field('date').locator('input[type=date]').fill(date)
    await field('title').locator('input').fill(date + ' 晚餐')
    await field('kind').locator('select').selectOption('meal')
    await field('period').locator('select').selectOption('evening')
    if (date === dates.start_date) {
      await panel.getByTestId('aiws-table-record-add-next').click()
      await expect(field('title').locator('input')).toHaveValue('')
    } else await add()
  }
  await page.reload()
  await expect(page.getByTestId('aiws-table-places-1')).toHaveAttribute('data-total', '1')
  await expect(page.getByTestId('aiws-table-plan-1')).toHaveAttribute('data-total', '2')
  expect((await rows('places')).map(row => row.record_id)).toEqual([saved[0].record_id])
  const dinners = await rows('plan')
  expect(dinners).toHaveLength(2)
  for (const date of Object.values(dates)) {
    expect(dinners.find(row => row.values.date === date)?.values).toMatchObject({
      kind: 'meal', period: 'evening', place: ref('places', saved[0].record_id),
    })
  }
})

test('Prepare keeps a concurrent draft and a Day prints from its own copy without writing', async ({ api, page }, testInfo) => {
  const ws = await create(api)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-prep')
  const prep = control(page, 'organizer')
  const start = prep.getByTestId('trip-start')
  await start.fill('2027-03-26')
  const summary = async () => (await api.table(alice, ws.workspace_id, { source_id: 'trip' })).rows[0]
  const file = await api.uploadAsset(alice, ws.workspace_id, PNG)
  const names = ['river.png', 'later.png']
  const added = await api.commit(alice, ws, names.map(name => ({ op: 'dir.set_member', entity_id: 'photos-d',
    name, member: { kind: 'file', object_id: file.object_id }, expect: { rev: 0 } })))
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  const { members } = await api.rpc(alice, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos-d' })
  const linked = await api.commit(alice, ws, names.map((name, i) => ({ op: 'dir.link', entity_id: 'photos-d', name,
    expect: { rev: members[name].rev }, link: { item: photoTarget('plan', i ? 'i8' : 'i7') } })))
  expect(linked.status, JSON.stringify(linked)).toBe('accepted')
  const current = await summary()
  const result = await api.commit(bob, ws, [{ op: 'table.set_values', source_id: 'trip', values: [
    { record_id: current.record_id, field_id: 'start_date', value: '2027-03-25', expect: { rev: current.revs.start_date } },
  ] }])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await expect(prep.getByText(/对比后沿用输入/)).toBeVisible()
  const before = await api.headSeq(alice, ws.workspace_id)
  await prep.getByTestId('trip-save').click()
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '请核对最新值后重试' })).toBeVisible()
  await expect(start).toHaveValue('2027-03-26')
  expect((await summary()).values.start_date).toBe('2027-03-25')
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(before)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
  await day(page).selectOption('D1')
  page.on('dialog', d => d.accept())
  await bar(page).getByTestId('aiws-schedule-open').click()
  await expect(control(page, 'trip-day-1-nav').getByTestId('trip-day')).toBeVisible()
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(before + 1)
  const printed = await renderPackage(page, api, ws.workspace_id, 'trip-day-1', testInfo)
  await expect(printed.locator('body')).toContainText('河边赏樱')
  await expect(printed.locator('.aiws-block-fallback, .aiws-print-failure, .aiws-error')).toHaveCount(0)
  await expect(printed.locator('.aiws-print-directory').first()).toContainText('river.png')
  await expect(printed.locator('body')).not.toContainText('later.png')
  const pills = printed.locator('.aiws-print-table .aiws-pill')
  expect(await pills.count()).toBeGreaterThan(0)
  expect(await pills.evaluateAll(nodes => nodes.every(n => n.scrollWidth <= n.clientWidth + 1 &&
    n.getBoundingClientRect().right <= n.closest('td')!.getBoundingClientRect().right + 1))).toBe(true)
  const pdf = await printed.pdf({ preferCSSPageSize: true, printBackground: true })
  expect(pdf.subarray(0, 5).toString()).toBe('%PDF-')
  await picture(printed, 'day-print')
  await printed.close()
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(before + 1)
})

test('A1 A2 A7 · one ordered tree, two group queries, one guarded transfer between shared items', async ({ api, page, browser }) => {
  const ws = await create(api, true)
  await branchGroups(api, ws)
  const stop = (i: number, title: string, place: string, values: object) =>
    item(i, title, 'D1', { ...(place ? { place: ref('places', place) } : {}), ...values })
  const branch = (id: string) => ({ audience: 'members', group_ids: ['family-' + id] })
  const plan = [
    stop(1, '起床', 'home', { kind: 'wake', time: '15:00' }),
    stop(2, '步行去南门', '', { ...branch('a'), kind: 'transport', origin: ref('places', 'home'), destination: ref('places', 'park'), method: 'walking' }),
    stop(3, '公园', 'park', { ...branch('a'), time: '09:00', duration_min: 90, activity_tags: ['outdoors'] }),
    stop(4, '博物馆', 'museum', { ...branch('b'), duration_min: 120 }),
    stop(5, '共同晚餐', 'cafe', { kind: 'meal', time: '18:00' }),
    stop(6, '返程', '', { kind: 'transport', origin: ref('places', 'cafe'), destination: ref('places', 'home'), method: 'driving' }),
    stop(7, '睡觉', 'home', { kind: 'sleep' }),
  ]
  const seed = await api.commit(alice, ws, [
    { op: 'table.insert_records', source_id: 'places', records: ['home', 'park', 'museum', 'cafe'].map((record_id, i) => ({
      record_id, values: { title: record_id, category: i ? 'sight' : 'lodging', lat: i, lon: 0, ...(i === 1 ? { end_lat: 1.1, end_lon: 0 } : {}) },
    })) },
    { op: 'table.insert_records', source_id: 'plan', records: plan },
    { op: 'table.insert_records', source_id: 'trip_routes', records: ['a', 'b'].map(id => ({
      record_id: 'day-' + id, values: { title: id, color: '#116655', filter: { day: 'D1', group: 'family-' + id } },
    })) },
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  const before = await api.headSeq(alice, ws.workspace_id)
  const other = await browser.newContext({ viewport: { width: 1600, height: 950 } })
  const peer = await other.newPage()
  const select = async (target: Page, token: string, route: string) => {
    await target.route('https://tile.openstreetmap.org/**', r => r.abort())
    await openWorkspacePage(target, token, ws.workspace_id, 'page-itinerary')
    await schedule(target, 'filters').click()
    await schedule(target, 'route').selectOption(route)
    await schedule(target, 'close').click()
  }
  const ids = (target: Page) => stations(target).evaluateAll(nodes => nodes.map(n => n.getAttribute('data-id')))
  try {
    await select(page, alice, 'day-a')
    await select(peer, bob, 'day-b')
    await expect.poll(() => ids(page)).toEqual(['i1', 'i2', 'i3', 'i5', 'i6', 'i7'])
    await expect.poll(() => ids(peer)).toEqual(['i1', 'i4', 'i5', 'i6', 'i7'])
    await expect(pin(page, 'park')).toBeVisible()
    await expect(pin(peer, 'park')).toHaveCount(0)
    await page.setViewportSize({ width: 2700, height: 1500 })
    await openWorkspacePage(page, alice, ws.workspace_id, 'page-prep')
    const prep = control(page, 'planning')
    await prep.getByTestId('trip-check').click()
    await prep.getByTestId('trip-check-route').selectOption('day-a')
    await expect(prep.getByTestId('trip-issue-gap')).toHaveCount(1)
    expect(await api.headSeq(alice, ws.workspace_id)).toBe(before)
    await prep.getByTestId('trip-insert-gap').click()
    await expect(prep.getByTestId('trip-origin')).toHaveValue('park')
    await expect(prep.getByTestId('trip-destination')).toHaveValue('cafe')
    await expect(prep.getByTestId('trip-audience')).toHaveValue('g:family-a')
    await expect(prep.getByTestId('trip-issue-conflict')).toContainText('360 min')
    const competing = await other.newPage()
    await competing.setViewportSize({ width: 2700, height: 1500 })
    await openWorkspacePage(competing, bob, ws.workspace_id, 'page-prep')
    const another = control(competing, 'planning')
    await another.getByTestId('trip-check').click()
    await another.getByTestId('trip-check-route').selectOption('day-a')
    await expect(another.getByTestId('trip-issue-gap')).toHaveCount(1)
    await another.getByTestId('trip-insert-gap').click()
    await Promise.all([prep, another].map(p => p.getByTestId('trip-confirm-transfer').click()))
    await expect.poll(async () => (await api.table(alice, ws.workspace_id, { source_id: 'plan' })).rows.length).toBe(8)
    await openWorkspacePage(page, alice, ws.workspace_id, 'page-itinerary')
    await expect.poll(() => ids(page)).toEqual(['i1', 'i2', 'i3', expect.stringMatching(/^segment-/), 'i5', 'i6', 'i7'])
    await expect.poll(() => ids(peer)).toEqual(['i1', 'i4', 'i5', 'i6', 'i7'])
    expect(await api.headSeq(alice, ws.workspace_id)).toBe(before + 1)
  } finally { await other.close() }
})

if (process.env.AIWS_E2E_PREVIOUS_WORKSPACE) test('P10 · convert the saved 0.1.12 backup and upgrade its definition independently', async ({ api, page }) => {
  const bytes = readFileSync(process.env.AIWS_E2E_PREVIOUS_WORKSPACE!)
  const result = await api.importPackage(alice, new Uint8Array(bytes).buffer, 'new')
  expect(result.workspace_id, JSON.stringify(result)).toBeTruthy()
  const workspace_id = String(result.workspace_id)
  const head = () => api.headSeq(alice, workspace_id)
  const before = await head()
  const convert = (...args: string[]) => JSON.parse(execFileSync('deno', ['run', '--allow-env=AIWS_TOKEN', '--allow-net',
    '../../tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts', '--endpoint', api.base, '--workspace', workspace_id, ...args],
  { encoding: 'utf8', env: { ...process.env, AIWS_TOKEN: alice } }))
  const preview = convert()
  expect(preview.status).toBe('preview')
  expect(preview.items).toContainEqual(expect.objectContaining({ record_id: 'walk', review: true }))
  const update = (dry_run: boolean) => api.rpc(alice, 'ext.upgrade', { workspace_id, items: [{ def_entity_id: preview.definition }], dry_run })
  expect((await update(true)).ok).not.toBe(false)
  expect(await head()).toBe(before)
  expect(convert('--apply', preview.digest).status).toBe('accepted')
  expect(convert('--apply', preview.digest).status).toBe('already_converted')
  const applied = await update(false)
  expect(applied.controls?.[0], JSON.stringify(applied)).toMatchObject({ action: 'upgraded', from: '0.1.12', to: process.env.AIWS_E2E_PACKAGE_VERSION })
  expect(await head()).toBe(before + 2)
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await expect(day(page)).toBeVisible()
  const table = page.getByTestId('aiws-block-overview-table')
  await expect(table).toContainText('Dinner')
  await schedule(page, 'filters').click()
  await schedule(page, 'route').selectOption('legacy-1')
  await expect(table).toContainText('Park walk')
  await expect(table).not.toContainText('Dinner')
  expect(await head()).toBe(before + 2)
})

test('A5 · status, current scope and a readable notice are independent of the calendar and the viewer', async ({ api, page }) => {
  const ws = await create(api)
  const { workspace_id } = ws
  const seed = await api.commit(alice, ws, [
    { op: 'entity.create', entity_id: 'assembly', type_id: 'buckyos.annotation', parent_id: 'page-tips-content', order_key: 'z',
      payload: { kind: 'note', body: '北门集合，带上水壶。' } },
    { op: 'entity.create', entity_id: 'assembly-cell', type_id: 'buckyos.cell', parent_id: 'notes-wall', order_key: 'a',
      placement: { x: 'auto', y: 'auto', w: 176, h: 192 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'assembly' }, slot: 's0' } },
    { op: 'entity.create', entity_id: 'assembly-reply', type_id: 'buckyos.annotation', parent_id: 'page-tips-content', order_key: 'zx',
      payload: { kind: 'note', target: { entity_id: 'assembly' }, body: '收到' } },
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  await page.setViewportSize({ width: 2700, height: 1500 })
  await openWorkspacePage(page, alice, workspace_id, 'page-prep')
  const prep = control(page, 'organizer')
  const state = prep.getByTestId('trip-status')
  await expect(state).toHaveValue('preparing')
  for (const value of ['ready', 'travel', 'ended', 'preparing']) {
    const previous = await state.elementHandle()
    await state.press(value === 'preparing' ? 'Home' : 'ArrowDown')
    await expect.poll(async () => (await api.table(alice, workspace_id, { source_id: 'trip' })).rows[0].values.status).toBe(value)
    await previous!.waitForElementState('hidden')
    await expect(state).toHaveValue(value)
  }
  const plan = control(page, 'planning')
  await plan.getByTestId('trip-notices').click()
  await plan.getByTestId('trip-notice-note').selectOption('assembly')
  await expect(plan.getByTestId('trip-notice-note').locator('option[value="assembly-reply"]')).toHaveCount(0)
  await plan.getByTestId('trip-notice-title').fill('集合提醒')
  await plan.getByTestId('trip-publish-notice').click()
  await expect(plan.getByTestId('trip-toggle-notice')).toBeVisible()
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await expect(schedule(page, 'status')).toHaveText('筹备中')
  const detail = controller(page).getByRole('dialog', { name: '再去河边集合' })
  const pointer = () => api.table(alice, workspace_id, { source_id: 'current_activities' }).then(response => response.rows[0]?.values.item)
  const selectEveryone = async () => {
    await setCanvasMode(page, 'view')
    const activity = stations(page).filter({ hasText: '再去河边集合' })
    const toggle = activity.locator('.main-button')
    if (await toggle.getAttribute('aria-expanded') === 'false') await toggle.click()
    await activity.getByTestId('trip-more').click()
    await detail.getByTestId('trip-scope').selectOption({ label: '全团' })
  }
  await selectEveryone()
  await detail.getByTestId('trip-set-current').click()
  await expect.poll(pointer).toMatchObject({ selector: { record_id: 'i7' } })
  await openWorkspacePage(page, bob, workspace_id, 'page-itinerary')
  await schedule(page, 'now').click()
  await expect(schedule(page, 'go-i7')).toContainText('再去河边集合')
  await schedule(page, 'close').click()
  await schedule(page, 'notice').click()
  await expect(page.getByTestId('aiws-annotations-filter')).toContainText('北门集合')
  const denied = await api.rpc(alice, 'acl.set', { workspace_id, changes: [
    { subject: '@companions', resource: 'assembly', deny: ['read', 'append', 'update', 'delete', 'export', 'structure', 'comment'] },
  ] })
  expect(denied.ok, JSON.stringify(denied)).toBe(true)
  await expect(schedule(page, 'notice')).toHaveCount(0)
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await selectEveryone()
  await detail.getByTestId('trip-clear-current').click()
  await expect.poll(pointer).toBeFalsy()
})

test('P4 · save, preview and delete a personal selection without copying activities', async ({ api, page }) => {
  const { workspace_id } = await create(api)
  page.on('dialog', d => d.accept())
  await page.setViewportSize({ width: 2700, height: 1500 })
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await day(page).selectOption('D1')
  await schedule(page, 'filters').click()
  await schedule(page, 'tag').selectOption('河畔')
  await expect(schedule(page, 'filters')).toContainText('河畔')
  await schedule(page, 'save-route').click()
  await expect(bar(page).getByTestId('trip-route-tag')).toHaveValue('河畔')
  await bar(page).getByTestId('trip-route-title').fill('沿河一日')
  await bar(page).getByTestId('trip-save-route').click()
  const saved = async () => (await api.table(alice, workspace_id, { source_id: 'trip_routes' })).rows.filter(r => r.record_id !== 'all')
  await expect.poll(saved).toHaveLength(1)
  const [row] = await saved()
  expect(row.values.filter).toEqual({ day: 'D1', tag: '河畔' })
  await openWorkspacePage(page, alice, workspace_id, 'page-prep')
  const route = control(page, 'planning').getByTestId('trip-route-' + row.record_id)
  await route.getByTestId('trip-preview').click()
  await expect(itinerary(page)).toContainText('再去河边集合')
  await expect(itinerary(page)).not.toContainText('参观展览')
  await expect(pin(page, 'p1')).toBeVisible()
  await expect(pin(page, 'p2')).toHaveCount(0)
  await openWorkspacePage(page, alice, workspace_id, 'page-prep')
  await route.getByTestId('trip-delete-route').click()
  await expect.poll(saved).toHaveLength(0)
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await schedule(page, 'filters').click()
  await expect(bar(page).getByText(/路线条件不可用/)).toBeVisible()
  await expect(itinerary(page)).toContainText('当天没有安排')
  await schedule(page, 'clear').click()
  await expect(itinerary(page)).toContainText('参观展览')
  expect((await api.table(alice, workspace_id, { source_id: 'plan' })).rows).toHaveLength(plan.length)
})

test.describe('A5 · mobile current activity and rotating notices', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 320, height: 700 } })
  test('a DID takes precedence over two groups, then both groups and all are reachable', async ({ api, page }) => {
    const ws = await create(api)
    await branchGroups(api, ws)
    for (const group_id of ['family-a', 'family-b']) {
      expect((await api.rpc(alice, 'acl.members', { workspace_id: ws.workspace_id, group_id, add: ['foot'] })).ok).toBe(true)
    }
    const notices = ['南门出发', '北门集合']
    const pointers = [['all', 'all', 'i7'], ['group', 'family-a', 'i2'], ['group', 'family-b', 'i3'], ['member', 'did:bns:foot', 'i4']]
    const seed = await api.commit(alice, ws, [
      ...notices.map((body, i) => ({ op: 'entity.create', entity_id: 'notice-' + i, type_id: 'buckyos.annotation', parent_id: 'page-tips-content', order_key: 'z' + (i + 1), payload: { kind: 'note', body } })),
      { op: 'table.insert_records', source_id: 'notices', records: notices.map((title, i) => ({ record_id: 'n' + i, values: {
        title, enabled: true, order: i, note: { entity_id: 'notice-' + i, version: { mode: 'live_head' } },
      } })) },
      { op: 'table.insert_records', source_id: 'current_activities', records: pointers.map(([scope_type, scope_id, id]) => ({
        record_id: id, values: { title: id, scope_type, scope_id, item: ref('plan', id) },
      })) },
    ])
    expect(seed.status, JSON.stringify(seed)).toBe('accepted')
    await openWorkspacePage(page, 'tok-foot', ws.workspace_id, 'page-itinerary')
    const button = (key: string) => schedule(page, key)
    const clear = async (...ids: string[]) => {
      const rows = (await api.table(alice, ws.workspace_id, { source_id: 'current_activities' })).rows
      const change = await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'current_activities', values: ids.map(record_id => ({
        record_id, field_id: 'item', value: null, expect: { rev: rows.find(r => r.record_id === record_id)!.revs.item },
      })) }])
      expect(change.status, JSON.stringify(change)).toBe('accepted')
    }
    const now = async () => {
      await openPhoneFilters(page)
      await button('now').tap()
    }
    await expect(button('notice')).toBeInViewport()
    await button('pause').tap()
    const first = await button('notice').innerText()
    await button('next-notice').tap()
    await expect(button('notice')).not.toHaveText(first)
    await expect(page.getByTestId('aiws-quick')).toBeInViewport()
    await now()
    await expect(button('go-i4')).toBeInViewport()
    await expect(button('go-i2')).toHaveCount(0)
    await clear('i4')
    await expect(button('go-i2')).toContainText('兜兜家')
    await expect(button('go-i3')).toContainText('我们家')
    await button('close').tap()
    await page.setViewportSize({ width: 844, height: 390 })
    await expect(button('notice')).toBeInViewport()
    await clear('i2', 'i3')
    await now()
    await expect(button('go-i7')).toBeInViewport()
    await clear('i7')
    await expect(bar(page).getByText('按计划推测')).toBeVisible()
  })
})

test('A4 · the second visit keeps its signed-in author, two attachments and snapshots after rescheduling', async ({ api, page }) => {
  const ws = await create(api)
  const token = 'tok-foot'
  await openWorkspacePage(page, token, ws.workspace_id, 'page-itinerary')
  await setCanvasMode(page, 'view')
  await day(page).selectOption('D1')
  const panel = page.getByTestId('aiws-visit-panel')
  const visit = stations(page).filter({ hasText: '再去河边集合' })
  await visit.locator('.main-button').click()
  await visit.getByTestId('trip-checkin').click()
  await panel.getByTestId('footprint-full').click()
  await expect(panel.getByTestId('footprint-place')).toHaveValue('河边')
  await panel.locator('input[type=file][multiple]').setInputFiles(['first.png', 'second.png'].map(name => ({
    name, mimeType: 'image/png', buffer: Buffer.concat([PNG, Buffer.from(name)]),
  })))
  let uploads = 0
  await page.route('**/kapi/aiworkspace', route => {
    const request = route.request()
    if (request.method() === 'POST' && request.postDataJSON().method === 'asset.import_object' && ++uploads === 2) return route.abort('connectionreset')
    return route.continue()
  })
  await panel.getByTestId('footprint-save').click()
  await expect(panel.getByRole('alert')).toBeVisible()
  await panel.getByTestId('footprint-save').click()
  await expect(panel).toBeHidden()
  expect(uploads).toBe(3)
  const rows = async () => (await api.table(alice, ws.workspace_id, { source_id: 'footprints' })).rows
  const before = await rows()
  expect(before).toHaveLength(1)
  expect(before[0].values).toMatchObject({ actor: 'did:bns:foot', item: { selector: { record_id: 'i7' } },
    place: { selector: { record_id: 'p1' } }, place_name: '河边' })
  expect(before[0].values.attachments).toHaveLength(2)
  expect((await api.rpc(alice, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos-d' })).members).toEqual({})
  const summary = (await api.table(alice, ws.workspace_id, { source_id: 'trip' })).rows[0]
  const moved = await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'trip', values: [
    { record_id: 'summary', field_id: 'start_date', value: '2027-03-23', expect: { rev: summary.revs.start_date } },
  ] }])
  expect(moved.status).toBe('accepted')
  expect((await rows())[0].values).toEqual(before[0].values)
  await expect(visit.getByTestId('trip-checkin')).toHaveText('已打卡')
  await visit.getByTestId('trip-more').click()
  await controller(page).getByTestId('trip-my-visits').click()
  await expect(panel.locator('article')).toHaveCount(1)
  await expect(panel.locator('article')).toContainText('再去河边集合')
  await expect(panel.locator('article img')).toHaveCount(2)
})

test('A6 · two places with the same name keep separate colors, guides and candidate state', async ({ api, page }) => {
  const ws = await create(api)
  const { workspace_id } = ws
  const record = (await api.table(alice, workspace_id, { source_id: 'places' })).rows.find(r => r.record_id === 'p2')!
  const changed = await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'places', values: [
    { record_id: 'p2', field_id: 'title', value: '河边', expect: { rev: record.revs.title } },
    { record_id: 'p2', field_id: 'category', value: 'lodging', expect: { rev: record.revs.category } },
    { record_id: 'p2', field_id: 'candidate', value: true, expect: { rev: record.revs.candidate ?? 0 } },
  ] }])
  expect(changed.status, JSON.stringify(changed)).toBe('accepted')
  const choice = (await api.table(alice, workspace_id, { source_id: 'choices' })).rows.find(r => r.record_id === 'g2')!
  expect(choice.values.selected).toMatchObject({ selector: { record_id: 'i8' } })
  await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
  await setCanvasMode(page, 'view')
  await day(page).selectOption('D1')
  await expect(pin(page, 'p1').locator('path')).toHaveCSS('fill', 'rgb(13, 132, 100)')
  await expect(pin(page, 'p2').locator('path')).toHaveCSS('fill', 'rgb(102, 84, 170)')
  const open = (id: string) => page.locator('[data-proj="places-map~num~places/' + id + '"]').click()
  await open('p1')
  const popover = page.getByTestId('aiws-map-popover-places-map')
  const detail = popover.getByTestId('aiws-map-detail')
  await popover.getByTestId('aiws-panel-expand').click()
  await popover.getByTestId('aiws-map-tab-itinerary').click()
  await expect(popover.getByTestId('aiws-stop-i2')).toBeVisible()
  await expect(popover.getByTestId('aiws-stop-i7')).toBeVisible()
  await detail.getByTestId('aiws-map-discussion').click()
  const draft = page.locator('.aiws-annotation-draft')
  await expect(draft.locator('select')).toHaveValue('placeGuide')
  await draft.locator('textarea').fill('在北门找出口。')
  await draft.getByTestId('aiws-annotation-save').click()
  await expect(detail.locator('[data-look=placeGuide]')).toContainText('在北门找出口')
  await page.reload()
  await open('p2')
  await expect(detail).toHaveAttribute('data-record-id', 'p2')
  await expect(detail).not.toContainText('在北门找出口')
  await page.keyboard.press('Escape')
  await expect(popover).toHaveCount(0)
  await open('p1')
  await expect(detail.getByTestId('aiws-map-discussion')).toContainText('1 条讨论')
  await detail.getByTestId('aiws-map-discussion').click()
  await expect(detail.locator('[data-look=placeGuide]')).toHaveCount(1)
})

test('Team Trip check-in keeps the selected place, colours, artwork and draft across station changes', async ({ api, page }) => {
  const ws = await create(api)
  const venues = (await api.table(alice, ws.workspace_id, { source_id: 'places' })).rows
  const updated = await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'places', values: ['清水寺','岚山'].map((value, index) => {
    const row = venues.find(r => r.record_id === 'p' + (index + 1))!
    return { record_id: row.record_id, field_id: 'title', value, expect: { rev: row.revs.title } }
  }) }])
  expect(updated.status, JSON.stringify(updated)).toBe('accepted')
  await openWorkspacePage(page, 'tok-foot', ws.workspace_id, 'page-itinerary')
  await setCanvasMode(page, 'view')
  await day(page).selectOption('D1')
  const panel = page.getByTestId('aiws-visit-panel')
  const visit = stations(page).filter({ hasText: '再去河边集合' })
  await visit.locator('.main-button').click()
  await visit.getByTestId('trip-checkin').click()
  const place = panel.getByTestId('footprint-place')
  const save = panel.getByTestId('footprint-save')
  const message = panel.getByLabel('留一句话')
  await expect(place).toHaveValue('p1')
  await expect(panel.locator('time')).toContainText('Asia/Tokyo')
  await expect(save).toHaveCSS('background-color', 'rgb(185, 59, 36)')
  await expect(save).toBeEnabled()
  const artwork = () => panel.locator('.aiws-checkin-card canvas').evaluate((el: HTMLCanvasElement) => {
    const data = el.getContext('2d')!.getImageData(150, 100, 300, 300).data
    return new Set(new Uint32Array(data.buffer)).size
  })
  await expect.poll(artwork).toBeGreaterThan(1000)
  await picture(page, 'postcard-temple')
  await message.fill('清水寺的春天')
  await panel.getByRole('button', { name: '旅票' }).click()
  await place.selectOption('p2')
  await expect(save).toHaveCSS('background-color', 'rgb(38, 104, 79)')
  await expect(panel.getByRole('button', { name: '朱印' })).toHaveAttribute('aria-pressed', 'true')
  await expect(message).not.toHaveValue('清水寺的春天')
  await expect.poll(artwork).toBeGreaterThan(1000)
  await panel.getByRole('button', { name: '预览', exact: true }).click()
  await expect(panel.locator('dialog[open]')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(panel).toBeVisible()
  await expect(panel.locator('dialog[open]')).toHaveCount(0)
  await place.selectOption('p1')
  await expect(message).toHaveValue('清水寺的春天')
  await expect(panel.getByRole('button', { name: '旅票' })).toHaveAttribute('aria-pressed', 'true')
  await save.click()
  await expect(panel.getByTestId('footprint-original')).toBeVisible()
  await picture(page, 'postcard-success')
  const visits = (await api.table(alice, ws.workspace_id, { source_id: 'footprints' })).rows
  expect(visits).toHaveLength(1)
  expect(visits[0].values).toMatchObject({ kind: 'arrive', place_name: '清水寺', note: '清水寺的春天', tz: 'Asia/Tokyo',
    actor: 'did:bns:foot', item: { selector: { record_id: 'i7' } }, place: { selector: { record_id: 'p1' } } })
  expect(visits[0].values.attachments).toBeUndefined()
})
