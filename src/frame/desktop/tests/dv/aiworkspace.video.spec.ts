/* Smart video editing on a real Zone (notepads/smart-video-editing-todo.md A2, A3, D3, V1, V7, V8): footage from a phone,
 * the owner's own Agent and models, Workflow's ffmpeg, and the film back in the Workspace while the page is closed; and,
 * without an Agent, what somebody may cut from another's Workspace.
 *
 *     BUCKYOS_UI_DV_BASE_URL=https://<zone> BUCKYOS_TEST_ADMIN_PASSWORD=… AIWS_DV_FOOTAGE_DIR=<videos> \
 *       pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiworkspace.video.spec.ts
 *
 * Needs a ready Agent of the admin user, a vision model, and ffmpeg/ffprobe (`/opt/buckyos/tools/bin`, or
 * AIWS_DV_FFMPEG). AIWS_DV_VIDEO_WS=<id> goes on with a Workspace kept by an earlier run (AIWS_DV_KEEP=1); the test of
 * second thoughts needs one. AIWS_DV_RESTART=<shell command> restarts something in the
 * middle of a film — the Agent's container, or the Workflow service with AIWS_DV_RESTART_WHEN=cutting. AIWS_DV_LOOK_DIR
 * is look/ of the samples, AIWS_DV_STYLE=<video> an edited one. AIWS_DV_SCORE=1: in a Zone without a model for music a
 * score written by the test is played and mixed. AIWS_DV_MUSIC_WS=<id> goes on with a Workspace kept by the test of music. Times of the steps and the identities of the runs are attached as `record.json`. */

import { execFileSync, execSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { devices, type TestInfo } from '@playwright/test'
import { canvasOf, change, CLIPS, ENDED, FILM_LIST, FILMS, HOME, insert, JOBS, listOf, MADE, MATERIALS, MOMENTS, PAGES, RAW, setFile, shotsOf, STORIES, storyOf, studioOps, type JobState, type Row } from '@video/studio.ts'
import { digestOf } from '@video/digest.ts'
import { parseManifest } from '@video/manifest.ts'
import type { Made } from '@video/model.ts'
import { timelineOf } from '@video/timeline.ts'
import type { Operation, WorkspaceInfo, WorkspaceSummary } from '../../src/app/aiworkspace/api/types'
import { sampleScore } from '../../../../tools/buckyos-agent/lib/music/testing.ts'
import { chooseFromDevice, expect, screenshot, test, workspaceOrigin, type Actor } from './aiworkspace.fixtures'

const FOOTAGE = process.env.AIWS_DV_FOOTAGE_DIR
const TOOLS = process.env.AIWS_DV_FFMPEG ?? '/opt/buckyos/tools/bin'
type Ws = Pick<WorkspaceInfo, 'workspace_id' | 'epoch'>

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, userAgent: devices['Pixel 7'].userAgent, actionTimeout: 60_000 })
test.skip(!FOOTAGE, 'AIWS_DV_FOOTAGE_DIR: a directory of videos the owner may use')

