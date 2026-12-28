import { expect, test, type Frame, type Page } from '@playwright/test'
import { openFromAllApps, routeAppHost, routeAppSdk } from '../fixtures/desktop'

// The fixture App is fulfilled by Playwright (no address) and reaches the dev server on 127.0.0.1; see preview-embed.spec.ts.
test.use({ launchOptions: { args: ['--disable-features=LocalNetworkAccessChecks,PrivateNetworkAccessForNavigations,PrivateNetworkAccessRespectPreflightResults'] } })

/**
 * An App hands its own content to the system share dialog (`sysdlg/share`, #840 / #791): over the App Frame inside a
 * Desktop window, and framed over its own page in a standalone tab. The user sees what is really shared; the App
 * learns a share id at most.
 */
const SHELL = 'http://127.0.0.1:4173'
const fixture = `<!doctype html><title>Share fixture</title>
<script type="module">
  import { AppFrameClient } from '/sdk/app-frame.mjs'
  const client = window.client = new AppFrameClient({ shellOrigin: '${SHELL}', systemOrigin: '${SHELL}' })
  window.results = []
  window.share = async params => {
    try { window.results.push(await client.shareContent(params)) }
    catch (e) { window.results.push({ error: e.code ?? String(e) }) }
  }
  window.ready = true
</script>`
const PAGE = { kind: 'bucket', bucketId: 'notes/u:alice/drafts', key: 'pages/trip', version: 7 }
const share = (app: Frame, params: unknown) => app.evaluate((p) => { void (window as any).share(p) }, params)
const lastResult = (app: Frame) => app.evaluate(() => (window as any).results.at(-1))

