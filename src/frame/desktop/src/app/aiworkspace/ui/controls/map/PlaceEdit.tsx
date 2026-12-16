/* eslint-disable react-refresh/only-export-components -- the editor and the access check used by its tab */
import { placeDetailConfig } from '@controls/placeDetail'
import { ChevronRight } from 'lucide-react'
import { useCallback, useState } from 'react'
import type { FieldDef, TableSourceContent } from '../../../api/types'
import { EDIT_STATE_LABEL } from '../../../state/edits'
import { useEdit, useEntity, useLoad, useStore, useVersion, useWriteAccess } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { writeOperation } from '../../table/model'
import { UNSET } from '../../values'
import type { Place } from './PlaceDetail'
import './placeEdit.css'

type Props = {
  place: Place
  mapId: string
  fields?: readonly FieldDef[]
  canWrite: boolean
  noWrite: string
  onMore: () => void
}

export function usePlaceEditable(table: string): boolean {
  const source = useEntity(table)
  const { editable } = useWriteAccess(source)
  return editable && !!source?.capabilities.includes('read') && !source.deleted && !source.degraded
}

export function PlaceEditor({ place, mapId, fields, canWrite, noWrite, onMore }: Props) {
  const { t } = useAiwsText()
  const store = useStore()
  const editable = usePlaceEditable(place.sourceId) && canWrite
  const map = useEntity(mapId)
  const description = placeDetailConfig(map?.config?.place_detail).overview?.description ?? 'note'
  const version = useVersion('e:' + place.sourceId)
  const load = useCallback(async () => editable ? store.readBatched<TableSourceContent>(place.sourceId) : undefined,
    [store, editable, place.sourceId])
  const table = useLoad(load, version)
  if (!editable) return <span className="aiws-muted">{noWrite}</span>
  if (table.error) return <div role="alert">{table.error} <button type="button" onClick={table.reload}>{t('aiworkspace.common.retry')}</button></div>
  if (table.data?.entity_id !== place.sourceId) return <span role="status">{t('aiworkspace.blocks.loading')}</span>
  const { payload } = table.data.content
  if (payload.data_mode === 'view') return <span className="aiws-muted">{t('aiworkspace.table.readOnly.query')}</span>
  if (payload.data_mode === 'url_query' || table.data.source) return <span className="aiws-muted">{t('aiworkspace.table.readOnly.external')}</span>
  const text = [...new Set(['title', description])].flatMap(id => {
    const def = fields?.find(f => f.field_id === id)
    return def?.type === 'text' && !def.submitter && !Object.hasOwn(payload.view?.columns ?? {}, id) ? [def] : []
  })
  const key = JSON.stringify([place.sourceId, place.id, text.map(f => [f.field_id, f.type_rev])])
  return <PlaceForm key={key} place={place} fields={text} editId={'map-place:' + key} onMore={fields?.length ? onMore : undefined} />
}

type Draft = { value: string; rev: number }

