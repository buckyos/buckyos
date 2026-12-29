/* The home (UI framework PRD §9): workspace and public class cards
 * with search, filter settings, New (the same dialog as inside a workspace) and Import (a package
 * chosen in the system file picker, Zone first). A click on a card opens it; everything else about a workspace is in
 * its card's ⋯ menu. A phone gets two columns of cards and New / Import as floating buttons (§9.4); its title,
 * search, the categories (the second row) and "filters" / "refresh" (the "more" menu) are in the system's title row
 * (mobile-app-frame TODO T4.2), the filters in a bottom panel.
 *
 * The cards carry what `ws.list` gives (K6: owner, last modification, public, live classes) and `session.list_open`
 * lists every public class I may open (K7). "Recent" is the service's record of what I opened, on any device (with
 * what this window opened a moment ago). The category and the filters are my preference across Workspaces and devices
 * (home/prefs.ts). A card's cover is the picture the workspace's managers chose (Q37: its ⋯ menu sets it, ui/cover/),
 * loaded lazily; without one the card draws a placeholder. */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Import, Plus, RefreshCw } from 'lucide-react'
import type { HeaderEvent } from 'buckyos/app-frame'
import { useAppScrollContainer, useMobileHeader, useWindowMenu } from '../../../desktop/windows/MobileNavContext'
import { standaloneFrame } from '../../standalone/frame'
import { WORKSPACES_CHANGED, unwrap, type AiwsClient } from '../api/client'
import { describeError } from '../api/session'
import type { WorkspaceListItem } from '../api/types'
import { workspaceLinkForLocale, workspaceOriginOn, workspacePageUrl } from '../links'
import { OfflineUnavailable, offlineUnavailableReason, preparedIndex, prepareOffline } from '../offline/holder'
import { SessionCard } from '../session/MySessions'
import type { OpenSession } from '../session/types'
import { useLoad } from '../state/hooks'
import { forgetOpened, noteOpened, readRecentList, type RecentEntry } from '../state/recent'
import { useAiwsText } from '../useAiwsText'
import { currentZoneHost } from '../../../presentation/zone'
import { isWorkspaceId, normalizeZoneHost } from '@buckyos/desktop-shared/workspaceApps'
import { shortcutAccess, workspaceShortcut } from './desktopShortcut'
import { writeCoverFromHome } from './cover/cover'
import { CoverDialog } from './cover/CoverDialog'
import { loadHomeSessions, openSession, openWorkspaceInNewTab } from './home/actions'
import { NewWorkspaceCard, PreparedCard, WorkspaceCard } from './home/cards'
import { FilterButton, FilterSheet } from './home/Filters'
import { DeleteDialog, DetailsDialog } from './home/HomeDialogs'
import { filterSessions, filterWorkspaces, isMine, recentItems, sortSessions, sortWorkspaces, workspaceRecentId, type WorkspaceFacts } from './home/model'
import { clearedFilters, filtersActive, HOME_CATEGORIES, useHomePrefs, type HomeCategory, type HomePrefs } from './home/prefs'
import { ExportDialog, ImportDialog, NewDialog, PACKAGE_ACCEPT, type NewTab } from './shell/dialogs'
import { useFilePicker } from './shell/filePicker'
import { usePhone } from './shell/shellContext'
import './home/home.css'

/** `restricted`: a Limited account or an External DID — it lists what was shared with it and creates, imports or
 * clones nothing (the service refuses those; hybrid SSO PRE-03). */
interface Props { client: AiwsClient; onOpen: (workspaceId: string, conversation?: boolean) => void; opening: string | null; restricted?: boolean }

type CardAction = 'clone' | 'delete' | 'prepare'
const ACTION_FAILED: Record<'clone' | 'delete', string> = { clone: 'aiworkspace.core.list.cloneFailed', delete: 'aiworkspace.core.list.deleteFailed' }
const CATEGORY_KEY: Record<HomeCategory, string> = {
  recent: 'aiworkspace.home.tab.recent', all: 'aiworkspace.home.tab.all', mine: 'aiworkspace.home.tab.mine',
  shared: 'aiworkspace.home.filter.owner.shared', sessions: 'aiworkspace.home.tab.sessions',
}
const includesJoined = (category: HomeCategory | null) => category === 'all' || category === 'recent' || category === 'shared'

