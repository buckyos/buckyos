/* Smart video editing (notepads/smart-video-editing-todo.md E1–E3, C5, D4): the board and a story on a phone, against
 * the real service. What the Agent writes is written here through the same operations it uses (@video/studio.ts); the
 * Agent, the models and the cutting have tests of their own (src/tools/buckyos-agent/lib/video_edit, kernel/workflow). */

import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { devices, type Page } from '@playwright/test'
import { canvasOf, change, filmOps, FILMS, insert, JOBS, LIBRARY, LIBRARY_FILES, libraryOps, MATERIALS, PROJECTS, RAW, setFile, shotsOf, STILLS, STORIES, storyOf, storyOps, studioOps, type Request, type Row } from '@video/studio.ts'
import { DEFAULT_LIMITS, DEFAULT_OUTPUT, type Shot, type Story } from '@video/model.ts'
import { manifestDigest, manifestText, parseManifest, revisionOf } from '@video/manifest.ts'
import { timelineOf } from '@video/timeline.ts'
import { asUser, chooseFromDevice, chooseFromZone, expect, openedPicker, openWorkspacePage, test, type Api } from './fixtures'
import { pickLocal } from '../e2e/fixtures/selectDialog'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const GUEST = 'gt_YWl3cy1ndWVzdC10b2tlbi1maXh0dXJlLTMyYnl0ZXM'
const phone = { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, userAgent: devices['Pixel 7'].userAgent }

/** Two originals with a picture and a sound of their own: 6 s of 240×426 and of 426×240. */
const dir = mkdtempSync(join(tmpdir(), 'aiws-video-'))
const clip = (name: string, size: string, hz: number) => {
  const file = join(dir, name)
  execFileSync('ffmpeg', ['-v', 'error', '-y', '-f', 'lavfi', '-i', `testsrc2=s=${size}:r=15:d=6`, '-f', 'lavfi', '-i', `sine=${hz}:d=6`, '-c:v', 'libvpx', '-b:v', '300k', '-c:a', 'libopus', '-shortest', file])
  return readFileSync(file)
}
const walk = clip('走路.webm', '240x426', 440)
const pyramid = clip('金字塔.webm', '426x240', 660)
const still = (name: string, color: string) => {
  const file = join(dir, name)
  execFileSync('ffmpeg', ['-v', 'error', '-y', '-f', 'lavfi', '-i', `color=${color}:s=180x320`, '-frames:v', '1', file])
  return readFileSync(file)
}

type Ws = { workspace_id: string; epoch: string }
const commit = async (api: Api, ws: Ws, operations: object[]) => {
  const r = await api.commit(ALICE, ws, operations as never)
  expect(r.status, JSON.stringify(r)).toBe('accepted')
}
const rows = async (api: Api, ws: Ws, table: string): Promise<Row[]> => (await api.rpc(ALICE, 'doc.query', { workspace_id: ws.workspace_id, sql: `SELECT _record FROM "~${table}"` })).rows.map(([r]: [string | Row]) => (typeof r === 'string' ? JSON.parse(r) : r))

/** A batch of two originals with a story of three shots, as the Agent leaves it. */
async function told(api: Api, put?: (ws: Ws) => Promise<string>) {
  const made = await api.rpc(ALICE, 'ws.create', { title: '家庭视频' })
  const ws: Ws = { workspace_id: made.workspace_id, epoch: made.epoch }
  await commit(api, ws, studioOps('zh-CN'))
  const up = async (bytes: Buffer) => (await api.uploadAsset(ALICE, ws.workspace_id, bytes)).object_id as string
  const [a, b, s1, s2, s3] = [put ? await put(ws) : await up(walk), await up(pyramid), await up(still('1.jpg', 'teal')), await up(still('2.jpg', 'orange')), await up(still('3.jpg', 'purple'))]
  const file = (member: string, object_id: string, entity_id = RAW) => ({ entity_id, member, object_id })
  const shot = (id: string, title: string, source: Shot['source'], in_ms: number, out_ms: number, st: string, more: Partial<Shot> = {}): Shot => ({
    id, title, kind: 'footage', source, in_ms, out_ms, text: `${title}的画面`, reason: `${title}放在这里的理由`, join: { type: 'cut', ms: 0 }, sound: { mode: 'keep' }, still: { file: file(`${id}.jpg`, st, STILLS), at_ms: in_ms }, ...more,
  })
  const story: Story = {
    id: 's-one', title: '脚步之后', summary: '先听见脚步，再看见金字塔', limits: DEFAULT_LIMITS, output: DEFAULT_OUTPUT, tracks: [], events: [],
    shots: [shot('steps', '脚步', file('走路.webm', a), 1000, 3000, s1), shot('reveal', '金字塔全景', file('金字塔.webm', b), 500, 4500, s2, { reveal: true }), shot('home', '回望', file('走路.webm', a), 3500, 5000, s3, { sound: { mode: 'under' } })],
  }
  await commit(api, ws, [
    ...(put ? [] : [setFile(RAW, '走路.webm', a)]), setFile(RAW, '金字塔.webm', b), setFile(STILLS, 'steps.jpg', s1), setFile(STILLS, 'reveal.jpg', s2), setFile(STILLS, 'home.jpg', s3),
    insert(PROJECTS, [{ record_id: 'p-1', values: { title: '埃及', topic: '第一次看见金字塔', limits: DEFAULT_LIMITS, created_at: '2026-12-21T08:00:00Z' } }]),
    insert(MATERIALS, [{ record_id: 'm-1', values: { title: '走路.webm', project: 'p-1', order: 1, role: 'footage', file: file('走路.webm', a) } }, { record_id: 'm-2', values: { title: '金字塔.webm', project: 'p-1', order: 2, role: 'footage', file: file('金字塔.webm', b) } }]),
    ...storyOps({ story, project: 'p-1', why: '把揭示留到第二镜', at: '2026-12-21T08:01:00Z', overview: [{ type: 'paragraph', attrs: { block_id: 'why' }, content: [{ type: 'text', text: '先听见脚步，再看见金字塔。' }] }] }, 'zh-CN', 'n'),
  ])
  return { ws, story, objects: { a, b } }
}

/** What was put into the conversation with the person's Agent. */
const messages = (page: Page) => page.evaluate(async () => {
  const name = 'messagehub-prototype-v1'
  if (!(await indexedDB.databases()).some((db) => db.name === name)) return []
  return new Promise<string[]>((resolve, reject) => {
    const open = indexedDB.open(name)
    open.onerror = () => reject(open.error)
    open.onsuccess = () => {
      const read = open.result.transaction('state').objectStore('state').get('snapshot')
      read.onerror = () => reject(read.error)
      read.onsuccess = () => { resolve(Object.values((read.result?.messages ?? {}) as Record<string, { content: { content?: string } }[]>).flat().map((m) => m.content.content ?? '').filter((x) => x.includes('[video_edit request]'))); open.result.close() }
    }
  })
})

