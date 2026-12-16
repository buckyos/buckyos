// deno test --config tests/datamodel/aiworkspace-window.deno.json --no-check --allow-read --allow-env tests/datamodel/aiworkspace-window.test.ts
// The config supplies the URL normally produced by Vite. These checks do not instantiate WASM.
import { onRecordFocus, requestRecordFocus } from '../../src/app/aiworkspace/ui/controls/data/focus.ts'
import { linkValue, releaseParams, setLinkParams } from '../../src/app/aiworkspace/ui/controls/schedule/params.ts'
import { jarvisPanelOf, openJarvis } from '../../src/app/aiworkspace/ui/jarvis/open.ts'
import { bindDialogs, registerDialogHost } from '../../src/app/aiworkspace/ui/controls/data/dialogBus.ts'
import type { WorkspaceStore } from '../../src/app/aiworkspace/state/store.ts'
import { externalImports } from '../../src/app/aiworkspace/ui/import/externalImport.ts'
import { pdfImportsOf } from '../../src/app/aiworkspace/ui/canvas/pdfImportRequest.ts'
import { officeImportsOf } from '../../src/app/aiworkspace/ui/import/officeImportRequest.ts'
import { tableImportsOf } from '../../src/app/aiworkspace/ui/import/tableImportRequest.ts'
import { controlCommandsOf } from '../../src/app/aiworkspace/ui/controls/commands.ts'

function equal(a: unknown, b: unknown) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${JSON.stringify(a)} !== ${JSON.stringify(b)}`)
}

Deno.test('Each import belongs to one window, waits its turn and can only be claimed once', () => {
  const target = { workspaceId: 'ws_2612a0b3', surfaceId: 'same' }
  const first = externalImports.offer({ name: 'first', target }, 'A')
  const second = externalImports.offer({ name: 'second', target }, 'A')
  const choose = externalImports.offer({ name: 'choose' }, 'list')
  equal(externalImports.snapshot('B'), null)
  equal(externalImports.take(first, 'B'), null)
  equal(externalImports.take(second, 'A'), null)
  equal(externalImports.take(first, 'A')?.name, 'first')
  equal(externalImports.take(first, 'A'), null)
  equal(externalImports.snapshot('A'), null)
  externalImports.retarget(choose, { ...target, workspaceId: 'ws_2612k8r2' }, null, 'B')
  equal(externalImports.snapshot('list'), null)
  equal(externalImports.snapshot('B')?.target?.workspaceId, 'ws_2612k8r2')
  externalImports.cancel(first)
  equal(externalImports.snapshot('A')?.id, second)
  externalImports.close('A')
  equal(externalImports.snapshot('A'), null)
  equal(externalImports.take(choose, 'B')?.name, 'choose')
  externalImports.close('B')
})

Deno.test('Controls and import dialogs with matching IDs remain local to each workspace session', () => {
  const a = {} as WorkspaceStore
  const b = {} as WorkspaceStore
  for (const requests of [pdfImportsOf, officeImportsOf, tableImportsOf]) {
    equal(requests(a) === requests(a), true)
    equal(requests(a) === requests(b), false)
  }
  controlCommandsOf(a).send({ kind: 'select', ids: ['same'] })
  equal(controlCommandsOf(b).take(), [])
  equal(controlCommandsOf(a).take(), [{ kind: 'select', ids: ['same'] }])
})

Deno.test('Record links only reach the matching workspace, even if its listener mounts later', () => {
  const a = {} as WorkspaceStore
  const b = {} as WorkspaceStore
  const received: string[] = []
  const offA = onRecordFocus(a, 'same', focus => received.push('A/' + focus.record))
  requestRecordFocus(b, 'same', 'row1', 'occurrence')
  equal(received, [])
  const offB = onRecordFocus(b, 'same', focus => received.push('B/' + focus.record + '/' + focus.occurrence))
  requestRecordFocus(a, 'same', 'row2')
  offA()
  offB()
  const off = onRecordFocus(b, 'same', () => received.push('repeated'))
  off()
  equal(received, ['B/row1/occurrence', 'A/row2'])
})

Deno.test('Identical template parameters and agent launch requests are scoped to one workspace', () => {
  const a = {} as WorkspaceStore
  const b = {} as WorkspaceStore
  setLinkParams(a, new URLSearchParams('id=surface&p.name=A'))
  setLinkParams(b, new URLSearchParams('id=surface&p.name=B'))
  releaseParams(b, 'surface', ['name'])
  equal(linkValue(a, 'surface', 'name'), 'A')
  equal(linkValue(b, 'surface', 'name'), null)
  setLinkParams(b, new URLSearchParams('id=surface&p.name=C'))
  equal(linkValue(b, 'surface', 'name'), 'C')
  openJarvis(a)
  equal(jarvisPanelOf(b).open, false)
  equal(jarvisPanelOf(a).open, true)
})

Deno.test('Closing a binding dialog host keeps the other workspace’s host available', async () => {
  const a = {} as WorkspaceStore
  const b = {} as WorkspaceStore
  const closeA = registerDialogHost(a, request => { if (request.kind === 'confirm') request.resolve(true) })
  const closeB = registerDialogHost(b, request => { if (request.kind === 'confirm') request.resolve(false) })
  closeB()
  const message = { title: 'test', text: 'test' }
  equal(await bindDialogs(b).confirm(message), false)
  equal(await bindDialogs(a).confirm(message), true)
  closeA()
})
