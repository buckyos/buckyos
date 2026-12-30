import { execFileSync } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import { devices, type Page } from '@playwright/test'
import { expect, openWorkspacePage, phoneRow, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'
const phone = { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, userAgent: devices['Pixel 7'].userAgent }
test.use({ ...phone, actionTimeout: 15_000 })

const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')
const image = (name: string) => ({ name, mimeType: 'image/png', buffer: Buffer.concat([png, Buffer.from(name)]) })
const job = (page: Page, name: string) => page.locator(`[data-testid="aiws-directory-upload-job"][data-name="${name}"]`)
const tile = (page: Page, name: string) => page.locator(`[data-testid="aiws-directory-member"][data-name="${name}"]`)

async function album(api: Api, bytes = png) {
  const ws = await api.freeCanvas(ALICE, 'Shared photos')
  const first = await api.uploadAsset(ALICE, ws.workspace_id, bytes)
  const made = await api.rpc(ALICE, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch,
    protocol_version: '1.3', idempotency_key: 'album', operations: [
      { op: 'entity.create', entity_id: 'media', type_id: 'buckyos.dir', parent_id: 'free-content', order_key: 'a',
        payload: { members: { 'first.png': { kind: 'file', object_id: first.object_id } } } },
      { op: 'entity.create', entity_id: 'album', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a',
        placement: { x: 0, y: 0, w: 360, h: 600, viewport: { anchor: 'top-left', w: 360, h: 600, device: 'phone', fill: 'primary' } },
        payload: { view: { type: 'directory' }, source_ref: { entity_id: 'media' },
          config: { layout: 'photos', accept: 'media', mode: 'wall', wall: true, mobile_album: {} } } },
      { op: 'entity.set_props', entity_id: 'free', key: 'config', props: { extend_to_edges: { entity_id: 'album' } } },
    ] })
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const share = async (...rules: object[]) => {
    const result = await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: rules.map(rule => ({ subject: 'bob', ...rule })) })
    expect(result.ok, JSON.stringify(result)).toBe(true)
  }
  await share({ resource: '/', allow: ['read'] }, { resource: 'media', allow: ['append', 'comment'] })
  const members = async () => (await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'media' })).members
  return { ...ws, share, members }
}

async function grid(page: Page, workspace: string, canUpload = true) {
  await openWorkspacePage(page, BOB, workspace, 'free')
  await expect(page.getByTestId('aiws-wall')).toBeVisible()
  await expect(page.getByTestId('aiws-directory-device')).toHaveCount(canUpload ? 1 : 0)
  await page.getByTestId('aiws-album-switch').tap()
  await expect(tile(page, 'first.png')).toBeVisible()
  await expect(page.getByTestId('aiws-directory-device')).toHaveCount(canUpload ? 1 : 0)
}

async function filter(page: Page, id: string) {
  await phoneRow(page).getByTestId('mobile-header-list').tap()
  const drawer = page.getByTestId('aiws-phone-tree')
  await drawer.getByTestId('aiws-outline-filter-' + id).tap()
  await drawer.getByRole('button', { name: '关闭', exact: true }).tap()
  await expect(drawer).toHaveCount(0)
}

async function upload(page: Page, files: ReturnType<typeof image>[]) {
  const event = page.waitForEvent('filechooser')
  await page.getByTestId('aiws-directory-device').tap()
  const chooser = await event
  expect(chooser.isMultiple()).toBe(true)
  expect(await chooser.element().getAttribute('accept')).toBe('image/*,video/*')
  await chooser.setFiles(files)
}

test('the wall uploads photos and keeps the bottom-right upload button aligned across views', async ({ page, api }) => {
  const ws = await album(api)
  await openWorkspacePage(page, BOB, ws.workspace_id, 'free')
  await expect(page.getByTestId('aiws-wall')).toBeVisible()
  const toggle = page.getByTestId('aiws-album-switch')
  const add = page.getByTestId('aiws-directory-device')
  await expect(add).toBeInViewport({ ratio: .99 })
  const center = (id: string) => page.getByTestId(id).evaluate(el => {
    const rect = el.getBoundingClientRect()
    return rect.y + rect.height / 2
  })
  await expect.poll(async () => Math.abs(await center('aiws-album-switch') - await center('aiws-status-row'))).toBeLessThan(1)
  const wallButton = (await add.boundingBox())!
  const status = (await page.getByTestId('aiws-status-row').boundingBox())!
  expect(wallButton.x).toBeGreaterThan(phone.viewport.width - 80)
  expect(wallButton.y).toBeGreaterThan(phone.viewport.height - 130)
  expect(wallButton.y + wallButton.height).toBeLessThan(status.y)
  await upload(page, [image('from-wall.png')])
  await page.locator('.aiws-album-status summary').tap()
  await expect(job(page, 'from-wall.png')).toHaveAttribute('data-state', 'done')
  await toggle.tap()
  await expect(tile(page, 'from-wall.png')).toBeVisible()
  await expect.poll(() => add.boundingBox()).toEqual(wallButton)
})

