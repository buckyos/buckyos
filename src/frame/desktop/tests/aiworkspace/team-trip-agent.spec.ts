import { devices, type Page } from '@playwright/test'
import { test, expect, asUser, fitAll } from './fixtures'

const alice = 'tok-alice'
const organizer = (page: Page) => page.getByTestId('aiws-block-organizer').frameLocator('iframe.aiws-html-frame')

async function review(page: Page) {
  await asUser(page, alice)
  await page.goto('/workspace')
  await page.getByTestId('aiws-new').click()
  await page.getByTestId('aiws-template-category-travel').click()
  await page.getByTestId('aiws-template-lib-team-trip.buckyos.bns.did-team-trip').click()
  const input = (key: string) => page.getByTestId('aiws-scene-input-' + key)
  const next = page.getByTestId('aiws-scene-next')
  await input('destination').fill('京都')
  await input('month').fill('秋天')
  await input('days').fill('5')
  await next.click()
  await input('team_size').fill('六人')
  await next.click()
  await next.click()
  await input('note').fill('带父母看秋景，不购物')
  await expect(page.getByTestId('aiws-scene-review')).toContainText('秋天')
}

async function direct(page: Page) {
  await review(page)
  await page.getByTestId('aiws-scene-create').click()
  const workspace = page.getByTestId('aiws-workspace')
  await expect(workspace).toBeVisible({ timeout: 30_000 })
  await expect(organizer(page).getByTestId('trip-brief-note')).toHaveValue('带父母看秋景，不购物')
  return (await workspace.getAttribute('data-workspace-id'))!
}

async function sent(page: Page) {
  return page.evaluate(async () => {
    const name = 'messagehub-prototype-v1'
    if (!(await indexedDB.databases()).some(db => db.name === name)) return []
    return new Promise<string[]>((resolve, reject) => {
      const request = indexedDB.open(name)
      request.onerror = () => reject(request.error)
      request.onsuccess = () => {
        const db = request.result
        const read = db.transaction('state').objectStore('state').get('snapshot')
        read.onerror = () => reject(read.error)
        read.onsuccess = () => {
          const groups: { content: { content?: string } }[][] = Object.values(read.result?.messages ?? {})
          resolve(groups.flat().map(m => m.content.content || '').filter(text => text.includes('[aiworkspace context]')))
        }
        db.close()
      }
    })
  })
}

