import assert from 'node:assert/strict'
import { fork, spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { request } from 'node:http'
import { createServer } from 'node:net'
import { join, resolve } from 'node:path'
import { setTimeout as pause } from 'node:timers/promises'

const [directory, pikg, version] = process.argv.slice(2)
assert(directory && pikg && version, 'node verify-trip-upgrade.mjs <capture-trip output> <new PIKG> <new version>')
const owner = 'tok-alice', member = 'tok-bob'
const template = { pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip' }
const ids = ['trip-bar', 'organizer', 'coverage', 'prep-orders', 'finish-trip', 'trip-day-1-nav', 'page-memory-nav']
const port = async () => {
  const s = createServer().listen(0, '127.0.0.1')
  await once(s, 'listening')
  const { port } = s.address()
  s.close()
  return port
}

const apiPort = await port(), nfsPort = await port(), webPort = await port()
const interactive = process.env.AIWS_E2E_VERIFY_UI === '1' || Boolean(process.env.AIWS_E2E_WEB)
let web, browser
const service = fork(join(import.meta.dirname, 'start-backend.mjs'), [], {
  env: { ...process.env, AIWS_E2E_BACKEND_PORT: apiPort, AIWS_E2E_NDM_PORT: nfsPort, AIWS_E2E_PUBLIC_BASE: `http://aiws-{workspace_id}.localhost:${webPort}` },
})
const base = `http://127.0.0.1:${apiPort}/kapi/aiworkspace`
const nfs = `http://127.0.0.1:${nfsPort}/bucket/v1`
let seq = 0
async function ready() {
  for (let i = 0; i < 500; i++) {
    if (service.exitCode != null) throw new Error('AIWS backend exited')
    if (await fetch(base + '/healthz').then(r => r.ok, () => false) && await fetch(nfs).then(() => true, () => false)) return
    await pause(100)
  }
  throw new Error('Backend did not start')
}
async function startBrowser() {
  const desktop = join(import.meta.dirname, '../..')
  const preview = process.env.AIWS_E2E_WEB ? ['preview', '--outDir', resolve(process.env.AIWS_E2E_WEB)] : []
  web = spawn(join(desktop, 'node_modules/.bin/vite'), [...preview, '--host', '127.0.0.1', '--port', String(webPort), '--strictPort'], {
    cwd: desktop, stdio: 'inherit',
    env: { ...process.env, AIWS_BACKEND: `http://127.0.0.1:${apiPort}`, VITE_NFS_PROXY: `http://127.0.0.1:${nfsPort}` },
  })
  browser = await (await import('@playwright/test')).chromium.launch()
  for (let i = 0; i < 400; i++) {
    if (web.exitCode != null) throw new Error('Vite exited')
    if (await fetch(`http://127.0.0.1:${webPort}`).then(r => r.ok, () => false)) return
    await pause(100)
  }
  throw new Error('Vite did not start')
}
async function openAsMember({ ws, v, head }, upgraded) {
  const { expect } = await import('@playwright/test')
  const page = await browser.newPage({ viewport: { width: 1600, height: 1000 } })
  try {
    const before = await head()
    await page.route('https://tile.openstreetmap.org/**', route => route.abort())
    await page.addInitScript(token => localStorage.setItem('aiworkspace.dev', JSON.stringify({ token })), member)
    await page.goto(`http://aiws-${ws.workspace_id.slice(3)}.localhost:${webPort}/w/s?id=page-itinerary`)
    const block = page.getByTestId('aiws-block-trip-bar')
    if (upgraded) {
      const day = block.frameLocator('iframe.aiws-html-frame').getByTestId('aiws-schedule-day')
      await day.selectOption('D1')
      await expect(page.getByTestId('aiws-block-overview-table')).toContainText('河边赏樱', { timeout: 20000 })
      const pin = page.locator('[data-proj="places-map~pin~places/p1"]')
      await expect(pin).toBeVisible({ timeout: 20000 })
      await day.selectOption('D2')
      await expect(page.getByTestId('aiws-block-overview-table')).toContainText('远足', { timeout: 20000 })
      await expect(pin).toHaveCount(0)
      await day.selectOption('D1')
      await expect(pin).toBeVisible({ timeout: 20000 })
    } else {
      await expect(block.getByRole('note')).toBeVisible({ timeout: 30000 })
    }
    await page.screenshot({ path: join(directory, v + (upgraded ? '-reopened.png' : '-original.png')) })
    assert.equal(await head(), before)
  } finally {
    await page.close()
  }
}
async function rpc(method, params = {}, token = owner, expected) {
  const response = await fetch(base, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ method, params, sys: [++seq, token] }) })
  const { result, error } = await response.json()
  assert(!error, JSON.stringify(error))
  assert.equal(result.error?.code || result.code, expected, method + ' ' + JSON.stringify(result).slice(0, 1400))
  return result
}
async function disconnectBeforeReadingConfirmation(params) {
  const req = request(base, { method: 'POST', agent: false, headers: { 'content-type': 'application/json' } })
  const received = once(req, 'response')
  req.end(JSON.stringify({ method: 'ext.add_from_template', params, sys: [++seq, owner] }))
  const [res] = await received
  res.destroy()
  assert.equal(res.statusCode, 200)
}
async function bind(key, bytes) {
  const bucket_id = 'user/aiworkspace/alice/exports'
  const response = await fetch(`${nfs}/${bucket_id}/${key}`, { method: 'PUT', body: bytes })
  assert(response.ok, await response.text())
  return { bucket_id, key }
}
async function restore(v) {
  const data = JSON.parse(readFileSync(join(directory, v + '.json')))
  const bytes = readFileSync(join(directory, v + '.bcanvas'))
  assert.equal(createHash('sha256').update(bytes).digest('hex'), data.sha256[v + '.bcanvas'])
  const { workspace_id } = await rpc('ws.import', { ...await bind(v + '.bcanvas', bytes), semantics: 'new' })
  const ws = { workspace_id }
  for (const { group_id, title, description, members } of data.groups.groups) {
    await rpc('acl.set_group', { ...ws, group_id, title, description })
    await rpc('acl.members', { ...ws, group_id, add: members.map(m => m.member) })
  }
  await rpc('acl.set', { ...ws, changes: data.acl.entries.map(({ subject, allow, deny, resource }) => ({ subject, allow, deny, resource: resource.entity_id || '/' })) })
  await rpc('ws.set_user_state', { ...ws, entries: data.personal.entries })
  const read = async entity_id => (await rpc('doc.read', { ...ws, entity_id })).content.payload
  const info = () => rpc('ws.get_info', ws)
  const head = async () => (await info()).head_seq
  const check = async () => {
    const { entities } = await rpc('doc.outline', ws)
    assert.deepEqual(entities.find(e => e.entity_id === 'overview-table').placement, data.entities['overview-table'].placement)
    for (const [id, entity] of Object.entries(data.entities)) {
      const saved = entity.content.payload
      if (saved.kind === 'surface') assert.deepEqual((await read(id)).config?.reading, saved.config?.reading, id)
    }
    assert.deepEqual((await info()).settings.theme, data.info.settings.theme)
    assert.deepEqual((await rpc('ws.get_user_state', ws)).entries, data.personal.entries)
    assert.equal((await read('trip-day-1-plan')).source_ref.entity_id, 'plan')
    assert.equal((await read('overview-table')).source_ref.entity_id, 'plan')
    const photo = (await read('photos-d')).members['river.png']
    assert.equal(photo.kind, 'file')
    const response = await fetch(`${base}/asset/${workspace_id}/${photo.object_id}`, { headers: { authorization: 'Bearer ' + owner } })
    assert.equal(response.status, 200)
    assert.equal((await response.arrayBuffer()).byteLength, photo.size)
    assert.equal((await rpc('doc.read', { ...ws, entity_id: 'plan', selector: { kind: 'table_cell', record_id: 'i5', field_id: 'note' } })).content.value, '保留用户修改')
    const notes = Object.entries(data.entities).filter(([,e]) => e.type_id === 'buckyos.annotation')
    assert(notes.length > 0)
    for (const [id, note] of notes) assert.deepEqual((await read(id)).resolution, note.content.payload.resolution)
  }
  await check()
  for (const id of ids) assert.equal((await read(id)).view.type, 'richtext')
  return { ws, v, read, info, head, check, before: await head() }
}
async function migrate({ ws, v, read, info, head, check, before }) {
  const args = { ...ws, ...template, parent_id: 'data', migration: true }
  const acl = async () => (await rpc('acl.query', { ...ws, by: 'all' })).entries
  const access = await acl()
  const preview = async () => {
    const result = await rpc('ext.add_from_template', { ...args, dry_run: true })
    assert.equal(result.head_seq, await head())
    return result
  }
  const confirm = p => ({ ...args, dry_run: false, expect_epoch: p.epoch, expect_head_seq: p.head_seq, expect_digest: p.digest })
  assert.equal(await head(), before)
  const first = await preview()
  console.log(v, ws.workspace_id, first.changes, first.warnings)
  if (v === '0.1.8') {
    assert.equal(first.warnings.length, 1)
    assert(first.warnings[0].includes('plan.group'))
  } else {
    assert.deepEqual(first.warnings, [])
  }
  for (const id of ids) assert(first.changes.includes(id + '.view'))
  assert.equal(await head(), before)
  await rpc('ext.add_from_template', { ...confirm(first), expect_digest: 'stale' }, owner, 'REVISION_CONFLICT')
  const conflict = await rpc('doc.commit', { ...ws, epoch: first.epoch, protocol_version: '1.3', idempotency_key: 'conflict', session_id: 'test', operations: [
    { op: 'entity.set_props', entity_id: 'overview-table', key: 'config', props: { custom_layout: 'retain' } },
  ] })
  assert.equal(conflict.status, 'accepted')
  await rpc('ext.add_from_template', confirm(first), owner, 'REVISION_CONFLICT')
  const apply = async (disconnect = false) => {
    const p = await preview()
    const result = disconnect
      ? await disconnectBeforeReadingConfirmation(confirm(p))
      : await rpc('ext.add_from_template', confirm(p))
    await rpc('ext.add_from_template', confirm(p), owner, 'REVISION_CONFLICT')
    const repeated = await preview()
    assert.equal(repeated.head_seq, p.head_seq + 1)
    if (!disconnect) assert.equal(result.head_seq, repeated.head_seq)
    assert.deepEqual(repeated.changes, [])
    assert.equal((await rpc('ext.add_from_template', confirm(repeated))).created, false)
    assert.equal(await head(), repeated.head_seq)
    assert.equal((await read('overview-table')).config.custom_layout, 'retain')
    await check()
    assert.deepEqual(await acl(), access)
    for (const id of ids) {
      const cell = await read(id)
      assert.equal(cell.view.type, 'html')
      assert.equal((await read(cell.def_ref.entity_id)).kind, 'html')
    }
    assert.equal((await read('trip-day-1-nav')).config.day, 1)
    assert.equal((await read('trip-day-1-plan')).config.stop_fields.date, 'date')
    assert.equal((await read('trip-day-1-photos')).config.item_fields.date, 'date')
    assert.equal((await read('page-memory-highlights')).config.item_fields.date, 'date')
    assert.equal((await read('trip-day-1')).config.instance.seed, 'trip-day-1')
    assert.equal((await read('page-memory')).config.instance.seed, 'page-memory')
    assert.equal((await read('page-memory-nav')).config.mode, 'publish')
    assert.equal((await read('places-map')).bindings.stops.selector.cell_id, 'overview-table')
    return result
  }
  const done = await apply()
  const undo = await rpc('doc.undo', { ...ws, epoch: first.epoch, commit_id: done.commit_id, idempotency_key: 'undo' })
  assert.equal(undo.status, 'accepted', JSON.stringify(undo))
  await check()
  for (const id of ids) assert.equal((await read(id)).view.type, 'richtext')
  await apply(true)
  const copy = await rpc('ws.clone', ws)
  const { download } = await rpc('doc.export', { ...ws, mode: 'share', self_contained: true })
  const bytes = await fetch(`${nfs}/${download.bucket_id}/${download.key}?token=${encodeURIComponent(download.token)}`).then(r => r.arrayBuffer())
  const restored = await rpc('ws.import', { ...await bind('copy.bcanvas', bytes), semantics: 'new' })
  for (const { workspace_id } of [copy, restored]) {
    assert.equal((await rpc('doc.read', { workspace_id, entity_id: 'organizer' })).content.payload.view.type, 'html')
    assert.equal((await rpc('doc.read', { workspace_id, entity_id: 'trip-day-1-plan' })).content.payload.source_ref.entity_id, 'plan')
  }
  console.log(v, 'before', before, 'after edit, migration, undo, migration', (await info()).head_seq)
}