test('mixed media keeps successes, locates an undated file outside the active filter and resumes a failed upload', async ({ page, api }) => {
  const ws = await album(api)
  await grid(page, ws.workspace_id)
  await filter(page, 'favorites')
  await expect(page.getByTestId('aiws-directory-member')).toHaveCount(0)
  const clip = execFileSync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=size=160x90:rate=12', '-t', '2', '-c:v', 'libvpx', '-f', 'webm', 'pipe:1'])
  await page.route('**/kapi/aiworkspace', route => {
    const request = route.request()
    const body = request.method() === 'POST' && request.postDataJSON()
    return body?.method === 'asset.begin_upload' && body.params.name === 'retry.png' ? route.abort('connectionreset') : route.continue()
  })
  await upload(page, [image('new.png'), image('retry.png'), { name: 'clip.webm', mimeType: 'video/webm', buffer: clip }])
  const status = page.locator('.aiws-album-status summary')
  await status.tap()
  const failed = job(page, 'retry.png')
  await expect(failed).toHaveAttribute('data-state', 'failed')
  await expect(failed.getByRole('alert')).not.toBeEmpty()
  await expect(job(page, 'clip.webm')).toHaveAttribute('data-state', 'done')
  await expect(job(page, 'new.png')).toHaveAttribute('data-state', 'done')
  await expect(page.getByTestId('aiws-directory-member')).toHaveCount(0)
  await job(page, 'new.png').getByTestId('aiws-album-locate').tap()
  await expect(page.getByTestId('aiws-album-detail')).toHaveAttribute('data-name', 'new.png')
  await expect(page.getByTestId('aiws-album-comments').locator('textarea')).toHaveCount(0)
  await page.getByTestId('aiws-album-close').tap()
  await expect(page.getByTestId('aiws-album-grid')).toContainText('没有日期')
  const before = await ws.members()
  expect(Object.keys(before).sort()).toEqual(['clip.webm', 'first.png', 'new.png'])
  expect(before['clip.webm']).toMatchObject({ added_by: 'bob', media_type: 'video/webm' })
  await page.unroute('**/kapi/aiworkspace')
  await expect(page.getByTestId('aiws-directory-member')).toHaveCount(3)
  await page.reload()
  await expect(failed).toHaveAttribute('data-state', 'paused')
  await status.tap()
  await failed.locator('button').first().tap()
  await expect(failed).toHaveAttribute('data-state', 'done')
  await failed.getByTestId('aiws-directory-upload-dismiss').tap()
  await expect(page.getByTestId('aiws-directory-member')).toHaveCount(4)
  const after = await ws.members()
  expect(after['new.png'].object_id).toBe(before['new.png'].object_id)
  expect(after['retry.png'].added_by).toBe('bob')
  const video = tile(page, 'clip.webm')
  await expect(video.locator('.aiws-album-video')).toBeVisible()
  await video.tap()
  await page.getByTestId('aiws-album-expand').tap()
  const player = page.getByTestId('content-preview-video')
  await expect(player).toBeVisible()
  await player.evaluate((el: HTMLVideoElement) => el.play())
  await expect.poll(() => player.evaluate((el: HTMLVideoElement) => el.currentTime)).toBeGreaterThan(0)
  await page.getByTestId('content-preview-more').tap()
  await expect(page.getByTestId('content-preview-menu-info')).toBeVisible()
  for (const name of ['save', 'download', 'send-copy', 'import-aiws']) await expect(page.getByTestId('content-preview-menu-' + name)).toHaveCount(0)
})

