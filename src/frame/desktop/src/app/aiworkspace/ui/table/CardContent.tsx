import { createElement, Fragment, useCallback, useState, type ReactNode } from 'react'
import { ArrowUpRight, ImageIcon, MapPin, MoreHorizontal, UserPlus } from 'lucide-react'
import { acceptsCardRole, cardFields, cardLook, cardRoles, CARD_STYLES, isRendererRef, type CardAppearance, type CardConfig, type CardFamily, type CardFields, type CardRole } from '@controls/cards'
import { cardClass, type CardNode, type CardProgram, MAX_CARD_SOURCE } from '@controls/cardRenderer'
import { walkingTotal, type MapRoute } from '@controls/map'
import { walkingSummary } from '../controls/map/walkingText'
import { PlaceLink, RecordRefDisplay } from './recordRefs'
import type { AssetContent, FieldDef, Json, QueryRow } from '../../api/types'
import { useEntity, useLoad, useStore, useVersion } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { Thumb, type PreviewFile } from '../directory/parts'
import { useAclRev, useWorkspaceCaps } from '../permissions/aclData'
import type { RelBase } from '../reldates'
import { lookStyle } from './cardLook'
import { shownValue } from './model'
import { CellDisplay, OptionIcon } from './RecordForm'
import { formatMoney, moneyParts } from '../values'
import { anchorOf, type AnchorRect } from './TablePop'
import { useCardRenderer, type RenderedCard } from './useCardRenderer'
import { buildCard, exampleCard, useRendererOptions } from './cardAuthoring'
import './cardEditor.css'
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

export function CardPicture({ value }: { value: Json }) {
  const store = useStore()
  const acl = useAclRev()
  const ref = value as { entity_id?: string; workspace_id?: string }
  const entity = useEntity(!ref.workspace_id && typeof ref.entity_id === 'string' ? ref.entity_id : '')
  const id = entity && !entity.deleted && entity.capabilities.includes('read') && entity.type_id === 'buckyos.asset-ref' &&
    entity.media_type?.startsWith('image/') ? entity.entity_id : ''
  const version = useVersion('e:' + id)
  const load = useCallback(async () => id ? { acl, asset: await store.readBatched<AssetContent>(id) } : undefined, [store, id, acl])
  const { data, error } = useLoad(load, version)
  const read = !error && data?.acl === acl ? data.asset : undefined
  const asset = id && read?.entity_id === id && read.capabilities.includes('read') && read.content.availability === 'available' ? read.content.payload : undefined
  if (!asset?.object_id) return null
  return <Thumb kind="file" name={asset.file_name ?? id}
    member={{ kind: 'file', object_id: asset.object_id, media_type: entity?.media_type ?? undefined, size: asset.size }} />
}

