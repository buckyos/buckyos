import { devices, type Locator, type Page } from '@playwright/test'
import { type Api, test, expect, fitAll, openWorkspacePage } from './fixtures'

const alice = 'tok-alice'
const bob = 'tok-bob'
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
const second = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAACXBIWXMAAAABAAAAAQBPJcTWAAAAEUlEQVR4nGMwWpuEFTEMLQkAT5lQQVMPYEoAAAAASUVORK5CYII=', 'base64')
const control = (page: Page, id: string) => page.getByTestId('aiws-block-' + id).frameLocator('iframe.aiws-html-frame')
const reference = (record_id: string) => ({ entity_id: 'places', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } })

async function setup(api: Api, { withMenu = false, withPlan = true } = {}) {
  const result = await api.rpc(alice, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip', title: 'Guide ' + Date.now(),
    data: { destination: { name: '京都' }, dates: { start_date: '2027-11-06', end_date: '2027-11-08' },
      members: [{ name: '甲', user_id: 'alice' }, { name: '乙', user_id: 'bob' }] },
  })
  expect(result.workspace_id, JSON.stringify(result)).toBeTruthy()
  const workspace_id = String(result.workspace_id)
  const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
  const ws = { workspace_id, epoch }
  const image = await api.uploadAsset(alice, workspace_id, png)
  const menu = withMenu && await api.uploadAsset(alice, workspace_id, Buffer.from('%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\n%%EOF\n'))
  const commit = await api.commit(alice, ws, [
    { op: 'dir.set_member', entity_id: 'materials-d', name: '北门.png', member: { kind: 'file', object_id: image.object_id }, expect: { rev: 0 } },
    ...(menu ? [{ op: 'dir.set_member', entity_id: 'materials-d', name: '菜单.pdf', member: { kind: 'file', object_id: menu.object_id }, expect: { rev: 0 } }] : []),
    { op: 'table.insert_records', source_id: 'places', records: [
      { record_id: 'south', values: { title: '面馆', address: '南街' } },
      { record_id: 'north', values: { title: '面馆', address: '北街' } },
    ] },
    ...(withPlan ? [{ op: 'table.insert_records', source_id: 'plan', records: [
      { record_id: 'meet', values: { title: '早餐后集合', date: 'D1', sort_key: 'a', kind: 'meeting', time: '08:40', location_text: '一楼' } },
      { record_id: 'eat', values: { title: '午餐', date: 'D1', sort_key: 'b', kind: 'meal', period: 'noon', place: reference('north') } },
    ] }] : []),
  ])
  expect(commit.status, JSON.stringify(commit)).toBe('accepted')
  return ws
}

async function chooseTheme(art: Locator, name: string, color: string) {
  await art.locator('summary').click()
  await art.getByTestId('trip-choose-banner').click()
  await art.getByTestId('trip-material-file').selectOption({ label: name })
  await art.getByTestId('trip-material-apply').click()
  await expect(art.locator('.material-picker')).toHaveCount(0)
  await expect(art.locator('.material-row')).toContainText(name)
  await art.getByTestId('trip-art-day').selectOption('D1')
  await art.getByTestId('trip-art-color').fill(color)
  await art.getByTestId('trip-save-color').click()
}