/** Capture only the fields that have been touched. A remote edit to any other field stays visible and is never resubmitted. */
function PlaceForm({ place, fields, editId, onMore }: {
  place: Place; fields: FieldDef[]; editId: string; onMore?: () => void
}) {
  const { t } = useAiwsText()
  const store = useStore()
  const entry = useEdit(editId)
  const [draft, setDraft] = useState(new Map<string, Draft>())
  const [saving, setSaving] = useState(false)
  const busy = saving || (entry?.state === 'unsaved' && !entry.detail)
  const failed = entry?.state === 'needs_attention' || entry?.state === 'unsaved' && !!entry.detail
  const inputs = fields.map(def => {
    const id = def.field_id
    const title = id === 'title'
    const label = t(title ? 'aiworkspace.map.namePlaceholder' : 'aiworkspace.map.editDescription')
    const required = title || !!def.required && !def.nullable
    const stored = place.row.values[id]
    const current = typeof stored === 'string' ? stored : ''
    const rev = place.row.revs?.[id] ?? 0
    const change = draft.get(id)
    const value = change?.value ?? current
    const dirty = value !== current
    const conflict = dirty && change?.rev !== rev
    const invalid = required && !value.trim()
    const update = (next: string) => {
      const edits = new Map(draft)
      if (next === current) edits.delete(id)
      else edits.set(id, { value: next, rev: dirty && change ? change.rev : rev })
      setDraft(edits)
    }
    return { id, def, title, label, current, rev, value, required, invalid, dirty, conflict, update }
  })
  const changed = inputs.filter(input => input.dirty)
  const conflict = changed.some(input => input.conflict)
  const blocked = busy || !changed.length || inputs.some(input => input.invalid)
  const cancel = () => {
    const remaining = new Map(draft)
    if (conflict) {
      for (const input of changed) if (input.conflict) remaining.delete(input.id)
    } else remaining.clear()
    setDraft(remaining)
    if (failed) void store.dismissEdit(editId)
  }
  const save = async () => {
    if (blocked) return
    const options = {
      editId, label: t('aiworkspace.map.editPlace') + ' · ' + (place.title || place.id),
      operations: changed.map(({ def, value, rev }) => writeOperation(place.sourceId, def, place.id, value || UNSET, rev)),
      mine: Object.fromEntries(changed.map(({ id, value }) => [id, value])), hasMine: true,
    }
    setSaving(true)
    try {
      const result = await store.submit(options)
      if (result.status === 'accepted' || result.status === 'saved_locally') setDraft(new Map())
    } finally { setSaving(false) }
  }

  return <form className="aiws-map-place-edit" data-testid="aiws-map-edit" aria-busy={busy}
    onSubmit={event => { event.preventDefault(); if (!conflict) void save() }}>
    {!fields.length && <span className="aiws-muted">{t('aiworkspace.map.noEditableFields')}</span>}
    {inputs.map(({ id, label, title, value, required, invalid, update, conflict, current }) => {
      const props = { value, required, disabled: busy, 'aria-label': label, 'aria-invalid': invalid }
      return <label key={id}>
        <span>{label}{required && <span className="aiws-required" aria-hidden="true"> *</span>}</span>
        {title
          ? <input {...props} data-testid="aiws-map-edit-title" onChange={event => update(event.target.value)} />
          : <textarea {...props} data-testid="aiws-map-edit-description" rows={4} onChange={event => update(event.target.value)} />}
        {invalid && <small role="alert">{t('aiworkspace.data.record.required', { name: label })}</small>}
        {conflict && <small>{t('aiworkspace.data.conflict.theirs', { value: current || t('aiworkspace.data.value.notSet') })}</small>}
      </label>
    })}
    {!busy && (conflict || failed) && <div role="alert">{conflict ? t('aiworkspace.map.editConflict') : entry?.detail}</div>}
    {!!fields.length && <div className="aiws-map-edit-buttons">
      {(changed.length > 0 || failed) && <button type="button" disabled={busy} onClick={cancel} data-testid="aiws-map-edit-cancel">
        {t(conflict ? 'aiworkspace.data.conflict.useTheirs' : 'aiworkspace.common.cancel')}
      </button>}
      <span role="status">{busy ? t('aiworkspace.cover.saving') : !changed.length && !failed && entry ? EDIT_STATE_LABEL[entry.state] : null}</span>
      {conflict ? <button type="button" className="aiws-primary" data-testid="aiws-map-edit-overwrite" disabled={blocked} onClick={() => void save()}>
        {t('aiworkspace.data.conflict.keepMine')}
      </button> : <button type="submit" className="aiws-primary" disabled={blocked} data-testid="aiws-map-edit-save">{t('aiworkspace.common.save')}</button>}
    </div>}
    {onMore && <button type="button" className="aiws-map-edit-more" data-testid="aiws-map-detail-edit" onClick={onMore}
      disabled={busy || !!changed.length}>{t('aiworkspace.map.moreFields')}<ChevronRight size={18} aria-hidden="true" /></button>}
  </form>
}
