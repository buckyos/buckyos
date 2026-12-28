import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { devices } from '@playwright/test'
import { addFootprint, ndn } from 'buckyos'
import { test, expect, openWorkspacePage, phoneRow, type Api } from './fixtures'

const backup = process.env.AIWS_E2E_PREVIOUS_OVERVIEW
const previousNotes = process.env.AIWS_E2E_PREVIOUS_NOTES
const prepAdd = ['outlines', 'drafts', 'draft_plan', 'draft_choices', 'prep_jobs', 'budgets', 'quotes', 'plan_history', 'materials-d',
  'research', 'research-map', 'materials-panel', 'materials-1']
const prepUpdates = ['page-prep', 'places-1', 'prep-photos']
const bookingAdd = ['booking-notes', 'booking-notes-1', 'booking-files', 'private-files', 'order-sources']
const bookingUpdates = ['bookings', 'bookings-1', 'bookings-todos', 'page-bookings']
const checkinAndMapUpdates = ['places-map', 'places', 'footprints-passport', 'footprints-timeline', 'plan-1', 'overview-table', 'page-itinerary',
  'organizer', 'trip-bar', 'planning', 'finish-trip', 'prep-orders', 'coverage', ...prepUpdates]
const placeDetail = {
  overview: { description: 'note', attachments: ['resources'] },
  actions: ['set', 'clear'], presenter: { entity_id: 'trip-bar' }, cover: 'cover',
  album: { page: { entity_id: 'page-photos' }, cell: { entity_id: 'all-photos' } },
}
const converter = (api: Api, workspaceId: string, token = 'tok-alice') => (...args: string[]) =>
  JSON.parse(execFileSync('deno', ['run', '--allow-env=AIWS_TOKEN', '--allow-net',
    '../../tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts', '--endpoint', api.base, '--workspace', workspaceId, ...args],
  { encoding: 'utf8', env: { ...process.env, AIWS_TOKEN: token }, stdio: 'pipe' }))
test.use({ isMobile: true, hasTouch: true, userAgent: devices['Pixel 7'].userAgent, viewport: { width: 390, height: 844 } })

if (process.env.AIWS_E2E_PIKG) test('Companions can compose from the four check-in designs and cannot export the footprint table', async ({ api }) => {
  const { workspace_id } = await api.rpc('tok-alice', 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: 'Kyoto' }, members: [{ name: 'Alice', user_id: 'alice' }, { name: '旅人', user_id: 'foot' }] },
  })
  const read = (id: string) => api.read('tok-foot', workspace_id, id)
  const places = await read('places')
  expect(places.capabilities).toEqual(expect.arrayContaining(['read', 'export']))
  const visits = await read('footprints')
  expect(visits.capabilities).toEqual(expect.arrayContaining(['read', 'append']))
  expect(visits.capabilities).not.toContain('export')
  const { by_title } = places.content.payload.config.checkin
  for (const name of ['清水寺', '伏见稻荷大社', '岚山', '奈良公园']) {
    for (const role of ['cover', 'motif']) {
      const asset = await read(by_title[name][role].entity_id)
      expect(asset.capabilities).toEqual(expect.arrayContaining(['read', 'export']))
      expect(asset.content.availability).toBe('available')
      const file = await fetch(api.base + '/asset/' + workspace_id + '/' + asset.content.payload.object_id, { headers: { authorization: 'Bearer tok-foot' } })
      expect(file.ok).toBe(true)
      expect((await file.arrayBuffer()).byteLength).toBe(asset.content.payload.size)
    }
  }
})

