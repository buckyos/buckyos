import { useCallback, useState } from 'react'
import { ArrowUpRight, MapPin } from 'lucide-react'
import { acceptsCardRole, cardFields, cardRoles, type CardConfig, type CardFields, type CardRole } from '@controls/cards'
import { PlaceLink, RecordRefDisplay } from './recordRefs'
import type { AssetContent, FieldDef, Json, QueryRow } from '../../api/types'
import { useEntity, useLoad, useStore, useVersion } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { Thumb, type PreviewFile } from '../directory/parts'
import type { RelBase } from '../reldates'
import { shownValue } from './model'
import { CellDisplay } from './RecordForm'
import './cards.css'

type Fields = CardFields<FieldDef>
function empty(value: Json | undefined) {
  return value == null || (typeof value === 'string' ? !value.trim() : Array.isArray(value) && !value.length)
}

export function CardValue({ row, field, base, fallback }: { row: QueryRow; field?: FieldDef; base?: RelBase | null; fallback?: string }) {
  const value = field && row.values[field.field_id]
  if (!field || empty(value)) return fallback ?? null
  if (field.type === 'object_ref' && field.ref_purpose === 'record' && fallback) return <RecordRefDisplay field={field} value={value} variant="name" />
  return <CellDisplay def={field} value={value} shown={shownValue(field, value, base, true)} />
}

function Picture({ value, photo }: { value: Json; photo?: PreviewFile }) {
  const store = useStore()
  const ref = value as { entity_id?: string; workspace_id?: string }
  const entity = useEntity(!ref.workspace_id && typeof ref.entity_id === 'string' ? ref.entity_id : '')
  const id = entity && !entity.deleted && entity.capabilities.includes('read') && entity.type_id === 'buckyos.asset-ref' &&
    entity.media_type?.startsWith('image/') ? entity.entity_id : ''
  const version = useVersion('e:' + id)
  const load = useCallback(async () => id ? store.readBatched<AssetContent>(id) : undefined, [store, id])
  const { data, error } = useLoad(load, version)
  const asset = id && !error && data?.entity_id === id && data.content.availability === 'available' ? data.content.payload : undefined
  if (!asset?.object_id) return photo ? <Thumb kind="file" name={photo.name} member={photo.member} /> : null
  return <Thumb kind="file" name={asset.file_name ?? id}
    member={{ kind: 'file', object_id: asset.object_id, media_type: entity?.media_type ?? undefined, size: asset.size }} />
}

export function CardContent({ row, fields, photo, base, singleDay }: {
  row: QueryRow; fields: Fields; photo?: PreviewFile; base?: RelBase | null; singleDay?: boolean
}) {
  const { t, locale } = useAiwsText()
  const get = (field?: FieldDef) => field && row.values[field.field_id]
  const text = (field?: FieldDef) => field && !empty(get(field)) ? shownValue(field, get(field), base, true).trim() : ''
  const period = text(fields.period)
  const bilingual = fields.period?.type === 'select' && /^(\p{Script=Han}+) · (\p{Script=Latin}+)$/u.exec(period)
  const time = text(fields.time) || (bilingual && bilingual[2].toLowerCase() === get(fields.period) ? bilingual[locale.startsWith('zh') ? 1 : 2] : period)
  const date = !singleDay && fields.mode === 'summary' && text(fields.date)
  const timing = [date, time || ((fields.time || fields.period) && t('aiworkspace.table.card.unspecified'))].filter(Boolean).join(' · ')
  const place = empty(get(fields.place)) ? fields.location : fields.place
  const address = place?.type === 'text' && text(place)
  const showStatus = !empty(get(fields.status))
  const picture = get(fields.thumbnail)
  const action = fields.action && <span className="aiws-card-action" title={t('aiworkspace.blocks.note.details')}>
    <span>{t('aiworkspace.blocks.note.details')}</span><ArrowUpRight size={15} aria-hidden="true" />
  </span>
  return <div className="aiws-card-body" data-mode={fields.mode}>
    {fields.thumbnail && picture ? <Picture value={picture} photo={photo} /> :
      photo && <Thumb kind="file" name={photo.name} member={photo.member} />}
    <div className="aiws-card-main">
      {timing && <div className="aiws-card-start"><time>{timing}</time>{action}</div>}
      <div className="aiws-card-start">
        <strong><CardValue row={row} field={fields.title} base={base} fallback={t('aiworkspace.table.record.untitled')} /></strong>
        {!timing && action}
      </div>
      {!empty(get(place)) && <span className="aiws-card-place">
        <MapPin size={13} aria-hidden="true" />
        {address ? <PlaceLink place={{ address }} text={address === text(fields.title) ? t('aiworkspace.map.navigateHere') : address} />
          : place?.ref_purpose === 'record' ? <RecordRefDisplay field={place} value={get(place)} shownTitle={text(fields.title)} />
          : <CardValue row={row} field={place} />}
      </span>}
      {!empty(get(fields.summary)) && <span className="aiws-card-summary"><CardValue row={row} field={fields.summary} base={base} /></span>}
    </div>
    {showStatus && <span className="aiws-card-tail"><CardValue row={row} field={fields.status} /></span>}
  </div>
}

