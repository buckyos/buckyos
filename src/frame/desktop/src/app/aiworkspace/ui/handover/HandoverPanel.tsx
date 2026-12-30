/* The handover panel (TODO aiws-import-quick-entry §3.1): AI Workspace's one way of asking where something handed to it
 * goes. First the workspace — recent first, a search, all of them on request, or a new one named after the first file;
 * only workspaces this user may write to. Then the canvas, as a file is picked in a folder: the workspace's canvas tree
 * with the canvas this user last had open chosen, a search, and "New canvas" in the folder at hand; a canvas this user
 * may not add to, or a folder it may not read, is shown but cannot be chosen, and says why. A workspace without a
 * canvas gets a new one. The panel reads only the workspace list and the canvas tree: it opens no workspace and reads
 * no file. Cancelling does nothing.
 *
 * Who shows it decides what a choice does (`onChoose`): the source of an "Import to AI Workspace…" reads and hands the
 * files over (SourceHandover.tsx); the AI Workspace window gives a handover that came without a target its target
 * (AIWorkspaceAppPanel). A failure stays in the panel. On a phone the panel is a bottom sheet. */

import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useWorkspaceEvent } from '../window'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ChevronDown, ChevronLeft, ChevronRight, Folder, FolderLock, FolderOpen, Plus, Search, X } from 'lucide-react'
import type { AiwsClient } from '../../api/client'
import { describeError } from '../../api/session'
import type { EntityEnvelope, WorkspaceListItem } from '../../api/types'
import { useAiwsText } from '../../useAiwsText'
import { SurfaceIcon } from '../canvas/icons'
import { entryLabel, isPathFolder, searchEntries, SURFACES_ROOT, treeRows } from '../surfaces/tree'
import { canAddTo, canCreateIn, canvasesOf, loadCanvasTree, loadWorkspaces, type CanvasTree, type WorkspaceChoices } from './data'

/** What the user chose: a workspace (or a new one, by its title) and a canvas in it (or a new one, in a folder). */
export interface HandoverChoice {
  workspace: { id: string; title: string } | { create: string }
  surface: { id: string; title: string } | { create: { parentId: string; title: string } }
}

export interface HandoverPanelProps {
  /** AI Workspace's client; null with `unavailable` when it cannot be reached from here. */
  client: AiwsClient | null
  unavailable?: string | null
  /** The names of the files handed over. */
  names: string[]
  /** Why the files are asked about again (their canvas is gone, could not be made), shown above the choice. */
  notice?: string | null
  /** The workspace to start in (step two): the one the AI Workspace window has open. */
  initialWorkspaceId?: string | null
  /** The workspace open in the AI Workspace window now, marked in the list. */
  currentWorkspaceId?: string | null
  /** `fixed` over the whole page (a source), `absolute` over the AI Workspace window. */
  overlay: 'fixed' | 'absolute'
  phone: boolean
  /** Carries the choice out; `progress` names what it is doing. A thrown error is shown in the panel. */
  onChoose: (choice: HandoverChoice, progress: (text: string) => void) => Promise<void>
  onCancel: () => void
}

type Load<T> = { state: 'loading' } | { state: 'failed'; reason: string } | { state: 'ready'; data: T }

const PHONE_ROW = 48
const DESK_ROW = 36

