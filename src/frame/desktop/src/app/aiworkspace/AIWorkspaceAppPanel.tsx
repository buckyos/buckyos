/* BuckyOS AI Workspace – Desktop app entry. See README.md in this directory.
 *
 * What opens (UI improvement §4): an explicit target (a link, or a workspace picked in the list) wins;
 * otherwise a normal start restores the workspace this identity last opened successfully; closing a
 * workspace pauses that for the rest of this app session. Leaving (close, switch, log out, closing the
 * window) first ends the current edit and waits for the saves that can complete; what would still be
 * lost is asked about, never dropped silently. */

import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import './aiworkspace.css'
import { useI18n } from '../../i18n/provider'
import { desktopUIStore } from '../../models/DesktopUIDataModel'
import { standaloneFrame } from '../standalone/frame'
import { readShareFiles, shareErrorText, useReceivedShare } from '../standalone/share'
import type { AppContentLoaderProps } from '../types'
import { AiwsClient, ServiceFailure, unwrap } from './api/client'
import { denialOf, describeDenial, describeError, OnlineWorkspaceSession, type WorkspaceSession } from './api/session'
import { isGuestPrincipal, resolveTransport, TransportError } from './api/transport'
import { loadCore } from './api/wasm'
import { loginUrl, targetOf } from './links'
import { openWorkspaceById } from './launch'
import { setLinkParams } from './ui/controls/schedule/params'
import { openJarvis } from './ui/jarvis/open'
import { TransferWindowContext, WorkspaceRoot } from './ui/window'
import { OfflineUnavailable, openPreparedReplica, prepareOffline, type PrepareReport } from './offline/holder'
import { ReplicaWorkspaceSession } from './offline/replicaSession'
import { forgetRecent, readRecent, rememberRecent } from './state/recent'
import { WorkspaceStore } from './state/store'
import { HandoverPanel, type HandoverChoice } from './ui/handover/HandoverPanel'
import { useHandoverTransferTarget } from './ui/handover/windowTarget'
import { externalImports, type HandoverTarget } from './ui/import/externalImport'
import { OverlayContext, WorkspaceOverlays } from './ui/shell/popover'
import { usePhone } from './ui/shell/shellContext'
import { LeaveDialog, NewDialog, type LeaveSummary } from './ui/shell/dialogs'
import type { LaunchTarget } from './ui/shell/WorkspaceShell'
import { WorkspaceList } from './ui/WorkspaceList'
import { WorkspaceView, type OfflineActions } from './ui/WorkspaceView'
import { WorkspaceShareContext } from './ui/share/shareContext'
import { useAiwsText } from './useAiwsText'

/** Asked by the identity menu: the Desktop runs its own sign-out flow (close guards included). */
export const LOGOUT_REQUEST_EVENT = 'buckyos:request-logout'

export interface TabHost {
  workspaceId: string | null
  target: LaunchTarget | null
  list: () => void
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
  const { t: desktopT } = useI18n()
  const tab = props.tab ?? null
  const windowId = props.windowId
  const appId = props.app?.id
  const fixed = props.app?.workspace?.workspaceId
  const routed = fixed ?? tab?.workspaceId ?? null
  const launch = props.launch
  const payload = launch?.payload as { action?: unknown; search?: unknown } | undefined
  const [overlays] = useState(() => new WorkspaceOverlays())
  const [root, setRoot] = useState<HTMLDivElement | null>(null)
  const [accessLost, setAccessLost] = useState(false)
  const revoked = accessLost || props.app?.workspaceRevoked === true
  const [availability] = useState(resolveTransport)
  const [client] = useState(() => (availability.ok ? new AiwsClient(availability.transport) : null))
  const [store, setStore] = useState<WorkspaceStore | null>(null)
  const [target, setTarget] = useState<LaunchTarget | null>(null)
  const [opening, setOpening] = useState<string | null>(routed)
  const [error, setError] = useState<string | null>(null)
  const [report, setReport] = useState<PrepareReport | null>(null)
  const [leave, setLeave] = useState<{ summary: LeaveSummary; reason: string; resolve: (go: boolean) => void } | null>(null)
  /** A restricted session (Limited account, External DID): it owns nothing (hybrid SSO, from the current identity). */
  const [restricted, setRestricted] = useState(false)
  useEffect(() => { if (client) void client.transport.restricted().then(setRestricted) }, [client])
  /** A normal start looks for the most recent workspace first: the list is not flashed before it reopens. */
  const [checkingRecent, setCheckingRecent] = useState(() => availability.ok && !tab && !fixed && !launch)
  /** The previous session letting go of its replica (database closed, holder lock released). */
  const closing = useRef<Promise<void>>(Promise.resolve())
  const storeRef = useRef<WorkspaceStore | null>(null)
  const openSeq = useRef(0)
  const tabRef = useRef(tab)
  const consumedTabTarget = useRef<LaunchTarget | null>(null)
  useEffect(() => { tabRef.current = tab })
  /** “New from template” of a package the system installer just installed (launch `{ action: 'new_from_template', pkg_id? }`). */
  const [fromPackage, setFromPackage] = useState<{ pkgId: string | null } | null>(null)
  const [launchSeen, setLaunchSeen] = useState<string | null>(null)
  if (launch && launch.requestId !== launchSeen) {
    setLaunchSeen(launch.requestId)
    if (fixed && payload?.action === 'workspace_target' && typeof payload.search === 'string') {
      const next = targetOf(new URLSearchParams(payload.search))
      if (next) setTarget(next)
    }
    const request = templateLaunch(launch.payload)
    if (request || payload?.action === 'workspace_list') {
      setCheckingRecent(false)
      setFromPackage(request)
    }
  }
  /** Files handed over to import ("Import to AI Workspace…"), waiting for the canvas they go to. */
  const share = useReceivedShare()
  const importShare = tab && !tab.workspaceId ? share : null
  const takenShare = useRef<{ requestId: string; handover: number | null } | null>(null)
  const handedOver = useSyncExternalStore(externalImports.subscribe, () => externalImports.snapshot(windowId))
  const phone = usePhone()

