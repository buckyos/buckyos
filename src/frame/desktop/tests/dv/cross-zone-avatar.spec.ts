// A person of another Zone shows their own picture, on real Zones (the `ssotest` VM group,
// src/dev_configs/ssotest.json): the peer (bob.web3.devtests.org) and the viewer (charlie.me) each set
// a picture the way Desktop stores it (a 192 px JPEG data URL), then the viewer looks at the peer
//   - through the public profile (`type=user`) both Zones' resolvers answer for their DID, and not once they make the picture private,
//   - in a Message Hub group the viewer hosts and the peer joined from their own Zone (member list, sender),
//   - as a friend made across the Zones (the request, the contact, a later new picture: up to about 20 minutes,
//     the viewer's resolver and msg-center each keep a profile for 10),
//   - in an AI Workspace of the viewer the peer signed in to with their DID (the avatar stack, a to-do's assignee).
// Each check that a picture arrived is soft, so one run lists every place it does not; the viewer's own
// picture in the same workspace is the control. Run with the two VM IPs:
//   BUCKYOS_TEST_HOST_RULES="MAP bob.web3.devtests.org <ip>, MAP charlie.me <ip>" \
//   pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/cross-zone-avatar.spec.ts
// BUCKYOS_TEST_PEER[_USER] and BUCKYOS_TEST_VIEWER[_USER] pick other Zones; BUCKYOS_TEST_AIWS_PROTOCOL is the
// workspace protocol of a viewer Zone older than this tree (1.2 for one installed before 2026-12-12). Leaves on the viewer's Zone a
// group and a workspace named `avatar-<run>` (the peer a member of both), the two people friends, and both
// pictures set.
import { createHash, randomUUID } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { join } from 'node:path'
import https from 'node:https'
import type { LookupFunction } from 'node:net'
import { expect, type Browser, type Locator, type Page, test } from '@playwright/test'
import { PROTOCOL_VERSION } from '../../src/app/aiworkspace/api/types'

type JsonRecord = Record<string, unknown>

const hostRules = process.env.BUCKYOS_TEST_HOST_RULES?.trim() ?? ''
const peerZone = process.env.BUCKYOS_TEST_PEER || 'bob.web3.devtests.org'
const peerUser = process.env.BUCKYOS_TEST_PEER_USER || 'bob'
const viewerZone = process.env.BUCKYOS_TEST_VIEWER || 'charlie.me'
const viewerUser = process.env.BUCKYOS_TEST_VIEWER_USER || 'charlie'
const password = process.env.BUCKYOS_TEST_PASSWORD || 'bucky2025'
const peerDid = `did:bns:${peerUser}`
const viewerDid = `did:bns:${viewerUser}`
const runId = Date.now().toString(36)
/** The workspace protocol the viewer's aiworkspace speaks; a Zone installed before this tree may speak an older one. */
const aiwsProtocol = process.env.BUCKYOS_TEST_AIWS_PROTOCOL || PROTOCOL_VERSION

const addresses = new Map(
  hostRules.split(',').map((rule) => rule.trim().split(/\s+/)).filter((parts) =>
    parts[0] === 'MAP' && parts.length === 3
  ).map((parts) => [parts[1], parts[2]] as const),
)
test.skip(!addresses.has(peerZone) || !addresses.has(viewerZone), 'BUCKYOS_TEST_HOST_RULES must map both Zones')
const peerAddress = addresses.get(peerZone)!
const viewerAddress = addresses.get(viewerZone)!
test.use({
  trace: 'off',
  video: 'off',
  ignoreHTTPSErrors: true,
  launchOptions: {
    args: [`--host-resolver-rules=MAP ${peerZone} ${peerAddress}, MAP *.${peerZone} ${peerAddress}, MAP ${viewerZone} ${viewerAddress}, MAP *.${viewerZone} ${viewerAddress}`],
  },
})