if (process.env.AIWS_E2E_PIKG) test('A modern itinerary upgrades its three check-in paths once, preserving places, stamps and historical footprints', async ({ api }) => {
  const user = 'tok-foot'
  const { workspace_id } = await api.rpc(user, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: 'Kyoto' }, members: [{ name: '旅人', user_id: 'foot' }] },
  })
  const info = () => api.rpc(user, 'ws.get_info', { workspace_id })
  const read = (id: string) => api.read(user, workspace_id, id)
  const run = converter(api, workspace_id, user)
  const initial = await info()
  expect(run().status).toBe('already_converted')
  const places = await read('places')
  const config = places.content.payload.config
  const { checkin, ...old } = config
  const titles = ['清水寺', '伏见稻荷大社', '岚山', '奈良公园']
  const images = await Promise.all(titles.flatMap(name => ['motif', 'cover'].map(async role => {
    const asset = await read(checkin.by_title[name][role].entity_id)
    expect(asset.type_id).toBe('buckyos.asset-ref')
    expect(asset.parent_id).toBe('trip-art')
    return asset.content.payload.object_id
  })))
  expect(new Set(images).size).toBe(8)
  const [stamp] = images
  const place = { title: '岚山', default_stamp: stamp, ext: { custom: true, checkin: { notes: { arrive: '新的开始' }, palette: { stamp_inks: { ticket: '#112233' } } } } }
  const saved = await api.commit(user, { workspace_id, epoch: initial.epoch }, [
    { op: 'entity.set_keys', entity_id: 'places', keys: [{ key: 'config', value: old, expect: { rev: places.content.key_revs.config } }] },
    { op: 'entity.set_props', entity_id: 'footprints-timeline', key: 'config', props: { visit_fields: { timezone: 'custom_tz' } } },
    { op: 'entity.set_props', entity_id: 'footprints-passport', key: 'bindings', props: { places: null } },
    { op: 'dir.set_member', entity_id: 'stamps-d', name: 'my-stamp.webp', member: { kind: 'file', object_id: stamp }, expect: { rev: 0 } },
    { op: 'table.insert_records', source_id: 'places', records: [{ record_id: 'a', values: place }] },
    addFootprint('footprints', ndn.buildFootprint({ actor: 'did:bns:foot', kind: 'checkin', stamp, note: '我的纪念章', place: { name: '岚山' } })),
  ])
  expect(saved.status, JSON.stringify(saved)).toBe('accepted')
  const snapshot = async () => ({
    stamps: (await read('stamps-d')).content.payload.members, theme: (await info()).settings.theme,
    history: (await api.table(user, workspace_id, { source_id: 'footprints' })).rows,
    places: (await api.table(user, workspace_id, { source_id: 'places' })).rows,
  })
  const prior = await snapshot()
  const before = await info()
  const preview = run()
  expect(preview.checkins.sort()).toEqual(['footprints-passport', 'footprints-timeline', 'places'])
  expect((await info()).head_seq).toBe(before.head_seq)
  expect(run('--apply', preview.digest).status).toBe('accepted')
  expect(run().status).toBe('already_converted')
  expect((await info()).head_seq).toBe(before.head_seq + 1)
  expect((await info()).acl_rev).toBe(before.acl_rev)
  expect(await snapshot()).toEqual(prior)
  expect((await read('places')).content.payload.config).toEqual(config)
  expect((await read('footprints-timeline')).content.payload.config.visit_fields).toMatchObject({ timezone: 'custom_tz', end_timezone: 'end_tz' })
  expect((await read('footprints-passport')).content.payload.bindings.places.entity_id).toBe('places')
})

