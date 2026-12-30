/**
 * The addresses of the system apps' own pages, their pages and the launches those stand for, and the list of apps.
 *   deno test --no-check -A --node-modules-dir=manual --unstable-sloppy-imports tests/datamodel/system-apps.test.ts
 */
import { isWorkspaceAppId } from '@buckyos/desktop-shared/workspaceApps'
import { readAppWindowDeclaration } from 'buckyos/open-app'
import { appPath, systemAppAddress, systemAppPath } from '../../src/app/standalone/address.ts'
import { hasStandalonePage, systemApps } from '../../src/app/standalone/catalog.ts'
import { browserSiteTarget, canOpenSiteTab, windowDeclarationOf, windowManifestOf } from '../../src/app/windowDeclaration.ts'
import type { AppDefinition } from '../../src/models/ui.ts'

function assertEquals<T>(actual: T, expected: T, message: string) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
}

const sorted = (value: object) => Object.fromEntries(Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)))

const at = (address: string) => {
  const url = new URL(address, 'https://zone/')
  return { pathname: url.pathname, search: url.search, hash: url.hash }
}

Deno.test('a page of an app is its address with the path after it, and reads back', () => {
  const cases: Array<[string, string | undefined, string]> = [
    ['settings', undefined, '/app/settings'],
    ['settings', '/', '/app/settings'],
    ['settings', '/appearance', '/app/settings/appearance'],
    ['ai-center', '/providers/add', '/app/ai-center/providers/add'],
    ['files', '/?path=%2Fhome', '/app/files?path=%2Fhome'],
    ['my-network', '/add-friend?input=did%3Aweb%3Ax', '/app/my-network/add-friend?input=did%3Aweb%3Ax'],
    ['task-center', '/?taskid=1', '/taskcenter?taskid=1'],
    ['messagehub', '/?notify=n1', '/messagehub?notify=n1'],
    ['homestation', '/alice/post', '/homestation/alice/post'],
    ['aiworkspace', '/', '/workspace'],
  ]
  for (const [app, path, address] of cases) {
    assertEquals(systemAppAddress(app, path), address, `${app} ${path}`)
    assertEquals(systemAppPath(app, at(address)), path ?? '/', `${app} ${address}`)
  }
  assertEquals(appPath('', { a: undefined, b: null, c: '' }), '/', 'no parameters')
  assertEquals(appPath('x', { path: '/home/a b' }), '/x?path=%2Fhome%2Fa+b', 'parameters are encoded')
})

Deno.test('the system apps are the desktop built-ins that mean something without a desktop', () => {
  const ids = systemApps().map((app) => app.id)
  for (const id of ['files', 'settings', 'messagehub', 'preview', 'agent-guide']) assertEquals(ids.includes(id), true, id)
  assertEquals(ids.some(isWorkspaceAppId), false, 'no user data in the manifest')
  for (const id of ['diagnostics', 'demos', 'market', 'studio', 'docs', 'codeassistant', 'systest']) assertEquals(hasStandalonePage(id), false, id)
})

Deno.test('a window declaration survives the desktop manifest and back', () => {
  for (const app of systemApps()) {
    const declaration = windowDeclarationOf(app.manifest)
    assertEquals(sorted(readAppWindowDeclaration(declaration)), sorted(declaration), `${app.id} reads back`)
    assertEquals(windowDeclarationOf({ ...app.manifest, ...windowManifestOf(declaration) }), declaration, `${app.id} round trip`)
  }
})

function siteApp(declaration: unknown): AppDefinition {
  return {
    id: 'notes', iconKey: 'notes', labelKey: 'notes', summaryKey: '', accent: '', tier: 'sdk', webHosts: ['notes'],
    manifest: {
      allowClose: true, allowFullscreen: true, titleBarMode: 'system', placement: 'inplace',
      ...windowManifestOf(readAppWindowDeclaration(declaration)),
    },
  }
}

Deno.test('browser opening modes round trip and constrain desktop and phone preferences independently', () => {
  const cases = [
    [{}, 'desktop', 'tab', true],
    [{ mobile_browser_open: 'desktop' }, 'desktop', 'desktop', true],
    [{ desktop_browser_open: 'tab' }, 'tab', 'tab', true],
    [{ browser_open_modes: ['desktop'] }, 'desktop', 'desktop', false],
    [{ browser_open_modes: ['tab'] }, 'tab', 'tab', true],
    [{ browser_open_modes: ['desktop', 'tab'] }, 'desktop', 'tab', true],
    [{ browser_open_modes: ['tab', 'desktop'] }, 'desktop', 'tab', true],
    [{ browser_open_modes: ['desktop', 'tab'], desktop_browser_open: 'tab', mobile_browser_open: 'desktop' }, 'tab', 'desktop', true],
  ] as const
  for (const [fields, desktop, mobile, allowTab] of cases) {
    const app = siteApp(fields)
    const label = JSON.stringify(fields)
    assertEquals(browserSiteTarget(app, 'desktop'), desktop, `${label} desktop`)
    assertEquals(browserSiteTarget(app, 'mobile'), mobile, `${label} phone`)
    assertEquals(canOpenSiteTab(app), allowTab, `${label} tab action`)
    assertEquals(sorted(windowDeclarationOf(app.manifest)), sorted({ ...readAppWindowDeclaration({}), ...fields }), `${label} round trip`)
  }
})

Deno.test('apps without their own site never open a site tab, even when the declaration requests one', () => {
  for (const webHosts of [undefined, []]) {
    const app = { ...siteApp({ browser_open_modes: ['tab'] }), webHosts }
    assertEquals(browserSiteTarget(app, 'desktop'), undefined, 'desktop')
    assertEquals(browserSiteTarget(app, 'mobile'), undefined, 'phone')
    assertEquals(canOpenSiteTab(app), false, 'no tab action')
  }
})