const lookup: LookupFunction = (hostname, options, callback) => {
  const address = addresses.get(hostname) ??
    (hostname.endsWith(`.${viewerZone}`) ? viewerAddress : hostname.endsWith(`.${peerZone}`) ? peerAddress : undefined)
  if (!address) return callback(new Error(`no address for ${hostname}`), '', 4)
  if (options.all) {
    return (callback as (e: null, a: { address: string; family: number }[]) => void)(null, [{ address, family: 4 }])
  }
  callback(null, address, 4)
}
const ca = readFileSync(process.env.BUCKYOS_TEST_CA || homedir() + '/buckycli/ca/buckyos_test_ca_ca_cert.pem')

function call(host: string, method: string, path: string, body?: string, headers: Record<string, string> = {}):
  Promise<{ status: number; text: string }> {
  return new Promise((resolve, reject) => {
    const request = https.request(`https://${host}${path}`, {
      method,
      headers: body === undefined ? headers : { 'Content-Type': 'application/json', ...headers },
      lookup,
      ca,
      timeout: 60_000,
    }, (response) => {
      const chunks: Buffer[] = []
      response.on('data', (chunk: Buffer) => chunks.push(chunk))
      response.on('end', () => resolve({ status: response.statusCode ?? 0, text: Buffer.concat(chunks).toString('utf8') }))
    })
    request.on('timeout', () => request.destroy(new Error(`${host} ${method} ${path}: timeout`)))
    request.on('error', reject)
    request.end(body)
  })
}

let seq = Date.now()
async function rpc(host: string, service: string, method: string, params: JsonRecord, token?: string): Promise<JsonRecord> {
  seq = Math.max(Date.now(), seq + 1)
  const answer = await call(host, 'POST', `/kapi/${service}`, JSON.stringify({ method, params, sys: token ? [seq, token] : [seq] }))
  if (answer.status !== 200) throw new Error(`${method}: HTTP ${answer.status} ${answer.text.slice(0, 300)}`)
  const body = JSON.parse(answer.text) as JsonRecord
  if (body.error) throw new Error(`${method}: ${JSON.stringify(body.error)} ${JSON.stringify(body.data ?? null)}`)
  return (body.result ?? {}) as JsonRecord
}

function hashPassword(username: string, plain: string, nonce?: number): string {
  const original = createHash('sha256').update(`${plain}${username}.buckyos`, 'utf8').digest('base64')
  if (nonce === undefined) return original
  return createHash('sha256').update(`${original}${nonce}`, 'utf8').digest('base64')
}

async function sessionOf(host: string, username: string): Promise<string> {
  const nonce = Date.now()
  const result = await rpc(host, 'control-panel', 'auth.login', {
    username,
    password: hashPassword(username, password, nonce),
    target: { kind: 'system', service_id: 'control-panel' },
    login_nonce: nonce,
  })
  return String(result.session_token)
}

/** A picture as Desktop stores one (presentation/imageFile.ts AVATAR_IMAGE): 192 px JPEG at 0.85, with a photo's grain. */
async function picture(browser: Browser, hue: number, label: string, run: number): Promise<string> {
  const page = await browser.newPage()
  try {
    return await page.evaluate(([hue, label, run]) => {
      const canvas = document.createElement('canvas')
      canvas.width = canvas.height = 192
      const g = canvas.getContext('2d')!
      const fill = g.createLinearGradient(0, 0, 192, 192)
      fill.addColorStop(0, `hsl(${hue} 70% 60%)`)
      fill.addColorStop(1, `hsl(${hue + 50} 70% 30%)`)
      g.fillStyle = fill
      g.fillRect(0, 0, 192, 192)
      const image = g.getImageData(0, 0, 192, 192)
      let seed = hue * 100_003 + run + 1
      const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647
      for (let i = 0; i < image.data.length; i += 4) {
        const n = (random() - 0.5) * 50
        image.data[i] += n
        image.data[i + 1] += n
        image.data[i + 2] += n
      }
      g.putImageData(image, 0, 0)
      g.fillStyle = '#fff'
      g.font = 'bold 80px sans-serif'
      g.textAlign = 'center'
      g.textBaseline = 'middle'
      g.fillText(label, 96, 100)
      return canvas.toDataURL('image/jpeg', 0.85)
    }, [hue, label, run] as const)
  } finally {
    await page.close()
  }
}

