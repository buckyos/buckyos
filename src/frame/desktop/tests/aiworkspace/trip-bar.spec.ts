import { devices, type Page } from '@playwright/test'
import { expect, openWorkspacePage, test, type Api } from './fixtures'

const alice = 'tok-alice'
const bar = (page: Page) => page.getByTestId('aiws-block-trip-bar').frameLocator('iframe.aiws-html-frame')
const control = (page: Page, key: string) => bar(page).getByTestId('aiws-schedule-' + key)
const table = (page: Page) => page.getByTestId('aiws-block-overview-table')
const pin = (page: Page, id: string) => page.locator('[data-proj="places-map~pin~places/' + id + '"]')

async function create(api: Api, dated = true) {
  const trip = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: {
      destination: { name: 'Kyoto' }, members: [{ name: '甲', user_id: 'alice' }, { name: '乙', user_id: 'bob' }],
      ...(dated ? { dates: { start_date: '2027-03-24', end_date: '2027-03-26' } } : {}),
    },
  })
  expect(trip.workspace_id, JSON.stringify(trip)).toBeTruthy()
  const { workspace_id } = trip
  const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
  return {
    workspace_id,
    head: () => api.headSeq(alice, workspace_id),
    insert: async (records: object[], places: object[] = [], routes: object[] = []) => {
      const result = await api.commit(alice, { workspace_id, epoch }, [
        ...(routes.length ? [{ op: 'table.insert_records', source_id: 'trip_routes', records: routes }] : []),
        ...(places.length ? [{ op: 'table.insert_records', source_id: 'places', records: places }] : []),
        { op: 'table.insert_records', source_id: 'plan', records },
      ])
      expect(result.status, JSON.stringify(result)).toBe('accepted')
    },
  }
}

test.beforeEach(async ({ page }) => {
  await page.route('https://tile.openstreetmap.org/**', route => route.abort())
})

test('the itinerary explains an empty plan with no departure date and keeps relative days usable', async ({ api, page }) => {
  const trip = await create(api, false)
  const empty = await trip.head()
  await openWorkspacePage(page, alice, trip.workspace_id)
  await control(page, 'now').click()
  const panel = control(page, 'panel-now')
  await expect(panel).toContainText('出发日未定')
  await expect(panel.locator('[data-testid^="aiws-schedule-go-"]')).toHaveCount(0)
  await expect(control(page, 'day').locator('option[value="D0"]')).toHaveText('D0')
  await control(page, 'close').click()
  expect(await trip.head()).toBe(empty)
  await trip.insert([
    { record_id: 'relative', values: { title: '相对日期集合', date: 'D1', time: '11:00' } },
    { record_id: 'later', values: { title: '暂缓确定' } },
  ])
  const head = await trip.head()
  const day = control(page, 'day')
  await day.selectOption('D1')
  await expect(day.locator('option:checked')).toHaveText('D1')
  await expect(table(page)).toContainText('相对日期集合')
  await expect(table(page)).not.toContainText('暂缓确定')
  await day.selectOption('none')
  await expect(table(page)).toContainText('暂缓确定')
  await expect(table(page)).not.toContainText('相对日期集合')
  expect(await trip.head()).toBe(head)
})

test('the current stop crosses Tokyo midnight and expires exactly at the end of its duration', async ({ api, page }) => {
  const trip = await create(api)
  await trip.insert([
    { record_id: 'ended', values: { title: '上一班车', date: 'D0', time: '23:00', duration_min: 60 } },
    { record_id: 'night', values: { title: '夜间接驳', date: 'D0', time: '23:50', duration_min: 40 } },
    { record_id: 'next', values: { title: '酒店集合', date: 'D1', time: '00:45' } },
  ])
  const head = await trip.head()
  await page.clock.setFixedTime(new Date('2027-03-25T00:10:00+09:00'))
  await openWorkspacePage(page, alice, trip.workspace_id)
  await control(page, 'now').click()
  const panel = control(page, 'panel-now')
  await expect(panel).toContainText(/D1.*Asia\/Tokyo/)
  await expect(panel).toContainText(/夜间接驳.*下一项.*酒店集合/)
  await expect(control(page, 'go-ended')).toHaveCount(0)
  await control(page, 'go-night').click()
  await expect(control(page, 'day')).toHaveValue('D0')
  await expect(table(page)).toContainText('夜间接驳')
  await expect(table(page)).not.toContainText('酒店集合')
  await page.clock.setFixedTime(new Date('2027-03-25T00:30:00+09:00'))
  await control(page, 'now').click()
  await expect(control(page, 'go-next')).toContainText('酒店集合')
  await expect(control(page, 'go-night')).toHaveCount(0)
  expect(await trip.head()).toBe(head)
})

