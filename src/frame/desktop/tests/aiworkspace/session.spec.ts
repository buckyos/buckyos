/* Presentation sessions (design/workspace/BuckyOS AI Workspace 第四期规划.md §10, P4-02/P4-05/P4-06/P4-14/P4-16/P4-17)
 * against the real backend: a room on the workspace's own host, the presenter's commands confirmed and followed by
 * an audience member, a guest who only watches, a public display; a choice question asked, answered and published; a
 * comment over the stage; the end, the save and the replay with a comment. The third phase's presentation fixture is
 * the courseware, with a choice question on its first page. */

import type { Browser, Locator, Page, WebSocketRoute } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { asUser, BACKEND_FIXTURE, openApp, test, expect, workspaceOrigin, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const FIXTURE = resolve('../aiworkspace/fixtures/presentation/commits.json')
const PICTURE = 'picture1'
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

async function courseware(api: Api, title: string): Promise<{ workspace_id: string; epoch: string }> {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const fixture = JSON.parse(readFileSync(FIXTURE, 'utf8')) as { commits: { operations: Json[] }[] }
  for (const [index, commit] of fixture.commits.entries()) {
    expect((await api.commit(ALICE, ws, commit.operations, `session-fx/${index + 1}`)).status).toBe('accepted')
  }
  // the classroom extension's choice question on the first page, bound to the session feeds it reads (Q20)
  const bindings: Record<string, Json> = {}
  for (const feed of ['tasks', 'my_responses', 'responses', 'results', 'participants']) {
    const r = await api.rpc(ALICE, 'session.feed_sample', { workspace_id: ws.workspace_id, feed })
    expect(r.ok).toBe(true)
    bindings[feed] = { entity_id: r.entity_id }
  }
  // a picture on the first page: the replay shows it from the run Workspace's assets
  const png = (JSON.parse(readFileSync(BACKEND_FIXTURE, 'utf8')) as { assets: { base64: string }[] }).assets[0].base64
  const asset = await api.uploadAsset(ALICE, ws.workspace_id, Buffer.from(png, 'base64'))
  const info = await api.rpc(ALICE, 'ws.get_info', { workspace_id: ws.workspace_id })
  const committed = await api.commit(ALICE, { workspace_id: ws.workspace_id, epoch: info.epoch }, [{
    op: 'entity.create', entity_id: 'choice1', type_id: 'buckyos.cell', parent_id: 's-launch', order_key: 'zz1', placement: { x: 850, y: 200, w: 650, h: 520 },
    payload: { view: { type: 'classroom.choice', version: 1 }, config: { question: '哪一项是对的？', options: ['甲', '乙', '丙'], multiple: false, slots: 1 }, bindings },
  }, {
    op: 'entity.create', entity_id: PICTURE, type_id: 'buckyos.asset-ref', parent_id: 's-launch-content', order_key: 'zz', name: '封面图',
    payload: { object_id: asset.object_id, file_name: 'cover.png', image: { width: 16, height: 9 } },
  }, {
    op: 'entity.create', entity_id: 'picture1-cell', type_id: 'buckyos.cell', parent_id: 's-launch', order_key: 'zz2', placement: { x: 40, y: 600, w: 320, h: 180 },
    payload: { source_ref: { entity_id: PICTURE }, view: { type: 'asset' }, options: { fit: 'contain' } },
  }], 'session-fx/choice')
  expect(committed.status).toBe('accepted')
  return { workspace_id: ws.workspace_id, epoch: info.epoch }
}

function roomUrl(workspaceId: string, sessionId: string, link?: string): string {
  return `${workspaceOrigin(workspaceId)}/w?session=${encodeURIComponent(sessionId)}${link ? `#k=${link}` : ''}`
}

async function open(browser: Browser, who: string | { guest: true } | null, url: string): Promise<Page> {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } })
  const page = await context.newPage()
  if (who) await asUser(page, who)
  else await page.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN'))
  await page.goto(url)
  return page
}

async function join(page: Page, name: string) {
  await expect(page.getByTestId('aiws-session-gate')).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('aiws-session-name').fill(name)
  await page.getByTestId('aiws-session-join').click()
}

