/* What a front-end macro reads from the Blocks its button binds. Saved content is read as the person who clicked, once
 * what is still being saved in this window has gone out; a selection, an open form or a running control's output is
 * what the Block instance held when the button was pressed. The records that were read stay the ones of this call: a
 * later selection does not replace them, and `changed` says which of them somebody edited meanwhile. */

import type { AnnotationContent, CellPayload, ControlOutput, EntityEnvelope, Json, KeyedContent, QueryRow, RichTextContent, TableSourceContent, UiBinding, UiBlockKind, UiContract } from '../../api/types'
import { aiwsT } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import { readable } from '../canvas/reading'
import { readParams, surfaceOf } from '../controls/schedule/params'
import { plain } from '../extensions/bridge'
import { markOf, who } from '../notes/model'
import { zoneProfiles } from '../permissions/aclData'
import { personName } from '../values'
import { recordTitle, titleFieldOf } from '../table/model'
import { entryTitle, UiMacroError } from './contract'
import type { InstancePick, InstanceSnapshot } from './instances'

/** What somebody wrote in the discussion of a record: when (ISO, UTC), who, and the words. */
export interface UiNote { at: string; by: string; text: string }
export interface UiRecord { record_id: string; source_id: string; title: string; fields: Record<string, Json>; notes?: UiNote[] }

const SAVE_WAIT_MS = 8000
const PAGE = 1000
const SHOWN_MAX = 200

/** Wait for what this window is still saving under `editId`. */
async function saved(store: WorkspaceStore, editId: string, title: string): Promise<void> {
  const until = Date.now() + SAVE_WAIT_MS
  while (store.edits.get(editId)?.state === 'unsaved') {
    if (Date.now() > until) throw new UiMacroError('UNSAVED', aiwsT('aiworkspace.uimacro.error.unsaved', { name: title }))
    await new Promise((resolve) => window.setTimeout(resolve, 100))
  }
  if (store.edits.get(editId)?.state === 'needs_attention') throw new UiMacroError('UNSAVED', aiwsT('aiworkspace.uimacro.error.unsaved', { name: title }))
}

export async function rowsById(store: WorkspaceStore, sourceId: string, ids: readonly string[]): Promise<Map<string, QueryRow>> {
  const wanted = new Set(ids)
  const found = new Map<string, QueryRow>()
  let cursor: string | undefined
  while (found.size < wanted.size) {
    const page = await store.session.query({ source_id: sourceId, limit: PAGE, ...(cursor ? { cursor } : {}) })
    for (const row of page.rows) if (wanted.has(row.record_id)) found.set(row.record_id, row)
    cursor = page.next_cursor ?? undefined
    if (!cursor) break
  }
  return found
}

export async function readRecords(store: WorkspaceStore, sourceId: string, ids: readonly string[]): Promise<{ record: UiRecord; rev: string }[]> {
  const meta = (await store.session.read<TableSourceContent>(sourceId)).content
  const found = await rowsById(store, sourceId, ids)
  const titleField = titleFieldOf(meta.fields, meta.payload.title_field_id)
  return ids.flatMap((id) => {
    const row = found.get(id)
    if (!row) return []
    const fields: Record<string, Json> = {}
    for (const field of meta.fields) fields[field.name] = plain(field, row.values[field.field_id]) ?? null
    return [{ record: { record_id: id, source_id: sourceId, title: recordTitle(titleField, row, id), fields }, rev: JSON.stringify(row.values) }]
  })
}

/** The discussion of each of these records, replies with their notes, oldest first. Only what has words. */
export async function recordNotes(store: WorkspaceStore, sourceId: string, ids: readonly string[]): Promise<Map<string, UiNote[]>> {
  const wanted = new Set(ids)
  const topic = new Map<string, string>()
  const notes = (await store.session.listAnnotations({ target_ids: [sourceId] })).map(markOf)
  for (const { entityId, payload } of notes) {
    const selector = payload.target?.selector
    const record = selector?.kind === 'table_record' ? selector.record_id : undefined
    if (payload.kind === 'note' && record && wanted.has(record)) topic.set(entityId, record)
  }
  const all = [...notes, ...(topic.size ? (await store.session.listAnnotations({ target_ids: [...topic.keys()] })).map(markOf) : [])]
  const out = new Map<string, UiNote[]>()
  const names = all.length ? await zoneProfiles(store.session) : new Map<string, { name?: string | null }>()
  for (const note of all.sort((a, b) => (a.envelope.created_at ?? 0) - (b.envelope.created_at ?? 0) || (a.envelope.created_seq ?? 0) - (b.envelope.created_seq ?? 0))) {
    const record = topic.get(note.entityId) ?? topic.get(note.payload.target?.entity_id ?? '')
    const text = note.payload.body?.trim()
    if (!record || !text) continue
    const at = note.envelope.created_at == null ? '' : new Date(note.envelope.created_at).toISOString()
    out.set(record, [...out.get(record) ?? [], { at, by: note.payload.author_name?.trim() || names.get(who(note))?.name || personName(who(note)), text }])
  }
  return out
}

