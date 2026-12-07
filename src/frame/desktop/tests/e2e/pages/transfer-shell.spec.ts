import { expect, test, type Frame, type Page } from '@playwright/test'
import { routeAppHost, routeAppSdk } from '../fixtures/desktop'

// Two Apps on their own origins (notes-fixture.localhost, reader-fixture.localhost) that take part in transfer.v1:
// each can offer the text of its textarea and shows what it received.
const FIXTURE = `<!doctype html><title>Transfer fixture</title><textarea id="text"></textarea><pre id="status"></pre><pre id="log">[]</pre><script type="module">
  import { AppFrameClient } from '/sdk/app-frame.mjs';
  const name = location.hostname.split('.')[0];
  document.querySelector('#text').value = 'Hello from ' + name;
  const log = [];
  const status = text => { document.querySelector('#status').textContent = text };
  const client = new AppFrameClient({ shellOrigin: 'http://127.0.0.1:4173', transfer: {
    onAvailable: () => status('available'),
    onProbe: probe => window.refuse ? null : { targetId: 'editor', action: 'Insert into ' + name, accept: probe.items.flatMap(item => {
      const format = ['application/vnd.buckyos.content-refs+json', 'text/plain'].find(f => item.formats.includes(f));
      return format ? [{ itemKey: item.itemKey, format, operation: 'copy' }] : [];
    }) },
    onDeliver: delivery => {
      log.push({ at: delivery.at, items: delivery.items.map(i => ({ format: i.format, value: i.value })) });
      document.querySelector('#log').textContent = JSON.stringify(log);
      return { status: 'done', items: delivery.items.map(i => ({ itemKey: i.itemKey, status: 'done' })) };
    },
    onRead: async read => {
      if (window.holdRead) await new Promise(() => {});
      return read.items.map(i => ({ ...i, value: i.format === 'application/vnd.buckyos.content-refs+json' ? window.refValue : document.querySelector('#text').value }));
    },
  } });
  window.offer = async () => { const r = await client.offerTransfer({ purpose: 'drag', items: [{ kind: 'text', formats: ['text/plain'], operations: ['copy'] }] }); status(r.ok ? 'offered' : 'refused ' + r.code); };
  window.offerRef = async ref => { window.refValue = ref; const r = await client.offerTransfer({ purpose: 'drag', items: [{ kind: 'zone-file', formats: ['application/vnd.buckyos.content-refs+json'], operations: ['copy'] }] }); status(r.ok ? 'offered' : 'refused ' + r.code); };
  window.openApp = request => client.openApp(request);
</script>`

const appFrame = (page: Page, name: 'notes' | 'reader'): Frame => page.frames().find((f) => f.url().startsWith(`http://${name}-fixture.`))!
const frameLog = async (page: Page, name: 'notes' | 'reader') => JSON.parse(await appFrame(page, name).locator('#log').textContent() ?? '[]') as Array<{ at: unknown; items: Array<{ format: string; value: unknown }> }>
const offerText = (page: Page, name: 'notes' | 'reader') => appFrame(page, name).evaluate(() => (window as unknown as { offer: () => Promise<void> }).offer())

test('phone: Send to another BuckyOS app… reads the selection, switches to the chosen App and delivers after confirming', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await routeAppHost(page, /http:\/\/(notes|reader)-fixture\.localhost:4173\//, FIXTURE)
  await routeAppSdk(page)
  await page.goto('/?scenario=normal&contentApps=1&open-app=notes-fixture')
  await expect.poll(() => appFrame(page, 'notes')?.locator('#status').textContent()).toBe('available')
  // Open the reader, then come back: a phone keeps one App loaded at a time.
  // The notes frame goes away as the reader opens over it: the request is not awaited there.
  await appFrame(page, 'notes').evaluate(() => { void (window as unknown as { openApp: (r: object) => Promise<unknown> }).openApp({ app: 'reader-fixture' }) })
  await expect.poll(() => appFrame(page, 'reader')?.locator('#status').textContent()).toBe('available')
  await page.evaluate(async () => {
    const { desktopUIStore } = await import('/src/models/' + 'DesktopUIDataModel.ts')
    const notes = desktopUIStore.getSnapshot().runtime.windows.find((w: { appId: string }) => w.appId === 'notes-fixture')!
    desktopUIStore.openAppWindow('notes-fixture', { windowId: notes.id })
  })
  await expect.poll(() => appFrame(page, 'notes')?.locator('#status').textContent()).toBe('available')
  await offerText(page, 'notes')
  await page.getByRole('button', { name: 'App menu' }).click()
  await page.getByRole('menuitem', { name: 'Send to another BuckyOS app…' }).click()
  const chooser = page.getByTestId('transfer-choose')
  await expect(chooser).toContainText('Choose the app to send it to')
  await chooser.getByRole('button', { name: /Reader Fixture/ }).click()
  const dialog = page.getByRole('dialog', { name: 'Paste desktop object' })
  await expect(dialog).toContainText('Insert into reader-fixture', { timeout: 15000 })
  await dialog.getByRole('button', { name: 'Paste' }).click()
  await expect.poll(() => frameLog(page, 'reader')).toHaveLength(1)
  expect((await frameLog(page, 'reader'))[0]).toEqual({ at: 'focus', items: [{ format: 'text/plain', value: 'Hello from notes-fixture' }] })
})

