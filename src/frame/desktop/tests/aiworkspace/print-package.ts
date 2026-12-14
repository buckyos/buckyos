import type { Page, TestInfo } from '@playwright/test'
import { execFileSync } from 'node:child_process'
import { writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { expect, type Api } from './fixtures'

export const READY = 'window.__AIWS_PRINT_READY__ === true'

export async function renderPackage(page: Page, api: Api, workspaceId: string, surfaceId: string, testInfo: TestInfo) {
  const pkg = await api.rpc('tok-alice', 'print.package', { workspace_id: workspaceId, surface_id: surfaceId,
    paper: { name: 'A4', width_mm: 210, height_mm: 297 }, locale: 'zh-CN', date: '2026年10月8日' })
  expect(pkg.ok, JSON.stringify(pkg)).toBe(true)
  // The standalone NFS serves the workspace owner's exports bucket, including the immutable print package.
  const bucket = 'user/aiworkspace/alice/exports'
  const listed = await fetch(`${api.nfs}/kapi/nfs-server`, { method: 'POST', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ method: 'bucket.list_objects', params: { bucket_id: bucket, prefix: `${workspaceId}/print/` }, sys: [1, ''] }) })
  const listing = await listed.json()
  expect(listing.result?.items, JSON.stringify(listing)).toHaveLength(1)
  const item = listing.result.items[0]
  expect(item.obj_id).toBe(pkg.obj_id)
  const zip = await fetch(`${api.nfs}/bucket/v1/${bucket}/${item.key}`)
  expect(zip.ok).toBe(true)
  const archive = testInfo.outputPath('package.zip')
  writeFileSync(archive, Buffer.from(await zip.arrayBuffer()))
  const folder = testInfo.outputPath('print')
  execFileSync('unzip', ['-q', archive, '-d', folder])
  const printed = await page.context().newPage()
  const external: string[] = []
  await printed.route('https://**/*', route => { external.push(route.request().url()); return route.abort() })
  await printed.emulateMedia({ media: 'print' })
  await printed.goto(pathToFileURL(resolve(folder, 'index.html')).href)
  await printed.waitForFunction(READY)
  expect(external).toEqual([])
  return printed
}