test.describe('on a phone', () => {
  test.use({ ...phone, actionTimeout: 15_000 })

  test('Zone files arrive in the standard media library, where another photo can be added and selected for the same draft', async ({ page, api }) => {
    const made = await api.rpc(ALICE, 'ws.create', { title: '旅途' })
    const ws: Ws = { workspace_id: made.workspace_id, epoch: made.epoch }
    await commit(api, ws, studioOps('zh-CN'))
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    const board = page.getByTestId('aiws-video-board')
    const pick = board.getByTestId('aiws-video-pick')
    await expect(pick).toBeEnabled()
    await expect(pick).toContainText('Zone')
    await page.screenshot({ path: test.info().outputPath('zone-start.png') })
    await pick.tap()
    const { dialog } = await openedPicker(page)
    await dialog.press('Escape')
    await expect(dialog).toBeHidden()
    await expect(board.getByTestId('aiws-video-pick-row')).toHaveCount(0)
    await chooseFromZone(page, () => pick.tap(), [
      { name: '旅途.webm', mimeType: 'video/webm', buffer: walk },
      { name: '日落.jpg', mimeType: 'image/jpeg', buffer: still('sunset.jpg', 'orange') },
    ])
    const ready = board.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')
    await expect(ready).toHaveCount(2, { timeout: 30_000 })
    await board.getByTestId('aiws-video-topic').fill('从清晨到日落')
    await board.getByTestId('aiws-video-library').tap()
    const library = page.getByTestId(`aiws-cell-frame-${LIBRARY_FILES}`)
    const member = (name: string) => library.locator(`[data-testid="aiws-directory-member"][data-name="${name}"]`)
    await expect(member('旅途.webm')).toBeVisible()
    await expect(member('日落.jpg')).toBeVisible()
    await library.getByTestId('aiws-directory-upload').tap()
    await chooseFromZone(page, () => page.getByTestId('aiws-directory-add-zone').tap(), { name: 'IMG_01.png', mimeType: 'image/png', buffer: still('morning.png', 'yellow') })
    await member('IMG_01.png').getByTestId('aiws-directory-row-menu').tap()
    await page.getByTestId('aiws-directory-rename').tap()
    await page.getByTestId('aiws-directory-name').fill('清晨.png')
    await page.getByTestId('aiws-directory-save').tap()
    await expect(member('清晨.png')).toBeVisible()
    await page.screenshot({ path: test.info().outputPath('media-library.png') })
    await member('清晨.png').getByTestId('aiws-directory-row-menu').tap()
    await page.getByTestId('aiws-directory-select').tap()
    await library.getByTestId('aiws-directory-bulk-all').tap()
    await library.getByTestId('aiws-directory-bulk-video').tap()
    await expect(ready).toHaveCount(3)
    await expect(ready.last()).toContainText('清晨.png')
    await expect(board.getByTestId('aiws-video-topic')).toHaveValue('从清晨到日落')
    await board.getByTestId('aiws-video-topic-send').tap()
    await expect.poll(async () => (await rows(api, ws, JOBS)).length).toBe(1)
    const request = JSON.parse(String((await rows(api, ws, JOBS))[0].values.request)) as Request
    const members = (await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: RAW })).members
    expect(Object.keys(members)).toHaveLength(3)
    expect(request.words).toBe('从清晨到日落')
    for (const { file } of request.materials!) expect(file).toEqual({ entity_id: RAW, member: file.member, object_id: members[file.member].object_id })
    expect(request.materials?.filter((m) => m.photo)).toHaveLength(2)
  })

  test('only the selected file can go into a request, even when two Zone files have the same name and size', async ({ page, api }) => {
    const made = await api.rpc(ALICE, 'ws.create', { title: '同名文件' })
    const ws: Ws = { workspace_id: made.workspace_id, epoch: made.epoch }
    await commit(api, ws, studioOps('zh-CN'))
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    const board = page.getByTestId('aiws-video-board')
    const ready = board.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')
    const add = async (n: number) => {
      await chooseFromZone(page, () => board.getByTestId('aiws-video-pick').tap(), {
        name: 'IMG.webm', mimeType: 'video/webm', buffer: Buffer.concat([walk, Buffer.from([n])]),
      }, `/home/Documents/footage-${n}`)
      await expect(ready).toHaveCount(n, { timeout: 30_000 })
    }
    await add(1)
    await add(2)
    const members = (await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: RAW })).members
    expect(Object.keys(members)).toHaveLength(2)
    await commit(api, ws, [{ op: 'dir.remove_member', entity_id: RAW, name: 'IMG.webm', expect: { rev: members['IMG.webm'].rev } }])
    await board.getByTestId('aiws-video-topic-send').tap()
    await expect(board.getByTestId('aiws-video-error')).toContainText('IMG.webm')
    expect(await rows(api, ws, JOBS)).toHaveLength(0)
    await ready.first().getByTestId('aiws-video-drop').tap()
    await board.getByTestId('aiws-video-topic-send').tap()
    await expect.poll(async () => (await rows(api, ws, JOBS)).length).toBe(1)
    const request = JSON.parse(String((await rows(api, ws, JOBS))[0].values.request)) as Request
    expect(request.materials).toHaveLength(1)
    expect(request.materials![0].file.object_id).not.toBe(members['IMG.webm'].object_id)
  })

  test('choosing footage: uploads, what cannot be used, no topic — and the request reaches the Agent once', async ({ page, api }) => {
    const made = await api.rpc(ALICE, 'ws.create', { title: '新片子' })
    const ws: Ws = { workspace_id: made.workspace_id, epoch: made.epoch }
    await commit(api, ws, studioOps('zh-CN'))
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    const board = page.getByTestId('aiws-video-board')
    await expect(board.getByTestId('aiws-video-start')).toBeVisible()
    await board.getByTestId('aiws-video-pick').tap()
    const { dialog } = await openedPicker(page)
    await expect(dialog.getByTestId('select-locations')).toBeVisible()
    await pickLocal(page, { name: '说明.txt', mimeType: 'text/plain', buffer: Buffer.from('x') }, dialog)
    await expect(dialog.getByTestId('select-notice')).toBeVisible()
    await expect(board.getByTestId('aiws-video-pick-row')).toHaveCount(0)
    await pickLocal(page, [
      { name: '走路.webm', mimeType: 'video/webm', buffer: walk }, { name: '金字塔.webm', mimeType: 'video/webm', buffer: pyramid },
    ], dialog)
    await expect(board.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')).toHaveCount(2, { timeout: 30_000 })
    await expect(board.getByTestId('aiws-video-count')).toContainText('2 个文件')
    // the same file again is said, not added twice
    await chooseFromDevice(page, () => board.getByTestId('aiws-video-pick').tap(), { name: '走路.webm', mimeType: 'video/webm', buffer: walk })
    await expect(board.getByTestId('aiws-video-refused')).toContainText('已经选过')
    await expect(board.getByTestId('aiws-video-pick-row')).toHaveCount(2)
    await expect(board.getByTestId('aiws-video-footage-only')).toBeChecked()
    await page.screenshot({ path: test.info().outputPath('board-chosen.png') })
    // what was chosen waits for this person until it is sent
    await page.reload()
    await expect(board.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')).toHaveCount(2, { timeout: 30_000 })
    await board.getByTestId('aiws-video-topic-send').tap()
    const job = board.getByTestId('aiws-video-job')
    await expect(job).toHaveAttribute('data-state', 'sent', { timeout: 30_000 })
    const [row] = await rows(api, ws, JOBS)
    const request = JSON.parse(String(row.values.request)) as Request
    expect(request.materials?.map((m) => m.title)).toEqual(['走路.webm', '金字塔.webm'])
    expect(request.words).toBe('')
    expect(row.values.agent).toBeTruthy()
    expect(row.values.parent_session).toBeTruthy()
    const sent = await messages(page)
    expect(sent).toHaveLength(1)
    expect(sent[0]).toContain(row.record_id)
    expect(sent[0]).toContain(ws.workspace_id)
    // stopping is written where the Agent looks
    await job.getByTestId('aiws-video-stop').tap()
    await expect(job).toHaveCount(0)
    expect((await rows(api, ws, JOBS))[0].values.state).toBe('stopped')

    // a page closed before the Agent was told: the next one of the same person tells it, nobody else's does
    const { request: words, project, author } = row.values
    const left = (id: string, by: unknown) => ({ record_id: id, values: { title: '没送到', kind: 'story', state: 'saved', project, request: words, author: by, created_at: '2026-12-21T08:00:00Z', updated_at: '2026-12-21T08:00:00Z' } })
    await commit(api, ws, [insert(JOBS, [left('j-left', author), left('j-other', 'bob')])])
    await page.reload()
    const state = async (id: string) => (await rows(api, ws, JOBS)).find((r) => r.record_id === id)!.values.state
    await expect.poll(() => state('j-left'), { timeout: 30_000 }).toBe('sent')
    expect(await state('j-other')).toBe('saved')
    expect((await messages(page)).filter((m) => m.includes('j-left'))).toHaveLength(1)

    // a restart of the Agent's host broke that conversation off: what is asked for now has it go on, a pause somebody made stays
    const paused = (by?: string | null) => page.evaluate(([id, value]) => {
      const { conversation } = (window as unknown as { __messageHubMockAgent: { conversation(id: string): { paused: string | null } } }).__messageHubMockAgent
      if (value !== undefined) conversation(id!).paused = value
      return conversation(id!).paused
    }, [String(row.values.parent_session), by] as const)
    for (const [by, then] of [['interrupted', null], ['user', 'user']] as const) {
      await paused(by)
      await commit(api, ws, [insert(JOBS, [left(`j-${by}`, author)])])
      await expect.poll(() => state(`j-${by}`), { timeout: 30_000 }).toBe('sent')
      expect(await paused()).toBe(then)
    }
  })

  test('photos alone make a story with adjustable holds, camera moves, transitions and timed subtitles', async ({ page, api }) => {
    const made = await api.rpc(ALICE, 'ws.create', { title: '相册' })
    const ws: Ws = { workspace_id: made.workspace_id, epoch: made.epoch }
    await commit(api, ws, studioOps('zh-CN'))
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    await page.getByTestId('aiws-video-pick').tap()
    const { dialog: picker } = await openedPicker(page)
    await expect(picker.getByTestId('select-local-input')).toHaveAttribute('accept', /image\/webp/)
    await pickLocal(page, { name: '图标.svg', mimeType: 'image/svg+xml', buffer: Buffer.from('<svg/>') }, picker)
    await expect(picker.getByTestId('select-notice')).toBeVisible()
    await pickLocal(page, [
      { name: '早晨.JPG', mimeType: 'image/jpeg', buffer: still('morning.jpg', 'yellow') },
      { name: '下午.png', mimeType: 'image/png', buffer: still('noon.png', 'green') },
      { name: '傍晚.webp', mimeType: 'image/webp', buffer: still('evening.webp', 'navy') },
    ], picker)
    await expect(page.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')).toHaveCount(3, { timeout: 30_000 })
    await page.getByTestId('aiws-video-topic-send').tap()
    await expect(page.getByTestId('aiws-video-job')).toHaveAttribute('data-state', 'sent', { timeout: 30_000 })
    const [job] = await rows(api, ws, JOBS)
    const request = JSON.parse(String(job.values.request)) as Request
    const materials = request.materials!
    expect(materials.map((m) => m.title)).toEqual(['早晨.JPG', '下午.png', '傍晚.webp'])
    expect(materials.every((m) => m.photo && m.role === 'footage')).toBeTruthy()
    const story: Story = {
      id: 's-photos', title: '一天', summary: '从清晨到傍晚', limits: DEFAULT_LIMITS, output: DEFAULT_OUTPUT, tracks: [], events: [],
      shots: materials.map((m, i) => ({ id: `photo-${i}`, title: m.title, kind: 'footage', photo: true, source: m.file, in_ms: 0, out_ms: 3000, text: m.title, reason: '', join: { type: 'cut', ms: 0 }, sound: { mode: 'mute' } })),
    }
    const thumbnail = (await api.uploadAsset(ALICE, ws.workspace_id, still('noon-thumb.jpg', 'green'))).object_id as string
    story.shots[1].still = { file: { entity_id: STILLS, member: 'noon-thumb.jpg', object_id: thumbnail }, at_ms: 0 }
    await commit(api, ws, [setFile(STILLS, 'noon-thumb.jpg', thumbnail), ...storyOps({ story, project: String(job.values.project), why: '', at: '2026-12-21T08:01:00Z', overview: [{ type: 'paragraph', attrs: { block_id: 'today' }, content: [{ type: 'text', text: story.summary }] }] }, 'zh-CN', 'n')])
    await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
    const shots = page.getByTestId('aiws-video-shot')
    await expect(shots.nth(1).locator('img')).toHaveAttribute('data-object-id', thumbnail)
    await shots.nth(1).getByTestId('aiws-video-play').tap()
    await expect(page.getByTestId('aiws-video-photo').locator('img')).toHaveAttribute('data-object-id', materials[1].file.object_id)
    await expect(page.getByTestId('aiws-video-element')).toHaveCount(0)
    await page.getByTestId('aiws-video-player-close').tap()
    const first = shots.first()
    await first.getByTestId('aiws-video-adjust').tap()
    await expect(first.getByTestId('aiws-video-sound')).toHaveCount(0)
    await expect(first.getByTestId('aiws-video-in_ms-more')).toHaveCount(0)
    await expect(first.getByTestId('aiws-video-join').locator('option')).toHaveCount(3)
    await first.getByTestId('aiws-video-out_ms-more').tap()
    await expect(first.getByTestId('aiws-video-time')).toHaveText('0:00–0:03.5')
    await first.getByTestId('aiws-video-motion').selectOption('zoom_in')
    await expect(first.locator('.aiws-video-facts')).toContainText('缓慢推近')
    await first.getByTestId('aiws-video-captions').tap()
    const dialog = page.getByTestId('aiws-video-caption-dialog')
    await dialog.getByTestId('aiws-video-caption-text').fill('早上好')
    await dialog.getByTestId('aiws-video-caption-end').fill('1.75')
    await dialog.getByTestId('aiws-video-caption-add').tap()
    await dialog.getByTestId('aiws-video-caption-text').last().fill('第一天')
    await dialog.getByTestId('aiws-video-caption-start').last().fill('1.5')
    await dialog.getByTestId('aiws-video-caption-save').tap()
    await expect(dialog.getByRole('alert')).toContainText('字幕时间重叠')
    await dialog.getByTestId('aiws-video-caption-start').last().fill('1.75')
    await page.screenshot({ path: test.info().outputPath('photo-captions.png') })
    await dialog.getByTestId('aiws-video-caption-save').tap()
    await expect(first.getByTestId('aiws-video-caption')).toHaveCount(2)
    await first.getByTestId('aiws-video-captions').tap()
    await dialog.getByTestId('aiws-video-caption-delete').last().tap()
    await dialog.getByTestId('aiws-video-caption-text').fill('早安')
    await dialog.getByTestId('aiws-video-caption-save').tap()
    await expect(first.getByTestId('aiws-video-caption')).toHaveCount(1)
    await expect(first.getByTestId('aiws-video-caption')).toContainText('0:00–0:01.75 早安')
    const second = shots.nth(1)
    await second.getByTestId('aiws-video-adjust').tap()
    await second.getByTestId('aiws-video-join').selectOption('slide_left')
    await expect(second.getByTestId('aiws-video-time')).toHaveText('0:02.7–0:05.7')
    await second.getByTestId('aiws-video-join-less').tap()
    await expect(second.getByTestId('aiws-video-time')).toHaveText('0:02.8–0:05.8')
    await page.screenshot({ path: test.info().outputPath('photo-adjust.png') })
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    await page.getByTestId('aiws-video-make').tap()
    await expect.poll(async () => (await rows(api, ws, JOBS)).length).toBe(2)
    const film = (await rows(api, ws, JOBS)).find((r) => r.values.kind === 'film')!
    const manifest = parseManifest(String(film.values.manifest))
    expect(manifest.shots[0]).toMatchObject({ photo: true, motion: 'zoom_in', in_ms: 0, out_ms: 3500, captions: [{ text: '早安', start_ms: 0, end_ms: 1750 }] })
    expect(manifest.shots[1].join).toEqual({ type: 'slide_left', ms: 700 })
    expect(manifest.timeline.duration_ms).toBe(8800)
  })

  test('a story: its shots in order, changed by hand and by words, and a film of exactly what is shown', async ({ page, api }) => {
    const { ws, story, objects } = await told(api)
    await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
    const view = page.getByTestId('aiws-video-story')
    const shots = view.getByTestId('aiws-video-shot')
    await expect(shots).toHaveCount(3)
    await expect(shots.nth(1)).toContainText('金字塔全景')
    await expect(shots.nth(1).getByTestId('aiws-video-time')).toHaveText('0:02–0:06')
    await expect(shots.nth(1).getByTestId('aiws-video-range')).toContainText('0:00.5–0:04.5')
    await expect(shots.first().locator('img')).toBeVisible({ timeout: 30_000 })
    await page.screenshot({ path: test.info().outputPath('story.png') })
    // a page as wide as the phone, whatever is in it
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)

    // the original plays inside the stretch, and stops at its end
    await shots.nth(0).getByTestId('aiws-video-play').tap()
    const video = page.getByTestId('aiws-video-element')
    await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.currentTime), { timeout: 20_000 }).toBeGreaterThanOrEqual(1)
    await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.paused && v.currentTime >= 2.95 && v.currentTime < 3.5), { timeout: 20_000 }).toBe(true)
    await page.getByTestId('aiws-video-player-close').tap()
    await expect(page.getByTestId('aiws-video-player')).toHaveCount(0)

    // by hand: half a second later out of the first shot moves everything after it
    await shots.nth(0).getByTestId('aiws-video-adjust').tap()
    await shots.nth(0).getByTestId('aiws-video-out_ms-more').tap()
    await expect(shots.nth(1).getByTestId('aiws-video-time')).toHaveText('0:02.5–0:06.5')
    await page.screenshot({ path: test.info().outputPath('undo.png') })
    await view.getByTestId('aiws-video-undo').tap()
    await expect(shots.nth(1).getByTestId('aiws-video-time')).toHaveText('0:02–0:06')
    await view.getByTestId('aiws-video-redo').tap()
    await expect(shots.nth(1).getByTestId('aiws-video-time')).toHaveText('0:02.5–0:06.5')
    await shots.nth(0).getByTestId('aiws-video-down').tap()
    await expect(shots.first()).toHaveAttribute('data-shot', 'reveal')
    await shots.nth(1).getByTestId('aiws-video-up').tap()
    await expect(shots.first()).toHaveAttribute('data-shot', 'steps')
    // the reveal may not dissolve in
    await shots.nth(1).getByTestId('aiws-video-adjust').tap()
    await expect(shots.nth(1).getByTestId('aiws-video-join').locator('option')).toHaveCount(3)
    await shots.nth(1).getByTestId('aiws-video-motion').selectOption('pan_left')
    await expect(shots.nth(1).locator('.aiws-video-facts')).toContainText('向左平移')

    // in words, about the shot pointed at
    await shots.nth(1).getByTestId('aiws-video-point').tap()
    await view.getByTestId('aiws-video-change').fill('这里多停两秒')
    await view.getByTestId('aiws-video-change-send').tap()
    await expect.poll(async () => (await rows(api, ws, JOBS)).length).toBe(1)
    const asked = JSON.parse(String((await rows(api, ws, JOBS))[0].values.request)) as Request
    expect(asked).toMatchObject({ words: '这里多停两秒', story: story.id, shots: ['reveal'] })

    // the film: the edit list is what the shots say now, whatever is changed afterwards
    const now = async () => { const [r] = (await rows(api, ws, 'vs-stories')); return storyOf(r, await rows(api, ws, shotsOf(story.id))) }
    const before = await now()
    expect(asked.from?.[0].revision).toBe(revisionOf(before))
    await view.getByTestId('aiws-video-make').tap()
    await expect.poll(async () => (await rows(api, ws, JOBS)).filter((r) => r.values.kind === 'film').length).toBe(1)
    const film = (await rows(api, ws, JOBS)).find((r) => r.values.kind === 'film')!
    const manifest = parseManifest(String(film.values.manifest))
    expect(manifest.story.revision).toBe(revisionOf(before))
    expect(manifestDigest(manifest)).toBe(film.values.digest)
    expect(manifestText(manifest)).toBe(film.values.manifest)
    await shots.nth(0).getByTestId('aiws-video-adjust').tap()
    await shots.nth(0).getByTestId('aiws-video-out_ms-less').tap()
    await expect(shots.nth(1).getByTestId('aiws-video-time')).toHaveText('0:02–0:06')
    expect((await rows(api, ws, JOBS)).find((r) => r.values.kind === 'film')!.values.digest).toBe(film.values.digest)

    // two films arrive, the later request first; the person chooses, and may choose again
    await view.getByTestId('aiws-video-make').tap()
    await expect.poll(async () => (await rows(api, ws, JOBS)).filter((r) => r.values.kind === 'film').length).toBe(2)
    const jobs = (await rows(api, ws, JOBS)).filter((r) => r.values.kind === 'film').sort((x, y) => String(x.values.created_at).localeCompare(String(y.values.created_at)))
    const deliver = async (job: Row, id: string, object_id: string) => {
      const m = parseManifest(String(job.values.manifest))
      const own = storyOf({ record_id: story.id, values: { title: story.title }, revs: {} }, [])
      await commit(api, ws, filmOps(id, job, m, { name: `${id}.webm`, file: { entity_id: FILMS, member: `${id}.webm`, object_id }, duration_ms: 6000, size: 1000, media: { width: 240, height: 426 }, timeline: timelineOf({ ...own, shots: before.shots }), origin: { footage: [], generated: [], music: [] }, warnings: [], made_at: new Date().toISOString() } as never, {}))
    }
    await deliver(jobs[1], 'f-b', objects.b)
    await deliver(jobs[0], 'f-a', objects.a)
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    const films = page.getByTestId('aiws-video-film')
    await expect(films).toHaveCount(2)
    const pick = async (id: string) => {
      await page.locator(`[data-film="${id}"]`).getByTestId('aiws-video-choose').tap()
      await expect(page.locator(`[data-film="${id}"]`).getByTestId('aiws-video-chosen')).toBeVisible()
    }
    await pick('f-b')
    await pick('f-a')
    await expect(page.getByTestId('aiws-video-chosen')).toHaveCount(1)
    expect((await rows(api, ws, PROJECTS))[0].values.chosen_film).toBe('f-a')
    expect((await rows(api, ws, JOBS)).filter((r) => r.values.kind === 'film')).toHaveLength(2)
    await page.screenshot({ path: test.info().outputPath('films.png'), fullPage: true })
    const saved = page.waitForEvent('download')
    await films.first().getByTestId('aiws-video-download').tap()
    expect((await saved).suggestedFilename()).toMatch(/^f-[ab]\.webm$/)
  })

  test('music in a story: the film names its library track or says why music is missing', async ({ page, api }) => {
    const { ws, story, objects } = await told(api)
    await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
    const view = page.getByTestId('aiws-video-story')
    const now = async () => { const [r] = await rows(api, ws, STORIES); return { r, story: storyOf(r, await rows(api, ws, shotsOf(story.id))) } }
    await view.getByTestId('aiws-video-allow-music').tap()
    await expect(view).toContainText('现在可以生成配乐了')
    await expect(view.getByTestId('aiws-video-allow-music')).toHaveCount(0)
    expect((await now()).story.limits.music_generation).toBe(true)

    // the Agent wrote where the music enters, turns, makes room and ends
    const cue = (id: string) => view.locator(`[data-shot="${id}"]`).getByTestId('aiws-video-cue')
    const at = await now()
    const music: Story = { ...at.story, tracks: [{
      id: 'bgm', kind: 'music', from: { shot: 'steps', offset_ms: 500 }, to: { shot: 'home', offset_ms: 1000 }, in_ms: 0, gain_db: -18, fade_in_ms: 300, fade_out_ms: 1000,
      quiet: [{ shot: 'steps', offset_ms: 1500, gain_db: -60 }, { shot: 'home', offset_ms: 0, gain_db: -8 }],
      generate: { prompt: '温暖、安静的木吉他，揭示时展开', instrumental: true, turns: [{ shot: 'steps', offset_ms: 500, change: 'enter' }, { shot: 'reveal', offset_ms: 0, change: 'open' }, { shot: 'home', offset_ms: 0, change: 'close' }] },
    }] }
    await commit(api, ws, change(STORIES, at.r, { tracks: { list: music.tracks } }))
    await expect(cue('steps')).toHaveText(['配乐从 0:00.5 开始 · 出片时作曲', '配乐在这里停下'])
    await expect(cue('reveal')).toHaveText(['配乐展开'])
    await expect(cue('home')).toHaveText(['配乐收束', '配乐在这里减弱', '配乐从 0:06 渐弱'])
    await page.screenshot({ path: test.info().outputPath('music.png'), fullPage: true })

    // no model for it, an account that is empty, a score nobody can play: each is said as what it is
    await view.getByTestId('aiws-video-make').tap()
    const asked = async () => (await rows(api, ws, JOBS)).filter((r) => r.values.kind === 'film')
    await expect.poll(async () => (await asked()).length).toBe(1)
    const m = parseManifest(String((await asked())[0].values.manifest))
    expect(m.tracks[0].brief).toMatchObject({ duration_ms: 6500 })
    for (const [id, warning] of Object.entries({
      'f-model': { code: 'no_music', reason: 'no_way_to_music' },
      'f-account': { code: 'no_music', reason: 'account' },
      'f-score': { code: 'no_music', reason: 'bad_score' },
      'f-library': { code: 'music_fallback', reason: 'bad_score', title: 'Morning Walk' },
    })) {
      await commit(api, ws, filmOps(id, (await asked())[0], m, { name: `${id}.webm`, file: { entity_id: FILMS, member: `${id}.webm`, object_id: objects.a }, duration_ms: 7500, size: 1000, media: { width: 240, height: 426 }, timeline: timelineOf(music), origin: { footage: 3, generated: [], music: [] }, warnings: [{ track: 'bgm', ...warning }], made_at: new Date().toISOString() }, {}))
    }
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    const said = (id: string) => page.locator(`[data-film="${id}"]`).getByTestId('aiws-video-no-music')
    await expect(said('f-model')).toContainText('没有能作曲或生成音乐的模型')
    await expect(said('f-account')).toContainText('AI 额度或余额不足')
    await expect(said('f-score')).toContainText('无法演奏')
    const library = page.locator('[data-film="f-library"]')
    await expect(library.getByTestId('aiws-video-music-fallback')).toHaveText('已改用曲库配乐《Morning Walk》')
    await expect(said('f-library')).toHaveCount(0)
    await expect(library).not.toContainText('含生成的配乐')
  })

  test('an original that is gone is said at its shots, and only the same content brings it back', async ({ page, api }) => {
    const { ws, story, objects } = await told(api, async (ws) => { // as it comes in from the phone
      await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
      await chooseFromDevice(page, () => page.getByTestId('aiws-video-pick').tap(), { name: '走路.webm', mimeType: 'video/webm', buffer: walk })
      await expect(page.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')).toHaveCount(1, { timeout: 30_000 })
      return (await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: RAW })).members['走路.webm'].object_id
    })
    await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
    const view = page.getByTestId('aiws-video-story')
    const lost = view.getByTestId('aiws-video-lost')
    const make = view.getByTestId('aiws-video-make')
    await expect(make).toBeEnabled()
    await expect(lost).toHaveCount(0)
    const members = async () => (await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: RAW })).members as Record<string, { object_id: string; rev: number }>
    const drop = async (member: string, more: object[] = []) => commit(api, ws, [{ op: 'dir.remove_member', entity_id: RAW, name: member, expect: { rev: (await members())[member].rev } }, ...more])

    // another video put in its place under its name is not it
    await drop('走路.webm')
    const { key_revs } = (await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: RAW })).content as { key_revs: Record<string, number> }
    await commit(api, ws, [setFile(RAW, '走路.webm', objects.b, key_revs['m:走路.webm'])])
    await expect(lost).toHaveCount(2)
    await expect(view.locator('[data-shot="reveal"]').getByTestId('aiws-video-lost')).toHaveCount(0)
    await expect(make).toBeDisabled()
    await page.screenshot({ path: test.info().outputPath('lost.png') })
    await chooseFromDevice(page, () => lost.first().getByTestId('aiws-video-choose-again').tap(), { name: '走路.webm', mimeType: 'video/webm', buffer: pyramid })
    await expect(lost.first()).toContainText('不是这份故事用的那个文件')
    expect(Object.keys(await members()).sort(), 'and it is not left among the footage').toEqual(['走路.webm', '金字塔.webm'])
    await expect(make).toBeDisabled()
    // the same file again, whatever it is called now
    await chooseFromZone(page, () => lost.first().getByTestId('aiws-video-choose-again').tap(), { name: 'IMG_0007.webm', mimeType: 'video/webm', buffer: walk })
    await expect(lost).toHaveCount(0)
    await expect(make).toBeEnabled()
    const [name] = Object.entries(await members()).find(([, m]) => m.object_id === objects.a)!
    expect(name).not.toBe('走路.webm')
    const source = async (shot: string) => (await rows(api, ws, shotsOf(story.id))).find((x) => x.record_id === shot)!.values.source
    expect(await source('home')).toEqual({ entity_id: RAW, member: name, object_id: objects.a })
    expect((await rows(api, ws, MATERIALS)).find((x) => x.record_id === 'm-1')!.values.file).toEqual({ entity_id: RAW, member: name, object_id: objects.a })

    // moved into an album of the Workspace: taken from there when the person says so
    await drop(name, [{ op: 'entity.create', entity_id: 'trip', type_id: 'buckyos.dir', parent_id: 'vs', order_key: 'zz', name: '旅行', payload: { members: { 'x.webm': { kind: 'file', object_id: objects.a } } } }])
    await expect(lost.first()).toContainText('旅行')
    await lost.first().getByTestId('aiws-video-take').tap()
    await expect(lost).toHaveCount(0)
    expect(await source('steps')).toEqual({ entity_id: 'trip', member: 'x.webm', object_id: objects.a })
  })

  test('more than twenty videos go with one request; a refused microphone leaves the words, and what is said goes with its request', async ({ page, api, playwright }) => {
    const made = await api.rpc(ALICE, 'ws.create', { title: '很多素材' })
    const ws: Ws = { workspace_id: made.workspace_id, epoch: made.epoch }
    await commit(api, ws, studioOps('zh-CN'))
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    const board = page.getByTestId('aiws-video-board')
    const files = Array.from({ length: 22 }, (_, i) => ({ name: `片段${i + 1}.webm`, mimeType: 'video/webm', buffer: Buffer.concat([walk, Buffer.from([i])]) }))
    await chooseFromDevice(page, () => board.getByTestId('aiws-video-pick').tap(), files)
    await expect(board.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')).toHaveCount(22, { timeout: 60_000 })
    await board.getByTestId('aiws-video-topic-send').tap()
    await expect(board.getByTestId('aiws-video-job')).toHaveAttribute('data-state', 'sent', { timeout: 30_000 })
    const [row] = await rows(api, ws, JOBS)
    expect((JSON.parse(String(row.values.request)) as Request).materials?.map((m) => m.title)).toEqual(files.map((f) => f.name))
    const [told22] = await messages(page)
    expect(told22).toContain(row.record_id)
    expect(told22).not.toContain('片段22')

    const { ws: other, story } = await told(api)
    await page.addInitScript(() => { navigator.mediaDevices.getUserMedia = () => Promise.reject(new DOMException('blocked', 'NotAllowedError')) })
    await openWorkspacePage(page, ALICE, other.workspace_id, canvasOf(story.id))
    const view = page.getByTestId('aiws-video-story')
    await view.getByTestId('voice-record').tap()
    await expect(view.getByTestId('voice-error')).toBeVisible()
    expect(await rows(api, other, JOBS)).toHaveLength(0)
    await view.getByTestId('aiws-video-change').fill('开头再短一点')
    await view.getByTestId('aiws-video-change-send').tap()
    await expect.poll(async () => (await rows(api, other, JOBS)).length).toBe(1)

    // a browser whose microphone gives a sound
    const speaker = await playwright.chromium.launch({ args: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream'] })
    try {
      const context = await speaker.newContext({ ...phone, baseURL: test.info().project.use.baseURL, permissions: ['microphone'] })
      const said = await context.newPage()
      await openWorkspacePage(said, ALICE, other.workspace_id, canvasOf(story.id))
      const here = said.getByTestId('aiws-video-story')
      await here.locator('[data-shot="home"]').getByTestId('aiws-video-point').tap()
      await here.getByTestId('voice-record').click()
      await expect(here.getByTestId('voice-recording')).toHaveAttribute('data-phase', 'recording')
      await said.waitForTimeout(1500)
      await said.screenshot({ path: test.info().outputPath('recording.png') })
      await here.getByTestId('voice-record').click()
      await expect.poll(async () => (await rows(api, other, JOBS)).length, { timeout: 30_000 }).toBe(2)
      const spoken = (await rows(api, other, JOBS)).map((x) => ({ id: x.record_id, request: JSON.parse(String(x.values.request)) as Request })).find((x) => x.request.voice)!
      expect(spoken.request).toMatchObject({ words: '', story: story.id, shots: ['home'], voice: { entity_id: 'vs-made', member: expect.stringContaining(`voice/${spoken.id}.`) } })
      const kept = (await api.rpc(ALICE, 'dir.list', { workspace_id: other.workspace_id, entity_id: 'vs-made' })).members as Record<string, { object_id: string }>
      expect(kept[spoken.request.voice!.member].object_id).toBe(spoken.request.voice!.object_id)
    } finally { await speaker.close() }
  })

  test('a change made elsewhere between looking and asking is said, and no film is asked for', async ({ page, api }) => {
    const { ws, story } = await told(api)
    await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
    const view = page.getByTestId('aiws-video-story')
    await expect(view.getByTestId('aiws-video-shot')).toHaveCount(3)
    // the check of what is there now sees another revision than the one on the screen
    let first = true
    await page.route('**/kapi/aiworkspace*', async (route) => {
      const body = route.request().postDataJSON() as { method?: string; params?: { sql?: string } } | null
      if (first && body?.method === 'doc.query' && body.params?.sql?.includes('UNION ALL')) {
        first = false
        const [home] = (await rows(api, ws, shotsOf(story.id))).filter((r) => r.record_id === 'home')
        await commit(api, ws, change(shotsOf(story.id), home, { out_ms: 4500 }))
      }
      await route.continue()
    })
    await view.getByTestId('aiws-video-make').tap()
    await expect(view.getByTestId('aiws-video-error')).toContainText('刚刚被改过')
    expect(await rows(api, ws, JOBS)).toHaveLength(0)
  })
})

test('opening the media library on an earlier video board reuses the existing originals directory', async ({ page, api }) => {
  const made = await api.rpc(ALICE, 'ws.create', { title: '旧项目' })
  const ws: Ws = { workspace_id: made.workspace_id, epoch: made.epoch }
  const libraryIds = new Set(libraryOps('zh-CN').map((op) => op.entity_id))
  const file = await api.uploadAsset(ALICE, ws.workspace_id, walk)
  await commit(api, ws, [...studioOps('zh-CN').filter((op) => !libraryIds.has(op.entity_id)), setFile(RAW, '首日.webm', file.object_id)])
  for (let n = 0; n < 2; n++) {
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
    await page.getByTestId('aiws-video-library').click()
    await expect(page.getByTestId(`aiws-cell-frame-${LIBRARY_FILES}`).getByTestId('aiws-directory-member')).toHaveAttribute('data-name', '首日.webm')
  }
  expect((await api.outline(ALICE, ws.workspace_id)).filter((e) => e.entity_id === LIBRARY)).toHaveLength(1)
  expect(await rows(api, ws, JOBS)).toHaveLength(0)
})

test('from an album: chosen videos wait on the board; a reader without rights sees films but starts nothing', async ({ page, browser, api }) => {
  const { ws, objects } = await told(api)
  await commit(api, ws, [{ op: 'entity.create', entity_id: 'trip', type_id: 'buckyos.dir', parent_id: 'vs', order_key: 'zz', name: '旅行', payload: { members: { 'a.webm': { kind: 'file', object_id: objects.a }, 'b.webm': { kind: 'file', object_id: objects.b } } } }])
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
  await page.getByTestId('aiws-video-new').click()
  await page.getByTestId('aiws-video-album').click()
  const files = page.getByTestId('aiws-video-album-dialog').getByTestId('aiws-video-album-file')
  await files.filter({ hasText: 'b.webm' }).click()
  await files.filter({ hasText: 'a.webm' }).click()
  await page.getByTestId('aiws-video-album-add').click()
  await expect(page.getByTestId('aiws-video-pick-row')).toHaveCount(2)
  await expect(page.getByTestId('aiws-video-pick-row').first()).toContainText('b.webm')
  await page.getByTestId('aiws-video-ask-another').click()
  await page.getByTestId('aiws-video-from').check()
  await page.screenshot({ path: test.info().outputPath('board-wide.png') })
  await page.getByTestId('aiws-video-another').fill('从金字塔开始')
  await page.getByTestId('aiws-video-another-send').click()
  await expect.poll(async () => (await rows(api, ws, JOBS)).length).toBe(1)
  const asked = JSON.parse(String((await rows(api, ws, JOBS))[0].values.request)) as Request
  expect(asked.from?.map((f) => f.story)).toEqual(['s-one'])
  expect(asked.materials).toHaveLength(2)

  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  const other = await browser.newContext()
  const guest = await other.newPage()
  await openWorkspacePage(guest, BOB, ws.workspace_id, 'vs-home')
  await expect(guest.getByTestId('aiws-video-project')).toBeVisible()
  await expect(guest.getByTestId('aiws-video-ask-another')).toHaveCount(0)
  await expect(guest.getByTestId('aiws-video-new')).toHaveCount(0)
  await openWorkspacePage(guest, BOB, ws.workspace_id, canvasOf('s-one'))
  await expect(guest.getByTestId('aiws-video-shot')).toHaveCount(3)
  await expect(guest.getByTestId('aiws-video-make')).toHaveCount(0)
  await other.close()
})

test('ways in: a new Workspace for a video, videos ticked in a phone album, and files chosen in a directory', async ({ page, browser, api }) => {
  await asUser(page, ALICE)
  await page.goto('/workspace')
  await page.getByTestId('aiws-new').click()
  await expect(page.getByTestId('aiws-create-video')).toBeVisible()
  await page.screenshot({ path: test.info().outputPath('new.png') })
  await page.getByTestId('aiws-create-video').click()
  await expect(page.getByTestId('aiws-video-start')).toBeVisible({ timeout: 30_000 })

  // an ordinary Workspace: the folder for videos is made when the first is started
  const ws = await api.freeCanvas(ALICE, '旅行')
  const [a, b, c] = [await api.uploadAsset(ALICE, ws.workspace_id, walk), await api.uploadAsset(ALICE, ws.workspace_id, pyramid), await api.uploadAsset(ALICE, ws.workspace_id, still('4.jpg', 'navy'))]
  const laid = await api.rpc(ALICE, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch, protocol_version: '1.3', idempotency_key: 'album', operations: [
    { op: 'entity.create', entity_id: 'media', type_id: 'buckyos.dir', parent_id: 'free-content', order_key: 'a', name: '照片', payload: { members: { 'a.webm': { kind: 'file', object_id: a.object_id }, 'b.webm': { kind: 'file', object_id: b.object_id }, 'c.jpg': { kind: 'file', object_id: c.object_id } } } },
    { op: 'entity.create', entity_id: 'album', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 0, y: 0, w: 360, h: 600, viewport: { anchor: 'top-left', w: 360, h: 600, device: 'phone', fill: 'primary' } },
      payload: { view: { type: 'directory' }, source_ref: { entity_id: 'media' }, config: { layout: 'photos', accept: 'media', mode: 'edit', mobile_album: {} } } },
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'b', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'b', payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Page', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'files', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a', payload: { view: { type: 'directory' }, source_ref: { entity_id: 'media' } } },
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { extend_to_edges: { entity_id: 'album' } } },
  ] })
  expect(laid.status, JSON.stringify(laid)).toBe('accepted')
  const context = await browser.newContext({ ...phone, baseURL: test.info().project.use.baseURL })
  const small = await context.newPage()
  await openWorkspacePage(small, ALICE, ws.workspace_id, 'free')
  const tile = (name: string) => small.getByTestId('aiws-mobile-album').locator(`[data-testid="aiws-directory-member"][data-name="${name}"]`)
  await expect(tile('a.webm')).toBeVisible({ timeout: 30_000 })
  await small.getByTestId('aiws-album-video').tap()
  await expect(tile('c.jpg')).toBeEnabled()
  await tile('b.webm').tap()
  await tile('c.jpg').tap()
  await tile('a.webm').tap()
  await small.screenshot({ path: test.info().outputPath('album-choosing.png') })
  await small.getByTestId('aiws-album-make-video').tap()
  const picked = small.getByTestId('aiws-video-pick-row')
  await expect(picked).toHaveCount(3, { timeout: 30_000 })
  await expect(picked.first()).toContainText('b.webm')
  await expect(picked.nth(1)).toContainText('c.jpg')
  await context.close()

  // the draft follows the person to another device; a file chosen again is not added twice
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  const files = page.getByTestId('aiws-cell-frame-files')
  await files.locator('[data-testid="aiws-directory-member"][data-name="c.jpg"]').getByTestId('aiws-directory-row-menu').click()
  await page.getByTestId('aiws-directory-select').click()
  await page.getByTestId('aiws-directory-bulk-all').click()
  await page.getByTestId('aiws-directory-bulk-video').click()
  await expect(page.getByTestId('aiws-video-pick-row')).toHaveCount(3, { timeout: 30_000 })
  await page.getByTestId('aiws-video-topic-send').click()
  await expect.poll(async () => (await rows(api, ws, JOBS)).length).toBe(1)
  const mixed = JSON.parse(String((await rows(api, ws, JOBS))[0].values.request)) as Request
  expect(mixed.materials?.map((m) => m.photo)).toEqual([undefined, true, undefined])
})