export function HandoverPanel({ client, unavailable, names, notice, initialWorkspaceId, currentWorkspaceId, overlay, phone, onChoose, onCancel }: HandoverPanelProps) {
  const { t } = useAiwsText()
  const firstName = names[0] ?? ''
  const [workspaces, setWorkspaces] = useState<Load<WorkspaceChoices>>({ state: 'loading' })
  const [chosen, setChosen] = useState<{ id: string; title: string } | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [failure, setFailure] = useState<string | null>(unavailable ? t('aiworkspace.handover.unavailable', { reason: unavailable }) : notice ?? null)
  const started = useRef(false)

  useEffect(() => {
    if (!client) return
    let live = true
    loadWorkspaces(client).then(
      (data) => {
        if (!live) return
        setWorkspaces({ state: 'ready', data })
        // the window's own workspace: straight to its canvases (the list is one step back)
        const initial = initialWorkspaceId ? data.all.find((w) => w.workspace_id === initialWorkspaceId) : undefined
        if (initial && !started.current) setChosen({ id: initial.workspace_id, title: initial.title })
        started.current = true
      },
      (error: unknown) => { if (live) setWorkspaces({ state: 'failed', reason: describeError(error) }) },
    )
    return () => { live = false }
  }, [client, initialWorkspaceId])

  // Esc cancels, as the panel's ×
  const cancelRef = useRef(onCancel)
  useEffect(() => { cancelRef.current = onCancel })
  const ownsEvent = useWorkspaceEvent()
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (ownsEvent(event) && event.key === 'Escape') { event.stopPropagation(); cancelRef.current() } }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [ownsEvent])

  const run = (choice: HandoverChoice) => {
    if (busy) return
    setFailure(null)
    setBusy(t('aiworkspace.handover.opening'))
    onChoose(choice, (text) => setBusy(text)).then(
      () => setBusy(null),
      (error: unknown) => {
        setBusy(null)
        setFailure(error instanceof Error && error.name === 'HandoverMessage' ? error.message : t('aiworkspace.handover.failed', { reason: describeError(error) }))
      },
    )
  }

  const subject = names.length > 1 ? t('aiworkspace.handover.subjectMany', { name: firstName, count: names.length - 1 }) : firstName
  const sheet = phone
    ? 'w-full max-h-[88dvh] rounded-t-[20px] pb-[max(12px,env(safe-area-inset-bottom))]'
    : 'w-full max-w-[460px] max-h-[min(640px,calc(100%-48px))] rounded-[16px]'
  return (
    <div
      className={`${overlay} inset-0 z-[1950] flex justify-center bg-[color:color-mix(in_srgb,var(--cp-shadow)_30%,transparent)] ${phone ? 'items-end' : 'items-center p-6'}`}
      onClick={() => { if (!busy) onCancel() }}
      data-testid="aiws-handover"
      data-step={chosen ? 'canvas' : 'workspace'}
    >
      <div
        className={`flex min-h-0 flex-col border border-[color:var(--cp-border)] bg-[color:var(--cp-surface-opaque)] text-[color:var(--cp-text)] shadow-[var(--cp-panel-shadow)] ${sheet}`}
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={t('aiworkspace.handover.title')}
      >
        <div className="flex items-start gap-2 px-4 pb-2 pt-4">
          <div className="min-w-0 flex-1">
            <div className="text-[15px] font-semibold">{t('aiworkspace.handover.title')}</div>
            <div className="truncate text-[12px] text-[color:var(--cp-muted)]" title={names.join('\n')} data-testid="aiws-handover-subject">{subject}</div>
          </div>
          <button type="button" onClick={onCancel} disabled={!!busy} aria-label={t('aiworkspace.handover.cancel')} className="-mr-1 rounded-full p-1.5 hover:bg-[color:var(--cp-surface-2)] disabled:opacity-50" data-testid="aiws-handover-close">
            <X size={16} />
          </button>
        </div>
        {!client ? null : chosen ? (
          <CanvasStep
            key={chosen.id}
            client={client}
            workspace={chosen}
            phone={phone}
            busy={!!busy}
            onBack={() => { setChosen(null); setFailure(null) }}
            onCancel={onCancel}
            onChoose={(surface) => run({ workspace: chosen, surface })}
          />
        ) : (
          <WorkspaceStep
            load={workspaces}
            currentWorkspaceId={currentWorkspaceId ?? null}
            firstName={firstName}
            phone={phone}
            busy={!!busy}
            onPick={(w) => { setChosen({ id: w.workspace_id, title: w.title }); setFailure(null) }}
            onCreate={(title) => run({ workspace: { create: title }, surface: { create: { parentId: SURFACES_ROOT, title: t('aiworkspace.shell.new.canvas.defaultName', { n: 1 }) } } })}
          />
        )}
        {busy || failure ? (
          <div className="border-t border-[color:var(--cp-border)] px-4 py-2 text-[12px] leading-5">
            {busy ? <span className="flex items-center gap-2 text-[color:var(--cp-muted)]" role="status" data-testid="aiws-handover-busy"><LoadingOrb size={14} decorative />{busy}</span> : null}
            {failure && !busy ? <span role="alert" className="block text-[color:var(--cp-danger,#c62828)] [overflow-wrap:anywhere]" data-testid="aiws-handover-failure">{failure}</span> : null}
          </div>
        ) : null}
      </div>
    </div>
  )
}

