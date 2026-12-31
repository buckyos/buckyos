/* What a front-end macro writes, with the rights of the person who pressed the button: rows of the tables its button
 * names, and pages copied from the canvases it names. Each request is one commit, so nothing is left half done, and
 * takes its ids from its key: a request made again finds what the first one made and leaves it as it is. */

import { recordRef } from 'buckyos'
import { ID_PATTERN, randomId } from '../../api/ids'
import { ServiceFailure } from '../../api/client'
import type { EntityEnvelope, FieldDef, Json, Operation, TableSourceContent, UiBinding, UiContract } from '../../api/types'
import { aiwsT } from '../../i18n'
import { setConfigOp } from '../../state/settings'
import type { WorkspaceStore } from '../../state/store'
import { layoutSurface } from '../canvas/layout'
import { surfacesIn } from '../canvas/surfaceOps'
import { readable } from '../canvas/reading'
import { surfaceOf } from '../controls/schedule/params'
import { accepted } from '../datamode/ops'
import { stored } from '../extensions/bridge'
import { orderKeyAfter, SURFACES_ROOT } from '../surfaces/tree'
import { insertRecordOp } from '../table/insert'
import { entryTitle, UiMacroError } from './contract'
import { rowsById } from './reader'

/** `id`: a record there is; `key`: any text, the same row for the same text; neither: a new row. */
export interface UiRow { id?: string; key?: string; fields: Record<string, Json> }
export type UiRows = Record<string, UiRow[]>
export interface UiPageRequest { key?: string; title?: string; params?: Record<string, Json>; rows?: UiRows; open?: boolean; /** Put a link to the new page on the button's page. */ link?: boolean }
/** Whether a canvas (its id, or as a row refers to it), or the folder it is in, is in the canvas navigation. */
export interface UiPageState { page: string | { entity_id: string }; folder?: boolean; listed: boolean }

const LINK = { w: 220, h: 56, gap: 12 }

const isObject = (v: Json | undefined): v is Record<string, Json> => typeof v === 'object' && v !== null && !Array.isArray(v)
const isNewPage = (v: Json) => isObject(v) && v.$new === 'page'

function encode(field: FieldDef, value: Json, page: string | null): Json {
  const refuse = (reason: string) => new UiMacroError('VALUE', aiwsT('aiworkspace.uimacro.error.field', { field: field.name, reason }), field.name)
  if (isNewPage(value)) {
    if (!page) throw refuse(aiwsT('aiworkspace.uimacro.error.noNewPage'))
    value = page
  }
  if (field.type === 'object_ref') {
    if (field.ref_purpose !== 'record' || !field.ref_table) return typeof value === 'string' ? { entity_id: value } : value
    const id = isObject(value) ? value.record_id : value
    if (isObject(value) && typeof value.source_id === 'string' && value.source_id !== field.ref_table) throw refuse(aiwsT('aiworkspace.uimacro.value.otherTable'))
    if (typeof id !== 'string' || !id) throw refuse(aiwsT('aiworkspace.uimacro.value.record'))
    return recordRef(field.ref_table, id) as unknown as Json
  }
  return stored(field, value) ?? null
}

export class UiWriter {
  /** One press: what it makes without a key of its own gets the same ids however often the script runs again. */
  private readonly press = randomId()
  private saves = 0
  private readonly store: WorkspaceStore
  private readonly contract: UiContract
  private readonly binding: UiBinding
  private readonly cellId: string
  private readonly label: string

  constructor(store: WorkspaceStore, contract: UiContract, binding: UiBinding, cellId: string, label: string) {
    this.store = store
    this.contract = contract
    this.binding = binding
    this.cellId = cellId
    this.label = label
  }

  /** The script starts again from its first line. */
  reset() { this.saves = 0 }

  private bound(part: 'samples' | 'tables', name: string): EntityEnvelope {
    const spec = this.contract[part]?.[name]
    if (!spec) throw new UiMacroError('UNDECLARED', aiwsT('aiworkspace.uimacro.error.undeclared', { name }), name)
    const id = this.binding[part]?.[name]?.entity_id
    if (!id) throw new UiMacroError('NOT_BOUND', aiwsT('aiworkspace.uimacro.error.notBound', { name: entryTitle(name, spec) }), name)
    const entity = this.store.outline.get(id)
    if (!readable(entity)) throw new UiMacroError('GONE', aiwsT('aiworkspace.uimacro.error.gone', { name: entryTitle(name, spec) }), name)
    return entity
  }