test('M02 and N01 · covers, stamps and multiple shared notes use place IDs and leave Photos alone', async ({ api, page, browser }) => {
  const ws = await setup(api, { withMenu: true })
  const { workspace_id } = ws
  await openWorkspacePage(page, alice, workspace_id, 'page-prep')
  await expect(control(page, 'organizer').getByTestId('trip-prepare')).toBeVisible()
  await fitAll(page)
  const panel = control(page, 'materials-panel')
  await panel.getByTestId('trip-material-place').selectOption('north')
  const place = panel.getByTestId('trip-place-materials-north')
  await place.locator('summary').click()
  const values = async (id: string) => (await api.table(alice, workspace_id, { source_id: 'places' })).rows.find(r => r.record_id === id)?.values
  for (const [role, field] of [['cover', 'cover'], ['stamp', 'default_stamp'], ['guide', 'resources']]) {
    await place.getByTestId('trip-choose-' + role).click()
    if (role === 'guide') await place.getByTestId('trip-material-file').selectOption({ label: '菜单.pdf' })
    else await expect(place.locator('.material-picker img')).toBeVisible()
    await place.getByTestId('trip-material-apply').click()
    await expect(place.locator('.material-picker')).toHaveCount(0)
    await expect.poll(async () => (await values('north'))?.[field]).toBeTruthy()
    expect((await values('south'))?.[field]).toBeFalsy()
  }
  for (const note of ['北门入口', '面馆菜单']) {
    await place.getByTestId('trip-place-note').fill(note + '\n有电梯')
    await place.getByTestId('trip-save-place-note').click()
    await expect(place.getByRole('button', { name: note })).toBeVisible()
  }
  const picked = await values('north')
  const later = await api.uploadAsset(alice, workspace_id, second)
  expect((await api.commit(alice, ws, [
    { op: 'table.insert_records', source_id: 'prep_jobs', records: [
      { record_id: 'r-late', values: { title: '北门封面', kind: 'materials', target: 'north', snapshot: '{"purpose":"cover"}', state: 'done' } },
    ] },
    { op: 'dir.set_member', entity_id: 'materials-d', name: 'r-late.png', member: { kind: 'file', object_id: later.object_id }, expect: { rev: 0 } },
  ])).status).toBe('accepted')
  await expect(control(page, 'organizer').getByTestId('trip-job-r-late')).toHaveAttribute('data-state', 'done')
  await panel.getByTestId('trip-material-place').selectOption('north')
  if (await place.getAttribute('open') === null) await place.locator('summary').click()
  await expect(place.locator('.material-row').first()).toContainText('北门.png')
  await place.getByTestId('trip-choose-gallery').click()
  await place.getByTestId('trip-material-file').selectOption({ label: 'Agent 建议 · r-late.png' })
  await place.getByTestId('trip-material-apply').click()
  await expect(place.locator('.material-picker')).toHaveCount(0)
  await expect(place.locator('.material-file', { hasText: 'r-late.png' })).toBeVisible()
  await chooseTheme(panel.getByTestId('trip-art-trip-summary'), '北门.png', '#aa1267')
  const summary = async () => (await api.table(alice, workspace_id, { source_id: 'trip' })).rows[0].values
  await expect.poll(async () => (await summary()).style).toMatchObject({ banner: { name: '北门.png' }, days: { D1: { color: '#aa1267' } } })
  const template = panel.getByTestId('trip-handbook-template')
  await template.locator('summary').click()
  await template.getByTestId('trip-handbook-reminder').fill('带好门票')
  await template.getByTestId('trip-save-handbook').click()
  await expect.poll(async () => (await summary()).handbook).toMatchObject({ reminder: '带好门票' })
  expect(await values('north')).toMatchObject({ cover: picked?.cover, default_stamp: picked?.default_stamp })
  expect((await api.rpc(alice, 'dir.list', { workspace_id, entity_id: 'photos-d' })).members).toEqual({})
  await place.getByRole('button', { name: '北门入口' }).click()
  const dialog = page.getByTestId('aiws-discussion')
  await dialog.getByRole('button', { name: '编辑便签' }).click()
  await dialog.getByLabel('便签内容').fill('北门入口\n电梯在北门右侧')
  await dialog.getByText('保存', { exact: true }).click()
  await expect(dialog.locator('.aiws-thread-origin .aiws-note-body')).toContainText('电梯在北门右侧')
  const peer = await browser.newPage({ ...devices['Pixel 7'], locale: 'zh-CN' })
  try {
    await openWorkspacePage(peer, bob, workspace_id, 'page-itinerary')
    const overview = control(peer, 'overview-table')
    await expect(overview.locator('.scene.custom img')).toHaveAttribute('alt', '北门.png')
    await expect(overview.locator('.plan-route').first()).toHaveCSS('--accent', '#aa1267')
    await overview.locator('[data-id="eat"] .main-button').tap()
    const links = overview.getByTestId('trip-place-links-north')
    await expect(links).toContainText('面馆菜单')
    await expect(links).toContainText('菜单.pdf')
    await links.getByRole('button', { name: '北门入口' }).tap()
    await expect(peer.getByTestId('aiws-discussion')).toContainText('电梯在北门右侧')
  } finally { await peer.close() }
})