/** The picture a DID document carries, wherever presentDidDocument looks for a person's (profile first). */
function documentPicture(text: string): string | undefined {
  let body = JSON.parse(text) as unknown
  if (body && typeof body === 'object' && 'didDocument' in (body as JsonRecord)) body = (body as JsonRecord).didDocument
  if (typeof body === 'string') body = JSON.parse(Buffer.from(body.split('.')[1], 'base64url').toString('utf8'))
  const doc = (body ?? {}) as JsonRecord
  const profile = (doc.profile ?? {}) as JsonRecord
  return [profile.avatar, profile.avatar_url, doc.avatar].find((value): value is string => typeof value === 'string' && value.length > 0)
}

/** Which of the run's pictures `value` is, so that a log line or a failure reads as words, not a data URL. */
function named(value: unknown): string {
  if (value === ABSENT) return 'not on the page'
  if (typeof value !== 'string' || !value) return 'no picture'
  const match = Object.entries(pictures).find(([, picture]) => picture === value)
  return match ? `the ${match[0]} picture` : `another picture (${value.slice(0, 24)}…, ${value.length} chars)`
}

/** Polls until `probe` answers something truthy; the last answer either way. */
async function until<T>(probe: () => Promise<T>, timeoutMs: number): Promise<T> {
  const started = Date.now()
  for (;;) {
    const value = await probe().catch(() => undefined as T)
    if (value || Date.now() - started > timeoutMs) return value
    await new Promise((resolve) => setTimeout(resolve, 3000))
  }
}

const ABSENT = 'absent'
/** The `src` of the picture inside `slot`, once there is one; null when it stays the initial or glyph; ABSENT without the slot. */
async function pictureIn(slot: Locator, timeoutMs = 20_000): Promise<string | null> {
  if (!(await slot.waitFor({ state: 'visible', timeout: 30_000 }).then(() => true, () => false))) return ABSENT
  const img = slot.locator('img').first()
  return img.waitFor({ state: 'attached', timeout: timeoutMs }).then(() => img.getAttribute('src'), () => null)
}

async function signInDesktop(page: Page) {
  await page.addInitScript(() => {
    try { window.localStorage.setItem('buckyos.prototype.locale.v1', 'en') } catch { /* no storage */ }
  })
  await page.goto(`https://${viewerZone}/`)
  await page.getByLabel('Username').fill(viewerUser)
  await page.getByLabel('Password').fill(password)
  await page.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(page.getByTestId('desktop-taskbar')).toBeVisible({ timeout: 60_000 })
}

const pictures = { peer: '', peerNew: '', viewer: '' }
const peerPictures = () => [named(pictures.peer), named(pictures.peerNew)]
let peerToken = ''
let viewerToken = ''
let signedInAt = 0
async function fresh() {
  if (Date.now() - signedInAt < 5 * 60_000) return
  peerToken = await sessionOf(peerZone, peerUser)
  viewerToken = await sessionOf(viewerZone, viewerUser)
  signedInAt = Date.now()
}
/** Contacts are kept per owner: a `contact.*` call without one reads the Zone's own book, not the person's. */
const asOwner = (did: string, method: string, params: JsonRecord) =>
  method.startsWith('contact.') ? { contact_mgr_owner: did, ...params } : params