/** A film of `seconds` seconds: what the cut of the story below comes to. */
const filmOf = (name: string, seconds: number, hz: number) => {
  const file = join(dir, name)
  execFileSync('ffmpeg', ['-v', 'error', '-y', '-f', 'lavfi', '-i', `testsrc2=s=240x426:r=15:d=${seconds}`, '-f', 'lavfi', '-i', `sine=${hz}:d=${seconds}`, '-c:v', 'libvpx', '-b:v', '300k', '-g', '15', '-c:a', 'libopus', '-shortest', file])
  return readFileSync(file)
}

test('a page for others: the film plays through, a pause shows each person the events they may see, and a new film is put there on purpose', async ({ page, browser, api }) => {
  test.setTimeout(180_000)
  const { ws, story } = await told(api)
  const table = (id: string, name: string, key: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'data', order_key: key, name, payload: { fields: [{ field_id: 'title', name: '标题', type: 'text' }, { field_id: 'note', name: '备注', type: 'text' }] } })
  await commit(api, ws, [table('diary', '旅行日志', 'wa'), table('private', '私人日志', 'wb'),
    insert('diary', [{ record_id: 'arrive', values: { title: '抵达吉萨', note: '上午十点到的' } }]), insert('private', [{ record_id: 'letter', values: { title: '写给妈妈的信' } }])])

  // two shots tied to what they belong to
  await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
  const shots = page.getByTestId('aiws-video-shot')
  const tie = async (shot: number, from: string, record: string, title: string) => {
    await shots.nth(shot).getByTestId('aiws-video-tie').click()
    await page.getByTestId('aiws-video-event-table').selectOption(from)
    await page.getByTestId('aiws-video-event-dialog').locator(`[data-record="${record}"]`).click()
    await expect(shots.nth(shot).getByTestId('aiws-video-event')).toContainText(title)
  }
  await tie(1, 'diary', 'arrive', '抵达吉萨')
  await tie(2, 'private', 'letter', '写给妈妈的信')

  // the Agent's part: the film of what is shown now
  const deliver = async (id: string, object_id: string) => {
    const before = (await rows(api, ws, JOBS)).length
    await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
    await page.getByTestId('aiws-video-make').click()
    await expect.poll(async () => (await rows(api, ws, JOBS)).length).toBe(before + 1)
    const job = (await rows(api, ws, JOBS)).find((r) => r.values.kind === 'film' && r.values.state !== 'done')!
    const m = parseManifest(String(job.values.manifest))
    const cut = storyOf((await rows(api, ws, 'vs-stories'))[0], await rows(api, ws, shotsOf(story.id)))
    const timeline = timelineOf(cut)
    await commit(api, ws, filmOps(id, job, m, { name: `${id}.webm`, file: { entity_id: FILMS, member: `${id}.webm`, object_id }, duration_ms: timeline.duration_ms, size: 1000, media: { width: 240, height: 426 }, timeline, origin: { footage: [], generated: [], music: [] }, warnings: [], made_at: new Date().toISOString() } as never, {}))
    return timeline
  }
  const upload = async (bytes: Buffer) => (await api.uploadAsset(ALICE, ws.workspace_id, bytes)).object_id as string
  const [one, two] = [await upload(filmOf('一.webm', 7.5, 500)), await upload(filmOf('二.webm', 7, 700))]
  const timeline = await deliver('f-1', one)
  expect(timeline.events.map((e) => [e.start_ms, e.end_ms])).toEqual([[2000, 6000], [6000, 7500]])

  // onto a page of its own
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
  await page.locator('[data-film="f-1"]').getByTestId('aiws-video-page').click()
  await page.getByTestId('aiws-video-page-new').click()
  const watch = page.getByTestId('aiws-video-watch')
  await expect(watch).toHaveAttribute('data-film', one, { timeout: 30_000 })
  const [paged] = await rows(api, ws, 'vs-pages')
  const id = paged.record_id
  await page.screenshot({ path: test.info().outputPath('page-maker.png') })

  /** Stand still at a moment: play, go there, pause. */
  const stand = async (who: Page, seconds: number) => {
    const video = who.getByTestId('aiws-video-watch').getByTestId('aiws-video-element')
    await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.readyState), { timeout: 30_000 }).toBeGreaterThanOrEqual(1)
    await video.evaluate(async (v: HTMLVideoElement, at) => { v.muted = true; await v.play(); v.currentTime = at }, seconds)
    await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.currentTime), { timeout: 20_000 }).toBeGreaterThan(seconds)
    // while it plays nothing is laid over or under it
    await expect(who.getByTestId('aiws-video-moments')).toHaveCount(0)
    await video.evaluate((v: HTMLVideoElement) => v.pause())
  }
  const cards = (who: Page) => who.getByTestId('aiws-video-moment')
  await stand(page, 3)
  await expect(cards(page)).toHaveText([/抵达吉萨/])
  await stand(page, 6.3)
  await expect(cards(page)).toHaveText([/写给妈妈的信/])

  // shared as any canvas is: the page, not the footage, the story or the times
  await page.getByTestId('aiws-share').click()
  await expect(page.getByTestId('aiws-share-scope-canvas')).toBeChecked()
  await page.getByTestId('aiws-share-publish').click()
  await expect(page.getByTestId('aiws-share-public-state')).toHaveAttribute('data-scope', 'canvas')
  const link = await page.getByTestId('aiws-share-link').inputValue()
  const opened = (await api.rpc(ALICE, 'acl.query', { workspace_id: ws.workspace_id, by: 'all' })).entries as { subject: string; resource: { entity_id: string | null }; allow: string[] }[]
  expect(opened.filter((e) => e.subject === '@guest' && e.allow.length).map((e) => e.resource.entity_id).sort()).toEqual([id, `${id}-content`])

  const outside = await browser.newContext()
  const guest = await outside.newPage()
  const heard: string[] = []
  guest.on('response', (r) => { if (r.url().includes('/kapi/aiworkspace')) void r.text().then((x) => heard.push(x)).catch(() => undefined) })
  await asUser(guest, { guest: true })
  await guest.goto(link)
  await stand(guest, 3)
  await expect.poll(() => heard.some((x) => x.includes('"moments":[]'))).toBe(true)
  await expect(cards(guest)).toHaveCount(0)
  // not a word of what belongs to it, of the story or of the originals in anything that was sent
  for (const word of ['抵达吉萨', '写给妈妈的信', '走路.webm', '脚步之后的', 'vs-stories"', '"letter"', '"arrive"']) expect(heard.some((x) => x.includes(word)), word).toBe(false)
  const { results } = await api.rpc(GUEST, 'doc.read', { workspace_id: ws.workspace_id, targets: ['vs-moments', 'vs-list', 'vs-films', 'vs-raw', 'vs-stories', 'diary'].map((entity_id) => ({ entity_id })) })
  expect((results as { content?: unknown }[]).filter((r) => r.content)).toHaveLength(0)

  // someone who may read the diary sees the one event, goes there, and comes back to the same place
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [id, `${id}-content`, 'diary'].map((resource) => ({ subject: 'bob', resource, allow: ['read'] })) })
  const home = await browser.newContext(phone)
  const family = await home.newPage()
  await openWorkspacePage(family, BOB, ws.workspace_id, id)
  await stand(family, 6.3)
  await expect(cards(family)).toHaveCount(0)
  await stand(family, 3)
  await expect(cards(family)).toHaveText([/抵达吉萨.*上午十点到的/])
  await family.screenshot({ path: test.info().outputPath('page-family.png') })
  await cards(family).tap()
  const read = family.getByTestId('aiws-video-moment-dialog')
  await expect(read).toContainText('上午十点到的')
  await family.screenshot({ path: test.info().outputPath('page-family-event.png') })
  // one step back is the film again, where it stood
  await family.getByTestId('mobile-header-back').tap()
  await expect(read).toHaveCount(0)
  await expect(cards(family)).toHaveText([/抵达吉萨/])
  expect(await family.getByTestId('aiws-video-element').evaluate((v: HTMLVideoElement) => v.currentTime)).toBeGreaterThan(2.9)
  // from there to where it is kept, and back to the page
  await cards(family).tap()
  await read.getByTestId('aiws-video-moment-open').tap()
  await expect(family.getByTestId('aiws-video-watch')).toHaveCount(0)
  await openWorkspacePage(family, BOB, ws.workspace_id, id)

  // another film of the story, half a second shorter before the reveal: made, it is on no page
  await openWorkspacePage(page, ALICE, ws.workspace_id, canvasOf(story.id))
  await shots.nth(0).getByTestId('aiws-video-adjust').click()
  await shots.nth(0).getByTestId('aiws-video-out_ms-less').click()
  await expect(shots.nth(1).getByTestId('aiws-video-time')).toHaveText('0:01.5–0:05.5')
  await deliver('f-2', two)
  await stand(family, 3)
  await expect(cards(family)).toHaveText([/抵达吉萨/])
  await expect(family.getByTestId('aiws-video-newer')).toHaveCount(0)
  // put there on purpose, it is offered to who is watching — not swapped, and no event of the one is shown on the other
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'vs-home')
  await page.locator('[data-film="f-2"]').getByTestId('aiws-video-page').click()
  await page.getByTestId('aiws-video-page-replace').click()
  await expect(page.getByTestId('aiws-video-watch')).toHaveAttribute('data-film', two, { timeout: 30_000 })
  await stand(family, 3).catch(() => undefined)
  await expect(family.getByTestId('aiws-video-newer')).toBeVisible()
  await expect(cards(family)).toHaveCount(0)
  await family.getByTestId('aiws-video-newer').tap()
  await expect(family.getByTestId('aiws-video-watch')).toHaveAttribute('data-film', two)
  await stand(family, 1.7)
  await expect(cards(family)).toHaveText([/抵达吉萨/])

  // the right to the event goes while the page is open; then the page is closed to visitors
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: 'diary', allow: [] }] })
  await stand(family, 2)
  await expect(cards(family)).toHaveCount(0)
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [id, `${id}-content`].map((resource) => ({ subject: '@guest', resource, allow: [] })) })
  await expect.poll(async () => (await api.rpc(GUEST, 'media.moments', { workspace_id: ws.workspace_id, entity_id: `${id}-film` }).catch((e: Error) => ({ ok: false, e: String(e) }))).ok).toBe(false)
  await outside.close()
  await home.close()
})