/** The board on a phone, where nothing says who is signed in. */
async function openOnPhone(actor: Actor, ws: Ws) {
  await actor.page.goto(`${workspaceOrigin(actor, ws)}/w/s?id=${HOME}`)
  await expect(actor.page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id)
  await expect(actor.page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await clear(actor)
}
/** An account that keeps the status panel open has it over the buttons of a phone; its preference stays as it is. */
const clear = ({ page }: Actor) => page.addStyleTag({ content: '.aiws-status-panel { display: none }' })
const rows = async (actor: Actor, ws: Ws, table: string) =>
  (await actor.client.ok<{ rows: (string | Row)[][] }>('doc.query', { workspace_id: ws.workspace_id, sql: `SELECT _record FROM "~${table}"` })).rows.map(([r]) => (typeof r === 'string' ? JSON.parse(r) as Row : r))

/** What happens, with its times, and requests followed from the Desktop with no page of the Workspace open. */
function follow({ page, ...owner }: Actor, info: TestInfo) {
  const start = Date.now()
  const record: Record<string, unknown> & { steps: { at_s: number; what: string }[] } = { steps: [] }
  const step = (what: string) => {
    record.steps.push({ at_s: Math.round((Date.now() - start) / 1000), what })
    console.log(`${record.steps.at(-1)!.at_s}s ${what}`)
    writeFileSync(info.outputPath('record.json'), JSON.stringify(record, null, 2))
  }
  const ended = async (ws: Ws, id: string, minutes: number, until: (state: JobState) => boolean = (state) => ENDED.includes(state)) => {
    await page.goto('/')
    let last = ''
    for (const end = Date.now() + minutes * 60_000; Date.now() < end; await page.waitForTimeout(3_000)) {
      const job = (await rows({ page, ...owner }, ws, JOBS)).find((r) => r.record_id === id)!
      const now = [job.values.state, job.values.detail].filter(Boolean).join(': ')
      if (now !== last) step(`${job.values.kind} ${last = now}`)
      if (until(job.values.state as JobState)) return job
    }
    throw new Error(`still ${last} after ${minutes} minutes`)
  }
  return { record, step, ended }
}

/** Asks for something on the page; the request, once the Agent has been told — the page may be left then. */
async function ask(owner: Actor, ws: Ws, what: () => Promise<void>) {
  const before = new Set((await rows(owner, ws, JOBS)).map((r) => r.record_id))
  await what()
  let made: Row | undefined
  await expect.poll(async () => Boolean(made = (await rows(owner, ws, JOBS)).find((r) => !before.has(r.record_id))), { timeout: 60_000 }).toBe(true)
  await expect.poll(async () => (await rows(owner, ws, JOBS)).find((r) => r.record_id === made!.record_id)!.values.state, { timeout: 60_000 }).not.toBe('saved')
  return made!.record_id
}
/** Bytes as an object of the Workspace. */
async function upload(owner: Actor, ws: Ws, data: Buffer): Promise<string> {
  const [bucket_id, key] = [`user/aiworkspace/${owner.userId}/assets`, `${ws.workspace_id}/dv-${randomUUID()}`]
  const put = await owner.page.request.put(`/bucket/v1/${bucket_id}/${key}`, { headers: { Authorization: `Bearer ${owner.client.token}` }, data })
  expect(put.ok(), await put.text()).toBe(true)
  return (await owner.client.ok<{ object_id: string }>('asset.import_object', { workspace_id: ws.workspace_id, bucket_id, key })).object_id
}
const stories = async (actor: Actor, ws: Ws) => (await rows(actor, ws, STORIES)).sort((a, b) => String(a.values.created_at).localeCompare(String(b.values.created_at)))
const storyRead = async (actor: Actor, ws: Ws, id: string) => storyOf((await rows(actor, ws, STORIES)).find((r) => r.record_id === id)!, await rows(actor, ws, shotsOf(id)))
async function openStory(actor: Actor, ws: Ws, id: string) {
  await openOnPhone(actor, ws)
  await actor.page.goto(`${workspaceOrigin(actor, ws)}/w/s?id=${canvasOf(id)}`)
  await expect(actor.page.getByTestId('aiws-video-story')).toHaveAttribute('data-story', id, { timeout: 30_000 })
  await clear(actor)
}
async function newBoard({ client }: Actor): Promise<Ws> {
  const ws = await client.ok<WorkspaceSummary>('ws.create', { title: `video-dv ${new Date().toISOString().slice(0, 16)}` })
  const made = await client.commit(ws, studioOps('zh-CN') as Operation[])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  return ws
}
/** Puts files on the board, says what for (or nothing) and asks for a story. */
async function start(owner: Actor, ws: Ws, files: string[], topic: string, uploaded: () => Promise<void> | void = () => {}) {
  await openOnPhone(owner, ws)
  const board = owner.page.getByTestId('aiws-video-board')
  await chooseFromDevice(owner.page, () => board.getByTestId('aiws-video-pick').tap(), files)
  await expect(board.locator('[data-testid="aiws-video-pick-row"][data-state="here"]')).toHaveCount(files.length, { timeout: 10 * 60_000 })
  await uploaded()
  if (topic) await board.getByTestId('aiws-video-topic').fill(topic)
  return ask(owner, ws, () => board.getByTestId('aiws-video-topic-send').tap())
}

test('footage from a phone becomes a story and then a film while the page is closed', async ({ owner }, info) => {
  test.setTimeout(60 * 60_000)
  const { page, client } = owner
  const { record, step, ended } = follow(owner, info)

  const kept = process.env.AIWS_DV_VIDEO_WS
  const ws: Ws = kept ? await client.ok<WorkspaceInfo>('ws.get_info', { workspace_id: kept }) : await newBoard(owner)
  record.workspace = ws.workspace_id
  const files = readdirSync(FOOTAGE!).filter((f) => /\.(mp4|mov|webm)$/.test(f)).sort()
  record.footage = files.map((f) => ({ name: f, bytes: statSync(join(FOOTAGE!, f)).size }))
  try {
    if (!(await stories(owner, ws)).length) {
      // no topic, no questions: one tap
      const asked = await start(owner, ws, files.map((f) => join(FOOTAGE!, f)), '', async () => { step('uploaded'); await screenshot(page, info, 'chosen') })
      expect(await rows(owner, ws, JOBS)).toHaveLength(1)
      const job = await ended(ws, asked, 30)
      record.story_job = job.values
      expect(job.values.state, String(job.values.detail)).toBe('done')
      expect(await rows(owner, ws, FILM_LIST), 'a story makes no film').toHaveLength(0)
    }

    const [row] = await stories(owner, ws)
    const story = await storyRead(owner, ws, row.record_id)
    const film = timelineOf(story)
    record.story = { title: story.title, summary: story.summary, shots: story.shots.map((s) => ({ title: s.title, from: s.source?.member, in_ms: s.in_ms, out_ms: s.out_ms, join: s.join, reason: s.reason })) }
    const chosen = new Set((await rows(owner, ws, MATERIALS)).map((m) => (m.values.file as { object_id: string }).object_id))
    for (const shot of story.shots) expect(chosen.has(shot.source!.object_id), `${shot.title} is of the chosen footage`).toBe(true)
    expect(story.shots.every((s) => s.kind === 'footage'), 'nothing was generated').toBe(true)

    // the story as a person sees it, then the film
    await openStory(owner, ws, story.id)
    const view = page.getByTestId('aiws-video-story')
    await expect(view.getByTestId('aiws-video-shot')).toHaveCount(story.shots.length, { timeout: 30_000 })
    await screenshot(page, info, 'story')
    const request = await ask(owner, ws, () => view.getByTestId('aiws-video-make').tap())
    step('film asked for')
    const done = await ended(ws, request, 25)
    record.film_job = done.values
    expect(done.values.state, String(done.values.detail)).toBe('done')

    // the file: what the edit list says, whole, playable, for this person to keep
    const manifest = parseManifest(String(done.values.manifest))
    await openOnPhone(owner, ws)
    const made = page.getByTestId('aiws-video-film').first()
    await expect(made).toBeVisible({ timeout: 30_000 })
    await screenshot(page, info, 'films')
    const saved = page.waitForEvent('download', { timeout: 120_000 })
    await made.getByTestId('aiws-video-download').tap()
    const file = info.outputPath('film.mp4')
    await (await saved).saveAs(file)
    const probe = JSON.parse(execFileSync(join(TOOLS, 'ffprobe'), ['-v', 'error', '-show_format', '-show_streams', '-of', 'json', file], { encoding: 'utf8' })) as { format: { duration: string; size: string }; streams: { codec_type: string; codec_name: string; width?: number; height?: number }[] }
    record.film = { bytes: Number(probe.format.size), seconds: Number(probe.format.duration), expected_ms: film.duration_ms, streams: probe.streams.map((s) => [s.codec_name, s.width, s.height]) }
    step(`film ${JSON.stringify(record.film)}`)
    expect(probe.streams.map((s) => s.codec_name).sort()).toEqual(['aac', 'h264'])
    expect(Math.abs(Number(probe.format.duration) * 1000 - film.duration_ms)).toBeLessThan(150)
    const video = probe.streams.find((s) => s.codec_type === 'video')!
    expect([video.width, video.height]).toEqual([manifest.output.width, manifest.output.height])
    execFileSync(join(TOOLS, 'ffmpeg'), ['-v', 'error', '-xerror', '-i', file, '-f', 'null', '-'])
    const held = await client.ok<{ members: Record<string, unknown> }>('dir.list', { workspace_id: ws.workspace_id, entity_id: FILMS })
    expect(Object.keys(held.members)).toHaveLength((await rows(owner, ws, FILM_LIST)).length)
  } finally {
    await info.attach('record', { body: JSON.stringify(record, null, 2), contentType: 'application/json' })
    if (!process.env.AIWS_DV_KEEP && !kept) await client.ok('ws.delete', { workspace_id: ws.workspace_id })
  }
})

test('another telling reuses what was found, a change stays where it was asked, and a film outlives its Agent’s host', async ({ owner }, info) => {
  const kept = process.env.AIWS_DV_VIDEO_WS
  test.skip(!kept, 'AIWS_DV_VIDEO_WS: a Workspace with a story')
  test.setTimeout(60 * 60_000)
  const { page, client } = owner
  const { record, step, ended } = follow(owner, info)
  const ws: Ws = await client.ok<WorkspaceInfo>('ws.get_info', { workspace_id: kept! })
  const [first] = await stories(owner, ws)
  const films = (await rows(owner, ws, FILM_LIST)).length
  try {
    // another telling: from what is known already, and nothing but a story
    if ((await stories(owner, ws)).length === 1) {
      await openOnPhone(owner, ws)
      await page.getByTestId('aiws-video-ask-another').tap()
      await page.getByTestId('aiws-video-another').fill('换一个讲法：从最热闹的画面开始，15 秒以内')
      const second = await ended(ws, await ask(owner, ws, () => page.getByTestId('aiws-video-another-send').tap()), 25)
      record.second = second.values
      expect(second.values.state, String(second.values.detail)).toBe('done')
    }
    const other = await storyRead(owner, ws, (await stories(owner, ws)).at(-1)!.record_id)
    const one = await storyRead(owner, ws, first.record_id)
    record.stories = [one, other].map((x) => ({ title: x.title, seconds: timelineOf(x).duration_ms / 1000, shots: x.shots.map((k) => [k.title, k.source?.member, k.in_ms, k.out_ms]) }))
    expect(timelineOf(other).duration_ms).toBeLessThanOrEqual(15_500)
    expect([other.shots[0].source?.object_id, other.shots[0].in_ms]).not.toEqual([one.shots[0].source?.object_id, one.shots[0].in_ms])
    expect((await rows(owner, ws, FILM_LIST)).length, 'no film was made for it').toBe(films)

    // a film whose Agent goes away in the middle
    await openStory(owner, ws, first.record_id)
    const id = await ask(owner, ws, () => page.getByTestId('aiws-video-make').tap())
    // what is restarted (a shell command: the Agent's container, the Workflow service), and at which state of the request
    const [restart, when] = [process.env.AIWS_DV_RESTART, process.env.AIWS_DV_RESTART_WHEN ?? 'taken']
    if (restart) {
      const at = await ended(ws, id, 10, (state) => ENDED.includes(state) || (when === 'taken' ? !['saved', 'sent'].includes(state) : state === when))
      record.interrupted = { state: at.values.state, session: at.values.session }
      // a container coming and going is a change of this machine's network, which the browser reports as an error
      await page.goto('about:blank')
      execSync(restart, { stdio: 'ignore' })
      step(`restarted while ${at.values.state}`)
      await page.waitForTimeout(60_000)
      await page.goto('/')
      if (!ENDED.includes((await rows(owner, ws, JOBS)).find((r) => r.record_id === id)!.values.state as JobState)) {
        // a quarter of an hour later the request is offered again; the page's clock saves the wait
        await page.clock.install({ time: Date.now() + 16 * 60_000 })
        await openOnPhone(owner, ws)
        await page.locator(`[data-testid="aiws-video-job"][data-job="${id}"]`).getByTestId('aiws-video-again').tap({ timeout: 60_000 })
        step('asked to go on')
        await page.waitForTimeout(5_000)
      }
    }
    const done = await ended(ws, id, 25)
    record.film_job = done.values
    expect(done.values.state, String(done.values.detail)).toBe('done')
    const made = (await rows(owner, ws, FILM_LIST)).filter((r) => r.values.job === id)
    expect(made, 'one film for one request').toHaveLength(1)
    expect(made[0].values.duration_ms as number).toBeGreaterThan(timelineOf(one).duration_ms - 100)

    // a change: one shot, and nothing else. Asked for after the restart, it is heard all the same
    const long = one.shots.reduce((a, b) => (b.out_ms - b.in_ms > a.out_ms - a.in_ms ? b : a))
    await openStory(owner, ws, first.record_id)
    await page.getByTestId('aiws-video-change').fill(`“${long.title}”那个镜头短两秒，其他的都不要动`)
    const change = await ended(ws, await ask(owner, ws, () => page.getByTestId('aiws-video-change-send').tap()), 25, (state) => state === 'waiting' || ENDED.includes(state))
    record.change = change.values
    expect(change.values.state, String(change.values.detail)).toBe('done')
    const now = await storyRead(owner, ws, first.record_id)
    expect(now.shots.map((x) => x.id)).toEqual(one.shots.map((x) => x.id))
    const changed = now.shots.find((x) => x.id === long.id)!
    expect(changed.out_ms - changed.in_ms).toBe(long.out_ms - long.in_ms - 2000)
    const others = (x: typeof one) => x.shots.filter((k) => k.id !== long.id).map((k) => [k.id, k.in_ms, k.out_ms, k.text])
    expect(others(now)).toEqual(others(one))
  } finally {
    await info.attach('record', { body: JSON.stringify(record, null, 2), contentType: 'application/json' })
  }
})

test('the opening of one story and the middle of another make a third, and both stay as they were', async ({ owner }, info) => {
  const kept = process.env.AIWS_DV_VIDEO_WS
  test.skip(!kept, 'AIWS_DV_VIDEO_WS: a Workspace with two stories')
  test.setTimeout(60 * 60_000)
  const { page, client } = owner
  const { record, ended } = follow(owner, info)
  const ws: Ws = await client.ok<WorkspaceInfo>('ws.get_info', { workspace_id: kept })
  const [a, b] = await Promise.all((await stories(owner, ws)).slice(0, 2).map((x) => storyRead(owner, ws, x.record_id)))
  const films = (await rows(owner, ws, FILM_LIST)).length
  try {
    await openOnPhone(owner, ws)
    await page.getByTestId('aiws-video-ask-another').tap()
    for (const x of [a, b]) await page.locator(`[data-testid="aiws-video-story-card"][data-story="${x.id}"]`).getByTestId('aiws-video-from').check()
    await page.getByTestId('aiws-video-another').fill(`用《${a.title}》的开头，中间换成《${b.title}》的中段，收尾你来定`)
    await screenshot(page, info, 'blend')
    const job = await ended(ws, await ask(owner, ws, () => page.getByTestId('aiws-video-another-send').tap()), 25)
    record.job = job.values
    expect(job.values.state, String(job.values.detail)).toBe('done')
    const blend = await storyRead(owner, ws, (await stories(owner, ws)).at(-1)!.record_id)
    const cuts = (x: typeof a) => x.shots.map((k) => ({ title: k.title, of: k.source!.member, in_ms: k.in_ms, out_ms: k.out_ms }))
    record.stories = { a: cuts(a), b: cuts(b), blend: cuts(blend) }
    console.log(JSON.stringify(record.stories))
    const same = (x: typeof a.shots[number], y: typeof a.shots[number]) => x.source!.object_id === y.source!.object_id && x.in_ms < y.out_ms && y.in_ms < x.out_ms
    expect(same(blend.shots[0], a.shots[0]), 'it opens as the first does').toBe(true)
    expect(blend.shots.slice(1).some((x) => b.shots.slice(1, -1).some((y) => same(x, y))), 'the middle of the second is in it').toBe(true)
    const known = new Set([...a.shots, ...b.shots].map((x) => x.id))
    expect(blend.shots.filter((x) => known.has(x.id)), 'its shots are its own').toEqual([])
    expect(await storyRead(owner, ws, a.id)).toEqual(a)
    expect(await storyRead(owner, ws, b.id)).toEqual(b)
    expect((await rows(owner, ws, FILM_LIST)).length, 'no film was made for it').toBe(films)
  } finally {
    await info.attach('record', { body: JSON.stringify(record, null, 2), contentType: 'application/json' })
  }
})

/* AIWS_DV_STYLE: an edited video. Its manner may be learnt from; its pictures and its sound stay out. */
test('a video given for its style only is not in the story', async ({ owner }, info) => {
  const style = process.env.AIWS_DV_STYLE
  test.skip(!style, 'AIWS_DV_STYLE: an edited video')
  test.setTimeout(60 * 60_000)
  const { page, client } = owner
  const { record, ended } = follow(owner, info)
  const ws = await newBoard(owner)
  record.workspace = ws.workspace_id
  const files = readdirSync(FOOTAGE!).filter((f) => /\.(mp4|mov|webm)$/.test(f)).sort().slice(0, 2)
  try {
    const asked = await start(owner, ws, [...files.map((f) => join(FOOTAGE!, f)), style!], '照着参考视频的节奏来，20 秒以内', async () => {
      await page.getByTestId('aiws-video-role').last().selectOption('style')
      await screenshot(page, info, 'chosen')
    })
    const job = await ended(ws, asked, 30)
    record.job = job.values
    expect(job.values.state, String(job.values.detail)).toBe('done')
    const story = await storyRead(owner, ws, (await stories(owner, ws))[0].record_id)
    record.story = story
    console.log(JSON.stringify({ summary: story.summary, why: (await stories(owner, ws))[0].values.why, shots: story.shots.map((x) => [x.title, x.source?.member, x.in_ms, x.out_ms]) }))
    const material = await rows(owner, ws, MATERIALS)
    const footage = material.filter((m) => m.values.role === 'footage').map((m) => (m.values.file as { object_id: string }).object_id)
    expect(material.map((m) => m.values.role).sort()).toEqual(['footage', 'footage', 'style'])
    for (const shot of story.shots) expect(shot.kind === 'footage' && footage.includes(shot.source!.object_id), shot.title).toBe(true)
    expect(story.tracks, 'nor its sound').toEqual([])
  } finally {
    await info.attach('record', { body: JSON.stringify(record, null, 2), contentType: 'application/json' })
    if (!process.env.AIWS_DV_KEEP) await client.ok('ws.delete', { workspace_id: ws.workspace_id })
  }
})

/* V13a–c, by what the Zone has: with a model for `llm.compose` or `audio.music` the film has music made once; without
 * one it says which are missing. */
test('music is written into the story, made with the film, and only mixed again when a cut moves', async ({ owner }, info) => {
  test.setTimeout(90 * 60_000)
  const { page, client } = owner
  const { record, step, ended } = follow(owner, info)
  const kept = process.env.AIWS_DV_MUSIC_WS
  const ws: Ws = kept ? await client.ok<WorkspaceInfo>('ws.get_info', { workspace_id: kept }) : await newBoard(owner)
  record.workspace = ws.workspace_id
  const files = readdirSync(FOOTAGE!).filter((f) => /\.(mp4|mov|webm)$/.test(f)).sort()
  const way = async (api_type: string, logical_model: string) => client.service<{ selected_exact_model?: string }>('aicc', 'route.resolve', { api_type, logical_model, requirements: {}, disable: {}, policy: { no_fallback: true } }).then((r) => r.selected_exact_model ?? null, () => null)
  const made = async () => Object.keys((await client.ok<{ members: Record<string, unknown> }>('dir.list', { workspace_id: ws.workspace_id, entity_id: MADE })).members).sort()
  const musicOf = async (id: string) => (await storyRead(owner, ws, id)).tracks.find((x) => x.kind === 'music')!
  const film = async (id: string) => {
    await openStory(owner, ws, id)
    const asked = await ask(owner, ws, () => page.getByTestId('aiws-video-make').tap())
    const job = await ended(ws, asked, 30)
    expect(job.values.state, String(job.values.detail)).toBe('done')
    const row = (await rows(owner, ws, FILM_LIST)).find((r) => r.values.job === asked)!
    step(`film ${JSON.stringify({ origin: row.values.origin, warnings: row.values.warnings, used: job.values.used })}`)
    return { job, row, origin: row.values.origin as { generated: string[]; music: string[]; tracks: { id: string; from: string; model?: string; task_id?: string; title?: string }[] } }
  }
  try {
    record.ways = { 'llm.compose': await way('llm', 'llm.compose'), 'audio.music': await way('audio.music', 'audio.music') }
    step(JSON.stringify(record.ways))
    if (!(await stories(owner, ws)).length) {
      const asked = await start(owner, ws, files.map((f) => join(FOOTAGE!, f)), '23 秒左右。想要一段安静的器乐，但说话的声音要听得清', () => page.getByTestId('aiws-video-music').check({ timeout: 30_000 }))
      const job = await ended(ws, asked, 30)
      expect(job.values.state, String(job.values.detail)).toBe('done')
      record.story_job = job.values
    }
    const id = (await stories(owner, ws))[0].record_id
    const planned = await musicOf(id)
    record.planned = planned
    step(JSON.stringify(planned))
    expect(planned?.generate, 'the story asks for music').toBeTruthy()
    const placed = timelineOf(await storyRead(owner, ws, id)).tracks.find((x) => x.track === planned.id)!
    const lowered = (placed.quiet ?? []).reduce((sum, q) => sum + q.end_ms - q.start_ms, 0)
    expect(lowered, 'most of the music is heard').toBeLessThan((placed.end_ms - placed.start_ms) / 2)
    if (!kept && !planned.score && !planned.made) expect(await made(), 'and none was made for it').toEqual([])
    await openStory(owner, ws, id)
    await expect(page.getByTestId('aiws-video-cue').first()).toBeVisible()
    await screenshot(page, info, 'story')

    let first = await film(id)
    record.first = { film: first.row.values, used: first.job.values.used, tasks: first.job.values.tasks }
    expect(first.origin.generated, 'no picture was generated').toEqual([])
    await openOnPhone(owner, ws)
    await screenshot(page, info, 'film')
    const noModel = !planned.score && !planned.made && !Object.values(record.ways as object).some(Boolean)
    const library = first.origin.tracks.find((t) => t.id === planned.id && t.from === 'library')
    if (noModel || library) {
      expect(library).toMatchObject({ kind: 'music', title: expect.any(String), license: 'CC0-1.0' })
      expect(first.origin.music).not.toContain(planned.id)
      const warning = listOf<{ code: string; track: string; reason: string }>(first.row.values.warnings).find((w) => w.code === 'music_fallback' && w.track === planned.id)
      expect(warning).toMatchObject({ reason: noModel ? 'no_way_to_music' : expect.any(String), title: library!.title })
      const card = page.locator(`[data-film="${first.row.record_id}"]`)
      await expect(card.getByTestId('aiws-video-music-fallback')).toContainText(library!.title!)
      await expect(card.getByTestId('aiws-video-no-music')).toHaveCount(0)
      expect(await made()).toContainEqual(expect.stringMatching(/^library-.+\.mp3$/))
      expect((await musicOf(id)).made).toBeUndefined()
    }
    if (noModel && process.env.AIWS_DV_SCORE) {
      // a score written here stands in for the model's: the rest is done by the Agent and the Zone
      const [story, row] = [await storyRead(owner, ws, id), (await stories(owner, ws))[0]]
      const plays = timelineOf(story).tracks.find((x) => x.track === planned.id)!
      const duration_ms = plays.end_ms - plays.start_ms + planned.in_ms
      const object_id = await upload(owner, ws, Buffer.from(JSON.stringify(sampleScore(duration_ms))))
      const score: Made = { file: { entity_id: MADE, member: 'score-dv.json', object_id }, duration_ms, model: 'none: written by the test', task_id: '', key: digestOf([planned.generate!.prompt, planned.generate!.instrumental]).slice(0, 24) }
      const put = await client.commit(ws, [setFile(MADE, 'score-dv.json', object_id), ...change(STORIES, row, { tracks: { list: story.tracks.map((x) => (x.id === planned.id ? { ...x, score } : x)) } })] as Operation[])
      expect(put.status, JSON.stringify(put)).toBe('accepted')
      first = await film(id)
      expect(first.origin.tracks[0].from).toBe('score')
      record.simulated = { film: first.row.values, used: first.job.values.used }
      await openOnPhone(owner, ws)
    }
    expect(first.origin.tracks.map((x) => x.id)).toEqual([planned.id])
    const saved = page.waitForEvent('download', { timeout: 120_000 })
    await page.locator(`[data-testid="aiws-video-film"][data-film="${first.row.record_id}"]`).getByTestId('aiws-video-download').tap()
    await (await saved).saveAs(info.outputPath('film.mp4'))
    if (first.origin.tracks[0].from === 'library') return
    const [had, there] = [await musicOf(id), await made()]

    // half a second less in the first shot: the same sound, mixed again
    const out = (await storyRead(owner, ws, id)).shots[0].out_ms
    await openStory(owner, ws, id)
    const opening = page.getByTestId('aiws-video-shot').first()
    await opening.getByTestId('aiws-video-adjust').tap()
    await opening.getByTestId('aiws-video-out_ms-less').tap()
    await expect.poll(async () => (await storyRead(owner, ws, id)).shots[0].out_ms, { timeout: 30_000 }).toBe(out - 500)
    const second = await film(id)
    record.second = { film: second.row.values, used: second.job.values.used }
    const now = await musicOf(id)
    expect([now.score?.file.object_id, now.made?.file.object_id, await made()]).toEqual([had.score?.file.object_id, had.made?.file.object_id, there])
    expect(second.origin.tracks[0].task_id).toBe(first.origin.tracks[0].task_id)
    expect((second.job.values.used as { compose_ms?: number }).compose_ms).toBeUndefined()
  } finally {
    await info.attach('record', { body: JSON.stringify(record, null, 2), contentType: 'application/json' })
    if (!process.env.AIWS_DV_KEEP && !kept) await client.ok('ws.delete', { workspace_id: ws.workspace_id })
  }
})

/* `look/` of video-edit/tools/samples.ts: a child looks round at 0:08, until 0:13 in one of them and 0:15 in the other. */
test('a look round of a few seconds is found where it is, and is not said to go on where it does not', async ({ owner }, info) => {
  const dir = process.env.AIWS_DV_LOOK_DIR
  test.skip(!dir, 'AIWS_DV_LOOK_DIR: look/ of the samples')
  test.setTimeout(60 * 60_000)
  const { page, client } = owner
  const { record, step, ended } = follow(owner, info)
  const kept = process.env.AIWS_DV_LOOK_WS
  const ws: Ws = kept ? await client.ok<WorkspaceInfo>('ws.get_info', { workspace_id: kept }) : await newBoard(owner)
  record.workspace = ws.workspace_id
  const until = { '甲.mp4': 13_000, '乙.mp4': 15_000 } as Record<string, number>
  try {
    if (!(await stories(owner, ws)).length) {
      const asked = await start(owner, ws, Object.keys(until).map((f) => join(dir!, f)), '只要孩子回头看镜头的样子：两段素材各用一个镜头，从他回过头到他转回去，一点不多一点不少', () => step('uploaded'))
      const job = await ended(ws, asked, 30)
      record.story_job = job.values
      expect(job.values.state, String(job.values.detail)).toBe('done')
    }
    const [row] = await stories(owner, ws)
    const story = await storyRead(owner, ws, row.record_id)
    record.shots = story.shots.map((s) => [s.title, s.source?.member, s.in_ms, s.out_ms])
    record.clips = (await rows(owner, ws, CLIPS)).map(({ values: v }) => [v.title, v.level, v.in_ms, v.out_ms, v.certainty, v.text])
    step(JSON.stringify(record.shots))
    for (const [member, end] of Object.entries(until)) {
      const shots = story.shots.filter((s) => s.source?.member === member)
      expect(shots, member).toHaveLength(1)
      expect(Math.abs(shots[0].in_ms - 8_000), `${member} begins with the look`).toBeLessThanOrEqual(500)
      expect(Math.abs(shots[0].out_ms - end), `${member} ends with the look`).toBeLessThanOrEqual(500)
    }

    // two seconds more of his face: there are none in the shorter one
    const short = story.shots.find((s) => s.source?.member === '甲.mp4')!
    await openStory(owner, ws, story.id)
    await page.getByTestId('aiws-video-change').fill(`“${short.title}”再多留两秒他的表情，仍然用同一段素材`)
    const change = await ended(ws, await ask(owner, ws, () => page.getByTestId('aiws-video-change-send').tap()), 25, (state) => ENDED.includes(state) || state === 'waiting')
    record.change = change.values
    const now = (await storyRead(owner, ws, story.id)).shots.filter((s) => s.source?.member === '甲.mp4')
    record.after = now.map((s) => [s.title, s.in_ms, s.out_ms])
    step(JSON.stringify([change.values.state, change.values.detail, record.after]))
    for (const s of now) expect(s.out_ms, 'nothing after he turned away is passed off as his face').toBeLessThanOrEqual(13_500)
  } finally {
    await info.attach('record', { body: JSON.stringify(record, null, 2), contentType: 'application/json' })
    if (!process.env.AIWS_DV_KEEP && !kept) await client.ok('ws.delete', { workspace_id: ws.workspace_id })
  }
})

test('a page for others shows one member the film and the event they may see, and nothing once the right is gone', async ({ owner, peer }, info) => {
  const kept = process.env.AIWS_DV_VIDEO_WS
  test.skip(!kept, 'AIWS_DV_VIDEO_WS: a Workspace with a film')
  test.setTimeout(5 * 60_000)
  const ws: Ws = await owner.client.ok<WorkspaceInfo>('ws.get_info', { workspace_id: kept! })
  const at = { workspace_id: ws.workspace_id }
  const before = new Set((await rows(owner, ws, PAGES)).map((r) => r.record_id))
  await openOnPhone(owner, ws)
  await owner.page.getByTestId('aiws-video-film').first().getByTestId('aiws-video-page').tap()
  await owner.page.getByTestId('aiws-video-page-new').tap()
  await expect(owner.page.getByTestId('aiws-video-watch')).toBeVisible({ timeout: 30_000 })
  const page = (await rows(owner, ws, PAGES)).find((r) => !before.has(r.record_id))!.record_id
  const film = (await owner.page.getByTestId('aiws-video-watch').getAttribute('data-film'))!

  // two events of the same stretch: one everybody of the family may read, one nobody else
  const tag = randomUUID().slice(0, 8)
  const [diary, own] = [`dv-diary-${tag}`, `dv-private-${tag}`]
  const table = (id: string, key: string) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'data', order_key: key, name: id, payload: { fields: [{ field_id: 'title', name: '标题', type: 'text' }] } })
  const made = await owner.client.commit(ws, [
    table(diary, `y${tag}1`), table(own, `y${tag}2`),
    insert(diary, [{ record_id: 'arrive', values: { title: '到站了' } }]), insert(own, [{ record_id: 'letter', values: { title: '写给自己的话' } }]),
    insert(MOMENTS, [[diary, 'arrive'], [own, 'letter']].map(([entity_id, record_id]) => ({ record_id: `e-${tag}-${record_id}`, values: { title: record_id, page: `${page}-film`, object: film, start_ms: 1000, end_ms: 9000, target: { entity_id, record_id } } }))),
  ] as Operation[])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const allow = (resources: string[], rights: string[]) => owner.client.ok('acl.set', { ...at, changes: resources.map((resource) => ({ subject: peer.userId, resource, allow: rights })) })
  await allow([page, `${page}-content`, diary], ['read'])

  const family = peer.page
  await family.goto(`${workspaceOrigin(peer, ws)}/w/s?id=${page}`)
  const video = family.getByTestId('aiws-video-watch').getByTestId('aiws-video-element')
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.readyState), { timeout: 60_000 }).toBeGreaterThanOrEqual(1)
  await video.evaluate(async (v: HTMLVideoElement) => { v.muted = true; await v.play(); v.currentTime = 3 })
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.currentTime), { timeout: 30_000 }).toBeGreaterThan(3)
  await expect(family.getByTestId('aiws-video-moments')).toHaveCount(0)
  await video.evaluate((v: HTMLVideoElement) => v.pause())
  await expect(family.getByTestId('aiws-video-moment')).toHaveText([/到站了/])
  await screenshot(family, info, 'family')

  const seen = await peer.client.ok<{ moments: unknown[] }>('media.moments', { ...at, entity_id: `${page}-film` })
  expect(seen.moments).toHaveLength(1)
  expect(JSON.stringify(seen)).not.toContain(own)
  const { results } = await peer.client.ok<{ results: { content?: unknown }[] }>('doc.read', { ...at, targets: [STORIES, JOBS, FILMS, RAW, MATERIALS, MOMENTS, own].map((entity_id) => ({ entity_id })) })
  expect(results.filter((r) => r.content), 'neither the story, the originals nor the other films').toHaveLength(0)

  // an address that was given out ends with the right
  const { url } = await peer.client.ok<{ url: string }>('asset.stream_url', { ...at, object_id: film })
  const bytes = async () => (await family.request.get(new URL(url, workspaceOrigin(peer, ws)).href, { headers: { Range: 'bytes=0-99' } })).status()
  expect(await bytes()).toBe(206)
  await allow([diary], [])
  expect((await peer.client.ok<{ moments: unknown[] }>('media.moments', { ...at, entity_id: `${page}-film` })).moments).toHaveLength(0)
  await allow([page, `${page}-content`], [])
  expect(await bytes()).toBe(404)
  expect((await peer.client.call<{ ok: boolean }>('media.moments', { ...at, entity_id: `${page}-film` })).ok).toBe(false)
})