try {
  await ready()
  const preinstalled = !!process.env.AIWS_E2E_PIKG
  const library = async token => (await rpc('ext.list_library', {}, token)).packages
  if (!preinstalled) assert.deepEqual(await library(owner), [])
  const samples = []
  for (const v of ['0.1.8', '0.1.9']) samples.push(await restore(v))
  if (interactive) {
    await startBrowser()
    for (const sample of samples) await openAsMember(sample, false)
  }
  if (!preinstalled) {
    const installed = await rpc('ext.install', { pikg: await bind('new.pikg', readFileSync(pikg)) }, 'tok-alice-cli')
    assert.equal(installed.pkg_id, template.pkg_id)
    assert.deepEqual(await library(member), [])
  }
  assert.equal((await library(owner))[0].version, version)
  const modified = await rpc('ws.clone', samples[1].ws)
  const target = { workspace_id: modified.workspace_id }
  const setup = await rpc('doc.commit', { ...target, epoch: (await rpc('ws.get_info', target)).epoch,
    protocol_version: '1.3', idempotency_key: 'custom', session_id: 'test', operations: [
      { op: 'entity.set_props', entity_id: 'coverage', key: 'config', props: { custom: true } },
    ] })
  assert.equal(setup.status, 'accepted')
  const args = { ...target, ...template, parent_id: 'data', migration: true }
  const plan = await rpc('ext.add_from_template', { ...args, dry_run: true })
  assert(plan.warnings.some(w => w.startsWith('coverage:')))
  assert(!plan.changes.some(w => w.startsWith('coverage.')))
  await rpc('ext.add_from_template', { ...args, dry_run: false, expect_epoch: plan.epoch, expect_head_seq: plan.head_seq, expect_digest: plan.digest })
  const kept = (await rpc('doc.read', { ...target, entity_id: 'coverage' })).content.payload
  assert(kept.config.custom && kept.view.type === 'richtext')
  for (const sample of samples) await migrate(sample)
  const newWorkspace = await rpc('ext.create_from_template', { ...template, data: { destination: { name: 'Osaka' }, members: [{ name: 'Bob', user_id: 'bob' }] } })
  assert.equal((await rpc('doc.read', { workspace_id: newWorkspace.workspace_id, entity_id: 'trip-bar' }, member)).content.payload.view.type, 'html')
  if (preinstalled) {
    await rpc('ext.add_from_template', { ...samples[0].ws, ...template, parent_id: 'data', migration: true, dry_run: true }, member, 'PERMISSION_DENIED')
  }
  await rpc('ext.uninstall', { pkg_id: template.pkg_id })
  assert.deepEqual(await library(owner), [])
  service.send('restart')
  assert.equal((await once(service, 'message'))[0], 'restarted')
  await ready()
  assert.deepEqual(await library(owner), [])
  await rpc('ext.create_from_template', template, owner, 'NOT_FOUND')
  if (interactive) for (const sample of samples) await openAsMember(sample, true)
  for (const { ws, check } of samples) {
    await check()
    const id = (await rpc('doc.read', { ...ws, entity_id: 'trip-bar' }, member)).content.payload.def_ref.entity_id
    assert.equal((await rpc('doc.read', { ...ws, entity_id: id }, member)).content.payload.kind, 'html')
    await rpc('acl.set', { ...ws, changes: [{ subject: 'bob', resource: 'plan', deny: ['read'] }] })
    await rpc('doc.read', { ...ws, entity_id: 'plan' }, member, 'PERMISSION_DENIED')
  }
  const reinstalled = await rpc('ext.install', { pikg: await bind('reinstall.pikg', readFileSync(pikg)) }, 'tok-alice-cli')
  assert.equal(reinstalled.pkg_id, template.pkg_id)
  assert.equal((await library(owner))[0].version, version)
  for (const sample of samples) await sample.check()
  console.log('PASS', preinstalled ? 'preinstalled' : 'manual', version, 'upgrade, undo, disconnect, retry, replay, copy, uninstall, restart, revocation, reinstall')
} finally {
  try {
    await browser?.close()
  } finally {
    web?.kill('SIGTERM')
    service.kill('SIGTERM')
  }
}