async function routeFixture(page: Page) {
  await routeAppHost(page, /http:\/\/(notes|reader)-fixture\.localhost:4173\//, fixture)
  await routeAppSdk(page)
}

async function openInWindow(page: Page) {
  await page.setViewportSize({ width: 1440, height: 1000 })
  await routeFixture(page)
  await page.goto('/?scenario=normal&contentApps=1&fbData=mock')
  await page.getByTestId('desktop-app-files').click()
  await page.getByTestId('window-files').getByRole('cell', { name: 'Documents', exact: true }).dblclick()
  await page.getByRole('cell', { name: /^Kyoto Trip Plan\.md/ }).first().dblclick()
  const win = page.getByTestId('window-notes-fixture')
  await expect(win).toBeVisible()
  await expect.poll(() => page.frames().some(f => f.url().includes('notes-fixture'))).toBe(true)
  const app = page.frames().find(f => f.url().includes('notes-fixture'))!
  await app.waitForFunction(() => (window as any).ready === true && !!(window as any).client.init)
  return { win, app, dialog: win.getByTestId('share-dialog') }
}

async function openStandalone(page: Page) {
  await page.setViewportSize({ width: 1280, height: 800 })
  await routeFixture(page)
  // The mock runtime lists the fixture Apps only when asked to.
  await page.route(`${SHELL}/embed/sysdlg/share`, route => route.fulfill({ status: 302, headers: { location: '/embed/sysdlg/share?contentApps=1' } }))
  await page.goto('http://notes-fixture.localhost:4173/')
  await page.waitForFunction(() => (window as any).ready === true)
  return { app: page.mainFrame(), embed: page.frameLocator('[data-buckyos-sysdlg] iframe') }
}

test('an App shares one version of its page as a link: the user sees what is in it, the App only learns the id', async ({ page }) => {
  const { win, app, dialog } = await openInWindow(page)
  await share(app, { source: PAGE, title: 'Our trip' })
  await expect(dialog.getByTestId('share-dialog-link-form')).toBeVisible()
  await expect(win.getByTestId('window-dialog')).toContainText('Requested by Notebook Fixture')
  await expect(dialog.getByTestId('share-dialog-name')).toHaveText('Our trip')
  await expect(dialog.getByTestId('share-dialog-from')).toHaveText('From Notebook Fixture')
  await expect(dialog.getByTestId('share-dialog-contents')).toContainText('index.html')
  await expect(dialog.getByTestId('share-dialog-contents')).toContainText('images/2.png')
  await expect(dialog.getByTestId('share-dialog-golive')).toHaveCount(0)
  await dialog.getByTestId('share-dialog-create').click()
  await expect(dialog.getByTestId('share-dialog-created')).toBeVisible()
  // The link exists already: closing the dialog instead of Done still tells the App.
  await win.getByRole('button', { name: 'Close dialog' }).click()
  await expect(dialog).toHaveCount(0)
  await expect.poll(() => lastResult(app)).toEqual({ action: 'link', shareId: expect.stringMatching(/^sh_/) })

  await openFromAllApps(page, 'my-content')
  const row = page.getByTestId('window-my-content').getByTestId('mc-row').first()
  await expect(row).toContainText('Our trip')
  await expect(row).toContainText('Content of an app')
})

test('an App shares to MessageHub: text and content are shown first, then the target takes over', async ({ page }) => {
  const { win, app, dialog } = await openInWindow(page)
  await share(app, { source: { kind: 'object-id', objectId: 'cyfile:00112233' }, title: 'Sunset', caption: 'From the last evening', preferred: 'messagehub' })
  await expect(dialog.getByTestId('share-dialog-target-messagehub')).toContainText('Sunset will be sent as an attachment')
  await expect(dialog.getByTestId('share-dialog-caption')).toContainText('From the last evening')
  await expect(dialog.getByTestId('share-dialog-target-messagehub')).toContainText('within 24 hours')
  // The App's preference is only where the dialog starts.
  await dialog.getByTestId('share-dialog-target-back').click()
  await expect(dialog.getByTestId('share-dialog-link-form')).toBeVisible()
  await dialog.getByTestId('share-dialog-messagehub').click()
  await dialog.getByTestId('share-dialog-target-continue').click()
  await expect(win.getByTestId('share-dialog')).toHaveCount(0)
  await expect.poll(() => lastResult(app)).toEqual({ action: 'handed_off', shareId: expect.stringMatching(/^sh_/) })
  const picker = page.getByTestId('forward-dialog')
  await expect(page.getByText('Choose who to send picture.png to')).toBeVisible()
  await expect(picker.getByTestId('forward-preview')).toContainText('From the last evening')
  await picker.getByTestId('forward-targets').getByRole('button').first().click()
  await expect(picker).toBeHidden()
  await expect(page.getByTestId('window-messagehub')).toContainText('From the last evening')
})

test('an App shares to HomeStation: its window stays in front of the App and the picture can be posted', async ({ page }) => {
  const { win, app, dialog } = await openInWindow(page)
  await page.getByTestId('window-drag-notes-fixture').dblclick()
  await expect(win.getByRole('button', { name: 'Restore' })).toBeVisible()
  const home = page.getByTestId('window-homestation')
  const hand = async (objectId: string, caption: string) => {
    await share(app, { source: { kind: 'object-id', objectId }, caption, preferred: 'homestation' })
    await dialog.getByTestId('share-dialog-target-continue').click()
    await expect(win.getByTestId('share-dialog')).toHaveCount(0)
    await expect.poll(() => lastResult(app)).toEqual({ action: 'handed_off', shareId: expect.stringMatching(/^sh_/) })
    // What raises the App's window comes with the focus, a moment after the reply.
    await page.waitForTimeout(300)
    await expect(home.getByTestId('hs-publish-text')).toHaveValue(caption)
    await expect(home.getByTestId('hs-publish-attachments').getByRole('listitem')).toHaveCount(1)
    expect(await app.evaluate(() => document.hasFocus())).toBe(false)
  }
  // The clicks land on HomeStation only when nothing covers it. The picture is one it has never seen.
  await hand('cyfile:00112233', 'From the last evening')
  await home.getByTestId('hs-publish-submit').click()
  await expect(home.getByTestId('hs-publish-failed')).toHaveCount(0)
  await expect(home.getByTestId('hs-card').filter({ hasText: 'From the last evening' }).first()).toBeVisible()

  // The window HomeStation already has comes to the front the same way.
  await page.getByTestId('window-drag-notes-fixture').click({ position: { x: 300, y: 10 } })
  await hand('cyfile:44556677', 'And the morning after')
  await home.getByTestId('hs-publish-submit').click()
  await expect(home.getByTestId('hs-card').filter({ hasText: 'And the morning after' }).first()).toBeVisible()
})

test('an App shares several pictures in one go: they arrive in their order, with one text, as one share', async ({ page }) => {
  const { win, app, dialog } = await openInWindow(page)
  const source = { kind: 'images', objectIds: ['cyfile:000003', 'cyfile:000001', 'cyfile:000002'] }
  await share(app, { source, caption: 'Three days in Kyoto', preferred: 'homestation' })
  await expect(dialog.getByTestId('share-dialog-name')).toHaveText('3 images')
  await expect(dialog.getByTestId('share-dialog-from')).toHaveText('From Notebook Fixture')
  await expect(dialog.getByTestId('share-dialog-contents').getByRole('listitem')).toContainText(['1-picture-03.png', '2-picture-01.png', '3-picture-02.png'])
  await dialog.getByTestId('share-dialog-target-continue').click()
  await expect(win.getByTestId('share-dialog')).toHaveCount(0)
  await expect.poll(() => lastResult(app)).toEqual({ action: 'handed_off', shareId: expect.stringMatching(/^sh_/) })
  const home = page.getByTestId('window-homestation')
  await expect(home.getByTestId('hs-publish-text')).toHaveValue('Three days in Kyoto')
  const attached = home.getByTestId('hs-publish-attachments').getByRole('listitem')
  await expect(attached).toHaveCount(3)
  const alts = () => attached.evaluateAll(items => items.map(item => item.textContent + [...item.querySelectorAll('[aria-label],[alt]')].map(e => `${e.getAttribute('aria-label') ?? ''} ${e.getAttribute('alt') ?? ''}`).join()).map(text => /picture-\d\d/.exec(text)?.[0]))
  expect(await alts()).toEqual(['picture-03', 'picture-01', 'picture-02'])
  await home.getByTestId('hs-publish-submit').click()
  await expect(home.getByTestId('hs-publish-failed')).toHaveCount(0)
  await expect(home.getByTestId('hs-card').filter({ hasText: 'Three days in Kyoto' }).first()).toBeVisible()

  await page.getByTestId('window-drag-notes-fixture').click({ position: { x: 300, y: 10 } })
  await share(app, { source, title: 'Kyoto', caption: 'For you', preferred: 'messagehub' })
  await expect(dialog.getByTestId('share-dialog-summary')).toContainText('3 images')
  await dialog.getByTestId('share-dialog-target-continue').click()
  await expect(page.getByText('Choose who to send Kyoto to')).toBeVisible()
  const picker = page.getByTestId('forward-dialog')
  await picker.getByTestId('forward-targets').getByRole('button').first().click()
  await expect(picker).toBeHidden()
  await expect(page.getByTestId('window-messagehub')).toContainText('For you')

  await openFromAllApps(page, 'my-content')
  const mine = page.getByTestId('window-my-content')
  await expect(mine.getByTestId('mc-row').filter({ hasText: 'Kyoto' })).toHaveCount(1)
  await expect(mine.getByTestId('mc-row').filter({ hasText: '3 images' })).toHaveCount(1)
})

test('pictures that cannot go together share nothing, and the user learns which one', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  await share(app, { source: { kind: 'images', objectIds: ['cyfile:000001', 'cydir:000002'] }, preferred: 'homestation' })
  await expect(dialog.getByTestId('share-dialog-error')).toHaveText('Image 2: This is not an image. Only images can be shared together.')
  await expect(dialog.getByTestId('share-dialog-create')).toHaveCount(0)
  await dialog.getByTestId('share-dialog-close').click()
  await expect.poll(() => lastResult(app)).toEqual({ action: 'cancelled' })
})