export function CardContent({ row, fields, photo, base, singleDay, actionButton, fold, route, minutes, onField, computed, rendered, onOpen }: {
  computed?: ReadonlySet<string>
  rendered?: RenderedCard
  onOpen?: () => void
  onField?: (field: FieldDef, anchor: AnchorRect) => void
  fold?: ReactNode; route?: MapRoute; minutes?: Json
  actionButton?: ReactNode
  row: QueryRow; fields: Fields; photo?: PreviewFile; base?: RelBase | null; singleDay?: boolean
}) {
  const language = useAiwsText()
  const { t, locale } = language
  const get = (field?: FieldDef) => field && row.values[field.field_id]
  const text = (field?: FieldDef) => field && !empty(get(field)) ? shownValue(field, get(field), base, true).trim() : ''
  const period = text(fields.period)
  const bilingual = fields.period?.type === 'select' && /^(\p{Script=Han}+) · (\p{Script=Latin}+)$/u.exec(period)
  const time = text(fields.time) || (bilingual && bilingual[2].toLowerCase() === get(fields.period) ? bilingual[locale.startsWith('zh') ? 1 : 2] : period)
  const start = text(fields.date)
  const end = text(fields.end_date)
  const range = end && end !== start ? [start, end].filter(Boolean).join(' – ') : start
  const date = !singleDay && fields.mode === 'summary' && (range || (fields.date && !fields.time && t('aiworkspace.table.card.unspecified')))
  const duration = typeof minutes === 'number' && minutes > 0 && t('aiworkspace.map.minutes', { n: minutes })
  const timing = [date, time || (!duration && (fields.time || fields.period) && t('aiworkspace.table.card.unspecified')), duration].filter(Boolean).join(' · ')
  const place = empty(get(fields.place)) ? fields.location : fields.place
  const address = place?.type === 'text' && text(place)
  const kind = fields.kind?.options?.find(o => o.option_id === get(fields.kind))
  const writable = (field: FieldDef) => !field.submitter && !computed?.has(field.field_id)
  const edit = (field: FieldDef, value: ReactNode, role: string) => onField && writable(field)
    ? <button type="button" className="aiws-card-field" data-testid={'aiws-card-' + role} data-field-id={field.field_id}
        title={field.name} onPointerDown={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); onField(field, anchorOf(e.currentTarget)) }}>{value}</button>
    : <span data-field-id={field.field_id}>{value}</span>
  const status = fields.status && (!empty(get(fields.status)) || (onField && writable(fields.status))) &&
    edit(fields.status, <CardValue row={row} field={fields.status} fallback={t('aiworkspace.data.value.notSet')} />, 'status')
  const people = fields.assignee && (!empty(get(fields.assignee)) || (onField && writable(fields.assignee))) &&
    edit(fields.assignee, empty(get(fields.assignee)) ? <><UserPlus size={14} />{t('aiworkspace.table.card.assign')}</> :
      <CardValue row={row} field={fields.assignee} />, 'assignee')
  const amount = !empty(get(fields.paid)) ? fields.paid : !empty(get(fields.quote)) ? fields.quote : undefined
  const money = moneyParts(get(amount))
  const currency = money?.currency ?? get(fields.currency)
  const digits = money?.amount ?? text(amount)
  const price = typeof currency === 'string' && /^[a-z]{3}$/i.test(currency) && /^-?\d+(?:\.\d+)?$/.test(digits)
    ? formatMoney(digits, currency.toUpperCase(), digits.split('.')[1]?.length ?? 0) : [text(fields.currency), digits].filter(Boolean).join(' ')
  const paymentFor = (prefix?: string) => amount && edit(amount, <span className="aiws-card-price">
    <small>{prefix || t(amount === fields.paid ? 'aiworkspace.table.card.paid' : 'aiworkspace.table.card.quote')}</small> {price}
  </span>, 'amount')
  const picture = get(fields.thumbnail)
  const thumbnail = fields.style === 'compact' ? null : fields.thumbnail && picture ? <CardPicture value={picture} /> :
    photo && <Thumb kind="file" name={photo.name} member={photo.member} />
  const title = <CardValue row={row} field={fields.title} base={base} fallback={t('aiworkspace.table.record.untitled')} />
  const details = <span className="aiws-card-action" title={t('aiworkspace.blocks.note.details')}>
    <span>{t('aiworkspace.blocks.note.details')}</span><ArrowUpRight size={15} aria-hidden="true" />
  </span>
  if (rendered && fields.mode === 'summary') {
    const fieldValue = (name: string) => {
      if (name === 'status') return status
      if (name === 'assignee') return people
      if (name === 'title') return title
      if (name === 'thumbnail') return thumbnail
      const field = rendered.roles[name]
      if (!field || empty(get(field))) return null
      const value = <CardValue row={row} field={field} base={base} />
      return field.type === 'object_ref' ? value : edit(field, value, name)
    }
    const used = new Set<string>()
    const actionFor = (name: string) => {
      if (used.has(name)) return null
      used.add(name)
      if (name === 'fold') return fold
      if (name === 'more') return actionButton
      if (name === 'open') return onOpen ? <button type="button" className="aiws-card-field" data-testid="aiws-card-open"
        aria-label={t('aiworkspace.blocks.note.details')} onPointerDown={e => e.stopPropagation()}
        onClick={e => { e.stopPropagation(); onOpen() }}>{details}</button> : details
    }
    const content = (node: CardNode): ReactNode => {
      if (typeof node === 'string') return node
      if (node.tag === 'Field') return fieldValue(node.name!)
      if (node.tag === 'Amount') return paymentFor(node.prefix)
      if (node.tag === 'Action') return actionFor(node.name!)
      return createElement(node.tag, { 'data-card-element': '', className: cardClass(node.className) },
        node.children?.length ? node.children.map((child, index) => <Fragment key={index}>{content(child)}</Fragment>) : undefined)
    }
    const body = content(rendered.node)
    const missingFold = actionFor('fold')
    const missingMenu = actionFor('more')
    return <div className="aiws-card-body aiws-card-rendered" data-card-scope={rendered.scope} data-testid="aiws-card-rendered">
      {(missingFold || missingMenu) && <div className="aiws-card-spare">{missingFold}{missingMenu}</div>}
      {body}
    </div>
  }
  const action = actionButton || fields.action && details
  const payment = paymentFor()
  const pairAmount = fields.amount_position === 'status' && status && payment
  // `compact` is text only; `media` and `cover` place the same picture, and a card without a style is as it ever was
  return <div className="aiws-card-body" data-mode={fields.mode} data-style={fields.style}>
    {thumbnail}
    {fields.mode === 'summary' && fields.style === 'media' && <span className="aiws-card-placeholder" title={kind?.label} aria-hidden="true">
      {kind?.icon && <OptionIcon option={kind} size={28} />}<ImageIcon size={24} />
    </span>}
    <div className="aiws-card-main">
      {timing && <div className="aiws-card-start"><time>{fields.mode === 'summary' ?
        timing.split(/( [·–] )/).map((part, i) => i % 2 ? part : <span key={i}>{part}</span>) : timing}</time>{action}</div>}
      <div className="aiws-card-start">
        {fold}{kind && <span className="aiws-card-kind" title={kind.label}>{kind.icon ? <OptionIcon option={kind} size={17} /> : kind.label}</span>}<strong>{title}</strong>
        {!timing && action}
      </div>
      {route ? <>
        <span className="aiws-card-place">
          <MapPin size={13} aria-hidden="true" />
          <span>{route.from?.title || t('aiworkspace.map.missingPlace')} → {route.to?.title || t('aiworkspace.map.missingPlace')}</span>
          {route.to && <PlaceLink place={route.to} mode={route.mode} />}
        </span>
        <span className="aiws-card-route" data-testid="aiws-card-route">{route.mode ? t(`aiworkspace.map.mode.${route.mode}`) : route.method || t('aiworkspace.map.missingMode')}
          {route.mode === 'walking' && ' · ' + (route.input && !route.segments[0].walk ? t('aiworkspace.map.walkIdle') : walkingSummary(language, walkingTotal(route.segments)))}
        </span>
      </> : !empty(get(place)) && <span className="aiws-card-place">
        <MapPin size={13} aria-hidden="true" />
        {address ? <PlaceLink place={{ address }} text={address === text(fields.title) ? t('aiworkspace.map.navigateHere') : address} />
          : place?.ref_purpose === 'record' ? <RecordRefDisplay field={place} value={get(place)} shownTitle={text(fields.title)} />
          : <CardValue row={row} field={place} />}
      </span>}
      {!empty(get(fields.summary)) && <span className="aiws-card-summary"><CardValue row={row} field={fields.summary} base={base} /></span>}
    </div>
    {(status || people || payment) && <span className="aiws-card-tail">
      {pairAmount ? <><span className="aiws-card-cost">{status}{payment}</span>{people}</> : <>{status}{people}{payment}</>}
    </span>}
  </div>
}

