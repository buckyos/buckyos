/* The status bubble at the bottom right of the work area (UI 框架 PRD §4.5; UI improvement §10): the connection dot,
 * pending changes or activity, and the online count (K2, while the service answers). The count opens the online
 * members. Clicking the dot or status text opens the status panel
 * in place, above it — at most half the work area, scrolling: "需要处理" (the edits that need a decision, are unsaved or
 * only saved on this device, with their actions; absent when there are none), "连接与离线" (folded by default), "运行中"
 * (the wish runs of this window with their latest lines, ui/framework/RunningRuns.tsx; absent when there are none) and
 * "最近工作日志" (K3, ui/framework/WorkLog.tsx). A new "needs attention" opens the panel; open or closed is the person's
 * preference across Workspaces (`status.expanded`). The status bar is never hidden (Q28): no layer of the toolbar
 * configuration hides it, App mode included (§4.6). Alerts are not part of it: stopped sync, storage failures,
 * read-only direct mode and the show lock stay stacked above the status bar with their recovery actions, never folded,
 * hidden or configured away. */

import { useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode, type Ref } from 'react'
import { ChevronDown } from 'lucide-react'
import { EDIT_STATE_LABEL } from '../../state/edits'
import { unwrap } from '../../api/client'
import { describeError } from '../../api/session'
import { useAppCache, useEdits, useSessionStatus, useShowLock, useStore, useWorkspaceUi } from '../../state/hooks'
import { useRunLog } from '../../state/runLog'
import { useAiwsText } from '../../useAiwsText'
import '../framework/framework.css'
import { OnlineCount } from '../framework/members'
import { useStatusExpanded } from '../framework/personal'
import { useActiveUploads } from '../framework/activity'
import { RunningSection } from '../framework/RunningRuns'
import { WorkLogSection } from '../framework/WorkLog'
import { JarvisButton } from '../jarvis/JarvisPanel'
import { EditsPanel } from './panels'
import { useShell } from './shellContext'

function useSaveCounts() {
  const edits = useEdits()
  const counts = { unsaved: 0, saved_locally: 0, committed: 0, needs_attention: 0 }
  for (const entry of edits.values()) counts[entry.state] += 1
  return counts
}

function useConnection() {
  const store = useStore()
  const { t } = useAiwsText()
  const status = useSessionStatus()
  const sessionMode = store.session.mode()
  const modeWarning = sessionMode.kind === 'direct' && sessionMode.reason !== 'not_prepared' ? sessionMode.reason : null
  const readOnlyDirect = modeWarning !== null && status.kind === 'offline'
  const cause = status.kind === 'offline' && status.zoneUnreachable ? t('aiworkspace.shell.conn.zoneUnreachable') : t('aiworkspace.shell.conn.serverUnreachable')
  const text = status.kind === 'live' ? t('aiworkspace.shell.conn.live')
    : status.kind === 'connecting' ? t('aiworkspace.shell.conn.connecting')
      : status.kind === 'stopped' ? t('aiworkspace.shell.conn.stopped')
        : sessionMode.kind === 'replica' ? t('aiworkspace.shell.conn.offlineReplica', { cause })
          : readOnlyDirect ? t('aiworkspace.shell.conn.offlineReadOnly', { cause }) : t('aiworkspace.shell.conn.offlineRetrying', { cause })
  return { status, sessionMode, modeWarning, readOnlyDirect, text }
}

function useUserSync() {
  const { userState } = useStore()
  return useSyncExternalStore(userState.subscribe, () => userState.syncState)
}