test('a closed share dialog gives the keyboard back to the App', async ({ page }) => {
  const { app, dialog } = await openInWindow(page)
  await share(app, { source: PAGE })
  await dialog.getByTestId('share-dialog-close').click()
  await expect.poll(() => lastResult(app)).toEqual({ action: 'cancelled' })
  await expect.poll(() => app.evaluate(() => document.hasFocus())).toBe(true)
})

test('attachments passed to HomeStation the way older Apps do are reported, not dropped in silence', async ({ page }) => {
  const { app } = await openInWindow(page)
  const compose = { text: 'Three days in Kyoto', attachments: [1, 2].map(n => ({ kind: 'image', name: `${n}.png`, object: `cyfile:0${n}`, status: 'uploaded' })) }
  const open = (value: unknown) => app.evaluate(path => (window as any).client.openApp({ app: 'homestation', path }), `/?${new URLSearchParams({ compose: JSON.stringify(value) })}`)
  await open(compose)
  const home = page.getByTestId('window-homestation')
  await expect(home.getByTestId('hs-publish-text')).toHaveValue('Three days in Kyoto')
  await expect(home.getByTestId('hs-publish-left-out')).toContainText('Attachments not brought over: 2')
  await home.getByTestId('hs-publish-file').setInputFiles({ name: 'one.png', mimeType: 'image/png', buffer: Buffer.from('89504e470d0a1a0a', 'hex') })
  await expect(home.getByTestId('hs-publish-attachments').getByRole('listitem')).toHaveCount(1)
  await expect(home.getByTestId('hs-publish-left-out')).toHaveCount(0)
})