const roleLabels: Record<CardRole, string> = {
  title: 'aiworkspace.data.tree.titleField', date: 'aiworkspace.label.fmt.date', time: 'aiworkspace.label.fmt.time',
  period: 'aiworkspace.table.card.period', place: 'aiworkspace.map.detail', location: 'aiworkspace.calendar.field.location',
  summary: 'aiworkspace.table.card.summary', group: 'aiworkspace.table.card.group', status: 'aiworkspace.todo.field.status',
  thumbnail: 'aiworkspace.table.card.thumbnail', end_date: 'aiworkspace.table.card.endDate', kind: 'aiworkspace.table.card.kind',
  assignee: 'aiworkspace.table.card.assignee', paid: 'aiworkspace.table.card.paid', quote: 'aiworkspace.table.card.quote', currency: 'aiworkspace.table.card.currency',
}

export type CardScope = 'block' | 'personal' | 'table'
const styleLabels = { compact: 'aiworkspace.table.card.style.compact', media: 'aiworkspace.table.card.style.media', cover: 'aiworkspace.table.card.style.cover' } as const
const scopeLabels: Record<CardScope, string> = { block: 'aiworkspace.table.card.scope.block', personal: 'aiworkspace.table.card.scope.personal', table: 'aiworkspace.table.card.scope.table' }
const FAMILIES: Record<CardFamily, string> = {
  sans: 'aiworkspace.table.card.font.sans', serif: 'aiworkspace.table.card.font.serif', mono: 'aiworkspace.table.card.font.mono',
}