function StatusSummary({ ref, open, onToggle }: { ref: Ref<HTMLButtonElement>; open: boolean; onToggle: () => void }) {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  const counts = useSaveCounts()
  const { status, sessionMode, modeWarning, readOnlyDirect, text } = useConnection()
  const pendingCount = store.session.offline?.pending().length ?? 0
  const userSync = useUserSync()
  const uploads = useActiveUploads()
  const runs = useRunLog()
  const single = runs.length === 1 ? runs[0] : undefined

  function summary(): {
    tone: 'success' | 'warning' | 'danger' | 'accent'
    label: string
    detail?: string
    source?: 'save' | 'sync' | 'mode' | 'busy' | 'uploads' | 'runs'
  } {
    if (status.kind === 'stopped') return { tone: 'danger', label: t('aiworkspace.shell.status.stopped'), detail: text }
    if (counts.needs_attention) return { tone: 'danger', label: t('aiworkspace.shell.status.attention'), detail: EDIT_STATE_LABEL.needs_attention, source: 'save' }
    if (status.kind === 'offline') return { tone: 'danger', label: t(readOnlyDirect ? 'aiworkspace.home.role.read' : 'aiworkspace.shell.status.offline'), detail: text }
    if (counts.unsaved) return { tone: 'warning', label: EDIT_STATE_LABEL.unsaved, source: 'save' }
    if (status.kind === 'connecting') return { tone: 'warning', label: text }
    if (counts.saved_locally) return { tone: 'warning', label: t('aiworkspace.shell.status.userSync'), detail: EDIT_STATE_LABEL.saved_locally, source: 'save' }
    if (userSync === 'offline') return { tone: 'warning', label: t('aiworkspace.shell.status.userSync'), detail: t('aiworkspace.shell.status.userSyncTitle'), source: 'sync' }
    if (shell.offlineBusy) return { tone: 'accent', label: t('aiworkspace.runlog.doing.working'), detail: shell.offlineBusy, source: 'busy' }
    if (modeWarning) {
      const reason = t(modeWarning === 'not_holder' ? 'aiworkspace.shell.status.notHolder' : 'aiworkspace.shell.status.offlineUnavailable')
      return { tone: 'warning', label: t('aiworkspace.shell.status.onlineOnly'), detail: reason, source: 'mode' }
    }
    if (uploads) return { tone: 'accent', label: t('aiworkspace.worklog.upload.sending'), detail: t('aiworkspace.worklog.status.uploads', { count: uploads }), source: 'uploads' }
    if (runs.length) return { tone: 'accent', label: t('aiworkspace.runlog.title'), detail: t('aiworkspace.worklog.status.running', { count: runs.length }), source: 'runs' }
    return { tone: 'success', label: '', detail: text }
  }

  const { tone, label, detail = label, source } = summary()
  return (
    <button ref={ref} type="button" className="aiws-status" data-tone={tone} aria-expanded={open} aria-controls="aiws-status-panel" aria-label={t('aiworkspace.shell.status.label')}
      aria-description={detail} title={t(open ? 'aiworkspace.framework.status.collapse' : 'aiworkspace.framework.status.expand')} data-testid="aiws-status" onClick={onToggle}>
      <span className="aiws-conn" data-testid="aiws-conn" data-status={status.kind} data-zone-unreachable={status.kind === 'offline' ? String(status.zoneUnreachable) : undefined} title={detail}>
        <span className="aiws-dot" aria-hidden="true" />{!source && label && <span>{label}</span>}
      </span>
      <span data-testid="aiws-mode" data-mode={sessionMode.kind} data-reason={sessionMode.kind === 'direct' ? sessionMode.reason : undefined}
        title={sessionMode.kind === 'direct' ? sessionMode.detail : undefined}>{source === 'mode' && label}</span>
      <span data-testid="aiws-save-summary" data-unsaved={counts.unsaved} data-local={counts.saved_locally} data-attention={counts.needs_attention} data-pending={pendingCount}
        title={detail}>{source === 'save' && label}</span>
      {source === 'sync' && <span data-testid="aiws-userstate-sync" data-sync={userSync} title={detail}>{label}</span>}
      {source === 'busy' && <span data-testid="aiws-offline-busy" title={detail}>{label}</span>}
      {source === 'uploads' && <span data-testid="aiws-status-uploads" data-count={uploads} title={detail}>{label}</span>}
      {source === 'runs' && <span data-testid={single ? 'aiws-status-run' : 'aiws-status-running'} data-count={runs.length} data-run-id={single?.run.run_id}
        data-wish={single?.run.wish_id} data-stage={single?.run.stage} data-phase={single?.phase} title={detail}>{label}</span>}
    </button>
  )
}

/** The status bar: placed by the view that owns the work area (canvas, data source), clear of the side drawer. `info`:
 * the data mode's bar across the bottom (§5.5) — the current object on its left half, this status on the right, the
 * panel and the alerts above it. */