test('Daily titles persist in the itinerary and date picker and clear independently', async ({ api, page }) => {
  const ws = await setup(api)
  const { workspace_id } = ws
  const summary = async () => (await api.table(alice, workspace_id, { source_id: 'trip' })).rows[0]
  const style = { days: { D1: { color: '#aa1267' }, D2: { title: '自由活动' } } }
  const added = await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'trip', values: [
    { record_id: 'summary', field_id: 'style', value: style, expect: { rev: 0 } },
  ] }])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  const art = control(page, 'materials-panel').getByTestId('trip-art-trip-summary')
  const input = art.getByTestId('trip-art-title')
  const overview = control(page, 'overview-table')
  const banner = overview.getByTestId('trip-choose-day')
  const first = overview.getByTestId('trip-day-D1')
  for (const [previous, value, expected] of [['', '  京都漫步  ', '京都漫步'], ['小巷寻味', '   ', '早餐后集合']]) {
    await openWorkspacePage(page, alice, workspace_id, 'page-prep')
    await expect(control(page, 'organizer').getByTestId('trip-prepare')).toBeVisible()
    await fitAll(page)
    await art.locator('summary').click()
    await art.getByTestId('trip-art-day').selectOption('D1')
    await expect(input).toHaveValue(previous)
    await input.fill(value)
    await art.getByTestId('trip-save-title').click()
    const D1 = value.trim() ? { ...style.days.D1, title: expected } : style.days.D1
    await expect.poll(async () => (await summary()).values.style).toEqual({ days: { ...style.days, D1 } })
    await openWorkspacePage(page, alice, workspace_id, 'page-itinerary')
    await banner.click()
    await expect(overview.getByTestId('trip-day-D2')).toContainText('自由活动')
    await expect(first).toContainText(expected)
    await first.click()
    await expect(banner).toContainText(expected)
    await expect(overview.locator('.plan-route')).toHaveCSS('--accent', '#aa1267')
    if (!previous) {
      await banner.click()
      await overview.getByTestId('trip-edit-day-title').click()
      await expect(overview.getByTestId('trip-art-title')).toHaveValue(expected)
      await overview.getByTestId('trip-art-title').fill('小巷寻味')
      await overview.getByTestId('trip-save-title').click()
      await expect(banner).toContainText('小巷寻味')
    }
  }
})

test('M03 · two draft themes stay independent of the current itinerary and other workspaces', async ({ api, page }) => {
  const ws = await setup(api, { withPlan: false })
  const { workspace_id } = ws
  const file = await api.uploadAsset(alice, workspace_id, second)
  const versions = ['a1', 'a2']
  const added = await api.commit(alice, ws, [
    { op: 'dir.set_member', entity_id: 'materials-d', name: '海边.png', member: { kind: 'file', object_id: file.object_id }, expect: { rev: 0 } },
    { op: 'table.insert_records', source_id: 'outlines', records: [{ record_id: 'a', values: { title: '老城', places: ['north'] } }] },
    { op: 'table.insert_records', source_id: 'drafts', records: versions.map(record_id => ({
      record_id, values: { title: record_id, outline: 'a', snapshot: { places: ['north'] } },
    })) },
    { op: 'table.insert_records', source_id: 'draft_plan', records: versions.map(draft => ({
      record_id: draft + '-meal', values: { title: '午餐', draft, date: 'D1', place: reference('north'), sort_key: 'a' },
    })) },
  ])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  await openWorkspacePage(page, alice, workspace_id, 'page-prep')
  await control(page, 'organizer').getByTestId('trip-show-branches').click()
  const drafts = page.locator('[data-testid^="aiws-block-prep-draft-"]')
  await expect(drafts).toHaveCount(2)
  await fitAll(page)
  const style = async (id: string) => (await api.table(alice, workspace_id, { source_id: 'drafts' })).rows.find(r => r.record_id === id)?.values.style
  const themes = [['北门.png', '#b3376f'], ['海边.png', '#4366b1']]
  const selected = new Map()
  for (const [i, [name, color]] of themes.entries()) {
    const art = drafts.nth(i).frameLocator('iframe').locator('details[data-testid^="trip-art-drafts-"]')
    const id = (await art.getAttribute('data-testid'))!.slice('trip-art-drafts-'.length)
    await chooseTheme(art, name, color)
    const expected = { banner: { name }, days: { D1: { color } } }
    await expect.poll(() => style(id)).toMatchObject(expected)
    selected.set(id, expected)
  }
  for (const id of versions) expect(await style(id)).toMatchObject(selected.get(id))
  expect((await api.table(alice, workspace_id, { source_id: 'trip' })).rows[0].values.style).toBeFalsy()
  const next = await setup(api)
  expect((await api.table(alice, next.workspace_id, { source_id: 'drafts' })).rows).toHaveLength(0)
  expect(Object.keys((await api.rpc(alice, 'dir.list', { workspace_id: next.workspace_id, entity_id: 'materials-d' })).members)).not.toContain('海边.png')
  expect((await api.read(alice, next.workspace_id, 'art-inari-motif')).content.availability).toBe('available')
})