if (process.env.AIWS_E2E_PIKG) for (const custom of [false, true]) {
  test(`Place detail migration adds only missing declarations and preserves ${custom ? 'owner fields and media' : 'the original map'}`, async ({ api, page }) => {
    const user = 'tok-foot'
    const { workspace_id } = await api.rpc(user, 'ext.create_from_template', {
      pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
      data: { destination: { name: 'Kyoto' }, members: [{ name: '旅人', user_id: 'foot' }] },
    })
    const run = converter(api, workspace_id, user)
    const info = () => api.rpc(user, 'ws.get_info', { workspace_id })
    const readMap = () => api.read(user, workspace_id, 'places-map')
    const original = await readMap()
    const { config, bindings } = original.content.payload
    expect(config.place_detail).toEqual(placeDetail)
    expect(bindings.photos).toEqual({ entity_id: 'photos-d' })
    expect(run().status).toBe('already_converted')
    const oldConfig = { ...config }
    const oldBindings = { ...bindings }
    const overrides = { actions: [], overview: { description: 'address' } }
    if (custom) {
      oldConfig.place_detail = overrides
      oldBindings.photos = { entity_id: 'stamps-d' }
    } else {
      delete oldConfig.place_detail
      delete oldBindings.photos
    }
    const { epoch } = await info()
    const change = await api.commit(user, { workspace_id, epoch }, [
      { op: 'entity.set_keys', entity_id: 'places-map', keys: [
        { key: 'config', value: oldConfig, expect: { rev: original.content.key_revs.config } },
        { key: 'bindings', value: oldBindings, expect: { rev: original.content.key_revs.bindings } },
      ] },
      { op: 'table.insert_records', source_id: 'places', records: [
        { record_id: 'park', values: { title: '公园', address: '保留地址', lat: 35, lon: 135 } },
      ] },
      { op: 'table.insert_records', source_id: 'plan', records: [
        { record_id: 'morning', values: { title: '晨练', date: 'D0', place: { entity_id: 'places', selector: { kind: 'table_record', record_id: 'park' } } } },
      ] },
    ])
    expect(change.status, JSON.stringify(change)).toBe('accepted')
    const before = await info()
    const preview = run()
    expect(preview).toMatchObject({ status: 'preview', update: ['places-map'], add: [] })
    expect((await info()).head_seq).toBe(before.head_seq)
    expect(run('--apply', preview.digest).status).toBe('accepted')
    expect(run('--apply', preview.digest).status).toBe('already_converted')
    const current = await readMap()
    expect(current.placement).toEqual(original.placement)
    expect(current.content.payload.bindings).toEqual(custom ? oldBindings : bindings)
    expect(current.content.payload.config).toEqual(custom ? {
      ...config, place_detail: { ...overrides, cover: 'cover', presenter: placeDetail.presenter },
    } : config)
    await openWorkspacePage(page, user, workspace_id, 'page-itinerary')
    const bar = page.getByTestId('aiws-block-trip-bar').frameLocator('iframe.aiws-html-frame')
    await bar.getByTestId('aiws-schedule-switch').tap()
    await page.locator('[data-visit="morning"]').tap()
    await expect(page.getByTestId('aiws-map-detail')).toContainText('D0')
    await expect(page.getByTestId('aiws-map-action-set')).toHaveCount(custom ? 0 : 1)
    expect((await info()).head_seq).toBe(before.head_seq + 1)
    expect((await info()).acl_rev).toBe(before.acl_rev)
  })
}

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
  const run = converter(api, workspace_id)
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
  expect(preview.add).toEqual([...prepAdd, 'notes-wall', ...bookingAdd])
  expect(preview.update.sort()).toEqual(['page-tips', ...bookingUpdates, 'page-photos', 'photos', 'all-photos', ...checkinAndMapUpdates].sort())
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
  const updatedMap = (await read('places-map')).content.payload
  expect(updatedMap.bindings).toEqual({ ...original.content.payload.bindings, photos: { entity_id: 'photos-d' } })
  expect(updatedMap.config.place_detail).toEqual(placeDetail)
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

