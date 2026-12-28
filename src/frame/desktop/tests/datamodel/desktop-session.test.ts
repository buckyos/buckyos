import { inferDeviceType, resolveDeviceType, type DeviceSignals } from '../../src/desktop/session/deviceType.ts'
import { legacyLayoutSeed } from '../../src/desktop/session/legacy.ts'
import {
  appearanceModel,
  arrangementOf,
  arrangementPositions,
  layoutModel,
  mergeState,
  taskbarModel,
  type ArrangedItem,
  type SessionLayout,
} from '../../src/desktop/session/model.ts'
import { SessionSync, sessionRecordKey, type SessionScope, type SessionSyncIo } from '../../src/desktop/session/sync.ts'
import { DesktopApiError, DesktopStateConflict, type DesktopStateRead } from '@buckyos/desktop-shared/controlPanel/desktopState'
import { buildDesktopLayout, parseDesktopEntry } from '../../src/models/desktopFolder.ts'
import { layoutStorageKey } from '../../src/models/layout.ts'
import type { AppDefinition, LayoutState } from '../../src/models/ui.ts'

function plain(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(plain)
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).filter(([, part]) => part !== undefined).sort(([a], [b]) => a.localeCompare(b)).map(([key, part]) => [key, plain(part)]))
  }
  return value
}

function equal(actual: unknown, expected: unknown, what: string) {
  const [a, b] = [JSON.stringify(plain(actual)), JSON.stringify(plain(expected))]
  if (a !== b) throw new Error(`${what}\nexpected ${b}\nreceived ${a}`)
}

const byId = (items: readonly ArrangedItem[]) => [...items].sort((a, b) => a.id.localeCompare(b.id))

class MemoryStorage {
  private data = new Map<string, string>()
  full = false
  getItem(key: string) { return this.data.get(key) ?? null }
  setItem(key: string, value: string) {
    if (this.full) throw new Error('quota')
    this.data.set(key, value)
  }
  removeItem(key: string) { this.data.delete(key) }
}

function onDevice(storage = new MemoryStorage()) {
  ;(globalThis as { window?: unknown }).window = { localStorage: storage }
  return storage
}

class Account {
  private states = new Map<string, { value: unknown; revision: number }>()
  private counters = new Map<string, number>()
  writes: string[] = []
  offline = false
  legacy = false
  lostReplies = 0

  private read(id: string): DesktopStateRead<unknown> {
    const state = this.states.get(id)
    return { value: state ? structuredClone(state.value) : null, exists: Boolean(state), revision: String(state?.revision ?? 0) }
  }

  get(type: string, key: string) { return this.states.get(`${type}/${key}`)?.value }

  put(type: string, key: string, value: unknown) {
    const id = `${type}/${key}`
    const revision = (this.counters.get(id) ?? 0) + 1
    this.counters.set(id, revision)
    this.states.set(id, { value: structuredClone(value), revision })
  }

  remove(type: string, key: string) {
    const id = `${type}/${key}`
    this.counters.set(id, (this.counters.get(id) ?? 0) + 1)
    this.states.delete(id)
  }

  io: SessionSyncIo = {
    read: async (scope, key) => {
      if (this.offline) throw new DesktopApiError(0, 'offline')
      const read = this.read(`${scope.type}/${key}`)
      if (this.legacy) delete read.revision
      return read
    },
    write: async (scope, key, value, revision) => {
      if (this.offline) throw new DesktopApiError(0, 'offline')
      const id = `${scope.type}/${key}`
      const current = this.read(id)
      if (current.revision !== revision) throw new DesktopStateConflict(current)
      this.put(scope.type, key, value)
      this.writes.push(id)
      if (this.lostReplies-- > 0) throw new DesktopApiError(0, 'timeout')
      return this.read(id)
    },
  }
}

