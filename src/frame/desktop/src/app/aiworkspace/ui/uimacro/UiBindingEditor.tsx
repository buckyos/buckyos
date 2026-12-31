/* What a button's front-end macro reads, asks, writes and calls, and what each name is bound to here. Every name of the
 * contract is one row; Blocks can be chosen from the list or by pressing them on the page. The parameters of the
 * background macro are shown as the published version declares them. */

import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Crosshair } from 'lucide-react'
import type { EntityEnvelope, Json, UiBinding, UiBlockKind, UiContract } from '../../api/types'
import { useFreshness, useLoad, useOutlineVersion, useStore, useVersion, useWorkspaceUi } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { readable } from '../canvas/reading'
import { useMacros } from '../framework/macros'
import { entityLabel } from '../sources/dataOps'
import { entryLabel, treeRows } from '../surfaces/tree'
import { useWorkspaceRoot } from '../window'
import { SampleData } from './CopiedData'
import { entryTitle, valueProblem } from './contract'
import { useUiMacro } from './useUiMacro'
import './uimacro.css'

/** The data controls whose picked records a button can read. */
const PICKS = new Set(['todo'])
const TEXTS = new Set(['buckyos.richtext', 'buckyos.annotation'])

const KIND_TEXT: Record<UiBlockKind, string> = {
  text: 'aiworkspace.uimacro.bind.kind.text', record: 'aiworkspace.uimacro.bind.kind.record', records: 'aiworkspace.uimacro.bind.kind.records',
  form: 'aiworkspace.uimacro.bind.kind.form', output: 'aiworkspace.uimacro.bind.kind.output',
}

function fits(store: WorkspaceStore, entity: EntityEnvelope, kind: UiBlockKind | 'dialog'): boolean {
  if (!readable(entity) || (entity.type_id !== 'buckyos.cell' && entity.type_id !== 'buckyos.container')) return false
  const source = entity.source_id ? store.outline.get(entity.source_id) : undefined
  switch (kind) {
    case 'text': return entity.view_type === 'shape' || entity.view_type === 'label' || (entity.type_id === 'buckyos.cell' && TEXTS.has(source?.type_id ?? ''))
    case 'record':
    case 'records': return entity.view_type === 'table' || PICKS.has(entity.kind ?? '')
    case 'form': return entity.view_type === 'table' || entity.kind === 'surface'
    default: return entity.view_type === 'html' || Boolean(entity.def_id && store.outline.get(entity.def_id)?.def_kind === 'html')
  }
}

const surfaceOf = (store: WorkspaceStore, id: string) => store.outline.ancestors(id).find((a) => store.outline.get(a)?.kind === 'surface') ?? null

function blockLabel(store: WorkspaceStore, entity: EntityEnvelope): string {
  const source = entity.source_id ? store.outline.get(entity.source_id) : undefined
  return entity.title || entity.name || (source ? entityLabel(source) : entity.entity_id)
}

export function UiBindingEditor({ wishId, cellId, value, disabled, onChange }: { wishId: string; cellId: string; value: UiBinding | null; disabled?: boolean; onChange: (update: (now: UiBinding) => UiBinding) => void }) {
  const { t } = useAiwsText()
  const ui = useWorkspaceUi()
  const { data, error } = useUiMacro(wishId)
  if (error) return <div className="aiws-error" role="alert">{error}</div>
  if (!data?.contract) return null
  return (
    <section className="aiws-ui-binding" data-testid="aiws-ui-binding" aria-label={t('aiworkspace.uimacro.bind.title')}>
      <Parts contract={data.contract} cellId={cellId} value={value ?? {}} disabled={disabled} onChange={onChange} />
      <button type="button" className="aiws-link" onClick={() => ui.openEntity(wishId)}>{t('aiworkspace.uimacro.bind.openMacro')}</button>
    </section>
  )
}

