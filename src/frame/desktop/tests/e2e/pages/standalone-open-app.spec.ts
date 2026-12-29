import { expect, test, type Page } from '@playwright/test'
import { routeAppHost, routeAppSdk } from '../fixtures/desktop'

const CODER = encodeURIComponent('did:buckyos:agent:codeassistant')

// The notes App on its own site, in a tab without the desktop: it opens MessageHub through the SDK.
const SITE = `<!doctype html><title>Notes</title><output id="href"></output><input id="path"><button id="open">Open</button><button id="new">New</button><script type="module">
  import { AppFrameClient } from '/sdk/app-frame.mjs';
  document.querySelector('#href').textContent = location.pathname + location.search + location.hash;
  const client = new AppFrameClient({ shellOrigin: 'http://127.0.0.1:4173', systemOrigin: 'http://127.0.0.1:4173' });
  const open = mode => client.openApp({ app: 'messagehub', path: document.querySelector('#path').value, ...mode ? { mode } : {} });
  document.querySelector('#open').onclick = () => open();
  document.querySelector('#new').onclick = () => open('new');
</script>`

async function routeSite(page: Page) {
  await routeAppHost(page, /http:\/\/notes-fixture\.localhost:4173\//, SITE)
  await routeAppSdk(page)
}

async function activeSession(page: Page) {
  const toggle = page.getByRole('button', { name: 'Sessions', exact: true })
  await expect(toggle).toBeVisible()
  if (!(await page.getByTestId('session-sidebar').isVisible())) await toggle.click()
  return page.locator('[data-testid="session-row"]:has(button[aria-current="true"])')
}

test('the address of an installed App without a page of its own goes to its own site, signed in', async ({ page }) => {
  await routeSite(page)
  const documents: string[] = []
  page.on('request', (request) => { if (request.isNavigationRequest()) documents.push(new URL(request.url()).pathname) })
  await page.goto('/app/notes-fixture/notes/1?view=all&contentApps=1#top')
  await expect(page).toHaveURL('http://notes-fixture.localhost:4173/notes/1?view=all&contentApps=1#top')
  await expect(page.locator('#href')).toHaveText('/notes/1?view=all&contentApps=1#top')
  // Through the desktop's launch page and the App's callback: the site itself would ask the user to sign in again.
  expect(documents).toEqual(['/app/notes-fixture/notes/1', '/app-launch', '/sso_callback', '/notes/1'])
})

test('the address of any other app without a page of its own opens it on the desktop', async ({ page }) => {
  await page.goto('/app/diagnostics')
  await expect(page.getByTestId('window-diagnostics')).toBeVisible()
  await page.goto('/app/nothing-here')
  await expect(page.getByText('nothing-here')).toBeVisible()
})

test('an App in a tab of its own opens MessageHub’s own page, in one tab unless it asks for a new one', async ({ page, context }) => {
  await routeSite(page)
  await page.goto('http://notes-fixture.localhost:4173/')
  await page.locator('#path').fill(`/?entityId=${CODER}&sessionId=session-coder-2`)
  const opened = context.waitForEvent('page')
  await page.locator('#open').click()
  const hub = await opened
  await expect(hub).toHaveURL(`http://127.0.0.1:4173/messagehub?entityId=${CODER}&sessionId=session-coder-2`)
  await expect(hub.getByTestId('standalone-messagehub')).toBeVisible()
  await expect(await activeSession(hub)).toHaveAttribute('data-session-id', 'session-coder-2')

  await page.locator('#path').fill(`/?entityId=${CODER}&sessionId=session-coder-1`)
  await page.locator('#open').click()
  await expect(hub).toHaveURL(`http://127.0.0.1:4173/messagehub?entityId=${CODER}&sessionId=session-coder-1`)
  await expect(await activeSession(hub)).toHaveAttribute('data-session-id', 'session-coder-1')
  expect(context.pages()).toHaveLength(2)

  const another = context.waitForEvent('page')
  await page.locator('#new').click()
  await expect(await another).toHaveURL(`http://127.0.0.1:4173/messagehub?entityId=${CODER}&sessionId=session-coder-1`)
  expect(context.pages()).toHaveLength(3)
})
