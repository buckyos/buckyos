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
  expect(preview.update).toEqual(['page-itinerary', 'places-map'])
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