/** The card of a table Block (E3.1): how the records are arranged, what one record looks like, which fields it shows,
 * its look and where its picture comes from — tried on real rows of the view, which are never written. `scopes`: where
 * the definition may be saved — this Block (or, at the table itself, this person), the table's default. `own`: this
 * Block has a card of its own (clearing it shows the table's default again). */
export function CardSetup({ current, own, fields, rows, base, scopes, save, tree, folded }: {
  tree?: boolean
  folded?: (row: QueryRow) => boolean
  current?: Json; own?: boolean; fields: FieldDef[]; rows: readonly QueryRow[]; base?: RelBase | null
  scopes: CardScope[]
  save: (change: CardConfig | null, scope: CardScope) => Promise<void>
}) {
  const { t } = useAiwsText()
  const store = useStore()
  const { capabilities, owner } = useWorkspaceCaps()
  const canBuild = owner || capabilities.includes('manage')
  const [editing, setEditing] = useState<CardProgram>()
  const [title, setTitle] = useState('')
  const [initial] = useState(current)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [draft, setDraft] = useState<CardConfig>(() => {
    const next: CardConfig = current && typeof current === 'object' && !Array.isArray(current) ?
      { ...current as CardConfig } : { mode: 'timeline', title: fields.find(f => acceptsCardRole('title', f))?.field_id }
    if (tree) {
      if (next.mode === 'grouped') next.mode = 'timeline'
      delete next.group
      delete next.common
    }
    return next
  })
  const [scope, setScope] = useState<CardScope>(scopes[0])
  const [sample, setSample] = useState(0)
  const titles = draft.renderer ? rows : rows.slice(0, 8)
  const sampleIndex = Math.min(sample, titles.length - 1)
  const row = titles[sampleIndex]
  const look = (draft.appearance ?? {}) as CardAppearance
  const setLook = (name: keyof CardAppearance, value: unknown) => {
    const next: Record<string, unknown> = { ...look }
    if (value === undefined) delete next[name]
    else next[name] = value
    const card = { ...draft }
    if (Object.keys(next).length) card.appearance = next as CardAppearance
    else delete card.appearance
    setDraft(card)
  }
  const colourFields = fields.filter(field => field.type === 'select')
  const mapped = cardFields(draft, fields)
  const grouped = draft.mode === 'grouped'
  const summary = draft.mode === 'summary'
  const options = useRendererOptions(summary)
  const preview = useCardRenderer(mapped, fields, row ? [row] : [], folded, editing)
  const renderer = isRendererRef(draft.renderer) ? draft.renderer : undefined
  const unavailable = summary && draft.renderer && !renderer
  const menu = tree && summary && draft.actions === 'menu'
  const choose = (id: string, program?: CardProgram) => {
    const next = { ...draft }
    if (id) next.renderer = { entity_id: id, version: 1, ...(program && renderer?.fields ? { fields: renderer.fields } : {}) }
    else delete next.renderer
    setEditing(program && { source: program.source, css: program.css, roles: program.roles })
    setDraft(next)
  }
  const toggle = <K extends 'action' | 'actions' | 'amount_position'>(key: K, value: CardConfig[K]) => {
    const next = { ...draft }
    if (value) next[key] = value
    else delete next[key]
    setDraft(next)
  }
  const invalid = !!unavailable || preview.pending || !!preview.error || (!!editing && !canBuild) || !mapped || (grouped && !mapped.group) || cardRoles.some(role => !!draft[role] && !mapped[role])
  const group = mapped?.group
  const submit = async (card: CardConfig | null) => {
    if (busy) return
    if (JSON.stringify(initial) !== JSON.stringify(current)) { setError(t('aiworkspace.datactl.conflict')); return }
    setBusy(true)
    setError('')
    try {
      if (card && editing && renderer) {
        const entity_id = await buildCard(store.session, { ...editing, artifact: preview.artifact }, title.trim())
        card = { ...card, renderer: { ...renderer, entity_id } }
        setEditing(undefined)
        setDraft(card)
      }
      await save(card, scope)
    } catch (e) { setError(String(e)) } finally { setBusy(false) }
  }
  const example = mapped && row && <div className="aiws-card-example" data-testid="aiws-card-example">
    <span className="aiws-muted">{t('aiworkspace.directory.preview')}
      {titles.length > 1 && <select data-testid="aiws-card-sample" aria-label={t('aiworkspace.table.card.sample')} value={sampleIndex} onChange={e => setSample(Number(e.target.value))}>
        {titles.map((item, index) => <option key={item.record_id} value={index}>{String(item.values[mapped.title.field_id] ?? '') || t('aiworkspace.table.record.untitled')}</option>)}
      </select>}
    </span>
    {preview.styles}
    <div className="aiws-card-sample" inert style={lookStyle(cardLook(mapped.appearance, row, fields))}>
      <CardContent row={row} fields={mapped} base={base} rendered={preview.rendered.get(row.record_id)}
        fold={row.tree?.has_children && <span aria-hidden="true">{folded?.(row) ? '›' : '⌄'}</span>}
        actionButton={(menu || preview.rendered.has(row.record_id)) && <span className="aiws-card-menu" aria-hidden="true"><MoreHorizontal size={17} /></span>} />
    </div>
  </div>
  return <div className="aiws-card-setup" data-testid="aiws-card-setup">
    <label>{t('aiworkspace.table.card.arrange')}
      <select data-testid="aiws-card-mode" value={draft.mode} onChange={e => {
        const next = { ...draft, mode: e.target.value as CardConfig['mode'] }
        if (next.mode !== 'grouped') { delete next.group; delete next.common }
        if (next.mode !== 'summary') { delete next.actions; delete next.amount_position; delete next.renderer; setEditing(undefined) }
        setDraft(next)
      }}>
        <option value="timeline">{t('aiworkspace.table.item.footprint.timeline')}</option>
        {!tree && <option value="grouped">{t('aiworkspace.table.card.parallel')}</option>}
        <option value="summary">{t('aiworkspace.table.card.summary')}</option>
      </select>
    </label>
    {summary && <fieldset className="aiws-card-editor" disabled={busy}>
      <label>{t('aiworkspace.table.card.renderer')}
        <select data-testid="aiws-card-renderer" value={unavailable ? 'invalid' : renderer?.entity_id ?? ''}
          onChange={e => choose(e.target.value, e.target.value === 'new' ? exampleCard(draft) : undefined)}>
          <option value="">{t('aiworkspace.table.card.builtin')}</option>
          {unavailable && <option value="invalid" disabled>{t('aiworkspace.table.ref.unavailable')}</option>}
          {renderer && !editing && !options.some(o => o.id === renderer.entity_id) &&
            <option value={renderer.entity_id} disabled>{renderer.entity_id}</option>}
          {options.map(o => <option key={o.id} value={o.id}>{o.title}</option>)}
          <option value="new">{t('aiworkspace.table.card.newRenderer')}</option>
        </select>
      </label>
      {renderer && preview.program && Object.entries(preview.program.roles).map(([role, spec]) => {
        const id = renderer.fields?.[role] ?? ''
        const eligible = fields.filter(f => spec.types.includes(f.type) && (!spec.ref_purpose || f.ref_purpose === spec.ref_purpose)
          && (!spec.options || spec.options.every(o => f.options?.some(option => option.option_id === o))))
        const missing = !!id && !eligible.some(f => f.field_id === id)
        return <label key={role}>{role}{spec.required && ' *'}
          <select data-testid={'aiws-card-bind-' + role} value={id} required={spec.required} aria-invalid={missing || (spec.required && !id)}
            onChange={e => {
              const fields = { ...renderer.fields }
              if (e.target.value) fields[role] = e.target.value
              else delete fields[role]
              setDraft({ ...draft, renderer: { ...renderer, fields } })
            }}>
            <option value="">—</option>
            {missing && <option value={id} disabled>{id} · {t('aiworkspace.table.ref.unavailable')}</option>}
            {eligible.map(f => <option key={f.field_id} value={f.field_id}>{f.name}</option>)}
          </select>
        </label>
      })}
      {preview.program && !editing && <button type="button" className="aiws-link" data-testid="aiws-card-copy"
        onClick={() => choose('new', preview.program)}>{t('aiworkspace.table.card.editCopy')}</button>}
      {editing && <>
        <label>{t('aiworkspace.table.card.rendererName')}
          <input data-testid="aiws-card-renderer-title" value={title} maxLength={256} onChange={e => setTitle(e.target.value)} />
        </label>
        <label className="aiws-card-code">render.jsx
          <textarea spellCheck={false} data-testid="aiws-card-source" rows={8} maxLength={MAX_CARD_SOURCE} value={editing.source}
            onChange={e => setEditing({ ...editing, source: e.target.value })} />
        </label>
        <label className="aiws-card-code">card.css
          <textarea spellCheck={false} data-testid="aiws-card-css" rows={4} maxLength={16384} value={editing.css}
            onChange={e => setEditing({ ...editing, css: e.target.value })} />
        </label>
        <small>{t(canBuild ? 'aiworkspace.table.card.buildNotice' : 'aiworkspace.table.card.previewOnly')}</small>
      </>}
      {(unavailable || preview.error) && <span className="aiws-error" role="alert" data-testid="aiws-card-renderer-error">
        {t('aiworkspace.table.card.fallback')} {preview.error ?? t('aiworkspace.table.ref.unavailable')}
      </span>}
    </fieldset>}
    {renderer && example}
    <label>{t('aiworkspace.table.card.style')}
      <select data-testid="aiws-card-style" value={draft.style ?? ''} onChange={e => {
        const next = { ...draft }
        if (e.target.value) next.style = e.target.value as CardConfig['style']
        else delete next.style
        setDraft(next)
      }}>
        <option value="">{t('aiworkspace.table.item.default')}</option>
        {CARD_STYLES.map(style => <option key={style} value={style}>{t(styleLabels[style])}</option>)}
      </select>
    </label>
    {cardRoles.filter(role => role !== 'group' || grouped).map(role => {
      const missing = draft[role] && !fields.some(field => field.field_id === draft[role] && acceptsCardRole(role, field))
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
          {missing && <option disabled value={draft[role]}>{draft[role]} · {t('aiworkspace.table.ref.unavailable')}</option>}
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
    <label>{t('aiworkspace.blocks.note.details')}<input type="checkbox" disabled={menu} checked={!menu && draft.action === 'open'}
      onChange={e => toggle('action', e.target.checked ? 'open' : undefined)} /></label>
    {tree && summary && <label>{t('aiworkspace.table.card.actionsMenu')}
      <input data-testid="aiws-card-actions-menu" type="checkbox" checked={menu}
        onChange={e => toggle('actions', e.target.checked ? 'menu' : undefined)} /></label>}
    {summary && <label>{t('aiworkspace.table.card.amountByStatus')}
      <input data-testid="aiws-card-amount-status" type="checkbox" checked={draft.amount_position === 'status'}
        onChange={e => toggle('amount_position', e.target.checked ? 'status' : undefined)} /></label>}
    <fieldset className="aiws-card-look">
      <legend>{t('aiworkspace.table.card.look')}</legend>
      <label>{t('aiworkspace.table.card.look.accent')}
        <select data-testid="aiws-card-look-accent" value={typeof look.accent === 'object' ? look.accent.field_id : typeof look.accent === 'string' ? '#' : ''}
          onChange={e => setLook('accent', e.target.value && e.target.value !== '#' ? { field_id: e.target.value } : undefined)}>
          <option value="">{t('aiworkspace.table.card.look.theme')}</option>
          {typeof look.accent === 'string' && <option value="#" disabled>{look.accent}</option>}
          {colourFields.map(field => <option key={field.field_id} value={field.field_id}>{t('aiworkspace.table.card.look.byOption', { name: field.name })}</option>)}
        </select>
      </label>
      {(['heading', 'body'] as const).map(name => <label key={name}>{t(name === 'heading' ? 'aiworkspace.table.card.look.heading' : 'aiworkspace.table.card.look.body')}
        <select data-testid={'aiws-card-look-' + name} value={typeof look[name] === 'string' ? look[name] : look[name] ? '*' : ''} onChange={e => setLook(name, e.target.value && e.target.value !== '*' ? e.target.value : undefined)}>
          <option value="">{t('aiworkspace.table.card.look.theme')}</option>
          {typeof look[name] === 'object' && <option value="*" disabled>{t('aiworkspace.table.card.look.byRecord')}</option>}
          {Object.entries(FAMILIES).map(([family, text]) => <option key={family} value={family}>{t(text)}</option>)}
        </select>
      </label>)}
    </fieldset>
    {scopes.length > 1 && <label>{t('aiworkspace.table.card.scope')}
      <select data-testid="aiws-card-scope" value={scope} onChange={e => setScope(e.target.value as CardScope)}>
        {scopes.map(item => <option key={item} value={item}>{t(scopeLabels[item])}</option>)}
      </select>
    </label>}
    {!renderer && example}
    {error && <span className="aiws-error" role="alert">{error}</span>}
    <div className="aiws-table-pop-actions">
      {(scope === 'table' ? Boolean(current) && !own : own ?? Boolean(current)) && <button type="button" disabled={busy} data-testid="aiws-card-clear" onClick={() => void submit(null)}>{t('aiworkspace.table.item.default')}</button>}
      <button type="button" className="is-primary" data-testid="aiws-card-save" disabled={busy || invalid} onClick={() => void submit(draft)}>{t(editing ? 'aiworkspace.table.card.buildApply' : 'aiworkspace.common.save')}</button>
    </div>
  </div>
}