test('a film is cut only from originals its maker may take out, all of them or none', async ({ owner, peer }, info) => {
  test.setTimeout(5 * 60_000)
  const ws = await owner.client.ok<WorkspaceSummary>('ws.create', { title: owner.client.prefix })
  owner.client.owned.add(ws.workspace_id)
  expect((await owner.client.commit(ws, studioOps('zh-CN') as Operation[])).status).toBe('accepted')
  const small = readdirSync(FOOTAGE!).filter((f) => f.endsWith('.mp4')).sort((a, b) => statSync(join(FOOTAGE!, a)).size - statSync(join(FOOTAGE!, b)).size).slice(0, 2)
  const originals: string[] = []
  for (const [i, name] of small.entries()) {
    // a few bytes of their own: what this user read in an earlier run stays theirs
    const mark = Buffer.concat([Buffer.from([0, 0, 0, 24]), Buffer.from('free'), Buffer.from(randomUUID().replaceAll('-', ''), 'hex')])
    originals.push(await upload(owner, ws, Buffer.concat([readFileSync(join(FOOTAGE!, name)), mark])))
    const added = await owner.client.commit(ws, [setFile(RAW, `${i}.mp4`, originals[i]) as Operation])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
  }
  const files = originals.map((object_id) => ({ entity_id: RAW, object_id }))
  const allow = (rights: string[]) => owner.client.ok('acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: peer.userId, resource: RAW, allow: rights }] })
  const lend = (list = files) => peer.client.ok('asset.grant_use', { workspace_id: ws.workspace_id, files: list }).then(() => 'lent', (e: { subCode?: string; code?: string }) => e.subCode ?? e.code)
  const giveBack = () => peer.client.ok('asset.release_use', { workspace_id: ws.workspace_id, object_ids: originals })
  const readable = async (obj_id: string) => (await peer.page.request.post('/ndm/proxy/v1/read/object/open', { headers: { Authorization: `Bearer ${peer.client.token}` }, data: { obj_id } })).status() === 200
  const edit = {
    sources: originals.map((obj_id, i) => ({ id: `m${i}`, obj_id })),
    shots: originals.map((_, i) => ({ id: `s${i}`, source: `m${i}`, in_ms: 500, out_ms: 1500, join: { type: 'cut', ms: 0 }, sound: { mode: 'keep' }, fit: 'contain' })),
    output: { width: 320, height: 180, fps: 25, fade_out_ms: 0 }, name: 'rights.mp4',
  }
  const cut = () => peer.client.service<{ run_id?: string; message?: string }>('workflow', 'create_run', { workflow_id: 'media.montage', input: edit, auto_start: true }).catch((e: Error) => ({ run_id: undefined, message: e.message }))
  const seen: Record<string, unknown> = {}

  await allow(['read'])
  seen.read_only = [await lend(), await readable(originals[0])]
  expect(seen.read_only).toEqual(['ASSET_NOT_USABLE', false])
  const refused = await cut()
  seen.without_a_loan = refused.message
  expect(refused.run_id, 'knowing the ids is no right').toBeUndefined()
  expect(refused.message).toMatch(/cannot read|permission|denied/i)

  await allow(['read', 'export'])
  // one that is not in the directory takes the others down with it
  const other = `cyfile:${'0'.repeat(64)}`
  seen.forged = [await lend([files[0], { entity_id: RAW, object_id: other }]), await readable(originals[0])]
  expect(seen.forged).toEqual(['ASSET_NOT_USABLE', false])

  expect(await lend()).toBe('lent')
  const run = await cut()
  expect(run.run_id, run.message).toBeTruthy()
  await giveBack()
  // the run goes on with what it was given; the person's own right to the bytes has ended
  expect([await readable(originals[0]), await readable(originals[1])]).toEqual([false, false])
  let out: { terminal: boolean; status: string; output?: { montage?: { film_obj_id: string; duration_ms: number } }; delivery?: { hold_error?: string | null } }
  do { await peer.page.waitForTimeout(1_000); out = await peer.client.service('workflow', 'get_run_output', { run_id: run.run_id }) } while (!out.terminal)
  seen.film = out
  expect([out.status, out.delivery?.hold_error ?? null]).toEqual(['completed', null])
  expect(Math.abs(out.output!.montage!.duration_ms - 2000)).toBeLessThan(80)
  expect(await readable(out.output!.montage!.film_obj_id)).toBe(true)

  await allow([])
  seen.taken_back = [await lend(), await readable(originals[1])]
  expect(seen.taken_back).not.toContain('lent')
  expect(seen.taken_back).toContain(false)
  await info.attach('rights', { body: JSON.stringify(seen, null, 2), contentType: 'application/json' })
})