if (backup) test('An upgraded 0.1.20 trip makes a postcard from the existing station artwork', async ({ api, page }) => {
  const user = 'tok-foot'
  const { workspace_id } = await api.importPackage(user, new Uint8Array(readFileSync(backup)).buffer, 'new')
  const ws = { workspace_id }
  const { epoch } = await api.rpc(user, 'ws.get_info', ws)
  const read = (id: string) => api.read(user, workspace_id, id)
  const seeded = await api.commit(user, { workspace_id, epoch }, [
    { op: 'table.insert_records', source_id: 'places', records: [{ record_id: 'bamboo', values: { title: '岚山', lat: 35, lon: 135 } }] },
    { op: 'table.insert_records', source_id: 'plan', records: [{ record_id: 'walk', values: {
      title: 'Walk', date: 'D0', place: { entity_id: 'places', selector: { kind: 'table_record', record_id: 'bamboo' } },
    } }] },
  ])
  expect(seeded.status, JSON.stringify(seeded)).toBe('accepted')
  const def_entity_id = (await read('trip-bar')).content.payload.def_ref.entity_id
  const upgraded = await api.rpc(user, 'ext.upgrade', { workspace_id, items: [{ def_entity_id }], dry_run: false })
  expect(upgraded.controls?.[0]?.action, JSON.stringify(upgraded)).toBe('upgraded')
  const run = converter(api, workspace_id, user)
  expect(run('--apply', run().digest).status).toBe('accepted')
  const style = (await read('places')).content.payload.config.checkin.by_title.岚山
  expect(style.motif).toEqual({ entity_id: 'art-kyoto-tram' })
  expect(style.cover).toBeUndefined()
  await openWorkspacePage(page, user, workspace_id)
  await page.getByTestId('aiws-quick').tap()
  await page.getByTestId('aiws-quick-record').selectOption('walk')
  await page.getByTestId('aiws-quick-footprint').tap()
  const form = page.getByTestId('aiws-quick-visit')
  await expect(form.getByTestId('footprint-place')).toHaveValue('bamboo')
  await expect(form.getByLabel('留一句话')).toHaveValue(style.notes.arrive)
  await form.getByTestId('footprint-save').tap()
  await expect(form.getByTestId('footprint-original')).toBeVisible()
  const [visit] = (await api.table(user, workspace_id, { source_id: 'footprints' })).rows
  expect(visit.values).toMatchObject({ kind: 'arrive', place_name: '岚山', note: style.notes.arrive, tz: 'Asia/Tokyo',
    item: { selector: { record_id: 'walk' } }, place: { selector: { record_id: 'bamboo' } } })
  expect(run().status).toBe('already_converted')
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
    expect(preview.changes).not.toContainEqual(expect.stringMatching(/^page-tips\..*(default_note_wall|extend_to_edges)/))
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
    expect((await read('page-tips')).content.payload.config.default_note_wall).toBeUndefined()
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

if (previousNotes) for (const custom of [false, true]) {
  test(`0.1.24 Notes copy · ${custom ? 'keep a customized layout' : 'move only placed note cells and preserve sources, replies, ACL and Day mirrors'}`, async ({ api }) => {
    const user = 'tok-alice'
    const { workspace_id } = await api.importPackage(user, new Uint8Array(readFileSync(previousNotes)).buffer, 'new')
    const ws = { workspace_id }
    const info = () => api.rpc(user, 'ws.get_info', ws)
    const { epoch } = await info()
    const read = (id: string) => api.read(user, workspace_id, id)
    const def_entity_id = (await read('organizer')).content.payload.def_ref.entity_id
    await api.rpc(user, 'ext.upgrade', { workspace_id, items: [{ def_entity_id }], dry_run: false })
    const run = converter(api, workspace_id)
    expect((await read('page-tips')).content.payload.config.default_note_wall).toBeUndefined()
    const note = (entity_id: string, target?: object) => ({
      op: 'entity.create', entity_id, type_id: 'buckyos.annotation', parent_id: 'page-tips-content', order_key: entity_id,
      payload: { kind: 'note', body: entity_id, target },
    })
    const cell = (entity_id: string, source: string, order_key: string, parent_id = 'page-tips') => ({
      op: 'entity.create', entity_id, type_id: 'buckyos.cell', parent_id, order_key,
      payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: source } },
    })
    const result = await api.commit(user, { ...ws, epoch }, [
      { op: 'table.insert_records', source_id: 'tips', records: [{ record_id: 'a', values: { who: 'A', kind: 'diet', text: '素食' } }] },
      { op: 'table.insert_records', source_id: 'plan', records: [{ record_id: 'walk', values: { title: '散步', date: 'D1' } }] },
      note('first', { entity_id: 'plan', selector: { kind: 'table_record', record_id: 'walk' } }),
      note('reply', { entity_id: 'first' }), note('second'), note('unplaced'),
      { op: 'entity.create', entity_id: 'trip-day-1-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'z',
        payload: { kind: 'folder', system: 'surface_content', surface_id: 'trip-day-1' } },
      { op: 'entity.create', entity_id: 'trip-day-1', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'z',
        payload: { kind: 'surface', title: 'Day 1', layout: { mode: 'flow' }, content_folder_id: 'trip-day-1-content' } },
      cell('z-first', 'first', 'a'), cell('a-second', 'second', 'c'), cell('mirror', 'first', 'a', 'trip-day-1'),
      ...(custom ? [{ op: 'tree.place', entity_id: 'tips-1', placement: { x: 17, y: 31, w: 500, h: 300 },
        expect: { rev: (await read('tips-1')).struct_rev } }] : []),
    ])
    expect(result.status, JSON.stringify(result)).toBe('accepted')
    const preview = run()
    if (!custom) {
      const grant = await api.rpc(user, 'acl.set', { ...ws, changes: [{ subject: 'bob', resource: 'first', allow: ['read', 'comment'] }] })
      expect(grant.ok, JSON.stringify(grant)).toBeTruthy()
      expect(() => run('--apply', preview.digest)).toThrow(/Preview changed/)
    }
    const snapshot = async () => ({
      acl: (await api.rpc(user, 'acl.query', { ...ws, by: 'all' })).entries,
      groups: await api.rpc(user, 'acl.groups', ws),
      tip: (await api.table(user, workspace_id, { source_id: 'tips' })).rows,
      source: await Promise.all(['first', 'second', 'reply', 'unplaced', 'mirror', 'tips-1'].map(async id => {
        const { parent_id, placement, content, created_by } = await read(id)
        return { parent_id, placement, content, created_by }
      })),
    })
    const before = await info()
    const prior = await snapshot()
    const current = run()
    expect((await info()).head_seq).toBe(before.head_seq)
    if (custom) {
      expect(current.status).toBe('preview')
      expect(current.add).toEqual([...prepAdd, ...bookingAdd])
      expect(current.update.sort()).toEqual([...bookingUpdates, ...checkinAndMapUpdates].sort())
      expect(current.warnings).toEqual(['page-tips: custom layout or placement retained'])
      expect((await read('page-tips')).content.payload.config.default_note_wall).toBeUndefined()
      expect((await read('tips-1')).placement.x).toBe(17)
      expect((await read('z-first')).parent_id).toBe('page-tips')
      console.log('Notes migration', JSON.stringify({ custom, preview: current }))
      return
    }
    expect(current.add).toEqual([...prepAdd, 'notes-wall', ...bookingAdd])
    expect(current.update.sort()).toEqual(['page-tips', ...bookingUpdates, ...checkinAndMapUpdates].sort())
    expect(current.move).toEqual([
      expect.objectContaining({ entity_id: 'z-first', source_id: 'first', slot: 's0' }),
      expect.objectContaining({ entity_id: 'a-second', source_id: 'second', slot: 's1' }),
    ])
    expect(current.preserve).toEqual(expect.arrayContaining(['first', 'reply', 'unplaced', 'mirror', 'tips', 'tips-1']))
    const applied = run('--apply', current.digest)
    expect(applied.status).toBe('accepted')
    const repeated = run('--apply', current.digest)
    expect(repeated.status).toBe('already_converted')
    expect(repeated.warnings).toEqual([])
    console.log('Notes migration', JSON.stringify({ custom, preview: current, applied, repeated }))
    expect((await info()).head_seq).toBe(before.head_seq + 1)
    expect((await info()).acl_rev).toBe(before.acl_rev)
    expect(await snapshot()).toEqual(prior)
    expect((await read('page-tips')).content.payload.config.default_note_wall).toEqual({ entity_id: 'notes-wall' })
    expect((await api.outline(user, workspace_id)).filter(e => e.parent_id === 'notes-wall').map(e => [e.entity_id, e.source_id, e.slot]))
      .toEqual([['z-first', 'first', 's0'], ['a-second', 'second', 's1']])
    const undo = await api.rpc(user, 'doc.undo', { ...ws, epoch, commit_id: applied.commit_id, idempotency_key: 'undo-notes' })
    expect(undo.status, JSON.stringify(undo)).toBe('accepted')
    expect((await read('z-first')).parent_id).toBe('page-tips')
    expect((await read('page-tips')).content.payload.config.default_note_wall).toBeUndefined()
    expect(await snapshot()).toEqual(prior)
  })
}

