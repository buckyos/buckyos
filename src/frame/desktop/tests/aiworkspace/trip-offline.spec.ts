import { chromium, devices } from '@playwright/test'
import { LOCALE_STORAGE_KEY, openStatus, openWorkspacePage, phoneRow, SPEC_LOCALE, workspacePage } from './fixtures'
import { expect, grantPersistence, serviceWorkerReady, test } from './offline-fixtures'

test.use({
  context: async ({}, use, testInfo) => {
    const context = await chromium.launchPersistentContext(testInfo.outputPath('profile'), {
      ...devices['Pixel 7'], viewport: { width: 390, height: 844 },
    })
    await context.addInitScript(([key, value]) => { if (window === top) localStorage.setItem(key, value) }, [LOCALE_STORAGE_KEY, SPEC_LOCALE])
    await use(context)
    await context.close()
  },
})

test('the phone itinerary reopens offline with numbered visits and the saved walking path', async ({ api, page, context, net }) => {
  const alice = 'tok-alice'
  const { workspace_id } = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: 'Kyoto' }, members: [{ name: 'Alice', user_id: 'alice' }] },
  })
  const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
  const place = (record_id: string) => ({ entity_id: 'places', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } })
  const points = [[35, 135.74], [35.01, 135.76], [35.02, 135.77]]
  const walk = {
    input: JSON.stringify(['walk', 'walking', 'places', 'p1', 'places', 'p2', points.slice(1)]), metres: 1600, seconds: 1200,
    points: [points[1], [35.013, 135.767], points[2]].map(([lat, lon]) => ({ lat, lon })),
  }
  const add = await api.commit(alice, { workspace_id, epoch }, [
    { op: 'table.insert_records', source_id: 'places', records: ['车站', '公园', '博物馆'].map((title, i) => ({
      record_id: 'p' + i, values: { title, lat: points[i][0], lon: points[i][1] },
    })) },
    { op: 'table.insert_records', source_id: 'plan', records: [
      { record_id: 'arrival', values: { title: '抵达', date: 'D0', sort_key: 'a', place: place('p0') } },
      { record_id: 'garden', values: { title: '赏花', date: 'D1', sort_key: 'b', place: place('p1') } },
      { record_id: 'walk', values: { title: '步行', date: 'D1', sort_key: 'c', kind: 'transport',
        method: 'walking', origin: place('p1'), destination: place('p2'), walk } },
      { record_id: 'museum', values: { title: '参观', date: 'D1', sort_key: 'd', place: place('p2') } },
    ] },
  ])
  expect(add.status, JSON.stringify(add)).toBe('accepted')
  const head = await api.headSeq(alice, workspace_id)
  const port = new URL(net.origin).port
  await page.route('https://tile.openstreetmap.org/**', route => route.abort())
  await openWorkspacePage(page, alice, workspace_id, null, port)
  await grantPersistence(context, page)
  await openStatus(page)
  await page.getByTestId('aiws-prepare-offline').tap()
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica', { timeout: 60_000 })
  await serviceWorkerReady(page)
  await page.close()
  await net.down()
  await context.setOffline(true)
  const cold = await context.newPage()
  await cold.goto(workspacePage(workspace_id, null, port))
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica', { timeout: 30_000 })
  await expect(cold.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  if (await cold.getByTestId('aiws-status-detail').isVisible()) await cold.getByTestId('aiws-status').tap()
  const bar = cold.getByTestId('aiws-block-trip-bar').frameLocator('iframe.aiws-html-frame')
  await bar.getByTestId('aiws-schedule-switch').tap()
  const numbers = cold.locator('.aiws-map-visit-number')
  await expect(numbers).toHaveText(['1', '1', '2'])
  await expect(cold.locator('g[data-arrival]')).toHaveCount(2)
  await phoneRow(cold).getByTestId('mobile-header-list').tap()
  await cold.getByTestId('aiws-phone-outline-D1').tap()
  await expect(numbers).toHaveText(['1', '2'])
  const line = cold.locator('g[data-arrival]')
  await expect(line).toHaveCount(1)
  await expect(line).toHaveAttribute('stroke-dasharray', '6 8')
  await expect(line.locator('polyline').first()).toHaveAttribute('points', /^(\S+ ){2}\S+$/)
  await cold.locator('[data-visit="museum"]').tap()
  const detail = cold.getByTestId('aiws-map-detail')
  await expect(detail).toContainText('博物馆')
  await expect(detail.getByTestId('aiws-map-place-corner')).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-place-photos')).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-action-set')).toHaveCount(0)
  await cold.getByTestId('aiws-panel-expand').tap()
  await expect(detail.getByTestId('aiws-map-overview')).toBeVisible()
  await expect(detail.getByTestId('aiws-map-tab-itinerary')).toHaveCount(0)
  await expect(detail.getByTestId('aiws-map-overview')).toContainText('1.6 公里')
  expect(await api.headSeq(alice, workspace_id)).toBe(head)
})