const rowClass = 'flex w-full min-w-0 items-center gap-2 rounded-[10px] px-2 text-left text-[13px] hover:bg-[color:var(--cp-surface-2)] focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)] disabled:cursor-not-allowed disabled:hover:bg-transparent'
const inputClass = 'h-9 w-full min-w-0 rounded-[10px] border border-[color:var(--cp-border)] bg-transparent px-3 text-[13px] outline-none focus:border-[color:var(--cp-accent)]'
const primaryClass = 'inline-flex h-9 shrink-0 items-center justify-center rounded-[10px] bg-[color:var(--cp-accent)] px-4 text-[13px] font-medium text-white disabled:opacity-50'
const secondaryClass = 'inline-flex h-9 shrink-0 items-center justify-center rounded-[10px] border border-[color:var(--cp-border)] px-4 text-[13px] hover:border-[color:var(--cp-accent)] disabled:opacity-50'

function SearchBox({ value, onChange, label, testId }: { value: string; onChange: (value: string) => void; label: string; testId: string }) {
  return (
    <label className="relative block px-4 pb-2">
      <Search size={14} className="pointer-events-none absolute left-7 top-1/2 -translate-y-1/2 text-[color:var(--cp-muted)]" aria-hidden />
      <input type="search" value={value} onChange={(event) => onChange(event.target.value)} placeholder={label} aria-label={label} className={`${inputClass} pl-8`} data-testid={testId} />
    </label>
  )
}

function Heading({ children }: { children: ReactNode }) {
  return <div className="px-2 pb-1 pt-2 text-[11px] font-medium text-[color:var(--cp-muted)]">{children}</div>
}

function Note({ children, testId, alert }: { children: ReactNode; testId?: string; alert?: boolean }) {
  return <p className={`px-2 py-3 text-[12px] leading-5 ${alert ? 'text-[color:var(--cp-danger,#c62828)]' : 'text-[color:var(--cp-muted)]'}`} role={alert ? 'alert' : undefined} data-testid={testId}>{children}</p>
}

// ─── Step one: the workspace ───