  private async rowOps(rows: UiRows, seed: string, page: string | null): Promise<{ ops: Operation[]; ids: Record<string, string[]> }> {
    const ops: Operation[] = []
    const ids: Record<string, string[]> = {}
    for (const [name, list] of Object.entries(rows)) {
      const source = this.bound('tables', name)
      const { fields } = (await this.store.session.read<TableSourceContent>(source.entity_id)).content
      const byName = new Map(fields.map((field) => [field.name, field]))
      ids[name] = list.map((row, i) => row.id ?? (row.key !== undefined ? this.store.core.clone_id(JSON.stringify([source.entity_id, row.key]), 'row') : this.store.core.clone_id(`${seed}\n${name}`, String(i))))
      const bad = ids[name].find((id) => !ID_PATTERN.test(id))
      if (bad !== undefined) throw new UiMacroError('VALUE', aiwsT('aiworkspace.uimacro.error.rowId', { id: bad }), name)
      const now = await rowsById(this.store, source.entity_id, ids[name])
      const values: Json[] = []
      const cleared: Json[] = []
      for (const [i, row] of list.entries()) {
        const id = ids[name][i]
        const draft: Record<string, Json> = {}
        for (const [column, value] of Object.entries(row.fields)) {
          const field = byName.get(column)
          if (!field) throw new UiMacroError('NO_FIELD', aiwsT('aiworkspace.extension.noTableField', { field: column }), column)
          draft[field.field_id] = value === null || value === '' ? null : encode(field, value, page)
        }
        const old = now.get(id)
        if (!old) { ops.push(insertRecordOp(source.entity_id, fields, id, Object.fromEntries(Object.entries(draft).filter(([, v]) => v !== null)))); continue }
        for (const [field_id, value] of Object.entries(draft)) {
          const at = { record_id: id, field_id, expect: { rev: old.revs[field_id] ?? 0 } }
          const was = old.values[field_id] ?? null
          if (JSON.stringify(was) === JSON.stringify(value)) continue
          if (value === null) cleared.push(at)
          else values.push({ ...at, value })
        }
      }
      if (values.length) ops.push({ op: 'table.set_values', source_id: source.entity_id, values })
      if (cleared.length) ops.push({ op: 'table.unset_values', source_id: source.entity_id, values: cleared })
    }
    return { ops, ids }
  }

  /** `exists`: its ids are taken, by the same request made before. */
  private async commit(operations: Operation[]): Promise<{ exists: boolean }> {
    if (operations.length === 0) return { exists: false }
    const { store } = this
    const editId = `ui-macro:${this.cellId}`
    const options = { editId, label: this.label, operations, idempotencyKey: randomId() }
    let outcome = await store.submit(options)
    if (outcome.status === 'unknown') outcome = await store.retry(options, options.idempotencyKey)
    // the script goes on with what it wrote: it is in this window first
    if (outcome.status === 'accepted') await store.session.whenApplied(outcome.seq)
    if (accepted(outcome)) return { exists: false }
    if (outcome.status === 'unknown') throw new UiMacroError('WRITE_UNKNOWN', aiwsT('aiworkspace.uimacro.error.writeUnknown'))
    // the window says why; it is not an edit to keep
    store.edits.remove(editId)
    if (outcome.status === 'rejected' && outcome.sub_code === 'ID_CONFLICT') return { exists: true }
    const reason = outcome.status === 'rejected' ? outcome.errors?.[0]?.detail ?? outcome.detail ?? outcome.code : outcome.status === 'conflict' ? aiwsT('aiworkspace.core.store.conflictChanged', { code: outcome.code }) : outcome.status
    throw new UiMacroError(outcome.status === 'rejected' ? outcome.sub_code ?? outcome.code : 'NOT_WRITTEN', aiwsT('aiworkspace.uimacro.error.notWritten', { reason }))
  }

  /** Write rows: one that is there gets the given fields, another is added. Returns the record ids. `pages` go into the
   * canvas navigation or out of it with them. */
  async save(rows: UiRows, pages: readonly UiPageState[]): Promise<Json> {
    const { ops, ids } = await this.rowOps(rows, `${this.press}/${this.saves++}`, null)
    await this.commit([...ops, ...pages.map((page) => this.listOp(page))])
    return ids
  }

  private listOp({ page: ref, folder, listed }: UiPageState): Operation {
    const { outline } = this.store
    const id = typeof ref === 'string' ? ref : ref.entity_id
    const page = outline.get(id)
    const target = folder ? outline.get(page?.parent_id ?? '') : page
    if (!readable(page) || page.kind !== 'surface' || !target || target.entity_id === SURFACES_ROOT) throw new UiMacroError('GONE', aiwsT('aiworkspace.uimacro.error.gone', { name: page?.title ?? id }), id)
    return setConfigOp(target.entity_id, { unlisted: listed ? null : true }, null)
  }

