/* BuckyOS AI Workspace – Desktop app entry. See README.md in this directory.
 *
 * What opens (UI improvement §4): an explicit target (a link, or a workspace picked in the list) wins;
 * otherwise a normal start restores the workspace this identity last opened successfully; closing a
 * workspace pauses that for the rest of this app session. Leaving (close, switch, log out, closing the
 * window) first ends the current edit and waits for the saves that can complete; what would still be
 * lost is asked about, never dropped silently. */

import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import './aiworkspace.css'
import { desktopUIStore } from '../../models/DesktopUIDataModel'
import type { AppContentLoaderProps } from '../types'
import { AiwsClient, ServiceFailure, unwrap } from './api/client'
import { denialOf, describeDenial, describeError, OnlineWorkspaceSession, type WorkspaceSession } from './api/session'
import { isGuestPrincipal, resolveTransport, TransportError } from './api/transport'
import { loadCore } from './api/wasm'
import { loginUrl } from './links'
import { OfflineUnavailable, openPreparedReplica, prepareOffline, type PrepareReport } from './offline/holder'
import { ReplicaWorkspaceSession } from './offline/replicaSession'
import { forgetRecent, readRecent, rememberRecent } from './state/recent'
import { WorkspaceStore } from './state/store'
import { TransferWindowContext } from './ui/canvas/transfer'
import { HandoverPanel, type HandoverChoice } from './ui/handover/HandoverPanel'
import { useHandoverTransferTarget } from './ui/handover/windowTarget'
import { externalImports, type HandoverTarget } from './ui/import/externalImport'
import { usePhone } from './ui/shell/shellContext'
import { LeaveDialog, NewDialog, type LeaveSummary } from './ui/shell/dialogs'
import type { LaunchTarget } from './ui/shell/WorkspaceShell'
import { WorkspaceList } from './ui/WorkspaceList'
import { WorkspaceView, type OfflineActions } from './ui/WorkspaceView'
import { useAiwsText } from './useAiwsText'

/** Asked by the identity menu: the Desktop runs its own sign-out flow (close guards included). */
export const LOGOUT_REQUEST_EVENT = 'buckyos:request-logout'

export interface TabHost {
  workspaceId: string | null
  target: LaunchTarget | null
  navigate: (workspaceId: string | null, options?: { replace?: boolean }) => void
  consumeTarget: () => void
  onShown: (workspace: { workspaceId: string; title: string } | null) => void
  home: () => void
  signOut: () => Promise<void>
  /** The window the tab is the page of asks this before it closes (the BuckyOS client's window; a browser tab asks
   * through `beforeunload`). Returns the function that stops asking. */
  guardClose?: (guard: (reason: 'user' | 'logout' | 'shell') => Promise<boolean>) => () => void
}

/** A launch opening the new-from-template dialog (the installer's “New from template”); no workspace is restored behind it. */
function templateLaunch(payload: unknown): { pkgId: string | null } | null {
  const p = payload as { action?: unknown; pkg_id?: unknown } | null | undefined
  return p?.action === 'new_from_template' ? { pkgId: typeof p.pkg_id === 'string' ? p.pkg_id : null } : null
}

function isGone(failure: unknown): boolean {
  const cause = failure instanceof Error && failure.cause ? failure.cause : failure
  return [failure, cause].some((error) => error instanceof ServiceFailure && (error.code === 'NOT_FOUND' || error.code === 'PERMISSION_DENIED'))
}

