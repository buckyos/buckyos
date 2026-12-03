import { expect, test, type BrowserContext, type Page } from '@playwright/test'

/**
 * HomeStation × AI Workspace (notepads/homestation-ui-improve-todo.md P3, P8): a workspace or canvas as a work card.
 * The Desktop runs on its mock runtime; AI Workspace has no mock backend, so these specs turn on its dev override and
 * answer its kRPC (`/kapi/aiworkspace`, the asset route, `/kapi/workflow`) here.
 */

const WS = 'ws_2611abcd'
/** The workspace host on the dev server's own port (`*.localhost` resolves to it). */
const base = () => `http://aiws-2611abcd.localhost:${new URL(test.info().project.use.baseURL!).port}`
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64')
const PKG_ID = `cyfile:${'0a'.repeat(32)}`
const SHOT_ID = `cyfile:${'0b'.repeat(32)}`
const CONTENT_ID = `sha256:${'0c'.repeat(32)}`
const BODY = 'Spring in Kyoto starts with the plum trees in Kitano Tenmangu, weeks before the cherries. We walked the Philosopher’s Path at dawn and had it to ourselves.'

type Entity = Record<string, unknown>
const envelope = (e: Entity): Entity => ({ schema_version: 1, scope: 'shared', deleted: false, content_rev: 1, meta_rev: 1, life_rev: 1, write_policy: 'open', capabilities: ['read', 'export'], name: null, ...e })

interface Fake {
  /** The workspace's settings cover. */
  cover?: boolean
  /** `print.package` answers after this many ms (a failure), so the cover can be skipped meanwhile. */
  printDelayMs?: number
  /** `print.package` and `media.page` make a snapshot; the request each got. */
  snapshot?: { pkg?: Record<string, unknown>; run?: Record<string, unknown> }
  /** Without a page address (a deployment without workspace hosts). */
  noPage?: boolean
  /** What the specs saw. */
  calls: string[]
}

function outline(): Entity[] {
  return [
    envelope({ entity_id: 'sf-board', type_id: 'buckyos.container', kind: 'surface', parent_id: 'surfaces', order_key: 'a', title: 'Mood board', layout: { mode: 'free' } }),
    envelope({ entity_id: 'fold', type_id: 'buckyos.container', kind: 'folder', parent_id: 'surfaces', order_key: 'b', title: 'Drafts' }),
    envelope({ entity_id: 'sf-read', type_id: 'buckyos.container', kind: 'surface', parent_id: 'fold', order_key: 'a', title: 'Kyoto in spring', layout: { mode: 'flow' } }),
    envelope({ entity_id: 'cell-1', type_id: 'buckyos.cell', parent_id: 'sf-read', order_key: 'a', view_type: 'richtext', source_id: 'doc-1' }),
  ]
}