test('S-01 a public session: presenter, audience, guest and display in one room; ask, answer, publish; replay (P4-02, P4-05, P4-14, P4-17)', async ({ api, browser }) => {
  test.setTimeout(240_000)
  const ws = await courseware(api, `session ${Date.now()}`)
  const created = await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第一讲' })
  expect(created.ok).toBe(true)
  const sid = created.session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const dt = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'dt' })).invite.token as string

  // the presenter's room, before the start: the stage, the start button
  const presenter = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  await expect(presenter.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  // the audience joins through the link with its own identity; a guest only watches in this room
  const bob = await open(browser, BOB, roomUrl(ws.workspace_id, sid, at))
  await join(bob, '小明')
  await expect(bob.getByTestId('aiws-session-audience')).toBeVisible({ timeout: 30_000 })
  const guest = await open(browser, { guest: true }, roomUrl(ws.workspace_id, sid, at))
  await join(guest, '访客甲')
  await expect(guest.getByTestId('aiws-session-audience')).toBeVisible({ timeout: 30_000 })
  // a public display shows the room without an identity
  const wall = await open(browser, null, roomUrl(ws.workspace_id, sid, dt))
  await expect(wall.getByTestId('aiws-session-display')).toBeVisible({ timeout: 30_000 })

  // start, then step: the service confirms, everyone follows
  await presenter.getByTestId('aiws-session-start').click()
  await expect(presenter.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'live')
  await expect(bob.getByTestId('aiws-session-audience')).toHaveAttribute('data-state', 'live')
  await expect(guest.getByTestId('aiws-session-watch-only')).toBeVisible()
  // the private notes never reach the audience's page
  expect(await bob.content()).not.toContain('开场：介绍我们是谁')

  // ask everyone the question on the first page; bob answers; the guest cannot
  await presenter.getByTestId('aiws-choice-ask').click()
  await expect(bob.getByTestId('aiws-choice-option-1')).toBeEnabled({ timeout: 15_000 })
  await expect(guest.getByTestId('aiws-choice-option-1')).toBeDisabled()
  await bob.getByTestId('aiws-choice-option-1').click()
  await bob.getByTestId('aiws-choice-submit').click()
  await expect(bob.getByTestId('aiws-choice-submitted')).toContainText('B', { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-choice-count-1')).toHaveText('1', { timeout: 15_000 })
  // nobody else learns bob's answer
  expect(await guest.content()).not.toContain('"choice"')
  // close and publish: the result reaches the audience
  await presenter.getByTestId('aiws-choice-close').click()
  await presenter.getByTestId('aiws-choice-publish').click()
  await expect(presenter.getByTestId('aiws-choice-correct-1')).toHaveAttribute('aria-pressed', 'true')
  await presenter.getByTestId('aiws-choice-publish-confirm').click()
  await expect(bob.getByTestId('aiws-choice-result')).toContainText('B', { timeout: 15_000 })

  // a comment flies over everyone's stage
  await bob.getByTestId('aiws-session-danmaku-input').fill('讲得好')
  await bob.getByTestId('aiws-session-danmaku-send').click()
  await expect(presenter.getByTestId('aiws-session-danmaku').filter({ hasText: '讲得好' })).toBeVisible({ timeout: 15_000 })

  // the next step, followed by the audience and the display
  await presenter.getByTestId('aiws-session-next').click()
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(bob.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(wall.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })

  // the end: the room becomes its replay; the owner saves it
  await presenter.getByTestId('aiws-session-end').click()
  await presenter.getByTestId('aiws-session-end-confirm-ok').click()
  await expect(presenter.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  await expect(bob.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  await presenter.getByTestId('aiws-session-save').click()
  await expect(presenter.getByTestId('aiws-session-replay-state')).toHaveText(/已保存/, { timeout: 15_000 })
  // the replay plays back from the start: the first step, then the second
  await expect(bob.getByTestId('aiws-session-timeline')).toBeVisible({ timeout: 30_000 })
  await bob.getByTestId('aiws-session-replay-scrub').fill('0')
  await expect(bob.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's1', { timeout: 15_000 })
  // the first page's picture: available in the rebuilt Workspace, its bytes from the run Workspace
  const picture = bob.getByTestId(`aiws-asset-${PICTURE}`)
  await expect(picture).toHaveAttribute('data-availability', 'available', { timeout: 15_000 })
  await expect.poll(() => picture.getByTestId('aiws-asset-image').evaluate((image: HTMLImageElement) => image.naturalWidth), { timeout: 15_000 }).toBe(16)
  const max = Number(await bob.getByTestId('aiws-session-replay-scrub').getAttribute('max'))
  await bob.getByTestId('aiws-session-replay-scrub').fill(String(max))
  await expect(bob.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  // after the class: a comment of the session
  await bob.getByTestId('aiws-session-post-input').fill('这节课很清楚')
  await bob.getByTestId('aiws-session-post-send').click()
  await expect(bob.getByTestId('aiws-session-post-comment').filter({ hasText: '这节课很清楚' })).toBeVisible({ timeout: 15_000 })
  // the sessions of the courseware (历次演示)
  const list = await api.rpc(ALICE, 'session.list', { workspace_id: ws.workspace_id })
  expect(list.sessions[0].state).toBe('archived')
  // bob's public classes on the workspace list (我的公开课): attended, saved; its replay opens in a tab of its own
  const desk = await browser.newContext({ viewport: { width: 1280, height: 800 } })
  await desk.addInitScript((token) => window.localStorage.setItem('aiworkspace.dev', JSON.stringify({ token })), BOB)
  const home = await desk.newPage()
  await openApp(home, BOB)
  // the home's "All public classes" (UI framework PRD §9.1): a card, opened by a click on it
  await home.getByTestId('aiws-home-tab-sessions').click()
  const mine = home.getByTestId(`aiws-my-session-${sid}`)
  await expect(mine).toHaveAttribute('data-role', 'audience', { timeout: 15_000 })
  await expect(mine).toHaveAttribute('data-state', 'archived')
  await expect(mine).toContainText('第一讲')
  const [tab] = await Promise.all([desk.waitForEvent('page'), mine.getByTestId('aiws-my-session-open').click()])
  await expect(tab.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  expect(new URL(tab.url()).host).toBe(new URL(workspaceOrigin(ws.workspace_id)).host)
  await desk.close()
  for (const p of [presenter, bob, guest, wall]) await p.context().close()
})

test('S-02 attendance against a roster and a random pick that never repeats (P4-14)', async ({ api, browser }) => {
  test.setTimeout(240_000)
  const ws = await courseware(api, `roster ${Date.now()}`)
  // the courseware's roster (Q17: principals only) and the online audience control against it
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'roster1', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'r', name: '名册', payload: { fields: [{ field_id: 'principal', name: 'principal', type: 'text' }, { field_id: 'name', name: '姓名', type: 'text' }] } },
    { op: 'table.insert_records', source_id: 'roster1', records: [
      { record_id: 'r1', values: { principal: 'bob', name: '小明' } },
      { record_id: 'r2', values: { principal: 'did:bns:carol', name: '小红' } },
      { record_id: 'r3', values: { principal: 'zed', name: '小张' } },
    ] },
  ], 'roster/table')).status).toBe('accepted')
  const participants = (await api.rpc(ALICE, 'session.feed_sample', { workspace_id: ws.workspace_id, feed: 'participants' })).entity_id
  const choice = await api.read(ALICE, ws.workspace_id, 'choice1')
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.set_keys', entity_id: 'choice1', keys: [{ key: 'config', value: { ...choice.content.payload.config, roster: 'roster1' }, expect: { rev: choice.content.key_revs.config } }] },
    { op: 'entity.create', entity_id: 'attendance', type_id: 'buckyos.cell', parent_id: 's-launch', order_key: 'zz2', placement: { x: 100, y: 200, w: 650, h: 520 },
      payload: { view: { type: 'classroom.audience', version: 1 }, config: { view: 'roster', public: false, roster: 'roster1' }, bindings: { participants: { entity_id: participants } } } },
  ], 'roster/blocks')).status).toBe('accepted')
  const created = await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro' })
  const sid = created.session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const presenter = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  await expect(presenter.getByTestId('aiws-session-start')).toBeVisible({ timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  // bob (an account), carol (an External DID) and a Limited account who is not on the roster
  const pages: Record<string, Page> = {}
  for (const [who, name] of [['tok-bob', '小明'], ['tok-ext', '小红'], ['tok-lim', '客人']] as const) {
    pages[who] = await open(browser, who, roomUrl(ws.workspace_id, sid, at))
    await join(pages[who], name)
    await expect(pages[who].getByTestId('aiws-session-audience')).toBeVisible({ timeout: 30_000 })
  }
  // present: bob and carol; absent: zed; online but not listed: the Limited account
  await expect(presenter.getByTestId('aiws-audience-present')).toHaveAttribute('data-count', '2', { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-audience-absent')).toHaveAttribute('data-count', '1')
  await expect(presenter.getByTestId('aiws-audience-unlisted')).toHaveAttribute('data-count', '1')
  // the audience never reads who is here (the feed is the presenter's)
  await expect(pages['tok-bob'].getByTestId('aiws-audience-attendance')).toContainText('只有主讲人能看到谁在场')
  // a pick: one of the two listed and online is called; the other is not
  await presenter.getByTestId('aiws-choice-pick').click()
  const called = async () => {
    for (let i = 0; i < 60; i++) {
      for (const who of ['tok-bob', 'tok-ext']) if (await pages[who].getByTestId('aiws-choice-called').count()) return who
      await presenter.waitForTimeout(250)
    }
    throw new Error('nobody was called')
  }
  const first = await called()
  const other = first === 'tok-bob' ? 'tok-ext' : 'tok-bob'
  await expect(pages[other].getByTestId('aiws-choice-called')).toHaveCount(0)
  await expect(pages['tok-lim'].getByTestId('aiws-choice-called')).toHaveCount(0)
  // the first one goes away; the presenter takes the turn back, closes and picks again: the other one, never the same
  await pages[first].context().close()
  await presenter.getByTestId('aiws-choice-revoke').click()
  await presenter.getByTestId('aiws-choice-close').click()
  await presenter.getByTestId('aiws-choice-pick').click()
  await expect(pages[other].getByTestId('aiws-choice-called')).toBeVisible({ timeout: 15_000 })
  await pages[other].getByTestId('aiws-choice-option-2').click()
  await pages[other].getByTestId('aiws-choice-submit').click()
  await expect(presenter.getByTestId('aiws-choice-count-2')).toHaveText('1', { timeout: 15_000 })
  // with nobody left in the pool, a third pick says so instead of repeating
  await presenter.getByTestId('aiws-choice-close').click()
  await presenter.getByTestId('aiws-choice-pick').click()
  await expect(presenter.getByTestId('aiws-choice-problem')).toBeVisible()
  // the picks are on the time line with their seeds: the replay reads them, it never draws again
  const events = await api.rpc(ALICE, 'session.events', { session_id: sid, after: 0, limit: 2000 })
  expect(events.ok).toBe(true)
  const run = created.session.workspace_id as string
  const tasks = (await api.table(ALICE, run, { source_id: choice.content.payload.bindings.tasks.entity_id, limit: 100 })).rows as Json[]
  expect(tasks.filter((r) => r.values.mode === 'assigned')).toHaveLength(2)
  for (const p of [presenter, pages['tok-ext'], pages['tok-bob'], pages['tok-lim']]) await p.context().close().catch(() => undefined)
})

test('S-03 the presenter\'s voice through the host, recorded on the time line (P4-15 voice part)', async ({ api, playwright }) => {
  test.setTimeout(240_000)
  const media = await playwright.chromium.launch({ args: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream', '--autoplay-policy=no-user-gesture-required'] })
  const ws = await courseware(api, `voice ${Date.now()}`)
  const created = await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro' })
  const sid = created.session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const presenter = await open(media, ALICE, roomUrl(ws.workspace_id, sid))
  await presenter.context().grantPermissions(['microphone'])
  await expect(presenter.getByTestId('aiws-session-start')).toBeVisible({ timeout: 30_000 })
  await expect(presenter.getByTestId('aiws-session-voice-unavailable')).toHaveCount(0)
  await presenter.getByTestId('aiws-session-start').click()
  await presenter.getByTestId('aiws-session-voice').click()
  await expect(presenter.getByTestId('aiws-session-voice')).toHaveAttribute('aria-pressed', 'true', { timeout: 15_000 })
  const bob = await open(media, BOB, roomUrl(ws.workspace_id, sid, at))
  await join(bob, '小明')
  await expect(bob.getByTestId('aiws-session-listen')).toBeVisible({ timeout: 20_000 })
  // a few seconds of voice, then the presenter stops: the segments name their place on the time line
  await presenter.waitForTimeout(3500)
  await presenter.getByTestId('aiws-session-voice').click()
  let segments: Json[] = []
  for (let i = 0; i < 40 && segments.length < 2; i++) {
    await presenter.waitForTimeout(250)
    const events = await api.rpc(ALICE, 'session.events', { session_id: sid, after: 0, limit: 2000 })
    segments = (events.events as Json[]).filter((e) => e.type === 'voice.segment')
  }
  expect(segments.length).toBeGreaterThanOrEqual(2)
  expect(segments.every((s) => s.data.media_type === 'audio/ogg' && s.data.t_rel_end > s.data.t_rel_start)).toBe(true)
  await media.close()
})

test('S-04 a public session and its replay run no extension (扩展控件 M6, Q33): the HTML control shows its snapshot, the composite lays out', async ({ api, browser }) => {
  test.setTimeout(180_000)
  const ws = await courseware(api, `session-ext ${Date.now()}`)
  const card = await api.build(ALICE, ws.workspace_id, 'hello-card')
  const board = await api.build(ALICE, ws.workspace_id, 'hello-board')
  const html = (id: string, { payload, ...where }: Json) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', ...where,
    payload: { view: { type: 'html' }, def_ref: { entity_id: card.def_entity_id }, bindings: { task: { entity_id: 'ext-task' } }, ...(payload ?? {}) } })
  const blocks = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'ext-task', type_id: 'buckyos.record', parent_id: 'data', order_key: 'zt', name: 'task',
      payload: { schema: { properties: [{ key: 'title', name: 'title', type: 'text' }, { key: 'status', name: 'status', type: 'text' }] }, props: { title: 'Ship it', status: 'open' } } },
    html('hcard', { parent_id: 's-launch', order_key: 'zzc', placement: { x: 300, y: 80, w: 240, h: 120 }, payload: { presentation: { live: true } } }),
    { op: 'entity.create', entity_id: 'hboard', type_id: 'buckyos.container', parent_id: 's-launch', order_key: 'zzb', placement: { x: 300, y: 300, w: 'auto', h: 'auto' },
      payload: { kind: 'composite', def_ref: { entity_id: board.def_entity_id }, on: { card_done: { kind: 'notify', text: 'done' } } } },
    html('hb-card', { parent_id: 'hboard', order_key: 'a', placement: { x: 'auto', y: 'auto', w: 240, h: 120 }, payload: { slot: 'cards' } }),
  ], 'session-ext/blocks')
  expect(blocks.status, JSON.stringify(blocks)).toBe('accepted')
  const created = await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '扩展' })
  const sid = created.session.session_id as string
  const presenter = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  await expect(presenter.getByTestId('aiws-session-start')).toBeVisible({ timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(presenter.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'live')
  const check = async (page: Page) => {
    await expect(page.getByTestId('aiws-html-static-hcard')).toBeVisible({ timeout: 30_000 })
    await expect(page.getByTestId('aiws-html-start-hcard')).toHaveCount(0)
    await expect(page.getByTestId('aiws-composite-chrome-hboard')).toBeVisible()
    const outer = (await page.getByTestId('aiws-composite-chrome-hboard').boundingBox())!
    const inner = (await page.getByTestId('aiws-html-static-hb-card').boundingBox())!
    expect(inner.x >= outer.x && inner.y >= outer.y && inner.x + inner.width <= outer.x + outer.width + 1 && inner.y + inner.height <= outer.y + outer.height + 1).toBe(true)
    await page.getByTestId('aiws-html-static-hcard').click({ force: true })
    await expect(page.locator('.aiws-html-frame')).toHaveCount(0)
  }
  await check(presenter)
  await presenter.getByTestId('aiws-session-end').click()
  await presenter.getByTestId('aiws-session-end-confirm-ok').click()
  await expect(presenter.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  await expect(presenter.getByTestId('aiws-session-timeline')).toBeVisible({ timeout: 30_000 })
  await presenter.getByTestId('aiws-session-replay-scrub').fill('0')
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's1', { timeout: 15_000 })
  await check(presenter)
  await presenter.context().close()
})

const UI_SHOTS = 'test-results/aiworkspace-presentation-ui'

async function overflow(page: Page): Promise<number> {
  return page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
}

/** The step on stage with its fade finished, for a screenshot. */
async function settled(page: Page, stepId: string) {
  await expect.poll(() => page.evaluate((id) => {
    const t = window.__aiwsTestHooks?.stage?.transitions.at(-1)
    const veil = document.querySelector('[data-testid="aiws-session-stage"] [data-testid="aiws-stage-veil"]')
    return !!t && t.step === id && t.arrivedAt !== null && !!veil && getComputedStyle(veil).opacity === '0'
  }, stepId), { timeout: 10_000 }).toBe(true)
}

