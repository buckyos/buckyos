import { useWorkspaceRoot } from '../window'
import { useState } from 'react'
import { createPortal } from 'react-dom'
import { visibleDurations } from './footprints'
import { FOOTPRINT_SCHEMA_ID } from 'buckyos'
import { X } from 'lucide-react'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import type { CellPayload } from '../../api/types'
import { useEntity, useReadOnlyReason, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useProjectedRecords } from '../controls/data/records'
import { surfaceOf } from '../controls/schedule/params'
import { usePhone } from '../shell/shellContext'
import { itemStyles } from './appearance'
import { FootprintLayer, FootprintPanel, type VisitFields } from './FootprintPanel'
import { OriginalRecord } from './RecordLinks'
import { styledItem } from './TableItem'

type Props = { bindings: NonNullable<CellPayload['bindings']>; source: string; cellId?: string; fields: VisitFields }

/** A single in-place visit panel shared by a Block's grid, cards and record details. */
export function FootprintActions({ bindings, source, cellId, fields, item, close }: Props & { item?: string; close: () => void }) {
  const [mine, show] = useState(false)
  const { t } = useAiwsText()
  const cancel = () => { show(false); close() }
  const open = item || mine
  return <>
    {fields.mine && <button type="button" className="aiws-table-foot-btn aiws-foot-shortcut" data-testid="aiws-foot-mine" onClick={() => show(true)}>{t('aiworkspace.foot.mine')}</button>}
    {open && <Visits key={item ?? 'mine'} source={source} fields={fields} cellId={cellId} bindings={bindings} item={item} close={cancel} />}
  </>
}

export function Visits({ bindings, source, cellId, fields, item, close }: Props & { item?: string; close: () => void }) {
  const phone = usePhone()
  const [record, view] = useState('')
  const back = record ? () => view('') : close
  useMobileBackHandler(phone && !item && !record ? close : null)
  const text = useAiwsText()
  const { t } = text
  const store = useStore()
  const reason = useReadOnlyReason()
  const id = bindings.footprints.entity_id
  const entity = useEntity(id)
  const read = !entity?.deleted && entity?.capabilities.includes('read') && entity.schema_id === FOOTPRINT_SCHEMA_ID
  const append = read && entity && entity.capabilities.includes('append') && !entity.source
  const actor = store.session.info().did
  const visits = useProjectedRecords(read && actor ? id : undefined, undefined,
    { op: 'cmp', field_id: 'actor', operator: 'eq', value: actor ?? '' })
  const rows = visits.rows.filter(row => row.values.actor === actor && ['signed', 'self'].includes(String(row.values.attribution)))
    .sort((a,b) => Date.parse(String(b.values.occurred_at)) - Date.parse(String(a.values.occurred_at)))
  const columns = visits.fields.map(field => ({ field, width: 0 }))
  const timeline = itemStyles(visits.schemaId, columns, false).find(s => s.id === 'footprint.timeline')
  const duration = visibleDurations(rows)
  const unavailable = t('aiworkspace.table.ref.unavailable')
  const loading = !actor ? t('aiworkspace.foot.identity') : !read ? unavailable :
    item && (!append || reason) ? reason || t('aiworkspace.table.readOnly.noAppend') :
    visits.error || (visits.loading ? '…' : !timeline ? unavailable : null)
  const matching = visits.fields.some(f => f.field_id === 'item' && f.ref_table === source)
  const panel = <div className={'aiws-table-record aiws-visit-panel' + (phone ? ' is-phone' : '')}
    role="dialog" aria-modal="true" aria-label={t(item ? 'aiworkspace.foot.add' : 'aiworkspace.foot.mine')} data-testid="aiws-visit-panel" onPointerDown={e => e.stopPropagation()}
    onClick={e => e.stopPropagation()} onKeyDown={e => { if (e.key === 'Escape') { e.stopPropagation(); back() } }}>
    {record && read ? <FootprintPanel sourceId={id} surfaceId={surfaceOf(store, cellId)} bindings={bindings}
      fields={[...visits.fields]} state={{ kind: 'edit', recordId: record }} canAppend={!!append && !reason} canDelete={false} onClose={back} />
      : !loading && item && matching ? <FootprintPanel sourceId={id} surfaceId={surfaceOf(store, cellId)}
      state={{ kind: 'new' }} preset={{ itemId: item, placeId: '', place: {}, fields }} bindings={bindings}
      fields={[...visits.fields]} canAppend canDelete={false} onClose={close} /> : <>
      <div className="aiws-table-record-head">
        <b className="aiws-table-record-title">{t(item ? 'aiworkspace.foot.add' : 'aiworkspace.foot.mine')}</b>
        <button type="button" className="aiws-table-btn" onClick={close} aria-label={t('aiworkspace.common.close')}><X size={18} /></button>
      </div>
      <div className="aiws-table-record-body">
        {loading || (item ? unavailable : !rows.length ? t('aiworkspace.foot.empty') : timeline && rows.map(row =>
          <article key={row.record_id} data-record-id={row.record_id}>
            {styledItem(timeline, row, columns, duration.get(row.record_id), text, true)}
            <button type="button" className="aiws-table-btn" onClick={() => view(row.record_id)}>{t('aiworkspace.foot.view')}</button>
            {visits.fields.filter(f => (f.field_id === 'item' || f.field_id === 'place') && row.values[f.field_id]).map(field =>
              <div key={field.field_id}><OriginalRecord field={field} value={row.values[field.field_id]} onClose={close} /></div>)}
          </article>))}
      </div>
    </>}
  </div>
  return createPortal(<FootprintLayer active={!!item || !!record} onClose={back}>{panel}</FootprintLayer>, useWorkspaceRoot())
}