const roleLabels: Record<CardRole, string> = {
  title: 'aiworkspace.data.tree.titleField', date: 'aiworkspace.label.fmt.date', time: 'aiworkspace.label.fmt.time',
  period: 'aiworkspace.table.card.period', place: 'aiworkspace.map.detail', location: 'aiworkspace.calendar.field.location',
  summary: 'aiworkspace.table.card.summary', group: 'aiworkspace.table.card.group', status: 'aiworkspace.todo.field.status',
  thumbnail: 'aiworkspace.table.card.thumbnail',
}

export function CardSetup({ current, fields, row, base, save }: {
  current?: Json; fields: FieldDef[]; row?: QueryRow; base?: RelBase | null
  save: (change: CardConfig | null) => Promise<void>
}) {
  const { t } = useAiwsText()
  const [initial] = useState(current)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [draft, setDraft] = useState<CardConfig>(() => current && typeof current === 'object' && !Array.isArray(current) ?
    current as CardConfig : { mode: 'timeline', title: fields.find(f => acceptsCardRole('title', f))?.field_id })
  const mapped = cardFields(draft, fields)
  const grouped = draft.mode === 'grouped'
  const invalid = !mapped || (grouped && !mapped.group) || cardRoles.some(role => !!draft[role] && !mapped[role])
  const group = mapped?.group
  const submit = async (card: CardConfig | null) => {
    if (busy) return
    if (JSON.stringify(initial) !== JSON.stringify(current)) { setError(t('aiworkspace.datactl.conflict')); return }
    setBusy(true)
    setError('')
    try { await save(card) } catch (e) { setError(String(e)) } finally { setBusy(false) }
  }
  return <div className="aiws-card-setup" data-testid="aiws-card-setup">
    <label>{t('aiworkspace.table.itemStyle')}
      <select data-testid="aiws-card-mode" value={draft.mode} onChange={e => {
        const next = { ...draft, mode: e.target.value as CardConfig['mode'] }
        if (next.mode !== 'grouped') { delete next.group; delete next.common }
        setDraft(next)
      }}>
        <option value="timeline">{t('aiworkspace.table.item.footprint.timeline')}</option>
        <option value="grouped">{t('aiworkspace.table.card.parallel')}</option>
        <option value="summary">{t('aiworkspace.table.card.summary')}</option>
      </select>
    </label>
    {cardRoles.filter(role => role !== 'group' || grouped).map(role => {
      const missing = draft[role] && !mapped?.[role]
      return <label key={role}>{t(roleLabels[role])}
        <select data-testid={'aiws-card-field-' + role} value={draft[role] ?? ''} aria-invalid={!!missing}
          required={role === 'title' || role === 'group'} onChange={e => {
            const next = { ...draft }
            if (e.target.value) next[role] = e.target.value
            else delete next[role]
            if (role === 'group') delete next.common
            setDraft(next)
          }}>
          <option value="">—</option>
          {missing && <option disabled value={draft[role]}>{t('aiworkspace.table.ref.unavailable')}</option>}
          {fields.filter(field => acceptsCardRole(role, field)).map(field => <option key={field.field_id} value={field.field_id}>{field.name}</option>)}
        </select>
      </label>
    })}
    {grouped && group && (group.type === 'text' || group.type === 'select') && <label>{t('aiworkspace.table.card.common')}
      {group.type === 'select' ? <select value={draft.common ?? ''} onChange={e => setDraft({ ...draft, common: e.target.value })}>
        <option value="">—</option>
        {group.options?.map(o => <option key={o.option_id} value={o.option_id}>{o.label}</option>)}
      </select> : <input value={draft.common ?? ''} onChange={e => setDraft({ ...draft, common: e.target.value })} />}
    </label>}
    <label>{t('aiworkspace.blocks.note.details')}<input type="checkbox" checked={draft.action === 'open'} onChange={e => {
      const next = { ...draft }
      if (e.target.checked) next.action = 'open'
      else delete next.action
      setDraft(next)
    }} /></label>
    {mapped && row && <div className="aiws-card-example">
      <span className="aiws-muted">{t('aiworkspace.directory.preview')}</span>
      <CardContent row={row} fields={mapped} base={base} />
    </div>}
    {error && <span className="aiws-error" role="alert">{error}</span>}
    <div className="aiws-table-pop-actions">
      {!!current && <button type="button" disabled={busy} onClick={() => void submit(null)}>{t('aiworkspace.table.item.default')}</button>}
      <button type="button" className="is-primary" data-testid="aiws-card-save" disabled={busy || invalid} onClick={() => void submit(draft)}>{t('aiworkspace.common.save')}</button>
    </div>
  </div>
}