test('member, route and exact place tags narrow both the itinerary and map without changing the current viewer', async ({ api, page }) => {
  const trip = await create(api)
  const stops = [
    { id: 'studio', title: '工坊体验', route: '山线', time: '10:00', tags: '手作', members: ['alice'] },
    { id: 'museum', title: '博物馆参观', route: '山线', time: '09:55', tags: '美术', members: ['bob'] },
    { id: 'park', title: '公园集合', route: '河线', time: '11:00', tags: '散步、樱花' },
    { id: 'cafe', title: '咖啡品鉴', route: '河线', time: '12:00', tags: '樱花园', members: ['bob'] },
  ]
  await trip.insert(stops.map(({ id, title, route, time, members }) => ({
    record_id: id, values: {
      title, date: 'D1', route, time, ...(members ? { audience: 'members', members } : { audience: 'all' }),
      place: { entity_id: 'places', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: id } },
    },
  })), stops.map(({ id, tags }, index) => ({
    record_id: id, values: { title: '地点' + index, tags, lat: 35 + index * 0.01, lon: 135.78 - index * 0.01 },
  })), [{ record_id: 'river', values: { title: '河线', filter: { day: 'D1', tag: '樱花' } } }])
  const head = await trip.head()
  await page.clock.setFixedTime(new Date('2027-03-25T09:50:00+09:00'))
  await openWorkspacePage(page, alice, trip.workspace_id)
  const visible = async (...ids: string[]) => {
    for (const { id, title } of stops) {
      if (ids.includes(id)) await expect(table(page)).toContainText(title)
      else await expect(table(page)).not.toContainText(title)
      await expect(pin(page, id)).toHaveCount(ids.includes(id) ? 1 : 0)
    }
  }
  await control(page, 'day').selectOption('D1')
  await visible('studio', 'museum', 'park', 'cafe')
  await control(page, 'filters').click()
  await control(page, 'member').selectOption('bob')
  await visible('museum', 'park', 'cafe')
  await control(page, 'route').selectOption('river')
  await visible('park')
  await control(page, 'tag').selectOption('樱花')
  await visible('park')
  await page.reload()
  await expect(control(page, 'day')).toHaveValue('D1')
  await visible('park')
  expect((await api.rpc(alice, 'ws.get_user_state', { workspace_id: trip.workspace_id }))
    .entries['surface:page-itinerary/params']).toMatchObject({ day: 'D1', member: 'bob', route: 'river', tag: '樱花' })
  await control(page, 'now').click()
  await expect(control(page, 'go-studio')).toContainText('工坊体验')
  await expect(control(page, 'go-museum')).toHaveCount(0)
  await control(page, 'filters').click()
  await control(page, 'clear').click()
  await visible('studio', 'museum', 'park', 'cafe')
  expect(await trip.head()).toBe(head)
})

test.describe('phone toolbar', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 320, height: 700 } })

  test('relative days scroll independently, with all, unscheduled and personal filters in the panel', async ({ api, page }) => {
    const trip = await create(api, false)
    const place = (id: string) => ({ entity_id: 'places', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: id } })
    await trip.insert([
      { record_id: 'walk', values: { title: '花园散步', date: 'D0', place: place('garden'), route: '北', audience: 'members', members: ['bob'] } },
      { record_id: 'last', values: { title: '展览', date: 'D8', place: place('museum'), route: '南', audience: 'all' } },
      { record_id: 'later', values: { title: '待定午餐' } },
    ], [
      { record_id: 'garden', values: { title: '公园', tags: '花', lat: 35, lon: 135.78 } },
      { record_id: 'museum', values: { title: '博物馆', tags: '艺术', lat: 35.02, lon: 135.76 } },
    ], [{ record_id: 'north', values: { title: '北', filter: { day: 'D0' } } }])
    const head = await trip.head()
    await openWorkspacePage(page, alice, trip.workspace_id)
    const button = (id: string) => control(page, id)
    const strip = button('dates')
    const map = page.getByTestId('aiws-map-places-map')
    await expect(button('day-D0')).toHaveText('D0')
    await expect(button('day-D8')).toHaveText('D8')
    await expect(button('now')).toHaveCount(0)
    await expect(pin(page, 'garden')).toBeVisible()
    await expect(pin(page, 'museum')).toBeVisible()
    const center = await map.getAttribute('data-center')
    const box = (await strip.boundingBox())!
    const cdp = await page.context().newCDPSession(page)
    for (let i = 0; i <= 8; i++) {
      await cdp.send('Input.dispatchTouchEvent', { type: i ? 'touchMove' : 'touchStart',
        touchPoints: [{ x: box.x + box.width * (0.9 - i / 10), y: box.y + box.height / 2 }] })
    }
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    await cdp.detach()
    await expect.poll(() => strip.evaluate(el => el.scrollLeft)).toBeGreaterThan(0)
    await expect(map).toHaveAttribute('data-center', center!)
    await button('day-D8').tap()
    await expect(button('day-D8')).toHaveAttribute('aria-pressed', 'true')
    await expect(button('day-D8')).toBeInViewport({ ratio: 0.98 })
    await expect(pin(page, 'garden')).toHaveCount(0)
    await expect(pin(page, 'museum')).toBeVisible()
    await button('filters').tap()
    const panel = button('panel-filters')
    await expect(panel).toBeInViewport()
    expect((await panel.boundingBox())!.y).toBeLessThan((await strip.boundingBox())!.y)
    await button('day-all').tap()
    await expect(pin(page, 'garden')).toBeVisible()
    await button('filters').tap()
    await button('member').selectOption('bob')
    await button('route').selectOption('north')
    await button('tag').selectOption('花')
    await button('close').tap()
    await expect(button('filters')).toHaveAttribute('aria-pressed', 'true')
    await expect(button('filters')).toHaveAttribute('title', /bob.*北.*花/)
    await expect(pin(page, 'museum')).toHaveCount(0)
    await button('switch').tap()
    const table = page.getByTestId('aiws-floating-overview-table')
    await expect(table).toContainText('花园散步')
    await expect(table).not.toContainText('展览')
    await button('filters').tap()
    await button('clear').tap()
    await expect(table).toContainText('展览')
    await page.setViewportSize({ width: 844, height: 390 })
    await button('filters').tap()
    await button('day-none').tap()
    await expect(table).toContainText('待定午餐')
    await expect(table).not.toContainText('展览')
    await expect(button('filters')).toContainText('未安排')
    await button('filters').tap()
    await button('now').tap()
    await expect(button('panel-now')).toContainText('出发日未定')
    await button('close').tap()
    await expect(button('switch')).toBeInViewport()
    expect(await trip.head()).toBe(head)
  })
})
