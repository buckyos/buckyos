import { devices, type Page } from '@playwright/test'
import { expect, openWorkspacePage, phoneRow, postPhoneComment, test, type Api } from './fixtures'
import { Fingers } from './touchFingers'

const alice = 'tok-alice'
const bar = (page: Page) => page.getByTestId('aiws-block-trip-bar').frameLocator('iframe.aiws-html-frame')
const control = (page: Page, key: string) => bar(page).getByTestId('aiws-schedule-' + key)
const controller = (page: Page) => page.getByTestId('aiws-block-overview-table').frameLocator('iframe.aiws-html-frame')
const itinerary = (page: Page) => controller(page).getByTestId('trip-itinerary')
const pin = (page: Page, id: string) => page.locator('[data-proj="places-map~pin~places/' + id + '"]')

async function create(api: Api, dated = true, destination = 'Kyoto') {
  const trip = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: {
      destination: { name: destination }, members: [{ name: '甲', user_id: 'alice' }, { name: '乙', user_id: 'bob' }],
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
  await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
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
  await expect(itinerary(page)).toContainText('相对日期集合')
  await expect(itinerary(page)).not.toContainText('暂缓确定')
  await day.selectOption('none')
  await expect(itinerary(page)).toContainText('暂缓确定')
  await expect(itinerary(page)).not.toContainText('相对日期集合')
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
  await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
  await control(page, 'now').click()
  const panel = control(page, 'panel-now')
  await expect(panel).toContainText(/D1.*Asia\/Tokyo/)
  await expect(panel).toContainText(/夜间接驳.*下一项.*酒店集合/)
  await expect(control(page, 'go-ended')).toHaveCount(0)
  await control(page, 'go-night').click()
  await expect(control(page, 'day')).toHaveValue('D0')
  await expect(itinerary(page)).toContainText('夜间接驳')
  await expect(itinerary(page)).not.toContainText('酒店集合')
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
  await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
  const visible = async (...ids: string[]) => {
    for (const { id, title } of stops) {
      if (ids.includes(id)) await expect(itinerary(page)).toContainText(title)
      else await expect(itinerary(page)).not.toContainText(title)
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
  await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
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

  test('the first touch opens the map when activation starts on finger release', async ({ api, page, browserName }) => {
    const trip = await create(api)
    await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
    const mode = control(page, 'switch')
    await expect(mode).toHaveAccessibleName('地图')
    if (browserName === 'chromium') {
      const fingers = await Fingers.of(page)
      const box = (await mode.boundingBox())!
      await page.waitForFunction(() => !navigator.userActivation.isActive)
      await fingers.down({ x: box.x + box.width / 2, y: box.y + box.height / 2 })
      await page.waitForTimeout(100)
      await fingers.up()
    } else await mode.tap()
    await expect(page.getByTestId('aiws-floating-places-map')).toBeVisible()
    await expect(mode).toHaveAccessibleName('行程路线')
    await expect(page.getByTestId('aiws-notice').filter({ hasText: '事件 map 未触发' })).toHaveCount(0)
  })

  test('a synthetic touch and click cannot open the map', async ({ api, page }) => {
    const trip = await create(api)
    await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
    const mode = control(page, 'switch')
    await mode.dispatchEvent('pointerup', { pointerType: 'touch' })
    await mode.dispatchEvent('click')
    await expect(page.getByTestId('aiws-notice')).toContainText('事件 map 未触发')
    await expect(page.getByTestId('aiws-floating-places-map')).toBeHidden()
  })

  test('the outline selects relative days independently of map gestures and personal filters', async ({ api, page, browserName }) => {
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
    await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
    const button = (id: string) => control(page, id)
    await expect(itinerary(page)).toContainText('花园散步')
    await button('switch').tap()
    const range = async (key: string, previous: string) => {
      await phoneRow(page).getByTestId('mobile-header-list').click()
      await expect(page.getByTestId('aiws-phone-outline-' + previous)).toHaveAttribute('aria-current', 'location')
      await page.getByTestId('aiws-phone-outline-' + key).tap()
      await expect(page.getByTestId('aiws-phone-tree')).toHaveCount(0)
    }
    const filters = async () => {
      await button('members').tap()
      await expect(page.getByTestId('aiws-floating-trip-bar').locator('.aiws-html-active[data-expanded]')).toBeVisible()
      await expect(button('filters')).toBeInViewport({ ratio: 0.99 })
      await button('filters').tap()
      await expect(button('panel-filters')).toBeInViewport()
      await expect(button('day-none')).toHaveCount(0)
      await expect(button('day-all')).toHaveCount(0)
    }
    await expect(button('dates')).toHaveCount(0)
    await expect(pin(page, 'garden')).toBeVisible()
    await expect(pin(page, 'museum')).toBeVisible()
    const map = page.getByTestId('aiws-map-places-map')
    const center = await map.getAttribute('data-center')
    const box = (await button('bar').boundingBox())!
    const x = box.x + box.width + 15, y = box.y + box.height / 2
    if (browserName === 'chromium') {
      const fingers = await Fingers.of(page)
      await fingers.drag(page, [{ x, y }], [{ x, y: y - 96 }], 8)
    } else {
      await page.mouse.move(x, y)
      await page.mouse.down()
      await page.mouse.move(x, y - 96, { steps: 8 })
      await page.mouse.up()
    }
    await expect(map).not.toHaveAttribute('data-center', center!)
    await range('D8', 'all')
    await expect(pin(page, 'garden')).toHaveCount(0)
    await expect(pin(page, 'museum')).toBeVisible()
    await range('all', 'D8')
    await expect(pin(page, 'garden')).toBeVisible()
    await filters()
    await button('member').selectOption('bob')
    await button('route').selectOption('north')
    await button('tag').selectOption('花')
    await button('close').tap()
    await expect(button('members')).toHaveAttribute('title', /bob.*北.*花/)
    await range('D0', 'all')
    await range('all', 'D0')
    await expect(button('members')).toHaveAttribute('title', /bob.*北.*花/)
    await expect(pin(page, 'museum')).toHaveCount(0)
    await button('switch').tap()
    const table = itinerary(page)
    await expect(table).toContainText('花园散步')
    await expect(table).not.toContainText('展览')
    await filters()
    await button('clear').tap()
    await expect(table).toContainText('展览')
    await page.setViewportSize({ width: 844, height: 390 })
    await range('none', 'all')
    await expect(table).toContainText('待定午餐')
    await expect(table).not.toContainText('展览')
    await expect(button('members')).toHaveAttribute('title', /未安排/)
    await filters()
    await button('now').tap()
    await expect(button('panel-now')).toContainText('出发日未定')
    await button('close').tap()
    await expect(button('switch')).toBeInViewport()
    expect(await trip.head()).toBe(head)
  })
})

test.describe('PlanController', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })
  const ref = (entity_id: string, record_id: string) => ({ entity_id, version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } })
  const image = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
  const station = (page: Page, id: string) => itinerary(page).locator('[data-id="' + id + '"]')
  const heading = (page: Page, id: string) => station(page, id).locator(':scope > .summary .main-button')

  test('tree order, time zones, transfers and scroll position survive the map switch', async ({ page, api }) => {
    const trip = await create(api, true, 'México')
    const place = (id: string) => ref('places', id)
    const transfer = (record_id: string, title: string, method: string, time: string, origin: string, destination: string, extra: object) =>
      ({ record_id, values: { title, kind: 'transport', date: 'D0', sort_key: record_id, method, time, origin: place(origin), destination: place(destination), ...extra } })
    await trip.insert([
      transfer('a', 'MX 218', '飞机', '08:30', 'sfo', 'mex', { start_tz: 'America/Los_Angeles', end_tz: 'America/Mexico_City', duration_min: 255 }),
      transfer('b', '公交 4 号线', 'transit', '15:40', 'mex', 'bus', { duration_min: 25, note: '途经东站、中心广场' }),
      transfer('c', '地铁 1 号线', 'transit', '16:15', 'bus', 'museum', { duration_min: 9 }),
      { record_id: 'd', values: { title: '国家人类学博物馆', date: 'D0', sort_key: 'd', place: place('museum'), duration_min: 120 } },
      ...Array.from({ length: 15 }, (_, index) => ({ record_id: 'child-' + index, values: {
        title: '展厅 ' + index, date: 'D0', parent: ref('plan', 'd'), sort_key: (index + 10).toString(36), duration_min: 8,
      } })),
    ], ['sfo', 'mex', 'bus', 'museum'].map((record_id, i) => ({ record_id, values: {
      title: ['旧金山 SFO', '墨西哥城 MEX', '中央车站', '博物馆'][i], lat: 19.43 + i / 100, lon: -99.16,
    } })))
    const head = await trip.head()
    const payload = (await api.rpc(alice, 'doc.read', { workspace_id: trip.workspace_id, entity_id: 'overview-table' })).content.payload
    expect(payload).toMatchObject({ view: { type: 'html' }, source_ref: { entity_id: 'plan' }, config: { mode: 'plan' } })
    await openWorkspacePage(page, alice, trip.workspace_id, 'page-itinerary')
    const picker = controller(page).getByTestId('trip-choose-day')
    await picker.tap()
    await controller(page).getByTestId('trip-day-D0').tap()
    await expect(picker).toContainText('D0')
    await expect(picker).toContainText('飞往墨西哥城')
    await expect(itinerary(page).locator('.visit-number')).toHaveText(['1', '2', '3', '4'])
    await expect(itinerary(page).locator('.ticket')).toContainText('13:45')
    await expect(itinerary(page).locator('.change')).toContainText('10 分钟')
    await heading(page, 'b').tap()
    await expect(itinerary(page).locator('.all-stops')).toContainText('中心广场')
    await page.screenshot({ path: 'test-results/trip-evidence/plan-transfers.png' })
    await expect(station(page, 'child-0')).toHaveCount(0)
    await heading(page, 'd').tap()
    await expect(itinerary(page).locator('.child')).toHaveCount(15)
    await expect(itinerary(page).locator('.child').first()).toContainText('展厅 0')
    await heading(page, 'child-14').tap()
    await expect(station(page, 'child-14').getByTestId('trip-more')).toBeInViewport()
    const top = await itinerary(page).evaluate(node => node.scrollTop)
    expect(top).toBeGreaterThan(100)
    await control(page, 'switch').tap()
    await expect(pin(page, 'museum')).toBeVisible()
    await control(page, 'switch').tap()
    await expect(heading(page, 'd')).toHaveAttribute('aria-expanded', 'true')
    await expect.poll(() => itinerary(page).evaluate(node => node.scrollTop)).toBeCloseTo(top, 0)
    await expect(picker).toBeInViewport()
    expect(await trip.head()).toBe(head)
  })

  test('a child activity owns its photos and rolls up its member marker when collapsed', async ({ page, api }) => {
    const trip = await create(api)
    await trip.insert([
      { record_id: 'museum', values: { title: '博物馆', date: 'D0', sort_key: 'a' } },
      { record_id: 'hall', values: { title: '玛雅厅', date: 'D0', sort_key: 'a', parent: ref('plan', 'museum'), place: ref('places', 'lobby') } },
    ], [{ record_id: 'lobby', values: { title: '展厅入口', lat: 35, lon: 137 } }])
    const { workspace_id } = trip
    const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
    const added = await api.commit(alice, { workspace_id, epoch }, [{ op: 'table.insert_records', source_id: 'current_activities', records: [
      { record_id: 'group-stop', values: { title: '全团', scope_type: 'all', scope_id: 'all', item: ref('plan', 'hall') } },
    ] }])
    expect(added.status).toBe('accepted')
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    await station(page, 'museum').locator('.avatars').tap()
    const people = controller(page).getByRole('dialog')
    await expect(people).toContainText('玛雅厅')
    await people.locator('.member-stop').first().tap()
    await expect(station(page, 'hall').locator('.avatars')).toBeVisible()
    await expect(station(page, 'museum').locator(':scope > .summary .avatars')).toHaveCount(0)
    await station(page, 'hall').getByTestId('trip-add').tap()
    await expect(people.getByTestId('trip-add-comment')).toHaveText('发评论')
    await expect(people.getByTestId('trip-add-attachment')).toHaveText('上传附件')
    const [chooser] = await Promise.all([
      page.waitForEvent('filechooser', { timeout: 10000 }),
      people.getByTestId('trip-add-photos').tap(),
    ])
    await chooser.setFiles({ name: 'hall.png', mimeType: 'image/png', buffer: image })
    const listing = () => api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'photos-d' })
    await expect.poll(async () => (await listing()).members?.['hall.png']?.link).toMatchObject({
      item: { selector: { record_id: 'hall' } }, place: { selector: { record_id: 'lobby' } },
    })
    const thumbnail = station(page, 'hall').locator('img[alt="hall.png"]')
    await expect(thumbnail).toBeVisible()
    await thumbnail.tap()
    await expect(page.getByTestId('aiws-directory-preview')).toBeVisible()
    await phoneRow(page).getByTestId('mobile-header-back').tap()
    await heading(page, 'museum').tap()
    await expect(station(page, 'hall')).toHaveCount(0)
    await expect(station(page, 'museum').locator('.avatars')).toBeVisible()
    await expect(station(page, 'museum').locator('.recent')).toHaveCount(0)
  })

  test('the plus menu links comments and attachments to the place and keeps them out of the photo album', async ({ page, api }) => {
    const trip = await create(api)
    const { workspace_id } = trip
    await trip.insert([{ record_id: 'hall', values: { title: '参观', date: 'D0', place: ref('places', 'lobby') } }],
      [{ record_id: 'lobby', values: { title: '展厅入口', lat: 35, lon: 137 } }])
    await openWorkspacePage(page, 'tok-bob', workspace_id, 'page-itinerary')
    await heading(page, 'hall').tap()
    const add = station(page, 'hall').getByTestId('trip-add')
    const dialog = controller(page).getByRole('dialog')
    const links = station(page, 'hall').getByTestId('trip-place-links-lobby')
    await add.tap()
    await dialog.getByTestId('trip-add-comment').tap()
    const draft = page.getByTestId('aiws-html-comment')
    await expect(draft).toContainText('展厅入口')
    await postPhoneComment(draft, '记得带耳机')
    await expect(links).toContainText('记得带耳机')
    await add.tap()
    const [chooser] = await Promise.all([
      page.waitForEvent('filechooser', { timeout: 10000 }),
      dialog.getByTestId('trip-add-attachment').tap(),
    ])
    await chooser.setFiles({ name: '路线.txt', mimeType: 'text/plain', buffer: Buffer.from('从东门进入') })
    await expect(links).toContainText('路线.txt')
    const listing = (entity_id: string) => api.rpc(alice, 'dir.list', { workspace_id, entity_id })
    expect((await listing('photos-d')).members?.['路线.txt']).toBeUndefined()
    const file = (await listing('materials-d')).members['路线.txt']
    const { rows } = await api.table(alice, workspace_id, { source_id: 'places' })
    const [asset] = rows[0].values.resources as { entity_id: string }[]
    expect((await api.rpc(alice, 'doc.read', { workspace_id, entity_id: asset.entity_id })).content.payload.object_id).toBe(file.object_id)
    await links.getByText('路线.txt').tap()
    await expect(page.getByTestId('aiws-directory-preview')).toHaveAttribute('data-name', '路线.txt')
  })

  test('a traveller with only read and comment can open a comment without upload options', async ({ page, api }) => {
    const trip = await create(api)
    await trip.insert([{ record_id: 'lunch', values: { title: '午饭', date: 'D0' } }])
    await api.rpc(alice, 'acl.set', { workspace_id: trip.workspace_id, changes: [{ subject: 'hiker', allow: ['read', 'comment'] }] })
    await openWorkspacePage(page, 'tok-hiker', trip.workspace_id, 'page-itinerary')
    await heading(page, 'lunch').tap()
    await station(page, 'lunch').getByTestId('trip-add').tap()
    const dialog = controller(page).getByRole('dialog')
    await expect(dialog.getByTestId('trip-add-photos')).toHaveCount(0)
    await expect(dialog.getByTestId('trip-add-attachment')).toHaveCount(0)
    await dialog.getByTestId('trip-add-comment').tap()
    const draft = page.getByTestId('aiws-html-comment')
    await expect(draft).toContainText('午饭')
    await draft.locator('textarea').fill('十二点见')
    await draft.getByTestId('aiws-annotation-save').tap()
    await expect(station(page, 'lunch')).toContainText('十二点见')
  })

  test('the plus menu honours a transfer destination and provides activity attachments without a place', async ({ page, api }) => {
    const trip = await create(api)
    await trip.insert([
      { record_id: 'ride', values: { title: '中转', date: 'D0', kind: 'transport', origin: ref('places', 'gate'), destination: ref('places', 'hotel') } },
      { record_id: 'meet', values: { title: '集合/午餐', date: 'D0' } },
    ], ['gate', 'hotel'].map((record_id, i) => ({ record_id, values: { title: ['北门', '酒店'][i], lat: 35 + i, lon: 137 } })))
    const { workspace_id } = trip
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    await heading(page, 'ride').tap()
    await station(page, 'ride').getByTestId('trip-add').tap()
    const dialog = controller(page).getByRole('dialog')
    await dialog.getByTestId('trip-add-place').selectOption('hotel')
    const pick = async (id: string) => {
      const [chooser] = await Promise.all([page.waitForEvent('filechooser', { timeout: 10000 }), dialog.getByTestId(id).tap()])
      return chooser
    }
    await (await pick('trip-add-photos')).setFiles({ name: 'arrival.png', mimeType: 'image/png', buffer: image })
    await expect.poll(async () => (await api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'photos-d' })).members['arrival.png']?.link).toMatchObject({
      item: { selector: { record_id: 'ride' } }, place: { selector: { record_id: 'hotel' } },
    })
    await heading(page, 'meet').tap()
    await station(page, 'meet').getByTestId('trip-add').tap()
    await (await pick('trip-add-attachment')).setFiles({ name: '指引.txt', mimeType: 'text/plain', buffer: Buffer.from('请准时') })
    await expect(station(page, 'meet').locator('.document')).toContainText('指引.txt')
  })

  test('a station previews its materials and lets the organiser set the current activity', async ({ page, api }) => {
    const trip = await create(api)
    const { workspace_id } = trip
    const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
    const { object_id } = await api.uploadAsset(alice, workspace_id, image)
    const added = await api.commit(alice, { workspace_id, epoch }, [{
      op: 'entity.create', entity_id: 'menus', type_id: 'buckyos.dir', parent_id: 'data', order_key: 'q', name: 'Menus',
      payload: { members: { 'menu.png': { kind: 'file', object_id } } },
    }])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
    await trip.insert([{ record_id: 'lunch', values: { title: '午饭', date: 'D0', kind: 'meal',
      materials: { entity_id: 'menus', version: { mode: 'live_head' }, selector: { kind: 'entity' } } } }])
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    await heading(page, 'lunch').tap()
    const menu = station(page, 'lunch').locator('.document')
    await expect(menu).toContainText('menu.png')
    await menu.tap()
    await expect(page.getByTestId('aiws-directory-preview')).toHaveAttribute('data-name', 'menu.png')
    await phoneRow(page).getByTestId('mobile-header-back').tap()
    await station(page, 'lunch').getByTestId('trip-more').tap()
    await controller(page).getByTestId('trip-scope').selectOption('0')
    await controller(page).getByTestId('trip-set-current').tap()
    await expect(station(page, 'lunch').locator('.avatars')).toBeVisible()
    const { rows } = await api.table(alice, workspace_id, { source_id: 'current_activities' })
    expect(rows[0].values).toMatchObject({ scope_type: 'all', item: { selector: { record_id: 'lunch' } } })
  })
})