const peer = (method: string, params: JsonRecord) => rpc(peerZone, 'msg-center', method, asOwner(peerDid, method, params), peerToken)
const viewer = (method: string, params: JsonRecord) => rpc(viewerZone, 'msg-center', method, asOwner(viewerDid, method, params), viewerToken)
const setPicture = (host: string, token: string, avatar: string | null) =>
  rpc(host, 'control-panel', 'user.profile.set', { avatar }, token)

/** Not friends, so that the group is seen as by someone who has not added the peer. */
async function unfriend() {
  const contact = await viewer('contact.get_contact', { did: peerDid }).catch(() => null)
  if ((contact as JsonRecord | null)?.friend_state === 'friend') {
    await viewer('contact.remove_friend', { did: peerDid, notify: true })
  }
  const back = await peer('contact.get_contact', { did: viewerDid }).catch(() => null)
  if ((back as JsonRecord | null)?.friend_state === 'friend') {
    await peer('contact.remove_friend', { did: viewerDid, notify: true })
  }
}

/** One set of pictures per run, kept for a worker that restarts after a failure; another run's are "another picture". */
const runPictures = join(tmpdir(), `cross-zone-avatar-${process.ppid}.json`)
test.beforeAll(async ({ browser }) => {
  await fresh()
  if (existsSync(runPictures)) {
    Object.assign(pictures, JSON.parse(readFileSync(runPictures, 'utf8')))
  } else {
    const run = Date.now() % 100_000
    pictures.peer = await picture(browser, 200, peerUser[0].toUpperCase(), run)
    pictures.peerNew = await picture(browser, 20, peerUser[0].toUpperCase(), run)
    pictures.viewer = await picture(browser, 120, viewerUser[0].toUpperCase(), run)
    writeFileSync(runPictures, JSON.stringify(pictures))
  }
  await setPicture(peerZone, peerToken, pictures.peer)
  await setPicture(viewerZone, viewerToken, pictures.viewer)
  console.log(`pictures: ${peerUser} ${pictures.peer.length} chars, ${viewerUser} ${pictures.viewer.length} chars`)
})

test('the peer\'s own Zone keeps the picture; both Zones answer their public profile with it', async () => {
  test.setTimeout(15 * 60_000)
  const own = (await rpc(peerZone, 'control-panel', 'user.get', { user_id: peerUser }, peerToken)).profile as JsonRecord
  expect(own.avatar, 'the peer\'s Zone stored the picture').toBe(pictures.peer)
  const profileOf = async (host: string) => {
    const answer = await call(host, 'GET', `/1.0/identifiers/${peerDid}?type=user`, undefined, { accept: 'application/json' })
    const found = answer.status === 200 ? documentPicture(answer.text) : undefined
    console.log(`${host} /1.0/identifiers/${peerDid}?type=user: HTTP ${answer.status}, picture ${named(found)}` +
      (answer.status === 200 ? '' : `, body ${answer.text.slice(0, 300)}`))
    return { status: answer.status, found }
  }
  const home = await profileOf(peerZone)
  expect.soft(home.status, `${peerZone} resolves the profile of ${peerDid}`).toBe(200)
  expect.soft(named(home.found), `${peerZone}: the profile of ${peerDid} carries their picture`).toBe(named(pictures.peer))
  const viewing = await until(async () => {
    const answer = await profileOf(viewerZone)
    return answer.found === pictures.peer ? answer : undefined
  }, 11 * 60_000) ?? await profileOf(viewerZone)
  expect.soft(viewing.status, `${viewerZone} resolves the profile of ${peerDid}`).toBe(200)
  expect.soft(named(viewing.found), `${viewerZone}: the profile of ${peerDid} carries their picture within its 10-minute cache`).toBe(named(pictures.peer))

  const key = `users/${peerUser}/profile`
  const stored = String((await rpc(peerZone, 'system_config', 'sys_config_get', { key }, peerToken)).value)
  const hidden = JSON.parse(stored) as JsonRecord
  hidden.privacy = { fields: { avatar: { visibility: 'private' } } }
  await rpc(peerZone, 'system_config', 'sys_config_set', { key, value: JSON.stringify(hidden) }, peerToken)
  try {
    const { status, found } = await profileOf(peerZone)
    expect.soft(status, 'a private picture leaves the profile, not the profile itself').toBe(200)
    expect.soft(named(found), 'a picture made private is not in the profile').toBe(named(undefined))
  } finally {
    await rpc(peerZone, 'system_config', 'sys_config_set', { key, value: stored }, peerToken)
  }
  expect.soft(named((await profileOf(peerZone)).found), 'made public again, the picture is back').toBe(named(pictures.peer))
})