async function fakeAiws(context: BrowserContext, fake: Fake) {
  await context.addInitScript(() => window.localStorage.setItem('aiworkspace.dev', JSON.stringify({ token: 'tok-alice' })))
  const info = () => ({
    ok: true, workspace_id: WS, title: 'Travel notes', epoch: 'e1', head_seq: 3, capabilities: ['read', 'export', 'manage'], owner: true,
    public_base: fake.noPage ? null : base(), ...(fake.cover ? { settings: { cover: { object_id: 'cover-1', media_type: 'image/png', size: PNG.length } } } : { settings: {} }),
  })
  const answer = async (method: string, params: Record<string, unknown>): Promise<unknown> => {
    fake.calls.push(method)
    switch (method) {
      case 'ws.list': return { ok: true, workspaces: [{ workspace_id: WS, title: 'Travel notes', epoch: 'e1', head_seq: 3, capabilities: ['read'], updated_at: '2026-11-27T10:00:00.000Z', cover: fake.cover ? { workspace_id: WS, object_id: 'cover-1', media_type: 'image/png' } : null }] }
      case 'ws.get_info': return info()
      case 'doc.outline': return { ok: true, entities: outline() }
      case 'doc.read': return { ok: true, results: (params.targets as { entity_id: string }[]).map(({ entity_id }) => ({ ok: true, ...envelope({ entity_id, type_id: 'buckyos.richtext' }), head_seq: 3, content: { editor_schema: 'v1', blocks: {}, content: { type: 'doc', content: [
        { type: 'heading', attrs: { level: 1 }, content: [{ type: 'text', text: 'Kyoto in spring' }] },
        { type: 'paragraph', content: [{ type: 'text', text: BODY }] },
      ] } } })) }
      case 'print.package':
        await new Promise(resolve => setTimeout(resolve, fake.printDelayMs ?? 0))
        if (fake.snapshot) {
          fake.snapshot.pkg = params
          return { ok: true, obj_id: PKG_ID, size: 4096, job: {}, issues: [] }
        }
        return { ok: false, error: { code: 'UNAVAILABLE', retryable: true, detail: 'no renderer in this spec' } }
      case 'ws.create':
        fake.calls.push(`created ${params.title}`)
        return { ok: true, workspace_id: 'ws_2611long', title: params.title, epoch: 'e1', head_seq: 0, capabilities: ['read', 'manage'] }
      case 'doc.commit': return { status: 'accepted', commit_id: 'c1', seq: 1 }
      default: return { ok: false, error: { code: 'NOT_FOUND', retryable: false, detail: method } }
    }
  }
  await context.route(/\/kapi\/aiworkspace(\/.*)?$/, async route => {
    const url = new URL(route.request().url())
    if (url.pathname.includes('/asset/')) {
      fake.calls.push(`asset ${url.pathname.split('/asset/')[1]}`)
      await route.fulfill({ status: 200, contentType: 'image/png', body: PNG })
      return
    }
    const { method, params } = route.request().postDataJSON() as { method: string; params: Record<string, unknown> }
    await route.fulfill({ contentType: 'application/json', body: JSON.stringify({ result: await answer(method, params) }) }).catch(() => {})
  })
  if (!fake.snapshot) return
  const shot = fake.snapshot
  // the Workflow's `media.page` as the print specs answer it, its PNG read back from NDM
  await context.route('**/kapi/workflow', async route => {
    const { method, params } = route.request().postDataJSON() as { method: string; params: Record<string, unknown> }
    fake.calls.push(`workflow ${method}`)
    const ok = (result: Record<string, unknown>) => route.fulfill({ json: { result: { ok: true, ...result } } })
    if (method === 'create_run') { shot.run = params.input as Record<string, unknown>; return ok({ run_id: 'run-1', status: 'created' }) }
    if (method === 'start_run') return ok({ run_id: 'run-1', status: 'running' })
    if (method === 'get_run_output') return ok({ run_id: 'run-1', status: 'completed', terminal: true, node_errors: {}, run_error: null, output: { page_snapshot: { image_obj_id: SHOT_ID, image_content_id: CONTENT_ID, width: 842, height: 1123 } }, delivery: { artifacts: [SHOT_ID], held: 1 } })
    return ok({})
  })
  await context.route('**/ndm/v1/store/get_object', route => route.fulfill({ json: { obj_id: SHOT_ID, obj_data: JSON.stringify({ name: 'page.png', size: PNG.length, content: CONTENT_ID }) } }))
  await context.route('**/ndm/proxy/v1/read/object/open', route => route.fulfill({ status: 200, contentType: 'image/png', body: PNG }))
}

/** A module of the app, run in the page (Vite serves the sources). */
function inPage<T>(page: Page, path: string, body: string): Promise<T> {
  return page.evaluate(`import(${JSON.stringify(path)}).then(async (m) => { ${body} })`) as Promise<T>
}

const composeOf = (link: { url: string; title: string }, surfaceId?: string) => ({ link, category: 'work', work: { workspaceId: WS, ...(surfaceId ? { surfaceId } : {}) } })