function Parts({ contract, cellId, value, disabled, onChange }: { contract: UiContract; cellId: string; value: UiBinding; disabled?: boolean; onChange: (update: (now: UiBinding) => UiBinding) => void }) {
  const { t } = useAiwsText()
  const put = <P extends keyof UiBinding>(part: P, name: string, entry: NonNullable<UiBinding[P]>[string] | null) => onChange((now) => {
    const entries = { ...now[part] } as Record<string, unknown>
    if (entry === null) delete entries[name]
    else entries[name] = entry
    const next = { ...now, [part]: entries } as UiBinding
    if (Object.keys(entries).length === 0) delete next[part]
    return next
  })
  const blocks = Object.entries(contract.blocks ?? {})
  const dialogs = Object.entries(contract.dialogs ?? {})
  const backends = Object.entries(contract.backends ?? {})
  const samples = Object.entries(contract.samples ?? {})
  const tables = Object.entries(contract.tables ?? {})
  const config = Object.entries(contract.config ?? {})
  return <>
    {blocks.length > 0 && <div className="aiws-ui-binding-group" data-part="blocks">
      <b>{t('aiworkspace.uimacro.bind.reads')}</b>
      {blocks.map(([name, spec]) => <BlockRow key={name} name={name} title={entryTitle(name, spec)} hint={spec.description} what={t(KIND_TEXT[spec.kind])} kind={spec.kind} cellId={cellId}
        value={value.blocks?.[name]?.cell_id ?? ''} optional={spec.optional} disabled={disabled} empty={t('aiworkspace.uimacro.bind.choose')} onChange={(id) => put('blocks', name, id ? { cell_id: id } : null)} />)}
    </div>}
    {dialogs.length > 0 && <div className="aiws-ui-binding-group" data-part="dialogs">
      <b>{t('aiworkspace.uimacro.bind.asks')}</b>
      {dialogs.map(([name, spec]) => <BlockRow key={name} name={name} title={entryTitle(name, spec)} hint={spec.description} what={spec.fields.map((f) => entryTitle(f.name, f)).join(' · ')} kind="dialog" cellId={cellId}
        value={value.dialogs?.[name]?.cell_id ?? ''} optional disabled={disabled} empty={t('aiworkspace.uimacro.bind.standardForm')} onChange={(id) => put('dialogs', name, id ? { cell_id: id } : null)} />)}
    </div>}
    {samples.length + tables.length > 0 && <div className="aiws-ui-binding-group" data-part="writes">
      <b>{t('aiworkspace.uimacro.bind.writes')}</b>
      {samples.map(([name, spec]) => <SampleRow key={name} name={name} title={entryTitle(name, spec)} hint={spec.description} value={value.samples?.[name]?.entity_id ?? ''} optional={spec.optional} disabled={disabled}
        onChange={(id) => put('samples', name, id ? { entity_id: id } : null)} />)}
      {tables.map(([name, spec]) => <TableRow key={name} name={name} title={entryTitle(name, spec)} hint={spec.description} value={value.tables?.[name]?.entity_id ?? ''} optional={spec.optional} disabled={disabled}
        onChange={(id) => put('tables', name, id ? { entity_id: id } : null)} />)}
    </div>}
    {backends.length > 0 && <div className="aiws-ui-binding-group" data-part="backends">
      <b>{t('aiworkspace.uimacro.bind.calls')}</b>
      {backends.map(([name, spec]) => <BackendRow key={name} name={name} title={entryTitle(name, spec)} hint={spec.description} params={spec.params} value={value.backends?.[name]?.wish_id ?? ''} disabled={disabled}
        onChange={(id) => put('backends', name, id ? { wish_id: id } : null)} />)}
    </div>}
    {config.length > 0 && <div className="aiws-ui-binding-group" data-part="config">
      <b>{t('aiworkspace.uimacro.bind.presets')}</b>
      {config.map(([name, spec]) => <PresetRow key={`${name}:${JSON.stringify(value.config?.[name] ?? null)}`} name={name} spec={spec} title={entryTitle(name, spec)} value={value.config?.[name]} disabled={disabled}
        onChange={(v) => put('config', name, v as string | number | boolean | null)} />)}
    </div>}
  </>
}