test('S-05 the new stage (演示 UI 改版 D5, E1–E3, H2, I1): five kinds of link, one revoked; notes and keys; the audience leaves; chapters; small screens', async ({ api, browser }) => {
  test.setTimeout(240_000)
  const ws = await courseware(api, `session ui ${Date.now()}`)
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第二讲' })).session.session_id as string
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } })
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: workspaceOrigin(ws.workspace_id) })
  const presenter = await context.newPage()
  await asUser(presenter, ALICE)
  await presenter.goto(roomUrl(ws.workspace_id, sid))
  const room = presenter.getByTestId('aiws-session-presenter')
  await expect(room).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })

  // the links: every kind on its own, the prompter's with a reminder; a copy says so; the link keeps the token in the hash
  await presenter.getByTestId('aiws-session-open-links').click()
  const panel = presenter.getByTestId('aiws-session-links-panel')
  for (const kind of ['at', 'speaker', 'dt', 'dt-voice', 'pt']) {
    const before = await panel.locator('li[data-testid^="aiws-session-invite-"]').count()
    await panel.getByTestId(`aiws-session-new-${kind}`).click()
    await expect(panel.locator('li[data-testid^="aiws-session-invite-"]')).toHaveCount(before + 1)
  }
  await expect(panel.getByTestId('aiws-session-invite-pt').locator('.aiws-session-trust')).toBeVisible()
  await expect(panel.getByTestId('aiws-session-invite-at').filter({ hasText: '可发言' })).toHaveCount(1)
  const audienceRow = panel.getByTestId('aiws-session-invite-at').filter({ hasNotText: '可发言' })
  await audienceRow.getByTestId('aiws-session-invite-copy').click()
  await expect(audienceRow.locator('.aiws-session-copied')).toBeVisible()
  const copied = await presenter.evaluate(() => navigator.clipboard.readText())
  expect(copied).toBe(await audienceRow.getAttribute('data-link'))
  const url = new URL(copied)
  expect(url.searchParams.get('session')).toBe(sid)
  expect(url.search).not.toContain('k=')
  expect(url.hash).toMatch(/^#k=at_/)
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-links-1440.png`, mask: [panel.locator('.aiws-session-invites')] })
  // one revoked: gone from the list, refused at the door; the others stay
  const remote = panel.getByTestId('aiws-session-invite-dt').filter({ hasText: '带语音' })
  const revokedLink = (await remote.getAttribute('data-link'))!
  await remote.getByTestId('aiws-session-invite-revoke').click()
  await expect(panel.locator('li[data-testid^="aiws-session-invite-"]')).toHaveCount(4)
  await expect(panel.getByTestId('aiws-session-invite-dt')).toHaveCount(1)
  await presenter.keyboard.press('Escape')
  await expect(panel).toHaveCount(0)
  const gone = await open(browser, null, revokedLink)
  await expect(gone.getByTestId('aiws-session-failed')).toBeVisible({ timeout: 30_000 })
  await gone.context().close()

  // the audience waits; the presenter starts and reads the notes of the step with the next one under them
  const bob = await open(browser, BOB, copied)
  await join(bob, '小明')
  await expect(bob.getByTestId('aiws-session-audience')).toBeVisible({ timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(room).toHaveAttribute('data-state', 'live')
  await expect(presenter.getByTestId('aiws-session-notes')).toHaveAttribute('aria-selected', 'true')
  await expect(presenter.getByTestId('aiws-session-notes-body')).toContainText('开场：介绍我们是谁')
  await expect(presenter.getByTestId('aiws-session-next-step')).toHaveAttribute('data-step', 's2')
  const size = () => presenter.getByTestId('aiws-session-notes-body').evaluate((el) => getComputedStyle(el).fontSize)
  const small = await size()
  await presenter.getByTestId('aiws-session-notes-larger').click()
  expect(await size()).not.toBe(small)
  const larger = await size()
  expect(await bob.content()).not.toContain('开场：介绍我们是谁')
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-live-1440.png` })
  await bob.screenshot({ path: `${UI_SHOTS}/audience-live-1280.png` })
  // two hands up while the presenter reads: both within reach on the notes tab, answered there
  expect((await api.rpc('tok-foot', 'session.join', { session_id: sid, link: url.hash.slice(3), name: '小红' })).ok).toBe(true)
  for (const who of [BOB, 'tok-foot']) expect((await api.rpc(who, 'session.voice', { session_id: sid, op: 'request', on: true })).ok).toBe(true)
  const hands = presenter.getByTestId('aiws-session-hands')
  await expect(hands).toHaveAttribute('data-count', '2', { timeout: 15_000 })
  await hands.getByTestId('aiws-session-hands-more').click()
  await expect(hands.getByTestId('aiws-session-hand')).toHaveCount(2)
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-hands-1440.png` })
  await hands.getByTestId('aiws-session-hand').first().getByTestId('aiws-session-hand-refuse').click()
  await expect(hands).toHaveAttribute('data-count', '1', { timeout: 15_000 })
  await hands.getByTestId('aiws-session-hand-allow').click()
  await expect(hands).toHaveCount(0, { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-session-notes')).toHaveAttribute('aria-selected', 'true')
  await expect(presenter.getByTestId('aiws-session-notes-body')).toContainText('开场：介绍我们是谁')
  // a question on the page: the audience answers from its own bar
  await presenter.getByTestId('aiws-choice-ask').click()
  await expect(bob.getByTestId('aiws-choice-option-1')).toBeEnabled({ timeout: 15_000 })
  await bob.screenshot({ path: `${UI_SHOTS}/audience-choice-1280.png` })
  // a comment: blanks alone send nothing; Enter sends it trimmed
  await bob.getByTestId('aiws-session-danmaku-input').fill('   ')
  await expect(bob.getByTestId('aiws-session-danmaku-send')).toBeDisabled()
  await bob.getByTestId('aiws-session-danmaku-input').fill('  讲得好  ')
  await bob.getByTestId('aiws-session-danmaku-input').press('Enter')
  await expect(bob.getByTestId('aiws-session-danmaku-input')).toHaveValue('', { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-session-danmaku').filter({ hasText: '讲得好' })).toBeVisible({ timeout: 15_000 })
  // the keys: the next step, back, and Esc never ends the class
  await presenter.keyboard.press('ArrowRight')
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(bob.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-session-notes-body')).toContainText('讲痛点')
  expect(await size()).toBe(larger)
  await presenter.keyboard.press('PageUp')
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's1', { timeout: 15_000 })
  await presenter.keyboard.press('Escape')
  await presenter.keyboard.press('Escape')
  await expect(room).toHaveAttribute('data-state', 'live')
  await expect(presenter.getByTestId('aiws-session-end-confirm')).toHaveCount(0)
  await presenter.keyboard.press('End')
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's5', { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-session-next')).toBeDisabled()
  await presenter.keyboard.press('Home')
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's1', { timeout: 15_000 })
  await presenter.setViewportSize({ width: 1280, height: 720 })
  await settled(presenter, 's1')
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-live-1280.png` })
  const watching = bob.viewportSize()!
  for (const [width, height] of [[1440, 900], [1280, 720]]) {
    await bob.setViewportSize({ width, height })
    await settled(bob, 's1')
    expect(await overflow(bob)).toBeLessThanOrEqual(0)
    await bob.screenshot({ path: `${UI_SHOTS}/audience-live-${width}x${height}.png` })
  }
  await bob.setViewportSize(watching)

  // a phone in the audience: the panel under the stage, nothing wider than the screen, the way out still there
  const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
  const carol = await phone.newPage()
  await asUser(carol, { guest: true })
  await carol.goto(copied)
  await join(carol, '访客乙')
  await expect(carol.getByTestId('aiws-session-audience')).toHaveAttribute('data-stacked', 'true', { timeout: 30_000 })
  await expect(carol.getByTestId('aiws-session-leave')).toBeVisible()
  expect(await overflow(carol)).toBeLessThanOrEqual(0)
  await carol.screenshot({ path: `${UI_SHOTS}/audience-phone-390.png` })
  await carol.setViewportSize({ width: 844, height: 390 })
  await expect(carol.getByTestId('aiws-session-leave')).toBeVisible()
  expect(await overflow(carol)).toBeLessThanOrEqual(0)
  await carol.screenshot({ path: `${UI_SHOTS}/audience-phone-landscape.png` })
  await carol.setViewportSize({ width: 320, height: 640 })
  await expect(carol.getByTestId('aiws-session-leave')).toBeVisible()
  expect(await overflow(carol)).toBeLessThanOrEqual(0)
  await carol.screenshot({ path: `${UI_SHOTS}/audience-320.png` })
  await presenter.setViewportSize({ width: 390, height: 844 })
  await expect(room).toHaveAttribute('data-stacked', 'true')
  expect(await overflow(presenter)).toBeLessThanOrEqual(0)
  await expect(presenter.getByTestId('aiws-session-next')).toBeVisible()
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-phone-390.png` })
  await presenter.setViewportSize({ width: 320, height: 640 })
  expect(await overflow(presenter)).toBeLessThanOrEqual(0)
  await expect(presenter.getByTestId('aiws-session-next')).toBeVisible()
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-320.png` })
  await presenter.setViewportSize({ width: 844, height: 390 })
  expect(await overflow(presenter)).toBeLessThanOrEqual(0)
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-phone-landscape.png` })
  await presenter.setViewportSize({ width: 1440, height: 900 })
  // leaving only disconnects this page: the room goes on
  await carol.getByTestId('aiws-session-leave').click()
  await expect(carol.getByTestId('aiws-session-left')).toBeVisible()
  await expect(room).toHaveAttribute('data-state', 'live')
  await phone.close()

  // the chapters of the replay: one per step shown, a click goes there
  await presenter.keyboard.press('ArrowRight')
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await presenter.getByTestId('aiws-session-end').click()
  await expect(presenter.getByTestId('aiws-session-end-confirm')).toContainText('所有人')
  await presenter.getByTestId('aiws-session-end-confirm-ok').click()
  await expect(presenter.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  await expect(presenter.getByTestId('aiws-session-replay-expiry')).toBeVisible({ timeout: 30_000 })
  const chapters = presenter.getByTestId('aiws-session-chapters').getByTestId('aiws-session-chapter')
  await expect(chapters).toHaveCount(6, { timeout: 15_000 })
  await chapters.nth(3).click()
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's5', { timeout: 15_000 })
  await expect(chapters.nth(3)).toHaveAttribute('aria-current', 'step')
  await chapters.nth(2).click()
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's1', { timeout: 15_000 })
  await expect(chapters.nth(2)).toHaveAttribute('aria-current', 'step')
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-replay-1440.png` })
  // after the class: a comment at this moment of the replay and a rating, once
  await expect(bob.getByTestId('aiws-session-timeline')).toBeVisible({ timeout: 30_000 })
  const posts = bob.getByTestId('aiws-session-posts')
  await posts.getByTestId('aiws-session-post-input').fill('  第二页讲得清楚  ')
  await posts.getByRole('checkbox').check()
  await posts.getByTestId('aiws-session-post-send').click()
  await expect(posts.getByTestId('aiws-session-post-moment')).toContainText('第二页讲得清楚', { timeout: 15_000 })
  await expect(posts.getByTestId('aiws-session-post-input')).toHaveValue('')
  await posts.getByTestId('aiws-session-rate-4').click()
  await expect(posts.getByTestId('aiws-session-post-rating')).toHaveCount(1, { timeout: 15_000 })
  await expect(posts.getByTestId('aiws-session-rate-1')).toHaveCount(0)
  await bob.screenshot({ path: `${UI_SHOTS}/audience-replay-1280.png` })
  await context.close()
  await bob.context().close()
})