test.describe('HomeStation × AI Workspace', () => {
  test('the work card: canonical address, title, summary from the page text, the workspace cover first', async ({ page, context }) => {
    const fake: Fake = { calls: [] }
    await fakeAiws(context, fake)
    await page.goto('/homestation')
    await expect(page.getByTestId('homestation')).toBeVisible()
    const cards = await inPage<{ canvases: unknown; whole: unknown; canvas: unknown; free: unknown }>(page, '/src/app/aiworkspace/ui/homestation/work.ts', `
      const client = m.workClient()
      const work = await m.openWork(client, ${JSON.stringify(WS)})
      return { canvases: m.workCanvases(work), whole: await m.describeWork(work, null), canvas: await m.describeWork(work, 'sf-read'), free: await m.describeWork(work, 'sf-board') }
    `)
    expect(cards.canvases).toEqual([{ surfaceId: 'sf-board', title: 'Mood board', mode: 'free' }, { surfaceId: 'sf-read', title: 'Kyoto in spring', mode: 'flow' }])
    const summary = `${[...BODY].slice(0, 119).join('').trimEnd()}…`
    expect(cards.whole).toEqual({ url: `${base()}/travel-notes`, title: 'Travel notes', summary, cover: null })
    expect(cards.canvas).toEqual({ url: `${base()}/travel-notes/kyoto-in-spring?id=sf-read`, title: 'Kyoto in spring', summary, cover: null })
    // a free canvas has no text of its own: the workspace title says where it is
    expect(cards.free).toEqual({ url: `${base()}/travel-notes/mood-board?id=sf-board`, title: 'Mood board', summary: 'Travel notes', cover: null })
    // a free canvas without a presentation path has no snapshot: nothing is rendered
    const shot = await inPage<boolean>(page, '/src/app/aiworkspace/ui/homestation/work.ts', `
      const work = await m.openWork(m.workClient(), ${JSON.stringify(WS)})
      return (await m.canvasSnapshot(work, 'sf-board', new AbortController().signal)) === null
    `)
    expect(shot).toBe(true)
    expect(fake.calls).not.toContain('print.package')
  })

  test('without a workspace cover: a snapshot of the flow page rendered the way printing does, stored as the cover', async ({ page, context }) => {
    const fake: Fake = { calls: [], snapshot: {} }
    await fakeAiws(context, fake)
    await page.goto('/homestation')
    await expect(page.getByTestId('homestation')).toBeVisible()
    const made = await inPage<{ card: { url: string; title: string; cover?: string }; phases: string[] }>(page, '/src/app/homestation/publish/aiws/source.ts', `
      const { createHomeStationStore } = await import('/src/app/homestation/mock/store.ts')
      const phases = []
      const card = await m.makeWorkCard(await m.connectAiws(), { workspaceId: ${JSON.stringify(WS)}, surfaceId: 'sf-read' }, createHomeStationStore(), new AbortController().signal, (p) => phases.push(p))
      return { card, phases }
    `)
    expect(made.phases).toEqual(['meta', 'snapshot', 'upload'])
    expect(made.card).toMatchObject({ url: `${base()}/travel-notes/kyoto-in-spring?id=sf-read`, title: 'Kyoto in spring' })
    expect(made.card.cover).toBeTruthy()
    // the first page of the flow canvas on a 3:4 page, its viewport that page at 96 dpi
    expect(fake.snapshot?.pkg).toMatchObject({ workspace_id: WS, surface_id: 'sf-read', paper: { name: '4:3', width_mm: 222.75, height_mm: 297 } })
    expect(fake.snapshot?.pkg).not.toHaveProperty('path_id')
    expect(fake.snapshot?.run).toEqual({ obj_id: PKG_ID, output: 'png', viewport_width: 842, viewport_height: 1123, scale: 1, wait_ready: 'window.__AIWS_PRINT_READY__ === true' })
  })

  test('“Publish to HomeStation” in a Desktop window: the composer opens with the card and the workspace cover', async ({ page, context }) => {
    const fake: Fake = { calls: [], cover: true }
    await fakeAiws(context, fake)
    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.goto('/?scenario=normal')
    await expect(page.getByTestId('desktop-taskbar')).toBeAttached()
    // what AI Workspace sends: the address and title it knows; HomeStation makes the rest from the reference
    await inPage(page, '/src/sysdlg/shareTargets.ts', `m.composeInHomeStation(${JSON.stringify(composeOf({ url: `${base()}/travel-notes/kyoto-in-spring?id=sf-read`, title: 'Sent title' }, 'sf-read'))}, null)`)
    const hs = page.getByTestId('window-homestation')
    const link = hs.getByTestId('hs-publish-link')
    await expect(link).toBeVisible()
    await expect(link).toHaveAttribute('data-category', 'work')
    await expect(link.locator('.hs-compose-link-cover')).toHaveCount(1)
    await expect(link.getByLabel('Card title')).toHaveValue('Kyoto in spring')
    await expect(link).toContainText(`${base()}/travel-notes/kyoto-in-spring?id=sf-read`)
    expect(fake.calls).toContain(`asset ${WS}/cover-1`)
    expect(fake.calls).not.toContain('print.package')
  })

  test('a phone gets the work from HomeStation’s address; skipping the cover keeps the card', async ({ page, context }) => {
    const fake: Fake = { calls: [], printDelayMs: 20_000 }
    await fakeAiws(context, fake)
    await page.setViewportSize({ width: 390, height: 844 })
    const compose = composeOf({ url: `${base()}/travel-notes/kyoto-in-spring?id=sf-read`, title: 'Sent title' }, 'sf-read')
    await page.goto(`/homestation?compose=${encodeURIComponent(JSON.stringify(compose))}`)
    const making = page.getByTestId('hs-aiws-making')
    await expect(making).toHaveAttribute('data-phase', 'snapshot')
    await page.screenshot({ path: test.info().outputPath('phone-making.png') })
    await page.getByTestId('hs-aiws-skip-cover').click()
    const link = page.getByTestId('hs-publish-link')
    await expect(link.getByLabel('Card title')).toHaveValue('Kyoto in spring')
    await expect(link).toHaveAttribute('data-category', 'work')
    await expect(link.locator('.hs-compose-link-cover')).toHaveCount(0)
    expect(fake.calls).toContain('print.package')
    // a reload doesn't start the same post again
    expect(new URL(page.url()).searchParams.get('compose')).toBeNull()
  })

  test('AI Workspace out of reach: the composer still opens with what AI Workspace sent', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    const compose = composeOf({ url: `${base()}/travel-notes`, title: 'Travel notes' })
    await page.goto(`/homestation?compose=${encodeURIComponent(JSON.stringify(compose))}`)
    await expect(page.getByTestId('hs-aiws-make-failed')).toBeVisible()
    await page.getByRole('button', { name: 'Continue without it' }).click()
    await expect(page.getByTestId('hs-publish-link').getByLabel('Card title')).toHaveValue('Travel notes')
  })

  test('what AI Workspace hands over, and where it opens HomeStation from a workspace page', async ({ page, context }) => {
    await fakeAiws(context, { calls: [] })
    await page.goto('/homestation')
    await expect(page.getByTestId('homestation')).toBeVisible()
    const sent = await inPage<{ canvas: unknown; whole: unknown; none: unknown }>(page, '/src/app/aiworkspace/ui/homestation/publish.ts', `
      const info = { workspace_id: ${JSON.stringify(WS)}, title: 'Travel notes', public_base: ${JSON.stringify(base())} }
      const surface = { entity_id: 'sf-read', title: 'Kyoto in spring' }
      return { canvas: m.homeStationCompose(info, surface), whole: m.homeStationCompose(info, null), none: m.homeStationCompose({ ...info, public_base: null }, surface) }
    `)
    expect(sent.canvas).toEqual(composeOf({ url: `${base()}/travel-notes/kyoto-in-spring?id=sf-read`, title: 'Kyoto in spring' }, 'sf-read'))
    expect(sent.whole).toEqual(composeOf({ url: `${base()}/travel-notes`, title: 'Travel notes' }))
    expect(sent.none).toBeNull()
    // from a workspace's own origin: HomeStation's page on the Zone host, in a new tab, starts that post
    const popup = context.waitForEvent('page')
    await inPage(page, '/src/sysdlg/shareTargets.ts', `m.composeInHomeStation(${JSON.stringify(sent.whole)}, location.origin)`)
    const tab = await popup
    await expect(tab.getByTestId('hs-publish-link').getByLabel('Card title')).toHaveValue('Travel notes')
  })

  test('the long-read starting point: one flow page with a rich text Block headed by the title', async ({ page, context }) => {
    const fake: Fake = { calls: [] }
    await fakeAiws(context, fake)
    await page.goto('/homestation')
    await expect(page.getByTestId('homestation')).toBeVisible()
    const made = await inPage<{ id: string; ops: { op: string; type_id?: string; parent_id?: string; payload?: Record<string, unknown> }[] }>(page, '/src/app/aiworkspace/ui/homestation/work.ts', `
      const demos = await import('/src/app/aiworkspace/api/demos.ts')
      return { id: await m.createLongRead(m.workClient(), 'Kyoto in spring'), ops: demos.longReadCommits('Kyoto in spring').flatMap((c) => c.operations) }
    `)
    expect(made.id).toBe('ws_2611long')
    expect(fake.calls).toEqual(['ws.create', 'created Kyoto in spring', 'doc.commit'])
    const surface = made.ops.find(op => op.payload?.kind === 'surface')
    expect(surface?.payload).toMatchObject({ layout: { mode: 'flow' }, title: 'Kyoto in spring' })
    const text = made.ops.find(op => op.type_id === 'buckyos.richtext')
    expect(text?.parent_id).toBe(`${surface?.payload?.content_folder_id}`)
    expect(JSON.stringify(text?.payload)).toContain('"type":"heading"')
    expect(made.ops.filter(op => op.type_id === 'buckyos.cell')).toHaveLength(1)
  })

  test('“Attach an AI workspace”: a workspace, then one of its canvases; the card carries the workspace cover', async ({ page, context }) => {
    const fake: Fake = { calls: [], cover: true }
    await fakeAiws(context, fake)
    await page.setViewportSize({ width: 1440, height: 900 })
    await page.goto('/homestation?new=post')
    await page.getByTestId('hs-publish-attach-work').click()
    const picker = page.getByTestId('hs-aiws-picker')
    const work = picker.getByTestId('hs-aiws-work')
    await expect(work).toHaveCount(1)
    await expect(work).toContainText('Travel notes')
    await expect(work.locator('img')).toHaveCount(1)
    await expect(picker).toContainText('readers without access see its no-access page')
    await work.click()
    await expect(picker.getByTestId('hs-aiws-whole')).toContainText('All its canvases (2)')
    await expect(picker.getByTestId('hs-aiws-canvas')).toHaveText([/Mood board\s*Canvas/, /Kyoto in spring\s*Page/])
    // back and forth keeps the way
    await picker.getByTestId('hs-aiws-back').click()
    await picker.getByTestId('hs-aiws-work').click()
    await picker.getByTestId('hs-aiws-canvas').filter({ hasText: 'Kyoto in spring' }).click()
    await expect(picker).toBeHidden()
    const link = page.getByTestId('hs-publish-link')
    await expect(link).toHaveAttribute('data-category', 'work')
    await expect(link.getByLabel('Card title')).toHaveValue('Kyoto in spring')
    await expect(link).toContainText(`${base()}/travel-notes/kyoto-in-spring?id=sf-read`)
    await expect(link.locator('.hs-compose-link-cover')).toHaveCount(1)
  })

  test('the work list shows a cover as the Pipeline’s still of its icon, not the whole picture; the card still copies the original', async ({ page, context }) => {
    const fake: Fake = { calls: [], cover: true }
    await fakeAiws(context, fake)
    await context.addInitScript(() => Object.assign(window, { __mockPreviewPlans: { cover: ['thumbnail'] } }))
    await page.setViewportSize({ width: 390, height: 844 })
    await page.goto('/homestation?new=post')
    await expect(page.getByTestId('hs-publish-attach-work')).toBeVisible()
    await page.evaluate(async () => {
      const providers = '/src/components/preview/provider.ts'
      const media = '/src/components/preview/mediaTypes.ts'
      const { ensurePreviewProvider, registerPreviewProvider } = await import(providers) as typeof import('../../../src/components/preview/provider')
      const { thumbnailEdge } = await import(media) as typeof import('../../../src/components/preview/mediaTypes')
      const base = await ensurePreviewProvider()
      const asked: string[] = []
      Object.assign(window, { __asked: asked })
      registerPreviewProvider({ ...base, ensurePreviewWork: (request) => {
        asked.push(`${request.source.displayName}@${thumbnailEdge(request.targetProfile.viewport)}`)
        return base.ensurePreviewWork(request)
      } })
    })
    await page.getByTestId('hs-publish-attach-work').click()
    const icon = page.getByTestId('hs-aiws-picker').getByTestId('hs-aiws-work').locator('img')
    await expect(icon).toHaveAttribute('data-thumb', 'pipeline')
    expect(await page.evaluate(() => (window as never as { __asked: string[] }).__asked)).toEqual(['cover@320'])
    expect(fake.calls.filter((call) => call.startsWith('asset '))).toEqual([])
    // the post's own copy of the cover is the original
    await page.getByTestId('hs-aiws-work').click()
    await page.getByTestId('hs-aiws-whole').click()
    await expect(page.getByTestId('hs-publish-link').locator('.hs-compose-link-cover')).toHaveCount(1)
    expect(fake.calls).toContain('asset ws_2611abcd/cover-1')
  })

  test('on a phone the picker is a bottom sheet; the whole workspace without any cover attaches as a title card', async ({ page, context }) => {
    const fake: Fake = { calls: [] }
    await fakeAiws(context, fake)
    await page.setViewportSize({ width: 390, height: 844 })
    await page.goto('/homestation?new=post')
    await page.getByTestId('hs-publish-attach-work').click()
    const picker = page.getByTestId('hs-aiws-picker')
    await expect(picker.getByTestId('hs-aiws-work')).toHaveCount(1)
    const sheet = (await page.getByTestId('window-dialog').boundingBox())!
    expect(sheet.y + sheet.height).toBeGreaterThan(844 - 24)
    await page.screenshot({ path: test.info().outputPath('phone-picker.png') })
    await picker.getByTestId('hs-aiws-work').click()
    await picker.getByTestId('hs-aiws-whole').click()
    const link = page.getByTestId('hs-publish-link')
    await expect(link.getByLabel('Card title')).toHaveValue('Travel notes')
    await expect(link).toContainText(`${base()}/travel-notes`)
    await expect(link.locator('.hs-compose-link-cover')).toHaveCount(0)
    // the snapshot was tried and gave nothing: the card goes on without a cover
    expect(fake.calls).toContain('print.package')
  })

  test('the picker where AI Workspace can’t be reached says so', async ({ page }) => {
    await page.goto('/homestation?new=post')
    await page.getByTestId('hs-publish-attach-work').click()
    await expect(page.getByTestId('hs-aiws-picker').getByTestId('hs-aiws-unavailable')).toBeVisible()
  })

  test('“Write it in AI Workspace”: a new long read opens in a new tab, so does a workspace from the list', async ({ page, context }) => {
    const fake: Fake = { calls: [] }
    await fakeAiws(context, fake)
    await page.setViewportSize({ width: 390, height: 844 })
    await page.goto('/homestation?new=post')
    await page.getByTestId('hs-publish-mode-article').click()
    await page.getByTestId('hs-article-open-aiws').click()
    const dialog = page.getByTestId('hs-aiws-longread')
    await expect(dialog.getByTestId('hs-aiws-work')).toHaveCount(1)
    await page.screenshot({ path: test.info().outputPath('phone-longread.png') })
    await dialog.getByTestId('hs-aiws-longread-name').fill('Kyoto in spring')
    let opened = context.waitForEvent('page')
    await dialog.getByTestId('hs-aiws-longread-create').click()
    let tab = await opened
    await expect.poll(() => tab.url()).toContain(`${base()}/travel-notes`)
    await expect(dialog).toBeHidden()
    await expect(page.getByTestId('hs-toast')).toContainText('AI Workspace opened in a new tab')
    expect(fake.calls).toEqual(expect.arrayContaining(['created Kyoto in spring', 'doc.commit']))
    await tab.close()

    await page.getByTestId('hs-article-open-aiws').click()
    opened = context.waitForEvent('page')
    await page.getByTestId('hs-aiws-longread').getByTestId('hs-aiws-work').click()
    tab = await opened
    await expect.poll(() => tab.url()).toContain(`${base()}/travel-notes`)
    expect(fake.calls.filter(call => call.startsWith('created'))).toHaveLength(1)
  })
})
