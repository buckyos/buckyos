import { placeFields } from 'buckyos'
import { type Page } from '@playwright/test'
import { registration, sessions } from '../../../aiworkspace/examples/registration/template'
import { expect, test, fitAll, openWorkspacePage, workspacePage } from './fixtures'

const alice = 'tok-alice', bob = 'tok-bob'
const bar = (page: Page) => page.getByTestId('aiws-canvas-block-seats').frameLocator('.aiws-html-frame')
const button = (page: Page, name: string) => bar(page).getByRole('button', { name, exact: true })

async function checkSession(page: Page, subject: string, venue: string) {
  await expect(button(page, subject)).toBeVisible()
  const rows = page.getByTestId('aiws-canvas-block-agenda').getByTestId('aiws-row')
  await expect(rows).toHaveCount(1)
  await expect(rows).toContainText(subject)
  await expect(page.locator('[data-proj^="halls~pin~venues/"]')).toHaveCount(1)
  await expect(page.locator('[data-proj="halls~pin~venues/' + venue + '"]')).toBeVisible()
}

test('registration PIKG connects session parameters, venue map, seats and reusable session pages', async ({ api, page, browser }) => {
  test.setTimeout(180_000)
  const source = await api.freeCanvas(alice, '讲堂模板')
  const built = await api.build(alice, source.workspace_id, 'registration/controls/seats', { id_seed: 'registration' })
  const seed = await api.commit(alice, source, sessions(built.def_entity_id, placeFields()))
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  const packed = await api.rpc(alice, 'ext.pack', {
    workspace_id: source.workspace_id, templates: [{ surfaces: ['free'], template: registration }],
    package: { name: 'city-talks', title: registration.title, version: '1.0.0' },
  })
  expect(packed.ok, JSON.stringify(packed)).toBe(true)
  const { bucket_id, key, pkg_id } = packed
  const installed = await api.rpc('tok-alice-cli', 'ext.install', { pikg: { bucket_id, key }, mode: 'dev' })
  expect(installed.pkg_id, JSON.stringify(installed)).toBe('city-talks.alice.bns.did')
  const created = await api.rpc(alice, 'ext.create_from_template', { pkg_id, template_id: registration.id })
  expect(created.workspace_id, JSON.stringify(created)).toBeTruthy()
  const { workspace_id } = created
  await api.rpc(alice, 'acl.set', { workspace_id, changes: [{ subject: 'bob', allow: ['read'] }] })
  const head = await api.headSeq(alice, workspace_id)
  const reader = await browser.newPage({ viewport: { width: 1500, height: 1000 } })
  const open = async (p: Page, who: string) => {
    await p.route('https://tile.openstreetmap.org/**', route => route.abort())
    await openWorkspacePage(p, who, workspace_id, 'free')
    await fitAll(p)
    await checkSession(p, '水彩写生', 'east')
  }
  try {
    await open(page, alice)
    await open(reader, bob)
    const hidden = await bar(page).locator('main').evaluate(async () => {
      const { params } = (window as unknown as { aiws: { params: {
        set(patch: object): Promise<unknown>; get(): Promise<unknown>; reset(keys: string[]): Promise<unknown>
      } } }).aiws
      const calls = await Promise.allSettled([
        params.set({ organizer: 'test', session: 'late' }), params.set({ session: 'bad' }), params.reset(['private']),
      ])
      return { visible: await params.get(), status: calls.map(c => c.status) }
    })
    expect(hidden).toEqual({ visible: { session: 'matinee' }, status: ['rejected', 'rejected', 'rejected'] })
    await button(reader, '夜场').click()
    await checkSession(reader, '星空摄影', 'west')
    await checkSession(page, '水彩写生', 'east')
    const saved = async () => (await api.rpc(bob, 'ws.get_user_state', { workspace_id })).entries['surface:free/params']?.session
    await expect.poll(saved).toBe('late')
    await reader.reload()
    await checkSession(reader, '星空摄影', 'west')
    await reader.goto(workspacePage(workspace_id, 'free') + '&p.session=matinee')
    await checkSession(reader, '水彩写生', 'east')
    expect(await saved()).toBe('late')
    await reader.goto(workspacePage(workspace_id, 'free'))
    await checkSession(reader, '星空摄影', 'west')
    await button(reader, '重置').click()
    await checkSession(reader, '水彩写生', 'east')
    await button(page, '夜场').click()
    await checkSession(page, '星空摄影', 'west')
    expect(await api.headSeq(alice, workspace_id)).toBe(head)
    await button(page, '星空摄影').click()
    const detail = page.getByTestId('aiws-context-action').frameLocator('.aiws-html-frame')
    await expect(detail.getByRole('button', { name: '报名' })).toBeVisible()
    await detail.getByRole('button', { name: '报名' }).click()
    await expect(detail.getByRole('button', { name: '已满' })).toBeDisabled()
    await page.getByTestId('aiws-table-record-close').click()
    const talks = await api.table(alice, workspace_id, { source_id: 'talks' })
    expect(talks.rows.find(r => r.record_id === 'talk-late')?.values.remaining).toBe(0)
    for (let visit = 0; visit < 2; visit++) {
      await button(page, '生成场次页').click()
      await button(page, '打开场次页').click()
      const schedule = page.getByTestId('aiws-block-show-late-schedule')
      await expect(schedule).toContainText('星空摄影')
      await expect(schedule).not.toContainText('水彩写生')
      expect(await api.headSeq(alice, workspace_id)).toBe(head + 2)
      await page.goto(workspacePage(workspace_id, 'free'))
      await checkSession(page, '星空摄影', 'west')
    }
    expect((await api.outline(alice, workspace_id)).filter(e => e.kind === 'surface').map(e => e.entity_id).sort()).toEqual(['free', 'show-late'])
    const agenda = await api.table(alice, workspace_id, { view_id: 'show-late-schedule' })
    expect(agenda.rows.map(r => r.record_id)).toEqual(['talk-late'])
    const removed = await api.rpc(alice, 'ext.uninstall', { pkg_id })
    expect(removed.ok, JSON.stringify(removed)).toBe(true)
    await page.reload()
    await checkSession(page, '星空摄影', 'west')
    console.log({ pkg_id, digest: packed.digest, workspace_id, head, after: await api.headSeq(alice, workspace_id) })
  } finally {
    await reader.close()
  }
})