  /** A text with the link of `page`, named as the page is: below the button where nothing is yet, on a flow page after it. */
  private linkOps(here: EntityEnvelope, page: string, seed: string): Operation[] {
    const { store } = this
    const text = store.core.clone_id(seed, 'link-text')
    const content = here.content_folder_id ?? ''
    const last = store.outline.childrenOf(content).at(-1)?.order_key
    const from = here.layout?.mode === 'free' ? layoutSurface(store.outline, here.entity_id) : null
    const button = from?.get(this.cellId)?.rect
    const at = { x: button?.x ?? 0, y: (button?.y ?? 0) + (button?.h ?? 0) + LINK.gap, w: Math.max(LINK.w, button?.w ?? 0), h: LINK.h }
    const taken = [...from?.values() ?? []].filter((one) => !one.isGroup && !one.connector).map((one) => one.bounds)
    while (taken.some((one) => one.x < at.x + at.w && at.x < one.x + one.w && one.y < at.y + at.h && at.y < one.y + one.h)) at.y += LINK.h + LINK.gap
    return [
      { op: 'entity.create', entity_id: text, type_id: 'buckyos.richtext', parent_id: content, order_key: store.core.order_key_between(last, undefined),
        payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'link' }, content: [{ type: 'object_link', attrs: { ref: { entity_id: page }, label: '' } }] }] } } },
      { op: 'entity.create', entity_id: store.core.clone_id(seed, 'link'), type_id: 'buckyos.cell', parent_id: here.entity_id,
        order_key: from ? store.core.order_key_between(store.outline.childrenOf(here.entity_id).at(-1)?.order_key, undefined) : orderKeyAfter(store, here.entity_id, this.cellId),
        ...(from ? { placement: at } : {}), payload: { view: { type: 'richtext' }, source_ref: { entity_id: text } } },
    ]
  }

  /** Copy a sample beside the button's page. `key` says which page it is: the one made for it before is returned as it
   * is now, with everything people changed since. */
  async createPage(name: string, { key, title, params, rows, link }: UiPageRequest): Promise<{ id: string; title: string; created: boolean }> {
    const { store } = this
    const sample = this.bound('samples', name)
    const from = sample.kind === 'surface' ? sample : surfacesIn(store, sample.entity_id)[0]
    if (!from) throw new UiMacroError('EMPTY_SAMPLE', aiwsT('aiworkspace.uimacro.error.emptySample', { name: entryTitle(name, this.contract.samples?.[name]) }), name)
    const here = store.outline.get(surfaceOf(store, this.cellId) ?? '')
    const parent = here?.parent_id ?? SURFACES_ROOT
    const seed = store.core.clone_id(JSON.stringify([parent, key ?? `${this.press}/${this.saves++}`]), sample.entity_id)
    const root = store.core.clone_id(seed, sample.entity_id)
    const id = store.core.clone_id(seed, from.entity_id)
    const made = () => { const page = store.outline.get(id); return page && !page.deleted ? { id, title: page.title ?? page.name ?? '', created: false } : null }
    const before = made()
    if (before) return before
    if (!store.outline.get(parent)?.capabilities.includes('structure')) throw new UiMacroError('NO_STRUCTURE', aiwsT('aiworkspace.uimacro.error.noStructure'), name)
    const { ops } = await this.rowOps(rows ?? {}, seed, id)
    const { exists } = await this.commit([{ op: 'tree.clone', source_id: sample.entity_id, parent_id: parent, id_seed: seed, ...(title ? { title } : {}), ...(params && Object.keys(params).length ? { params } : {}) }, ...ops, ...(link && here ? this.linkOps(here, id, seed) : [])])
    // the event of a copy names none of what it made: this window reads it before the page is opened
    if (!store.outline.get(id)) await store.outline.reload()
    if (!exists) return { id, title: title ?? sample.title ?? '', created: true }
    // somebody made it a moment ago, or it was deleted
    const read = await store.session.read(root).catch((e: unknown) => { if (e instanceof ServiceFailure) return null; throw e })
    if (!read) throw new UiMacroError('PAGE_DELETED', aiwsT('aiworkspace.uimacro.error.pageDeleted'), name)
    return made() ?? { id, title: title ?? sample.title ?? '', created: false }
  }
}