  useEffect(() => {
    if (!store) return
    store.retain(root)
    const checkAccess = () => {
      const status = store.session.status()
      if (fixed && status.kind === 'stopped' && (status.code === 'PERMISSION_DENIED' || status.code === 'NOT_FOUND')) setAccessLost(true)
    }
    checkAccess()
    const unsubscribe = store.session.subscribeStatus(checkAccess)
    return () => { unsubscribe(); store.releaseSoon() }
  }, [store, fixed, root])

  /** The session is the only thing the views use. A prepared replica whose holder lock this window gets is
   * opened without the network; every other case is online direct mode, which says why it is not offline. */
  const open = useCallback(async (workspaceId: string, link = false) => {
    if (!client) return
    const seq = ++openSeq.current
    setOpening(workspaceId)
    setError(null)
    try {
      // this window's previous session must have released the replica before the same workspace is opened again
      await closing.current
      const core = await loadCore()
      if (seq !== openSeq.current) return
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
      let next: WorkspaceStore
      try { next = new WorkspaceStore(session, core) } catch (failure) { session.close(); throw failure }
      if (seq !== openSeq.current) { closing.current = next.dispose().catch(() => undefined); return }
      if (link) {
        setLinkParams(next, new URLSearchParams(window.location.search))
        consumedTabTarget.current = tabRef.current?.target ?? null
        setTarget(consumedTabTarget.current)
      }
      storeRef.current = next
      setStore(next)
      void rememberRecent(client.transport, workspaceId)
      if (link && tabRef.current?.target) tabRef.current.consumeTarget()
    } catch (failure) {
      if (seq !== openSeq.current) return
      const guest = await client.transport.isGuest()
      // a guest's link is not public: signing in is the only way on (a signed-in visitor sees the error below)
      if (link && isGone(failure) && guest) { window.location.replace(loginUrl()); return }
      if (fixed && isGone(failure)) {
        void forgetRecent(client.transport, workspaceId)
        void desktopUIStore.refreshWorkspaces(true)
      }
      // a signed-in caller is told the category of a refusal (D-4) instead of being sent to sign in again
      const denial = denialOf(failure)
      const reason = denial ? describeDenial(denial, guest || await client.transport.restricted()) : null
      setError(link ? (reason ? t('aiworkspace.core.app.openDenied', { reason }) : isGone(failure) ? t('aiworkspace.core.app.openLinkGone') : t('aiworkspace.core.app.openLinkFailed', { error: describeError(failure) }))
        : t('aiworkspace.core.app.openFailed', { error: reason ?? describeError(failure) }))
    } finally {
      if (seq === openSeq.current) setOpening(null)
    }
  }, [client, fixed, t])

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
    if (windowId && appId && desktopUIStore.getWindowLayerModel().topWindow?.id !== windowId) {
      desktopUIStore.openAppWindow(appId, { windowId })
    }
    return new Promise<boolean>((resolve) => setLeave({ summary, reason, resolve }))
  }, [windowId, appId])

  const leaveThen = useCallback((reason: string, then: () => void) => {
    void confirmLeave(reason).then((go) => { if (go) then() })
  }, [confirmLeave])

  const shownWorkspace = store?.session.workspaceId ?? null
  const handoverTarget = handedOver?.target ?? null
  const launchOf = (id: number, to: HandoverTarget): LaunchTarget => ({ surfaceId: to.surfaceId ?? null, handover: { id, newSurface: to.newSurface ?? null } })
  const [shownFor, setShownFor] = useState<HandoverTarget | null>(null)
  if (handedOver && handoverTarget && handoverTarget !== shownFor && shownWorkspace === handoverTarget.workspaceId) {
    setShownFor(handoverTarget)
    setTarget(launchOf(handedOver.id, handoverTarget))
  }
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
    if (tab?.workspaceId) {
      if (workspaceId !== tab.workspaceId) throw new Error(t('aiworkspace.handover.otherWorkspaceHere'))
      externalImports.retarget(id, target)
      return
    }
    // the files are in this page: the workspace opens here, not on its own address
    if (tab) {
      if (storeRef.current?.session.workspaceId !== workspaceId) {
        if (!await confirmLeave(t('aiworkspace.core.app.leave.switch'))) return
        dispose()
        await open(workspaceId)
        if (storeRef.current?.session.workspaceId !== workspaceId) return
      }
      externalImports.retarget(id, target)
      return
    }
    const destination = await desktopUIStore.openWorkspace(workspaceId)
    if (!destination) throw new Error(t('aiworkspace.core.app.openLinkGone'))
    externalImports.retarget(id, target, null, destination)
  }, [client, confirmLeave, dispose, open, phone, tab, t])

  // files another App shared, for the canvas the user picks in the panel
  useEffect(() => {
    if (!importShare || takenShare.current?.requestId === importShare.requestId) return
    if (takenShare.current?.handover) externalImports.cancel(takenShare.current.handover)
    const taken: { requestId: string; handover: number | null } = { requestId: importShare.requestId, handover: null }
    takenShare.current = taken
    readShareFiles(importShare).then((files) => {
      if (takenShare.current !== taken) return
      taken.handover = externalImports.offer({ name: files[0]?.name ?? '', files, target: null, onEnd: (placed) => standaloneFrame.settleShare(taken.requestId, placed ? 'done' : 'canceled') }, windowId)
    }, (failure) => {
      if (takenShare.current !== taken) return
      setError(shareErrorText(desktopT, failure) ?? describeError(failure))
      standaloneFrame.settleShare(taken.requestId, 'canceled')
    })
  }, [importShare, desktopT, windowId])

  const started = useRef(false)
  useEffect(() => {
    if (!routed || started.current || revoked) return
    started.current = true
    void open(routed, !!tabRef.current)
  }, [routed, revoked, open])

  const tabTarget = tab?.target
  useEffect(() => {
    if (!store || !tabTarget || consumedTabTarget.current === tabTarget) return
    consumedTabTarget.current = tabTarget
    setLinkParams(store, new URLSearchParams(window.location.search))
    setTarget(tabTarget)
    tabRef.current?.consumeTarget()
  }, [store, tabTarget])

  const consumed = useRef<string | null>(null)
  useEffect(() => {
    if (!fixed || !store || !launch || consumed.current === launch.requestId || revoked) return
    consumed.current = launch.requestId
    if (payload?.action === 'workspace_target' && typeof payload.search === 'string') {
      setLinkParams(store, new URLSearchParams(payload.search))
    } else if (payload?.action === 'workspace_conversation') openJarvis(store)
  }, [fixed, store, launch, payload, revoked])

  const mounted = useRef(false)
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
      queueMicrotask(() => {
        if (mounted.current) return
        openSeq.current += 1
        storeRef.current?.releaseSoon()
        if (windowId) externalImports.close(windowId)
      })
    }
  }, [windowId])

  useEffect(() => {
    if (!revoked || !windowId) return
    openSeq.current += 1
    if (fixed && client) void forgetRecent(client.transport, fixed)
    storeRef.current?.session.revoke?.()
    externalImports.close(windowId)
    desktopUIStore.closeWindow(windowId)
  }, [revoked, windowId, fixed, client])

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

  useEffect(() => {
    if (!checkingRecent || !client || !windowId) return
    let live = true
    void readRecent(client.transport).then(async (recent) => {
      if (!live || !recent) return
      const restored = await desktopUIStore.openWorkspace(recent.workspace_id)
      if (!live) return
      if (restored) desktopUIStore.closeWindow(windowId)
      else setError(t('aiworkspace.core.app.restoreFailed', { error: t('aiworkspace.core.app.openLinkGone') }))
    }).catch((failure) => {
      if (live) setError(t('aiworkspace.core.app.restoreFailed', { error: describeError(failure) }))
    }).finally(() => { if (live) setCheckingRecent(false) })
    return () => { live = false }
  }, [client, checkingRecent, windowId, t])

  // the Desktop asks before closing this window or logging out, and so does the window a tab is the page of
  // a delivery from the Shell while no canvas is shown ("Send to another BuckyOS app…" on a phone) waits for the panel
  useHandoverTransferTarget(revoked ? undefined : windowId)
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

  const showList = () => {
    if (tab) { leaveThen(t('aiworkspace.core.app.leave.close'), tab.workspaceId ? tab.list : dispose); return }
    desktopUIStore.openAppWindow('aiworkspace', {
      launch: { requestId: crypto.randomUUID(), payload: { action: 'workspace_list' } },
    })
  }
  const closeWorkspace = () => {
    if (tab) { showList(); return }
    leaveThen(t('aiworkspace.core.app.leave.close'), () => {
      if (windowId) desktopUIStore.closeWindow(windowId, true)
      showList()
    })
  }
  const pick = (workspaceId: string, conversation = false) => {
    const go = async () => {
      setError(null)
      if (tab) {
        if (workspaceId === tab.workspaceId) return
        if (!await openWorkspaceById(workspaceId, conversation)) setError(t('aiworkspace.home.noPage'))
        return
      }
      const destination = await desktopUIStore.openWorkspace(workspaceId, conversation ? { action: 'workspace_conversation' } : undefined)
      if (!destination) setError(t('aiworkspace.core.app.openLinkGone'))
    }
    const run = () => void go().catch((failure) => setError(t('aiworkspace.core.app.openFailed', { error: describeError(failure) })))
    if (tab && store) leaveThen(t('aiworkspace.core.app.leave.switch'), run)
    else run()
  }
  const logout = tab
    ? () => leaveThen(t('aiworkspace.core.app.leave.logout'), () => { tab.signOut().catch((failure: unknown) => setError(t('aiworkspace.core.app.signOutFailed', { error: describeError(failure) }))) })
    : () => window.dispatchEvent(new CustomEvent(LOGOUT_REQUEST_EVENT))
  const goHome = tab ? () => leaveThen(t('aiworkspace.core.app.leave.home'), () => { dispose(); tab.home() }) : null
  const login = () => leaveThen(t('aiworkspace.core.app.leave.login'), () => { window.location.assign(loginUrl()) })

  return (
    <TransferWindowContext.Provider value={windowId}>
    <WorkspaceRoot.Provider value={root}>
    <OverlayContext.Provider value={overlays}>
    <div ref={setRoot} className="aiws-root" data-testid="aiws-root">
      {revoked ? <div className="aiws-error" role="alert">{t('aiworkspace.core.app.openLinkGone')}</div> : <>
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
        ? <WorkspaceShareContext.Provider value={tab?.workspaceId ? share : null}><WorkspaceView key={store.session.workspaceId + store.session.sessionId} store={store} client={client} offline={actions} target={target}
            onClose={closeWorkspace} onOpenWorkspaceList={showList} onOpenWorkspace={pick} onLogout={logout} onLogin={login} onHome={goHome}
            identity={{ principal: store.session.principal, dev: client.transport.mode === 'dev-override', guest: isGuestPrincipal(store.session.principal), restricted }}
            devTools={import.meta.env.DEV || client.transport.mode === 'dev-override'} /></WorkspaceShareContext.Provider>
        : (opening || checkingRecent) && !error
          ? <div className="aiws-opening" role="status" data-testid="aiws-opening">{t('aiworkspace.core.app.opening')}</div>
          : fixed ? <button type="button" className="aiws-link" onClick={() => void open(fixed)}>{t('aiworkspace.common.refresh')}</button>
          : <WorkspaceList client={client} onOpen={pick} opening={opening} restricted={restricted} />}
      {fromPackage && (
        <NewDialog client={client} store={null} initialTab="template" templatePackage={fromPackage.pkgId ?? undefined} onClose={() => setFromPackage(null)}
          onOpenWorkspace={pick} />
      )}
      {handedOver && !handedOver.target && !opening && (
        <HandoverPanel key={`${handedOver.id}:${handedOver.blocked ?? ''}`} client={client} notice={handedOver.blocked} names={[...(handedOver.items ?? []).map((item) => item.hints.name ?? ''), ...(handedOver.files ?? []).map((file) => file.name)]}
          initialWorkspaceId={shownWorkspace} currentWorkspaceId={shownWorkspace} overlay="absolute" phone={phone}
          onChoose={(choice, progress) => chooseFor(handedOver.id, choice, progress)} onCancel={() => externalImports.cancel(handedOver.id)} />
      )}
      </>}
      {leave && (
        <LeaveDialog summary={leave.summary} reason={leave.reason}
          onStay={() => { leave.resolve(false); setLeave(null) }}
          onExportAndLeave={() => { void store?.exportLocal().finally(() => { leave.resolve(true); setLeave(null) }) }}
          onLeave={() => { leave.resolve(true); setLeave(null) }} />
      )}
    </div>
    </OverlayContext.Provider>
    </WorkspaceRoot.Provider>
    </TransferWindowContext.Provider>
  )
}