function WorkspaceStep({ load, currentWorkspaceId, firstName, phone, busy, onPick, onCreate }: {
  load: Load<WorkspaceChoices>
  currentWorkspaceId: string | null
  firstName: string
  phone: boolean
  busy: boolean
  onPick: (workspace: WorkspaceListItem) => void
  onCreate: (title: string) => void
}) {
  const { t } = useAiwsText()
  const [query, setQuery] = useState('')
  const [showAll, setShowAll] = useState(false)
  const [naming, setNaming] = useState<string | null>(null)
  const rowHeight = phone ? PHONE_ROW : DESK_ROW
  const row = (w: WorkspaceListItem, section: string) => (
    <button key={`${section}:${w.workspace_id}`} type="button" className={rowClass} style={{ minHeight: rowHeight }} disabled={busy} onClick={() => onPick(w)} data-testid={`aiws-handover-ws-${w.workspace_id}`} data-section={section}>
      <span className="min-w-0 flex-1 truncate">{w.title}</span>
      {w.workspace_id === currentWorkspaceId ? <span className="shrink-0 text-[11px] text-[color:var(--cp-muted)]">{t('aiworkspace.handover.workspace.current')}</span> : null}
      <ChevronRight size={14} className="shrink-0 text-[color:var(--cp-muted)]" aria-hidden />
    </button>
  )
  let body: ReactNode
  if (load.state === 'loading') body = <Note testId="aiws-handover-loading">{t('aiworkspace.handover.workspace.loading')}</Note>
  else if (load.state === 'failed') body = <Note alert testId="aiws-handover-load-failed">{t('aiworkspace.handover.workspace.loadFailed', { reason: load.reason })}</Note>
  else {
    const q = query.trim().toLowerCase()
    const { recent, all } = load.data
    if (q) {
      const hits = all.filter((w) => w.title.toLowerCase().includes(q))
      body = hits.length ? hits.map((w) => row(w, 'search')) : <Note>{t('aiworkspace.handover.workspace.noMatch', { query: query.trim() })}</Note>
    } else if (all.length === 0) {
      body = <Note testId="aiws-handover-no-workspace">{t('aiworkspace.handover.workspace.none')}</Note>
    } else {
      const expanded = showAll || recent.length === 0
      body = (
        <>
          {recent.length > 0 ? <><Heading>{t('aiworkspace.handover.workspace.recent')}</Heading>{recent.map((w) => row(w, 'recent'))}</> : null}
          {expanded ? (
            <>
              {recent.length > 0 ? <Heading>{t('aiworkspace.handover.workspace.allHeading')}</Heading> : null}
              {all.map((w) => row(w, 'all'))}
            </>
          ) : (
            <button type="button" className={`${rowClass} text-[color:var(--cp-accent)]`} style={{ minHeight: rowHeight }} onClick={() => setShowAll(true)} data-testid="aiws-handover-show-all">
              <ChevronDown size={14} aria-hidden /> {t('aiworkspace.handover.workspace.all', { count: all.length })}
            </button>
          )}
        </>
      )
    }
  }
  return (
    <>
      <div className="px-4 pb-2 text-[13px] font-medium">{t('aiworkspace.handover.workspace.heading')}</div>
      <SearchBox value={query} onChange={setQuery} label={t('aiworkspace.handover.workspace.search')} testId="aiws-handover-ws-search" />
      <div className="min-h-[120px] flex-1 overflow-y-auto px-2" data-testid="aiws-handover-workspaces">{body}</div>
      <div className="border-t border-[color:var(--cp-border)] px-4 py-3">
        {naming === null ? (
          <button type="button" className={`${rowClass} -mx-2`} style={{ minHeight: rowHeight }} disabled={busy} onClick={() => setNaming(firstName.replace(/\.[^.]+$/, '') || firstName)} data-testid="aiws-handover-new-workspace">
            <Plus size={15} className="shrink-0" aria-hidden /> {t('aiworkspace.handover.workspace.new')}
          </button>
        ) : (
          <form className="flex items-center gap-2" onSubmit={(event) => { event.preventDefault(); if (naming.trim()) onCreate(naming.trim()) }}>
            <input autoFocus value={naming} onChange={(event) => setNaming(event.target.value)} aria-label={t('aiworkspace.handover.workspace.newTitle')} placeholder={t('aiworkspace.handover.workspace.newTitle')} className={inputClass} data-testid="aiws-handover-new-workspace-title" />
            <button type="submit" className={primaryClass} disabled={busy || !naming.trim()} data-testid="aiws-handover-create-import">{t('aiworkspace.handover.import')}</button>
          </form>
        )}
      </div>
    </>
  )
}

// ─── Step two: the canvas ───

type CanvasRow =
  | { type: 'folder'; entity: EntityEnvelope; depth: number; collapsed: boolean; trail: string | null }
  | { type: 'surface'; entity: EntityEnvelope; depth: number; trail: string | null }