for (const [accounting, previous] of [[true, process.env.AIWS_E2E_PREVIOUS_BOOKINGS], [false, process.env.AIWS_E2E_PREVIOUS_BOOKINGS_OFF]] as const) {
  if (!previous) continue
  test(`0.1.25 Bookings copy · preserve references, reviews and permissions with accounting ${accounting ? 'on' : 'off'}`, async ({ api, page }) => {
    const user = 'tok-alice'
    const { workspace_id } = await api.importPackage(user, new Uint8Array(readFileSync(previous)).buffer, 'new')
    const info = () => api.rpc(user, 'ws.get_info', { workspace_id })
    const read = (id: string) => api.read(user, workspace_id, id)
    const { epoch } = await info()
    const ws = { workspace_id, epoch }
    const run = converter(api, workspace_id)
    const insert = (source_id: string, records: object[]) => ({ op: 'table.insert_records', source_id, records })
    const ref = (entity_id: string, record_id: string) => ({ entity_id, version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id } })
    const flight = { title: '关西往返机票', date: '2027-04-12', status: 'partial', assignee: ['alice'], members: ['bob'], member_names: '甲',
      ...(accounting ? { currency: 'CNY', paid: 8480, quote: 8500 } : {}) }
    const details = { title: '确认出票', status: 'doing', due: 'D-1', assignee: ['bob'], parent: ref('todos', 'tickets') }
    const seed = await api.commit(user, ws, [
      insert('bookings', [{ record_id: 'flight', values: flight }, { record_id: 'coach', values: { title: '巴士' } }]),
      insert('plan', [{ record_id: 'go', values: { title: '去程', date: 'D0', needs_booking: true } }]),
      insert('booking-links', [{ record_id: 'seat', values: { title: '座位', booking: ref('bookings', 'flight'), item: ref('plan', 'go') } }]),
      insert('todos', [{ record_id: 'review-flight', values: details }, { record_id: 'review-orphan', values: { title: '复核' } }]),
    ])
    expect(seed.status, JSON.stringify(seed)).toBe('accepted')
    const def_entity_id = (await read('coverage')).content.payload.def_ref.entity_id
    const upgraded = await api.rpc(user, 'ext.upgrade', { workspace_id, items: [{ def_entity_id }], dry_run: false })
    expect(upgraded.controls?.[0], JSON.stringify(upgraded)).toMatchObject({ action: 'upgraded', from: '0.1.25', to: process.env.AIWS_E2E_PACKAGE_VERSION })
    const rows = async (source_id: string) => (await api.table(user, workspace_id, { source_id, tree: false })).rows
    const retained = async () => ({
      acl: (await api.rpc(user, 'acl.query', { workspace_id, by: 'all' })).entries,
      groups: await api.rpc(user, 'acl.groups', { workspace_id }),
      coverage: await rows('booking-links'), plan: await rows('plan'),
      actions: (await read('page-bookings')).content.payload.config.context_actions,
    })
    const before = await info()
    const prior = await retained()
    const roots = (await rows('bookings')).map(row => row.record_id)
    expect((await read('page-bookings')).content.payload.layout.mode).toBe('free')
    const preview = run()
    expect(preview.add).toEqual([...prepAdd, ...bookingAdd])
    expect(preview.update.sort()).toEqual([...bookingUpdates, ...checkinAndMapUpdates].sort())
    expect(preview.bookings).toMatchObject({ accounting, roots, linked_reviews: ['review-flight'] })
    expect(preview.warnings).toEqual([])
    expect((await info()).head_seq).toBe(before.head_seq)
    const applied = run('--apply', preview.digest)
    expect(applied.status).toBe('accepted')
    const repeated = run()
    expect(repeated.status).toBe('already_converted')
    expect(repeated.warnings).toEqual([])
    expect(repeated.head_seq).toBe(before.head_seq + 1)
    expect(repeated.acl_rev).toBe(before.acl_rev)
    expect(await retained()).toEqual(prior)
    const config = (await read('bookings')).content.payload.config
    expect(!!config.card.paid).toBe(accounting)
    expect(!!config.order_source.paid).toBe(accounting)
    const orders = (await api.table(user, workspace_id, { source_id: 'bookings' })).rows
    expect(orders.map(row => row.record_id)).toEqual(roots)
    expect(orders.every(row => !row.values.parent && row.values.order)).toBe(true)
    expect(orders.find(row => row.record_id === 'flight')?.values).toMatchObject(flight)
    const tasks = await rows('todos')
    expect(tasks.find(row => row.record_id === 'review-flight')?.values).toMatchObject({ ...details, category: 'booking', booking: ref('bookings', 'flight') })
    expect(tasks.find(row => row.record_id === 'review-orphan')?.values.booking).toBeUndefined()
    expect(tasks.find(row => row.record_id === 'hotel')?.values.category).toBe('booking')
    expect(tasks.find(row => row.record_id === 'collect')?.values.category).toBeUndefined()
    await openWorkspacePage(page, user, workspace_id, 'page-bookings')
    await expect(page.getByTestId('aiws-block-booking-notes-1')).toBeAttached()
    await expect(page.getByTestId('aiws-block-bookings-1')).toContainText('关西往返机票')
    await expect(page.getByTestId('aiws-flow-control-bookings-todos')).toBeAttached()
    expect((await info()).head_seq).toBe(repeated.head_seq)
    console.log('Booking migration', JSON.stringify({ preview, applied, repeated }))
    const undo = await api.rpc(user, 'doc.undo', { ...ws, commit_id: applied.commit_id, idempotency_key: 'undo-bookings' })
    expect(undo.status, JSON.stringify(undo)).toBe('accepted')
    expect((await read('page-bookings')).content.payload.layout.mode).toBe('free')
    expect((await read('bookings-1')).placement.viewport.fill).toBe('primary')
    expect((await read('bookings')).content.payload.tree).toBeUndefined()
    expect(await retained()).toEqual(prior)
  })
}