test('a member from another Zone shows their picture in the group the viewer hosts', async ({ page }) => {
  test.setTimeout(20 * 60_000)
  await unfriend()
  const created = await viewer('group.create', {
    idempotency_key: `avatar-${runId}`,
    configuration: { profile: { name: `avatar-${runId}` }, default_session: { history: 'all' } },
  })
  const group = String(created.group_did)
  // A lookup before the document is published is remembered as "no such group" for ten minutes.
  const documentHost = group.startsWith('did:web:') ? group.slice('did:web:'.length) : `${group.slice('did:bns:'.length)}.${viewerZone.split('.').slice(1).join('.')}`
  expect(await until(async () => {
    const answer = await call(viewerZone, 'GET', '/.well-known/did.json', undefined, { Host: documentHost })
    return answer.status === 200 && answer.text.startsWith('ey')
  }, 180_000), `the document of ${group} is published`).toBe(true)
  const link = await viewer('group.create_invite_link', { group_did: group, max_uses: 1 })
  const joined = await peer('group.request_join', { group_did: group, invite: link.token })
  expect(joined.state, 'the peer joins from their own Zone').toBe('active')
  const at = Date.now()
  const sent = await peer('msg.post_send', {
    idempotency_key: `avatar-${runId}-${at}`,
    msg: { from: peerDid, to: [group], kind: 'group_msg', created_at_ms: at, nonce: at, content: { format: 'text/plain', content: `avatar ${runId}` } },
  })
  expect(sent.ok, 'the peer\'s message is accepted').toBe(true)
  const contact = await viewer('contact.get_contact', { did: peerDid }).catch(() => null) as JsonRecord | null
  console.log(`viewer's contact for ${peerDid}: ${contact?.did ? `friend_state ${String(contact.friend_state)}, picture ${named(contact.avatar)}` : 'none'}`)
  if (contact?.did && contact.avatar !== pictures.peer) {
    const followed = await until(async () => {
      await fresh()
      await viewer('contact.list_contacts', { query: {} })
      const c = await viewer('contact.get_contact', { did: peerDid }) as JsonRecord
      return c?.avatar === pictures.peer ? c : undefined
    }, 11 * 60_000)
    console.log(`after a contact list, the viewer's contact has ${followed ? 'the peer picture' : named((await viewer('contact.get_contact', { did: peerDid }) as JsonRecord).avatar)}`)
  }

  await signInDesktop(page)
  await page.goto(`https://${viewerZone}/messagehub?entityId=${encodeURIComponent(group)}`)
  await expect(page.getByText(`avatar ${runId}`).first()).toBeVisible({ timeout: 60_000 })
  const sender = await pictureIn(page.locator(`[data-testid="message-avatar"][data-did="${peerDid}"]`).first())
  console.log(`Message Hub sender picture: ${named(sender)}`)
  expect.soft(named(sender), 'beside the peer\'s message: their picture').toBe(named(pictures.peer))
  const members = page.getByTestId('group-panel')
  if (!(await members.isVisible())) await page.getByRole('button', { name: /group info|details|members/i }).first().click().catch(() => undefined)
  const member = await pictureIn(members.locator(`[data-testid="avatar-profile"][data-did="${peerDid}"]`).first())
  console.log(`Message Hub member picture: ${named(member)}`)
  expect.soft(named(member), 'in the member list: their picture').toBe(named(pictures.peer))
  await page.screenshot({ path: test.info().outputPath('group.png') })
})

