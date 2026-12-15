import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { devices } from '@playwright/test'
import { test, expect, openWorkspacePage, phoneRow } from './fixtures'

const backup = process.env.AIWS_E2E_PREVIOUS_OVERVIEW
test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })

if (backup) test('Upgrade a copy of a 0.1.20 Overview and keep the itinerary, permissions and custom layout', async ({ api, page }) => {
  const alice = 'tok-alice'
  const { workspace_id } = await api.importPackage(alice, new Uint8Array(readFileSync(backup)).buffer, 'new')
  expect(workspace_id).toBeTruthy()
  const ws = { workspace_id }
  const info = () => api.rpc(alice, 'ws.get_info', ws)
  const { epoch } = await info()
  const read = (id: string) => api.read(alice, workspace_id, id)
  const acl = () => api.rpc(alice, 'acl.groups', ws)
  const rows = async () => (await api.table(alice, workspace_id, { source_id: 'plan' })).rows
  const run = (...args: string[]) => JSON.parse(execFileSync('deno', ['run', '--allow-env=AIWS_TOKEN', '--allow-net',
    '../../tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts', '--endpoint', api.base, '--workspace', workspace_id, ...args],
  { encoding: 'utf8', env: { ...process.env, AIWS_TOKEN: alice } }))
  const reading = { header: { title: 'My journey' }, regions: [{ items: [{ entity_id: 'overview-table' }] }] }
  const original = await read('places-map')
  const placement = { ...original.placement, x: 17, y: 31 }
  const seed = await api.rpc(alice, 'doc.commit', { workspace_id, epoch, protocol_version: '1.3', idempotency_key: 'before-upgrade', operations: [
    { op: 'tree.place', entity_id: 'places-map', placement, expect: { rev: original.struct_rev } },
    { op: 'entity.set_props', entity_id: 'page-itinerary', key: 'config', props: { reading } },
    { op: 'table.insert_records', source_id: 'places', records: [{ record_id: 'park', values: { title: 'Park', lat: 34, lon: 135 } }] },
    { op: 'table.insert_records', source_id: 'plan', records: [{ record_id: 'walk', values: {
      title: 'Walk', date: 'D0', place: { entity_id: 'places', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: 'park' } },
    } }] },
  ] })
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  const before = await info()
  const groups = await acl()
  const records = await rows()
  const def_entity_id = (await read('trip-bar')).content.payload.def_ref.entity_id
  const update = (dry_run: boolean) => api.rpc(alice, 'ext.upgrade', { workspace_id, items: [{ def_entity_id }], dry_run })
  expect((await update(true)).ok).not.toBe(false)
  expect((await info()).head_seq).toBe(before.head_seq)
  const applied = await update(false)
  expect(applied.controls?.[0], JSON.stringify(applied)).toMatchObject({ action: 'upgraded', from: '0.1.20', to: process.env.AIWS_E2E_PACKAGE_VERSION })
  const preview = run()
  expect(preview.update).toEqual(['page-photos', 'photos', 'all-photos', 'page-itinerary', 'places-map'])
  expect(preview.warnings).toEqual([])
  expect(preview.placement['trip-bar'].viewport.phone.h).toEqual(44)
  expect((await info()).head_seq).toBe(before.head_seq + 1)
  expect(run('--apply', preview.digest).status).toBe('accepted')
  expect(run('--apply', preview.digest).status).toBe('already_converted')
  const upgraded = await info()
  expect(upgraded.head_seq).toBe(before.head_seq + 2)
  expect(upgraded.acl_rev).toBe(before.acl_rev)
  expect(await acl()).toEqual(groups)
  expect(await rows()).toEqual(records)
  expect((await read('places-map')).placement).toEqual(placement)
  expect((await read('places-map')).content.payload.bindings).toEqual(original.content.payload.bindings)
  expect((await read('page-itinerary')).content.payload.config.reading).toEqual(reading)
  expect((await read('trip-bar')).placement).toEqual(preview.placement['trip-bar'])
  expect((await read('page-photos')).content.payload.config.extend_to_edges).toEqual([{ entity_id: 'photos' }, { entity_id: 'all-photos' }])
  expect((await read('all-photos')).content.payload.config.mobile_album.wall).toEqual({ entity_id: 'photos' })
  await openWorkspacePage(page, alice, workspace_id)
  await expect(page.getByTestId('aiws-reading')).toContainText('My journey')
  await page.getByTestId('aiws-reading-canvas').tap()
  const bar = page.getByTestId('aiws-block-trip-bar').frameLocator('iframe.aiws-html-frame')
  await bar.getByTestId('aiws-schedule-switch').tap()
  await expect(page.locator('[data-visit="walk"][data-number="1"]')).toBeVisible()
  await phoneRow(page).getByTestId('mobile-header-list').tap()
  await page.getByTestId('aiws-phone-outline-D0').tap()
  await expect(page.getByTestId('aiws-map-view-places-map')).toBeInViewport()
  await expect(page.getByTestId('aiws-map-head-places-map')).toHaveCount(0)
  expect((await info()).head_seq).toBe(upgraded.head_seq)
})

