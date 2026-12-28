/* A trip's photo directory shared with companions (notepads/aiws-directory-control-todo.md §3): a companion with `append`
 * uploads through the Workspace, everyone sees who added what, a companion changes only what they added, everyone
 * rates, an External DID is not offered "save to My Files", and a directory mounted on a folder of the owner's Files
 * lists that folder and writes uploads into it. */

import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { expect, openWorkspace, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any
type Ws = { workspace_id: string; epoch: string }
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64')

const member = (scope: Page | Locator, name: string) => scope.locator(`[data-testid="aiws-directory-member"][data-name="${name}"]`)

/** alice's workspace with the directory `photos` (one picture of hers), shared with `people` as companions: the
 * workspace to read, the directory to add to, comment on and download from — not to change what others added. */
async function trip(api: Api, people: string[], payload: Json = {}): Promise<Ws> {
  const ws = await api.freeCanvas(ALICE, `trip ${Date.now()}`)
  const mine = await api.uploadAsset(ALICE, ws.workspace_id, PNG)
  const members = payload.mount ? {} : { 'alice.png': { kind: 'file', object_id: mine.object_id } }
  const made = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'photos', type_id: 'buckyos.dir', parent_id: 'data', order_key: 'p', name: '照片', payload: { members, ...payload } }])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const rpc = async (method: string, params: Json) => expect((await api.rpc(ALICE, method, { workspace_id: ws.workspace_id, ...params })).ok, method).toBe(true)
  await rpc('acl.set_group', { group_id: 'companions', title: '同行者' })
  await rpc('acl.members', { group_id: 'companions', add: people })
  await rpc('acl.set', { changes: [
    { subject: '@companions', resource: '/', allow: ['read'] },
    { subject: '@companions', resource: '/data/照片', allow: ['read', 'append', 'comment', 'export'] },
  ] })
  return ws
}

async function openPhotos(page: Page, token: string, ws: Ws) {
  await openWorkspace(page, token, ws.workspace_id)
  if (await page.getByTestId('aiws-top-sources').isVisible()) await page.getByTestId('aiws-top-sources').click()
  await page.getByTestId('aiws-tree-photos').click()
  const editor = page.getByTestId('aiws-detail-photos').getByTestId('aiws-directory')
  await expect(editor).toBeVisible()
  return editor
}

async function fromDevice(page: Page, editor: Locator, files: { name: string; mimeType: string; buffer: Buffer }[]) {
  const chooser = page.waitForEvent('filechooser')
  await editor.getByTestId('aiws-directory-upload').click()
  await page.getByTestId('aiws-directory-add-device').click()
  await (await chooser).setFiles(files)
}

async function rowActions(page: Page, editor: Locator, name: string) {
  await member(editor, name).getByTestId('aiws-directory-row-menu').click()
  const menu = page.getByTestId('aiws-directory-row-actions')
  await expect(menu).toBeVisible()
  const ids = await menu.locator('[data-testid]').evaluateAll((items) => items.map((item) => item.getAttribute('data-testid')))
  return { menu, ids }
}