test('friends across Zones get each other\'s picture, and a new one later', async () => {
  test.setTimeout(30 * 60_000)
  await unfriend()
  const sent = await peer('contact.send_friend_request', { did: viewerDid, message: `avatar ${runId}` })
  expect(['outgoing_pending', 'friend']).toContain(sent.friend_state)
  const request = await until(async () => {
    const page = await viewer('contact.list_friend_requests', { direction: 'incoming', state: 'pending' })
    return (page.items as JsonRecord[] | undefined)?.find((item) => item.peer_did === peerDid)
  }, 90_000)
  expect(request, 'the request reaches the viewer\'s Zone').toBeTruthy()
  console.log(`request: peer_avatar ${named(request!.peer_avatar)}`)
  expect.soft(named(request!.peer_avatar), 'the request carries the peer\'s picture').toBe(named(pictures.peer))
  await viewer('contact.respond_friend_request', { request_id: request!.request_id, decision: 'accept' })

  const contact = await until(async () => {
    const c = await viewer('contact.get_contact', { did: peerDid }) as JsonRecord
    return c?.avatar === pictures.peer ? c : undefined
  }, 60_000) ?? await viewer('contact.get_contact', { did: peerDid }) as JsonRecord
  expect(contact.friend_state).toBe('friend')
  console.log(`viewer's contact for the peer: ${named(contact.avatar)}`)
  expect.soft(named(contact.avatar), 'the viewer\'s contact has the peer\'s picture').toBe(named(pictures.peer))
  const back = await until(async () => {
    const c = await peer('contact.get_contact', { did: viewerDid }) as JsonRecord
    return c?.friend_state === 'friend' && c.avatar === pictures.viewer ? c : undefined
  }, 90_000) ?? await peer('contact.get_contact', { did: viewerDid }) as JsonRecord
  expect(back.friend_state, 'the acceptance reaches the peer\'s Zone').toBe('friend')
  console.log(`peer's contact for the viewer: ${named(back.avatar)}`)
  expect.soft(named(back.avatar), 'the peer\'s contact has the viewer\'s picture').toBe(named(pictures.viewer))

  await setPicture(peerZone, peerToken, pictures.peerNew)
  const changed = Date.now()
  const later = await until(async () => {
    await fresh()
    await viewer('contact.list_contacts', { query: {} })
    await new Promise((resolve) => setTimeout(resolve, 27_000))
    const c = await viewer('contact.get_contact', { did: peerDid }) as JsonRecord
    return c?.avatar === pictures.peerNew ? c : undefined
  }, 21 * 60_000)
  const now = (await viewer('contact.get_contact', { did: peerDid }) as JsonRecord).avatar
  console.log(`${Math.round((Date.now() - changed) / 1000)} s after the peer changed their picture, the viewer's contact has ${now === pictures.peerNew ? 'the new one' : now === pictures.peer ? 'the old one' : named(now)}`)
  expect.soft(named(later?.avatar), 'the peer\'s new picture reaches the viewer within 21 minutes').toBe(named(pictures.peerNew))
  pictures.peer = pictures.peerNew
  writeFileSync(runPictures, JSON.stringify(pictures))
})

