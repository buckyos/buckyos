import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { ChevronRight, ListChecks, Search } from 'lucide-react'
import { unwrap, type AiwsClient } from '../../api/client'
import { describeError } from '../../api/session'
import type { LibraryPackage } from '../../api/types'
import { useAiwsText } from '../../useAiwsText'
import { hueOf } from '../home/model'
import { newVideoWorkspace } from '../video/start'
import { TemplateWizard } from './sceneWizard'
import { workspaceTemplates, type TemplateTopic, type WorkspaceTemplate } from './workspaceTemplates'
import './newFromTemplate.css'

const TemplateCover = memo(function TemplateCover({ item }: { item: WorkspaceTemplate }) {
  const design = item.builtin ?? (item.topic === 'travel' || item.topic === 'development' ? item.topic : 'library')
  const hue = { sample: 218, quarterly: 163, film: 18, longread: 36, travel: 185, development: 234, library: hueOf(item.key) }[design]
  return (
    <span className="aiws-template-cover" style={{ '--cover-hue': hue } as CSSProperties} aria-hidden="true">
      <svg viewBox="0 0 128 72" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
        {design === 'travel' && <>
          <path d="M9 24 45 9l38 14 36-15v42L83 65 45 51 9 66Z" fill="var(--paper)" stroke="none" />
          <path d="M45 9v42m38-28v42" opacity=".18" />
          <path d="M26 45c24-39 38 32 69-8" strokeDasharray="3 5" />
          <circle cx="26" cy="45" r="4" fill="var(--paper)" />
          <path d="M96 36c-2-3-11-11-11-17a11 11 0 0 1 22 0c0 6-9 14-11 17Z" fill="currentColor" />
          <circle cx="96" cy="19" r="4" fill="var(--paper)" stroke="none" />
        </>}
        {design === 'development' && <>
          <rect x="15" y="9" width="86" height="54" rx="6" fill="var(--paper)" stroke="none" />
          <path d="M15 22h86" opacity=".25" />
          <path d="M24 16h1m5 0h1m5 0h1" strokeWidth="3" />
          <path d="m28 33 9 8-9 8m15 0h14" strokeWidth="4" />
          <rect x="72" y="27" width="41" height="38" rx="8" fill="currentColor" stroke="none" />
          <g stroke="var(--paper)" strokeWidth="2.5">
            <path d="M85 39v14m0-2c0-7 15-2 15-12" />
            <circle cx="85" cy="36" r="3" /><circle cx="100" cy="36" r="3" /><circle cx="85" cy="56" r="3" />
          </g>
        </>}
        {design === 'sample' && <>
          <rect x="20" y="10" width="76" height="54" rx="5" fill="var(--paper)" stroke="none" />
          <path d="M30 21h33m-20 12h34M43 44h23M43 55h29" opacity=".55" />
          <path d="m30 33 2 2 4-5m-6 14 2 2 4-5" />
          <rect x="30" y="52" width="6" height="6" rx="1" opacity=".4" />
          <path d="M80 29h26q4 0 4 4v13q0 4-4 4H91l-8 6v-6h-3q-4 0-4-4V33q0-4 4-4Z" fill="currentColor" />
          <path d="M83 37h20m-20 6h12" stroke="var(--paper)" />
        </>}
        {design === 'quarterly' && <>
          <rect x="18" y="12" width="92" height="50" rx="5" fill="var(--paper)" stroke="none" />
          <path d="M30 51V40m12 11V31m12 20V36m12 15V23" strokeWidth="7" opacity=".75" />
          <circle cx="89" cy="32" r="10" strokeWidth="6" opacity=".25" />
          <path d="M89 22a10 10 0 1 1-10 10" strokeWidth="6" strokeLinecap="butt" />
          <path d="M79 53h20" opacity=".5" />
        </>}
        {design === 'film' && <g transform="rotate(-6 64 36)">
          <rect x="13" y="12" width="102" height="48" rx="4" fill="currentColor" />
          <path d="M19 17h91M19 55h91" strokeWidth="4" strokeDasharray="3 8" stroke="var(--paper)" />
          <path d="M13 24h22v24H13m102 0H93V24h22" fill="var(--paper)" opacity=".55" />
          <rect x="39" y="23" width="50" height="26" rx="2" fill="var(--paper)" stroke="none" />
          <path d="m60 30 10 6-10 6Z" fill="currentColor" />
        </g>}
        {design === 'longread' && <>
          <path d="M31 72V12q0-5 5-5h52q5 0 5 5v60" fill="var(--paper)" stroke="none" />
          <path d="M43 21h28" strokeWidth="5" />
          <path d="M43 33h37m-37 8h33m-33 8h37m-37 8h18" opacity=".5" />
          <path d="m75 60 2-8 28-28 6 6-28 28Z" fill="currentColor" />
        </>}
        {design === 'library' && <>
          <rect x="31" y="16" width="69" height="47" rx="5" fill="currentColor" opacity=".3" transform="rotate(7 65 40)" />
          <rect x="26" y="10" width="69" height="47" rx="5" fill="var(--paper)" stroke="none" />
          <path d="M36 20h26m-26 9h49m-49 8h42m-42 8h30" opacity=".7" />
        </>}
      </svg>
    </span>
  )
})

