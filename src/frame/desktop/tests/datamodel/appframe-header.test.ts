import { headerKind, headerModel, menuEntries, menuImage, type HeaderContext } from '../../src/shared/appframe/header.ts'
import { footerBottom, footerInset, headerHeight, headerInsetTop } from '../../src/shared/appframe/metrics.ts'

function assertEquals<T>(actual: T, expected: T, message = 'value') {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
  }
}

const root: HeaderContext = { kind: 'immersive', fallbackTitle: 'Files', mainWindow: true, canGoBack: false }

Deno.test('an App that says nothing: its name, the avatar on its main window, minimize, no more menu', () => {
  assertEquals(headerModel({}, root), {
    kind: 'immersive', lead: 'avatar', leadMinimizes: false, list: null, title: 'Files', subtitle: null, zone: null,
    titleMenu: [], titlePanel: null, search: null, menu: [], minimize: true, secondRow: null,
  })
})

Deno.test('back on a page to go back to; back minimizes on an extra window at its root', () => {
  assertEquals([headerModel({}, { ...root, canGoBack: true }).lead, headerModel({}, { ...root, canGoBack: true }).leadMinimizes], ['back', false])
  const extra = headerModel({}, { ...root, mainWindow: false })
  assertEquals([extra.lead, extra.leadMinimizes], ['back', true])
})

Deno.test('takes what the App declares, and puts the host items after the App items', () => {
  const model = headerModel({
    title: '  Photos ', subtitle: '12 items', title_menu: [{ id: 'all', label: 'All', active: true }], list: { active: true },
    search: { placeholder: 'Search photos' }, menu: [{ id: 'new', label: 'New album' }],
    second_row: { kind: 'path', items: [{ id: '/', label: 'Home' }, { id: '/a', label: 'a' }] },
  }, { ...root, kind: 'standard', zone: { name: 'Home', color: '#f00' }, systemMenu: [{ id: 'send', label: 'Send' }], minimize: false })
  assertEquals(model.title, 'Photos')
  assertEquals(model.subtitle, '12 items')
  assertEquals(model.zone, { name: 'Home', color: '#f00' })
  assertEquals(model.titleMenu.map((item) => item.id), ['all'])
  assertEquals(model.list, { active: true })
  assertEquals(model.search, { placeholder: 'Search photos', value: '' })
  assertEquals(model.menu.map((entry) => entry.source === 'separator' ? '-' : `${entry.source}:${entry.item.id}`), ['app:new', '-', 'system:send'])
  assertEquals(model.minimize, false)
  assertEquals(model.secondRow?.kind, 'path')
  assertEquals(model.kind, 'standard')
})

Deno.test('an empty second row, subtitle or list is none; an address row is kept even when empty', () => {
  const model = headerModel({ subtitle: ' ', list: null, second_row: { kind: 'tabs', items: [] } }, root)
  assertEquals([model.subtitle, model.list, model.secondRow], [null, null, null])
  assertEquals(headerModel({ second_row: { kind: 'address', value: '' } }, root).secondRow, { kind: 'address', value: '' })
  assertEquals(menuEntries([], [{ id: 'close', label: 'Close' }]).map((entry) => entry.source), ['system'])
})

Deno.test('a title panel wins over the title menu; the address row keeps its action', () => {
  const titleMenu = [{ id: 'all', label: 'All' }]
  const action = { id: 'add', label: 'Add', icon: 'plus' }
  const open = headerModel({ title_menu: titleMenu, title_panel: { open: true }, second_row: { kind: 'address', value: 'a.example', action } }, root)
  assertEquals([open.titlePanel, open.titleMenu, open.secondRow], [{ open: true }, [], { kind: 'address', value: 'a.example', action }])
  assertEquals(headerModel({ title_panel: {} }, root).titlePanel, { open: false })
  const removed = headerModel({ title_menu: titleMenu, title_panel: null }, root)
  assertEquals([removed.titlePanel, removed.titleMenu.map((item) => item.id)], [null, ['all']])
})

Deno.test('the header kind is immersive unless standard is declared', () => {
  assertEquals([headerKind('standard'), headerKind('immersive'), headerKind('compact'), headerKind(undefined)], ['standard', 'immersive', 'immersive', 'immersive'])
})

Deno.test('loads only pictures that came with the message', () => {
  assertEquals([menuImage('data:image/svg+xml;base64,AA'), menuImage('https://a.example/x.png'), menuImage('trash'), menuImage(undefined)], ['data:image/svg+xml;base64,AA', null, null, null])
})

Deno.test('sizes of the row and the footer', () => {
  assertEquals([headerHeight('immersive', false, 47), headerHeight('immersive', true, 47), headerHeight('standard', true, 47)], [99, 151, 143])
  assertEquals([headerInsetTop('immersive', true, 0), headerInsetTop('standard', true, 0)], [104, 0])
  assertEquals([footerBottom(0), footerBottom(34), footerInset(34)], [16, 38, 110])
})