test('a collaborator from another Zone shows their picture in the workspace', async ({ browser }) => {
  await fresh()
  const title = `avatar-${runId}`
  const ws = await rpc(viewerZone, 'aiworkspace', 'ws.create', { title }, viewerToken)
  const workspaceId = String(ws.workspace_id)
  const workspaceHost = `aiws-${workspaceId.replace(/^ws_/, '')}.${viewerZone}`
  const at = { workspace_id: workspaceId }
  const owner = String((await rpc(viewerZone, 'aiworkspace', 'ws.get_info', at, viewerToken)).principal)
  const fields = [
    { field_id: 'title', name: 'Title', type: 'text', required: true },
    { field_id: 'status', name: 'Status', type: 'select', required: true, default: 'todo', options: [{ option_id: 'todo', label: 'To do' }, { option_id: 'done', label: 'Done' }] },
    { field_id: 'order', name: 'Order', type: 'text', nullable: true },
    { field_id: 'due', name: 'Due', type: 'date', nullable: true },
    { field_id: 'done_at', name: 'Completed', type: 'datetime', nullable: true },
    { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
    { field_id: 'assignee', name: 'Assignee', type: 'person', multiple: true, nullable: true },
  ]
  const commit = (key: string, epoch: unknown, operations: JsonRecord[]) => rpc(viewerZone, 'aiworkspace', 'doc.commit', {
    ...at, epoch, protocol_version: aiwsProtocol, session_id: 'dv-avatar', idempotency_key: `avatar-${runId}-${key}`, operations,
  }, viewerToken)
  const surface = await commit('surface', ws.epoch, [
    { op: 'entity.create', entity_id: 'free-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'free', title: 'Free' } },
    { op: 'entity.create', entity_id: 'free', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode: 'free' }, title: 'Free', content_folder_id: 'free-content' } },
  ])
  expect(surface.status, JSON.stringify(surface)).toBe('accepted')
  // A to-do with an assignee field: the people faces. A Zone without the field type rejects it; the avatar stack is still checked.
  const todo = await commit('todo', (await rpc(viewerZone, 'aiworkspace', 'ws.get_info', at, viewerToken)).epoch, [
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: 'free-content', order_key: 'a', name: 'Tasks', payload: { title_field_id: 'title', fields } },
    { op: 'entity.create', entity_id: 'tl', type_id: 'buckyos.container', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 40, w: 520, h: 400 },
      payload: { kind: 'todo', layout: { mode: 'data' }, title: 'Trip', bindings: { items: { entity_id: 'tasks' } } } },
    { op: 'table.insert_records', source_id: 'tasks', records: [
      { record_id: 'mine', values: { title: 'Book hotel', status: 'todo', order: 'b', assignee: [owner] } },
      { record_id: 'theirs', values: { title: 'Buy tickets', status: 'todo', order: 'd', assignee: [peerDid] } },
    ] },
  ]).catch((error: Error) => ({ status: 'rejected', error: error.message }))
  const withTodo = todo.status === 'accepted'
  if (!withTodo) {
    const reason = `this Zone's workspace takes no to-do with a multi-person field (${JSON.stringify(todo).slice(0, 160)})`
    test.info().annotations.push({ type: 'not verified', description: `assignee faces: ${reason}` })
    console.log(`NOT VERIFIED assignee faces: ${reason}`)
  }
  await rpc(viewerZone, 'aiworkspace', 'acl.set_group', { ...at, group_id: 'companions', title: 'Companions' }, viewerToken)
  await rpc(viewerZone, 'aiworkspace', 'acl.set', { ...at, changes: [{ subject: '@companions', resource: '/', allow: ['read', 'append', 'update', 'comment'] }] }, viewerToken)
  const issued = await rpc(viewerZone, 'aiworkspace', 'ws.issue_share', {
    ...at, group_id: 'companions', request_id: randomUUID(), audience: { kind: 'directed', did: peerDid }, methods: { did_login: true }, return_path: `/${title}`,
  }, viewerToken)
  const inviteUrl = String((issued.entry as JsonRecord).share_url)
  const deepLink = `https://${workspaceHost}/${title}`

  const ownerContext = await browser.newContext({ ignoreHTTPSErrors: true })
  const peerContext = await browser.newContext({ ignoreHTTPSErrors: true })
  try {
    const launch = await rpc(viewerZone, 'control-panel', 'auth.prepare_app_launch', { service_id: 'aiworkspace', redirect_url: deepLink }, viewerToken)
    const ownerPage = await ownerContext.newPage()
    await ownerPage.goto(String(launch.callback_url))
    await expect(ownerPage.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspaceId, { timeout: 60_000 })

    // The peer accepts the workspace's invitation with their DID, confirming at their own Zone.
    const peerPage = await peerContext.newPage()
    await peerPage.goto(inviteUrl)
    await expect(peerPage.getByTestId('sso-share-page')).toContainText(peerDid, { timeout: 60_000 })
    const didField = peerPage.getByTestId('sso-did-input')
    if (await didField.isEnabled()) await didField.fill(peerDid)
    await peerPage.getByTestId('sso-did-submit').click()
    await peerPage.waitForURL((url) => url.host === peerZone)
    const username = peerPage.getByLabel('Username')
    const consent = peerPage.getByTestId('sso-federate-consent')
    await expect(username.or(consent)).toBeVisible()
    if (await username.isVisible()) {
      await username.fill(peerUser)
      await peerPage.getByLabel('Password').fill(password)
      await peerPage.getByRole('button', { name: 'Sign In', exact: true }).click()
    }
    await expect(consent).toBeVisible()
    await peerPage.getByTestId('sso-federate-remember').getByRole('checkbox').uncheck()
    await peerPage.getByTestId('sso-federate-approve').click()
    await expect(peerPage.getByTestId('sso-share-identity')).toHaveText(peerDid)
    await peerPage.getByTestId('sso-share-accept').click()
    await peerPage.waitForURL((url) => url.host === workspaceHost && url.pathname !== '/sso_callback', { timeout: 60_000 })
    await expect(peerPage.getByTestId('aiws-principal')).toHaveAttribute('data-principal', peerDid, { timeout: 60_000 })

    // The controls: the owner's own picture on their identity button, and as the assignee of their to-do.
    const own = await pictureIn(ownerPage.getByTestId('aiws-principal'))
    console.log(`workspace, the owner's own identity button: ${named(own)}`)
    expect.soft(named(own), 'control: the owner\'s identity button shows their own picture').toBe(named(pictures.viewer))
    if (withTodo) {
      const ownFace = await pictureIn(ownerPage.locator(`.aiws-face[data-principal="${owner}"]`).first())
      console.log(`workspace, owner's own assignee face: ${named(ownFace)}`)
      expect.soft(named(ownFace), 'control: the owner\'s to-do shows their own picture').toBe(named(pictures.viewer))
    }

    const stack = await pictureIn(ownerPage.locator(`[data-testid="aiws-avatar-other"][data-principal="${peerDid}"]`), 5_000)
    console.log(`workspace avatar stack, the peer: ${named(stack)}`)
    expect.soft(peerPictures(), 'the avatar stack shows the peer\'s picture').toContain(named(stack))
    if (withTodo) {
      const assignee = await pictureIn(ownerPage.locator(`.aiws-face[data-principal="${peerDid}"]`).first(), 5_000)
      console.log(`workspace, the peer as an assignee: ${named(assignee)}`)
      expect.soft(peerPictures(), 'the peer\'s to-do shows their picture').toContain(named(assignee))
    }
    const ownerSeen = await pictureIn(peerPage.locator(`[data-testid="aiws-avatar-other"][data-principal="${owner}"]`), 5_000)
    console.log(`workspace avatar stack seen by the peer, the owner: ${named(ownerSeen)}`)
    expect.soft(named(ownerSeen), 'the peer\'s avatar stack shows the owner\'s picture').toBe(named(pictures.viewer))
    await ownerPage.screenshot({ path: test.info().outputPath('workspace-owner.png') })
    await peerPage.screenshot({ path: test.info().outputPath('workspace-peer.png') })
  } finally {
    await ownerContext.close()
    await peerContext.close()
  }
})
