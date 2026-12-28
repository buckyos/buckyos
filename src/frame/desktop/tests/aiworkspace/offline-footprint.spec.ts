import type { Locator } from '@playwright/test'
import { standardTableOp } from 'buckyos'
import { backToList } from './fixtures'
import { expect, openCard, prepareOffline, saveSummary, serviceWorkerReady, test } from './offline-fixtures'

async function digest(image: Locator) {
  await expect(image).toBeVisible()
  return image.evaluate(async (img: HTMLImageElement) => {
    await img.decode()
    const bytes = await (await fetch(img.src)).arrayBuffer()
    return Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)))
  })
}

test('a stamped postcard survives an offline restart and stays pending until the replica commit and original are readable', async ({ page, context, net, api }) => {
  test.setTimeout(150_000)
  const token = 'tok-hiker'
  const ws = await api.sample(token, 'Offline postcard ' + Date.now())
  const made = await api.commit(token, ws, [
    standardTableOp('footprint', { entity_id: 'visits', parent_id: 'surface-main-content', order_key: 'u' }),
    { op: 'entity.create', entity_id: 'book', parent_id: 'surface-main', order_key: 'a', type_id: 'buckyos.cell',
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'visits' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  const rows = async () => (await api.table(token, ws.workspace_id, { source_id: 'visits' })).rows
  await prepareOffline(page, net, token, ws.workspace_id)
  await serviceWorkerReady(page)
  const head = await api.headSeq(token, ws.workspace_id)
  await net.down()
  await context.setOffline(true)
  await expect(page.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'offline', { timeout: 40_000 })

  // No upload can reach the Zone. The stamped PNG and the photo must survive closing the page.
  await page.getByTestId('aiws-add-footprint').first().click()
  const panel = page.getByTestId('aiws-table-record-panel')
  await panel.getByTestId('footprint-place').fill('港口')
  await panel.getByLabel('留一句话').fill('刚好赶上日落')
  await panel.locator('[data-style=petal]').click()
  await panel.locator('input[type=file]').first().setInputFiles({
    name: 'sunset.png', mimeType: 'image/png',
    buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAIAAAC0SDtlAAAAFElEQVR42mPQiDpBEmIY1TAoNAAAk1q5oVLxFXwAAAAASUVORK5CYII=', 'base64'),
  })
  await expect(panel.locator('.aiws-checkin-note img')).toBeVisible()
  await panel.getByTestId('footprint-save').click()
  await expect(panel.getByRole('alert')).toBeVisible()
  await expect(panel.getByTestId('footprint-save')).toHaveText('重试')
  const frozen = await digest(panel.locator('.aiws-checkin-card img'))
  const time = await panel.locator('time').innerText()
  expect((await saveSummary(page)).pending).toBe(0)
  expect(await rows()).toHaveLength(0)
  await page.close()

  const cold = await context.newPage()
  await cold.goto(net.origin + '/?scenario=normal')
  await cold.getByTestId('desktop-app-aiworkspace').click()
  await backToList(cold)
  await openCard(cold, ws.workspace_id)
  await expect(cold.getByTestId('aiws-mode')).toHaveAttribute('data-mode', 'replica')
  await cold.getByTestId('aiws-add-footprint').first().click()
  const restored = cold.getByTestId('aiws-table-record-panel')
  const save = restored.getByTestId('footprint-save')
  await expect(save).toHaveText('重试')
  await expect(restored.getByTestId('footprint-place')).toHaveValue('港口')
  await expect(restored.getByLabel('留一句话')).toHaveValue('刚好赶上日落')
  await expect(restored.locator('[data-style=petal]')).toHaveAttribute('aria-pressed', 'true')
  expect(await restored.locator('time').innerText()).toBe(time)
  expect(await digest(restored.locator('.aiws-checkin-card img'))).toEqual(frozen)

  // Drop the last upload once. Neither the photo nor the stamp should be uploaded twice.
  let uploads = 0
  const keys: string[] = []
  let release!: () => void
  const waitForRelease = new Promise<void>(resolve => { release = resolve })
  await cold.route('**/kapi/aiworkspace', async route => {
    const request = route.request()
    if (request.method() !== 'POST') return route.continue()
    const body = request.postDataJSON()
    if (body.method === 'asset.import_object' && ++uploads === 3) return route.abort('connectionreset')
    if (body.method === 'doc.commit') {
      keys.push(body.params.idempotency_key)
      if (keys.length === 1) {
        await waitForRelease
        return route.abort('connectionrefused')
      }
    }
    return route.continue()
  })
  await net.up()
  await context.setOffline(false)
  await expect(cold.getByTestId('aiws-conn')).toHaveAttribute('data-status', 'live', { timeout: 40_000 })
  await save.click()
  await expect(restored.getByRole('alert')).toBeVisible()
  await expect(save).toHaveText('重试')
  expect(uploads).toBe(3)
  expect(await rows()).toHaveLength(0)
  // Hold the first commit after local persistence, then lose the request before delivery.
  try {
    await save.click()
    await expect(save).toContainText('待同步')
    await expect(save).toBeDisabled()
    expect(uploads).toBe(4)
    await expect.poll(() => keys.length).toBe(1)
    expect((await saveSummary(cold)).pending).toBe(1)
    await expect(restored).not.toContainText('打卡成功')
    expect(await rows()).toHaveLength(0)
  } finally {
    release()
  }
  await expect(restored).toContainText('打卡成功', { timeout: 40_000 })
  expect(await digest(restored.getByTestId('footprint-original'))).toEqual(frozen)
  await expect.poll(async () => (await saveSummary(cold)).pending).toBe(0)
  expect(keys).toHaveLength(2)
  expect(keys[0]).toBeTruthy()
  expect(keys[1]).toBe(keys[0])
  expect(await api.headSeq(token, ws.workspace_id)).toBe(head + 1)
  const saved = await rows()
  expect(saved).toHaveLength(1)
  expect(saved[0].values).toMatchObject({ kind: 'arrive', place_name: '港口', note: '刚好赶上日落' })
  expect(saved[0].values.attachments).toHaveLength(1)
})
