import {
  buildDesktopLayout,
  defaultSlots,
  desktopEntryTarget,
  desktopSeed,
  fileNameStem,
  parseDesktopEntry,
  resolveShortcutApp,
  sameDesktopEntries,
  shortcutRefForApp,
  shortcutText,
  uniqueFileName,
  type DesktopEntry,
} from '../../src/models/desktopFolder.ts'
import { withAccountBuiltins } from '../../src/app/backend-apps.ts'
import { invalidatePositions, resolveLayout, rowsForHeight } from '../../src/models/layout.ts'
import type { AppDefinition, LayoutState } from '../../src/models/ui.ts'

function assertEquals<T>(actual: T, expected: T, message: string) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
  }
}

const deadZone = { top: 0, bottom: 8, left: 5, right: 5 }
const grid = { cols: 12, rows: 8 }

function app(id: string, extra: Partial<AppDefinition> = {}): AppDefinition {
  return {
    id,
    iconKey: id,
    labelKey: id,
    summaryKey: '',
    accent: '',
    tier: 'system',
    manifest: {
      defaultMode: 'windowed', allowMinimize: true, allowMaximize: true, allowClose: true, allowFullscreen: false,
      mobileStatusBarMode: 'standard', titleBarMode: 'system', placement: 'inplace',
    },
    ...extra,
  }
}

const builtins = ['agent-guide', 'messagehub', 'my-network', 'aiworkspace', 'ai-center', 'homestation', 'files', 'app-service',
  'settings', 'users-agents', 'my-sn-account', 'task-center', 'preview', 'workflow', 'agent-browser'].map((id) => app(id))
// An installed App; Control Panel adds its shortcut when the install settings declare one.
const editor = app('editor.example.did@alice', { logicalAppId: 'editor.example.did' })
const editorShortcut = parseDesktopEntry({ name: 'Editor.lnk', kind: 'file', size: 1, mtime: 0, text: '{"app":"editor.example.did"}' })

function seedEntries(): DesktopEntry[] {
  return desktopSeed((_key, fallback) => fallback ?? _key)
    .map((item) => parseDesktopEntry({ name: item.name, kind: 'file', size: item.text.length, mtime: 0, text: item.text }))
}

function positionsOf(layout: LayoutState) {
  return Object.fromEntries(layout.pages.flatMap((page, index) => page.items.map((item) => [item.id, [index, item.x, item.y, item.w, item.h]])))
}

Deno.test('desktop entries: shortcuts, widgets, documents and folders', () => {
  assertEquals(parseDesktopEntry({ name: 'Files.lnk', kind: 'file', size: 1, mtime: 0, text: '{"app":"files"}' }),
    { name: 'Files.lnk', kind: 'app', app: 'files', raw: { app: 'files' } }, 'shortcut')
  assertEquals(parseDesktopEntry({ name: 'Notes.WIDGET', kind: 'file', size: 1, mtime: 0, text: '{"widget":"notepad","text":"hi"}' }).kind,
    'widget', 'widget, any case')
  // Content that is not understood leaves the plain file.
  assertEquals(parseDesktopEntry({ name: 'Broken.lnk', kind: 'file', size: 3, mtime: 5, text: 'bad' }),
    { name: 'Broken.lnk', kind: 'file', size: 3, mtime: 5 }, 'broken shortcut')
  assertEquals(parseDesktopEntry({ name: 'x.lnk', kind: 'file', size: 3, mtime: 5, text: '["files"]' }).kind, 'file', 'array is not a shortcut')
  assertEquals(parseDesktopEntry({ name: 'Projects', kind: 'dir', size: 0, mtime: 5 }).kind, 'folder', 'folder')
  assertEquals(parseDesktopEntry({ name: 'Old.lnk', kind: 'dir', size: 0, mtime: 5 }).kind, 'folder', 'a folder named .lnk')
})

Deno.test('shortcuts open a built-in id, an AppId or an instance id', () => {
  const apps = [...builtins, editor]
  assertEquals(resolveShortcutApp('files', apps), 'files', 'built-in')
  assertEquals(resolveShortcutApp('editor.example.did', apps), editor.id, 'AppId')
  assertEquals(resolveShortcutApp(editor.id, apps), editor.id, 'instance id')
  assertEquals(resolveShortcutApp('content-store', [app('content-store@a', { logicalAppId: 'content-store' })]), 'content-store@a', 'alias source')
  assertEquals(resolveShortcutApp('market', [app('content-store@a', { logicalAppId: 'content-store' })]), 'content-store@a', 'catalog alias')
  assertEquals(resolveShortcutApp('missing', apps), undefined, 'unknown app')
})