test('the phone can cancel a transfer and retry a disconnected upload after reconnecting', async ({ page, context, api }) => {
  const ws = await album(api)
  await grid(page, ws.workspace_id)
  const cdp = await context.newCDPSession(page)
  await cdp.send('Network.enable')
  const network = (offline: boolean, uploadThroughput = -1) => cdp.send('Network.emulateNetworkConditions',
    { offline, latency: 0, downloadThroughput: -1, uploadThroughput })
  await network(false, 256 * 1024)
  const large = (name: string) => ({ ...image(name), buffer: Buffer.concat([image(name).buffer, Buffer.alloc(2 * 1024 * 1024)]) })
  await upload(page, [large('cancel.png')])
  await page.locator('.aiws-album-status summary').tap()
  const first = job(page, 'cancel.png')
  await expect(first.getByTestId('aiws-directory-upload-status')).toHaveText(/\d+%/)
  await first.getByTestId('aiws-directory-upload-cancel').tap()
  await expect(first).toHaveAttribute('data-state', 'cancelled', { timeout: 4_000 })
  await first.getByTestId('aiws-directory-upload-dismiss').tap()
  await upload(page, [large('resume.png')])
  await page.locator('.aiws-album-status summary').tap()
  const second = job(page, 'resume.png')
  await expect(second.getByTestId('aiws-directory-upload-status')).toHaveText(/\d+%/)
  await network(true)
  await expect(second).toHaveAttribute('data-state', 'failed')
  await expect(second.getByRole('alert')).not.toBeEmpty()
  expect(Object.keys(await ws.members())).toEqual(['first.png'])
  await network(false)
  await second.locator('button').first().tap()
  await expect(second).toHaveAttribute('data-state', 'done')
  await expect(tile(page, 'resume.png')).toBeVisible()
  expect(Object.keys(await ws.members()).sort()).toEqual(['first.png', 'resume.png'])
})