if (backup) for (const custom of [false, true]) {
  test(`Migrate an old album copy with ${custom ? 'custom sources, placement and overrides' : 'linked media and manual picks'}`, async ({ api, page }) => {
    const user = 'tok-alice'
    const { workspace_id } = await api.importPackage(user, new Uint8Array(readFileSync(backup)).buffer, 'new')
    const ws = { workspace_id }
    const info = () => api.rpc(user, 'ws.get_info', ws)
    const { epoch } = await info()
    const read = (id: string) => api.read(user, workspace_id, id)
    const wall = await read('photos')
    const grid = await read('all-photos')
    expect(wall.content.payload.config.mobile_album).toBeUndefined()
    const placement = { ...wall.placement, x: 39, y: 27 }
    const file = { entity_id: 'photos-d', name: 'upgrade-proof.webp' }
    const { object_id } = (await read('art-kyoto-hero')).content.payload
    const picks = [...(wall.content.payload.config.picks ?? []), { object_id, group: 'riverside', manual: true, note: '旧题注', frame: 'dark' }]
    const seed = await api.rpc(user, 'doc.commit', { ...ws, epoch, protocol_version: '1.3', idempotency_key: 'album-before', operations: [
      { op: 'table.insert_records', source_id: 'places', records: [{ record_id: 'riverside', values: { title: '河边' } }] },
      { op: 'dir.set_member', ...file, member: { kind: 'file', object_id }, expect: { rev: 0 } },
      { op: 'entity.set_props', entity_id: 'photos', key: 'config', props: { picks } },
      ...(custom ? [
        { op: 'tree.place', entity_id: 'photos', placement, expect: { rev: wall.struct_rev } },
        { op: 'entity.set_props', entity_id: 'photos', key: 'config', props: { mobile_album: false } },
        { op: 'entity.set_props', entity_id: 'page-photos', key: 'config', props: { extend_to_edges: { entity_id: 'photos' } } },
        { op: 'entity.set_keys', entity_id: 'all-photos', keys: [{ key: 'source_ref', value: { entity_id: 'stamps-d' }, expect: { rev: grid.content.key_revs.source_ref } }] },
      ] : []),
    ] })
    expect(seed.status, JSON.stringify(seed)).toBe('accepted')
    const listing = async () => (await api.rpc(user, 'dir.list', { ...ws, entity_id: file.entity_id })).members
    const attach = await api.commit(user, { ...ws, epoch }, [
      { op: 'dir.link', ...file, expect: { rev: (await listing())[file.name].rev },
        link: { place: { entity_id: 'places', selector: { kind: 'table_record', record_id: 'riverside' } }, date: '2026-11-25' } },
    ])
    expect(attach.status, JSON.stringify(attach)).toBe('accepted')
    const group = { ...ws, group_id: 'album-guests' }
    expect((await api.rpc(user, 'acl.set_group', { ...group, title: '相册访客' })).ok).toBe(true)
    expect((await api.rpc(user, 'acl.members', { ...group, add: ['bob'] })).ok).toBe(true)
    expect((await api.rpc(user, 'acl.set', { ...ws, changes: [
      { subject: '@album-guests', resource: '/', allow: ['read'] },
      { subject: '@album-guests', resource: file.entity_id, allow: ['read', 'append', 'comment', 'export'], deny: ['update', 'delete', 'structure'] },
    ] })).ok).toBe(true)
    const snapshot = async () => ({
      acl: (await api.rpc(user, 'acl.query', { ...ws, by: 'all' })).entries,
      groups: await api.rpc(user, 'acl.groups', ws),
      guest: (await api.outline('tok-bob', workspace_id)).find((e: { entity_id: string }) => e.entity_id === file.entity_id)?.capabilities,
      directory: await listing(),
      blocks: await Promise.all(['photos', 'all-photos', 'prep-photos', 'stamps'].map(async id => {
        const { placement, content: { payload } } = await read(id)
        if (!custom && (id === 'photos' || id === 'all-photos')) delete payload.config.mobile_album
        return { placement, payload }
      })),
    })
    const prior = await snapshot()
    expect(prior.guest).toEqual(expect.arrayContaining(['read', 'append', 'comment', 'export']))
    expect(prior.guest).not.toContain('update')
    const before = await info()
    const migrate = (params: object) => api.rpc(user, 'ext.add_from_template', {
      ...ws, parent_id: 'data', pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip', migration: true, ...params,
    })
    const preview = await migrate({ dry_run: true })
    expect(preview.ok, JSON.stringify(preview)).toBeTruthy()
    console.log('Album migration', JSON.stringify(preview))
    expect((await info()).head_seq).toBe(before.head_seq)
    const albumChanges = (changes: string[]) => changes.filter(entry => /^(photos|all-photos|page-photos)\./.test(entry))
    if (custom) {
      expect(albumChanges(preview.changes)).toEqual([])
      expect(preview.warnings).toEqual(expect.arrayContaining([
        'all-photos: moved or modified', 'photos: custom placement retained', 'photos.config.mobile_album: custom value retained',
        'page-photos.config.extend_to_edges: custom value retained',
      ]))
    } else {
      expect(albumChanges(preview.changes)).toEqual(['all-photos.config [mobile_album]', 'page-photos.config [extend_to_edges]', 'photos.config [mobile_album]'])
      expect(preview.warnings.filter((entry: string) => /^(photos|all-photos|page-photos)\b/.test(entry))).toEqual([])
    }
    const apply = { dry_run: false, expect_digest: preview.digest, expect_epoch: preview.epoch, expect_head_seq: preview.head_seq }
    const stale = await migrate({ ...apply, expect_digest: 'stale' })
    expect(stale.error.code).toBe('REVISION_CONFLICT')
    const result = await migrate(apply)
    expect(result.ok, JSON.stringify(result)).toBeTruthy()
    expect(result.changes).toEqual(preview.changes)
    const again = await migrate({ dry_run: true })
    console.log('Album verification', JSON.stringify({ applied: result, repeated: again }))
    expect(again.changes).toEqual([])
    expect(again.head_seq).toBe(before.head_seq + Number(preview.changes.length > 0))
    expect((await info()).acl_rev).toBe(before.acl_rev)
    expect(await snapshot()).toEqual(prior)
    const edges = (await read('page-photos')).content.payload.config.extend_to_edges
    if (custom) expect(edges).toEqual({ entity_id: 'photos' })
    else {
      expect(edges).toEqual([{ entity_id: 'photos' }, { entity_id: 'all-photos' }])
      expect((await read('all-photos')).content.payload.config.mobile_album.wall.entity_id).toBe('photos')
      await openWorkspacePage(page, user, workspace_id, 'page-photos')
      await expect(page.getByTestId('aiws-mobile-album')).toHaveAttribute('data-mode', 'wall')
      await expect(page.getByTestId('aiws-wall')).toContainText('旧题注')
    }
  })
}