const alicePhone: SessionScope = { zone: 'home.zone', user: 'alice', type: 'phone' }
const item = (id: string, page: number, x?: number, y?: number): ArrangedItem => ({ id, type: 'app', page, ...(x === undefined ? {} : { x, y }) })
const layout = (parts: Partial<SessionLayout> = {}): SessionLayout => ({ v: 1, reset: 0, ...parts })

function engine(account: Account, scope = alicePhone, options: ConstructorParameters<typeof SessionSync>[3] = {}) {
  const shown: string[] = []
  const sync = new SessionSync(scope, account.io, (key) => shown.push(key), options)
  return { sync, shown }
}

Deno.test('the kind of device comes from the host, the device and the screen, never from the window', () => {
  const signals = (patch: Partial<DeviceSignals>): DeviceSignals => ({ container: 'browser', userAgent: 'Mozilla/5.0 (X11; Linux x86_64)', touchPoints: 0, mouse: true, shortSide: 1080, ...patch })
  const type = (patch: Partial<DeviceSignals>) => inferDeviceType(signals(patch)).type
  equal(type({}), 'pc', 'a desktop browser')
  equal(type({ touchPoints: 10 }), 'pc', 'a PC with a touch screen still has a mouse')
  equal(type({ userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)', touchPoints: 5, mouse: false, shortSide: 820 }), 'pad', 'an iPad asking for desktop sites')
  equal(type({ userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)' }), 'pc', 'a Mac')
  equal(type({ userAgent: 'Mozilla/5.0 (Linux; Android 14; Pixel Tablet)', touchPoints: 5, mouse: false, shortSide: 800 }), 'pad', 'an Android tablet')
  equal(type({ userAgent: 'Mozilla/5.0 (X11; Linux x86_64)', touchPoints: 5, mouse: false, shortSide: 800 }), 'pad', 'an Android tablet asking for desktop sites')
  equal(type({ userAgent: 'Mozilla/5.0 (X11; GNU/Linux) Chromium/109 Tesla/2024.44', touchPoints: 1, mouse: false, shortSide: 1200 }), 'pad', 'a car screen')
  equal(type({ userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)', touchPoints: 5, mouse: false, shortSide: 430 }), 'phone', 'an iPhone, upright or on its side')
  equal(type({ userAgent: 'Mozilla/5.0 (Linux; Android 14; Pixel 8) Mobile', touchPoints: 5, mouse: false, shortSide: 412 }), 'phone', 'an Android phone on its side')
  equal(inferDeviceType(signals({ container: 'desktop-app', touchPoints: 10, mouse: false })), { type: 'pc', source: 'host' }, 'the desktop client says so')
  equal(type({ container: 'mobile-app', shortSide: 390 }), 'phone', 'the phone client on a phone')
  equal(type({ container: 'mobile-app', shortSide: 834 }), 'pad', 'the phone client on a tablet')
  equal(resolveDeviceType('pad', signals({})), { type: 'pad', source: 'manual' }, 'the user picked one')
  equal(resolveDeviceType('auto', signals({})), { type: 'pc', source: 'auto' }, 'back to automatic')
})

Deno.test('stored desktops are checked part by part, and a newer format is left alone', () => {
  equal(layoutModel.read({ v: 2, reset: 1, desktop: [] }), null, 'a newer layout')
  equal(taskbarModel.read('pinned'), null, 'not an object')
  equal(
    layoutModel.read({
      v: 1, reset: 3, why: 'restore', later: true,
      desktop: [
        { id: 'Files.lnk', type: 'app', page: 0, x: 2, y: 1, w: 9, h: 9 },
        { id: 'Files.lnk', type: 'app', page: 1 },
        { id: 'Note.widget', type: 'widget', page: 0, x: 0, y: 0, w: 2, h: 3 },
        { id: 'Sizeless.widget', type: 'widget', page: 0 },
        { id: 'plan.md', type: 'file', page: 1, x: 4 },
        { id: '', type: 'app', page: 0 },
        { id: 'Odd.lnk', type: 'game', page: 0 },
        { id: 'Far.lnk', type: 'app', page: -1 },
      ],
      mobile: 'none',
    }),
    { v: 1, reset: 3, why: 'restore', desktop: [{ id: 'Files.lnk', type: 'app', page: 0, x: 2, y: 1 }, { id: 'Note.widget', type: 'widget', page: 0, x: 0, y: 0, w: 2, h: 3 }, { id: 'plan.md', type: 'file', page: 1 }] },
    'layout',
  )
  equal(taskbarModel.read({ v: 1, pinned: 'yes', apps: ['files', 7, 'files', 'settings'] }), { v: 1, apps: ['files', 'settings'] }, 'taskbar')
  equal(appearanceModel.read({ v: 1, iconSize: 'huge' }), { v: 1 }, 'no override')
  equal(appearanceModel.read({ v: 1, iconSize: 'large', wallpaper: { fit: 'tile', image: { ref: 'http://elsewhere/a.jpg' } } })?.wallpaper?.image, null, 'a picture outside the account is none')
})

Deno.test('changes to different parts merge; the same part changed twice is a conflict; a reset replaces what is older', () => {
  const base = layout({ desktop: [item('a', 0, 0, 0)], mobile: [item('a', 0, 0, 0)] })
  const local = layout({ desktop: [item('a', 0, 3, 0)], mobile: base.mobile })
  const remote = layout({ desktop: base.desktop, mobile: [item('a', 1)] })
  equal(mergeState(layoutModel, base, local, remote), { value: layout({ desktop: local.desktop, mobile: remote.mobile }), mine: layout({ desktop: local.desktop, mobile: remote.mobile }), conflicts: [] }, 'both kept')
  const clash = layout({ desktop: [item('a', 0, 5, 5)], mobile: base.mobile })
  const merged = mergeState(layoutModel, base, local, clash)
  equal(merged.conflicts, ['desktop'], 'the wide arrangement clashes')
  equal([merged.value.desktop, merged.mine.desktop], [clash.desktop, local.desktop], 'both are kept to choose from')
  equal(mergeState(layoutModel, base, local, layout({ desktop: local.desktop, mobile: base.mobile })).conflicts, [], 'the same change twice')
  equal(mergeState(layoutModel, base, local, layout({ reset: 1, why: 'restore' })).value, layout({ reset: 1, why: 'restore' }), 'a reset elsewhere wins over an older arrangement')
  equal(mergeState(layoutModel, base, layout({ reset: 1 }), clash).value, layout({ reset: 1 }), 'a reset here wins over a change made before it')
  equal(mergeState(taskbarModel, { v: 1, apps: ['a'] }, { v: 1, apps: ['a'], pinned: true }, { v: 1, apps: ['a', 'b'] }).value, { v: 1, apps: ['a', 'b'], pinned: true }, 'pinning and the pinned apps are separate')
  equal(mergeState(appearanceModel, { v: 1, iconSize: 'large' }, { v: 1 }, { v: 1, iconSize: 'large' }).value, { v: 1 }, 'an override cleared here is cleared')
})

function folderApp(id: string): AppDefinition {
  return {
    id, iconKey: id, labelKey: id, summaryKey: '', accent: '', tier: 'system',
    manifest: { defaultMode: 'windowed', allowMinimize: true, allowMaximize: true, allowClose: true, allowFullscreen: false, mobileStatusBarMode: 'standard', titleBarMode: 'system', placement: 'inplace' },
  }
}

const deadZone = { top: 0, bottom: 0, left: 0, right: 0 }
const file = (name: string, text?: string) => parseDesktopEntry({ name, kind: 'file', size: text?.length ?? 9, mtime: 1, text })
const shortcut = (name: string, app: string) => file(`${name}.lnk`, JSON.stringify({ app }))

function shownLayout(entries: ReturnType<typeof file>[], apps: string[], saved: ArrangedItem[] | undefined): LayoutState {
  return buildDesktopLayout({
    entries, folderPath: '/home/alice/Desktop', apps: apps.map(folderApp), formFactor: 'desktop', deadZone,
    positions: arrangementPositions(saved, 'desktop', deadZone), cols: 12, rows: 8,
  })
}

Deno.test('an arrangement holds references and cells only, and survives items that are away for a while', () => {
  const entries = [shortcut('Files', 'files'), shortcut('Paint', 'paint'), file('Note.widget', JSON.stringify({ widget: 'notepad', text: 'a long note' })), file('plan.md')]
  const saved: ArrangedItem[] = [
    { id: 'Note.widget', type: 'widget', page: 0, x: 0, y: 0, w: 3, h: 2 },
    { id: 'Files.lnk', type: 'app', page: 0, x: 5, y: 2 },
    { id: 'Paint.lnk', type: 'app', page: 1, x: 1, y: 1 },
    { id: 'plan.md', type: 'file', page: 0 },
  ]
  const full = shownLayout(entries, ['files', 'paint'], saved)
  equal(byId(arrangementOf(full, saved)), byId(saved), 'what was saved comes back unchanged')
  equal(JSON.stringify(arrangementOf(full)).includes('a long note'), false, 'no widget content')

  const withoutPaint = shownLayout(entries, ['files'], saved)
  equal(withoutPaint.pages.flatMap((page) => page.items.map((entry) => entry.id)).includes('Paint.lnk'), false, 'an app that is not available is not shown')
  equal(byId(arrangementOf(withoutPaint, saved, (id) => entries.some((entry) => entry.name === id))), byId(saved), 'its place is kept while its file is there')
  equal(byId(arrangementOf(shownLayout([], [], saved), saved)), byId(saved), 'a listing that could not be taken removes nothing')

  const renamed = entries.map((entry) => (entry.name === 'Files.lnk' ? shortcut('Documents', 'files') : entry))
  const afterRename = shownLayout(renamed, ['files', 'paint'], saved)
  const renamedItem = afterRename.pages.flatMap((page) => page.items).find((entry) => entry.id === 'Documents.lnk')
  equal([renamedItem?.x, renamedItem?.y], [undefined, undefined], 'a renamed file is a new item, appended')
  equal(byId(arrangementOf(afterRename, saved, (id) => renamed.some((entry) => entry.name === id))).map((entry) => entry.id), ['Documents.lnk', 'Note.widget', 'Paint.lnk', 'plan.md'], 'and the old name is dropped once the folder is known not to have it')

  const recreated = entries.map((entry) => (entry.name === 'plan.md' ? parseDesktopEntry({ name: 'plan.md', kind: 'dir', size: 0, mtime: 2 }) : entry))
  const again = shownLayout(recreated, ['files', 'paint'], [...saved.slice(0, 3), { id: 'plan.md', type: 'file', page: 1, x: 3, y: 3 }])
  equal(again.pages[1].items.find((entry) => entry.id === 'plan.md')?.x, 3, 'a file made again under its name takes the saved place')
  equal(shownLayout(entries, ['files', 'paint'], [{ id: 'Note.widget', type: 'app', page: 1, x: 4, y: 4 }]).pages[0].items.find((entry) => entry.id === 'Note.widget')?.x, undefined, 'but not the place of another kind of item')
})

Deno.test('a change is kept on the device first, sent once, and found again after a reload without the network', async () => {
  const account = new Account()
  const storage = onDevice()
  const first = engine(account)
  await first.sync.refresh(true)
  equal(first.sync.getStatus().state, 'synced', 'nothing to send')

  account.offline = true
  first.sync.change('taskbar', { v: 1, pinned: true })
  equal(JSON.parse(storage.getItem(sessionRecordKey(alicePhone, 'taskbar'))!).pending, { v: 1, pinned: true }, 'on the device before any request')
  await first.sync.flush()
  equal([first.sync.getStatus().state, first.sync.getStatus().pending], ['local', ['taskbar']], 'saved on this device only')
  first.sync.stop()

  account.put('phone', 'appearance', { v: 1, iconSize: 'large' })
  account.put('phone', 'taskbar', { v: 1, apps: ['files'] })
  account.offline = false
  const second = engine(account)
  equal(second.sync.value('taskbar'), { v: 1, pinned: true }, 'shown after the reload')
  await second.sync.refresh(true)
  equal(account.get('phone', 'taskbar'), { v: 1, apps: ['files'], pinned: true }, 'both changes are in the account')
  equal(second.sync.value('appearance'), { v: 1, iconSize: 'large' }, 'the other device\'s setting is shown here')
  equal(second.shown, ['taskbar', 'appearance'], 'what changed on screen')
  equal(second.sync.getStatus().state, 'synced', 'synced')
  const writes = account.writes.length
  await second.sync.refresh(true)
  second.sync.stop()
  const third = engine(account)
  await third.sync.refresh(true)
  third.sync.stop()
  equal(account.writes.length, writes, 'nothing is written again')
})

Deno.test('two devices starting at once create one desktop; an old arrangement is offered only where none was ever made', async () => {
  const account = new Account()
  const seedOf = (x: number) => ({ seed: { layout: () => layout({ mobile: [item('Files.lnk', 0, x, 0)] }) } })
  const a = onDevice()
  const first = engine(account, alicePhone, seedOf(1))
  const b = onDevice()
  const second = engine(account, alicePhone, seedOf(2))
  onDevice(a)
  await first.sync.refresh(true)
  onDevice(b)
  await second.sync.refresh(true)
  equal(account.writes, ['phone/layout'], 'created once')
  equal(second.sync.value('layout'), layout({ mobile: [item('Files.lnk', 0, 1, 0)] }), 'the second device takes what the first made')
  equal(JSON.parse(b.getItem(sessionRecordKey(alicePhone, 'layout'))!).seeded, 'remote', 'and records that its own was not used')
  equal(JSON.parse(a.getItem(sessionRecordKey(alicePhone, 'layout'))!).seeded, 'local', 'the first records that its own was')
  first.sync.stop()
  second.sync.stop()

  account.put('phone', 'layout', layout({ reset: 1, why: 'restore' }))
  onDevice()
  const late = engine(account, alicePhone, seedOf(3))
  await late.sync.refresh(true)
  equal(late.sync.value('layout'), layout({ reset: 1, why: 'restore' }), 'a reset desktop is not filled from an old device')
  late.sync.stop()
})

Deno.test('the same part moved on two devices is kept twice until the user picks one', async () => {
  const account = new Account()
  account.put('phone', 'layout', layout({ mobile: [item('Files.lnk', 0, 0, 0)] }))
  const a = onDevice()
  const first = engine(account)
  await first.sync.refresh(true)
  const b = onDevice()
  const second = engine(account)
  await second.sync.refresh(true)

  onDevice(a)
  first.sync.change('layout', layout({ mobile: [item('Files.lnk', 0, 1, 0)] }))
  onDevice(b)
  second.sync.change('layout', layout({ mobile: [item('Files.lnk', 0, 2, 0)], desktop: [item('Files.lnk', 0, 4, 4)] }))
  onDevice(a)
  await first.sync.flush()
  onDevice(b)
  await second.sync.flush()
  equal([second.sync.getStatus().state, second.sync.getStatus().conflicts], ['conflict', ['layout']], 'a conflict')
  equal(second.sync.value('layout').mobile, [item('Files.lnk', 0, 2, 0)], 'this device still shows its own')
  equal(second.sync.remote('layout')?.mobile, [item('Files.lnk', 0, 1, 0)], 'and has the other one')
  equal(account.get('phone', 'layout'), layout({ mobile: [item('Files.lnk', 0, 1, 0)] }), 'nothing was overwritten')
  await second.sync.refresh(true)
  equal(account.writes.length, 1, 'and nothing is until the user chose')

  second.sync.resolve('layout', 'remote')
  await second.sync.flush()
  equal(account.get('phone', 'layout'), layout({ mobile: [item('Files.lnk', 0, 1, 0)], desktop: [item('Files.lnk', 0, 4, 4)] }), 'the other arrangement, with what only this device changed')
  equal(second.sync.getStatus().state, 'synced', 'settled')

  onDevice(a)
  first.sync.change('layout', layout({ mobile: [item('Files.lnk', 0, 7, 7)] }))
  onDevice(b)
  second.sync.change('layout', { ...second.sync.value('layout'), mobile: [item('Files.lnk', 0, 3, 3)] })
  await second.sync.flush()
  onDevice(a)
  await first.sync.flush()
  equal(first.sync.getStatus().state, 'conflict', 'again, the other way round')
  first.sync.resolve('layout', 'local')
  await first.sync.flush()
  equal((account.get('phone', 'layout') as SessionLayout).mobile, [item('Files.lnk', 0, 7, 7)], 'keeping this device\'s writes it over the newest version')
  first.sync.stop()
  second.sync.stop()
})

Deno.test('a lost reply is settled by reading back, and an old reply clears only what it confirmed', async () => {
  const account = new Account()
  onDevice()
  const { sync } = engine(account)
  await sync.refresh(true)
  account.lostReplies = 1
  sync.change('taskbar', { v: 1, apps: ['files'] })
  await sync.flush()
  equal([account.writes.length, sync.getStatus().state], [1, 'local'], 'written, but the device does not know')
  await sync.refresh(true)
  equal([account.writes.length, sync.getStatus().state], [1, 'synced'], 'read back and confirmed, not written twice')

  let release = () => {}
  const held = new Promise<void>((resolve) => { release = resolve })
  const write = account.io.write
  account.io.write = async (...args) => {
    const reply = await write(...args)
    await held
    return reply
  }
  sync.change('taskbar', { v: 1, apps: ['files', 'settings'] })
  const sending = sync.flush()
  await new Promise((resolve) => setTimeout(resolve, 0))
  account.io.write = write
  sync.change('taskbar', { v: 1, apps: ['files', 'settings', 'paint'] })
  release()
  await sending
  equal(account.get('phone', 'taskbar'), { v: 1, apps: ['files', 'settings', 'paint'] }, 'the later change follows the earlier one')
  equal([account.writes.length, sync.getStatus().state], [3, 'synced'], 'each sent once')
  sync.stop()
})

Deno.test('what cannot be written safely stays on the device: an older Zone, a newer format, a deleted desktop', async () => {
  const account = new Account()
  account.legacy = true
  onDevice()
  const old = engine(account)
  old.sync.change('taskbar', { v: 1, pinned: true })
  await old.sync.flush()
  equal([account.writes, old.sync.getStatus().state, old.sync.getStatus().held], [[], 'local', 'server'], 'an older Zone is not overwritten')
  account.legacy = false
  await old.sync.refresh(true)
  equal([account.get('phone', 'taskbar'), old.sync.getStatus().state], [{ v: 1, pinned: true }, 'synced'], 'sent once the Zone can')
  old.sync.stop()

  account.put('phone', 'taskbar', { v: 2, pins: [] })
  onDevice()
  const newer = engine(account)
  newer.sync.change('taskbar', { v: 1, pinned: false, apps: ['files'] })
  await newer.sync.flush()
  equal([account.get('phone', 'taskbar'), newer.sync.getStatus().held], [{ v: 2, pins: [] }, 'format'], 'a newer format is kept as it is')
  equal(newer.sync.value('taskbar'), { v: 1, pinned: false, apps: ['files'] }, 'and the change stays here')
  newer.sync.stop()

  account.put('pad', 'layout', layout({ desktop: [item('Files.lnk', 0, 1, 1)] }))
  onDevice()
  const pad = engine(account, { ...alicePhone, type: 'pad' })
  await pad.sync.refresh(true)
  pad.sync.change('layout', layout({ desktop: [item('Files.lnk', 0, 2, 2)] }))
  account.remove('pad', 'layout')
  await pad.sync.flush()
  equal([account.get('pad', 'layout'), pad.sync.getStatus().state, pad.sync.value('layout')], [undefined, 'synced', layout()], 'a deleted desktop is not made again by an older change')
  pad.sync.change('layout', layout({ desktop: [item('Files.lnk', 0, 3, 3)] }))
  await pad.sync.flush()
  equal(account.get('pad', 'layout'), layout({ desktop: [item('Files.lnk', 0, 3, 3)] }), 'a change made after it starts a new one')
  pad.sync.stop()

  account.put('pc', 'layout', layout({ desktop: [item('Files.lnk', 0, 1, 1)] }))
  onDevice()
  const pc = engine(account, { ...alicePhone, type: 'pc' })
  await pc.sync.refresh(true)
  pc.sync.change('layout', layout({ desktop: [item('Files.lnk', 0, 2, 2)] }))
  account.put('pc', 'layout', layout({ reset: 1, why: 'restore' }))
  await pc.sync.flush()
  equal([account.get('pc', 'layout'), pc.sync.value('layout')], [layout({ reset: 1, why: 'restore' }), layout({ reset: 1, why: 'restore' })], 'a reset desktop stays reset when an old device comes back')
  pc.sync.stop()
})

Deno.test('desktops are kept apart by Zone, account and kind of device, and a full browser is reported', async () => {
  const account = new Account()
  const storage = onDevice()
  const phone = engine(account)
  phone.sync.change('taskbar', { v: 1, pinned: true })
  phone.sync.stop()
  for (const scope of [{ ...alicePhone, type: 'pad' as const }, { ...alicePhone, user: 'bob' }, { ...alicePhone, zone: 'other.zone' }]) {
    const other = engine(account, scope)
    equal([other.sync.value('taskbar'), other.sync.getStatus().state], [{ v: 1 }, 'synced'], `${scope.zone}/${scope.user}/${scope.type} has its own`)
    await other.sync.refresh(true)
    other.sync.stop()
  }
  equal(account.writes, [], 'and none of them sends the phone\'s change')
  const again = engine(account)
  await again.sync.refresh(true)
  equal(account.writes, ['phone/taskbar'], 'the phone does')

  storage.full = true
  again.sync.change('taskbar', { v: 1, pinned: false })
  equal([again.sync.getStatus().stored, again.sync.value('taskbar')], [false, { v: 1, pinned: false }], 'not kept by the browser, still shown')
  await again.sync.flush()
  equal(account.get('phone', 'taskbar'), { v: 1, pinned: false }, 'and still sent while the page is open')
  again.sync.stop()
})

Deno.test('an arrangement from before desktops followed the account seeds both layouts of this device', () => {
  const storage = onDevice()
  const old = (formFactor: 'desktop' | 'mobile'): LayoutState => ({
    version: 1, formFactor, deadZone,
    pages: [{ id: `${formFactor}-page-1`, items: [
      { id: 'Files.lnk', type: 'app', appId: 'files', x: 2, y: 3, w: 1, h: 1 },
      { id: 'Note.widget', type: 'widget', widgetType: 'notepad', config: { text: 'private' }, x: 0, y: 0, w: 2, h: 2 },
    ] }],
  })
  storage.setItem(layoutStorageKey('desktop', 'alice'), JSON.stringify(old('desktop')))
  storage.setItem(layoutStorageKey('mobile', 'alice'), JSON.stringify(old('mobile')))
  const arranged = [{ id: 'Files.lnk', type: 'app', page: 0, x: 2, y: 3 }, { id: 'Note.widget', type: 'widget', page: 0, x: 0, y: 0, w: 2, h: 2 }]
  equal(legacyLayoutSeed('alice'), { v: 1, reset: 0, desktop: arranged, mobile: arranged }, 'both layouts, without widget content')
  equal(legacyLayoutSeed('bob'), undefined, 'another account has none')
  equal(storage.getItem(layoutStorageKey('desktop', 'alice')) !== null, true, 'the old value stays')
})