function CanvasStep({ client, workspace, phone, busy, onBack, onCancel, onChoose }: {
  client: AiwsClient
  workspace: { id: string; title: string }
  phone: boolean
  busy: boolean
  onBack: () => void
  onCancel: () => void
  onChoose: (surface: HandoverChoice['surface']) => void
}) {
  const { t } = useAiwsText()
  const [load, setLoad] = useState<Load<CanvasTree>>({ state: 'loading' })
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set())
  const [selected, setSelected] = useState<string | null>(null)
  /** The folder a new canvas goes into: the one last opened here, else the chosen canvas's. */
  const [folder, setFolder] = useState<string>(SURFACES_ROOT)
  const [query, setQuery] = useState('')
  const [naming, setNaming] = useState<string | null>(null)
  const rowHeight = phone ? PHONE_ROW : DESK_ROW

  useEffect(() => {
    let live = true
    loadCanvasTree(client, workspace.id).then((tree) => {
      if (!live) return
      // the canvas last opened here, when it can take the files; else the first one that can
      const canvases = canvasesOf(tree)
      const active = tree.active ? tree.outline.get(tree.active) : undefined
      const initial = active && canAddTo(active) ? active : canvases.find(canAddTo)
      const shut = new Set(tree.collapsed)
      if (initial) for (const id of tree.outline.ancestors(initial.entity_id)) shut.delete(id)
      setCollapsed(shut)
      setSelected(initial?.entity_id ?? null)
      setFolder(initial?.parent_id && initial.parent_id !== SURFACES_ROOT && tree.outline.get(initial.parent_id) ? initial.parent_id : SURFACES_ROOT)
      if (canvases.length === 0) setNaming(t('aiworkspace.shell.new.canvas.defaultName', { n: 1 }))
      setLoad({ state: 'ready', data: tree })
    }, (error: unknown) => { if (live) setLoad({ state: 'failed', reason: describeError(error) }) })
    return () => { live = false }
  }, [client, workspace.id, t])

  const tree = load.state === 'ready' ? load.data : null
  const rows = useMemo<CanvasRow[]>(() => {
    if (!tree) return []
    if (query.trim()) {
      return searchEntries(tree, query, false).map((hit) => (hit.entity.kind === 'folder'
        ? { type: 'folder', entity: hit.entity, depth: 0, collapsed: false, trail: hit.trail || null }
        : { type: 'surface', entity: hit.entity, depth: 0, trail: hit.trail || null }))
    }
    return treeRows(tree, collapsed, false, true).map((r) => (r.kind === 'folder'
      ? { type: 'folder', entity: r.entity, depth: r.depth, collapsed: r.collapsed, trail: null }
      : { type: 'surface', entity: r.entity, depth: r.depth, trail: null }))
  }, [tree, collapsed, query])

  // the chosen canvas in view once the tree is drawn
  const listRef = useRef<HTMLDivElement>(null)
  const scrolled = useRef(false)
  useEffect(() => {
    if (scrolled.current || !tree || !selected) return
    scrolled.current = true
    listRef.current?.querySelector(`[data-entity="${CSS.escape(selected)}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [tree, selected, rows])

  const empty = tree ? canvasesOf(tree).length === 0 : false
  const folderLabel = (id: string) => (id === SURFACES_ROOT ? t('aiworkspace.surfaces.top') : (tree?.outline.node(id) ? entryLabel(tree.outline.node(id)!) : id))
  const createReason = tree && !canCreateIn(tree, folder) ? t('aiworkspace.handover.canvas.cannotCreate') : null
  const toggle = (id: string) => setCollapsed((current) => { const next = new Set(current); if (next.has(id)) next.delete(id); else next.add(id); return next })
  const openFolder = (entity: EntityEnvelope) => {
    if (!tree) return
    if (query.trim()) {
      // a folder found by the search: shown in its place in the tree
      setCollapsed((current) => { const next = new Set(current); for (const id of [entity.entity_id, ...tree.outline.ancestors(entity.entity_id)]) next.delete(id); return next })
      setQuery('')
    } else toggle(entity.entity_id)
    if (!isPathFolder(entity)) setFolder(entity.entity_id)
  }
  const pick = (entity: EntityEnvelope) => {
    if (!canAddTo(entity)) return
    setSelected(entity.entity_id)
    setNaming(null)
    if (tree) { const parent = entity.parent_id; setFolder(parent && parent !== SURFACES_ROOT && tree.outline.get(parent) ? parent : SURFACES_ROOT) }
  }
  const choose = () => {
    if (!tree) return
    if (naming !== null) {
      if (createReason || !naming.trim()) return
      onChoose({ create: { parentId: folder, title: naming.trim() } })
      return
    }
    const surface = selected ? tree.outline.get(selected) : undefined
    if (surface && canAddTo(surface)) onChoose({ id: surface.entity_id, title: entryLabel(surface) })
  }
  const ready = naming !== null ? !!naming.trim() && !createReason : !!selected

  let body: ReactNode
  if (load.state === 'loading') body = <Note testId="aiws-handover-loading">{t('aiworkspace.handover.canvas.loading')}</Note>
  else if (load.state === 'failed') body = <Note alert testId="aiws-handover-load-failed">{t('aiworkspace.handover.canvas.loadFailed', { reason: load.reason })}</Note>
  else if (empty) body = <Note testId="aiws-handover-no-canvas">{createReason ?? t('aiworkspace.handover.canvas.empty')}</Note>
  else if (rows.length === 0) body = <Note>{t('aiworkspace.handover.canvas.noMatch', { query: query.trim() })}</Note>
  else {
    body = rows.map((row) => {
      const e = row.entity
      const indent = 8 + row.depth * 16
      if (row.type === 'folder') {
        const locked = isPathFolder(e)
        return (
          <button key={`f:${e.entity_id}`} type="button" className={rowClass} style={{ minHeight: rowHeight, paddingLeft: indent }} onClick={() => openFolder(e)}
            aria-expanded={!row.collapsed} title={locked ? t('aiworkspace.pathnode.hint') : undefined} data-testid={`aiws-handover-folder-${e.entity_id}`} data-entity={e.entity_id}>
            {row.collapsed ? <ChevronRight size={14} className="shrink-0 text-[color:var(--cp-muted)]" aria-hidden /> : <ChevronDown size={14} className="shrink-0 text-[color:var(--cp-muted)]" aria-hidden />}
            {locked ? <FolderLock size={16} className="shrink-0 text-[color:var(--cp-muted)]" aria-hidden /> : row.collapsed ? <Folder size={16} className="shrink-0" aria-hidden /> : <FolderOpen size={16} className="shrink-0" aria-hidden />}
            <span className={`min-w-0 flex-1 truncate ${locked ? 'text-[color:var(--cp-muted)]' : ''}`}>{entryLabel(e)}</span>
            {row.trail ? <span className="shrink-0 truncate text-[11px] text-[color:var(--cp-muted)]">{row.trail}</span> : null}
          </button>
        )
      }
      const addable = canAddTo(e)
      const isSelected = selected === e.entity_id && naming === null
      return (
        <button key={`s:${e.entity_id}`} type="button" role="radio" aria-checked={isSelected} aria-disabled={!addable} className={`${rowClass} ${isSelected ? 'bg-[color:color-mix(in_srgb,var(--cp-accent)_14%,transparent)] hover:bg-[color:color-mix(in_srgb,var(--cp-accent)_18%,transparent)]' : ''} ${addable ? '' : 'cursor-not-allowed opacity-60 hover:bg-transparent'}`}
          style={{ minHeight: rowHeight, paddingLeft: indent + 20 }} onClick={() => pick(e)} onDoubleClick={() => { if (addable && !busy) onChoose({ id: e.entity_id, title: entryLabel(e) }) }}
          data-testid={`aiws-handover-canvas-${e.entity_id}`} data-entity={e.entity_id} data-addable={addable} data-selected={isSelected}>
          <span className="shrink-0"><SurfaceIcon surface={e} size={16} /></span>
          <span className="min-w-0 flex-1">
            <span className="block truncate">{entryLabel(e)}</span>
            {!addable ? <span className="block truncate text-[11px] text-[color:var(--cp-muted)]">{t('aiworkspace.handover.canvas.readOnly')}</span>
              : row.trail ? <span className="block truncate text-[11px] text-[color:var(--cp-muted)]">{row.trail}</span> : null}
          </span>
          {tree?.active === e.entity_id ? <span className="shrink-0 text-[11px] text-[color:var(--cp-muted)]">{t('aiworkspace.handover.canvas.lastOpened')}</span> : null}
        </button>
      )
    })
  }
  return (
    <>
      <div className="flex items-center gap-1 px-3 pb-2">
        <button type="button" onClick={onBack} disabled={busy} className="inline-flex h-8 shrink-0 items-center gap-0.5 rounded-[8px] px-1.5 text-[12px] text-[color:var(--cp-accent)] hover:bg-[color:var(--cp-surface-2)] disabled:opacity-50" data-testid="aiws-handover-back">
          <ChevronLeft size={15} aria-hidden /> {t('aiworkspace.handover.canvas.back')}
        </button>
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium" data-testid="aiws-handover-workspace-title">{workspace.title}</span>
      </div>
      {!empty ? <SearchBox value={query} onChange={setQuery} label={t('aiworkspace.handover.canvas.search')} testId="aiws-handover-canvas-search" /> : null}
      <div ref={listRef} role="radiogroup" aria-label={t('aiworkspace.handover.canvas.heading', { workspace: workspace.title })} className="min-h-[120px] flex-1 overflow-y-auto px-2" data-testid="aiws-handover-canvases">{body}</div>
      <div className="flex flex-col gap-2 border-t border-[color:var(--cp-border)] px-4 py-3">
        {tree && naming === null && !empty ? (
          <button type="button" className={`${rowClass} -mx-2`} style={{ minHeight: rowHeight }} disabled={busy} onClick={() => setNaming(t('aiworkspace.shell.new.canvas.defaultName', { n: canvasesOf(tree).length + 1 }))} data-testid="aiws-handover-new-canvas">
            <Plus size={15} className="shrink-0" aria-hidden />
            <span className="min-w-0 truncate">{folder === SURFACES_ROOT ? t('aiworkspace.handover.canvas.new') : t('aiworkspace.handover.canvas.newIn', { folder: folderLabel(folder) })}</span>
          </button>
        ) : null}
        {tree && naming !== null ? (
          <div className="flex flex-col gap-1">
            {!empty ? <span className="text-[11px] text-[color:var(--cp-muted)]">{folder === SURFACES_ROOT ? t('aiworkspace.handover.canvas.newTop') : t('aiworkspace.handover.canvas.newIn', { folder: folderLabel(folder) })}</span> : null}
            <span className="flex items-center gap-1">
              <input autoFocus value={naming} onChange={(event) => setNaming(event.target.value)} onKeyDown={(event) => { if (event.key === 'Enter') { event.preventDefault(); choose() } }}
                aria-label={t('aiworkspace.handover.canvas.newTitle')} placeholder={t('aiworkspace.handover.canvas.newTitle')} className={inputClass} disabled={!!createReason} data-testid="aiws-handover-new-canvas-title" />
              {!empty ? (
                <button type="button" onClick={() => setNaming(null)} disabled={busy} aria-label={t('aiworkspace.handover.canvas.noNew')} title={t('aiworkspace.handover.canvas.noNew')} className="shrink-0 rounded-full p-1.5 hover:bg-[color:var(--cp-surface-2)]" data-testid="aiws-handover-new-canvas-cancel">
                  <X size={14} />
                </button>
              ) : null}
            </span>
            {createReason && !empty ? <span className="text-[11px] text-[color:var(--cp-danger,#c62828)]" role="alert">{createReason}</span> : null}
          </div>
        ) : null}
        <div className="flex items-center justify-end gap-2">
          <button type="button" className={secondaryClass} disabled={busy} onClick={onCancel} data-testid="aiws-handover-cancel">{t('aiworkspace.handover.cancel')}</button>
          <button type="button" className={primaryClass} disabled={busy || !ready} onClick={choose} data-testid="aiws-handover-import">{t('aiworkspace.handover.import')}</button>
        </div>
      </div>
    </>
  )
}