export function AIWorkspaceAppPanel(props: Partial<AppContentLoaderProps> & { tab?: TabHost } = {}) {
  const { t, tNode, clauses } = useAiwsText()
  const tab = props.tab ?? null
  const [availability] = useState(resolveTransport)
  const [client] = useState(() => (availability.ok ? new AiwsClient(availability.transport) : null))
  const [store, setStore] = useState<WorkspaceStore | null>(null)
  const [target, setTarget] = useState<LaunchTarget | null>(null)
  const [opening, setOpening] = useState<string | null>(() => tab?.workspaceId ?? null)
  const [error, setError] = useState<string | null>(null)
  const [report, setReport] = useState<PrepareReport | null>(null)
  const [leave, setLeave] = useState<{ summary: LeaveSummary; reason: string; resolve: (go: boolean) => void } | null>(null)
  /** A restricted session (Limited account, External DID): it owns nothing (hybrid SSO, from the current identity). */
  const [restricted, setRestricted] = useState(false)
  useEffect(() => { if (client) void client.transport.restricted().then(setRestricted) }, [client])
  /** A normal start looks for the most recent workspace first: the list is not flashed before it reopens. */
  const [checkingRecent, setCheckingRecent] = useState(() => availability.ok && !tab)
  /** The previous session letting go of its replica (database closed, holder lock released). */
  const closing = useRef<Promise<void>>(Promise.resolve())
  /** Closing a workspace pauses the automatic restore for the rest of this app session; files handed over for a
   * workspace open that one instead. */
  const autoRestore = useRef(!tab && !templateLaunch(props.launch?.payload) && !externalImports.snapshot()?.target)
  const storeRef = useRef<WorkspaceStore | null>(null)
  useEffect(() => { storeRef.current = store }, [store])
  const openSeq = useRef(0)
  const tabRef = useRef(tab)
  useEffect(() => { tabRef.current = tab })
  /** “New from template” of a package the system installer just installed (launch `{ action: 'new_from_template', pkg_id? }`). */
  const [fromPackage, setFromPackage] = useState<{ pkgId: string | null } | null>(null)
  const launch = props.launch
  const [launchSeen, setLaunchSeen] = useState<string | null>(null)
  if (launch && launch.requestId !== launchSeen) {
    setLaunchSeen(launch.requestId)
    const request = templateLaunch(launch.payload)
    if (request) setFromPackage(request)
  }
  /** Files handed over to import ("Import to AI Workspace…"), waiting for the canvas they go to. */
  const handedOver = useSyncExternalStore(externalImports.subscribe, externalImports.snapshot)
  const phone = usePhone()

  useEffect(() => {
    if (!store) return
    store.retain()
    return () => store.releaseSoon()
  }, [store])

  /** The session is the only thing the views use. A prepared replica whose holder lock this window gets is
   * opened without the network; every other case is online direct mode, which says why it is not offline. */
  const open = useCallback(async (workspaceId: string, how: { target?: LaunchTarget | null; auto?: boolean; link?: boolean } = {}) => {
    if (!client) return
    const seq = ++openSeq.current
    setOpening(workspaceId)
    setError(null)
    try {
      // this window's previous session must have released the replica before the same workspace is opened again
      await closing.current
      const core = await loadCore()
      const attempt = await openPreparedReplica(workspaceId, client.transport.principalHint)
      let session: WorkspaceSession
      if (attempt.kind === 'replica') {
        session = new ReplicaWorkspaceSession(client, attempt.opened)
      } else {
        try {
          session = await OnlineWorkspaceSession.open(client, workspaceId, attempt)
        } catch (failure) {
          if (failure instanceof TransportError && attempt.reason !== 'not_prepared') {
            throw new Error(t('aiworkspace.core.app.unreachableNoReplica', { detail: attempt.detail }), { cause: failure })
          }
          throw failure
        }
      }
      const next = new WorkspaceStore(session, core)
      if (seq !== openSeq.current) { closing.current = next.dispose().catch(() => undefined); return }
      setTarget(how.target ?? null)
      storeRef.current = next
      setStore(next)
      void rememberRecent(client.transport, workspaceId)
      if (how.target) tabRef.current?.consumeTarget()
    } catch (failure) {
      if (seq !== openSeq.current) return
      const guest = await client.transport.isGuest()
      // a guest's link is not public: signing in is the only way on (a signed-in visitor sees the error below)
      if (how.link && isGone(failure) && guest) { window.location.replace(loginUrl()); return }
      if (how.auto && isGone(failure)) void forgetRecent(client.transport, workspaceId)
      // a signed-in caller is told the category of a refusal (D-4) instead of being sent to sign in again
      const denial = denialOf(failure)
      const reason = denial ? describeDenial(denial, guest || await client.transport.restricted()) : null
      setError(how.link ? (reason ? t('aiworkspace.core.app.openDenied', { reason }) : isGone(failure) ? t('aiworkspace.core.app.openLinkGone') : t('aiworkspace.core.app.openLinkFailed', { error: describeError(failure) }))
        : how.auto ? t('aiworkspace.core.app.restoreFailed', { error: reason ?? describeError(failure) }) : t('aiworkspace.core.app.openFailed', { error: reason ?? describeError(failure) }))
    } finally {
      if (seq === openSeq.current) setOpening(null)
    }
  }, [client, t])

  /** Close the current session completely (its replica lock and database included). */
  const dispose = useCallback(() => {
    const current = storeRef.current
    if (!current) return
    storeRef.current = null
    setStore(null)
    setTarget(null)
    closing.current = current.dispose().catch(() => undefined)
  }, [])

  /** The leave check: true when leaving may go ahead. */
  const confirmLeave = useCallback(async (reason: string): Promise<boolean> => {
    const current = storeRef.current
    if (!current) return true
    const summary = await current.prepareLeave()
    if (summary.memoryOnly === 0 && summary.unsaved === 0 && summary.attention === 0) return true
    return new Promise<boolean>((resolve) => setLeave({ summary, reason, resolve }))
  }, [])

  const leaveThen = useCallback((reason: string, then: () => void) => {
    void confirmLeave(reason).then((go) => { if (go) then() })
  }, [confirmLeave])

  // files handed over for a canvas (TODO aiws-import-quick-entry §3.2): this window goes there — the workspace open
  // here only changes canvas; another one is left after the leave check (staying drops the files); none yet is opened.
  // A workspace's own page opens only its workspace: what was handed over for it waits until it is open. Each target
  // (a new handover, or one given its canvas in the panel) is routed once.
  const isTabHost = tab !== null
  const shownWorkspace = store?.session.workspaceId ?? null
  const handoverTarget = handedOver?.target ?? null
  const launchOf = (id: number, to: HandoverTarget): LaunchTarget => ({ surfaceId: to.surfaceId ?? null, handover: { id, newSurface: to.newSurface ?? null } })
  const [shownFor, setShownFor] = useState<HandoverTarget | null>(null)
  if (handedOver && handoverTarget && handoverTarget !== shownFor && shownWorkspace === handoverTarget.workspaceId) {
    setShownFor(handoverTarget)
    setTarget(launchOf(handedOver.id, handoverTarget))
  }
  const routedHandover = useRef<HandoverTarget | null>(null)
  useEffect(() => {
    if (!client || !handedOver || !handoverTarget || routedHandover.current === handoverTarget) return
    if (shownWorkspace === handoverTarget.workspaceId) return
    if (isTabHost) {
      if (handoverTarget.workspaceId === tabRef.current?.workspaceId && !shownWorkspace) return
      routedHandover.current = handoverTarget
      externalImports.retarget(handedOver.id, null, t('aiworkspace.handover.otherWorkspaceHere'))
      return
    }
    // the window is opening that workspace already (a restore): it takes the files once open
    if (opening === handoverTarget.workspaceId) return
    routedHandover.current = handoverTarget
    autoRestore.current = false
    const id = handedOver.id
    // opened without a target: once it is shown, the render above gives it this one (once)
    const go = () => { dispose(); setReport(null); setError(null); void open(handoverTarget.workspaceId) }
    if (!storeRef.current) { go(); return }
    void confirmLeave(t('aiworkspace.core.app.leave.switch')).then((ok) => { if (ok) go(); else externalImports.cancel(id) })
  }, [client, handedOver, handoverTarget, shownWorkspace, opening, isTabHost, open, dispose, confirmLeave, t])
  // the panel's choice for files that came without a target (the phone Shell's delivery, a canvas that was gone)
  const chooseFor = useCallback(async (id: number, choice: HandoverChoice, progress: (text: string) => void) => {
    if (!client) return
    let workspaceId: string
    if ('create' in choice.workspace) {
      progress(t('aiworkspace.handover.creating'))
      workspaceId = unwrap(await client.wsCreate(choice.workspace.create)).workspace_id
    } else workspaceId = choice.workspace.id
    const target: HandoverTarget = 'id' in choice.surface
      ? { workspaceId, surfaceId: choice.surface.id }
      : { workspaceId, surfaceId: null, newSurface: { ...choice.surface.create, layout: phone ? 'flow' : 'free' } }
    externalImports.retarget(id, target)
  }, [client, phone, t])
  // the workspace this window shows, for the panel shown over another App
  useEffect(() => {
    if (isTabHost) return
    externalImports.windowWorkspace = shownWorkspace
    return () => { if (externalImports.windowWorkspace === shownWorkspace) externalImports.windowWorkspace = null }
  }, [isTabHost, shownWorkspace])

  const routed = tab?.workspaceId ?? null
  const handledRoute = useRef<string | null | undefined>(undefined)
  useEffect(() => {
    const host = tabRef.current
    if (!client || !host || handledRoute.current === routed) return
    const first = handledRoute.current === undefined
    handledRoute.current = routed
    const current = storeRef.current?.session.workspaceId ?? null
    if (routed === current) return
    const go = () => {
      dispose()
      setReport(null)
      if (routed) void open(routed, { target: host.target, link: first || host.target !== null })
      else { openSeq.current += 1; setOpening(null) }
    }
    if (!storeRef.current) { go(); return }
    void confirmLeave(routed ? t('aiworkspace.core.app.leave.switch') : t('aiworkspace.core.app.leave.close')).then((ok) => {
      if (ok) go()
      else host.navigate(current, { replace: true })
    })
  }, [client, routed, open, dispose, confirmLeave, t])

  const shownId = store?.session.workspaceId ?? null
  const shownTitle = store?.session.info().title ?? null
  useEffect(() => {
    tabRef.current?.onShown(shownId ? { workspaceId: shownId, title: shownTitle ?? shownId } : null)
  }, [shownId, shownTitle])

  const isTab = tab !== null
  useEffect(() => {
    if (!isTab) return
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      const summary = storeRef.current?.leaveSummary()
      if (summary && (summary.memoryOnly > 0 || summary.unsaved > 0 || summary.attention > 0)) event.preventDefault()
    }
    window.addEventListener('beforeunload', onBeforeUnload)
    return () => window.removeEventListener('beforeunload', onBeforeUnload)
  }, [isTab])

  // a normal start restores this identity's most recent workspace
  useEffect(() => {
    if (!client || isTab) return
    let live = true
    void readRecent(client.transport).then((recent) => {
      if (!live) return
      if (recent && autoRestore.current && !storeRef.current) {
        autoRestore.current = false
        void open(recent.workspace_id, { auto: true })
      }
      setCheckingRecent(false)
    })
    return () => { live = false }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once per mount; a later launch request is handled above
  }, [client])

  // the Desktop asks before closing this window or logging out, and so does the window a tab is the page of
  const windowId = props.windowId
  // a delivery from the Shell while no canvas is shown ("Send to another BuckyOS app…" on a phone) waits for the panel
  useHandoverTransferTarget(windowId)
  const confirmClose = useCallback((reason: 'user' | 'logout' | 'shell' = 'user') =>
    confirmLeave(reason === 'logout' ? t('aiworkspace.core.app.leave.logout') : t('aiworkspace.core.app.leave.closeWindow')), [confirmLeave, t])
  useEffect(() => {
    if (!windowId) return
    return desktopUIStore.registerCloseGuard(windowId, confirmClose)
  }, [windowId, confirmClose])
  useEffect(() => {
    if (!isTab) return
    return tabRef.current?.guardClose?.(confirmClose)
  }, [isTab, confirmClose])

  if (!client || !availability.ok) {
    return (
      <div className="aiws-root" data-testid="aiws-root">
        <div className="aiws-error" role="alert" data-testid="aiws-unavailable">{availability.ok ? '' : availability.reason}</div>
      </div>
    )
  }

  const reopen = async (workspaceId: string) => {
    dispose()
    await open(workspaceId)
  }

  const actions: OfflineActions = {
    prepare: async (workspaceId, discardLocal) => {
      const result = await prepareOffline(client, workspaceId, { discardLocal })
      setReport(result)
      await reopen(workspaceId)
    },
    reopen,
    describe: (failure) => (failure instanceof OfflineUnavailable ? t('aiworkspace.core.app.offlineUnavailable', { reason: failure.message }) : t('aiworkspace.core.app.prepareFailed', { error: describeError(failure) })),
  }

  const closeWorkspace = () => leaveThen(t('aiworkspace.core.app.leave.close'), () => {
    autoRestore.current = false
    dispose()
    setReport(null)
    tab?.navigate(null)
  })
  const show = (workspaceId: string) => {
    if (tab && workspaceId !== tab.workspaceId) tab.navigate(workspaceId)
    else void open(workspaceId)
  }
  const switchTo = (workspaceId: string) => leaveThen(t('aiworkspace.core.app.leave.switch'), () => {
    dispose()
    setReport(null)
    show(workspaceId)
  })
  const pick = (workspaceId: string) => show(workspaceId)
  const logout = tab
    ? () => leaveThen(t('aiworkspace.core.app.leave.logout'), () => { tab.signOut().catch((failure: unknown) => setError(t('aiworkspace.core.app.signOutFailed', { error: describeError(failure) }))) })
    : () => window.dispatchEvent(new CustomEvent(LOGOUT_REQUEST_EVENT))
  const goHome = tab ? () => leaveThen(t('aiworkspace.core.app.leave.home'), () => { dispose(); tab.home() }) : null
  const login = () => leaveThen(t('aiworkspace.core.app.leave.login'), () => { window.location.assign(loginUrl()) })

  return (
    <TransferWindowContext.Provider value={windowId}>
    <div className="aiws-root" data-testid="aiws-root">
      {error && <div className="aiws-error aiws-root-error" role="alert" data-testid="aiws-open-error">{error} <button type="button" className="aiws-link" onClick={() => setError(null)}>{t('aiworkspace.core.app.dismiss')}</button></div>}
      {handedOver?.target && handedOver.blocked && (
        <div className="aiws-warning aiws-root-error" role="status" data-testid="aiws-external-import">
          {t('aiworkspace.core.app.import.blocked', { name: handedOver.name, reason: handedOver.blocked })}
          {' '}<button type="button" className="aiws-link" onClick={() => externalImports.cancel(handedOver.id)} data-testid="aiws-external-import-cancel">{t('aiworkspace.core.app.import.cancel')}</button>
        </div>
      )}
      {report && store && (
        <div className="aiws-warning aiws-root-error" role="status" data-testid="aiws-prepare-report">
          {tNode('aiworkspace.core.app.prepareReport', {
            seq: report.meta.confirmed_seq,
            count: report.assets.stored.length,
            skipped: report.assets.skipped.length > 0 && (
              <span data-testid="aiws-prepare-skipped">{t('aiworkspace.core.app.prepareSkipped', {
                count: report.assets.skipped.length,
                list: clauses(report.assets.skipped.map((asset) => t('aiworkspace.core.app.skippedAsset', { id: asset.object_id.slice(0, 18), size: asset.size, reason: asset.reason }))),
              })}</span>
            ),
          })}
          {' '}<button type="button" className="aiws-link" onClick={() => setReport(null)}>{t('aiworkspace.core.app.dismiss')}</button>
        </div>
      )}
      {store
        ? <WorkspaceView key={store.session.workspaceId + store.session.sessionId} store={store} client={client} offline={actions} target={target}
            onClose={closeWorkspace} onOpenWorkspace={switchTo} onLogout={logout} onLogin={login} onHome={goHome}
            identity={{ principal: store.session.principal, dev: client.transport.mode === 'dev-override', guest: isGuestPrincipal(store.session.principal), restricted }}
            devTools={import.meta.env.DEV || client.transport.mode === 'dev-override'} />
        : (opening || checkingRecent) && !error
          ? <div className="aiws-opening" role="status" data-testid="aiws-opening">{t('aiworkspace.core.app.opening')}</div>
          : <WorkspaceList client={client} onOpen={pick} opening={opening} restricted={restricted} />}
      {fromPackage && (
        <NewDialog client={client} store={null} initialTab="template" templatePackage={fromPackage.pkgId ?? undefined} onClose={() => setFromPackage(null)}
          onOpenWorkspace={(workspaceId) => (store ? switchTo(workspaceId) : pick(workspaceId))} />
      )}
      {handedOver && !handedOver.target && !opening && (
        <HandoverPanel key={`${handedOver.id}:${handedOver.blocked ?? ''}`} client={client} notice={handedOver.blocked} names={[...(handedOver.items ?? []).map((item) => item.hints.name ?? ''), ...(handedOver.files ?? []).map((file) => file.name)]}
          initialWorkspaceId={shownWorkspace} currentWorkspaceId={shownWorkspace} overlay="absolute" phone={phone}
          onChoose={(choice, progress) => chooseFor(handedOver.id, choice, progress)} onCancel={() => externalImports.cancel(handedOver.id)} />
      )}
      {leave && (
        <LeaveDialog summary={leave.summary} reason={leave.reason}
          onStay={() => { leave.resolve(false); setLeave(null) }}
          onExportAndLeave={() => { void store?.exportLocal().finally(() => { leave.resolve(true); setLeave(null) }) }}
          onLeave={() => { leave.resolve(true); setLeave(null) }} />
      )}
    </div>
    </TransferWindowContext.Provider>
  )
}