test('router: no offer replaces another, and a refused or late final answer never delivers anywhere', async ({ page }) => {
  await page.goto('/?scenario=normal')
  const result = await page.evaluate(async () => {
    const { desktopTransfers } = (await import('/src/transfer/' + 'records.ts') as typeof import('../../../src/transfer/records'))
    const { registerWindowTransferTarget } = (await import('/src/transfer/' + 'targets.ts') as typeof import('../../../src/transfer/targets'))
    const shell = (await import('/src/transfer/' + 'shell.ts') as typeof import('../../../src/transfer/shell'))
    const delivered: string[] = []
    const item = { kind: 'text' as const, formats: { 'text/plain': 'hi' } }
    const input = { purpose: 'drag' as const, source: { app: 'src', windowId: 'win-src' }, itemKeys: ['0'], items: [item], formats: {}, operations: ['copy' as const] }
    const first = desktopTransfers.offerWithId('offer-collision-000001', input)
    const second = desktopTransfers.offerWithId('offer-collision-000001', input)
    const accept = { targetId: 't', action: 'Take', accept: [{ itemKey: '0', format: 'text/plain', operation: 'copy' as const }] }
    const done = (d: { items: Array<{ itemKey: string }> }) => ({ status: 'done' as const, items: d.items.map((i) => ({ itemKey: i.itemKey, status: 'done' as const })) })
    let laterProbes = 0
    registerWindowTransferTarget('win-a', { probe: () => accept, deliver: async (d) => { delivered.push('a'); return done(d) } })
    registerWindowTransferTarget('win-b', { probe: () => (++laterProbes === 1 ? accept : null), deliver: async (d) => { delivered.push('b'); return done(d) } })
    registerWindowTransferTarget('win-slow', { probe: () => new Promise(() => {}), deliver: async (d) => { delivered.push('slow'); return done(d) } })
    const op = shell.beginTransfer(first!.offerId)!
    const hoverA = await shell.probeTransfer(op, 'win-a', { x: 1, y: 1 })
    const hoverB = await shell.probeTransfer(op, 'win-b', { x: 1, y: 1 })
    const refused = await shell.deliverTransfer(op, 'win-b', { x: 1, y: 1 })
    const op2 = shell.beginTransfer(first!.offerId)!
    await shell.probeTransfer(op2, 'win-a', 'focus')
    const late = await shell.deliverTransfer(op2, 'win-slow', 'focus')
    return { first: !!first, second: !!second, hoverA: hoverA.ok, hoverB: hoverB.ok, refused, late, delivered }
  })
  expect(result.first).toBe(true)
  expect(result.second).toBe(false)
  expect([result.hoverA, result.hoverB]).toEqual([true, true])
  expect(result.refused).toMatchObject({ status: 'rejected', windowId: 'win-b', reason: 'none' })
  expect(result.late).toMatchObject({ status: 'rejected', windowId: 'win-slow', reason: 'timeout' })
  expect(result.delivered).toEqual([])
})

test('router: a cut gives up only the items that moved; a delivery without a receipt is checked with its own operation id', async ({ page }) => {
  test.setTimeout(60000)
  await page.goto('/?scenario=normal')
  const result = await page.evaluate(async () => {
    const { desktopTransfers } = (await import('/src/transfer/' + 'records.ts') as typeof import('../../../src/transfer/records'))
    const { registerWindowTransferTarget } = (await import('/src/transfer/' + 'targets.ts') as typeof import('../../../src/transfer/targets'))
    const shell = (await import('/src/transfer/' + 'shell.ts') as typeof import('../../../src/transfer/shell'))
    const files = ['a', 'b'].map((name) => ({ kind: 'zone-file' as const, formats: { 'text/plain': name } }))
    const cut = desktopTransfers.offer({ purpose: 'cut', source: { app: 'files', windowId: 'win-files' }, itemKeys: ['/a', '/b'], items: files, formats: {}, operations: ['move'] })
    registerWindowTransferTarget('win-move', {
      probe: (p) => ({ targetId: 'dir', action: 'Move here', accept: p.items.map((i) => ({ itemKey: i.itemKey, format: 'text/plain', operation: 'move' as const })) }),
      deliver: async (d) => ({ status: 'done', items: [{ itemKey: d.items[0].itemKey, status: 'done' }, { itemKey: d.items[1].itemKey, status: 'failed', error: 'exists' }] }),
    })
    const moved = await shell.deliverTransfer(shell.beginTransfer(cut.offerId)!, 'win-move', 'focus')
    const left = desktopTransfers.probeItems(cut.offerId)?.map((i) => i.itemKey)

    const copy = desktopTransfers.offer({ purpose: 'copy', source: { app: 'notes', windowId: 'win-notes' }, itemKeys: ['0'], items: [{ kind: 'text', formats: { 'text/plain': 'x' } }], formats: {}, operations: ['copy'] })
    const deliveries: string[] = []
    const statuses: string[] = []
    registerWindowTransferTarget('win-quiet', {
      probe: () => ({ targetId: 'draft', action: 'Add', accept: [{ itemKey: '0', format: 'text/plain', operation: 'copy' }] }),
      deliver: (d) => { deliveries.push(d.operationId); return new Promise(() => {}) },
      status: async (operationId) => { statuses.push(operationId); return { status: 'accepted', items: [{ itemKey: '0', status: 'accepted' }] } },
    })
    const op = shell.beginTransfer(copy.offerId)!
    const pending = await shell.deliverTransfer(op, 'win-quiet', 'focus')
    const checked = await shell.retryTransfer(op)
    return { moved, left, pending: pending.status, checked, sameId: statuses[0] === op.operationId && deliveries[0] === op.operationId, deliveries: deliveries.length }
  })
  expect(result.moved).toMatchObject({ status: 'done', items: [{ itemKey: '0', status: 'done' }, { itemKey: '1', status: 'failed' }] })
  expect(result.left).toEqual(['1'])
  expect(result.pending).toBe('pending')
  expect(result.checked).toMatchObject({ status: 'accepted', items: [{ itemKey: '0', status: 'accepted' }] })
  expect(result.sameId).toBe(true)
  expect(result.deliveries).toBe(1)
})