export function StatusDock({ info, document = false }: {
  info?: ReactNode
  /** The one of an opened document: the page underneath has none meanwhile. */
  document?: boolean
} = {}) {
  const [open, setOpen] = useStatusExpanded()
  const covered = Boolean(useWorkspaceUi().openedDocument) !== document
  const statusButton = useRef<HTMLButtonElement>(null)
  const isBar = info !== undefined
  const collapse = () => {
    setOpen(false)
    statusButton.current?.focus({ preventScroll: true })
  }
  if (covered) return null
  const details = <><ShellAlerts />{open && <StatusPanel onCollapse={collapse} />}</>
  return (
    <div className={`aiws-status-dock${isBar ? ' is-bar' : ''}`} data-testid="aiws-status-dock">
      {isBar ? <div className="aiws-status-stack">{details}</div> : details}
      <div className={`aiws-status-row${isBar ? ' is-bar' : ''}`} data-testid="aiws-status-row">
        {isBar && <div className="aiws-status-info">{info}</div>}
        <JarvisButton />
        <div className="aiws-panel aiws-status-bubble">
          <StatusSummary ref={statusButton} open={open} onToggle={() => setOpen(!open)} />
          <OnlineCount statusExpanded={open} onCollapseStatus={() => setOpen(false)} />
        </div>
      </div>
    </div>
  )
}

/** The status panel (§4.5): what needs attention, the connection and offline details (folded by default), the runs
 * under way, the work log. */
function StatusPanel({ onCollapse }: { onCollapse: () => void }) {
  const { t } = useAiwsText()
  const counts = useSaveCounts()
  const ref = useRef<HTMLDivElement>(null)
  // at most half the work area's height (the dock itself has no definite height to take a percentage of)
  useLayoutEffect(() => {
    const el = ref.current
    const area = el?.closest<HTMLElement>('.aiws-canvas-main, .aiws-sources-work, .aiws-canvas-body, .aiws-doc-view')
    if (!el || !area) return
    const fit = () => { el.style.maxHeight = `${Math.max(120, Math.floor(area.clientHeight / 2))}px` }
    fit()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(fit)
    observer.observe(area)
    return () => observer.disconnect()
  }, [])
  const attention = counts.unsaved + counts.saved_locally + counts.needs_attention > 0
  return (
    <div ref={ref} id="aiws-status-panel" className="aiws-panel aiws-status-panel aiws-status-detail" role="region" aria-labelledby="aiws-status-title" data-testid="aiws-status-detail">
      <div className="aiws-dialog-head aiws-status-head">
        <b id="aiws-status-title" className="aiws-grow">{t('aiworkspace.framework.status.panel')}</b>
        <button type="button" className="aiws-tool aiws-tool-small aiws-dialog-close" aria-label={t('aiworkspace.framework.status.collapse')} title={t('aiworkspace.framework.status.collapse')} onClick={onCollapse}>
          <ChevronDown size={18} aria-hidden="true" />
        </button>
      </div>
      {attention && (
        <section data-testid="aiws-status-attention">
          <div className="aiws-panel-title">{t('aiworkspace.framework.status.attention')}</div>
          <EditsPanel />
        </section>
      )}
      <ConnectionDetail />
      <RunningSection />
      <WorkLogSection />
    </div>
  )
}