function BlockRow({ name, title, what, hint, kind, cellId, value, optional, disabled, empty, onChange }: {
  name: string; title: string; what: string; hint?: string; kind: UiBlockKind | 'dialog'; cellId: string; value: string; optional?: boolean; disabled?: boolean; empty: string; onChange: (id: string) => void
}) {
  const store = useStore()
  const { t } = useAiwsText()
  useOutlineVersion()
  const [picking, setPicking] = useState(false)
  const here = surfaceOf(store, cellId)
  const all = store.outline.all().filter((e) => e.entity_id !== cellId && fits(store, e, kind))
  const mine = all.filter((e) => e.entity_id === here || surfaceOf(store, e.entity_id) === here)
  const others = all.filter((e) => !mine.includes(e))
  const known = !value || all.some((e) => e.entity_id === value)
  const picked = useCallback((id: string | null) => { setPicking(false); if (id) onChange(id) }, [onChange])
  const accept = useCallback((id: string) => { const e = store.outline.get(id); return Boolean(e && e.entity_id !== cellId && fits(store, e, kind)) }, [store, cellId, kind])
  const option = (e: EntityEnvelope) => <option key={e.entity_id} value={e.entity_id}>{blockLabel(store, e)}</option>
  return (
    <div className="aiws-ui-binding-row">
      <label className="aiws-props-field">
        <span className="aiws-props-label" title={hint}>{title} <small className="aiws-muted">{what}</small></span>
        <select data-testid={`aiws-ui-bind-${name}`} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
          <option value="">{empty}</option>
          {!known && <option value={value}>{t('aiworkspace.uimacro.bind.gone')}</option>}
          {mine.length > 0 && <optgroup label={t('aiworkspace.uimacro.bind.thisPage')}>{mine.map(option)}</optgroup>}
          {others.length > 0 && <optgroup label={t('aiworkspace.uimacro.bind.otherPages')}>{others.map(option)}</optgroup>}
        </select>
      </label>
      <button type="button" className="aiws-table-btn" data-testid={`aiws-ui-pick-${name}`} disabled={disabled} aria-pressed={picking} aria-label={t('aiworkspace.uimacro.bind.pick', { name: title })} title={t('aiworkspace.uimacro.bind.pick', { name: title })}
        onClick={() => setPicking(true)}><Crosshair size={16} aria-hidden="true" /></button>
      {(!known || (!value && !optional)) && <span className="aiws-warning" data-testid={`aiws-ui-unbound-${name}`}>{t(value ? 'aiworkspace.uimacro.bind.goneHint' : 'aiworkspace.uimacro.bind.missing')}</span>}
      {picking && <BlockPicker title={title} accept={accept} onDone={picked} />}
    </div>
  )
}

/** Press a Block on the page: the nearest one that fits is taken; Esc leaves without. */
function BlockPicker({ title, accept, onDone }: { title: string; accept: (id: string) => boolean; onDone: (id: string | null) => void }) {
  const { t } = useAiwsText()
  const root = useWorkspaceRoot()
  useEffect(() => {
    root.classList.add('is-picking-block')
    const find = (target: EventTarget | null) => {
      for (let el = target instanceof Element ? target.closest<HTMLElement>('[data-block-id], [data-cell-id]') : null; el; el = el.parentElement?.closest<HTMLElement>('[data-block-id], [data-cell-id]') ?? null) {
        const id = el.dataset.blockId ?? el.dataset.cellId
        if (id && accept(id)) return id
      }
      return null
    }
    const stop = (event: Event) => { event.preventDefault(); event.stopImmediatePropagation() }
    const inPicker = (event: Event) => event.target instanceof Element && event.target.closest('.aiws-ui-picking')
    const press = (event: Event) => { if (!inPicker(event) && event.target instanceof Node && root.contains(event.target)) stop(event) }
    const click = (event: Event) => {
      if (inPicker(event) || !(event.target instanceof Node && root.contains(event.target))) return
      stop(event)
      const id = find(event.target)
      if (id) onDone(id)
    }
    const key = (event: KeyboardEvent) => { if (event.key === 'Escape') { stop(event); onDone(null) } }
    for (const type of ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'dblclick'] as const) window.addEventListener(type, press, true)
    window.addEventListener('click', click, true)
    window.addEventListener('keydown', key, true)
    return () => {
      root.classList.remove('is-picking-block')
      for (const type of ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'dblclick'] as const) window.removeEventListener(type, press, true)
      window.removeEventListener('click', click, true)
      window.removeEventListener('keydown', key, true)
    }
  }, [root, accept, onDone])
  return createPortal(
    <div className="aiws-ui-picking" role="status" data-testid="aiws-ui-picking">
      <span>{t('aiworkspace.uimacro.bind.picking', { name: title })}</span>
      <button type="button" onClick={() => onDone(null)}>{t('aiworkspace.common.cancel')}</button>
    </div>, root)
}

