import { useCallback, useState } from 'react'
import { isDataControl } from '@controls/contract'
import { unwrap } from '../../api/client'
import type { EntityEnvelope, Json, KeyedContent, Operation, Result, TemplateThemeResult } from '../../api/types'
import { useLoad, useReadOnlyReason, useStore, useWorkspaceUi } from '../../state/hooks'
import { setConfigOp } from '../../state/settings'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { usePicture } from '../notes/usePicture'
import { useOverlayMounted } from '../shell/popover'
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

type Migration = {
  changes: string[]; warnings: string[]; digest: string; epoch: string; head_seq: number; commit_id?: string
}

export function ReadingSettings({ surface, onClose }: { surface: EntityEnvelope; onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  useOverlayMounted()
  const id = surface.entity_id
  const [generation, reload] = useState(0)
  const fetchDraft = useCallback(async () => {
    const page = await loadBase(store, id)
    const root = store.session.info().capabilities.includes('manage') ? await loadBase(store, 'root') : undefined
    return { page, root, generation }
  }, [id, store, generation])
  const { data, error } = useLoad(fetchDraft)
  return <div className="aiws-modal-backdrop" onKeyDown={e => { if (e.key === 'Escape') onClose() }}>
    <div className="aiws-dialog aiws-reading-settings" role="dialog" aria-modal="true" aria-label={t('aiworkspace.canvas.reading.style')} data-testid="aiws-reading-settings">
      <strong>{t('aiworkspace.canvas.reading.style')}</strong>
      {data?.generation === generation ? <SettingsForm key={generation} refreshed={() => reload(n => n + 1)} {...data} surface={surface} onClose={onClose}/> : <><span>{error || '…'}</span><button onClick={onClose}>{t('aiworkspace.common.close')}</button></>}
    </div>
  </div>
}

function SettingsForm({ surface, page, root, onClose, refreshed }: {
  refreshed: () => void
  surface: EntityEnvelope; page: Base; root?: Base; onClose: () => void
}) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  const readOnly = useReadOnlyReason()
  const [workspace, selectRoot] = useState(!!root)
  const [draft, edit] = useState<Record<string, Theme>>({})
  const [problem, fail] = useState('')
  const [saving, save] = useState(false)
  const { data: library, error: libraryError } = useLoad(useCallback(async () => {
    if (!root || store.session.status().kind !== 'live') return []
    const packages = await store.session.extListLibrary()
    return packages.flatMap(pkg => pkg.needs_newer ? [] : (pkg.templates ?? []).filter(template => template.category === 'workspace').map(template => ({
      id: pkg.pkg_id + '/' + template.id, pkg_id: pkg.pkg_id, template_id: template.id, version: pkg.version,
      title: template.title, migration: !!template.meta?.migration,
    })))
  }, [root, store]))
  const [template, selectTemplate] = useState('')
  const selectedTemplate = library?.find(item => item.id === template)
  const [plan, review] = useState<Migration>()
  const [preview, showPreview] = useState<TemplateThemeResult>()
  const [variant, choose] = useState('plain')
  const migrate = async (dry: boolean) => {
    if (!root || !selectedTemplate?.migration || saving || readOnly || (!dry && !plan?.digest)) return
    fail('')
    save(true)
    try {
      const result = unwrap(await store.session.call<Result<Migration>>('ext.add_from_template', {
        workspace_id: store.session.workspaceId, pkg_id: selectedTemplate.pkg_id,
        template_id: selectedTemplate.template_id, parent_id: 'data', migration: true, dry_run: dry,
        ...(!dry && plan ? { expect_digest: plan.digest, expect_head_seq: plan.head_seq, expect_epoch: plan.epoch } : {}),
      }))
      if (dry) review(result)
      else {
        if (result.commit_id) store.undo.pushCommit(result.commit_id, t('aiworkspace.ext.upgrade.title', { name: selectedTemplate.title }))
        store.versions.bump(['e:root', 'e:' + page.id, 'outline', 'any'])
        await store.outline.reload()
        onClose()
      }
    } catch (e) { fail(String(e)) } finally { save(false) }
  }
  const importTheme = async (dry: boolean) => {
    if (!root || !selectedTemplate || saving || readOnly || (!dry && !preview?.digest)) return
    save(true)
    fail('')
    try {
      const result = await store.session.extTemplateTheme({
        pkg_id: selectedTemplate.pkg_id, template_id: selectedTemplate.template_id, parent_id: 'data',
        theme_only: true, expect_theme_rev: dry ? root.revs['p:config.theme'] ?? 0 : preview!.theme_rev,
        ...(dry ? { dry_run: true } : { expect_digest: preview!.digest, variant }),
      })
      if (dry) {
        showPreview(result)
        choose((result.theme as Theme).variant ?? 'plain')
      } else {
        if (result.commit_id) store.undo.pushCommit(result.commit_id, t('aiworkspace.canvas.reading.import'))
        store.versions.bump(['e:root', 'outline', 'any'])
        await store.outline.reload()
        refreshed()
      }
    } catch (e) { fail(String(e)) } finally { save(false) }
  }
  const config = page.config.reading as { regions?: Region[] } | undefined
  const [regions, arrange] = useState<Region[] | undefined>()
  const source = regions ?? config?.regions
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
      if (Object.keys(changes).length) ops.push(setConfigOp(page.id, changes, page.revs))
      if (ops.length) {
        const result = await store.submit({ editId: 'reading:' + page.id, label: t('aiworkspace.canvas.reading.style'), operations: ops })
        if (result.status !== 'accepted' && result.status !== 'saved_locally') throw new Error(result.status === 'conflict' ? t('aiworkspace.core.store.conflictChanged', { code: result.code }) : result.status === 'rejected' ? result.detail ?? result.code : result.status)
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
  if (plan && selectedTemplate) return <>
    <b>{t('aiworkspace.ext.upgrade.title', { name: selectedTemplate.title })}</b>
    <small>{selectedTemplate.id} · {selectedTemplate.version} · #{plan.head_seq}</small>
    {plan.changes.length
      ? <ul data-testid="aiws-template-changes">{plan.changes.map((item, i) => <li key={i}>{item}</li>)}</ul>
      : <p>{t('aiworkspace.ext.upgrade.unchanged')}</p>}
    {!!plan.warnings.length && <ul role="alert">{plan.warnings.map((item, i) => <li key={i}>{item}</li>)}</ul>}
    {problem && <div role="alert" className="aiws-error">{problem}</div>}
    <div className="aiws-dialog-actions">
      <button className="is-primary" data-testid="aiws-confirm-migration" disabled={saving || !!readOnly || !plan.changes.length}
        onClick={() => void migrate(false)}>{t('aiworkspace.ext.upgrade.run', { version: selectedTemplate.version })}</button>
      <button data-testid="aiws-cancel-migration" disabled={saving} onClick={() => { review(undefined); fail('') }}>{t('aiworkspace.common.cancel')}</button>
    </div>
  </>
  if (preview && proposal) {
    const src = preview.previews?.[variant]
    return <>
      <small>{selectedTemplate?.id} · {preview.version} · #{preview.theme_rev}</small>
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
      {workspace && libraryError && <small role="alert">{libraryError}</small>}
      {workspace && root && !!library?.length && <>
        <label>{t('aiworkspace.shell.new.tab.template')}
          <select data-testid="aiws-reading-template" value={template} onChange={e => { selectTemplate(e.target.value); fail('') }}>
            <option value="">{t('aiworkspace.common.none')}</option>
            {library.map(item => <option key={item.id} value={item.id}>{item.title} · {item.pkg_id} · {item.version}</option>)}
          </select>
        </label>
        {selectedTemplate && <div className="aiws-dialog-actions">
          <button type="button" data-testid="aiws-preview-theme" disabled={!!Object.keys(draft).length || !!regions} onClick={() => void importTheme(true)}>{t('aiworkspace.canvas.reading.preview')}</button>
          {selectedTemplate.migration && <button type="button" data-testid="aiws-preview-migration" disabled={!!Object.keys(draft).length || !!regions} onClick={() => void migrate(true)}>{t('aiworkspace.ext.upgrade.action')}</button>}
        </div>}
      </>}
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
          const original = (base.config.theme as Theme)?.art?.[selected]?.[slot]?.entity_id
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
      {!workspace && <details><summary>{t('aiworkspace.canvas.reading.enter')}</summary>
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