test('S-06 two terminals of the presenter, the audience browsing on its own, the prompter link (演示 UI 改版 A3, E4, E6)', async ({ api, browser }) => {
  test.setTimeout(180_000)
  const ws = await courseware(api, `session takeover ${Date.now()}`)
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第三讲' })).session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const pt = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'pt' })).invite.token as string
  const first = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  await expect(first.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await first.getByTestId('aiws-session-start').click()
  await expect(first.getByTestId('aiws-session-presenter')).toHaveAttribute('data-controls', 'true')
  // the same presenter on a second terminal watches until it takes over; then the first one stops driving
  const second = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  await expect(second.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'live', { timeout: 30_000 })
  await expect(second.getByTestId('aiws-session-presenter')).not.toHaveAttribute('data-controls', 'true')
  await expect(second.getByTestId('aiws-session-next')).toBeDisabled()
  await second.getByTestId('aiws-session-takeover').click()
  await expect(second.getByTestId('aiws-session-presenter')).toHaveAttribute('data-controls', 'true', { timeout: 15_000 })
  await expect(first.getByTestId('aiws-session-presenter')).not.toHaveAttribute('data-controls', 'true', { timeout: 15_000 })
  await expect(first.getByTestId('aiws-session-next')).toBeDisabled()
  await first.keyboard.press('ArrowRight')
  await second.keyboard.press('ArrowRight')
  await expect(second.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(first.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await first.waitForTimeout(500)
  await expect(second.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2')

  // the audience zooms on its own and comes back to the presenter's view in one click
  const bob = await open(browser, BOB, roomUrl(ws.workspace_id, sid, at))
  await join(bob, '小明')
  const audience = bob.getByTestId('aiws-session-audience')
  await expect(audience).toHaveAttribute('data-following', 'true', { timeout: 30_000 })
  const box = (await bob.getByTestId('aiws-session-stage').boundingBox())!
  await bob.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await bob.mouse.wheel(0, -400)
  await expect(audience).toHaveAttribute('data-following', 'false')
  await second.keyboard.press('ArrowRight')
  await expect(second.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's3', { timeout: 15_000 })
  await bob.getByTestId('aiws-session-follow').click()
  await expect(audience).toHaveAttribute('data-following', 'true')
  await expect(bob.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's3', { timeout: 15_000 })

  // the prompter link: the private notes and a remote, nothing of the owner's
  const prompter = await open(browser, null, roomUrl(ws.workspace_id, sid, pt))
  await expect(prompter.getByTestId('aiws-session-prompter')).toBeVisible({ timeout: 30_000 })
  await expect(prompter.getByTestId('aiws-prompter-notes')).toContainText('演示参数区')
  await prompter.getByTestId('aiws-prompter-prev').click()
  await expect(second.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(prompter.getByTestId('aiws-prompter-notes')).toContainText('讲痛点')
  await expect(prompter.getByTestId('aiws-session-links')).toHaveCount(0)
  await expect(prompter.getByTestId('aiws-session-end')).toHaveCount(0)
  expect(await bob.content()).not.toContain('讲痛点')
  for (const p of [first, second, bob, prompter]) await p.context().close()
})

test('S-07 the owner is not the presenter (演示 UI 改版 A3): the owner invites, reads the notes, ends and saves; only the presenter starts, drives and takes over; a refused command changes nothing', async ({ api, browser }) => {
  test.setTimeout(180_000)
  const ws = await courseware(api, `session owner ${Date.now()}`)
  const created = await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第四讲', presenter: 'bob' })
  expect(created.ok, JSON.stringify(created)).toBe(true)
  const sid = created.session.session_id as string

  // the owner's room before the start: no start, a word of waiting; the invitations are the owner's to make
  const owner = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  const ownerRoom = owner.getByTestId('aiws-session-presenter')
  await expect(ownerRoom).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await expect(owner.getByTestId('aiws-session-prestart')).toContainText('等待主讲人开始')
  await expect(owner.getByTestId('aiws-session-start')).toHaveCount(0)
  await owner.getByTestId('aiws-session-open-links').click()
  await owner.getByTestId('aiws-session-new-at').click()
  await expect(owner.getByTestId('aiws-session-invite-at')).toHaveCount(1, { timeout: 15_000 })
  await owner.keyboard.press('Escape')
  await expect(owner.getByTestId('aiws-session-links-panel')).toHaveCount(0)

  // the presenter starts and drives
  const presenter = await open(browser, BOB, roomUrl(ws.workspace_id, sid))
  const presenterRoom = presenter.getByTestId('aiws-session-presenter')
  await expect(presenterRoom).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(presenterRoom).toHaveAttribute('data-controls', 'true', { timeout: 15_000 })
  await expect(ownerRoom).toHaveAttribute('data-state', 'live', { timeout: 15_000 })

  // the owner neither drives nor takes over: no control, no keys; a command of its own is refused and changes nothing
  await expect(ownerRoom).not.toHaveAttribute('data-controls', 'true')
  await expect(owner.getByTestId('aiws-session-takeover')).toHaveCount(0)
  await expect(owner.getByTestId('aiws-session-next')).toBeDisabled()
  await expect(owner.getByTestId('aiws-session-pen')).toBeDisabled()
  await owner.getByTestId('aiws-session-stage').click()
  await owner.keyboard.press('ArrowRight')
  await owner.waitForTimeout(800)
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's1')
  const refused = await api.rpc(ALICE, 'session.command', { session_id: sid, command: { command_id: `owner-${Date.now()}`, kind: 'next' } })
  expect(refused.ok, JSON.stringify(refused)).not.toBe(true)
  expect(refused.error?.code).toBeTruthy()
  await expect(presenter.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's1')
  // the owner reviews: the private notes are there for the owner as for the presenter
  await expect(owner.getByTestId('aiws-session-notes-body')).toContainText('开场：介绍我们是谁', { timeout: 15_000 })
  await presenter.keyboard.press('ArrowRight')
  await expect(owner.getByTestId('aiws-session-stage')).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(owner.getByTestId('aiws-session-notes-body')).toContainText('讲痛点')

  // the owner ends the class for everyone (after the question)
  await owner.getByTestId('aiws-session-end').click()
  await expect(owner.getByTestId('aiws-session-end-confirm')).toContainText('所有人')
  await owner.getByTestId('aiws-session-end-confirm-ok').click()
  await expect(owner.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  await expect(presenter.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  // presenting gave no say over the archive: the presenter neither saves nor deletes, the owner does
  await expect(presenter.getByTestId('aiws-session-timeline')).toBeVisible({ timeout: 30_000 })
  await expect(presenter.getByTestId('aiws-session-save')).toHaveCount(0)
  await expect(presenter.getByTestId('aiws-session-delete')).toHaveCount(0)
  const presenterSave = await api.rpc(BOB, 'session.save', { session_id: sid })
  expect(presenterSave.ok, JSON.stringify(presenterSave)).not.toBe(true)
  await owner.getByTestId('aiws-session-save').click()
  await expect(owner.getByTestId('aiws-session-replay-state')).toHaveText(/已保存/, { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-session-replay-state')).toHaveText(/已保存/, { timeout: 30_000 })
  for (const p of [owner, presenter]) await p.context().close()
})

/** A room page whose session socket goes through the test: `cutAfter(method)` closes it on this side right after the
 * next call of `method` went out (the service gets the call, the page never hears back); `refuse` keeps new sockets from
 * opening at all. */
async function openThrough(browser: Browser, who: string | { guest: true }, url: string, refuse = false) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } })
  const page = await context.newPage()
  await asUser(page, who)
  const route = { cut: null as string | null, refuse, silent: false, held: [] as (() => void)[], opened: 0, sockets: [] as WebSocketRoute[] }
  await page.routeWebSocket(/\/session\/ws$/, (ws) => {
    if (route.refuse) { void ws.close({ code: 4001, reason: 'refused by the test' }); return }
    route.opened += 1
    route.sockets.push(ws)
    const server = ws.connectToServer()
    ws.onMessage((message) => {
      // gone quiet (a hung gateway): nothing passes either way and nothing closes until it wakes up
      if (route.silent) { route.held.push(() => server.send(message)); return }
      server.send(message)
      if (route.cut && typeof message === 'string' && message.includes(`"method":"${route.cut}"`)) {
        route.cut = null
        void ws.close({ code: 4000, reason: 'cut by the test' })
        setTimeout(() => { void server.close() }, 300)
      }
    })
    server.onMessage((message) => { if (route.silent) route.held.push(() => ws.send(message)); else ws.send(message) })
    server.onClose((code, reason) => { if (route.silent) route.held.push(() => void ws.close({ code, reason })); else void ws.close({ code, reason }) })
  })
  await page.goto(url)
  const wake = () => {
    route.silent = false
    for (const send of route.held.splice(0)) { try { send() } catch { /* the socket was given up meanwhile */ } }
  }
  return { page, route, wake, cutAll: () => { for (const ws of route.sockets.splice(0)) void ws.close({ code: 4000, reason: 'cut by the test' }) } }
}

/** How dark what `locator` shows is: the share of its pixels brighter than a dark grey. */
async function brightShare(page: Page, locator: Locator): Promise<number> {
  const png = await locator.screenshot()
  return page.evaluate(async (b64) => {
    const img = new Image()
    img.src = `data:image/png;base64,${b64}`
    await img.decode()
    const canvas = document.createElement('canvas')
    canvas.width = img.width
    canvas.height = img.height
    const g = canvas.getContext('2d')!
    g.drawImage(img, 0, 0)
    const d = g.getImageData(0, 0, canvas.width, canvas.height).data
    let bright = 0
    for (let i = 0; i < d.length; i += 4) if ((d[i] + d[i + 1] + d[i + 2]) / 3 > 40) bright += 1
    return bright / (d.length / 4)
  }, png.toString('base64'))
}

test('S-08 comments (演示 UI 改版 E5) and what a public screen shows (B6): anonymous, blank, too long, sent again after a cut without a double, at the same time, hidden and shown again; the picture alone; black hides everything on the display', async ({ api, browser }) => {
  test.setTimeout(240_000)
  const ws = await courseware(api, `session said ${Date.now()}`)
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第五讲', policy: { show_names: false } })).session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const dt = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'dt' })).invite.token as string
  const presenter = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  await expect(presenter.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(presenter.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'live')
  const bob = await openThrough(browser, BOB, roomUrl(ws.workspace_id, sid, at))
  await join(bob.page, '小明')
  const foot = await open(browser, 'tok-foot', roomUrl(ws.workspace_id, sid, at))
  await join(foot, '小红')
  const wall = await open(browser, null, roomUrl(ws.workspace_id, sid, dt))
  for (const p of [bob.page, foot]) await expect(p.getByTestId('aiws-session-audience')).toHaveAttribute('data-state', 'live', { timeout: 30_000 })
  await expect(wall.getByTestId('aiws-session-display')).toHaveAttribute('data-state', 'live', { timeout: 30_000 })
  await presenter.getByTestId('aiws-session-interact').click()
  const said = presenter.getByTestId('aiws-session-said').getByTestId('aiws-session-said-item')

  // blank is not sent; longer than 200 characters is cut at 200
  const input = bob.page.getByTestId('aiws-session-danmaku-input')
  await input.fill('    ')
  await expect(bob.page.getByTestId('aiws-session-danmaku-send')).toBeDisabled()
  await input.fill('长'.repeat(250))
  expect((await input.inputValue()).length).toBe(200)
  // Enter sends; without names the presenter sees "someone", the sender sees "you"
  await input.fill('第一条')
  await input.press('Enter')
  await expect(input).toHaveValue('')
  await expect(said.filter({ hasText: '第一条' })).toHaveCount(1, { timeout: 15_000 })
  await expect(said.filter({ hasText: '第一条' })).toContainText('某人')
  await expect(said.filter({ hasText: '第一条' })).not.toContainText('小明')
  await bob.page.getByTestId('aiws-session-side').click()
  await expect(bob.page.getByTestId('aiws-session-live-log').getByTestId('aiws-session-said-item').filter({ hasText: '第一条' })).toContainText('你')
  await bob.page.getByTestId('aiws-session-side').click()

  // the socket goes away with the comment on its way: the text stays, says it was not sent, and the second try is the same comment
  bob.route.cut = 'session.react'
  await input.fill('断线时发的')
  await bob.page.getByTestId('aiws-session-danmaku-send').click()
  await expect(bob.page.getByTestId('aiws-session-problem')).toContainText('没有发出', { timeout: 15_000 })
  await expect(input).toHaveValue('断线时发的')
  await expect(bob.page.getByTestId('aiws-session-audience')).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  await bob.page.getByTestId('aiws-session-danmaku-send').click()
  await expect(input).toHaveValue('', { timeout: 15_000 })
  await expect(bob.page.getByTestId('aiws-session-problem')).toHaveCount(0)
  await expect(said.filter({ hasText: '断线时发的' })).toHaveCount(1, { timeout: 15_000 })
  await presenter.waitForTimeout(1000)
  await expect(said.filter({ hasText: '断线时发的' })).toHaveCount(1)

  // two at the same time: both arrive
  await foot.getByTestId('aiws-session-danmaku-input').fill('同时甲')
  await input.fill('同时乙')
  await Promise.all([foot.getByTestId('aiws-session-danmaku-send').click(), bob.page.getByTestId('aiws-session-danmaku-send').click()])
  await expect(said.filter({ hasText: '同时甲' })).toHaveCount(1, { timeout: 15_000 })
  await expect(said.filter({ hasText: '同时乙' })).toHaveCount(1, { timeout: 15_000 })

  // hidden on this screen only: no comments fly here, the following goes on; shown again, the next one flies
  await bob.page.getByTestId('aiws-session-pure').click()
  await foot.getByTestId('aiws-session-danmaku-input').fill('看不到的')
  await foot.getByTestId('aiws-session-danmaku-send').click()
  await expect(said.filter({ hasText: '看不到的' })).toHaveCount(1, { timeout: 15_000 })
  await expect(bob.page.getByTestId('aiws-session-danmaku').filter({ hasText: '看不到的' })).toHaveCount(0)
  await expect(bob.page.getByTestId('aiws-session-audience')).toHaveAttribute('data-following', 'true')
  await bob.page.getByTestId('aiws-session-pure').click()
  await foot.getByTestId('aiws-session-danmaku-input').fill('又看得到了')
  await foot.getByTestId('aiws-session-danmaku-send').click()
  await expect(bob.page.getByTestId('aiws-session-danmaku').filter({ hasText: '又看得到了' })).toBeVisible({ timeout: 15_000 })

  // the presenter shows the picture alone: no bars, no notes, no panel; Esc comes back with the focus where it was
  const room = presenter.getByTestId('aiws-session-presenter')
  await presenter.getByTestId('aiws-session-fullscreen').click()
  await presenter.getByTestId('aiws-session-full-picture').click()
  await expect.poll(() => presenter.evaluate(() => document.fullscreenElement?.getAttribute('data-testid') ?? null)).toBe('aiws-session-presenter')
  await expect(room).toHaveAttribute('data-chrome', 'picture')
  for (const id of ['aiws-session-notes-body', 'aiws-session-bar', 'aiws-session-end', 'aiws-session-said']) await expect(presenter.getByTestId(id), id).toBeHidden()
  await presenter.keyboard.press('Escape')
  await expect.poll(() => presenter.evaluate(() => document.fullscreenElement)).toBeNull()
  await expect(room).toHaveAttribute('data-chrome', 'full')
  await expect(room).toHaveAttribute('data-state', 'live')
  await expect(presenter.getByTestId('aiws-session-fullscreen')).toBeFocused()

  // black: nothing of the stage reaches the display, not the comments flying, not a mark, not the last picture
  const wallStage = wall.getByTestId('aiws-session-stage')
  expect(await brightShare(wall, wallStage)).toBeGreaterThan(0.2)
  await presenter.keyboard.press('b')
  await expect(wall.getByTestId('aiws-stage-black')).toBeVisible({ timeout: 15_000 })
  await foot.getByTestId('aiws-session-danmaku-input').fill('黑屏时的弹幕')
  await foot.getByTestId('aiws-session-danmaku-send').click()
  await foot.getByTestId('aiws-session-symbol-👍').click()
  const box = (await foot.getByTestId('aiws-session-stage').boundingBox())!
  await foot.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
  await expect(said.filter({ hasText: '黑屏时的弹幕' })).toHaveCount(1, { timeout: 15_000 })
  await wall.waitForTimeout(500)
  expect(await brightShare(wall, wallStage)).toBeLessThan(0.002)
  expect(await brightShare(bob.page, bob.page.getByTestId('aiws-session-stage'))).toBeLessThan(0.002)
  await expect(presenter.getByTestId('aiws-session-unblack')).toBeVisible()
  await presenter.getByTestId('aiws-session-unblack').click()
  await expect(wall.getByTestId('aiws-stage-black')).toHaveCount(0, { timeout: 15_000 })
  await expect.poll(() => brightShare(wall, wallStage)).toBeGreaterThan(0.2)
  // and never the private side of the room
  for (const p of [wall, bob.page, foot]) {
    const html = await p.content()
    expect(html).not.toContain('开场：介绍我们是谁')
    expect(html).not.toContain(dt)
  }
  for (const p of [presenter, bob.page, foot, wall]) await p.context().close()
})

test('S-09 losing the connection (演示 UI 改版 E7): the listener and the presenter come back by themselves on the confirmed step, the control and their own view kept; a connection gone quiet is noticed by the heartbeat; a step taken meanwhile runs once; a reload keeps the terminal; without a socket the long poll carries the class', async ({ api, browser }) => {
  test.setTimeout(240_000)
  const ws = await courseware(api, `session reconnect ${Date.now()}`)
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第六讲' })).session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const presenter = await openThrough(browser, ALICE, roomUrl(ws.workspace_id, sid))
  const room = presenter.page.getByTestId('aiws-session-presenter')
  const stageOf = (p: Page) => p.getByTestId('aiws-session-stage')
  await expect(room).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await presenter.page.getByTestId('aiws-session-start').click()
  await expect(room).toHaveAttribute('data-controls', 'true')
  const bob = await openThrough(browser, BOB, roomUrl(ws.workspace_id, sid, at))
  await join(bob.page, '小明')
  const audience = bob.page.getByTestId('aiws-session-audience')
  await expect(audience).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })

  // the listener's connection drops while the class moves on: it says so, comes back and catches up
  bob.route.refuse = true
  bob.cutAll()
  await expect(audience).toHaveAttribute('data-channel', 'connecting', { timeout: 10_000 })
  await expect(bob.page.getByTestId('aiws-session-connection')).toHaveText('正在重连…')
  await presenter.page.keyboard.press('ArrowRight')
  await presenter.page.keyboard.press('ArrowRight')
  await expect(stageOf(presenter.page)).toHaveAttribute('data-step', 's3', { timeout: 15_000 })
  bob.route.refuse = false
  await expect(audience).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  await expect(bob.page.getByTestId('aiws-session-connection')).toHaveCount(0)
  await expect(stageOf(bob.page)).toHaveAttribute('data-step', 's3', { timeout: 15_000 })
  await expect(audience).toHaveAttribute('data-following', 'true')
  await presenter.page.getByTestId('aiws-session-online').click()
  await expect(presenter.page.getByTestId('aiws-session-people-panel')).toContainText('小明')

  // browsing on its own, it stays on its own after a reconnection, and returns in one click
  const box = (await stageOf(bob.page).boundingBox())!
  await bob.page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await bob.page.mouse.wheel(0, -400)
  await expect(audience).toHaveAttribute('data-following', 'false')
  bob.cutAll()
  await expect(audience).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  await expect(audience).toHaveAttribute('data-following', 'false')
  await bob.page.getByTestId('aiws-session-follow').click()
  await expect(audience).toHaveAttribute('data-following', 'true')

  // a connection that goes quiet without closing (a hung gateway, a dead radio): the heartbeat notices it; awake again, the listener catches up
  bob.route.silent = true
  await expect(audience).toHaveAttribute('data-channel', 'connecting', { timeout: 40_000 })
  await expect(bob.page.getByTestId('aiws-session-connection')).toHaveText('正在重连…')
  await presenter.page.keyboard.press('b')
  await expect(presenter.page.getByTestId('aiws-session-unblack')).toBeVisible()
  bob.wake()
  await expect(audience).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  await expect(bob.page.getByTestId('aiws-stage-black')).toBeVisible({ timeout: 15_000 })
  await expect(stageOf(bob.page)).toHaveAttribute('data-step', 's3')
  await presenter.page.getByTestId('aiws-session-unblack').click()
  await expect(bob.page.getByTestId('aiws-stage-black')).toHaveCount(0, { timeout: 15_000 })

  // the presenter's connection drops: a step taken meanwhile goes through the service once; back, it still controls
  presenter.route.refuse = true
  presenter.cutAll()
  await expect(room).toHaveAttribute('data-channel', 'connecting', { timeout: 10_000 })
  await presenter.page.keyboard.press('ArrowRight')
  await expect(stageOf(bob.page)).toHaveAttribute('data-step', 's4', { timeout: 15_000 })
  presenter.route.refuse = false
  await expect(room).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  await expect(room).toHaveAttribute('data-controls', 'true')
  await expect(stageOf(presenter.page)).toHaveAttribute('data-step', 's4')
  await bob.page.waitForTimeout(1500)
  await expect(stageOf(bob.page)).toHaveAttribute('data-step', 's4')

  // the same tab reloaded is the same terminal: it still controls, on the same step
  await presenter.page.reload()
  await expect(room).toHaveAttribute('data-controls', 'true', { timeout: 30_000 })
  await expect(stageOf(presenter.page)).toHaveAttribute('data-step', 's4')

  // a terminal whose socket never opens follows through the long poll; what it sends goes through the service
  const foot = await openThrough(browser, 'tok-foot', roomUrl(ws.workspace_id, sid, at), true)
  await join(foot.page, '小红')
  const slow = foot.page.getByTestId('aiws-session-audience')
  await expect(slow).toHaveAttribute('data-channel', 'polling', { timeout: 30_000 })
  await expect(foot.page.getByTestId('aiws-session-connection')).toHaveText('连接较慢')
  await expect(stageOf(foot.page)).toHaveAttribute('data-step', 's4', { timeout: 15_000 })
  await presenter.page.keyboard.press('ArrowRight')
  await expect(stageOf(foot.page)).toHaveAttribute('data-step', 's5', { timeout: 30_000 })
  await foot.page.getByTestId('aiws-session-danmaku-input').fill('从轮询发的')
  await foot.page.getByTestId('aiws-session-danmaku-send').click()
  await expect(foot.page.getByTestId('aiws-session-danmaku-input')).toHaveValue('', { timeout: 15_000 })
  await presenter.page.getByTestId('aiws-session-interact').click()
  await expect(presenter.page.getByTestId('aiws-session-said').getByTestId('aiws-session-said-item').filter({ hasText: '从轮询发的' })).toHaveCount(1, { timeout: 15_000 })
  for (const p of [presenter.page, bob.page, foot.page]) await p.context().close()
})

/** The stage box of a terminal on screen: where the page sits in its stage canvas. */
async function stageBox(page: Page): Promise<{ x: number; y: number; w: number; h: number }> {
  const canvas = page.getByTestId('aiws-session-stage').getByTestId('aiws-stage-canvas')
  const at = (await canvas.boundingBox())!
  const [x, y, w, h] = (await canvas.getByTestId('aiws-stage-mask').getAttribute('data-hole'))!.split(',').map(Number)
  return { x: at.x + x, y: at.y + y, w, h }
}

test('S-10 the pointer and the board (演示 UI 改版 F4): the pointer lands on the same place of another stage and goes with the tool; a stroke is ink of the run Workspace for every terminal, the late joiner and the replay, once even when its answer is lost; the courseware stays as it was', async ({ api, browser }) => {
  test.setTimeout(240_000)
  const ws = await courseware(api, `session board ${Date.now()}`)
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第七讲' })).session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const presenter = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  const room = presenter.getByTestId('aiws-session-presenter')
  await expect(room).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(room).toHaveAttribute('data-controls', 'true')
  const bob = await open(browser, BOB, roomUrl(ws.workspace_id, sid, at))
  await bob.setViewportSize({ width: 900, height: 700 })
  await join(bob, '小明')
  await expect(bob.getByTestId('aiws-session-audience')).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  const run = (await api.rpc(ALICE, 'session.get', { session_id: sid })).workspace_id as string

  // the pointer: where it comes to rest, on the same point of the page on a smaller stage; off the stage and with the tool off, it is gone
  await presenter.getByTestId('aiws-session-pointer').click()
  const mine = await stageBox(presenter)
  const dot = bob.getByTestId('aiws-session-stage').getByTestId('aiws-session-pointer')
  for (const [fx, fy] of [[0.3, 0.4], [0.7, 0.6]]) {
    await presenter.mouse.move(mine.x + mine.w * fx, mine.y + mine.h * fy, { steps: 4 })
    await expect.poll(async () => {
      const theirs = await stageBox(bob)
      const d = await dot.boundingBox()
      if (!d) return null
      return [Math.round(((d.x + d.width / 2 - theirs.x) / theirs.w) * 50) / 50, Math.round(((d.y + d.height / 2 - theirs.y) / theirs.h) * 50) / 50]
    }, { timeout: 10_000 }).toEqual([fx, fy])
  }
  await presenter.mouse.move(mine.x + mine.w / 2, 5)
  await expect(dot).toHaveCount(0, { timeout: 10_000 })
  await presenter.mouse.move(mine.x + mine.w / 2, mine.y + mine.h / 2, { steps: 3 })
  await expect(dot).toHaveCount(1, { timeout: 10_000 })
  await presenter.getByTestId('aiws-session-pointer').click()
  await expect(dot).toHaveCount(0, { timeout: 10_000 })
  // nor does its trail stay painted on the presenter's own stage
  const painted = await presenter.getByTestId('aiws-session-stage').getByTestId('aiws-stage-pointer').evaluate((canvas: HTMLCanvasElement) =>
    canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height).data.some((v, i) => i % 4 === 3 && v > 0))
  expect(painted).toBe(false)

  // the pen in the second colour: one stroke, written once into the run Workspace, seen by the listener
  await presenter.getByTestId('aiws-session-pen').click()
  await presenter.getByRole('radio', { name: /#2563eb/ }).click()
  const draw = async (fy: number) => {
    await presenter.mouse.move(mine.x + mine.w * 0.2, mine.y + mine.h * fy)
    await presenter.mouse.down()
    for (let i = 1; i <= 12; i++) await presenter.mouse.move(mine.x + mine.w * (0.2 + i * 0.03), mine.y + mine.h * (fy + Math.sin(i / 2) * 0.03))
    await presenter.mouse.up()
  }
  const inkOf = (page: Page) => page.getByTestId('aiws-session-stage').locator('svg.aiws-ink')
  const strokesOf = async (page: Page) => new Set(await inkOf(page).evaluateAll((els) => els.map((el) => el.getAttribute('data-stroke'))))
  await draw(0.3)
  await expect(inkOf(presenter)).not.toHaveCount(0, { timeout: 15_000 })
  await expect(inkOf(bob)).not.toHaveCount(0, { timeout: 15_000 })
  const first = await strokesOf(presenter)
  expect(first.size).toBe(1)
  expect(await strokesOf(bob)).toEqual(first)
  expect(await inkOf(bob).first().locator('path').first().getAttribute('stroke')).toBe('#2563eb')

  // the service takes the second stroke but its answer is lost, and it cannot be asked how that went: the stroke is
  // named as not saved and stays drawn; sent again with the same key, it lands once
  let lose = true
  await presenter.route('**/kapi/aiworkspace', async (route) => {
    const body = route.request().postData() ?? ''
    if (!lose || !(body.includes('"ink"') || body.includes('doc.get_submission'))) return route.continue()
    if (body.includes('"ink"')) await route.fetch().catch(() => undefined)
    await route.abort('connectionreset')
  })
  await draw(0.6)
  const problem = presenter.getByTestId('aiws-session-board-problem')
  await expect(problem).toBeVisible({ timeout: 15_000 })
  await expect(problem).toContainText('没有保存')
  lose = false
  await problem.getByTestId('aiws-session-board-retry').click()
  await expect(problem).toHaveCount(0, { timeout: 15_000 })
  await expect.poll(async () => (await strokesOf(bob)).size, { timeout: 15_000 }).toBe(2)
  await presenter.waitForTimeout(1000)
  expect((await strokesOf(presenter)).size).toBe(2)
  const outline = async (workspace: string) => ((await api.rpc(ALICE, 'doc.outline', { workspace_id: workspace })).entities as Json[])
    .filter((e) => e.ink_stroke)
  const cells = await outline(run)
  expect(new Set(cells.map((c) => c.ink_stroke))).toEqual(await strokesOf(bob))
  expect(cells.length).toBe((await inkOf(bob).count()))
  expect(await outline(ws.workspace_id)).toHaveLength(0)

  // someone joining late sees the board as it is; the replay has it
  const foot = await open(browser, 'tok-foot', roomUrl(ws.workspace_id, sid, at))
  await join(foot, '小红')
  await expect.poll(async () => (await strokesOf(foot)).size, { timeout: 30_000 }).toBe(2)
  await presenter.getByTestId('aiws-session-pen').click()
  await presenter.getByTestId('aiws-session-end').click()
  await presenter.getByTestId('aiws-session-end-confirm-ok').click()
  await expect(bob.getByTestId('aiws-session-replay')).toBeVisible({ timeout: 30_000 })
  await expect(bob.getByTestId('aiws-session-timeline')).toBeVisible({ timeout: 30_000 })
  const scrub = bob.getByTestId('aiws-session-replay-scrub')
  await scrub.fill(String(Number(await scrub.getAttribute('max'))))
  await expect.poll(async () => (await strokesOf(bob)).size, { timeout: 15_000 }).toBe(2)
  for (const p of [presenter, bob, foot]) await p.context().close()
})

/** A 16-bit mono WAV of a tone. */
function tone(seconds: number, rate = 8000): Buffer {
  const n = Math.round(seconds * rate)
  const b = Buffer.alloc(44 + n * 2)
  b.write('RIFF', 0); b.writeUInt32LE(36 + n * 2, 4); b.write('WAVEfmt ', 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22)
  b.writeUInt32LE(rate, 24); b.writeUInt32LE(rate * 2, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write('data', 36); b.writeUInt32LE(n * 2, 40)
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(Math.sin((i / rate) * 2 * Math.PI * 440) * 6000), 44 + i * 2)
  return b
}

test('S-11 a sound of the courseware (演示 UI 改版 F5): play, pause, a jump and a speed reach every follower, each playing the run Workspace\'s copy; browsing on one\'s own plays for oneself; a late joiner and a blocked autoplay catch up; the replay pauses and changes speed with its sound', async ({ api, playwright }) => {
  test.setTimeout(300_000)
  const free = await playwright.chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] })
  const ws = await courseware(api, `session media ${Date.now()}`)
  const sound = await api.uploadAsset(ALICE, ws.workspace_id, tone(90))
  expect((await api.commit(ALICE, ws, [{
    op: 'entity.create', entity_id: 'sound1', type_id: 'buckyos.asset-ref', parent_id: 's-launch-content', order_key: 'zz3', name: '提示音',
    payload: { object_id: sound.object_id, file_name: 'tone.wav', media_type: 'audio/wav' },
  }, {
    op: 'entity.create', entity_id: 'sound1-cell', type_id: 'buckyos.cell', parent_id: 's-launch', order_key: 'zz3', placement: { x: 420, y: 620, w: 420, h: 100 },
    payload: { source_ref: { entity_id: 'sound1' }, view: { type: 'asset' } },
  }], 'session-fx/sound')).status).toBe('accepted')
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第八讲' })).session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const presenter = await open(free, ALICE, roomUrl(ws.workspace_id, sid))
  const room = presenter.getByTestId('aiws-session-presenter')
  await expect(room).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  const started = Date.now()
  await expect(room).toHaveAttribute('data-controls', 'true')
  const bob = await open(free, BOB, roomUrl(ws.workspace_id, sid, at))
  await join(bob, '小明')
  const audience = bob.getByTestId('aiws-session-audience')
  await expect(audience).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  const run = (await api.rpc(ALICE, 'session.get', { session_id: sid })).workspace_id as string
  expect(run).not.toBe(ws.workspace_id)

  const player = (p: Page) => p.getByTestId('aiws-session-stage').getByTestId('aiws-session-media-sound1')
  const look = (p: Page) => player(p).evaluate((el: HTMLMediaElement) => ({ t: el.currentTime, paused: el.paused, rate: el.playbackRate, controls: el.controls, src: el.currentSrc, ready: el.readyState }))
  const drive = (fn: (el: HTMLMediaElement) => unknown) => player(presenter).evaluate(fn)
  /** How far `p` is from the presenter, in seconds (the two read one after the other). */
  const apart = async (p: Page) => { const a = await look(presenter); const b = await look(p); return Math.abs(a.t - b.t) }
  await expect.poll(async () => (await look(presenter)).ready, { timeout: 30_000 }).toBeGreaterThanOrEqual(2)
  await expect.poll(async () => (await look(bob)).ready, { timeout: 30_000 }).toBeGreaterThanOrEqual(2)
  // each terminal plays the run Workspace's copy of the sound itself: nothing of it goes through the room
  expect((await look(bob)).src).toContain('/kapi/aiworkspace/stream/')
  expect((await look(bob)).controls).toBe(false)

  // play: the follower plays along
  await drive((el) => el.play())
  const played = Date.now() - started
  await expect.poll(async () => (await look(bob)).paused, { timeout: 10_000 }).toBe(false)
  await presenter.waitForTimeout(5000)
  await expect.poll(() => apart(bob), { timeout: 10_000 }).toBeLessThan(0.45)
  // pause: it stops where the presenter stopped
  await drive((el) => el.pause())
  await expect.poll(async () => (await look(bob)).paused, { timeout: 10_000 }).toBe(true)
  await expect.poll(() => apart(bob), { timeout: 10_000 }).toBeLessThan(0.1)
  // a jump while paused, then faster
  await drive((el) => { el.currentTime = 30 })
  await expect.poll(async () => (await look(bob)).t, { timeout: 10_000 }).toBeCloseTo(30, 0)
  await drive((el) => { el.playbackRate = 1.5; return el.play() })
  await expect.poll(async () => (await look(bob)).paused, { timeout: 10_000 }).toBe(false)
  await presenter.waitForTimeout(3000)
  await expect.poll(() => apart(bob), { timeout: 10_000 }).toBeLessThan(0.45)
  const rate = (await look(bob)).rate
  expect(rate).toBeGreaterThan(1.4)
  expect(rate).toBeLessThan(1.6)

  // browsing on its own the listener has the controls, and its pause is its own; back, it plays where the presenter is
  const box = (await bob.getByTestId('aiws-session-stage').boundingBox())!
  await bob.mouse.move(box.x + box.width / 2, box.y + 40)
  await bob.mouse.wheel(0, -400)
  await expect(audience).toHaveAttribute('data-following', 'false')
  await expect.poll(async () => (await look(bob)).controls).toBe(true)
  await player(bob).evaluate((el: HTMLMediaElement) => el.pause())
  await bob.waitForTimeout(1500)
  expect((await look(bob)).paused).toBe(true)
  expect((await look(presenter)).paused).toBe(false)
  await bob.getByTestId('aiws-session-follow').click()
  await expect.poll(async () => (await look(bob)).paused, { timeout: 10_000 }).toBe(false)
  await expect.poll(() => apart(bob), { timeout: 10_000 }).toBeLessThan(0.45)

  // someone joining now starts where the sound is
  const foot = await open(free, 'tok-foot', roomUrl(ws.workspace_id, sid, at))
  await join(foot, '小红')
  await expect.poll(async () => (await look(foot)).paused, { timeout: 30_000 }).toBe(false)
  await expect.poll(() => apart(foot), { timeout: 10_000 }).toBeLessThan(0.45)
  // a public display opens without anyone touching it; where autoplay needs a gesture it asks for a tap (headless Chromium
  // plays without one whatever its flags: the page plays the policy — no sound before the first gesture)
  const dt = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'dt' })).invite.token as string
  const wall = await (await free.newContext({ viewport: { width: 1280, height: 800 } })).newPage()
  await wall.addInitScript(() => {
    window.localStorage.setItem('buckyos.prototype.locale.v1', 'zh-CN')
    let touched = false
    for (const kind of ['pointerdown', 'keydown']) window.addEventListener(kind, (event) => { if (event.isTrusted) touched = true }, true)
    const play = HTMLMediaElement.prototype.play
    HTMLMediaElement.prototype.play = function () { return touched ? play.call(this) : Promise.reject(new DOMException('autoplay', 'NotAllowedError')) }
  })
  await wall.goto(roomUrl(ws.workspace_id, sid, dt))
  const unblock = wall.getByTestId('aiws-session-media-unblock')
  await expect(unblock).toBeVisible({ timeout: 30_000 })
  await unblock.click()
  await expect(unblock).toHaveCount(0)
  await expect.poll(async () => (await look(wall)).paused, { timeout: 10_000 }).toBe(false)
  await expect.poll(() => apart(wall), { timeout: 10_000 }).toBeLessThan(0.45)
  await drive((el) => el.pause())
  await expect.poll(async () => (await look(wall)).paused, { timeout: 10_000 }).toBe(true)

  // the replay: inside the first playing, at twice the speed, the sound plays at twice its rate without jumping; paused, it stops
  await presenter.getByTestId('aiws-session-end').click()
  await presenter.getByTestId('aiws-session-end-confirm-ok').click()
  await expect(bob.getByTestId('aiws-session-timeline')).toBeVisible({ timeout: 30_000 })
  await bob.getByTestId('aiws-session-replay-speed').selectOption('2')
  await bob.getByTestId('aiws-session-replay-scrub').fill(String(played + 500))
  await expect.poll(async () => (await look(bob)).ready, { timeout: 30_000 }).toBeGreaterThanOrEqual(2)
  await player(bob).evaluate((el: HTMLMediaElement & { jumps?: number }) => { el.jumps = 0; el.addEventListener('seeking', () => { el.jumps! += 1 }) })
  await bob.getByTestId('aiws-session-replay-play').click()
  await expect.poll(async () => (await look(bob)).paused, { timeout: 10_000 }).toBe(false)
  await bob.waitForTimeout(1500)
  const fast = await look(bob)
  expect(fast.rate).toBeGreaterThan(1.85)
  expect(fast.rate).toBeLessThan(2.15)
  expect(await player(bob).evaluate((el: HTMLMediaElement & { jumps?: number }) => el.jumps)).toBeLessThanOrEqual(1)
  await bob.getByTestId('aiws-session-replay-play').click()
  await expect.poll(async () => (await look(bob)).paused, { timeout: 10_000 }).toBe(true)
  const stopped = (await look(bob)).t
  await bob.waitForTimeout(1500)
  expect((await look(bob)).paused).toBe(true)
  expect(Math.abs((await look(bob)).t - stopped)).toBeLessThan(0.05)
  await free.close()
})