Deno.test('the seed: the clock, the getting-started note and the default shortcuts, one file each', () => {
  const seed = desktopSeed((key, fallback) => (key === 'desktop.guide.text' ? 'GUIDE' : fallback ?? key))
  assertEquals(seed.length, 14, 'item count')
  assertEquals(seed[0], { name: 'Clock.widget', text: '{\n  "widget": "clock"\n}\n' }, 'clock')
  assertEquals(JSON.parse(seed[1].text), { widget: 'notepad', text: 'GUIDE' }, 'note text')
  assertEquals(new Set(seed.map((item) => item.name.toLowerCase())).size, seed.length, 'names are unique')
  assertEquals(seed.slice(2).map((item) => JSON.parse(item.text).app), [
    'agent-guide', 'messagehub', 'homestation', 'agent-browser',
    'files', 'aiworkspace', 'ai-center', 'my-network',
    'settings', 'app-service', 'users-agents', 'my-sn-account',
  ], 'shortcut order')
  // Localized labels with separators stay one file name.
  assertEquals(fileNameStem('Users / Agents', 'x'), 'Users Agents', 'separator')
  assertEquals(fileNameStem('..', 'Fallback'), 'Fallback', 'dot name')
  assertEquals(uniqueFileName('Files', '.lnk', new Set(['files.lnk', 'Files (2).lnk'])), 'Files (3).lnk', 'numbering ignores case')
})

Deno.test('a device without saved positions shows the default arrangement', () => {
  const layout = buildDesktopLayout({
    entries: [...seedEntries(), editorShortcut], folderPath: '/home/alice/Desktop', apps: [...builtins, editor], formFactor: 'desktop', deadZone, positions: null, ...grid,
  })
  const at = positionsOf(layout)
  assertEquals(at['Clock.widget'], [0, 0, 0, 2, 1], 'clock')
  assertEquals(at['Getting Started.widget'], [0, 0, 1, 2, 3], 'note')
  assertEquals([at['My Agent.lnk'], at['MessageHub.lnk'], at['HomeStation.lnk'], at['Agent Browser.lnk']],
    [[0, 2, 0, 1, 1], [0, 3, 0, 1, 1], [0, 4, 0, 1, 1], [0, 5, 0, 1, 1]], 'row 1')
  assertEquals([at['Files.lnk'], at['AI Workspace.lnk'], at['AI Center.lnk'], at['My Network.lnk']],
    [[0, 2, 1, 1, 1], [0, 3, 1, 1, 1], [0, 4, 1, 1, 1], [0, 5, 1, 1, 1]], 'row 2')
  assertEquals([at['Settings.lnk'], at['App Service.lnk'], at['Users & Agents.lnk']],
    [[0, 2, 2, 1, 1], [0, 3, 2, 1, 1], [0, 4, 2, 1, 1]], 'row 3')
  assertEquals(at['My SN Account.lnk'], [0, 5, 2, 1, 1], 'last slot in row 3')
  assertEquals(at['Editor.lnk'], [0, 2, 3, 1, 1], 'additional shortcuts below the defaults')
  assertEquals(layout.pages.length, 1, 'one screen')
  // Default items carry their slot (column-major on the desktop grid) and order.
  const messageHub = layout.pages[0].items.find((item) => item.id === 'MessageHub.lnk')
  assertEquals([messageHub?.slotIndex, messageHub?.preferredPage, messageHub?.placementType, typeof messageHub?.seq],
    [3 * grid.rows, 0, 'auto', 'number'], 'slot fields')
})

Deno.test('only an owner with an SN has My SN Account, and existing desktops gain no shortcut', () => {
  const seed = seedEntries()
  const old = seed.filter(entry => desktopEntryTarget(entry) !== 'app:my-sn-account')
  for (const zoneOwner of [false, true]) for (const hasSn of [undefined, false, true]) {
    const apps = withAccountBuiltins(builtins, { zoneOwner, hasSn, agentGuide: true })
    const shown = zoneOwner && hasSn === true
    assertEquals(apps.some(a => a.id === 'my-sn-account'), shown, 'catalog visibility')
    const desktop = (entries: DesktopEntry[]) => positionsOf(buildDesktopLayout({
      entries, apps, folderPath: '/d', formFactor: 'desktop', deadZone, positions: null, ...grid,
    }))
    assertEquals('My SN Account.lnk' in desktop(seed), shown, 'shortcut visibility')
    assertEquals('My SN Account.lnk' in desktop(old), false, 'preserve old desktop')
  }
})

