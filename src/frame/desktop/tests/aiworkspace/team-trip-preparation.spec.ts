import type { Page } from '@playwright/test'
import { test, expect, openWorkspacePage, fitAll, zoomIn } from './fixtures'

const alice = 'tok-alice'
const control = (page: Page, id: string) => page.getByTestId('aiws-block-' + id).frameLocator('iframe.aiws-html-frame')
const findBranch = (page: Page, type: string) => page.locator(`[data-testid^="aiws-block-prep-${type}-"]`)
const add = (source_id: string, record_id: string, values: Record<string, unknown>) =>
  ({ op: 'table.insert_records', source_id, records: [{ record_id, values }] })

test('Prepare · manual outline, candidate map, draft, guarded adoption and cleanup', async ({ api, page }, testInfo) => {
  const { workspace_id } = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: '京都' }, month: '秋天', days: '5', team_size: '6', accounting: 'off', note: '不购物' },
  })
  const info = await api.rpc(alice, 'ws.get_info', { workspace_id })
  const ws = { workspace_id, epoch: info.epoch }
  const rows = async (source_id: string) => (await api.table(alice, workspace_id, { source_id })).rows
  await page.route('https://tile.openstreetmap.org/**', r => r.abort())
  await openWorkspacePage(page, alice, workspace_id)
  const prep = control(page, 'organizer')
  await expect(prep.getByTestId('trip-brief-note')).toHaveValue('不购物')
  await expect(page.getByTestId('aiws-block-research')).toHaveCount(0)
  await page.screenshot({ path: testInfo.outputPath('initial.png') })
  await prep.getByTestId('trip-add-outline').click()
  await expect.poll(async () => (await rows('outlines')).length).toBe(1)
  const route = (await rows('outlines'))[0]
  await expect(findBranch(page, 'outline')).toHaveCount(1)
  const result = await api.commit(alice, ws, [
    add('places', 'noodle', { title: '面馆', note: '北门', lat: 35.1, lon: 135.7, reason: '步行可到' }),
    add('places', 'other', { title: '面馆', note: '南门', lat: 35.2, lon: 135.8 }),
    add('outlines', 'second', { title: '线路 B', places: ['noodle'] }),
  ])
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await expect(findBranch(page, 'outline')).toHaveCount(2)
  await fitAll(page)
  const research = control(page, 'research')
  await research.getByTestId('trip-place-noodle').click()
  await expect(page.getByTestId('aiws-map-research-map')).toHaveAttribute('data-center', '35.10000,135.70000')
  await expect(research.getByTestId('trip-pick-second-noodle')).toBeChecked()
  await research.getByTestId('trip-pick-' + route.record_id + '-noodle').check()
  await expect.poll(async () => (await rows('outlines')).find(r => r.record_id === route.record_id)!.values.places).toEqual(['noodle'])
  await research.getByTestId('trip-point-form').locator('summary').click()
  await research.getByTestId('trip-point-coords').fill('35.336, 135.668')
  await research.getByTestId('trip-point-title').fill('公园')
  await research.getByTestId('trip-point-note').fill('湖区')
  await research.getByTestId('trip-point-target').selectOption('second')
  await research.getByTestId('trip-preview-point').click()
  await expect(page.getByTestId('aiws-map-preview-pin')).toBeVisible()
  await research.getByTestId('trip-save-point').click()
  await expect.poll(async () => (await rows('places')).length).toBe(3)
  expect((await rows('outlines')).find(r => r.record_id === 'second')!.values.places).toHaveLength(2)
  await page.screenshot({ path: testInfo.outputPath('outlines.png') })
  let key = 2166136261
  for (const c of JSON.stringify([route.record_id])) key = Math.imul(key ^ c.codePointAt(0)!, 16777619) >>> 0
  const outline = control(page, 'prep-outline-' + key.toString(36))
  await outline.getByTestId('trip-lodging').fill('不换酒店')
  await outline.getByTestId('trip-manual-draft').click()
  await expect.poll(async () => (await rows('drafts')).length).toBe(1)
  await expect(findBranch(page, 'table')).toHaveCount(1)
  await fitAll(page)
  await zoomIn(page)
  await zoomIn(page)
  await expect(findBranch(page, 'table').locator('.aiws-table')).toHaveAttribute('data-total', '1')
  await fitAll(page)
  const draft = findBranch(page, 'draft').frameLocator('iframe')
  const [stop] = await rows('draft_plan')
  await draft.getByTestId('trip-drag-' + stop.record_id).dragTo(draft.getByTestId('trip-drop-D1'))
  await expect.poll(async () => (await rows('draft_plan'))[0].values.date).toBe('D1')
  await expect(draft.getByTestId('trip-drop-D1').getByTestId('trip-drag-' + stop.record_id)).toBeVisible()
  expect(await rows('plan')).toHaveLength(0)
  await draft.getByTestId('trip-adopt-draft').locator('summary').click()
  await draft.getByTestId('trip-adopt-start').fill('2027-11-06')
  page.on('dialog', d => d.accept())
  await draft.getByTestId('trip-confirm-adopt').click()
  await expect.poll(async () => (await rows('plan')).length).toBe(1)
  expect((await rows('plan'))[0].values.date).toBe('D1')
  expect((await rows('trip'))[0].values.start_date).toBe('2027-11-06')
  expect((await api.rpc(alice, 'ws.get_info', { workspace_id })).settings.default_surface).toBe('page-itinerary')
  await expect(control(page, 'overview-table').getByTestId('trip-itinerary')).toContainText('面馆')
  await openWorkspacePage(page, alice, workspace_id, 'page-prep')
  await fitAll(page)
  await draft.getByTestId('trip-archive').click()
  await expect.poll(async () => (await rows('drafts'))[0].values.archived).toBe(true)
  expect(await rows('plan')).toHaveLength(1)
  expect(await rows('places')).toHaveLength(3)
})