/** The tables a Block shows: a Block's source, a data control's bindings. */
function sourcesOf(entity: EntityEnvelope): string[] {
  return [entity.source_id, ...Object.values(entity.bindings ?? {}).flat()].filter((id): id is string => typeof id === 'string')
}

const OUTPUT_FITS: Record<ControlOutput['type'], (v: Json) => boolean> = {
  text: (v) => typeof v === 'string', number: (v) => typeof v === 'number', boolean: (v) => typeof v === 'boolean',
  record: (v) => typeof v === 'object' && v !== null && !Array.isArray(v) && typeof v.record_id === 'string' && typeof v.source_id === 'string', json: () => true,
}

interface Read { name: string; title: string; again: () => Promise<string>; was: string }

export class BlockReader {
  private readonly store: WorkspaceStore
  private readonly contract: UiContract
  private readonly binding: UiBinding
  private readonly snapshot: InstanceSnapshot
  private reads = new Map<string, Read>()
  /** Where each record this call read is from: a record parameter must name one of its own table. */
  readonly records = new Map<string, string>()

  constructor(store: WorkspaceStore, contract: UiContract, binding: UiBinding, snapshot: InstanceSnapshot) {
    this.store = store
    this.contract = contract
    this.binding = binding
    this.snapshot = snapshot
  }

  /** The titles of what somebody changed since this call read it. */
  async changed(): Promise<string[]> {
    const out: string[] = []
    for (const read of this.reads.values()) if (await read.again() !== read.was) out.push(read.title)
    return out
  }

  /** The records a Block shows, by its own conditions and the parameters of its page: all of them, or the single one. */
  private async shown(entity: EntityEnvelope, most: number, name: string, title: string): Promise<InstancePick | undefined> {
    if (!entity.source_id) return undefined
    const page = surfaceOf(this.store, entity.entity_id)
    const { rows } = await this.store.session.query({ view_id: entity.entity_id, limit: most + 1, ...(page ? { surface_id: page, params: (await readParams(this.store, page)).values } : {}) })
    if (rows.length > most && most > 1) throw new UiMacroError('TOO_MANY', aiwsT('aiworkspace.uimacro.error.tooMany', { name: title, max: most }), name)
    return rows.length > most ? undefined : { sourceId: entity.source_id, ids: rows.map((row) => row.record_id) }
  }

  /** Read again from the start: the same Blocks and the same records, as they are now. */
  reset() { this.reads = new Map() }

  async read(name: string, kind: string): Promise<Json> {
    const spec = this.contract.blocks?.[name]
    if (!spec) throw new UiMacroError('UNDECLARED', aiwsT('aiworkspace.uimacro.error.undeclared', { name }), name)
    if (spec.kind !== kind) throw new UiMacroError('UNDECLARED', aiwsT('aiworkspace.uimacro.error.kind', { name, kind: spec.kind }), name)
    const title = entryTitle(name, spec)
    const id = this.binding.blocks?.[name]?.cell_id
    if (!id) {
      if (spec.optional) return null
      throw new UiMacroError('NOT_BOUND', aiwsT('aiworkspace.uimacro.error.notBound', { name: title }), name)
    }
    const entity = this.entity(id, name, title)
    const take = (value: Json, was: string, again: () => Promise<string>) => {
      this.reads.set(name, { name, title, was, again })
      return value
    }
    switch (spec.kind as UiBlockKind) {
      case 'text': {
        const text = await this.text(entity, name, title)
        return take(text, text, () => this.text(this.entity(id, name, title), name, title))
      }
      case 'record':
      case 'records': {
        const picked = this.snapshot.picks.get(id)
        const pick = spec.shown && (kind === 'records' || !picked) ? await this.shown(entity, kind === 'records' ? SHOWN_MAX : 1, name, title) : picked
        if (!pick?.ids.length) return kind === 'record' ? null : []
        if (!sourcesOf(entity).includes(pick.sourceId)) throw new UiMacroError('SOURCE_CHANGED', aiwsT('aiworkspace.uimacro.error.sourceChanged', { name: title }), name)
        if (kind === 'record' && pick.ids.length > 1) throw new UiMacroError('MULTIPLE', aiwsT('aiworkspace.uimacro.error.multiple', { name: title, count: pick.ids.length }), name)
        const load = async () => {
          this.data(pick.sourceId, name, title)
          const list = await readRecords(this.store, pick.sourceId, pick.ids)
          if (list.length !== pick.ids.length) throw new UiMacroError('RECORD_GONE', aiwsT('aiworkspace.uimacro.error.recordGone', { name: title }), name)
          const notes = await recordNotes(this.store, pick.sourceId, pick.ids)
          for (const { record } of list) record.notes = notes.get(record.record_id) ?? []
          return list
        }
        const list = await load()
        for (const { record } of list) this.records.set(record.record_id, record.source_id)
        const records = list.map(({ record }) => record) as unknown as Json[]
        return take(kind === 'record' ? records[0] : records, list.map((r) => r.rev).join('\n'), async () => (await load()).map((r) => r.rev).join('\n'))
      }
      case 'form': {
        const form = this.snapshot.forms.get(id)
        if (!form) throw new UiMacroError('NO_FORM', aiwsT('aiworkspace.uimacro.error.noForm', { name: title }), name)
        const invalid = Object.entries(form.invalid)
        if (invalid.length) throw new UiMacroError('FORM_INVALID', aiwsT('aiworkspace.uimacro.error.formInvalid', { name: title, reasons: invalid.map(([field, reason]) => `${field}: ${reason}`).join('; ') }), name)
        return { values: form.values }
      }
      default: return this.output(entity, name, title, spec.output ?? '', take)
    }
  }