Deno.test('missing apps leave no gap; shortcuts to them stay hidden', () => {
  // A limited account has no Jarvis guide, and the shortcut's App is not installed.
  const apps = builtins.filter((entry) => entry.id !== 'agent-guide')
  const layout = buildDesktopLayout({ entries: [...seedEntries(), editorShortcut], folderPath: '/d', apps, formFactor: 'desktop', deadZone, positions: null, ...grid })
  const at = positionsOf(layout)
  assertEquals(at['My Agent.lnk'], undefined, 'hidden shortcut')
  assertEquals(at['Editor.lnk'], undefined, 'hidden shortcut to an App that is not installed')
  assertEquals(at['MessageHub.lnk'], [0, 2, 0, 1, 1], 'row closes up')
  assertEquals(at['Files.lnk'], [0, 2, 1, 1, 1], 'the next row stays')
})

Deno.test('saved positions win; new items are appended; documents point into the folder', () => {
  const first = buildDesktopLayout({ entries: seedEntries(), folderPath: '/home/alice/Desktop', apps: builtins, formFactor: 'desktop', deadZone, positions: null, ...grid })
  const moved: LayoutState = {
    ...first,
    pages: first.pages.map((page) => ({ ...page, items: page.items.map((item) => (item.id === 'Agent Browser.lnk' ? { ...item, x: 9, y: 5 } : item)) })),
  }
  const entries = [
    ...seedEntries().filter((entry) => entry.name !== 'Files.lnk'),
    parseDesktopEntry({ name: 'photo.jpg', kind: 'file', size: 10, mtime: 1 }),
  ]
  const next = buildDesktopLayout({ entries, folderPath: '/home/alice/Desktop/', apps: builtins, formFactor: 'desktop', deadZone, positions: moved, ...grid })
  const at = positionsOf(next)
  assertEquals(at['Agent Browser.lnk'], [0, 9, 5, 1, 1], 'kept its place')
  assertEquals(at['Files.lnk'], undefined, 'deleted file is gone')
  assertEquals(at['photo.jpg'], [0, undefined, undefined, 1, 1], 'new item is placed later')
  const photo = next.pages[0].items.find((item) => item.id === 'photo.jpg')
  assertEquals(photo?.type === 'file' ? photo.path : null, '/home/alice/Desktop/photo.jpg', 'document path')
})

Deno.test('a phone places the same shortcut rows below the side-by-side note and clock', () => {
  const entries = seedEntries()
  const slots = defaultSlots('mobile', [...entries, editorShortcut].map(desktopEntryTarget))
  assertEquals(slots.get('app:my-sn-account'), { target: 'app:my-sn-account', page: 0, x: 2, y: 1 }, 'under the clock')
  const shortcuts = entries.filter((entry) => entry.kind === 'app' && entry.app !== 'my-sn-account')
  shortcuts.forEach((entry, index) => {
    const target = desktopEntryTarget(entry)
    assertEquals(slots.get(target), { target, page: 0, x: index % 4, y: 2 + Math.floor(index / 4) }, target)
  })
  assertEquals(slots.get('widget:notepad'), { target: 'widget:notepad', page: 0, x: 0, y: 0, w: 2, h: 2 }, 'note on the left')
  assertEquals(slots.get('widget:clock'), { target: 'widget:clock', page: 0, x: 2, y: 0, w: 2, h: 1 }, 'clock on the right')
  assertEquals(slots.get('app:editor.example.did'), { target: 'app:editor.example.did', page: 0, x: 3, y: 4 }, 'after the defaults')
  assertEquals([...slots.values()].every((slot) => slot.page === 0 && slot.x < 4 && slot.y < 5), true, 'one screen')
})

Deno.test('short phones fit five rows when possible and preserve shortcut order across pages', () => {
  assertEquals(rowsForHeight(464, 'medium', true), 5, 'compact phone')
  assertEquals(rowsForHeight(464, 'large', true), 3, 'large icons keep their spacing')
  const rows = rowsForHeight(450, 'medium', true)
  assertEquals(rows, 4, 'not enough space for five rows')
  const layout = buildDesktopLayout({
    entries: [...seedEntries(), editorShortcut].reverse(), folderPath: '/d', apps: [...builtins, editor],
    formFactor: 'mobile', deadZone, positions: null, cols: 4, rows,
  })
  const at = positionsOf(resolveLayout(invalidatePositions(layout, 4, rows), 4, rows))
  assertEquals(at['My Network.lnk'], [0, 3, 3, 1, 1], 'last on the first page')
  assertEquals(at['Settings.lnk'], [1, 0, 0, 1, 1], 'first on the next page')
  assertEquals(at['App Service.lnk'], [1, 1, 0, 1, 1], 'second')
  assertEquals(at['Users & Agents.lnk'], [1, 2, 0, 1, 1], 'third')
  assertEquals(at['Editor.lnk'], [1, 3, 0, 1, 1], 'extras last')
})

