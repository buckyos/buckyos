/**
 * The addresses of the system apps' own pages, their pages and the launches those stand for, and the list of apps.
 *   deno test --no-check -A --node-modules-dir=manual --unstable-sloppy-imports tests/datamodel/system-apps.test.ts
 */
import { readAppWindowDeclaration } from 'buckyos/open-app'
import { appPath, systemAppAddress, systemAppPath } from '../../src/app/standalone/address.ts'
import { hasStandalonePage, systemApps } from '../../src/app/standalone/catalog.ts'
import { windowDeclarationOf, windowManifestOf } from '../../src/app/windowDeclaration.ts'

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
  for (const id of ['diagnostics', 'demos', 'market', 'studio', 'docs', 'codeassistant', 'systest']) assertEquals(hasStandalonePage(id), false, id)
})

Deno.test('a window declaration survives the desktop manifest and back', () => {
  for (const app of systemApps()) {
    const declaration = windowDeclarationOf(app.manifest)
    assertEquals(sorted(readAppWindowDeclaration(declaration)), sorted(declaration), `${app.id} reads back`)
    assertEquals(windowDeclarationOf({ ...app.manifest, ...windowManifestOf(declaration) }), declaration, `${app.id} round trip`)
  }
})

import { isWorkspaceAppId, normalizeZoneHost, workspaceAppId, workspaceApps, workspaceCoverPreview, workspaceIdFromAppId, workspaceTarget } from '../../src/shared/workspaceApps.ts'

Deno.test('workspace launcher identities use the short host label, scoped to the joined zone', () => {
  for (const id of ['ws_0001a0b3', 'ws_9912zzzz', 'ws_26120000']) {
    const label = workspaceAppId(id)!
    assertEquals(workspaceIdFromAppId(label), id, 'local roundtrip')
    const joined = workspaceAppId(id, ' Team.Example. ')!
    assertEquals(joined, label + '.team.example', 'normalized host')
    assertEquals(workspaceTarget(joined), { workspaceId: id, zoneHost: 'team.example' }, 'remote roundtrip')
    assertEquals(workspaceIdFromAppId(joined), null, 'foreign label is never a local workspace')
  }
  for (const id of ['aiws-2613a0b3', 'aiws-2600a0b3', 'aiws-2612A0b3', 'aiws-2612a0b3.', 'aiws-2612a0b3?entry=x', 'aiworkspace', 'aiws-2612a0b3.Evil']) {
    assertEquals(isWorkspaceAppId(id), false, id)
  }
  for (const host of ['', 'a..b', '-abc', 'https://site', 'a/b', 'a@b', 'a:8080', 'a#b', 'a'.repeat(64)]) {
    assertEquals(normalizeZoneHost(host), null, host)
  }
})

Deno.test('workspace app entries require visible directory rows and do not override installed or system ids', () => {
  const local = { workspace_id: 'ws_2612a0b3', title: 'Notes', owner_principal: 'other' }
  const joined = { ...local, zone_host: 'example.org' }
  const apps = workspaceApps([local, local, joined], [joined, local, { ...joined, zone_host: 'bad?x' }], [])
  assertEquals(apps.map(app => app.id), ['aiws-2612a0b3', 'aiws-2612a0b3.example.org'], 'duplicate and invalid rows')
  assertEquals(apps[0].title !== apps[1].title, true, 'distinguishable names')
  assertEquals(workspaceApps([{ ...local, title: 'New' }], [], [])[0].color, apps[0].color, 'stable color')
  assertEquals(workspaceApps([local], [joined], apps.map(app => app.id)), [], 'collisions')
  assertEquals(systemApps().some(app => isWorkspaceAppId(app.id)), false, 'no user data in the manifest')
  assertEquals(workspaceCoverPreview({ ...local, cover_preview: 'https://other/track' }), undefined, 'external icons are ignored')
  assertEquals(workspaceCoverPreview({ ...local, cover_preview: 'data:image/jpeg;base64,AA==' }), 'data:image/jpeg;base64,AA==', 'inline thumbnail')
})
