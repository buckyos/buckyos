import { useCallback, useEffect, useMemo, useState } from 'react'
import { Check, Upload } from 'lucide-react'
import { recordRef } from 'buckyos'
import { isHex } from '@controls/cards'
import { placeCheckin, type FormDef } from '@controls/tabledefs'
import { randomId } from '../../api/ids'
import { describeError } from '../../api/session'
import type { FieldDef, Json, Operation, QueryRow, TableSourceContent } from '../../api/types'
import { useEntity, useLoad, useStore, useWorkspaceUi, useWriteAccess } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { stageMediaFile } from '../media/stage'
import { useAclRev } from '../permissions/aclData'
import { orderKeyAfter } from '../surfaces/tree'
import { UNSET } from '../values'
import { footprintActionKey } from './appearance'
import { checkinSettings, object, presets, splitText, stampStyles, type CheckinKind, type StampStyle } from './checkin'
import { canCompose, imageId, loadImage, placeImages, resolveArt, stampLibrary } from './checkinArt'
import { writeOperation } from './model'
import { PostcardPreview } from './Postcard'
import type { Postcard } from './postcardPrint'
import { outcomeReason } from './TableTree'
import './placeStyle.css'

type Props = {
  table: string; record: string; field: FieldDef; config?: Record<string, Json>; stamp?: FormDef['stamp']
}

export function PlaceStyle({ onDone, ...props }: Props & { onDone?: () => void }) {
  const { t } = useAiwsText()
  const source = useEntity(props.table)
  const { editable } = useWriteAccess(source)
  const [open, setOpen] = useState(false)
  const acl = useAclRev()
  if (!editable) return null
  if (onDone) return <div className="aiws-place-style" data-testid="aiws-place-style">
    <Settings key={acl} {...props} close={onDone} />
  </div>
  return <details className="aiws-place-style" data-testid="aiws-place-style" open={open} onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>{t('aiworkspace.foot.style')}</summary>
    {open && <Settings key={acl} {...props} close={() => setOpen(false)} />}
  </details>
}

function Settings(props: Props & { close: () => void }) {
  const [start] = useState(props)
  const { table, record, config, stamp } = start
  const store = useStore()
  const { t } = useAiwsText()
  const load = useCallback(async () => {
    const { content } = await store.session.read<QueryRow>(table, { kind: 'table_record', record_id: record })
    const defaults = placeCheckin(config, content.values.title)
    const [images, stamps] = await Promise.all([
      defaults.media ? placeImages(store, defaults.media.entity_id, table, record).catch(() => []) : [],
      stamp ? stampLibrary(store, stamp.directory.entity_id).catch(() => []) : [],
    ])
    const cover = images.find(r => r.values.role === 'cover')?.values.image
    const row = cover && !content.values.cover ? { ...content, values: { ...content.values, cover } } : content
    return { row, images, stamps, defaults }
  }, [store, table, record, config, stamp])
  const { data, error } = useLoad(load)
  if (error) return <span role="alert">{error}</span>
  if (!data) return <span>{t('aiworkspace.blocks.loading')}</span>
  return <Editor {...start} {...data} />
}

type Slot = 'cover' | 'motif'
type StagedPhoto = { file: File; image: HTMLImageElement }
const labels = {
  accent: 'aiworkspace.table.card.look.accent', ink: 'aiworkspace.canvas.reading.ink', paper: 'aiworkspace.foot.paper',
  classic: 'aiworkspace.foot.classic', ticket: 'aiworkspace.foot.ticket', petal: 'aiworkspace.foot.petal',
}
const slots = { cover: 'aiworkspace.foot.background', motif: 'aiworkspace.foot.motif' }
const colors = ['accent', 'paper', 'ink', ...stampStyles] as const
const kinds = ['arrive', 'leave'] as const