Deno.test('an empty layout from standalone Settings uses the phone home grid and account permissions', () => {
  const positions: LayoutState = { version: 1, formFactor: 'mobile', deadZone, pages: [{ id: 'mobile-page-1', items: [] }] }
  const layout = buildDesktopLayout({
    entries: seedEntries(), folderPath: '/d', apps: builtins.filter((entry) => entry.id !== 'agent-guide'),
    formFactor: 'mobile', deadZone, positions, cols: 4, rows: 6,
  })
  const at = positionsOf(layout)
  assertEquals(at['MessageHub.lnk'], [0, 0, 2, 1, 1], 'first visible app')
  assertEquals(at['Files.lnk'], [0, 0, 3, 1, 1], 'second row')
  assertEquals(at['Users & Agents.lnk'], [0, 2, 4, 1, 1], 'third row')
})

Deno.test('listings compare by content', () => {
  const a = seedEntries()
  const b = seedEntries()
  assertEquals(sameDesktopEntries(a, b), true, 'same')
  const edited = b.map((entry) => (entry.kind === 'widget' && entry.widget === 'notepad' ? { ...entry, raw: { ...entry.raw, text: 'x' } } : entry))
  assertEquals(sameDesktopEntries(a, edited), false, 'note text changed')
})

Deno.test('workspace shortcuts preserve one target, including its Zone, and never open a conflicting AppId', () => {
  const ws = { workspaceId: 'ws_2612a0b3' }
  const local = app('aiws-2612a0b3', { workspace: ws })
  const joined = app('aiws-2612a0b3.example.test', { workspace: { ...ws, zoneHost: 'example.test' } })
  const conflicting = app(local.id + '@alice', { logicalAppId: local.id })
  const apps = [...builtins, local, joined]
  for (const item of [local, joined]) {
    assertEquals(resolveShortcutApp(item.id, apps), item.id, 'each target resolves to its own id')
    assertEquals(JSON.parse(shortcutText(shortcutRefForApp(item))), { app: item.id }, 'no URL, launch path, canvas or session')
  }
  assertEquals(resolveShortcutApp('aiworkspace', apps), 'aiworkspace', 'the list retains its shortcut')
  assertEquals(resolveShortcutApp(local.id, [joined, conflicting]), undefined, 'neither a joined workspace nor an installed app')
  assertEquals(resolveShortcutApp(local.id, [app(local.id)]), undefined, 'a conflicting exact installed id')
  assertEquals(shortcutRefForApp(conflicting), conflicting.id, 'a conflicting installed app keeps its instance')
  assertEquals(resolveShortcutApp(local.id, [app(local.id, { workspace: joined.workspace })]), undefined, 'the target must match')
  assertEquals(resolveShortcutApp(local.id, [{ ...local, workspaceRevoked: true }]), undefined, 'a revoked open window is not launchable')
})

Deno.test('workspace shortcut positions survive a late listing, rename and loss of access', () => {
  const id = 'aiws-2612a0b3'
  const entry = parseDesktopEntry({ name: 'Trip.lnk', kind: 'file', size: 1, mtime: 0, text: shortcutText(id) })
  const positions: LayoutState = {
    version: 1, formFactor: 'desktop', deadZone,
    pages: [
      { id: 'p1', items: [] },
      { id: 'p2', items: [{ type: 'app', appId: id, id: entry.name, x: 6, y: 2, w: 1, h: 1 }] },
    ],
  }
  const build = (positions: LayoutState, apps: AppDefinition[]) => buildDesktopLayout({
    entries: [entry], folderPath: '/d', apps, formFactor: 'desktop', deadZone, positions, ...grid,
  })
  const pending = build(positions, builtins)
  const ready = build(pending, [...builtins, app(id, { workspace: { workspaceId: 'ws_2612a0b3' }, text: { title: 'Renamed' } })])
  for (const layout of [pending, ready, build(ready, builtins)]) {
    assertEquals(positionsOf(layout)['Trip.lnk'], [1, 6, 2, 1, 1], 'position is keyed by the file name')
  }
})

Deno.test('desktop object names reserve UTF-8 bytes for the extension and number', () => {
  const stem = '旅'.repeat(80) + '🗺️行程'.repeat(50)
  const names = new Set<string>()
  for (let i = 1; i <= 102; i++) {
    const name = uniqueFileName(stem, '.lnk', names)
    const suffix = i === 1 ? '.lnk' : ` (${i}).lnk`
    assertEquals(name.endsWith(suffix), true, 'retained the whole suffix')
    assertEquals(new TextEncoder().encode(name).length <= 255, true, 'fits Control Panel')
    assertEquals(new TextDecoder().decode(new TextEncoder().encode(name)), name, 'no broken code point')
    names.add(name)
  }
})