const previousBookings = process.env.AIWS_E2E_PREVIOUS_BOOKINGS
if (previousBookings) for (const change of ['placement', 'source', 'field']) {
  test(`0.1.25 Bookings copy · retain custom ${change}`, async ({ api }) => {
    const user = 'tok-alice'
    const { workspace_id } = await api.importPackage(user, new Uint8Array(readFileSync(previousBookings)).buffer, 'new')
    const info = () => api.rpc(user, 'ws.get_info', { workspace_id })
    const { epoch } = await info()
    const def_entity_id = (await api.read(user, workspace_id, 'organizer')).content.payload.def_ref.entity_id
    await api.rpc(user, 'ext.upgrade', { workspace_id, items: [{ def_entity_id }], dry_run: false })
    const entity_id = 'bookings-1'
    const read = () => api.read(user, workspace_id, entity_id)
    const old = await read()
    const seed = await api.rpc(user, 'doc.commit', { workspace_id, epoch, protocol_version: '1.3', idempotency_key: 'custom', operations: [change === 'placement'
      ? { op: 'tree.place', entity_id, placement: { ...old.placement, x: 17 }, expect: { rev: old.struct_rev } }
      : change === 'source'
        ? { op: 'entity.set_keys', entity_id, keys: [{ key: 'source_ref', value: { entity_id: 'places' }, expect: { rev: old.content.key_revs.source_ref } }] }
        : { op: 'table.add_field', source_id: 'bookings', field: { field_id: 'parent', name: 'Custom', type: 'text' } }] })
    expect(seed.status, JSON.stringify(seed)).toBe('accepted')
    const before = await info()
    const prior = await read()
    const preview = converter(api, workspace_id)()
    expect(preview.status).toBe('preview')
    expect(preview.update.sort()).toEqual([...checkinAndMapUpdates].sort())
    expect(preview.warnings).toEqual([expect.stringMatching(/^page-bookings: .* retained$/)])
    expect(await read()).toEqual(prior)
    expect((await info()).head_seq).toBe(before.head_seq)
  })
}