interface TargetProps { name: string; title: string; hint?: string; value: string; optional?: boolean; disabled?: boolean; onChange: (id: string) => void }

function TargetRow({ name, title, what, hint, value, optional, disabled, empty, options, onChange, children }: TargetProps & { what: string; empty: string; options: { id: string; label: string }[]; children?: ReactNode }) {
  const { t } = useAiwsText()
  const known = !value || options.some((o) => o.id === value)
  return (
    <div className="aiws-ui-binding-row">
      <label className="aiws-props-field">
        <span className="aiws-props-label" title={hint}>{title} <small className="aiws-muted">{what}</small></span>
        <select data-testid={`aiws-ui-bind-${name}`} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
          <option value="">{empty}</option>
          {!known && <option value={value}>{t('aiworkspace.uimacro.bind.gone')}</option>}
          {options.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
        </select>
      </label>
      <span />
      {(!known || (!value && !optional)) && <span className="aiws-warning" data-testid={`aiws-ui-unbound-${name}`}>{t(value ? 'aiworkspace.uimacro.bind.goneHint' : 'aiworkspace.uimacro.bind.missing')}</span>}
      {known && value && children}
    </div>
  )
}

/** A canvas, or a folder of canvases, new pages are copied from. */
function SampleRow(props: TargetProps) {
  const store = useStore()
  const { t } = useAiwsText()
  useOutlineVersion()
  const options = treeRows(store, new Set(), false, true).filter(({ entity, kind, childCount }) => readable(entity) && (kind === 'surface' || childCount > 0))
    .map(({ entity, kind, depth }) => ({ id: entity.entity_id, label: `${'\u2003'.repeat(depth)}${entryLabel(entity)}${kind === 'folder' ? '/' : ''}` }))
  return <TargetRow {...props} what={t('aiworkspace.uimacro.bind.kind.sample')} empty={t('aiworkspace.uimacro.bind.chooseSample')} options={options}><SampleData sampleId={props.value} /></TargetRow>
}

function TableRow(props: TargetProps) {
  const store = useStore()
  const { t } = useAiwsText()
  useOutlineVersion()
  const options = store.outline.all().filter((e) => e.type_id === 'buckyos.table-source' && readable(e)).map((e) => ({ id: e.entity_id, label: entityLabel(e) }))
  return <TargetRow {...props} what={t('aiworkspace.uimacro.bind.kind.table')} empty={t('aiworkspace.uimacro.bind.chooseTable')} options={options} />
}

function BackendRow({ name, title, hint, params, value, disabled, onChange }: { name: string; title: string; hint?: string; params?: string[]; value: string; disabled?: boolean; onChange: (id: string) => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const macros = useMacros().filter((wish) => readable(wish) && store.freshness.get(wish.entity_id)?.delegated)
  const known = !value || macros.some((wish) => wish.entity_id === value)
  return (
    <div className="aiws-ui-binding-row">
      <label className="aiws-props-field">
        <span className="aiws-props-label" title={hint}>{title}</span>
        <select data-testid={`aiws-ui-bind-${name}`} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
          <option value="">{t('aiworkspace.uimacro.bind.chooseMacro')}</option>
          {!known && <option value={value}>{t('aiworkspace.uimacro.bind.gone')}</option>}
          {macros.map((wish) => <option key={wish.entity_id} value={wish.entity_id}>{entityLabel(wish)}</option>)}
        </select>
      </label>
      <span />
      {!value && <span className="aiws-warning" data-testid={`aiws-ui-unbound-${name}`}>{t('aiworkspace.uimacro.bind.missing')}</span>}
      {value && <BackendParams wishId={value} allowed={params} />}
    </div>
  )
}

function BackendParams({ wishId, allowed }: { wishId: string; allowed?: string[] }) {
  const store = useStore()
  const { t, list } = useAiwsText()
  const version = useVersion(`e:${wishId}`)
  const fresh = useFreshness(wishId)
  const { data } = useLoad(useCallback(() => store.session.delegatedMacro('macro.get', { wish_id: wishId }), [store, wishId]), `${version}/${fresh?.delegated ?? ''}`)
  if (!data) return null
  if (!data.release) return <span className="aiws-warning">{t('aiworkspace.uimacro.bind.unpublished')}</span>
  const given = data.release.params.filter((p) => !allowed || allowed.includes(p.name))
  if (given.length === 0) return null
  return <span className="aiws-muted aiws-ui-binding-note" data-testid="aiws-ui-backend-params">{t('aiworkspace.uimacro.bind.params', { names: list(given.map((p) => (p.title && p.title !== p.name ? `${p.title} (${p.name})` : p.name))) })}</span>
}

function PresetRow({ name, title, spec, value, disabled, onChange }: { name: string; title: string; spec: NonNullable<UiContract['config']>[string]; value: Json | undefined; disabled?: boolean; onChange: (value: Json | null) => void }) {
  const { t } = useAiwsText()
  const [draft, setDraft] = useState(value === undefined ? '' : String(value))
  const problem = value === undefined ? null : valueProblem({ ...spec, optional: true }, value)
  const [wrong, setWrong] = useState<string | null>(null)
  const fallback = spec.default === undefined ? t('aiworkspace.data.value.notSet') : t('aiworkspace.uimacro.bind.default', { value: String(spec.default) })
  const commit = (raw: string) => {
    if (raw === '') { setWrong(null); if (value !== undefined) onChange(null); return }
    const next: Json = spec.type === 'integer' ? Number(raw) : raw
    const why = valueProblem({ ...spec, optional: true }, next)
    setWrong(why)
    if (!why && next !== value) onChange(next)
  }
  const testId = `aiws-ui-preset-${name}`
  const options = spec.type === 'enum' ? (spec.values ?? []).map((v) => [v, v] as const) : spec.type === 'boolean' ? [['true', t('aiworkspace.common.yes')], ['false', t('aiworkspace.common.no')]] as const : null
  return (
    <label className="aiws-props-field">
      <span className="aiws-props-label" title={spec.description}>{title}</span>
      {options ? <select data-testid={testId} value={value === undefined ? '' : String(value)} disabled={disabled} onChange={(e) => onChange(e.target.value === '' ? null : spec.type === 'boolean' ? e.target.value === 'true' : e.target.value)}>
        <option value="">{fallback}</option>
        {options.map(([v, label]) => <option key={v} value={v}>{label}</option>)}
        {problem && value !== undefined && !options.some(([v]) => v === String(value)) && <option value={String(value)}>{String(value)}</option>}
      </select>
        : spec.type === 'text' ? <textarea data-testid={testId} rows={3} value={draft} placeholder={fallback} disabled={disabled} onChange={(e) => setDraft(e.target.value)} onBlur={() => commit(draft)} />
          : <input data-testid={testId} value={draft} placeholder={fallback} inputMode={spec.type === 'integer' ? 'numeric' : undefined} disabled={disabled} onChange={(e) => setDraft(e.target.value)} onBlur={() => commit(draft)} onKeyDown={(e) => { if (e.key === 'Enter') commit(draft) }} />}
      {(wrong ?? problem) && <span className="aiws-error" role="alert">{wrong ?? problem}</span>}
    </label>
  )
}
