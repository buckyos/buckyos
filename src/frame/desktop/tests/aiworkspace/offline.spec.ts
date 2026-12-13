import { expect, editCell, grantPersistence, openCard, openDesktop, prepareOffline, saveSummary, serviceWorkerReady, test } from './offline-fixtures'
import { chooseFromZone, closeWorkspace, mainMenu, openSide, openStatus, openWorkspacePage, backToList, workspacePage } from './fixtures'

const ALICE = 'tok-alice'

test('Block snapshots are cached and displayed after an offline cold start', async ({ page, context, api, net }) => {
  const ws = await api.sample(ALICE, `snapshot-offline ${Date.now()}`)
  const bytes = Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="red"/></svg>')
  const asset = await api.uploadAsset(ALICE, ws.workspace_id, bytes)
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'snapshot-def', type_id: 'buckyos.block-def', parent_id: 'data', order_key: 'zz', payload: { def_id: 'test.snapshot', kind: 'html', allow_no_source: true, html: { html: '<div/>', js: 'aiws.ready()' } } },
    { op: 'entity.create', entity_id: 'snapshot-cell', type_id: 'buckyos.cell', parent_id: 'surface-main', order_key: 'zz', payload: { view: { type: 'html' }, def_ref: { entity_id: 'snapshot-def' }, config: { snapshot: { object_id: asset.object_id } } } },
  ])).status).toBe('accepted')
  // design mode shows the snapshot (view mode would run the control)
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'canvas:mode': 'edit' } })
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  await expect(page.getByTestId('aiws-prepare-report')).toContainText('资产已缓存 2 个')
  await net.down()
  await context.setOffline(true)
  await page.close()
  const cold = await context.newPage()
  await cold.goto(`${net.origin}/?scenario=normal`)
  await cold.getByTestId('desktop-app-aiworkspace').click()
  await backToList(cold)
  await expect(cold.getByTestId('aiws-prepared-list')).toBeVisible({ timeout: 30_000 })
  await openCard(cold, ws.workspace_id)
  const snapshot = cold.getByTestId('aiws-html-static-snapshot-cell').locator('img')
  await expect(snapshot).toBeVisible()
  await expect.poll(() => snapshot.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBe(40)
  await expect(cold.locator('.aiws-html-frame')).toHaveCount(0)
})