function Editor({ table, record, field, stamp, config, row, images, stamps, defaults, close }: Props & {
  row: QueryRow; images: QueryRow[]; stamps: { name: string; id: string }[]; defaults: ReturnType<typeof placeCheckin>; close: () => void
}) {
  const store = useStore()
  const { t } = useAiwsText()
  const source = useEntity(table)
  const parent = source?.parent_id
  const canCreate = useEntity(parent ?? '')?.capabilities.includes('structure')
  const mediaId = defaults.media?.entity_id
  const canAppend = useWriteAccess(useEntity(mediaId ?? ''), 'append').editable
  const directory = stamp?.directory.entity_id
  const canAddStamp = useWriteAccess(useEntity(directory ?? ''), 'append').editable && store.session.info().owner
  const original = object(row.values.ext)
  const [local, setLocal] = useState(() => object(original.checkin))
  const [stampId, setStampId] = useState(() => stamp ? row.values[stamp.field] : undefined)
  const [uploads, setUploads] = useState<Partial<Record<Slot, StagedPhoto>>>({})
  const [kind, setKind] = useState<CheckinKind>('arrive')
  const [style, setStyle] = useState<StampStyle>('classic')
  const [now, setNow] = useState(Date.now)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const { entities } = useWorkspaceUi()
  const assets = useMemo(() => {
    const names = new Map(images.map(i => [imageId(i.values.image), String(i.values.title ?? '')]))
    return entities.filter(e => e.type_id === 'buckyos.asset-ref' && canCompose(e) && e.media_type?.startsWith('image/'))
      .map(e => ({ id: e.entity_id, name: names.get(e.entity_id) || e.name || e.entity_id, related: names.has(e.entity_id) }))
      .sort((a, b) => Number(b.related) - Number(a.related))
  }, [entities, images])
  const { cover, motif } = local
  useEffect(() => {
    const interval = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(interval)
  }, [])
  const { data: art } = useLoad(useCallback(() => {
    const values = { ...row.values, ext: { checkin: { cover, motif } }, ...(stamp ? { [stamp.field]: stampId ?? null } : {}) }
    return resolveArt(store, values, config, stamp?.field, directory)
  }, [store, row, config, stamp, stampId, directory, cover, motif]))
  const { notes, palette, onAccent, tz } = checkinSettings({ checkin: local }, defaults)
  const card: Postcard = {
    ...art, ...(uploads.cover ? { cover: uploads.cover.image } : {}), ...(uploads.motif ? { motif: uploads.motif.image, tint: false } : {}),
    name: String(row.values.title ?? ''), at: now, tz: tz ?? Intl.DateTimeFormat().resolvedOptions().timeZone ?? 'UTC',
    action: t(footprintActionKey(kind)), kind, note: notes[kind], palette, style,
  }

  const change = (key: string, value?: Json) => setLocal(prev => {
    const next = { ...prev }
    if (value === undefined) delete next[key]
    else next[key] = value
    return next
  })
  const pick = (slot: Slot, choice: string) => {
    setUploads(prev => ({ ...prev, [slot]: undefined }))
    if (slot === 'motif' && stamp) {
      setStampId(choice && choice !== '-' ? choice : undefined)
    }
    change(slot, choice === '-' ? null : choice && !(slot === 'motif' && stamp) ? { entity_id: choice } : undefined)
  }
  const upload = async (slot: Slot, file: File) => {
    setBusy(true)
    setError('')
    try {
      const image = await loadImage(file)
      setUploads(prev => ({ ...prev, [slot]: { file, image } }))
    } catch { setError(t('aiworkspace.table.ref.invalidImage')) }
    finally { setBusy(false) }
  }
  const save = async () => {
    setBusy(true)
    setError('')
    try {
      const operations: Operation[] = []
      const checkin: Record<string, Json> = { ...local, version: 1 }
      let selected = stampId
      for (const slot of ['cover', 'motif'] as const) {
        const file = uploads[slot]?.file
        if (!file) continue
        const { payload, facts } = await stageMediaFile(store, file)
        if (facts.kind !== 'image') throw Error(t('aiworkspace.table.ref.invalidImage'))
        if (slot === 'motif' && directory) {
          selected = payload.object_id
          delete checkin.motif
          if (!stamps.some(s => s.id === selected)) operations.push({ op: 'dir.set_member', entity_id: directory,
            name: crypto.randomUUID() + '.' + file.type.slice(6).replace(/[^a-z0-9]+/g, ''), member: { kind: 'file', object_id: selected }, expect: { rev: 0 } })
        } else {
          if (!parent || !canCreate) throw Error(t('aiworkspace.table.ref.unavailable'))
          const id = randomId('a')
          operations.push({ op: 'entity.create', type_id: 'buckyos.asset-ref', entity_id: id, parent_id: parent,
            order_key: orderKeyAfter(store, parent, null), name: file.name, payload })
          checkin[slot] = { entity_id: id }
          if (slot === 'cover' && mediaId && canAppend) operations.push({ op: 'table.insert_records', source_id: mediaId,
            records: [{ record_id: randomId('r'), values: { title: file.name, place: recordRef(table, record), role: 'gallery', image: { entity_id: id } } }] })
        }
      }
      if (stamp && selected !== row.values[stamp.field]) {
        const source = await store.readBatched<TableSourceContent>(table)
        const target = source.content.fields.find(f => f.field_id === stamp.field && f.type === 'text')
        if (!target) throw Error(t('aiworkspace.table.ref.unavailable'))
        operations.push(writeOperation(table, target, record, selected ?? UNSET, row.revs[stamp.field] ?? 0))
      }
      operations.push(writeOperation(table, field, record, { ...original, checkin }, row.revs.ext ?? 0))
      const result = await store.submit({ operations, editId: 'checkin:' + table + '/' + record, label: t('aiworkspace.foot.style') })
      if (result.status !== 'accepted' && result.status !== 'saved_locally') throw Error(outcomeReason(result))
      close()
    } catch (e) { setError(describeError(e)) }
    finally { setBusy(false) }
  }

  const overrides = object(local.palette)
  const inks = object(overrides.stamp_inks)
  const fields = colors.map(key => {
    const stamp = key === 'classic' || key === 'ticket' || key === 'petal'
    const actual = stamp ? palette.stamp_inks[key] : palette[key]
    const raw = stamp ? inks[key] : overrides[key]
    const value = raw === undefined ? actual : String(raw)
    const update = (color: string) => change('palette', stamp ? { ...overrides, stamp_inks: { ...inks, [key]: color } } : { ...overrides, [key]: color })
    return { key, value, actual, update, invalid: !isHex(value), contrast: value.toUpperCase() !== actual.toUpperCase() }
  })
  const problem = fields.some(f => f.invalid) ? 'aiworkspace.foot.badHex' : fields.some(f => f.contrast) ? 'aiworkspace.foot.contrast' : ''
  const active = { background: palette.accent, color: onAccent, borderColor: palette.accent }
  return <fieldset disabled={busy}>
    <div className="aiws-style-preview" style={{ background: palette.paper, color: palette.ink }}>
      <PostcardPreview card={card} />
      <div className="aiws-style-actions">{kinds.map(action => <button key={action} type="button"
        aria-pressed={kind === action} style={kind === action ? active : undefined} onClick={() => setKind(action)}>
        {kind === action && <Check size={14} />}{t(footprintActionKey(action))}</button>)}</div>
      <div className="aiws-style-stamps">{stampStyles.map(s => <button type="button" key={s} aria-pressed={s === style}
        style={s === style ? { borderColor: palette.accent } : undefined} onClick={() => setStyle(s)}>
        <PostcardPreview card={{ ...card, style: s }} stampOnly />
        <span>{s === style && <Check size={14} />}{t(labels[s])}</span>
      </button>)}</div>
    </div>
    <div className="aiws-style-actions">
      <button type="button" onClick={() => change('palette', presets.vermilion)}>{t('aiworkspace.foot.vermilion')}</button>
      <button type="button" onClick={() => change('palette', presets.bamboo)}>{t('aiworkspace.foot.bamboo')}</button>
      <button type="button" data-testid="place-style-reset" onClick={() => change('palette')}>{t('aiworkspace.foot.resetColors')}</button>
    </div>
    <div className="aiws-style-colors">{fields.map(({ key, value, actual, update, invalid, contrast }) => <div key={key}>
      <label htmlFor={'place-style-' + record + '-' + key}>{t(labels[key])}</label>
      <div><input type="color" aria-label={t(labels[key])} value={actual} onChange={e => update(e.target.value)} />
        <input id={'place-style-' + record + '-' + key} data-testid={'place-style-' + key} type="text" spellCheck={false} maxLength={7}
          value={value} aria-invalid={invalid || contrast} onChange={e => update(e.target.value)} /></div>
    </div>)}</div>
    {problem && <span role="alert">{t(problem)}</span>}
    {kinds.map(action => <label key={action}>{t(action === 'arrive' ? 'aiworkspace.foot.arriveNote' : 'aiworkspace.foot.leaveNote')}
      <input type="text" data-testid={'place-style-note-' + action} value={notes[action]} onChange={e => change('notes',
        { ...object(local.notes), [action]: splitText(e.target.value).slice(0, 32).join('') })} />
    </label>)}
    {(['cover', 'motif'] as const).map(slot => {
      const seal = slot === 'motif' && stamp
      const raw = local[slot]
      const selected = (seal && stampId ? String(stampId) : imageId(raw)) || (raw === null ? '-' : '')
      const choices = seal ? stamps : assets
      return <div className="aiws-style-asset" key={slot}>
        <label>{t(slots[slot])}
          <select data-testid={'place-style-' + slot} value={uploads[slot] ? '+' : selected} onChange={e => pick(slot, e.target.value)}>
            <option value="">{t('aiworkspace.canvas.color.default')}</option>
            <option value="-">{t('aiworkspace.foot.noArtwork')}</option>
            {uploads[slot] && <option value="+" disabled>{uploads[slot].file.name}</option>}
            {selected && selected !== '-' && !choices.some(c => c.id === selected) && <option disabled value={selected}>{t('aiworkspace.foot.unavailable')}</option>}
            {choices.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        </label>
        {(seal ? canAddStamp : canCreate) && <label className="aiws-style-upload" title={t('aiworkspace.common.upload')}>
          <Upload size={18} /><input type="file" aria-label={t('aiworkspace.common.upload') + ' ' + t(slots[slot])} accept="image/*"
            onChange={e => { const file = e.target.files?.[0]; e.target.value = ''; if (file) void upload(slot, file) }} />
        </label>}
      </div>
    })}
    {error && <span role="alert">{error}</span>}
    <div className="aiws-style-actions">
      <button type="button" onClick={close}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" data-testid="place-style-save" disabled={!!problem} style={active} onClick={() => void save()}>{t('aiworkspace.common.save')}</button>
    </div>
  </fieldset>
}