test('DC-01 a companion uploads through the Workspace, sees who added what, changes only their own, and rates', async ({ page, api }) => {
  test.setTimeout(120_000)
  const ws = await trip(api, ['bob'])
  const editor = await openPhotos(page, 'tok-bob', ws)

  // what bob uploads is sent to the Workspace's upload address, never to the file service under his own name
  const sent: string[] = []
  page.on('request', (request) => { if (/\/ndm\/v1\/(uploads|import)/.test(request.url())) sent.push(request.url()) })
  await fromDevice(page, editor, [{ name: 'bob.png', mimeType: 'image/png', buffer: Buffer.concat([Buffer.from(PNG),Buffer.from("new")]) }])
  await expect(member(editor, 'bob.png')).toBeVisible()
  expect(sent.length).toBeGreaterThan(0)
  expect(sent.every((url) => url.includes('/kapi/aiworkspace/upload/'))).toBe(true)
  const stored = (await api.read(ALICE, ws.workspace_id, 'photos')).content.payload.members
  expect(stored['bob.png'].added_by).toBe('bob')

  // who added each, and from how many people
  await expect(member(editor, 'bob.png').getByTestId('aiws-directory-added-by')).toHaveAttribute('data-by', 'bob')
  await expect(member(editor, 'alice.png').getByTestId('aiws-directory-added-by')).toHaveAttribute('data-by', 'alice')
  await expect(editor.getByTestId('aiws-directory-contributors')).toHaveAttribute('data-count', '2')

  // his own: rename and remove; alice's: neither
  let { ids } = await rowActions(page, editor, 'alice.png')
  expect(ids).not.toContain('aiws-directory-remove')
  expect(ids).not.toContain('aiws-directory-rename')
  expect(ids).toContain('aiws-directory-download')
  await page.keyboard.press('Escape')
  ;({ ids } = await rowActions(page, editor, 'bob.png'))
  expect(ids).toContain('aiws-directory-remove')
  expect(ids).toContain('aiws-directory-rename')
  await page.keyboard.press('Escape')

  // ratings: on the grid, and the owner's listing counts them (an unrated person counts 3)
  await member(editor,'alice.png').getByTestId('aiws-directory-open').click()
  const stars = page.getByTestId('aiws-directory-preview').getByTestId('aiws-directory-stars')
  await stars.locator('[data-testid="aiws-directory-star"][data-value="4"]').click()
  await expect(stars).toHaveAttribute('data-mine', '4')
  const listed = await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos' })
  expect(listed.members['alice.png'].rating.by).toEqual({ bob: 4 })
  expect(listed.members['alice.png'].rating.total).toBe(7)
  // the same star again takes it back
  await stars.locator('[data-testid="aiws-directory-star"][data-value="4"]').click()
  await expect(stars).toHaveAttribute('data-mine', '')

  // removing his own photo
  await page.getByTestId('content-preview-exit').click()
  await rowActions(page, editor, 'bob.png')
  await page.getByTestId('aiws-directory-remove').click()
  await page.getByTestId('aiws-directory-confirm-ok').click()
  await expect(member(editor, 'bob.png')).toHaveCount(0)
  await expect.poll(async () => Object.keys((await api.read(ALICE, ws.workspace_id, 'photos')).content.payload.members)).toEqual(['alice.png'])
})

test('DC-02 an External DID uploads and downloads but is not offered "save to My Files"', async ({ page, api }) => {
  test.setTimeout(120_000)
  const ws = await trip(api, ['did:bns:carol'])
  // an External DID's session is a restricted one (Hybrid SSO §3)
  await page.addInitScript(() => window.localStorage.setItem('aiworkspace.dev', JSON.stringify({ restricted: true })))
  const editor = await openPhotos(page, 'tok-ext', ws)
  const { ids } = await rowActions(page, editor, 'alice.png')
  expect(ids).toContain('aiws-directory-download')
  expect(ids).not.toContain('aiws-directory-save-zone')
  await page.keyboard.press('Escape')
  await fromDevice(page, editor, [{ name: 'carol.png', mimeType: 'image/png', buffer: Buffer.concat([Buffer.from(PNG),Buffer.from("new")]) }])
  await expect(member(editor, 'carol.png').getByTestId('aiws-directory-added-by')).toHaveAttribute('data-by', 'did:bns:carol')
})