test('Team trip · choose scope on every request, keep direct creation quiet and verify actual results', async ({ page, api }) => {
  const workspace_id = await direct(page)
  const frame = organizer(page)
  const panel = page.getByTestId('aiws-jarvis')
  const dialogs: string[] = []
  page.on('dialog', async modal => { dialogs.push(modal.type()); await modal.dismiss() })
  const rows = async (source_id: string) => (await api.table(alice, workspace_id, { source_id })).rows
  await expect(page.getByTestId('aiws-block-research-map')).toHaveCount(0)
  expect((await rows('trip'))[0].values).toMatchObject({ month: '秋天', days: '5', team_size: '六人', start_date: '' })
  expect(await rows('prep_jobs')).toHaveLength(0)
  const unsolicited = () => frame.locator('body').evaluate(async () => {
    const host = (window as Window & { aiws?: { sendToAgent(text: string, id: string): Promise<boolean> } }).aiws
    if (!host?.sendToAgent) return 'missing'
    return host.sendToAgent('background', 'unsolicited').then(() => 'allowed', () => 'denied')
  })
  expect(await unsolicited()).toBe('denied')
  const note = frame.getByTestId('trip-brief-note')
  await note.click()
  expect(await unsolicited()).toBe('denied')
  await note.press('End')
  expect(await unsolicited()).toBe('denied')
  const generate = frame.getByTestId('trip-generate')
  await generate.click()
  await expect(frame.getByTestId('trip-scope-full')).toBeVisible()
  await frame.getByTestId('trip-cancel-scope').click()
  await expect(panel).toHaveCount(0)
  expect(await rows('prep_jobs')).toHaveLength(0)
  expect(await sent(page)).toHaveLength(0)
  await note.fill('想看秋景和小店，不购物')
  await generate.click()
  await expect(frame.getByTestId('trip-scope-full')).toBeVisible()
  await frame.getByTestId('trip-scope-places').dblclick()
  await expect(panel).toHaveAttribute('data-layout', 'side')
  await expect(panel.getByTestId('aiws-jarvis-conversation')).toContainText('只生成地点')
  expect(dialogs).toEqual([])
  await expect(frame.locator('[data-testid^="trip-job-"]')).toHaveAttribute('data-state', 'sent')
  const [job] = await rows('prep_jobs')
  expect(job.values).toMatchObject({ state: 'sent', kind: 'places' })
  expect(JSON.parse(String(job.values.snapshot)).trip.note).toBe('想看秋景和小店，不购物')
  const messages = await sent(page)
  expect(messages).toHaveLength(1)
  expect(messages[0]).toContain('obj://aiworkspace/' + workspace_id)
  expect(messages[0]).toContain('想看秋景和小店，不购物')
  expect(messages[0]).toContain('request: ' + job.record_id)
  expect(messages[0]).toContain('不分天')
  expect(await rows('plan')).toHaveLength(0)
  await page.reload()
  await expect(frame.getByTestId('trip-job-' + job.record_id)).toHaveAttribute('data-state', 'sent')
  await expect(panel).toHaveCount(0)
  expect(await sent(page)).toEqual(messages)
  const ws = await api.rpc(alice, 'ws.get_info', { workspace_id })
  const done = await api.commit(alice, ws, [{ op: 'table.set_values', source_id: 'prep_jobs', values: [
    { record_id: job.record_id, field_id: 'state', value: 'done', expect: { rev: job.revs.state } },
  ] }])
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await expect(frame.getByTestId('trip-job-' + job.record_id)).toHaveAttribute('data-state', 'unverified')
  const add = (source_id: string, record_id: string, values: object) =>
    ({ op: 'table.insert_records', source_id, records: [{ record_id, values: { ...values, request: job.record_id } }] })
  const noodle = { title: '老街面馆', address: '京都市左京区', url: 'https://example.org/elm' }
  const bridge = { title: '河边小桥', lat: 35.01, lon: 135.77 }
  const results = await api.commit(alice, ws, [
    add('places', 'elm', { ...noodle, reason: '适合全家', category: 'food' }),
    add('places', 'bridge', bridge),
    add('outlines', 'walk', { title: '河边慢游', places: ['elm', 'bridge'] }),
  ])
  expect(results.status, JSON.stringify(results)).toBe('accepted')
  const original = frame.getByTestId('trip-job-' + job.record_id)
  await expect(original).toHaveAttribute('data-state', 'partial')
  await expect(page.getByTestId('aiws-block-research')).toBeVisible()
  await fitAll(page)
  const research = page.getByTestId('aiws-block-research').frameLocator('iframe.aiws-html-frame')
  const noodleRow = research.getByRole('row').filter({ hasText: noodle.title })
  await expect(noodleRow.getByText(/待定位/)).toBeVisible()
  await research.getByTestId('trip-locate-places').click()
  await expect(panel.getByTestId('aiws-jarvis-conversation')).toBeVisible()
  await panel.getByTestId('aiws-jarvis-close').click()
  await expect(panel).toHaveCount(0)
  await expect(research.getByTestId('trip-place-elm')).toBeVisible()
  await expect.poll(async () => (await rows('prep_jobs')).find(r => r.values.kind === 'locate')?.values.state).toBe('sent')
  const jobs = await rows('prep_jobs')
  expect(jobs).toHaveLength(2)
  const locate = jobs.find(r => r.values.kind === 'locate')!
  expect(JSON.parse(String(locate.values.snapshot)).places).toEqual([{ id: 'elm', ...noodle }])
  expect(await sent(page)).toContainEqual(expect.stringContaining('request: ' + locate.record_id))
  const elm = (await rows('places')).find(r => r.record_id === 'elm')!
  const filled = await api.commit(alice, ws, [
    { op: 'table.set_values', source_id: 'places', values: [
      { record_id: 'elm', field_id: 'lat', value: 35.02, expect: { rev: elm.revs.lat ?? 0 } },
      { record_id: 'elm', field_id: 'lon', value: 135.78, expect: { rev: elm.revs.lon ?? 0 } },
    ] },
    { op: 'table.set_values', source_id: 'prep_jobs', values: [
      { record_id: locate.record_id, field_id: 'state', value: 'done', expect: { rev: locate.revs.state } },
    ] },
  ])
  expect(filled.status, JSON.stringify(filled)).toBe('accepted')
  await expect(frame.getByTestId('trip-job-' + locate.record_id)).toHaveAttribute('data-state', 'done')
  await expect(original).toHaveAttribute('data-state', 'done')
  await expect(noodleRow).toBeVisible()
  await expect(noodleRow).not.toContainText('待定位')
  expect((await rows('places')).find(r => r.record_id === 'bridge')!.values).toMatchObject(bridge)
  expect(await rows('plan')).toHaveLength(0)
})