test.describe('N02 and N03', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })

  test('a phone chooses a day, edits the shared handbook and reopens it without overwriting the text', async ({ api, page }, testInfo) => {
    const { workspace_id } = await setup(api)
    page.on('dialog', dialog => dialog.accept())
    const open = async (token: string) => {
      await openWorkspacePage(page, token, workspace_id, 'page-itinerary')
      const overview = control(page, 'overview-table')
      await overview.getByTestId('trip-guide').tap()
      const choice = overview.getByTestId('trip-handbook-day')
      await choice.selectOption('D1')
      await expect(choice.locator('option:checked')).toContainText('2027-11-07')
      await overview.getByTestId('trip-handbook-open').tap()
      await expect(control(page, 'trip-day-1-nav').getByTestId('trip-day')).toContainText('2027-11-07')
    }
    await open(alice)
    const reminder = page.getByTestId('aiws-block-trip-day-1-reminder')
    await expect(reminder).toContainText('08:40')
    await expect(page.getByTestId('aiws-block-trip-day-1-activity-1')).toContainText('北街')
    await page.screenshot({ path: testInfo.outputPath('daily-guide.png') })
    const overview = page.getByTestId('aiws-block-trip-day-1-overview')
    await overview.locator('.aiws-prose p').tap()
    await overview.locator('.aiws-prose p').selectText()
    await page.keyboard.press('Backspace')
    await expect(overview).not.toContainText('今日安排')
    await reminder.locator('.aiws-prose p').tap()
    await page.keyboard.press('End')
    await page.keyboard.insertText(' 请在前台旁等候')
    await expect.poll(async () => JSON.stringify(await api.ast(alice, workspace_id, 'trip-day-1-reminder-d'))).toContain('请在前台旁等候')
    const media = control(page, 'trip-day-1-guide')
    await media.getByTestId('trip-handbook-image').tap()
    await media.getByTestId('trip-material-apply').tap()
    await expect(media.locator('.guide-picture img')).toBeVisible()
    const chooser = page.waitForEvent('filechooser')
    await media.getByRole('button', { name: '上传插图到素材库' }).tap()
    await (await chooser).setFiles({ name: '入口示意.png', mimeType: 'image/png', buffer: second })
    await expect(media.locator('.guide-picture img')).toHaveCount(2)
    const meet = (await api.table(alice, workspace_id, { source_id: 'plan' })).rows.find(r => r.record_id === 'meet')!
    const { epoch } = await api.rpc(alice, 'ws.get_info', { workspace_id })
    const changed = await api.commit(alice, { workspace_id, epoch }, [{ op: 'table.set_values', source_id: 'plan',
      values: [{ record_id: 'meet', field_id: 'time', value: '09:00', expect: { rev: meet.revs.time } }] }])
    expect(changed.status).toBe('accepted')
    const head = await api.headSeq(alice, workspace_id)
    await open(bob)
    await expect(reminder).toContainText('请在前台旁等候')
    await expect(overview).not.toContainText('今日安排')
    await expect(control(page, 'trip-day-1-nav').getByTestId('trip-handbook-review')).toBeVisible()
    await expect(page.getByTestId('aiws-block-trip-day-1-plan')).toContainText('09:00')
    await expect(media.locator('.guide-picture img')).toHaveCount(2)
    expect(await api.headSeq(alice, workspace_id)).toBe(head)
  })
})