test('DC-03 a directory mounted on a folder of alice\'s Files lists the folder, and a companion\'s upload lands in it', async ({ page, api }) => {
  test.setTimeout(120_000)
  const zone = process.env.AIWS_E2E_ZONE
  test.skip(!zone, 'the backend has no Zone folder')
  const folder = join(zone!, 'home', 'alice', `Trip-${Date.now()}`)
  mkdirSync(join(folder, 'day1'), { recursive: true })
  writeFileSync(join(folder, 'day1', 'temple.png'), PNG)
  const ws = await trip(api, ['bob'], { mount: `cyfs:///home/alice/${folder.split('/').pop()}` })

  // the owner: the folder's files, where they are, and the way back to Files
  const own = await openPhotos(page, ALICE, ws)
  await expect(own.getByTestId('aiws-directory-mount-note')).toContainText('/home/alice/')
  await expect(own.getByTestId('aiws-directory-mount-open-inline')).toBeVisible()
  await expect(member(own, 'day1')).toBeVisible()
  await member(own, 'day1').getByTestId('aiws-directory-open').click()
  await expect(member(own, 'temple.png')).toBeVisible()

  // a companion: uploads into the folder, recorded as theirs
  const editor = await openPhotos(page, 'tok-bob', ws)
  await expect(editor.getByTestId('aiws-directory-mount-open-inline')).toHaveCount(0)
  await member(editor, 'day1').getByTestId('aiws-directory-open').click()
  const duplicate = page.waitForResponse((response) => response.url().endsWith('/kapi/aiworkspace')
    && response.request().method() === 'POST' && response.request().postDataJSON().method === 'asset.begin_upload')
  await fromDevice(page, editor, [{ name: 'copy.png', mimeType: 'image/png', buffer: PNG }])
  expect((await (await duplicate).json()).result).toMatchObject({ ok: true, already: 'day1/temple.png' })
  await expect(editor.locator('[data-testid="aiws-directory-upload-job"][data-name="copy.png"]')).toHaveAttribute('data-state', 'done')
  await expect(member(editor, 'copy.png')).toHaveCount(0)
  expect(existsSync(join(folder, 'day1', 'copy.png'))).toBe(false)
  const photo = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGN4VmGDFTEMLQkAN6BmgaudJikAAAAASUVORK5CYII=', 'base64')
  await fromDevice(page, editor, [{ name: 'bob.png', mimeType: 'image/png', buffer: photo }])
  await expect(member(editor, 'bob.png')).toBeVisible()
  await expect(editor.locator('[data-testid="aiws-directory-upload-job"][data-name="bob.png"]')).toHaveAttribute('data-state', 'done')
  await expect.poll(() => existsSync(join(folder, 'day1', 'bob.png'))).toBe(true)
  expect(readFileSync(join(folder, 'day1', 'bob.png')).equals(photo)).toBe(true)
  await expect(member(editor, 'bob.png').getByTestId('aiws-directory-added-by')).toHaveAttribute('data-by', 'bob')
  // what came through Files is nobody's here: a companion does not remove it
  const { ids } = await rowActions(page, editor, 'temple.png')
  expect(ids).not.toContain('aiws-directory-remove')
})

test('Directory ratings arrive without reopening and only affected names are fetched', async ({ page, api }) => {
  const ws = await trip(api, ['bob'])
  const editor = await openPhotos(page, ALICE, ws)
  const row = member(editor, 'alice.png')
  await expect(row.getByTestId('aiws-photo-score')).toBeVisible()
  const listed = await api.rpc(ALICE, 'dir.list', { workspace_id: ws.workspace_id, entity_id: 'photos' })
  const lists: (string[] | null)[] = []
  page.on('request', (request) => {
    if (request.method() !== 'POST' || !request.url().endsWith('/kapi/aiworkspace')) return
    const call = request.postDataJSON()
    if (call.method === 'dir.list') lists.push(call.params.names ?? null)
  })
  await api.rpc('tok-bob', 'asset.rate', { workspace_id: ws.workspace_id, object_id: listed.members['alice.png'].object_id, value: 5 })
  await expect(row.getByTestId('aiws-photo-score')).toContainText('5.0')
  expect(lists).toContainEqual(['alice.png'])
  expect(lists).not.toContain(null)
})