test('Team trip · a new request uses the open Jarvis conversation', async ({ page }) => {
  await direct(page)
  await page.getByTestId('aiws-collab-jarvis').click()
  const panel = page.getByTestId('aiws-jarvis')
  const conversation = panel.getByTestId('aiws-jarvis-conversation')
  await expect(conversation).toBeVisible()
  const session = await panel.getAttribute('data-session')
  expect(session).toBeTruthy()
  const frame = organizer(page)
  await frame.getByTestId('trip-generate').click()
  await frame.getByTestId('trip-scope-places').click()
  await expect(conversation).toContainText('只生成地点')
  await expect(panel).toHaveAttribute('data-session', session!)
  expect(await sent(page)).toHaveLength(1)
})

test.describe('Team trip · phone', () => {
  test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })

  test('choosing a full plan sends once and opens the Jarvis sheet', async ({ page, api }) => {
    const workspace = await direct(page)
    const frame = organizer(page)
    await frame.getByTestId('trip-generate').tap()
    await frame.getByTestId('trip-scope-full').tap()
    const panel = page.getByTestId('aiws-jarvis')
    await expect(panel).toHaveAttribute('data-layout', 'sheet')
    await expect(panel.getByTestId('aiws-jarvis-conversation')).toContainText('生成全部计划')
    await panel.getByTestId('aiws-jarvis-close').tap()
    await expect(frame.locator('[data-testid^="trip-job-"]')).toHaveAttribute('data-state', 'sent')
    const jobs = (await api.table(alice, workspace, { source_id: 'prep_jobs' })).rows
    expect(jobs).toMatchObject([{ values: { kind: 'full', state: 'sent' } }])
    expect(await sent(page)).toEqual([expect.stringContaining('request: ' + jobs[0].record_id)])
  })
})

async function failDelivery(page: Page) {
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
}

test('Team trip · resume a failed wizard handoff from the existing workspace', async ({ page, api }) => {
  await review(page)
  await failDelivery(page)
  await page.getByTestId('aiws-scene-agent').click()
  await expect(page.getByTestId('aiws-scene-pending')).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('aiws-scene-back').click()
  const frame = organizer(page)
  const line = frame.locator('[data-testid^="trip-job-"]')
  await expect(line).toHaveAttribute('data-state', 'failed')
  const id = (await page.getByTestId('aiws-workspace').getAttribute('data-workspace-id'))!
  const [job] = (await api.table(alice, id, { source_id: 'prep_jobs' })).rows
  expect(job.values).toMatchObject({ kind: 'full', author: 'alice' })
  expect(JSON.parse(String(job.values.snapshot))).toMatchObject({ destination: { name: '京都' }, month: '秋天' })
  await page.reload()
  await frame.getByTestId('trip-retry-' + job.record_id).click()
  await expect(line).toHaveAttribute('data-state', 'sent')
  await expect(page.getByTestId('aiws-jarvis-conversation')).toBeVisible()
  const messages = await sent(page)
  expect(messages).toHaveLength(1)
  expect(messages[0]).toContain('request: ' + job.record_id)
  expect(messages[0]).toContain('obj://aiworkspace/' + id)
  expect((await api.table(alice, id, { source_id: 'plan' })).rows).toHaveLength(0)
})

test('Team trip · retry a failed panel handoff using the same request and snapshot', async ({ page, api }) => {
  const id = await direct(page)
  const frame = organizer(page)
  await failDelivery(page)
  await frame.getByTestId('trip-generate').click()
  await frame.getByTestId('trip-scope-full').click()
  const line = frame.locator('[data-testid^="trip-job-"]')
  await expect(line).toHaveAttribute('data-state', 'failed')
  await expect(page.getByTestId('aiws-jarvis')).toHaveCount(0)
  const jobs = async () => (await api.table(alice, id, { source_id: 'prep_jobs' })).rows
  const [first] = await jobs()
  expect(first.values).toMatchObject({ state: 'failed', kind: 'full' })
  await frame.getByTestId('trip-brief-note').fill('后来改了想法')
  await frame.getByTestId('trip-retry-' + first.record_id).click()
  await expect(line).toHaveAttribute('data-state', 'sent')
  await expect(page.getByTestId('aiws-jarvis-conversation')).toBeVisible()
  expect(await jobs()).toMatchObject([{ record_id: first.record_id, values: { state: 'sent', snapshot: first.values.snapshot } }])
  const messages = await sent(page)
  expect(messages).toHaveLength(1)
  expect(messages[0]).toContain('request: ' + first.record_id)
  expect(messages[0]).toContain('带父母看秋景，不购物')
  expect(messages[0]).not.toContain('后来改了想法')
  expect((await api.table(alice, id, { source_id: 'plan' })).rows).toHaveLength(0)
})
