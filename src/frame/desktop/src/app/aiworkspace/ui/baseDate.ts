/* A table's base date in the app (待办与日历 TODO R2, R4): what this reader has of it, kept current — the date may be
 * kept on the table or elsewhere (a cell of another table, a Block's config) — and the one write that sets it where it
 * is kept, with the permissions of that place. Changing it rewrites no record. */

import { useMemo, useState } from 'react'
import type { BaseDateDecl, FieldDef, Json, Operation, QueryRow, TableBase, TableSourceContent } from '../api/types'
import type { ReadOk } from '../api/session'
import { aiwsT } from '../i18n'
import { useLoad, useStore, useVersion } from '../state/hooks'
import type { WorkspaceStore } from '../state/store'

export interface TableBaseInfo {
  /** Null: the table declares no base date (its dates are concrete only). */
  base: TableBase | null
  decl: BaseDateDecl | null
  /** The rev of the table's `base_date` key (to change the declaration). */
  rev: number
  reload: () => void
}

const refEntity = (decl: BaseDateDecl | null | undefined): string => (decl?.ref as { entity_id?: string } | undefined)?.entity_id ?? ''

/** The base date of `sourceId` as this reader has it, re-read when the table or the place its date is kept changes. */
export function useTableBase(sourceId: string | null | undefined): TableBaseInfo {
  const store = useStore()
  const id = sourceId ?? ''
  const version = useVersion(`e:${id}`)
  const load = useMemo(() => () => (id ? store.session.read<TableSourceContent>(id) : Promise.resolve(null)), [store, id])
  // the date kept elsewhere: a change there is a change of this table's base
  const [keptAt, setKeptAt] = useState('')
  const keptVersion = useVersion(`e:${keptAt}`)
  const loaded = useLoad<ReadOk<TableSourceContent> | null>(load, `${version}:${keptVersion}`)
  const content = loaded.data?.content
  const ref = refEntity(content?.payload.base_date)
  const kept = ref === id ? '' : ref
  if (kept !== keptAt) setKeptAt(kept)
  return { base: content?.base ?? null, decl: content?.payload.base_date ?? null, rev: content?.key_revs.base_date ?? 0, reload: loaded.reload }
}

/** Why the write did not happen, in the reader's words. */
export type BaseDateResult = { ok: true } | { ok: false; reason: string }

/** Set (or clear, `null`) the base date of `sourceId` where it is kept: the table's own `base_date.date` (needs the
 * table's `structure`), the cell a `{ ref }` names (needs `update` there), or the config property it names. One
 * undoable Commit. */
export async function setBaseDate(store: WorkspaceStore, sourceId: string, date: string | null): Promise<BaseDateResult> {
  let operations: Operation[]
  try {
    const table = await store.session.read<TableSourceContent>(sourceId)
    const decl = table.content.payload.base_date
    if (!decl) return { ok: false, reason: aiwsT('aiworkspace.reldate.noBase') }
    const ref = decl.ref as { entity_id?: string; selector?: { kind?: string; record_id?: string; field_id?: string; name?: string } } | undefined
    if (ref?.entity_id && ref.selector?.kind === 'table_cell' && ref.selector.record_id && ref.selector.field_id) {
      const [other, record] = await Promise.all([
        store.session.read<TableSourceContent>(ref.entity_id),
        store.session.read<QueryRow>(ref.entity_id, { kind: 'table_record', record_id: ref.selector.record_id } as never),
      ])
      const field = other.content.fields.find((f: FieldDef) => f.field_id === ref.selector!.field_id)
      if (!field) return { ok: false, reason: aiwsT('aiworkspace.reldate.refGone') }
      const expect = { rev: record.content.revs?.[field.field_id] ?? 0 }
      operations = date === null
        ? [{ op: 'table.unset_values', source_id: ref.entity_id, values: [{ record_id: ref.selector.record_id, field_id: field.field_id, expect }] }]
        : [{ op: 'table.set_values', source_id: ref.entity_id, field_type_revs: { [field.field_id]: field.type_rev }, values: [{ record_id: ref.selector.record_id, field_id: field.field_id, value: date, expect }] }]
    } else if (ref?.entity_id && ref.selector?.kind === 'entity_prop' && ref.selector.name) {
      operations = [{ op: 'entity.set_props', entity_id: ref.entity_id, key: 'config', props: { [ref.selector.name]: date } as Json }]
    } else {
      const value: Record<string, Json> = { ...(decl.name ? { name: decl.name } : {}), ...(decl.tz ? { tz: decl.tz } : {}), date }
      operations = [{ op: 'entity.set_keys', entity_id: sourceId, keys: [{ key: 'base_date', value, expect: { rev: table.content.key_revs.base_date ?? 0 } }] }]
    }
  } catch (error) {
    return { ok: false, reason: error instanceof Error ? error.message : String(error) }
  }
  const outcome = await store.submit({ editId: `base-date:${sourceId}`, label: aiwsT('aiworkspace.reldate.setEdit'), operations })
  if (outcome.status === 'accepted' || outcome.status === 'saved_locally') return { ok: true }
  if (outcome.status === 'rejected') {
    const denied = outcome.code === 'PERMISSION_DENIED'
    return { ok: false, reason: denied ? aiwsT('aiworkspace.reldate.setDenied') : outcome.errors?.[0]?.detail ?? outcome.detail ?? outcome.code }
  }
  return { ok: false, reason: aiwsT('aiworkspace.datactl.conflict') }
}
