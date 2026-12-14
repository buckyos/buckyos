import { useCallback, useState } from 'react'
import { isDataControl } from '@controls/contract'
import type { CellPayload, EntityEnvelope, Json, KeyedContent, Operation, TableSourceContent, TemplateThemeResult } from '../../api/types'
import { useLoad, useReadOnlyReason, useStore, useWorkspaceUi } from '../../state/hooks'
import { setConfigOp } from '../../state/settings'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { usePicture } from '../notes/usePicture'
import { useOverlayMounted } from '../shell/popover'
import { tripOf } from '../trip/pages'
import { readable, readingKey } from './reading'
import { artId, mergeTheme, useThemeStyle, validFont, type Theme } from './theme'

type Config = Record<string, Json>
type Base = { id: string; config: Config; revs: Record<string, number> }
type Ref = { entity_id: string }
type Region = { layout?: string; items: Ref[] }

async function loadBase(store: WorkspaceStore, id: string): Promise<Base> {
  const { content } = await store.session.read<KeyedContent<{ config?: Config }>>(id)
  return { id, config: content.payload.config ?? {}, revs: content.key_revs }
}

async function legacyOverview(store: WorkspaceStore, base: Base) {
  const trip = tripOf(base.config.trip)
  if (base.config.reading || !trip || trip.overview.entity_id !== base.id) return
  const blocks = store.outline.childrenOf(base.id).filter(e => readable(e))
  const bar = blocks.find(e => e.placement?.viewport?.role === 'toolbar' && e.view_type === 'richtext')
  if (!bar || !blocks.some(e => e.entity_id === trip.table.entity_id && e.source_id === trip.stops.entity_id)
    || !blocks.some(e => e.entity_id === trip.map.entity_id && e.kind === 'map')) return
  const { content } = await store.session.read<KeyedContent<CellPayload>>(trip.table.entity_id)
  const plan = await store.session.read<TableSourceContent>(trip.stops.entity_id)
  const fields = plan.content.fields.filter(f => !content.payload.fields || content.payload.fields.some(c => c.field_id === f.field_id))
  if (!fields.some(f => f.field_id === 'title' && f.type === 'text')) return
  const roles = { time: 'time', period: 'period', date: 'date', place: 'place', location: 'location_text', summary: 'note' }
  const card = { title: 'title', action: 'open', ...Object.fromEntries(Object.entries(roles).filter(([, id]) => fields.some(f => f.field_id === id))) }
  const regions = [{ items: [{ entity_id: bar.entity_id }] }, { layout: 'split', items: [trip.table, trip.map] }]
  const nav = [{ ...trip.overview, icon: 'itinerary' }, { ...trip.overview, icon: 'route', target: trip.map }]
  for (const [ref, icon] of [[trip.orders, 'bookings'], [trip.notes, 'notes'], [trip.album, 'photos']] as const) {
    const target = store.outline.get(ref.entity_id)
    const surface = target?.kind === 'surface' ? target : store.outline.get(target?.parent_id ?? '')
    if (readable(surface) && surface.kind === 'surface') nav.push({ entity_id: surface.entity_id, icon })
  }
  const routes = plan.content.fields.filter(f => f.type === 'text' || f.type === 'select')
  const scheduled = (base.config.params as { schedule?: { fields?: { route?: string } } })?.schedule
  const route = scheduled?.fields?.route || 'route'
  return { trip, content, card, fields, routes, route: routes.find(f => f.field_id === route)?.field_id ?? '', reading: { regions, nav, header: { summary: trip.summary, roster: trip.roster } } }
}

type Legacy = Awaited<ReturnType<typeof legacyOverview>>