test('a read-only phone drops a private comment, then the media itself when access is revoked', async ({ page, api }) => {
  const ws = await album(api)
  await ws.share({ resource: 'media' })
  const first = (await ws.members())['first.png']
  const made = await api.commit(ALICE, ws, [{
    op: 'entity.create', entity_id: 'remark', type_id: 'buckyos.annotation', parent_id: 'free-content', order_key: 'n',
    payload: { kind: 'note', body: 'On the hill', target: { entity_id: 'media' }, range: { kind: 'aiws/photo', object_id: first.object_id } },
  }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await grid(page, ws.workspace_id, false)
  await tile(page, 'first.png').tap()
  const comments = page.getByTestId('aiws-album-comments')
  const peer = comments.getByTestId('aiws-annotation')
  await expect(peer).toContainText('On the hill')
  await expect(peer.locator('.aiws-photo-author')).toHaveText(/alice/i)
  await expect(peer.locator('.aiws-message-bubble time')).toBeVisible()
  await peer.getByText('On the hill').tap()
  await expect(peer.getByRole('button')).toHaveCount(0)
  await expect(comments.locator('textarea')).toHaveCount(0)
  await ws.share({ resource: 'remark', deny: ['read'] })
  await expect(comments.getByTestId('aiws-annotation')).toHaveCount(0)
  await expect(tile(page, 'first.png')).toHaveCount(1)
  await ws.share({ resource: 'media', deny: ['read'] })
  await expect(page.getByTestId('aiws-album-detail')).toHaveCount(0)
  await expect(tile(page, 'first.png')).toHaveCount(0)
  await expect(page.getByTestId('aiws-album-comments')).toHaveCount(0)
})

test('the photo detail sheet stays below the phone header and closes in one tap', async ({ page, api }) => {
  const ws = await album(api)
  await grid(page, ws.workspace_id)
  const detail = page.getByTestId('aiws-album-detail')
  for (const [width, height] of [[393, 852], [320, 568], [568, 320], [844, 390]]) {
    await page.setViewportSize({ width, height })
    await tile(page, 'first.png').tap()
    const headerBottom = await phoneRow(page).evaluate(el => el.getBoundingClientRect().bottom)
    await expect.poll(() => detail.evaluate(el => el.getBoundingClientRect().bottom)).toBeCloseTo(height, 0)
    expect(await detail.evaluate(el => el.getBoundingClientRect().top)).toBeGreaterThanOrEqual(headerBottom)
    await expect(detail.getByTestId('aiws-album-expand')).toBeInViewport({ ratio: .99 })
    await detail.getByTestId('aiws-album-close').tap()
    await expect(detail).toHaveCount(0)
  }
})

test('the photo rating beside the heart opens a five-star picker and shows the shared average', async ({ page, api }) => {
  const ws = await album(api, image('album-rating.png').buffer)
  const group = { workspace_id: ws.workspace_id, group_id: 'companions' }
  await api.rpc(ALICE, 'acl.set_group', { ...group, title: '同行者' })
  await api.rpc(ALICE, 'acl.members', { ...group, add: ['bob'] })
  await page.setViewportSize({ width: 320, height: 568 })
  await grid(page, ws.workspace_id)
  await tile(page, 'first.png').tap()
  const detail = page.getByTestId('aiws-album-detail')
  const footer = detail.locator('footer')
  const rating = footer.getByTestId('aiws-album-rating')
  const favorite = footer.getByTestId('aiws-album-favorite')
  const stars = detail.getByTestId('aiws-directory-star')
  await expect(rating).toHaveText(/×\s*0$/)
  await expect(stars).toHaveCount(0)
  await rating.tap()
  await page.keyboard.press('Escape')
  await expect(rating).toHaveAttribute('aria-expanded', 'false')
  await rating.tap()
  await expect(stars).toHaveCount(5)
  for (const score of [1, 2, 3, 4, 5]) {
    await expect(stars.nth(score - 1)).toHaveAccessibleName(score + ' 星')
    await expect(stars.nth(score - 1)).toBeInViewport({ ratio: .99 })
  }
  await favorite.tap()
  await expect(stars).toHaveCount(0)
  await expect(favorite).toHaveAttribute('aria-pressed', 'true')
  await expect(rating).toHaveText(/×\s*0$/)
  await rating.tap()
  await detail.getByRole('button', { name: '4 星' }).tap()
  await expect(stars).toHaveCount(0)
  await expect(rating).toHaveText(/×\s*4$/)
  await expect(favorite).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(async () => (await ws.members())['first.png'].rating.by).toEqual({ bob: 4 })
  const first = (await ws.members())['first.png']
  await api.rpc(ALICE, 'asset.rate', { workspace_id: ws.workspace_id, object_id: first.object_id, value: 3 })
  await expect(rating).toHaveText(/×\s*3\.5$/)
  await detail.getByTestId('aiws-album-actions').tap()
  await expect(detail.getByTestId('aiws-directory-row-menu')).toBeVisible()
  await expect(stars).toHaveCount(0)
})

test('own photo comments show the time and reveal edit and delete only on tap', async ({ page, api }) => {
  const ws = await album(api)
  await ws.share({ resource: 'free-content', allow: ['comment'] })
  await grid(page, ws.workspace_id)
  await tile(page, 'first.png').tap()
  const thread = page.getByTestId('aiws-album-comments')
  const message = thread.getByTestId('aiws-annotation')
  const bubble = message.locator('.aiws-message-bubble')
  const edit = message.getByRole('button', { name: '编辑' })
  const remove = message.getByRole('button', { name: '删除' })
  await thread.locator('textarea').fill('Morning')
  await thread.getByTestId('aiws-annotation-save').tap()
  await expect(bubble).toContainText('Morning')
  await expect(bubble.locator('time')).toHaveText(/^\d{2}:\d{2}$/)
  await expect(thread.locator('img, .aiws-note-face, .aiws-photo-author')).toHaveCount(0)
  await expect(message.locator('.aiws-message-tools')).toHaveCount(0)
  await bubble.tap()
  await expect(edit).toBeVisible()
  await expect(remove).toBeVisible()
  await thread.locator('.aiws-photo-discussion-head').tap()
  await expect(edit).toHaveCount(0)
  await bubble.tap()
  await edit.tap()
  await message.locator('textarea').fill('Sunrise')
  await message.getByRole('button', { name: '保存' }).tap()
  await expect(bubble).toContainText('Sunrise')
  await expect(remove).toHaveCount(0)
  await bubble.tap()
  await remove.tap()
  await expect(message).toHaveCount(0)
})

test('an older host without photo comment checks still opens photos without offering to post', async ({ page, api }) => {
  const ws = await album(api)
  await ws.share({ resource: 'free-content', allow: ['comment'] })
  await page.route('**/kapi/aiworkspace', async route => {
    const request = route.request()
    if (request.method() !== 'POST' || request.postDataJSON().method !== 'dir.list') return route.continue()
    const response = await route.fetch()
    const json = await response.json()
    delete json.result.photo_comments
    return route.fulfill({ response, json })
  })
  await grid(page, ws.workspace_id)
  await tile(page, 'first.png').tap()
  await expect(page.getByTestId('aiws-album-expand')).toBeVisible()
  await expect(page.getByTestId('aiws-album-comments')).toHaveCount(0)
  await expect(page.getByTestId('aiws-annotation-save')).toHaveCount(0)
})

test('discussion follows a renamed object, closes on replacement and comes back only with the original', async ({ page, api }) => {
  const ws = await album(api)
  await ws.share({ resource: 'free-content', allow: ['comment'] })
  const first = (await ws.members())['first.png']
  const second = await api.uploadAsset(ALICE, ws.workspace_id, image('second.png').buffer)
  const comments = page.getByTestId('aiws-album-comments')
  const detail = page.getByTestId('aiws-album-detail')
  const send = async (text: string) => {
    await comments.locator('textarea').fill(text)
    await comments.getByTestId('aiws-annotation-save').tap()
    await expect(comments.getByTestId('aiws-annotation')).toHaveText([new RegExp(text)])
  }
  const renamed = tile(page, 'renamed.png')
  const member = (object_id: string, rev: number) => ({
    op: 'dir.set_member', entity_id: 'media', name: 'renamed.png', member: { kind: 'file', object_id }, expect: { rev },
  })
  const replace = async (objectId: string) => {
    const rev = (await ws.members())['renamed.png'].rev
    const result = await api.commit(ALICE, ws, [member(objectId, rev)])
    expect(result.status, JSON.stringify(result)).toBe('accepted')
    await expect(detail).toHaveCount(0)
    await renamed.tap()
    await expect(comments).toBeVisible()
  }
  await grid(page, ws.workspace_id)
  await tile(page, 'first.png').tap()
  await send('Original')
  await page.getByTestId('aiws-album-close').tap()
  const move = await api.commit(ALICE, ws, [
    { op: 'dir.remove_member', entity_id: 'media', name: 'first.png', expect: { rev: first.rev } },
    member(first.object_id, 0),
  ])
  expect(move.status, JSON.stringify(move)).toBe('accepted')
  await renamed.tap()
  await expect(comments.getByTestId('aiws-annotation')).toContainText('Original')
  await replace(second.object_id)
  await expect(comments.getByTestId('aiws-annotation')).toHaveCount(0)
  await send('Replacement')
  await replace(first.object_id)
  await expect(comments.getByTestId('aiws-annotation')).toHaveText([/Original/])
})

test('choosing another uploader replaces mine, survives a reload and never limits the wall', async ({ page, api }) => {
  const ws = await album(api)
  await grid(page, ws.workspace_id)
  await upload(page, [image('bob.png')])
  await expect(tile(page, 'bob.png')).toBeVisible()
  const seq = await api.headSeq(ALICE, ws.workspace_id)
  const people = page.getByTestId('aiws-album-people')
  const toggle = page.getByTestId('aiws-album-switch')
  await filter(page, 'mine')
  await expect(tile(page, 'first.png')).toHaveCount(0)
  await people.tap()
  await page.getByTestId('aiws-album-uploaders').getByRole('menuitem', { name: /alice/i }).tap()
  await expect(tile(page, 'first.png')).toBeVisible()
  await expect(tile(page, 'bob.png')).toHaveCount(0)
  await toggle.tap()
  await expect(page.locator('.aiws-album-frame')).toHaveCount(2)
  await toggle.tap()
  await expect(tile(page, 'first.png')).toBeVisible()
  await page.reload()
  await expect(tile(page, 'first.png')).toBeVisible()
  await expect(tile(page, 'bob.png')).toHaveCount(0)
  await people.tap()
  await page.getByTestId('aiws-album-uploader-0').tap()
  await expect(page.getByTestId('aiws-directory-member')).toHaveCount(2)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(seq)
})

test('an uploader has separate wall, link, comment and export rights across two live phones', async ({ page, api, browser }) => {
  const ws = await album(api)
  await ws.share({ resource: 'free-content', allow: ['comment'] })
  const owner = await browser.newPage(phone)
  try {
    await openWorkspacePage(owner, ALICE, ws.workspace_id, 'free')
    await grid(page, ws.workspace_id)
    await filter(page, 'mine')
    await expect(page.getByTestId('aiws-directory-member')).toHaveCount(0)
    await upload(page, [image('bob.png')])
    await expect(tile(page, 'bob.png')).toBeVisible()
    await expect(page.getByTestId('aiws-directory-member')).toHaveCount(1)
    await expect(owner.locator('.aiws-album-frame')).toHaveCount(2)
    await owner.getByRole('button', { name: 'bob.png', exact: true }).tap()
    await page.locator('.aiws-album-status summary').tap()
    await job(page, 'bob.png').getByTestId('aiws-album-locate').tap()
    const comments = page.getByTestId('aiws-album-comments')
    const other = owner.getByTestId('aiws-album-comments')
    await comments.locator('textarea').fill('Great capture')
    await comments.getByTestId('aiws-annotation-save').tap()
    await expect(other.getByTestId('aiws-annotation')).toContainText('Great capture')
    await other.locator('textarea').fill('Thank you')
    await other.getByTestId('aiws-annotation-save').tap()
    await expect(comments.getByTestId('aiws-annotation')).toHaveText([/Great capture/, /Thank you/])
    await page.getByTestId('aiws-album-actions').tap()
    await expect(page.getByTestId('aiws-album-download')).toBeDisabled()
    await expect(page.getByTestId('aiws-album-pin')).toHaveCount(0)
    await expect(page.getByTestId('aiws-album-unpin')).toHaveCount(0)
    await page.getByTestId('aiws-directory-row-menu').tap()
    await expect(page.getByTestId('aiws-directory-photo-place')).toBeVisible()
    await expect(page.getByTestId('aiws-directory-download')).toBeDisabled()
    await expect(page.getByTestId('aiws-directory-photo-copy')).toHaveCount(0)
    await owner.getByTestId('aiws-album-actions').tap()
    await expect(owner.getByTestId('aiws-album-pin')).toBeVisible()
    await owner.getByTestId('aiws-directory-row-menu').tap()
    await expect(owner.getByTestId('aiws-directory-download')).toBeEnabled()
    const download = owner.waitForEvent('download')
    await owner.getByTestId('aiws-directory-download').tap()
    const saved = await download
    expect(saved.suggestedFilename()).toBe('bob.png')
    expect(await readFile(await saved.path())).toEqual(image('bob.png').buffer)
    await page.keyboard.press('Escape')
    await page.getByTestId('aiws-album-close').tap()
    await filter(page, 'mine')
    await tile(page, 'first.png').tap()
    await page.getByTestId('aiws-album-actions').tap()
    await page.getByTestId('aiws-directory-row-menu').tap()
    await expect(page.getByTestId('aiws-directory-row-actions')).toBeVisible()
    await expect(page.getByTestId('aiws-directory-photo-place')).toHaveCount(0)
    await expect(page.getByTestId('aiws-directory-remove')).toHaveCount(0)
  } finally { await owner.close() }
})

test('whoever may export copies a photo of the album and pastes it on the canvas as a picture', async ({ api, browser }) => {
  const ws = await album(api)
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, permissions: ['clipboard-read', 'clipboard-write'] })
  const page = await context.newPage()
  try {
    await openWorkspacePage(page, ALICE, ws.workspace_id, 'free')
    await page.getByTestId('aiws-canvas-block-album').click({ position: { x: 20, y: 20 } })
    await page.keyboard.press('Enter')
    await page.getByRole('button', { name: '全部照片', exact: true }).click()
    await tile(page, 'first.png').click({ button: 'right' })
    await page.getByTestId('aiws-directory-photo-copy').click()
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('first.png')
    await page.getByTestId('aiws-canvas').click({ position: { x: 1200, y: 780 } })
    await page.keyboard.press('Control+v')
    const pictures = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: { view_type?: string; deleted?: boolean }) => e.view_type === 'asset' && !e.deleted) as { source_id: string }[]
    await expect.poll(async () => (await pictures()).length).toBe(1)
    expect((await api.read(ALICE, ws.workspace_id, (await pictures())[0].source_id)).content.payload.object_id).toBe((await ws.members())['first.png'].object_id)
  } finally { await context.close() }
})