test('an offline cold start of a workspace address opens the prepared replica in a tab of its own', async ({ page, context, api, net }) => {
  const ws = await api.sample(ALICE, `tab-offline ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'decision', parent_id: 'surface-main-content', order_key: 'z1', type_id: 'buckyos.annotation',
      payload: { kind: 'note', body: '离线讨论', resolution: { text: '已确认' } } },
    { op: 'entity.create', entity_id: 'decision-cell', parent_id: 'surface-main', order_key: 'a1', type_id: 'buckyos.cell', payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'decision' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  // the page lives on the workspace's own origin (T4-8): prepared there, it starts there without the network
  const port = new URL(net.origin).port
  await openWorkspacePage(page, ALICE, ws.workspace_id, null, port)
  await grantPersistence(page.context(), page)
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'direct')
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await openStatus(page)
  await page.getByTestId('aiws-prepare-offline').click()
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica', { timeout: 60_000 })
  await serviceWorkerReady(page)
  await page.close()
  await net.down()
  await context.setOffline(true)
  const cold = await context.newPage()
  await cold.goto(workspacePage(ws.workspace_id, null, port))
  expect(await cold.evaluate(() => navigator.serviceWorker.controller !== null)).toBe(true)
  await expect(cold.getByTestId('aiws-tab').getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', ws.workspace_id, { timeout: 30_000 })
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect(cold.getByTestId('aiws-note-decision').locator('time')).toHaveCount(1)
  await cold.getByTestId('aiws-note-replies-decision').click()
  const result = cold.getByTestId('aiws-annotations-filter').locator('.aiws-note-result')
  await expect(result).toContainText('已确认')
  await expect(result).toContainText('alice')
  await expect(result.locator('time')).toHaveCount(1)
})

test('V15 prepare offline, cut the network, edit, close, cold start offline, reconnect: accepted exactly once', async ({ page, context, api, net }) => {
  const ws = await api.sample(ALICE, `v15 ${Date.now()}`)
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  // the one asset of the sample was pulled into the offline asset area; the application itself is cached too
  await expect(page.getByTestId('aiws-prepare-report')).toContainText('资产已缓存 1 个')
  await expect(page.getByTestId('aiws-app-cache-missing')).toHaveCount(0)
  // served without COOP/COEP: the page is not cross-origin isolated, and opfs-sahpool does not need it
  expect(await page.evaluate(() => window.crossOriginIsolated)).toBe(false)
  const headBefore = await api.headSeq(ALICE, ws.workspace_id)

  // ---- the Zone goes away for real: connection refused for the page, the Worker and the service worker; the browser reports no network either
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-zone-unreachable', 'true')

  // ---- edit a table cell and type into the rich text
  const cell = await editCell(page, 'task-40', '负责人', 'owner', '离线改的负责人')
  await expect(cell).toHaveAttribute('data-state', 'saved_locally')
  await expect(cell.getByTestId('aiws-edit-state')).toHaveText('已保存到本设备')
  await expect(cell).toContainText('离线改的负责人')
  const end = page.getByTestId('aiws-richtext-notes').locator('[data-block-id="n-end"]')
  await end.click()
  await page.keyboard.press('End')
  await page.keyboard.type(' 离线写的文字')
  await openStatus(page)
  await expect(page.locator('[data-testid="aiws-edit-entry"][data-edit-id="rt:notes"]')).toHaveAttribute('data-state', 'saved_locally')
  expect((await saveSummary(page)).unsaved).toBe(0)
  const queued = (await saveSummary(page)).pending
  expect(queued).toBeGreaterThanOrEqual(2)
  // nothing reached the backend
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(headBefore)

  // ---- close the page; open a new one while still offline: a cold start through the service worker
  await page.close()
  const cold = await context.newPage()
  await cold.goto(`${net.origin}/?scenario=normal`)
  await cold.getByTestId('desktop-app-aiworkspace').click()
  await backToList(cold)
  await expect(cold.getByTestId('aiws-prepared-list')).toBeVisible({ timeout: 30_000 })
  await expect(cold.getByTestId('aiws-list-error')).toBeVisible()
  // the page did not come from the network: there is none
  expect(await cold.evaluate(() => fetch('/kapi/aiworkspace/healthz').then(() => 'reachable', () => 'unreachable'))).toBe('unreachable')
  expect(await cold.evaluate(() => navigator.serviceWorker.controller !== null)).toBe(true)
  await openCard(cold, ws.workspace_id)
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect(cold.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  // content and the pending queue are there
  const coldCell = cold.getByTestId('aiws-table-cell-all-tasks').getByTestId('aiws-cell-task-40-owner')
  await expect(coldCell).toContainText('离线改的负责人')
  await expect(coldCell).toHaveAttribute('data-state', 'saved_locally')
  await expect(cold.getByTestId('aiws-richtext-notes').locator('[data-block-id="n-end"]')).toContainText('离线写的文字')
  expect((await saveSummary(cold)).pending).toBe(queued)
  // the image comes from the asset area in OPFS
  await expect(cold.getByTestId('aiws-asset-image')).toBeVisible()
  expect(await cold.getByTestId('aiws-asset-image').evaluate((image: HTMLImageElement) => image.naturalWidth)).toBeGreaterThan(0)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(headBefore)

  // ---- reconnect
  await context.setOffline(false)
  await net.up()
  await expect(cold.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await expect.poll(async () => (await saveSummary(cold)).pending, { timeout: 30_000 }).toBe(0)
  const after = await saveSummary(cold)
  expect([after.unsaved, after.local, after.attention]).toEqual([0, 0, 0])
  // exactly once: one commit per queued submission, and the values are what was typed
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(headBefore + queued)
  expect((await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-40', 'owner')).value).toBe('离线改的负责人')
  const text = JSON.stringify(await api.ast(ALICE, ws.workspace_id, 'notes'))
  expect(text.split('离线写的文字').length - 1).toBe(1)
  const changes = await api.rpc(ALICE, 'doc.get_changes', { workspace_id: ws.workspace_id, epoch: ws.epoch, after_seq: headBefore })
  const keys = (changes.changes as { idempotency_key: string }[]).map((change) => change.idempotency_key)
  expect(new Set(keys).size).toBe(queued)
  await expect(coldCell).toContainText('离线改的负责人')
})

test('opening the app offline without anything prepared says so; it is not a blank page', async ({ page, context, net }) => {
  await openDesktop(page, net, ALICE)
  await expect(page.getByTestId('aiws-list')).toBeVisible()
  await serviceWorkerReady(page)
  await net.down()
  await page.close()
  const cold = await context.newPage()
  await cold.goto(`${net.origin}/?scenario=normal`)
  await cold.getByTestId('desktop-app-aiworkspace').click()
  await backToList(cold)
  await expect(cold.getByTestId('aiws-list-error')).toBeVisible({ timeout: 30_000 })
  await expect(cold.getByTestId('aiws-list-error')).toContainText('Zone 连不上')
  await expect(cold.getByTestId('aiws-prepared-list')).toContainText('本设备上没有准备过离线的工作区')
})

test('V15 application resources missing from the cache: a clear state instead of a blank page; local data untouched', async ({ page, context, api, net }) => {
  const ws = await api.sample(ALICE, `v15-missing ${Date.now()}`)
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  await net.down()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-zone-unreachable', 'true') // whatever the browser says of its network
  const cell = await editCell(page, 'task-40', '负责人', 'owner', '资源丢失前的输入')
  await expect(cell).toHaveAttribute('data-state', 'saved_locally')
  // the browser evicts one cached application file (here: the Replica Worker's script)
  const removed = await page.evaluate(async () => {
    for (const name of await caches.keys()) {
      const cache = await caches.open(name)
      const victim = (await cache.keys()).find((request) => /replica\.worker/.test(request.url))
      if (victim && await cache.delete(victim)) return victim.url
    }
    return null
  })
  expect(removed).toMatch(/replica\.worker/)
  await page.close()

  const cold = await context.newPage()
  const response = await cold.goto(`${net.origin}/?scenario=normal`)
  expect(response?.status()).toBe(503)
  await expect(cold.getByTestId('desktop-offline-unavailable')).toBeVisible()
  await expect(cold.getByTestId('desktop-offline-unavailable')).toContainText('无法离线启动')
  await expect(cold.getByTestId('desktop-offline-unavailable')).toContainText('缺少 1 个文件')
  await expect(cold.getByTestId('desktop-offline-unavailable')).toContainText('离线数据没有被改动')

  // with the network back the application loads again and the input saved before is still queued, then sent
  await net.up()
  await cold.getByRole('button', { name: /重新载入/ }).click()
  await cold.getByTestId('desktop-app-aiworkspace').click()
  await backToList(cold)
  await openCard(cold, ws.workspace_id)
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect.poll(async () => (await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-40', 'owner')).value, { timeout: 30_000 }).toBe('资源丢失前的输入')
  await expect.poll(async () => (await saveSummary(cold)).pending, { timeout: 30_000 }).toBe(0)
})

test('persistent storage refused by the browser: offline is unavailable with the reason, the window stays online direct', async ({ page, api, net }) => {
  const ws = await api.sample(ALICE, `no-persist ${Date.now()}`)
  await openDesktop(page, net, ALICE)
  await openCard(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await openStatus(page)
  await page.getByTestId('aiws-prepare-offline').click()
  await expect(page.getByTestId('aiws-offline-unavailable')).toContainText('离线不可用')
  await expect(page.getByTestId('aiws-offline-unavailable')).toContainText('持久化存储')
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'direct')
  // nothing was stored and editing works as before, directly against the backend
  expect(await page.evaluate(() => window.localStorage.getItem('aiworkspace.offline.index'))).toBeNull()
  const cell = await editCell(page, 'task-40', '负责人', 'owner', '直连修改')
  await expect(cell).toContainText('直连修改')
  await expect.poll(async () => (await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-40', 'owner')).value).toBe('直连修改')
})

test('a reader without workspace-level read cannot prepare: the backend\'s refusal is shown', async ({ page, api, net }) => {
  const ws = await api.sample(ALICE, `scoped ${Date.now()}`)
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: 'surface-main', allow: ['read'] }] })
  await openDesktop(page, net, 'tok-bob')
  await grantPersistence(page.context(), page)
  await openCard(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live')
  await openStatus(page)
  await page.getByTestId('aiws-prepare-offline').click()
  await expect(page.getByTestId('aiws-offline-unavailable')).toContainText('PERMISSION_DENIED')
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'direct')
})

test('offline: undo removes an unsent submission without the network; write locks say they need the backend', async ({ page, api, net }) => {
  const ws = await api.sample(ALICE, `offline-misc ${Date.now()}`)
  const meta = (await api.rpc(ALICE, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'project-info' })).meta_rev
  expect((await api.commit(ALICE, ws, [{ op: 'entity.set_write_policy', entity_id: 'project-info', policy: 'lock_required', expect: { rev: meta } }])).status).toBe('accepted')
  // a URL query table: its rows live at the source, the replica holds only the definition
  expect((await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'events', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'v', payload: {
      data_mode: 'url_query', source_ref: { kind: 'url_query', source_url: 'fixture://events?rows=1000&snapshot=1', query: {} },
      fields: [{ field_id: 'event_id', name: '事件', type: 'text' }] } },
    { op: 'entity.create', entity_id: 'cell-events', type_id: 'buckyos.cell', parent_id: 'surface-main', order_key: 'w', payload: { source_ref: { entity_id: 'events' }, view: { type: 'table' }, title: '事件（URL 查询表）' } },
  ])).status).toBe('accepted')
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  // Reopening after the cut needs a fresh replica Worker from the application cache.
  await serviceWorkerReady(page)
  // online, the holder window forwards the query of this table to the backend (no error is shown)
  await expect(page.getByTestId('aiws-table-cell-events')).toBeVisible()
  await expect(page.getByTestId('aiws-table-error-cell-events')).toHaveCount(0)
  await net.down()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })

  // a pending submission is an undo entry of its own: undoing it is a local removal
  const cell = await editCell(page, 'task-40', '负责人', 'owner', '将被撤销')
  await expect(cell).toHaveAttribute('data-state', 'saved_locally')
  expect((await saveSummary(page)).pending).toBe(1)
  await expect(page.getByTestId('aiws-undo')).toHaveText('撤销 1')
  await page.getByTestId('aiws-undo').click()
  await expect.poll(async () => (await saveSummary(page)).pending).toBe(0)
  await expect(cell).toContainText('林')
  await expect(cell).not.toContainText('将被撤销')
  await expect(page.getByTestId('aiws-undo-problem')).toHaveCount(0)
  // redo queues the same operations again
  await page.getByTestId('aiws-redo').click()
  await expect.poll(async () => (await saveSummary(page)).pending).toBe(1)
  await expect(cell).toContainText('将被撤销')

  // a lock_required object is read-only while the backend is unreachable
  const lock = page.getByTestId('aiws-lock-project-info')
  await lock.getByTestId('aiws-lock-acquire').click()
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '需要写锁的对象在后台不可达时只读' })).toBeVisible()
  await expect(lock).toHaveAttribute('data-held', 'false')
  // the record form (UI 框架 PRD §7.3) offers no enabled input while it is read-only
  await expect(page.getByTestId('aiws-record-project-info').locator('input:not([disabled]), textarea:not([disabled]), select:not([disabled])')).toHaveCount(0)

  // a URL query table opened offline: no rows are invented, the view says its data needs the backend
  await closeWorkspace(page)
  await openCard(page, ws.workspace_id)
  await expect(page.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await expect(page.getByTestId('aiws-table-error-cell-events')).toContainText('URL 查询表')
  await expect(page.getByTestId('aiws-table-error-cell-events')).toContainText('当前离线')
  await expect(page.getByTestId('aiws-table-cell-events').getByTestId('aiws-row')).toHaveCount(0)
  await expect(page.getByTestId('aiws-table-cell-all-tasks').getByTestId('aiws-cell-task-40-owner')).toContainText('将被撤销')

  await net.up()
  await expect.poll(async () => (await api.cell(ALICE, ws.workspace_id, 'tasks', 'task-40', 'owner')).value, { timeout: 40_000 }).toBe('将被撤销')
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
})

test('脑图 offline: the replica checks a mind map edit like the service (a node under a node, "auto" placement) and it is accepted once back online', async ({ page, context, api, net }) => {
  const { readFileSync } = await import('node:fs')
  const { resolve } = await import('node:path')
  const ws = await api.rpc(ALICE, 'ws.create', { title: `mindmap-offline ${Date.now()}` }) as { workspace_id: string; epoch: string }
  const fixture = JSON.parse(readFileSync(resolve('../aiworkspace/fixtures/mindmap/commits.json'), 'utf8')) as { commits: { operations: Record<string, unknown>[] }[] }
  for (const commit of fixture.commits.slice(0, 2)) expect((await api.commit(ALICE, ws, commit.operations) as { status: string }).status).toBe('accepted')
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'surface:active': 's-mind', mode: 'canvas' } })
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  const headBefore = await api.headSeq(ALICE, ws.workspace_id)
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  if (await page.getByTestId('aiws-top-canvas').isVisible()) await page.getByTestId('aiws-top-canvas').click()
  await page.keyboard.press('Escape')
  await page.getByTestId('aiws-canvas-block-min-3').click()
  await page.keyboard.press('Tab')
  await expect(page.locator('[data-testid^="aiws-mindnode-edit-"]')).toBeVisible()
  await page.keyboard.type('离线加的节点')
  await page.keyboard.press('Enter')
  await openStatus(page)
  await expect.poll(async () => (await saveSummary(page)).pending).toBeGreaterThanOrEqual(2)
  expect((await saveSummary(page)).attention).toBe(0)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(headBefore)
  await context.setOffline(false)
  await net.up()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await expect.poll(async () => (await saveSummary(page)).pending, { timeout: 30_000 }).toBe(0)
  const node = (await api.outline(ALICE, ws.workspace_id)).find((e: Record<string, unknown>) => e.title === '离线加的节点')
  expect(node?.parent_id).toBe('min-3')
  expect(node?.placement).toEqual({ x: 'auto', y: 'auto', w: 'auto', h: 'auto' })
})

test('扩展控件 Q29 offline: a property written offline while its control is rebuilt is refused on replay, with the notice', async ({ page, context, api, net }) => {
  const ws = await api.freeCanvas(ALICE, `q29-offline ${Date.now()}`)
  const component = (title: string) => ({ manifest_version: 3, ident: { author_did: 'did:bns:alice', name: 'q29-e2e' }, kind: 'declarative', title, allow_no_source: true, entry: 'declarative.json',
    config_schema: { type: 'object', properties: { color: { type: 'string', default: '#000000' } } } })
  const built = await api.build(ALICE, ws.workspace_id, { 'component.json': component('Q29'), 'declarative.json': { items: [{ kind: 'text', text: 'card' }] } })
  expect((await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'card', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 40, y: 40, w: 240, h: 120 },
    payload: { view: { type: 'declarative' }, def_ref: { entity_id: built.def_entity_id }, config: { color: '#000000' } } }])).status).toBe('accepted')
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'surface:active': 'free', mode: 'canvas' } })
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  if (await page.getByTestId('aiws-top-canvas').isVisible()) await page.getByTestId('aiws-top-canvas').click()
  await page.getByTestId('aiws-canvas-block-card').click()
  await openSide(page, 'inspector')
  await page.getByTestId('aiws-instance-config-color').fill('#ff0000')
  await page.getByTestId('aiws-instance-config-color').press('Enter')
  await openStatus(page)
  await expect.poll(async () => (await saveSummary(page)).pending).toBe(1)
  // meanwhile the control is rebuilt online: the form the write came from followed the old definition
  await api.build(ALICE, ws.workspace_id, { 'component.json': component('Q29 v2'), 'declarative.json': { items: [{ kind: 'text', text: 'card v2' }] } }, { expect: { def_rev: built.def_rev, dir_rev: built.dir_rev } })
  await context.setOffline(false)
  await net.up()
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await expect(page.getByTestId('aiws-notice').filter({ hasText: '控件已更新' }).last()).toBeVisible({ timeout: 40_000 })
  await expect.poll(async () => (await saveSummary(page)).attention, { timeout: 30_000 }).toBe(1)
  expect((await api.read(ALICE, ws.workspace_id, 'card')).content.payload.config).toEqual({ color: '#000000' })
})

test('导入原子化 replica: an import saved locally is sent as one Commit in parts; one undo takes it back', async ({ page, api, net }) => {
  test.setTimeout(180_000)
  const ws = await api.sample(ALICE, `offline-import ${Date.now()}`)
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await page.evaluate(() => {
    const w = window as unknown as { __aiwsTestHooks?: Record<string, unknown> }
    w.__aiwsTestHooks ??= { editors: {} }
    w.__aiwsTestHooks.commitPartBytes = 4096
  })
  const sent: string[] = []
  page.on('request', (request) => {
    if (request.method() !== 'POST' || !request.url().includes('/kapi/aiworkspace')) return
    try { const m = request.postDataJSON()?.method; if (m === 'doc.stage' || m === 'doc.commit') sent.push(m) } catch { /* not JSON */ }
  })
  const tables = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: { type_id?: string; name?: string; deleted?: boolean }) => e.type_id === 'buckyos.table-source' && e.name === 'big' && !e.deleted)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  // (a table: an import with pictures needs the backend's asset store, which the replica does not plan against)
  await chooseFromZone(page, () => mainMenu(page, 'aiws-menu-insert', 'aiws-menu-import-file', 'aiws-menu-import-table'), { name: 'big.csv', mimeType: 'text/csv', buffer: Buffer.from(['n,label', ...Array.from({ length: 3000 }, (_, i) => `${i},row ${i}`)].join('\n')) })
  const dialog = page.getByTestId('aiws-table-dialog')
  await dialog.getByTestId('aiws-table-start').click()
  await expect(dialog).toHaveCount(0, { timeout: 60_000 })
  // the replica saved one submission; the send loop delivers it through doc.stage + one doc.commit
  await expect.poll(async () => (await tables()).length, { timeout: 60_000 }).toBe(1)
  const [source] = await tables()
  expect((await api.table(ALICE, ws.workspace_id, { source_id: source.entity_id, limit: 1 })).total).toBe(3000)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
  expect(sent.filter((m) => m === 'doc.stage').length).toBeGreaterThan(1)
  expect(sent.filter((m) => m === 'doc.commit')).toHaveLength(1)
  const report = page.getByTestId('aiws-import-report')
  if (await report.isVisible()) await report.getByTestId('aiws-import-report-close').click()
  // the change stream settles the submission in the replica; from then on its undo is the backend's
  await expect.poll(async () => (await saveSummary(page)).pending, { timeout: 60_000 }).toBe(0)
  await expect(page.getByTestId('aiws-undo')).toHaveText(/撤销 1/)
  await page.getByTestId('aiws-undo').click()
  await expect.poll(async () => (await tables()).length, { timeout: 60_000 }).toBe(0)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 2)
})

test('floating toolbar moves offline, survives reopening and syncs its complete placement once', async ({ page, context, api, net }) => {
  const ws = await api.freeCanvas(ALICE, `floating-offline ${Date.now()}`)
  const world = { x: 50, y: 40, w: 220, h: 54, rotation: 25 }
  const viewport = { anchor: 'bottom-left', dx: 270, dy: 180, w: 200, h: 48, role: 'toolbar' }
  const created = await api.rpc(ALICE, 'doc.commit', { protocol_version: '1.3', workspace_id: ws.workspace_id, epoch: ws.epoch,
    idempotency_key: 'floating-offline', operations: [{ op: 'entity.create', entity_id: 'bar', type_id: 'buckyos.cell', parent_id: 'free',
      order_key: 'a', placement: { ...world, viewport }, payload: { view: { type: 'label' }, title: 'Plan' } }] })
  expect(created.status, JSON.stringify(created)).toBe('accepted')
  await api.rpc(ALICE, 'ws.set_user_state', { workspace_id: ws.workspace_id, entries: { 'surface:active': 'free', mode: 'canvas', 'canvas:mode': 'edit' } })
  await prepareOffline(page, net, ALICE, ws.workspace_id)
  await serviceWorkerReady(page)
  const head = await api.headSeq(ALICE, ws.workspace_id)
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })
  const bar = page.getByTestId('aiws-floating-bar')
  await expect(bar).toBeVisible()
  const offset = () => bar.evaluate((el) => (el as HTMLElement).offsetLeft)
  expect(await offset()).toBe(viewport.dx)
  await bar.click()
  await page.keyboard.press('Shift+ArrowRight')
  await expect.poll(offset).toBe(viewport.dx + 10)
  await openStatus(page)
  await expect.poll(async () => (await saveSummary(page)).pending).toBe(1)
  await closeWorkspace(page)
  await openCard(page, ws.workspace_id)
  await expect(bar).toBeVisible()
  await expect.poll(offset).toBe(viewport.dx + 10)
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head)
  await net.up()
  await context.setOffline(false)
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'bar')).placement, { timeout: 40_000 })
    .toEqual({ ...world, viewport: { ...viewport, dx: viewport.dx + 10 } })
  expect(await api.headSeq(ALICE, ws.workspace_id)).toBe(head + 1)
})