export function ReadingSettings({ surface, onClose }: { surface: EntityEnvelope; onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  useOverlayMounted()
  const id = surface.entity_id
  const [generation, reload] = useState(0)
  const fetchDraft = useCallback(async () => {
    const page = await loadBase(store, id)
    const root = store.session.info().capabilities.includes('manage') ? await loadBase(store, 'root') : undefined
    const legacy = await legacyOverview(store, page).catch(() => undefined)
    return { page, root, legacy }
  }, [id, store])
  const { data, error } = useLoad(fetchDraft, generation)
  return <div className="aiws-modal-backdrop" onKeyDown={e => { if (e.key === 'Escape') onClose() }}>
    <div className="aiws-dialog aiws-reading-settings" role="dialog" aria-modal="true" aria-label={t('aiworkspace.canvas.reading.style')} data-testid="aiws-reading-settings">
      <strong>{t('aiworkspace.canvas.reading.style')}</strong>
      {data ? <SettingsForm key={data.root?.revs['p:config.theme'] ?? 0} refreshed={() => reload(n => n + 1)} {...data} surface={surface} onClose={onClose}/> : <><span>{error || '…'}</span><button onClick={onClose}>{t('aiworkspace.common.close')}</button></>}
    </div>
  </div>
}

function SettingsForm({ surface, page, root, legacy, onClose, refreshed }: {
  refreshed: () => void
  surface: EntityEnvelope; page: Base; root?: Base; legacy?: Legacy; onClose: () => void
}) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  const readOnly = useReadOnlyReason()
  const [workspace, selectRoot] = useState(!!root && !legacy)
  const [draft, edit] = useState<Record<string, Theme>>({})
  const [problem, fail] = useState('')
  const [saving, save] = useState(false)
  const [preview, showPreview] = useState<TemplateThemeResult>()
  const [variant, choose] = useState('plain')
  const importTheme = async (dry: boolean) => {
    if (!root || saving || readOnly || (!dry && !preview?.digest)) return
    save(true)
    fail('')
    try {
      const result = await store.session.extTemplateTheme({
        pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip', parent_id: 'data',
        theme_only: true, expect_theme_rev: dry ? root.revs['p:config.theme'] ?? 0 : preview!.theme_rev,
        ...(dry ? { dry_run: true } : { expect_digest: preview!.digest, variant }),
      })
      if (dry) {
        showPreview(result)
        choose((result.theme as Theme).variant ?? 'plain')
      } else {
        store.versions.bump(['e:root', 'outline', 'any'])
        await store.outline.reload()
        refreshed()
      }
    } catch (e) { fail(String(e)) } finally { save(false) }
  }
  const [group, setGroup] = useState('')
  const [common, setCommon] = useState('')
  const groupField = legacy?.fields.find(f => f.field_id === group)
  const choices = groupField?.type === 'select' ? groupField.options ?? [] : undefined
  const [route, setRoute] = useState(legacy?.route ?? '')
  const config = page.config.reading as { regions?: Region[] } | undefined
  const [regions, arrange] = useState<Region[] | undefined>()
  const [applyLegacy, upgrade] = useState(false)
  const source = regions ?? (applyLegacy ? legacy?.reading.regions : config?.regions)
  const shown: Region[] = Array.isArray(source) ? source.filter(r => Array.isArray(r?.items)).map(r => ({
    ...r, items: r.items.filter((ref: Ref) => typeof ref?.entity_id === 'string'),
  })) : []
  const base = workspace && root ? root : page
  const doc = draft[base.id] ?? (base.config.theme as Theme) ?? {}
  const patch = (changes: Partial<Theme>) => edit({ ...draft, [base.id]: { ...doc, ...changes } })
  const theme = mergeTheme(draft.root ?? (root?.config.theme ?? store.session.info().settings?.theme) as Theme,
    draft[page.id] ?? page.config.theme as Theme)
  const proposal = preview && mergeTheme(preview.theme as Theme, { variant })
  const style = useThemeStyle(proposal ?? theme)
  const image = usePicture(artId(theme, 'hero'))
  const selected = theme.variant ?? 'plain'
  const variants = [...new Set(['plain', ...Object.keys(theme.palettes ?? {}), ...Object.keys(theme.art ?? {})])]
  const blocks = ui.entities.filter(e => readable(e) && e.parent_id === page.id && (e.type_id === 'buckyos.cell' || isDataControl(e.kind)))
  const assets = ui.entities.filter(e => readable(e) && e.type_id === 'buckyos.asset-ref')
  const slotValue = (slot: string, entity?: string | null) => {
    const slots = { ...doc.art?.[selected] }
    if (entity === undefined) delete slots[slot]
    else slots[slot] = entity === null ? null : { entity_id: entity }
    patch({ art: { ...doc.art, [selected]: slots } })
  }
  const invalid = Object.values(draft).some(th => Object.values(th.fonts ?? {}).some(f => f && !validFont(f)))
  const ids = shown.flatMap(r => r.items.map(it => it.entity_id))
  const submit = async () => {
    if (saving || invalid || readOnly) return
    save(true)
    fail('')
    try {
      const ops: Operation[] = []
      if (root && draft.root) ops.push(setConfigOp('root', { theme: draft.root as Json }, root.revs))
      const changes: Config = {}
      if (draft[page.id]) changes.theme = draft[page.id] as Json
      if (regions) changes.reading = { ...config, regions } as Json
      if (legacy && applyLegacy) {
        const { trip, content } = legacy
        changes.reading = legacy.reading as Json
        if (group) {
          const params = page.config.params as Config
          const old = params?.schedule as Config
          if (!common.trim() || !groupField || (choices && !choices.some(o => o.option_id === common)) || !old || !route || group === route) throw new Error(t('aiworkspace.canvas.reading.invalidGroup'))
          const fields = { ...(old.fields as Config), route }
          changes.params = { ...params, group: '', schedule: { ...old, fields, group: { field: group, common: common.trim() } } }
          changes.trip = { ...trip, group_field: group, common_group: common.trim() }
        }
        if (!content.payload.config?.card) ops.push(setConfigOp(trip.table.entity_id, {
          card: { ...legacy.card, mode: group ? 'grouped' : 'timeline', ...(group ? { group, common: common.trim() } : {}) },
        }, content.key_revs))
      }
      if (Object.keys(changes).length) ops.push(setConfigOp(page.id, changes, page.revs))
      if (ops.length) {
        const result = await store.submit({ editId: 'reading:' + page.id, label: t('aiworkspace.canvas.reading.style'), operations: ops })
        if (result.status !== 'accepted' && result.status !== 'saved_locally') throw new Error(result.status === 'conflict' ? t('aiworkspace.scene.trip.conflict') : result.status === 'rejected' ? result.detail ?? result.code : result.status)
        if (changes.reading) store.userState.set(readingKey(page.id), true)
      }
      onClose()
    } catch (e) { fail(String(e)) } finally { save(false) }
  }
  const tokens: Record<string, string> = {
    paper: 'aiworkspace.canvas.reading.paper', ink: 'aiworkspace.canvas.reading.ink', primary: 'aiworkspace.canvas.reading.primary', accent: 'aiworkspace.canvas.reading.accent',
    single: 'aiworkspace.canvas.reading.single', split: 'aiworkspace.canvas.reading.split', columns: 'aiworkspace.canvas.reading.columns',
    heading: 'aiworkspace.canvas.reading.heading', body: 'aiworkspace.canvas.reading.body',
  }
  const canArrange = surface.capabilities.includes('structure')
  if (preview && proposal) {
    const src = preview.previews?.[variant]
    return <>
      <div className="aiws-read-preview" style={style}>
        {src && /^data:image\/(png|jpeg|webp);base64,/.test(src) && <img alt="" src={src}/>}
        <b>{surface.title ?? surface.name}</b>
        <span>{t('aiworkspace.canvas.reading.assets', { count: preview.count })}</span>
      </div>
      <label>{t('aiworkspace.canvas.reading.style')}
        <select data-testid="aiws-template-variant" value={variant} onChange={e => choose(e.target.value)}>
          {[...new Set(['plain', ...Object.keys(proposal.art ?? {})])].map(key => <option key={key} value={key}>{key === 'plain' ? t('aiworkspace.canvas.reading.plain') : key}</option>)}
        </select>
      </label>
      {problem && <div role="alert" className="aiws-error">{problem}</div>}
      <div className="aiws-dialog-actions">
        <button className="is-primary" data-testid="aiws-import-theme" disabled={saving || !!readOnly} onClick={() => void importTheme(false)}>{t('aiworkspace.canvas.reading.import')}</button>
        <button disabled={saving} onClick={() => { showPreview(undefined); fail('') }}>{t('aiworkspace.common.cancel')}</button>
      </div>
    </>
  }
  return <>
    <div className="aiws-read-preview" style={style}>
      {image && <i style={{ backgroundImage: image, backgroundPosition: (theme.focus ?? 75) + '% center' }}/>}
      <b>{surface.title ?? surface.name}</b>
      <span>{shown.flatMap(r => r.items.map(it => ui.byId.get(it.entity_id)?.title || it.entity_id)).join(' · ')}</span>
    </div>
    <div className="aiws-dialog-actions">
      {root && <button type="button" aria-pressed={workspace} onClick={() => selectRoot(true)}>{t('aiworkspace.canvas.reading.workspace')}</button>}
      {canArrange && <button type="button" aria-pressed={!workspace} onClick={() => selectRoot(false)}>{t('aiworkspace.canvas.reading.page')}</button>}
    </div>
    <fieldset disabled={!!readOnly || (!workspace && !canArrange) || saving}>
      {root && tripOf(page.config.trip) && !Object.keys((root.config.theme as Theme)?.art ?? {}).length &&
        <button type="button" data-testid="aiws-preview-theme" disabled={!!Object.keys(draft).length || !!regions || applyLegacy} onClick={() => void importTheme(true)}>{t('aiworkspace.canvas.reading.preview')}</button>}
      <label>{t('aiworkspace.canvas.reading.style')}
        <select data-testid="aiws-theme-variant" value={doc.variant ?? ''} onChange={e => patch({ variant: e.target.value || undefined })}>
          <option value="">{t('aiworkspace.shell.background.theme')}</option>
          {variants.map(key => <option key={key} value={key}>{key === 'plain' ? t('aiworkspace.canvas.reading.plain') : key}</option>)}
        </select>
      </label>
      <label><input type="checkbox" checked={!!theme.creators} onChange={e => patch({ creators: e.target.checked })}/>{t('aiworkspace.canvas.reading.creator')}</label>
      <div className="aiws-dialog-actions">
        {(['paper', 'ink', 'primary', 'accent'] as const).map((k, i) => <label key={k}>{t(tokens[k])}
          <input type="color" value={theme.tokens?.[k] || ['#fffdf7', '#263a35', '#176959', '#a94126'][i]} onChange={e => patch({ tokens: { ...doc.tokens, [k]: e.target.value } })}/>
        </label>)}
      </div>
      {selected !== 'plain' && <details><summary>{t('aiworkspace.canvas.reading.art')}</summary>
        <label><input type="checkbox" checked={theme.images !== false} onChange={e => patch({ images: e.target.checked })}/>{t('aiworkspace.canvas.reading.art')}</label>
        <label>{t('aiworkspace.canvas.reading.focus')}
          <input type="range" min="0" max="100" value={theme.focus ?? 75} onChange={e => patch({ focus: e.target.valueAsNumber })}/>
        </label>
        {Object.keys(theme.art?.[selected] ?? {}).map(slot => {
          const current = theme.art?.[selected]?.[slot]?.entity_id ?? ''
          const original = assets.find(a => a.name === 'art-' + selected + '-' + slot)?.entity_id
          return <div className="aiws-dialog-actions" key={slot}>
            <label>{slot}
              <select data-testid={'aiws-art-' + slot} value={current} onChange={e => slotValue(slot, e.target.value || null)}>
                <option value="">{t('aiworkspace.common.none')}</option>
                {assets.map(asset => <option key={asset.entity_id} value={asset.entity_id}>{asset.name || asset.entity_id}</option>)}
              </select>
            </label>
            <button type="button" disabled={workspace ? !original || original === current : !Object.hasOwn(doc.art?.[selected] ?? {}, slot)}
              onClick={() => slotValue(slot, workspace ? original : undefined)}>{t('aiworkspace.canvas.reading.restore')}</button>
          </div>
        })}
      </details>}
      <details><summary>{t('aiworkspace.canvas.reading.font')}</summary>
        {(['heading', 'body'] as const).map(role => {
          const font = doc.fonts?.[role] ?? { family: '', url: '' }
          const update = (next: typeof font | null) => patch({ fonts: { ...doc.fonts, [role]: next } })
          return <div className="aiws-dialog-actions" key={role}>
            <label>{t(tokens[role])} <input data-testid={'aiws-font-' + role} value={font.family} placeholder="Aa" onChange={e => update({ ...font, family: e.target.value })}/></label>
            <input type="url" aria-label={role + ' URL'} value={font.url} placeholder="https://…/font.woff2" onChange={e => update({ ...font, url: e.target.value })}/>
            <button onClick={() => update(null)}>{t('aiworkspace.common.delete')}</button>
          </div>
        })}
        {invalid && <span role="alert">{t('aiworkspace.canvas.reading.fontError')}</span>}
      </details>
      <button onClick={() => patch({ variant: undefined, creators: undefined, fonts: undefined, tokens: undefined, images: undefined, focus: undefined, art: workspace ? (base.config.theme as Theme)?.art : undefined })}>{t('aiworkspace.shell.background.theme')}</button>
      {!workspace && legacy && <>
        <label><input type="checkbox" data-testid="aiws-upgrade-trip" checked={applyLegacy} onChange={e => { arrange(undefined); upgrade(e.target.checked) }}/>{t('aiworkspace.canvas.reading.enter')}</label>
        {applyLegacy && !legacy.content.payload.config?.card && <>
          <label>{t('aiworkspace.canvas.reading.group')}<select data-testid="aiws-reading-group" value={group} onChange={e => { setCommon(''); setGroup(e.target.value) }}>
            <option value="">{t('aiworkspace.common.none')}</option>{legacy.fields.filter(f => f.type === 'text' || f.type === 'select').map(f => <option value={f.field_id} key={f.field_id}>{f.name}</option>)}
          </select></label>
          {group && <><label>{t('aiworkspace.canvas.reading.common')}
              {choices ? <select data-testid="aiws-reading-common" value={common} onChange={e => setCommon(e.target.value)}>
                <option value="">{t('aiworkspace.common.none')}</option>
                {choices.map(o => <option key={o.option_id} value={o.option_id}>{o.label}</option>)}
              </select> : <input data-testid="aiws-reading-common" value={common} onChange={e => setCommon(e.target.value)}/>}
            </label>
            <label>{t('aiworkspace.canvas.reading.route')}<select value={route} onChange={e => setRoute(e.target.value)}>
              <option value="">{t('aiworkspace.common.none')}</option>{legacy.routes.map(f => <option value={f.field_id} key={f.field_id}>{f.name}</option>)}
            </select></label></>}
        </>}
      </>}
      {!workspace && !applyLegacy && <details><summary>{t('aiworkspace.canvas.reading.enter')}</summary>
        {shown.map((r, i) => <div key={i} className="aiws-dialog-actions">
          <select value={r.layout ?? 'single'} onChange={e => arrange(shown.map((item, n) => n === i ? { ...item, layout: e.target.value } : item))}>
            {['single', 'split', 'columns'].map(k => <option value={k} key={k}>{t(tokens[k])}</option>)}
          </select>
          {r.items.map(item => <button key={item.entity_id} onClick={() => arrange(shown.map((v, n) => n === i ? { ...v, items: v.items.filter(it => it !== item) } : v).filter(v => v.items.length))}>
            {ui.byId.get(item.entity_id)?.title || item.entity_id} ×</button>)}
          <button disabled={!i} onClick={() => { const next = [...shown]; next.splice(i, 1); next.splice(i - 1, 0, r); arrange(next) }}>↑</button>
        </div>)}
        {blocks.filter(e => !ids.includes(e.entity_id)).map(e => <button key={e.entity_id} onClick={() => {
          const items = [{ entity_id: e.entity_id }]
          const last = shown.at(-1)
          arrange(last && ['split', 'columns'].includes(last.layout || '') && last.items.length === 1
            ? [...shown.slice(0, -1), { ...last, items: [...last.items, ...items] }] : [...shown, { items }])
        }}>+ {e.title || e.name || e.entity_id}</button>)}
      </details>}
    </fieldset>
    {problem && <div role="alert" className="aiws-error">{problem}</div>}
    <div className="aiws-dialog-actions">
      <button className="is-primary" data-testid="aiws-reading-save" disabled={!!readOnly || saving || invalid} onClick={() => void submit()}>{t('aiworkspace.common.apply')}</button>
      <button disabled={saving} onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
    </div>
  </>
}