type Message = { kind: 'info' | 'error'; text: string; openClone?: string }

export function WorkspaceList({ client, onOpen, opening, restricted = false }: Props) {
  const { t, compare } = useAiwsText()
  const phone = usePhone()
  const transport = client.transport
  /** Bumped by the refresh button: everything reloads. */
  const [version, setVersion] = useState(0)
  const load = useCallback(async () => {
    const { workspaces, avatars } = unwrap(await client.wsList(phone))
    return workspaces.filter((ws) => isWorkspaceId(ws.workspace_id) && ws.zone_host == null).map((ws) => ws.owner_principal && avatars ? { ...ws, owner_avatar: avatars[ws.owner_principal] } : ws)
  }, [client, phone])
  const list = useLoad<WorkspaceListItem[]>(load, version)
  const loadJoined = useCallback(async () => unwrap(await client.wsListJoined()), [client])
  const joined = useLoad(loadJoined, version)
  const workspaces = useMemo(() => [...(list.data ?? []), ...(joined.error ? [] : joined.data?.joined ?? []).flatMap((ws) => {
    const zone = normalizeZoneHost(ws.zone_host ?? '')
    return zone && zone !== currentZoneHost() && isWorkspaceId(ws.workspace_id) ? [{ ...ws, zone_host: zone }] : []
  })], [list.data, joined.data, joined.error])
  const shortcuts = useLoad(useCallback(() => shortcutAccess(transport), [transport]), version)
  const loadSessions = useCallback(() => loadHomeSessions(transport), [transport])
  const sessions = useLoad<OpenSession[]>(loadSessions, version)
  const loadRecent = useCallback(() => readRecentList(transport), [transport])
  const recent = useLoad<RecentEntry[]>(loadRecent, version)
  const loadMe = useCallback(() => transport.principal(), [transport])
  const me = useLoad<string | null>(loadMe, version)
  const home = useHomePrefs(transport)
  const prefs = home.prefs
  const setPrefs = (next: HomePrefs) => home.set(next)
  const choose = (category: HomeCategory) => {
    if (includesJoined(category)) {
      list.reload()
      joined.reload()
    }
    home.set({ ...prefs, category, workspaces: { ...prefs.workspaces, owner: 'all' } })
  }
  const [query, setQuery] = useState('')
  const [sheet, setSheet] = useState(false)
  const [busy, setBusy] = useState<CardAction | null>(null)
  const [busyText, setBusyText] = useState('')
  const [message, setMessage] = useState<Message | null>(null)
  const [creating, setCreating] = useState<NewTab | null>(null)
  const [importing, setImporting] = useState<File | null>(null)
  const [exporting, setExporting] = useState<WorkspaceListItem | null>(null)
  const [details, setDetails] = useState<WorkspaceListItem | null>(null)
  const [deleting, setDeleting] = useState<WorkspaceListItem | null>(null)
  const [covering, setCovering] = useState<WorkspaceListItem | null>(null)
  /** The offline index is this browser's: read again after a card prepared a workspace. */
  const [preparedTick, setPreparedTick] = useState(0)
  const pickFile = useFilePicker((text) => setMessage({ kind: 'error', text }))

  const offline = list.error !== null && !list.data
  const listState = list.loading ? 'loading' : offline ? 'offline' : 'ready'
  const prepared = useMemo(() => { void preparedTick; return preparedIndex() }, [preparedTick])
  const facts = useMemo<WorkspaceFacts>(() => ({ me: me.data ?? null, prepared: new Set(Object.keys(prepared)) }), [me.data, prepared])
  const recentList = useMemo(() => recentItems(workspaces, sessions.data, recent.data ?? []), [recent.data, workspaces, sessions.data])
  const settled = !list.loading && !recent.loading && !sessions.loading && !me.loading && home.ready
  const category: HomeCategory | null = settled ? prefs.category ?? (!phone && recentList.length > 0 ? 'recent' : 'all') : null
  const loadingJoined = includesJoined(category) && joined.loading
  const joinedUnavailable = includesJoined(category) && (joined.error || !!joined.data?.unavailable_zones)
  const workspaceTab = category === 'all' || category === 'mine' || category === 'shared'
  const visibleWorkspaces = category === 'mine' || category === 'shared'
    ? workspaces.filter((ws) => isMine(ws, facts.me) === (category === 'mine')) : workspaces

  const openWorkspace = (workspaceId: string, conversation?: boolean) => {
    void noteOpened(transport, 'workspace', workspaceId).catch(() => undefined).then(() => { recent.reload(); onOpen(workspaceId, conversation) })
  }
  const openClass = (session: OpenSession) => {
    if (openSession(session)) void noteOpened(transport, 'session', session.session_id).then(() => recent.reload())
  }
  const refresh = useCallback(() => setVersion((n) => n + 1), [])
  useEffect(() => {
    let pending = 0
    const resume = () => {
      if (document.hidden || pending) return
      pending = requestAnimationFrame(() => { pending = 0; refresh() })
    }
    const restored = (event: PageTransitionEvent) => { if (event.persisted) resume() }
    const off = standaloneFrame.onFocus(resume)
    document.addEventListener('visibilitychange', resume)
    window.addEventListener('focus', resume)
    window.addEventListener('pageshow', restored)
    window.addEventListener(WORKSPACES_CHANGED, resume)
    return () => {
      off()
      cancelAnimationFrame(pending)
      document.removeEventListener('visibilitychange', resume)
      window.removeEventListener('focus', resume)
      window.removeEventListener('pageshow', restored)
      window.removeEventListener(WORKSPACES_CHANGED, resume)
    }
  }, [refresh])

  const act = async (action: CardAction, text: string, work: () => Promise<string | Message | void>, failed: (error: unknown) => string) => {
    setBusy(action)
    setBusyText(text)
    setMessage(null)
    try {
      const done = await work()
      if (done) setMessage(typeof done === 'string' ? { kind: 'info', text: done } : done)
    } catch (error) {
      setMessage({ kind: 'error', text: failed(error) })
    } finally {
      setBusy(null)
    }
  }
  const failedAs = (action: 'clone' | 'delete') => (error: unknown) => t(ACTION_FAILED[action], { error: describeError(error) })

  const cardActions = (workspace: WorkspaceListItem) => {
    const ws = { workspace_id: workspace.workspace_id }
    const shortcut = workspaceShortcut(workspace.workspace_id, workspace.zone_host, shortcuts.error ? null : shortcuts.data ?? null)
    return {
      desktop: shortcut && {
        label: shortcut.label, reason: shortcut.reason,
        run: () => shortcut.run(workspace.title, (kind, text) => { setMessage({ kind, text }); shortcuts.reload() }),
      },
      openTab: () => {
        openWorkspaceInNewTab(client, workspace.workspace_id, t('aiworkspace.home.noPage'))
          .then(() => noteOpened(transport, 'workspace', workspace.workspace_id)).then(recent.reload)
          .catch((error: unknown) => setMessage({ kind: 'error', text: t('aiworkspace.home.openTabFailed', { error: describeError(error) }) }))
      },
      clone: () => { void act('clone', t('aiworkspace.core.list.cloning'), async () => {
        const id = unwrap(await client.wsClone(ws)).workspace_id
        return { kind: 'info', text: t('aiworkspace.core.list.cloned', { id }), openClone: id }
      }, failedAs('clone')) },
      exportPackage: () => setExporting(workspace),
      prepare: () => {
        void act('prepare', t('aiworkspace.home.preparing', { name: workspace.title }), async () => {
          const report = await prepareOffline(client, workspace.workspace_id)
          setPreparedTick((n) => n + 1)
          return t('aiworkspace.home.prepared', { name: workspace.title, count: report.assets.stored.length })
        }, (error) => (error instanceof OfflineUnavailable ? t('aiworkspace.core.app.offlineUnavailable', { reason: error.message }) : t('aiworkspace.core.app.prepareFailed', { error: describeError(error) })))
      },
      details: () => setDetails(workspace),
      cover: () => setCovering(workspace),
      remove: () => setDeleting(workspace),
    }
  }
  const confirmDelete = (workspace: WorkspaceListItem) => {
    void act('delete', t('aiworkspace.core.list.deleting'), async () => {
      unwrap(await client.wsDelete({ workspace_id: workspace.workspace_id }))
      await forgetOpened(transport, 'workspace', workspace.workspace_id)
      recent.reload()
      setDeleting(null)
      return t('aiworkspace.home.deleted', { name: workspace.title })
    }, failedAs('delete'))
  }
  const startImport = () => { void pickFile.file(PACKAGE_ACCEPT).then((file) => { if (file) setImporting(file) }) }
  const offlineReason = useMemo(() => offlineUnavailableReason(), [])

  const workspaceCard = (workspace: WorkspaceListItem, openedAt?: string) => {
    const { zone_host: zone, workspace_id: id } = workspace
    const open = () => {
      if (!zone) return openWorkspace(id)
      const url = workspacePageUrl(workspaceOriginOn(zone, id), workspace.title)
      if (!url) return
      window.open(workspaceLinkForLocale(url, document.documentElement.lang || 'en'), '_blank', 'noopener,noreferrer')
      void noteOpened(transport, 'workspace', workspaceRecentId(workspace)).then(recent.reload).catch(() => undefined)
    }
    return (
      <WorkspaceCard key={`ws:${workspaceRecentId(workspace)}`} workspace={workspace} transport={transport} me={facts.me} phone={phone} openedAt={openedAt} prepared={!zone && facts.prepared.has(id)}
        opening={!zone && opening === id} busy={busy !== null} restricted={restricted} offlineReason={offlineReason}
        onOpen={open} actions={cardActions(workspace)} />
    )
  }
  const sessionCard = (session: OpenSession) => <SessionCard key={`s:${session.session_id}`} session={session} transport={transport} onOpen={openClass} />

  // what the category shows, filtered by the search and the settings
  const filtered = !category ? [] : workspaceTab
    ? sortWorkspaces(filterWorkspaces(visibleWorkspaces, prefs, query, facts), prefs, compare).map((ws) => workspaceCard(ws))
    : category === 'sessions'
      ? filterSessions(sortSessions(sessions.data ?? []), prefs, query).map(sessionCard)
      : recentList.flatMap((item) => item.kind === 'workspace'
        ? filterWorkspaces([item.workspace], prefs, query, facts).map((ws) => workspaceCard(ws, item.at))
        : filterSessions([item.session], prefs, query).map(sessionCard))
  const unfiltered = !category ? 0 : workspaceTab ? visibleWorkspaces.length : category === 'sessions' ? (sessions.data?.length ?? 0) : recentList.length
  const narrowed = query.trim() !== '' || (category !== null && filtersActive(category, prefs))

  // the phone's title row: the title, search, the categories as its second row, filters and refresh in its "more" menu
  useMobileHeader(phone ? {
    title: t('aiworkspace.core.list.title'),
    search: { placeholder: t('aiworkspace.home.searchPlaceholder'), value: query },
    second_row: offline ? null : { kind: 'tabs', items: HOME_CATEGORIES.map((c) => ({ id: c, label: t(CATEGORY_KEY[c]), active: category === c })) },
  } : null, (event: HeaderEvent) => {
    if (event.kind === 'search') setQuery(event.value ?? '')
    else if (event.kind === 'item' && HOME_CATEGORIES.includes(event.id as HomeCategory)) choose(event.id as HomeCategory)
  })
  useWindowMenu(phone ? [
    ...(category ? [{ id: 'filter', label: t('aiworkspace.home.filter'), icon: 'filter', active: filtersActive(category, prefs) }] : []),
    { id: 'refresh', label: t('aiworkspace.common.refresh'), icon: 'refresh' },
  ] : [], (id) => {
    if (id === 'filter') setSheet(true)
    else if (id === 'refresh') refresh()
  })
  const scroller = useRef<HTMLDivElement>(null)
  useAppScrollContainer(scroller)

  const tabs = (
    <div className="aiws-home-tabs" role="tablist" aria-label={t('aiworkspace.home.categories')} data-testid="aiws-home-tabs">
      {HOME_CATEGORIES.map((c) => (
        <button key={c} type="button" role="tab" aria-selected={category === c} data-testid={`aiws-home-tab-${c}`} onClick={() => choose(c)}>{t(CATEGORY_KEY[c])}</button>
      ))}
    </div>
  )
  return (
    <div className={`aiws-list aiws-home${phone ? ' is-phone' : ''}`} data-testid="aiws-list" data-state={listState} data-category={category ?? undefined}>
      {!phone && (
        <header className="aiws-topbar aiws-home-top">
          <b className="aiws-title">{t('aiworkspace.core.list.title')}</b>
          <span className="aiws-muted" data-testid="aiws-transport">{transport.mode === 'dev-override' ? t('aiworkspace.core.list.transportDev', { principal: transport.principalHint ?? '' }) : t('aiworkspace.core.list.transportZone')}</span>
          <span className="aiws-grow" />
          <input type="search" className="aiws-home-search" data-testid="aiws-home-search" aria-label={t('aiworkspace.home.search')} placeholder={t('aiworkspace.home.searchPlaceholder')}
            value={query} enterKeyHint="search" onChange={(event) => setQuery(event.target.value)} />
          {category && <FilterButton category={category} prefs={prefs} tags={visibleWorkspaces.flatMap(ws => ws.tags ?? [])} onChange={setPrefs} />}
          <button type="button" className="aiws-home-icon" aria-label={t('aiworkspace.common.refresh')} title={t('aiworkspace.common.refresh')} data-testid="aiws-home-refresh" onClick={refresh}><RefreshCw size={16} /></button>
          {!restricted && <button type="button" data-testid="aiws-home-import" onClick={startImport}><Import size={16} /> {t('aiworkspace.home.import')}</button>}
          {!restricted && <button type="button" className="is-primary" data-testid="aiws-new" onClick={() => setCreating('template')}><Plus size={16} /> {t('aiworkspace.core.list.new')}</button>}
        </header>
      )}
      {!offline && !phone && tabs}
      <div ref={scroller} className="aiws-home-scroll" inert={phone && creating !== null}>
        {message && <div className={message.kind === 'error' ? 'aiws-error' : 'aiws-warning'} role={message.kind === 'error' ? 'alert' : 'status'} data-testid="aiws-list-message">{message.text}
          {message.openClone && <button type="button" className="aiws-link" onClick={() => openWorkspace(message.openClone!)}>{t('aiworkspace.shell.menu.openClone')}</button>}
        </div>}
        {busy && <div className="aiws-muted" role="status" data-testid="aiws-list-busy">{busyText}</div>}
        {list.error && <div className="aiws-error" role="alert" data-testid="aiws-list-error">{t('aiworkspace.core.list.loadFailed', { error: list.error })}</div>}
        {offline ? <PreparedList onOpen={onOpen} opening={opening} principal={transport.principalHint} />
          : !category ? <div className="aiws-muted aiws-home-empty" role="status" data-testid="aiws-home-loading">{t('aiworkspace.home.loading')}</div>
            : (
              <>
                {category === 'sessions' && sessions.error && <div className="aiws-error" role="alert" data-testid="aiws-home-sessions-error">{t('aiworkspace.session.mine.loadFailed', { error: sessions.error })}</div>}
                <div className="aiws-home-grid" data-testid={`aiws-home-grid-${category}`}>
                  {workspaceTab && category !== 'shared' && !restricted && !narrowed && (!phone || (!loadingJoined && visibleWorkspaces.length === 0)) &&
                    <NewWorkspaceCard onNew={() => setCreating('workspace')} onTemplate={() => setCreating('template')} />}
                  {filtered}
                </div>
                {joinedUnavailable &&
                  <div className="aiws-warning" role="status">{t('aiworkspace.home.zonesUnavailable')} <button type="button" className="aiws-link" onClick={joined.reload}>{t('aiworkspace.common.refresh')}</button></div>}
                {loadingJoined ? <div className="aiws-muted aiws-home-empty" role="status">{t('aiworkspace.home.loading')}</div>
                  : filtered.length === 0 && !(category === 'sessions' && sessions.error) && !(category === 'shared' && joinedUnavailable) && (narrowed && unfiltered > 0
                  ? <div className="aiws-muted aiws-home-empty" data-testid="aiws-home-no-match">{t('aiworkspace.home.noMatch')} <button type="button" className="aiws-link" data-testid="aiws-home-clear" onClick={() => { setQuery(''); setPrefs(clearedFilters(prefs)) }}>{t('aiworkspace.home.clearFilters')}</button></div>
                  : <div className="aiws-muted aiws-home-empty" data-testid="aiws-home-empty">{t(category === 'shared' ? 'aiworkspace.home.shared.empty' : workspaceTab ? 'aiworkspace.core.list.empty' : category === 'sessions' ? 'aiworkspace.home.sessions.empty' : 'aiworkspace.home.recent.empty')}</div>)}
              </>
            )}
      </div>
      {phone && !restricted && (
        <div className="aiws-home-fabs" inert={creating !== null}>
          <button type="button" className="aiws-home-fab" data-testid="aiws-home-import" aria-label={t('aiworkspace.home.import')} title={t('aiworkspace.home.import')} onClick={startImport}><Import size={22} /></button>
          <button type="button" className="aiws-home-fab is-primary" data-testid="aiws-new" aria-label={t('aiworkspace.core.list.new')} title={t('aiworkspace.core.list.new')} onClick={() => setCreating('template')}><Plus size={24} /></button>
        </div>
      )}
      {sheet && category && <FilterSheet category={category} prefs={prefs} tags={visibleWorkspaces.flatMap(ws => ws.tags ?? [])} onChange={setPrefs} onClose={() => setSheet(false)} />}
      {creating && <NewDialog client={client} store={null} initialTab={creating} onClose={() => setCreating(null)} onOpenWorkspace={openWorkspace} />}
      {importing && <ImportDialog client={client} file={importing} stayLabel={t('aiworkspace.common.close')} onClose={() => setImporting(null)} onOpenWorkspace={openWorkspace}
        onDone={(text) => setMessage({ kind: 'info', text })} />}
      {exporting && <ExportDialog client={client} workspace={exporting} onClose={() => setExporting(null)} />}
      {details && <DetailsDialog workspace={details} me={facts.me} prepared={prepared[details.workspace_id]} onClose={() => setDetails(null)} />}
      {deleting && <DeleteDialog workspace={deleting} busy={busy !== null} onConfirm={() => confirmDelete(deleting)} onClose={() => setDeleting(null)} />}
      {covering && (
        <CoverDialog target={{ workspaceId: covering.workspace_id, title: covering.title, current: covering.cover ?? null, transport, reason: null, write: (file) => writeCoverFromHome(client, covering, file) }}
          onClose={() => setCovering(null)}
          onDone={(removed) => setMessage({ kind: 'info', text: t(removed ? 'aiworkspace.cover.removed' : 'aiworkspace.cover.saved', { name: covering.title }) })} />
      )}
    </div>
  )
}

/** The backend cannot be reached: the Workspaces prepared for offline on this device can still be opened, as cards. */
function PreparedList({ onOpen, opening, principal }: { onOpen: (workspaceId: string) => void; opening: string | null; principal: string | null }) {
  const { t } = useAiwsText()
  const prepared = Object.values(preparedIndex()).filter((hint) => hint.principal === principal)
  return (
    <div className="aiws-home-prepared" data-testid="aiws-prepared-list">
      <div className="aiws-warning" role="status">
        {t(prepared.length > 0 ? 'aiworkspace.core.list.preparedHint' : 'aiworkspace.core.list.noneOffline')}
      </div>
      <div className="aiws-home-grid">
        {prepared.map((hint) => <PreparedCard key={hint.workspace_id} hint={hint} opening={opening === hint.workspace_id} onOpen={() => onOpen(hint.workspace_id)} />)}
      </div>
    </div>
  )
}