/** "连接与离线": the connection, the offline copy and its actions, export of what the backend does not have. */
function ConnectionDetail() {
  const store = useStore()
  const shell = useShell()
  const { t, tNode } = useAiwsText()
  const { status, sessionMode, modeWarning, text } = useConnection()
  const userSync = useUserSync()
  const unsavedInputs = useSyncExternalStore(store.subscribeUnsaved, store.unsavedSnapshot)
  const replica = store.session.offline
  const pendingCount = replica?.pending().length ?? 0
  const workspaceId = store.session.workspaceId
  const showDetails = status.kind !== 'live' || modeWarning !== null || userSync === 'offline' || shell.offlineBusy !== null
  return (
    <details data-testid="aiws-status-connection" open={showDetails}>
      <summary data-testid="aiws-status-connection-toggle">{t('aiworkspace.framework.status.connection')}</summary>
      <div>
        <div>{tNode('aiworkspace.shell.detail.connection', { state: <b>{text}</b> })}</div>
        <div className="aiws-muted">
          {sessionMode.kind === 'replica' ? t('aiworkspace.shell.detail.replica', { at: sessionMode.preparedAt })
            : sessionMode.reason === 'not_prepared' ? t('aiworkspace.shell.detail.direct', { detail: sessionMode.detail })
              : sessionMode.detail}
        </div>
        <div className="aiws-inline-form">
          {sessionMode.kind === 'direct' && sessionMode.reason === 'not_prepared' && (
            <button type="button" data-testid="aiws-prepare-offline" disabled={shell.offlineBusy !== null || status.kind !== 'live'} title={t('aiworkspace.shell.detail.prepareHint')}
              onClick={() => shell.runOffline(t('aiworkspace.shell.preparingOffline'), () => shell.offline.prepare(workspaceId, false))}>{t('aiworkspace.shell.prepareOffline')}</button>
          )}
          {sessionMode.kind === 'direct' && sessionMode.reason === 'not_holder' && (
            <button type="button" data-testid="aiws-takeover" disabled={shell.offlineBusy !== null} title={t('aiworkspace.shell.detail.takeoverHint')}
              onClick={() => shell.runOffline(t('aiworkspace.shell.takingOver'), () => shell.offline.reopen(workspaceId))}>{t('aiworkspace.shell.takeover')}</button>
          )}
          {(replica || unsavedInputs.size > 0) && (
            <button type="button" data-testid="aiws-export-local" title={t('aiworkspace.shell.detail.exportLocalHint')} onClick={() => { void store.exportLocal() }}>
              {pendingCount + unsavedInputs.size > 0 ? t('aiworkspace.shell.detail.exportLocalCount', { count: pendingCount + unsavedInputs.size }) : t('aiworkspace.shell.exportLocal')}
            </button>
          )}
        </div>
        {shell.offlineBusy && <div className="aiws-muted">{shell.offlineBusy}</div>}
        {userSync === 'offline' && <div className="aiws-muted">{t('aiworkspace.shell.detail.userSync')}</div>}
      </div>
    </details>
  )
}

/** Persistent problems and the notices of this window, stacked above the status summary. */
export function ShellAlerts() {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  const { status, sessionMode, readOnlyDirect } = useConnection()
  const undo = useSyncExternalStore(store.undo.subscribe, store.undo.snapshot)
  const notices = useSyncExternalStore(store.subscribeNotices, store.noticeSnapshot)
  const appCache = useAppCache()
  const replica = store.session.offline
  const storageProblem = replica?.storageProblem() ?? null
  const pendingCount = replica?.pending().length ?? 0
  const workspaceId = store.session.workspaceId
  return (
    <div className="aiws-alerts" aria-live="polite">
      {shell.offlineError && (
        <div className="aiws-error aiws-alert" role="alert" data-testid="aiws-offline-unavailable">
          {t('aiworkspace.shell.alert.offlineError', { error: shell.offlineError })} <button type="button" className="aiws-link" onClick={shell.clearOfflineError}>{t('aiworkspace.shell.gotIt')}</button>
        </div>
      )}
      {readOnlyDirect && (
        <div className="aiws-warning aiws-alert" role="alert" data-testid="aiws-direct-readonly">{t('aiworkspace.shell.alert.directReadOnly', { detail: sessionMode.kind === 'direct' ? sessionMode.detail : '' })}</div>
      )}
      <ShowLockAlert />
      {sessionMode.kind === 'replica' && appCache.unavailable && (
        <div className="aiws-warning aiws-alert" role="status" data-testid="aiws-app-cache-missing">
          {t('aiworkspace.shell.alert.appCacheMissing', { reason: appCache.unavailable })}
        </div>
      )}
      {sessionMode.kind === 'replica' && !sessionMode.persisted && (
        <div className="aiws-warning aiws-alert" role="status" data-testid="aiws-not-persisted">{t('aiworkspace.shell.alert.notPersisted')}</div>
      )}
      {storageProblem && (
        <div className="aiws-error aiws-alert" role="alert" data-testid="aiws-storage-problem">
          {t('aiworkspace.shell.alert.storageProblem', { problem: storageProblem })}
          <button type="button" data-testid="aiws-export-unsaved" onClick={() => { void store.exportLocal() }}>{t('aiworkspace.shell.exportUnsaved')}</button>
          <button type="button" data-testid="aiws-reopen" disabled={shell.offlineBusy !== null} onClick={() => shell.runOffline(t('aiworkspace.shell.alert.reopening'), () => shell.offline.reopen(workspaceId))}>{t('aiworkspace.shell.alert.reopen')}</button>
        </div>
      )}
      {status.kind === 'stopped' && <StoppedAlert detail={status.detail} pendingCount={pendingCount} />}
      {undo.problem && (
        <div className="aiws-warning aiws-alert" role="alert" data-testid="aiws-undo-problem">
          {undo.problem} <button type="button" className="aiws-link" onClick={() => store.undo.dismissProblem()}>{t('aiworkspace.shell.gotIt')}</button>
        </div>
      )}
      {notices.map((notice) => (
        <div key={notice.id} className={`${notice.kind === 'error' ? 'aiws-error' : 'aiws-warning'} aiws-alert`} role={notice.kind === 'error' ? 'alert' : 'status'} data-testid="aiws-notice">
          {notice.text}
          {notice.action && <button type="button" className="aiws-link" data-testid="aiws-notice-action" onClick={() => { notice.action?.run(); store.dismissNotice(notice.id) }}>{notice.action.label}</button>}
          <button type="button" className="aiws-link" onClick={() => store.dismissNotice(notice.id)}>{t('aiworkspace.common.close')}</button>
        </div>
      ))}
    </div>
  )
}