const nextPrep = process.env.AIWS_E2E_NEXT_PREP
if (nextPrep) test('0.1.31 copy · add preparation once without moving the original trip or importing personal files', async ({ api, page }) => {
  const user = 'tok-alice'
  const original = await api.rpc(user, 'ext.create_from_template', {
    pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip',
    data: { destination: { name: 'Kyoto' }, members: [{ name: 'Alice', user_id: 'alice' }] },
  })
  expect(original.workspace_id, JSON.stringify(original)).toBeTruthy()
  const { workspace_id } = await api.rpc(user, 'ws.clone', { workspace_id: original.workspace_id })
  expect(workspace_id).not.toEqual(original.workspace_id)
  const read = (id: string) => api.read(user, workspace_id, id)
  const info = () => api.rpc(user, 'ws.get_info', { workspace_id })
  const { epoch } = await info()
  const organizer = await read('organizer')
  const def_entity_id = organizer.content.payload.def_ref.entity_id
  const insert = (source_id: string, values: object) => ({ op: 'table.insert_records', source_id, records: [{ record_id: 'old', values }] })
  const asset = await api.uploadAsset(user, workspace_id, new TextEncoder().encode('private voucher'))
  const seed = await api.rpc(user, 'doc.commit', { workspace_id, epoch, protocol_version: '1.3', idempotency_key: 'legacy', operations: [
    { op: 'tree.place', entity_id: 'organizer', placement: { ...organizer.placement, x: 71, y: 2012 }, expect: { rev: organizer.struct_rev } },
    { op: 'entity.set_props', entity_id: 'root', key: 'config', props: { default_surface: 'page-tips' } },
    insert('places', { title: '车站', lat: 35, lon: 135 }),
    insert('plan', { title: '集合', date: 'D1', place: { entity_id: 'places', selector: { kind: 'table_record', record_id: 'old' } } }),
    insert('bookings', { title: '车票', status: 'booked', paid: 2400, currency: 'JPY' }),
    insert('todos', { title: '带相机', status: 'done' }),
    { op: 'dir.set_member', entity_id: 'private-files', name: 'proof.txt', member: { kind: 'file', object_id: asset.object_id }, expect: { rev: 0 } },
  ] })
  expect(seed.status, JSON.stringify(seed)).toBe('accepted')
  const snapshot = async () => ({
    root: (await read('root')).content.payload.config.default_surface,
    layout: await Promise.all(['organizer', 'places-1', 'plan-1', 'prep-photos', 'places-map'].map(async id => (await read(id)).placement)),
    groups: await api.rpc(user, 'acl.groups', { workspace_id }),
    acl: (await api.rpc(user, 'acl.query', { workspace_id, by: 'all' })).entries,
    files: await Promise.all(['photos-d', 'private-files'].map(async id => (await read(id)).content.payload.members)),
    rows: await Promise.all(['plan', 'trip_routes', 'places', 'bookings', 'todos'].map(async source_id => (await api.table(user, workspace_id, { source_id })).rows)),
  })
  const before = await snapshot()
  const pikg = await api.bind(user, 'exports', 'upgrade.pikg', readFileSync(nextPrep))
  const installed = await api.rpc('tok-alice-cli', 'ext.install', { mode: 'dev', pikg })
  expect(installed.pkg_id, JSON.stringify(installed)).toBe('team-trip.buckyos.bns.did')
  const update = await api.rpc(user, 'ext.upgrade', { workspace_id, items: [{ def_entity_id }], dry_run: false })
  expect(update.controls?.[0], JSON.stringify(update)).toMatchObject({ action: 'upgraded', from: '0.1.31', to: installed.version })
  const run = converter(api, workspace_id)
  const preview = run()
  expect(preview.add).toContain('draft_plan')
  expect(run('--apply', preview.digest).status).toBe('accepted')
  const head = await info()
  expect(run().status).toBe('already_converted')
  expect((await info()).head_seq).toBe(head.head_seq)
  expect(await snapshot()).toEqual(before)
  expect(Object.keys((await read('materials-d')).content.payload.members)).toHaveLength(0)
  expect((await read('research')).placement.y).toBeGreaterThan(2012 + organizer.placement.h)
  expect((await api.table(user, workspace_id, { source_id: 'drafts' })).rows).toHaveLength(0)
  await openWorkspacePage(page, user, workspace_id, 'page-prep')
  const panel = page.getByTestId('aiws-block-organizer').frameLocator('iframe.aiws-html-frame')
  await panel.getByTestId('trip-copy-plan').tap()
  await expect.poll(async () => (await api.table(user, workspace_id, { source_id: 'draft_plan' })).rows.length).toBe(1)
  expect(await snapshot()).toEqual(before)
})
