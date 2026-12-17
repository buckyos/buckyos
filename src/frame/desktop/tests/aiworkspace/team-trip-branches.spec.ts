import { test, expect, openWorkspacePage, fitAll } from './fixtures'

test('Prepare · select places independently, right-click a point, compare two routes and three drafts', async ({ api, page }, testInfo) => {
  const user = 'tok-alice'
  const { workspace_id } = await api.rpc(user, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: '京都' }, month: '秋天', days: '5', team_size: '六人', accounting: 'off' },
  })
  const { epoch } = await api.rpc(user, 'ws.get_info', { workspace_id })
  const rows = async (source_id: string) => (await api.table(user, workspace_id, { source_id })).rows
  const control = (id: string) => page.getByTestId('aiws-block-' + id).frameLocator('iframe.aiws-html-frame')
  const insert = (source_id: string, values: object[]) =>
    ({ op: 'table.insert_records', source_id, records: values.map((values, i) => ({ record_id: i ? 'b' : 'a', values })) })
  const seed = await api.commit(user, { workspace_id, epoch }, [
    insert('places', [{ title: '茶馆', lat: 35, lon: 135 }, { title: '茶馆', lat: 35.01, lon: 135.01 }]),
    insert('outlines', [{ title: 'A', places: ['a'] }, { title: 'B', places: ['a'] }]),
  ])
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  await page.route('https://tile.openstreetmap.org/**', r => r.abort())
  await openWorkspacePage(page, user, workspace_id)
  const research = control('research')
  const prep = control('organizer')
  await prep.getByTestId('trip-show-branches').click()
  await expect(page.locator('[data-testid^="aiws-block-prep-outline-"]')).toHaveCount(2)
  await fitAll(page)
  const table = page.getByTestId('aiws-table-places-1')
  const map = page.getByTestId('aiws-map-research-map')
  for (const id of ['b', 'a', 'b']) {
    await table.locator('.aiws-tr[data-record-id="' + id + '"] [data-field-id="title"]').click()
    await expect(map).toHaveAttribute('data-center', id === 'b' ? '35.01000,135.01000' : '35.00000,135.00000')
  }
  await research.getByTestId('trip-pick-a-a').uncheck()
  await expect(research.getByTestId('trip-pick-b-a')).toBeChecked()
  const view = page.getByTestId('aiws-map-view-research-map')
  const add = async () => {
    const rect = (await view.boundingBox())!
    await page.mouse.click(rect.x + 76, rect.y + 86, { button: 'right' })
    await page.getByTestId('aiws-ctl-menu-add-here').click({ timeout: 5500 })
    await expect(page.getByTestId('aiws-map-preview-pin')).toBeVisible()
  }
  const box = (await page.getByTestId('aiws-map-head-research-map').boundingBox())!
  await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 2)
  await expect(map).toHaveAttribute('data-role', 'editor')
  await add()
  await page.getByTestId('aiws-map-new-title').fill('未保存')
  await page.keyboard.press('Escape')
  expect(await rows('places')).toHaveLength(2)
  await add()
  await page.getByTestId('aiws-map-new-title').fill('博物馆')
  await page.getByTestId('aiws-map-new-description').fill('从北门入场')
  await page.getByTestId('aiws-map-new-list').selectOption('a')
  await page.getByTestId('aiws-map-new-add').click()
  await expect.poll(async () => (await rows('places')).length).toBe(3)
  const museum = (await rows('places')).find(r => r.values.title === '博物馆')!
  expect(museum.values).toMatchObject({ note: '从北门入场', lat: expect.any(Number), lon: expect.any(Number) })
  const outlines = await rows('outlines')
  expect(outlines.find(r => r.record_id === 'b')?.values.places).toEqual(['a'])
  expect(outlines.find(r => r.record_id === 'a')?.values.places).toEqual([museum.record_id])
  const branches = (await api.outline(user, workspace_id)).filter(e => e.entity_id.startsWith('prep-outline-'))
  for (const [index, hotel] of ['不换酒店', '可以换酒店', '住在车站'].entries()) {
    const outline = control(branches.find(b => b.title === (index < 2 ? 'A' : 'B'))!.entity_id)
    if (!index) await expect(outline.getByTestId('trip-outline')).toContainText('博物馆')
    if (index === 1) await expect(outline.getByRole('button', { name: 'A · 1' })).toBeVisible()
    await outline.getByTestId('trip-lodging').fill(hotel)
    await outline.getByTestId('trip-manual-draft').click()
    await expect.poll(async () => (await rows('drafts')).length).toBe(index + 1)
  }
  const drafts = await rows('drafts')
  expect(drafts.map(r => r.values.snapshot).map(s => (s as { lodging: string }).lodging).sort()).toEqual(['不换酒店', '可以换酒店', '住在车站'].sort())
  const blocks = (await api.outline(user, workspace_id)).filter(e => e.entity_id.startsWith('prep-table-'))
  expect(blocks.map(b => b.placement.x).sort((a, b) => a - b)).toEqual([0, 914, 1828])
  expect(await rows('draft_plan')).toHaveLength(3)
  expect(await rows('plan')).toHaveLength(0)
  await fitAll(page)
  await expect(page.locator('[data-testid^="aiws-block-prep-draft-"]')).toHaveCount(3)
  await expect(page.locator('[data-testid^="aiws-table-prep-table-"][data-total="1"]')).toHaveCount(3)
  await page.screenshot({ path: testInfo.outputPath('alternatives.png') })
})
