import type { Json } from '../../../api/types'
import { useAiwsText } from '../../../useAiwsText'
import { useStore, useVersion } from '../../../state/hooks'
import { usePeople } from '../../people'
import { usePhone } from '../../shell/shellContext'
import { useRecords } from '../data/records'
import { paramValue, useSurfaceParams, surfaceOf, type Param } from './params'
import type { ControlBodyProps } from '../registry'
import './surfaceParams.css'

export function ParamBody({ containerId }: ControlBodyProps) {
  const store = useStore()
  const id = surfaceOf(store, containerId)
  return id ? <SurfaceParams surfaceId={id} reading embedded /> : null
}

function paramText(v: Json | undefined) {
  if (typeof v === 'string' || typeof v === 'number') return String(v)
  if (v && typeof v === 'object' && 'selector' in v && v.selector && typeof v.selector === 'object' && 'record_id' in v.selector) return String(v.selector.record_id)
  return ''
}

function Choice({ def, value, change }: { def: Param; value: Json; change: (value: Json) => void }) {
  const { t } = useAiwsText()
  const people = usePeople()
  const phone = usePhone()
  const { snapshot } = useRecords(def.from?.entity_id ?? def.from?.table)
  const options = new Map<string, string>()
  const field = snapshot.fields.find(f => f.field_id === def.from?.field)
  const { snapshot: targets } = useRecords(def.type === 'record' ? field?.ref_table : undefined)
  if (def.type === 'person' && !def.from && !def.options) {
    for (const p of people.candidates) options.set(p.id, p.name)
  }
  if (def.from && field) {
    const labels = new Map(field.options?.map(o => [o.option_id, o.label]))
    if (targets.titleField) {
      for (const target of targets.rows) {
        const text = paramText(target.values[targets.titleField])
        if (text) labels.set(target.record_id, text)
      }
    }
    for (const row of snapshot.rows) {
      const v = row.values[field.field_id]
      for (const item of Array.isArray(v) ? v : [v]) {
        const key = paramText(item)
        if (key) options.set(key, def.type === 'person' ? people.nameOf(key) : labels.get(key) ?? key)
      }
    }
  }
  for (const o of def.options ?? []) {
    if (typeof o === 'object') options.set(String(o.value), o.label ?? String(o.value))
    else options.set(String(o), String(o))
  }
  const current = paramText(value)
  const all = t('aiworkspace.map.allDays')
  const error = def.from && !snapshot.loading && (snapshot.error || !field && t('aiworkspace.map.invalidBindings'))
  const onChange = (raw: string) => change(paramValue(def, raw))
  if (phone && !error && options.size > 0 && options.size <= 4 && (!current || options.has(current))) {
    return <div className="aiws-param-options" role="group" aria-label={def.title || def.id} data-testid={'aiws-param-' + def.id}>
      <span>{def.title || def.id}</span>
      {Array.from(new Map([['', all], ...options])).map(([k, label]) =>
        <button key={k} type="button" aria-pressed={current === k} onClick={() => onChange(k)}>{label}</button>)}
    </div>
  }
  return <label>
    <span>{def.title || def.id}</span>
    {error ? <span role="alert">{error}</span> : def.from || def.options || options.size > 0 ?
      <select data-testid={'aiws-param-' + def.id} value={current} onChange={e => onChange(e.target.value)} disabled={Boolean(def.from && snapshot.loading)}>
        <option value="">{all}</option>
        {current && !options.has(current) && <option value={current}>{current}</option>}
        {[...options].map(([k, label]) => <option key={k} value={k}>{label}</option>)}
      </select> :
      <input data-testid={'aiws-param-' + def.id} type={def.type === 'number' ? 'number' : 'text'} placeholder={all} value={current} onChange={e => onChange(e.target.value)} />}
  </label>
}

export function SurfaceParams({ surfaceId, reading = false, embedded = false }: { surfaceId: string; reading?: boolean; embedded?: boolean }) {
  const { t } = useAiwsText()
  const store = useStore()
  useVersion('tree')
  const { definitions, values, set, embedded: custom } = useSurfaceParams(surfaceId)
  if (!embedded && custom) return null
  if (!embedded && !reading && store.outline.childrenOf(surfaceId).some(e => e.kind === 'params')) return null
  if (!definitions.length) return embedded ? <div className="aiws-muted">{t('aiworkspace.map.invalidBindings')}</div> : null
  return <div className={'aiws-surface-params' + (reading ? ' is-reading' : '')} onPointerDown={e => e.stopPropagation()} onWheel={e => e.stopPropagation()}>
    {definitions.map(d => <Choice key={d.id} def={d} value={values[d.id]} change={v => set(d.id, v)} />)}
    <button className="aiws-link" type="button" onClick={() => set()}>{t('aiworkspace.map.clearFilters')}</button>
  </div>
}