/** The workspace is being presented (第三期规划 §8.1): writes are closed until the show ends; a manager may end it. */
function ShowLockAlert() {
  const store = useStore()
  const shell = useShell()
  const { t, time } = useAiwsText()
  const lock = useShowLock()
  const [ending, setEnding] = useState(false)
  if (!lock || shell.topMode === 'show') return null
  const started = lock.started_at ? time(lock.started_at) : ''
  const manager = store.session.info().capabilities.includes('manage')
  const replica = store.session.offline !== null
  return (
    <div className="aiws-warning aiws-alert" role="status" data-testid="aiws-show-locked" data-presenter={lock.presenter}>
      {started
        ? replica ? t('aiworkspace.shell.showLock.startedReplica', { presenter: lock.presenter, time: started }) : t('aiworkspace.shell.showLock.started', { presenter: lock.presenter, time: started })
        : replica ? t('aiworkspace.shell.showLock.replica', { presenter: lock.presenter }) : t('aiworkspace.shell.showLock.direct', { presenter: lock.presenter })}
      {manager && (
        <button type="button" className="aiws-link" data-testid="aiws-show-force-end" disabled={ending} onClick={() => {
          setEnding(true)
          void shell.client.showEnd({ workspace_id: store.session.workspaceId }, lock.show_id).then((r) => unwrap(r)).then(
            () => { store.session.noteShowLock(null); store.notify('info', t('aiworkspace.shell.showLock.ended')) },
            (error: unknown) => store.notify('error', t('aiworkspace.shell.showLock.endFailed', { error: describeError(error) })),
          ).finally(() => setEnding(false))
        }}>{t('aiworkspace.shell.showLock.end')}</button>
      )}
    </div>
  )
}

function StoppedAlert({ detail, pendingCount }: { detail: string; pendingCount: number }) {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  const replica = store.session.offline
  const workspaceId = store.session.workspaceId
  return (
    <div className="aiws-error aiws-alert" role="alert" data-testid="aiws-stopped">
      {detail}
      {replica && <StoppedActions pendingCount={pendingCount} onDestroy={() => shell.runOffline(t('aiworkspace.shell.stopped.destroying'), async () => { await replica.destroy(); await shell.offline.reopen(workspaceId) })} />}
    </div>
  )
}

function StoppedActions({ pendingCount, onDestroy }: { pendingCount: number; onDestroy: () => void }) {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  return (
    <>
      <button type="button" data-testid="aiws-export-pending" onClick={() => { void store.exportLocal() }}>{t('aiworkspace.shell.stopped.exportPending', { count: pendingCount })}</button>
      <ConfirmButton testId="aiws-destroy" confirmTestId="aiws-destroy-confirm" label={t('aiworkspace.shell.stopped.destroy')} confirmLabel={t('aiworkspace.shell.stopped.confirmDestroy', { count: pendingCount })} disabled={shell.offlineBusy !== null} onConfirm={onDestroy} />
    </>
  )
}


function ConfirmButton({ testId, confirmTestId, label, confirmLabel, disabled, onConfirm }: { testId: string; confirmTestId: string; label: string; confirmLabel: string; disabled?: boolean; onConfirm: () => void }) {
  const [asked, setAsked] = useState(false)
  return asked
    ? <button type="button" data-testid={confirmTestId} disabled={disabled} onClick={onConfirm}>{confirmLabel}</button>
    : <button type="button" data-testid={testId} onClick={() => setAsked(true)}>{label}</button>
}