  private entity(id: string, name: string, title: string): EntityEnvelope {
    const entity = this.store.outline.get(id)
    if (!entity || entity.deleted) throw new UiMacroError('BLOCK_GONE', aiwsT('aiworkspace.uimacro.error.gone', { name: title }), name)
    if (!readable(entity)) throw new UiMacroError('NO_ACCESS', aiwsT('aiworkspace.uimacro.error.noAccess', { name: title }), name)
    return entity
  }

  private data(id: string, name: string, title: string): EntityEnvelope { return this.entity(id, name, title) }

  private async text(entity: EntityEnvelope, name: string, title: string): Promise<string> {
    const { store } = this
    if (entity.type_id === 'buckyos.cell' && entity.source_id) {
      const source = this.data(entity.source_id, name, title)
      if (source.type_id === 'buckyos.richtext') {
        await saved(store, `rt:${source.entity_id}`, title)
        const read = await store.session.read<RichTextContent>(source.entity_id)
        return store.core.richtext_to_markdown(JSON.stringify(read.content.content)).trim()
      }
      if (source.type_id === 'buckyos.annotation') {
        await saved(store, `key:${source.entity_id}:body`, title)
        return (await store.session.read<AnnotationContent>(source.entity_id)).content.payload.body ?? ''
      }
    } else if (entity.view_type === 'shape' || entity.view_type === 'label') {
      await saved(store, `key:${entity.entity_id}:text`, title)
      const { payload } = (await store.session.read<KeyedContent<CellPayload>>(entity.entity_id)).content
      return typeof payload.config?.text === 'string' ? payload.config.text : payload.title ?? ''
    }
    throw new UiMacroError('NOT_TEXT', aiwsT('aiworkspace.uimacro.error.notText', { name: title }), name)
  }

  private async output(entity: EntityEnvelope, name: string, title: string, output: string, take: (value: Json, was: string, again: () => Promise<string>) => Json): Promise<Json> {
    const { store } = this
    const { payload } = (await store.session.read<KeyedContent<CellPayload>>(entity.entity_id)).content
    const definition = payload.def_ref ? (await store.session.read<{ payload: { outputs?: Record<string, ControlOutput> } }>(payload.def_ref.entity_id)).content.payload : null
    const spec = definition?.outputs?.[output]
    if (!spec) throw new UiMacroError('UNDECLARED', aiwsT('aiworkspace.uimacro.error.noOutput', { name: title, output }), name)
    const check = (value: Json) => {
      if (value === null || OUTPUT_FITS[spec.type]?.(value)) return value
      throw new UiMacroError('OUTPUT_TYPE', aiwsT('aiworkspace.uimacro.error.outputType', { name: title, output, type: spec.type }), name)
    }
    const live = this.snapshot.outputs.get(`${entity.entity_id}/${output}`)
    if (live) {
      const value = check(await live.catch((e: unknown) => { throw new UiMacroError('OUTPUT_FAILED', aiwsT('aiworkspace.uimacro.error.outputFailed', { name: title, reason: e instanceof Error ? e.message : String(e) }), name) }))
      if (spec.type === 'record' && value) { const r = value as unknown as UiRecord; this.records.set(r.record_id, r.source_id) }
      return value
    }
    const key = spec.from?.startsWith('config.') ? spec.from.slice(7) : null
    if (key === null) throw new UiMacroError('NOT_MOUNTED', aiwsT('aiworkspace.uimacro.error.notMounted', { name: title }), name)
    const load = async () => check((await store.session.read<KeyedContent<CellPayload>>(entity.entity_id)).content.payload.config?.[key] as Json ?? null)
    const value = await load()
    return take(value, JSON.stringify(value), async () => JSON.stringify(await load()))
  }
}