/** Not a template: a Workspace that starts with choosing footage (ui/video). */
const VideoCover = () => (
  <span className="aiws-template-cover" style={{ '--cover-hue': 262 } as CSSProperties} aria-hidden="true">
    <svg viewBox="0 0 128 72" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <rect x="22" y="8" width="84" height="38" rx="5" fill="var(--paper)" stroke="none" />
      <path d="m58 18 14 9-14 9Z" fill="currentColor" />
      <path d="M26 58h16m10 0h28m10 0h12" strokeWidth="10" opacity=".55" />
      <path d="M47 50v16m38-16v16" />
    </svg>
  </span>
)

export function NewFromTemplate({ client, onlyPackage, tabs, onOpen }: {
  client: AiwsClient
  onlyPackage?: string
  tabs: ReactNode
  onOpen: (workspaceId: string, conversation?: boolean) => void
}) {
  const { t } = useAiwsText()
  const [only, setOnly] = useState(onlyPackage ?? null)
  const [packages, setPackages] = useState<LibraryPackage[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  const [topic, setTopic] = useState<'all' | TemplateTopic>('all')
  const [schema, setSchema] = useState('')
  const [query, setQuery] = useState('')
  const [chosen, setChosen] = useState<string | null>(null)
  const [making, setMaking] = useState(false)
  const grid = useRef<HTMLDivElement>(null)
  const previous = useRef<{ index: number; top: number } | null>(null)
  useEffect(() => {
    let live = true
    void client.extListLibrary().then(unwrap).then(
      (r) => { if (live) setPackages(r.packages) },
      (e) => { if (live) setError(describeError(e)) },
    )
    return () => { live = false }
  }, [client, attempt])
  useLayoutEffect(() => {
    if (!grid.current) return
    grid.current.scrollTop = previous.current?.top ?? 0
    if (previous.current) {
      const card = grid.current.children[previous.current.index]
      if (card instanceof HTMLButtonElement) card.focus({ preventScroll: true })
      previous.current = null
    }
  }, [chosen, topic, schema, query])

  const items = useMemo(() => workspaceTemplates(packages ?? [], only, t), [packages, only, t])
  const selected = items.find((item) => item.key === chosen)
  if (selected) {
    return <TemplateWizard client={client} item={selected} cover={<TemplateCover item={selected} />} onBack={() => setChosen(null)} onOpen={onOpen} />
  }

  const onlyState = error ? 'error' : !packages ? 'loading' : items.length ? 'ok' : packages.some((pkg) => pkg.pkg_id === only) ? 'canvas_only' : 'missing'
  const topics = {
    all: t('aiworkspace.home.tab.all'),
    travel: t('aiworkspace.shell.new.template.travel'),
    development: t('aiworkspace.shell.new.template.development'),
    demo: t('aiworkspace.shell.new.template.demo'),
  }
  const matching = topic === 'all' ? items : items.filter((item) => item.topic === topic)
  const schemas = new Map<string, string>()
  for (const { template: { data } } of matching) {
    if (data) schemas.set(data.schema, data.title || data.schema)
  }
  const canFilterSchema = schemas.size > 1 || (schemas.size === 1 && matching.some(({ template }) => !template.data))
  const search = query.trim().toLowerCase()
  const shown = matching.filter(({ template, pkgId }) => (!schema || template.data?.schema === schema)
    && (!search || [template.title, template.description, pkgId].some((s) => s?.toLowerCase().includes(search))))
  const makeVideo = async () => {
    setMaking(true)
    setError(null)
    try {
      onOpen((await newVideoWorkspace(client, '')).workspace_id)
    } catch (failure) {
      setError(t('aiworkspace.shell.new.createFailed', { error: describeError(failure) }))
      setMaking(false)
    }
  }
  const clear = () => { setTopic('all'); setQuery(''); setSchema('') }

  return (
    <>
      {tabs}
      {only && (
        <div className={onlyState === 'missing' || onlyState === 'canvas_only' ? 'aiws-warning' : 'aiws-muted'} role="status" data-testid="aiws-template-package" data-state={onlyState}>
          {onlyState === 'canvas_only' ? t('aiworkspace.shell.new.template.packageCanvasOnly', { pkg: only })
            : onlyState === 'missing' ? t('aiworkspace.shell.new.template.packageMissing', { pkg: only })
              : t('aiworkspace.shell.new.template.packageOnly', { pkg: only })}
          {' '}<button type="button" className="aiws-link" data-testid="aiws-template-show-all" onClick={() => { setOnly(null); clear() }}>{t('aiworkspace.shell.new.template.showAll')}</button>
        </div>
      )}
      {items.length > 0 && (
        <div className="aiws-template-filters">
          <div role="group" aria-label={t('aiworkspace.shell.new.tab.template')} className="aiws-template-topics">
            {(Object.keys(topics) as (keyof typeof topics)[]).map((key) => (
              <button type="button" key={key} data-testid={`aiws-template-category-${key}`} aria-pressed={key === topic}
                onClick={() => { setTopic(key); setSchema('') }}>{topics[key]}</button>
            ))}
          </div>
          {items.length > 6 && (
            <label className="aiws-catalog-search-wrap">
              <Search size={15} aria-hidden="true" />
              <input type="search" aria-label={t('aiworkspace.home.search')} placeholder={t('aiworkspace.home.search')} value={query} onChange={(event) => setQuery(event.target.value)} />
            </label>
          )}
          {canFilterSchema && (
            <select aria-label={t('aiworkspace.scene.filter.label')} data-testid="aiws-template-schema-filter" value={schema} onChange={(event) => setSchema(event.target.value)}>
              <option value="">{t('aiworkspace.scene.filter.all')}</option>
              {[...schemas].map(([url, title]) => <option key={url} value={url}>{title}</option>)}
            </select>
          )}
        </div>
      )}
      <div className="aiws-template-list" data-testid="aiws-template-list" ref={grid}>
        {shown.map((item, index) => {
          const { template, pkgId } = item
          const name = template.title || template.id
          const hint = template.data && t('aiworkspace.scene.schemaChip', { title: template.data.title || template.data.schema })
          return (
            <button type="button" key={item.key} className="aiws-template" title={pkgId ? `${name} · ${pkgId}` : name}
              data-testid={`aiws-template-${item.builtin ?? `lib-${pkgId}-${template.id}`}`}
              onClick={() => { previous.current = { index, top: grid.current?.scrollTop ?? 0 }; setChosen(item.key) }}>
              <TemplateCover item={item} />
              <span className="aiws-template-title"><b>{name}</b><ChevronRight size={14} aria-hidden="true" /></span>
              {hint && <span className="aiws-template-hint" data-testid={`aiws-template-schema-${pkgId}-${template.id}`} title={hint} role="img" aria-label={hint}><ListChecks size={15} /></span>}
            </button>
          )
        })}
        {!only && topic === 'all' && !schema && !search && (
          <button type="button" className="aiws-template" data-testid="aiws-create-video" disabled={making} onClick={() => void makeVideo()}>
            <VideoCover />
            <span className="aiws-template-title"><b>{t('aiworkspace.video.startTitle')}</b><ChevronRight size={14} aria-hidden="true" /></span>
          </button>
        )}
        {error && <div className="aiws-error" role="alert">{error}{' '}<button type="button" onClick={() => { setError(null); setAttempt(attempt + 1) }}>{t('aiworkspace.common.retry')}</button></div>}
        {!packages && !error && <div className="aiws-muted" role="status">{t('aiworkspace.home.loading')}</div>}
        {packages && items.length > 0 && !shown.length && <div className="aiws-muted" role="status">
          {t('aiworkspace.home.noMatch')}{' '}<button type="button" className="aiws-link" onClick={clear}>{t('aiworkspace.home.clearFilters')}</button>
        </div>}
      </div>
    </>
  )
}