test('refused and cancelled requests share nothing', async ({ page }) => {
  const { win, app, dialog } = await openInWindow(page)
  for (const params of [
    {},
    { source: '/home/Documents/Kyoto Trip Plan.md' },
    { source: { kind: 'cyfs-path', path: 'cyfs:///' } },
    { source: { ...PAGE, version: undefined } },
    { source: PAGE, caption: 'x'.repeat(5001) },
    { source: PAGE, target: 'bob' },
    { source: { kind: 'images', objectIds: [] } },
    { source: { kind: 'images', objectIds: Array.from({ length: 10 }, (_, i) => `cyfile:0${i}`) } },
    { source: { kind: 'images', objectIds: ['cyfile:01', 'cyfs:///home/a.png'] } },
  ]) {
    await share(app, params)
    await expect.poll(() => lastResult(app)).toEqual({ error: 'invalid_params' })
    await app.evaluate(() => { (window as any).results = [] })
  }
  await share(app, { source: PAGE })
  await dialog.getByTestId('share-dialog-close').click()
  await expect.poll(() => lastResult(app)).toEqual({ action: 'cancelled' })

  // Still being prepared when the dialog goes away: it is dropped, not finished behind the App's back.
  await share(app, { source: { kind: 'cyfs-path', path: 'cyfs:///home/Videos/big-movie.mp4' } })
  await dialog.getByTestId('share-dialog-create').click()
  await expect(dialog.getByTestId('share-dialog-progress')).toBeVisible()
  await expect(dialog.getByTestId('share-dialog-background')).toHaveCount(0)
  await win.getByRole('button', { name: 'Close dialog' }).click()
  await expect.poll(() => app.evaluate(() => (window as any).results)).toEqual([{ action: 'cancelled' }, { action: 'cancelled' }])
  await page.waitForTimeout(3000)
  await openFromAllApps(page, 'my-content')
  await expect(page.getByTestId('window-my-content').getByTestId('mc-list')).toBeVisible()
  await expect(page.getByTestId('window-my-content').getByTestId('mc-row')).toHaveCount(6)
})

test('standalone tab: the same dialog is framed over the App; a link, then a target in a tab of its own', async ({ page }) => {
  const { app, embed } = await openStandalone(page)
  await share(app, { source: PAGE, title: 'Our trip' })
  await expect(embed.getByTestId('share-embed')).toContainText('Requested by Notebook Fixture', { timeout: 20_000 })
  await expect(embed.getByTestId('share-dialog-from')).toHaveText('From Notebook Fixture')
  await embed.getByTestId('share-dialog-create').click()
  await expect(embed.getByTestId('share-dialog-created')).toBeVisible()
  await expect(embed.getByTestId('share-dialog-manage')).toHaveCount(0)
  await embed.getByTestId('share-close').click()
  await expect(page.locator('[data-buckyos-sysdlg]')).toHaveCount(0)
  await expect.poll(() => lastResult(app)).toEqual({ action: 'link', shareId: expect.stringMatching(/^sh_/) })

  await share(app, { source: PAGE, title: 'Our trip', preferred: 'homestation' })
  await expect(embed.getByTestId('share-dialog-target-homestation')).toBeVisible({ timeout: 20_000 })
  const opened = page.waitForEvent('popup')
  await embed.getByTestId('share-dialog-target-continue').click()
  const { action, shareId } = await expect.poll(() => lastResult(app)).toMatchObject({ action: 'handed_off' }).then(() => lastResult(app))
  expect(action).toBe('handed_off')
  expect(new URL((await opened).url()).pathname + new URL((await opened).url()).search).toBe(`/homestation?share=${shareId}`)

  await share(app, { source: PAGE, extra: 1 })
  await expect.poll(() => lastResult(app)).toEqual({ error: 'invalid_params' })
})

test('standalone tab: when the browser opens no tab by itself, the target is one click away', async ({ page }) => {
  await page.addInitScript(() => { window.open = () => null })
  const { app, embed } = await openStandalone(page)
  await share(app, { source: PAGE, preferred: 'messagehub' })
  await embed.getByTestId('share-dialog-target-continue').click({ timeout: 20_000 })
  await expect(embed.getByTestId('share-dialog-handed-off')).toContainText('Ready. Finish in MessageHub.')
  const target = embed.getByTestId('share-dialog-open-target')
  await expect(target).toHaveAttribute('href', /^\/messagehub\?share=sh_/)
  await target.click()
  await expect.poll(() => lastResult(app)).toMatchObject({ action: 'handed_off' })
})