test('S-12 keys and focus in a public session (演示 UI 改版 I1): a held key turns once, an IME or a modifier leaves the stage, a tabbed control takes its own key, layers give the focus back, a box or a field keeps its keys, Esc never ends the class', async ({ api, browser }) => {
  test.setTimeout(180_000)
  const ws = await courseware(api, `session keys ${Date.now()}`)
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title: '第九讲' })).session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const presenter = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  const room = presenter.getByTestId('aiws-session-presenter')
  const stage = presenter.getByTestId('aiws-session-stage')
  await expect(room).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(room).toHaveAttribute('data-controls', 'true')
  const bob = await open(browser, BOB, roomUrl(ws.workspace_id, sid, at))
  await join(bob, '小明')
  const audience = bob.getByTestId('aiws-session-audience')
  const bobStage = bob.getByTestId('aiws-session-stage')
  await expect(audience).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })

  // held, the key turns one step; with a modifier or while an IME composes, none
  await presenter.keyboard.down('ArrowRight')
  await presenter.keyboard.down('ArrowRight')
  await presenter.keyboard.down('ArrowRight')
  await presenter.keyboard.up('ArrowRight')
  await expect(stage).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  for (const key of ['Control+ArrowRight', 'Control+End', 'Meta+ArrowRight', 'Control+b']) await presenter.keyboard.press(key)
  await presenter.evaluate(() => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', isComposing: true, bubbles: true })))
  await presenter.waitForTimeout(800)
  await expect(stage).toHaveAttribute('data-step', 's2')
  await expect(bobStage).toHaveAttribute('data-step', 's2', { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-session-unblack')).toHaveCount(0)

  // a control reached with Tab: Space presses it once, the ring shows
  const next = presenter.getByTestId('aiws-session-next')
  for (let i = 0; i < 40 && !(await next.evaluate((el) => el === document.activeElement)); i++) await presenter.keyboard.press('Tab')
  await expect(next).toBeFocused()
  await expect.poll(() => next.evaluate((el) => el.matches(':focus-visible') && / 4px$/.test(getComputedStyle(el).boxShadow))).toBe(true)
  await presenter.keyboard.press('Space')
  await expect(stage).toHaveAttribute('data-step', 's3', { timeout: 15_000 })
  await presenter.waitForTimeout(800)
  await expect(stage).toHaveAttribute('data-step', 's3')
  await expect(bobStage).toHaveAttribute('data-step', 's3', { timeout: 15_000 })

  // the invitations: opened from the keyboard, arrows stay in it, Esc closes it and the focus is back
  const links = presenter.getByTestId('aiws-session-links')
  await links.focus()
  await presenter.keyboard.press('Enter')
  await expect(presenter.getByTestId('aiws-session-links-panel')).toBeVisible()
  await presenter.keyboard.press('ArrowRight')
  await presenter.keyboard.press('End')
  await presenter.waitForTimeout(500)
  await expect(stage).toHaveAttribute('data-step', 's3')
  await presenter.keyboard.press('Escape')
  await expect(presenter.getByTestId('aiws-session-links-panel')).toHaveCount(0)
  await expect(links).toBeFocused()

  // a checkbox takes its Space: the room's right to speak changes, the page does not
  await presenter.getByTestId('aiws-session-online').click()
  const speak = presenter.getByTestId('aiws-session-room-speak')
  await expect(speak).not.toBeChecked()
  await speak.focus()
  await presenter.keyboard.press('Space')
  await expect(speak).toBeChecked({ timeout: 15_000 })
  await presenter.keyboard.press('Space')
  await expect(speak).not.toBeChecked({ timeout: 15_000 })
  await presenter.waitForTimeout(500)
  await expect(stage).toHaveAttribute('data-step', 's3')

  // ending asks; Esc takes the question back and the focus with it; Esc on the stage never ends the class
  const end = presenter.getByTestId('aiws-session-end')
  await end.focus()
  await presenter.keyboard.press('Enter')
  await expect(presenter.getByTestId('aiws-session-end-confirm')).toBeVisible()
  await presenter.keyboard.press('Escape')
  await expect(presenter.getByTestId('aiws-session-end-confirm')).toHaveCount(0)
  await expect(end).toBeFocused()
  await presenter.locator('body').evaluate(() => (document.activeElement as HTMLElement | null)?.blur())
  for (let i = 0; i < 3; i++) await presenter.keyboard.press('Escape')
  await expect(room).toHaveAttribute('data-state', 'live')
  await expect(presenter.getByTestId('aiws-session-end-confirm')).toHaveCount(0)

  // the listener: the comment field keeps its keys; Esc there does not bring the view back, outside it does
  const box = (await bobStage.boundingBox())!
  await bob.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await bob.mouse.wheel(0, -400)
  await expect(audience).toHaveAttribute('data-following', 'false')
  const say = bob.getByTestId('aiws-session-danmaku-input')
  await say.click()
  await bob.keyboard.type('b 好.')
  for (const key of ['ArrowLeft', 'Home', 'End', 'Escape']) await bob.keyboard.press(key)
  await expect(say).toHaveValue('b 好.')
  await expect(audience).toHaveAttribute('data-following', 'false')
  await presenter.waitForTimeout(300)
  await expect(stage).toHaveAttribute('data-step', 's3')
  await say.press('Enter')
  await expect(say).toHaveValue('', { timeout: 15_000 })
  await expect(presenter.getByTestId('aiws-session-said').getByTestId('aiws-session-said-item').filter({ hasText: 'b 好.' })).toHaveCount(1, { timeout: 15_000 })
  await expect(audience).toHaveAttribute('data-following', 'false')
  await bob.locator('body').evaluate(() => (document.activeElement as HTMLElement | null)?.blur())
  await bob.keyboard.press('Escape')
  await expect(audience).toHaveAttribute('data-following', 'true')
  await presenter.context().close()
  await bob.context().close()
})

/** A soft keyboard as a phone browser reports it: the visual viewport shrinks from the bottom (`__keyboard(px)`). */
async function softKeyboard(page: Page) {
  await page.addInitScript(() => {
    const vv = new EventTarget()
    let covered = 0
    Object.defineProperties(vv, {
      width: { get: () => window.innerWidth }, height: { get: () => window.innerHeight - covered },
      offsetTop: { value: 0 }, offsetLeft: { value: 0 }, pageTop: { get: () => window.scrollY }, pageLeft: { get: () => window.scrollX }, scale: { value: 1 },
    })
    Object.defineProperty(window, 'visualViewport', { value: vv, configurable: true })
    ;(window as unknown as { __keyboard: (px: number) => void }).__keyboard = (px) => { covered = px; vv.dispatchEvent(new Event('resize')) }
  })
}

async function tapSize(locator: Locator): Promise<{ w: number; h: number }> {
  const box = (await locator.boundingBox())!
  return { w: Math.round(box.width), h: Math.round(box.height) }
}

test('S-13 phones and small windows (演示 UI 改版 I1): fingers reach the options, the submit and the hand; a soft keyboard keeps the comment in sight; right to left; a page zoomed to 200%; half a screen; a long title; no fullscreen on the phone', async ({ api, browser }) => {
  test.setTimeout(240_000)
  const ws = await courseware(api, `session small ${Date.now()}`)
  const title = `第十讲：${'一个很长很长的课程标题'.repeat(18)}`
  const sid = (await api.rpc(ALICE, 'session.create', { workspace_id: ws.workspace_id, path_id: 'path-intro', title })).session.session_id as string
  const at = (await api.rpc(ALICE, 'session.invite', { session_id: sid, kind: 'at' })).invite.token as string
  const presenter = await open(browser, ALICE, roomUrl(ws.workspace_id, sid))
  const room = presenter.getByTestId('aiws-session-presenter')
  await expect(room).toHaveAttribute('data-state', 'prepared', { timeout: 30_000 })
  await presenter.getByTestId('aiws-session-start').click()
  await expect(room).toHaveAttribute('data-controls', 'true')
  expect(await overflow(presenter)).toBeLessThanOrEqual(0)

  // a phone, right to left, a browser without element fullscreen (as on an iPhone)
  const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 3 })
  const bob = await phone.newPage()
  await asUser(bob, BOB)
  await bob.addInitScript(() => {
    window.localStorage.setItem('buckyos.prototype.locale.v1', 'ar')
    Object.defineProperty(Element.prototype, 'requestFullscreen', { value: undefined, configurable: true })
    Object.defineProperty(Document.prototype, 'fullscreenEnabled', { get: () => false, configurable: true })
  })
  await softKeyboard(bob)
  await bob.goto(roomUrl(ws.workspace_id, sid, at))
  await bob.getByTestId('aiws-session-name').fill('小明')
  await bob.getByTestId('aiws-session-join').click()
  const audience = bob.getByTestId('aiws-session-audience')
  await expect(audience).toHaveAttribute('data-channel', 'open', { timeout: 30_000 })
  expect(await bob.evaluate(() => document.documentElement.dir)).toBe('rtl')
  await expect(audience).toHaveAttribute('data-stacked', 'true')
  expect(await overflow(bob)).toBeLessThanOrEqual(0)
  await bob.screenshot({ path: `${UI_SHOTS}/audience-phone-rtl.png` })
  // the comment row fits the phone, its field drawn once, inside the rounded box
  const fits = async () => {
    for (const id of ['aiws-session-danmaku-send', 'aiws-session-side']) {
      const box = (await bob.locator(`.aiws-live-row.is-compose [data-testid="${id}"]`).boundingBox())!
      expect(box.x, id).toBeGreaterThanOrEqual(0)
      expect(box.x + box.width, id).toBeLessThanOrEqual(390)
    }
    for (const box of await bob.locator('.aiws-live-row.is-tools button').evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return { id: el.getAttribute('data-testid'), x: r.x, right: r.right } }))) {
      expect(box.x, box.id ?? '').toBeGreaterThanOrEqual(0)
      expect(box.right, box.id ?? '').toBeLessThanOrEqual(390)
    }
    expect(await bob.getByTestId('aiws-session-danmaku-input').evaluate((el) => getComputedStyle(el).borderTopStyle)).toBe('none')
  }
  await fits()

  // the question opens in a sheet under the stage, where the slide would make it a few pixels tall
  const sheet = bob.getByTestId('aiws-session-answer-sheet')
  await expect(sheet).toBeHidden()
  await presenter.getByTestId('aiws-choice-ask').click()
  const option = sheet.getByTestId('aiws-choice-option-1')
  await expect(option).toBeEnabled({ timeout: 15_000 })
  await expect(sheet).toContainText('哪一项是对的')
  await expect(bob.getByTestId('aiws-session-stage').locator('[data-testid^="aiws-choice-option-"]')).toHaveCount(0)
  const sizes: Record<string, { w: number; h: number }> = {}
  sizes.option = await tapSize(option)
  await option.tap()
  await expect(option).toHaveClass(/is-on/)
  sizes.submit = await tapSize(sheet.getByTestId('aiws-choice-submit'))
  await sheet.getByTestId('aiws-choice-submit').tap()
  await expect(sheet.getByTestId('aiws-choice-submitted')).toBeVisible({ timeout: 15_000 })
  expect(await overflow(bob)).toBeLessThanOrEqual(0)
  await bob.screenshot({ path: `${UI_SHOTS}/audience-phone-answer.png` })
  await fits()
  // the sheet stays above the bar; on a shorter phone it scrolls instead of covering the comment row
  const clear = async () => {
    const box = (await sheet.boundingBox())!
    const bar = (await bob.locator('.aiws-live-bottom').boundingBox())!
    expect(box.y + box.height).toBeLessThanOrEqual(bar.y + 1)
  }
  await clear()
  await bob.setViewportSize({ width: 390, height: 664 })
  await clear()
  expect(await sheet.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true)
  expect(await overflow(bob)).toBeLessThanOrEqual(0)
  await bob.setViewportSize({ width: 390, height: 844 })
  // the voice menu stays on the screen, right to left too
  await bob.getByTestId('aiws-session-voice-menu').tap()
  const pop = (await bob.getByTestId('aiws-session-voice-pop').boundingBox())!
  expect(pop.x).toBeGreaterThanOrEqual(0)
  expect(pop.x + pop.width).toBeLessThanOrEqual(390)
  await bob.getByTestId('aiws-session-voice-menu').tap()
  // the hand and its withdrawal
  const ask = bob.getByTestId('aiws-session-voice-request')
  sizes.ask = await tapSize(ask)
  await ask.tap()
  await expect(ask).toHaveAttribute('aria-pressed', 'true')
  await ask.tap()
  await expect(ask).toHaveAttribute('aria-pressed', 'false')
  for (const [name, size] of Object.entries(sizes)) expect(Math.min(size.w, size.h), name).toBeGreaterThanOrEqual(44)

  // the soft keyboard: the bar with the comment rises above it, the stage stays
  const say = bob.getByTestId('aiws-session-danmaku-input')
  await say.tap()
  await bob.evaluate(() => (window as unknown as { __keyboard: (px: number) => void }).__keyboard(330))
  await expect(bob.locator('.aiws-live')).toHaveAttribute('data-keyboard', 'true')
  const field = (await say.boundingBox())!
  expect(field.y + field.height).toBeLessThanOrEqual(844 - 330 + 1)
  expect((await bob.getByTestId('aiws-session-stage').boundingBox())!.height).toBeGreaterThan(80)
  await bob.screenshot({ path: `${UI_SHOTS}/audience-phone-keyboard.png` })
  await say.fill('手机上说')
  await bob.getByTestId('aiws-session-danmaku-send').tap()
  await expect(say).toHaveValue('', { timeout: 15_000 })
  await bob.evaluate(() => (window as unknown as { __keyboard: (px: number) => void }).__keyboard(0))
  await expect(bob.locator('.aiws-live')).not.toHaveAttribute('data-keyboard', 'true')

  // turned sideways: the stage first, the question in one row under it
  await bob.setViewportSize({ width: 844, height: 390 })
  expect(await overflow(bob)).toBeLessThanOrEqual(0)
  expect((await bob.getByTestId('aiws-session-stage').boundingBox())!.height).toBeGreaterThan(390 * 0.4)
  expect((await sheet.boundingBox())!.height).toBeLessThan(390 * 0.3)
  await clear()
  await bob.screenshot({ path: `${UI_SHOTS}/audience-phone-rtl-landscape.png` })
  await bob.setViewportSize({ width: 390, height: 844 })

  // no element fullscreen: the picture alone still fills the page, and the way back is there
  await bob.getByTestId('aiws-session-fullscreen').tap()
  await expect(bob.locator('.aiws-live')).toHaveAttribute('data-chrome', 'over')
  expect((await bob.getByTestId('aiws-session-stage').boundingBox())!.width).toBeGreaterThan(380)
  await bob.getByTestId('aiws-live-exit-full').tap()
  await expect(bob.locator('.aiws-live')).toHaveAttribute('data-chrome', 'full')

  // the presenter at 200% zoom (a 1280 × 800 window), right to left, as a second terminal
  const zoomed = await browser.newContext({ viewport: { width: 640, height: 400 }, deviceScaleFactor: 2 })
  const second = await zoomed.newPage()
  await asUser(second, ALICE)
  await second.addInitScript(() => window.localStorage.setItem('buckyos.prototype.locale.v1', 'ar'))
  await second.goto(roomUrl(ws.workspace_id, sid))
  await expect(second.getByTestId('aiws-session-presenter')).toHaveAttribute('data-state', 'live', { timeout: 30_000 })
  expect(await overflow(second)).toBeLessThanOrEqual(0)
  await expect(second.getByTestId('aiws-session-takeover')).toBeVisible()
  await second.screenshot({ path: `${UI_SHOTS}/presenter-zoom200-rtl.png` })
  // the listener at 200% too
  await bob.setViewportSize({ width: 640, height: 400 })
  expect(await overflow(bob)).toBeLessThanOrEqual(0)

  // half of a tablet's screen: the panel goes under the stage, the long title is cut, not the page
  await presenter.setViewportSize({ width: 507, height: 768 })
  await expect(room).toHaveAttribute('data-stacked', 'true')
  expect(await overflow(presenter)).toBeLessThanOrEqual(0)
  const titleText = presenter.locator('.aiws-session-title-text').first()
  expect(await titleText.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true)
  await expect(presenter.getByTestId('aiws-session-next')).toBeVisible()
  await presenter.screenshot({ path: `${UI_SHOTS}/presenter-split-507.png` })
  await zoomed.close()
  await phone.close()
  await presenter.context().close()
})
