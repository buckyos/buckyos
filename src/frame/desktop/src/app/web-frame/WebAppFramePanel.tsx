import { useEffect, useMemo, useRef, useState } from 'react'
import { buckyos, getRuntimeEnvironment } from 'buckyos'
import { appFrameName, AppFrameHost, HEADER_V2_CAPABILITY, HEADER_V3_CAPABILITY, TRANSFER_CAPABILITY, type HeaderState } from 'buckyos/app-frame'
import { contentDescriptor, isOpenRequest, type OpenRequest } from 'buckyos/content'
import { desktopUIStore, useDesktopRuntime, useFormFactor } from '../../models/DesktopUIDataModel'
import { useZoneAccent } from '../../desktop/appearance/accent'
import { useMobileBackHandler, useMobileHeader, useWindowChrome, useWindowChromeStore, useWindowMenu } from '../../desktop/windows/MobileNavContext'
import type { WindowRecord } from '../../models/ui'
import type { AppContentLoaderProps } from '../types'
import { appFrames, openContent } from '../content/open'
import { webAppPath } from '../launchPath'
import { openAppRequest } from '../openApp'
import { standaloneFrame } from '../standalone/frame'
import { openSiteTab } from '../standalone/host'
import { canOpenSiteTab, requiresSiteTab } from '../windowDeclaration'
import { requestOpenWith } from '../content/OpenWithSheet'
import { openPreview } from '../preview/launch'
import { isMockRuntime } from '../../runtime'
import { useI18n } from '../../i18n/provider'
import { useAppText } from '../../presentation/appText'
import { currentZoneHost, useZonePresentation } from '../../presentation/zone'
import { useAppLaunch } from './launch'
import { AppLaunchStatus } from './AppLaunchStatus'
import { frameTransfer } from './transfer'
import { APP_INSTALLER_DIALOG_PATH, SELECT_DIALOG_PATH, SHARE_DIALOG_PATH, useSystemDialog, type SelectDialogParams, type ShareDialogResult } from '../../sysdlg'
import { readAppInstallerEmbedParams, appInstallerEmbedResult } from '../../sysdlg/app_installer/embed'
import { appShareResult, readAppShareParams } from '../../sysdlg/share/app'

/** System dialogs an App may ask the shell to show over its window (`sysdlg.open`). */
const APP_DIALOGS: ReadonlySet<string> = new Set([SELECT_DIALOG_PATH, SHARE_DIALOG_PATH, APP_INSTALLER_DIALOG_PATH])

const frontWindow = (windows: WindowRecord[]) => windows.filter(w => w.state !== 'minimized').sort((a, b) => b.zIndex - a.zIndex)[0]?.id

export function WebAppFramePanel({ app, windowId, launch: requested, themeMode, locale }: AppContentLoaderProps) {
  const [launch, setLaunch] = useState(requested)
  const iframe = useRef<HTMLIFrameElement>(null)
  const { t } = useI18n()
  const title = useAppText()(app).title
  const host = useRef<AppFrameHost | undefined>(undefined)
  const nonce = useMemo(() => crypto.randomUUID(), [])
  const runtime = useDesktopRuntime()
  const payload = launch?.payload as { kind?: string; handlerKey?: string; request?: OpenRequest } | undefined
  const request = payload?.kind === 'app-open' && isOpenRequest(payload.request) ? payload.request : undefined
  const origin = useMemo(() => {
    const hostname = app.webHosts?.[0]
    if (!hostname || !/^[a-z0-9][a-z0-9.-]*$/i.test(hostname)) return undefined
    const zone = !isMockRuntime() ? buckyos.getZoneHostName() : 'localhost'
    return `${location.protocol}//${hostname}.${zone}${location.port ? `:${location.port}` : ''}`
  }, [app.webHosts])
  const src = useMemo(() => {
    if (!origin) return undefined
    const path = webAppPath(launch) ?? (request ? undefined : '/')
    if (!path) return undefined
    try {
      const url = new URL(path, origin)
      if (url.origin !== origin) return undefined
      // Older Apps read the nonce from the fragment when their entry has none of its own.
      if (!url.href.includes('#')) url.hash = `bfp=${nonce}`
      return url.href
    } catch { return undefined }
  }, [origin, nonce, request, launch])
  const [requiresTab] = useState(() => !standaloneFrame.inClient && requiresSiteTab(app))
  const { outcome, retry } = useAppLaunch(app.appInstanceId ?? app.id, requiresTab ? undefined : src, `${nonce}/${launch?.requestId ?? ''}`)
  const [failed, setFailed] = useState<typeof outcome>()
  const frameUrl = outcome?.kind === 'ready' && failed !== outcome ? outcome.url : undefined
  const unopenable = !src || outcome?.kind === 'invalid_target'
  const systemDialog = useSystemDialog()
  const zoneDid = useZonePresentation().did
  const accent = useZoneAccent()
  const formFactor = useFormFactor()
  // What the App sets with `frame.setHeader` goes to the shell's title row of this window, and the row's events back.
  const [header, setHeader] = useState<HeaderState>({})
  const { menu: appMenu, ...headerState } = header
  useMobileHeader(formFactor === 'mobile' ? headerState : null, (event) => host.current?.headerEvent(event))
  useWindowMenu(formFactor === 'mobile' ? appMenu ?? [] : [], (id) => host.current?.headerEvent({ kind: 'menu', id }))
  const chromeStore = useWindowChromeStore()
  const windowInsets = useWindowChrome(windowId).insets
  const latest = useRef({ request, themeMode, accent, locale, title, systemDialog, t, zoneDid, formFactor, windowInsets })
  useEffect(() => { latest.current = { request, themeMode, accent, locale, title, systemDialog, t, zoneDid, formFactor, windowInsets } }, [request, themeMode, accent, locale, title, systemDialog, t, zoneDid, formFactor, windowInsets])
  // Another page in this window: the App is asked first, as when the window is closed.
  useEffect(() => {
    if (requested === launch) return
    let live = true
    const leave = async () => {
      if (!host.current?.ready) return true
      try { return await host.current.beforeClose('user') === 'allow' }
      catch { return window.confirm(latest.current.t('webFrame.forceClose')) }
    }
    void leave().then(allowed => { if (live && allowed) setLaunch(requested) })
    return () => { live = false }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once for each launch the window is given
  }, [requested])
  useEffect(() => {
    if (unopenable && request) openPreview({ source: request.source, session: request.session })
  }, [unopenable, request])
  useEffect(() => {
    if (!origin || !windowId || !frameUrl) return
    const { request, themeMode, accent, locale, formFactor, windowInsets } = latest.current
    const zoneHost = currentZoneHost()
    const mobile = formFactor === 'mobile'
    const transfer = frameTransfer({ windowId, app: app.appInstanceId ?? app.id, frame: () => iframe.current })
    // A closed dialog gives the keyboard back to the App. That raises its window (`onBlur` below), so not over one the
    // dialog opened.
    const refocus = () => { if (frontWindow(desktopUIStore.getSnapshot().runtime.windows) === windowId) iframe.current?.focus() }
    const frame = new AppFrameHost({ target: () => iframe.current?.contentWindow ?? null, origin,
      init: { nonce, windowId, theme: { mode: themeMode, accent }, locale, formFactor, launch: request, presentation: 'window', container: getRuntimeEnvironment().container,
        ...(mobile ? { insets: windowInsets } : {}),
        shellCapabilities: ['content.open', 'app.open', 'beforeClose', 'back', SELECT_DIALOG_PATH, SHARE_DIALOG_PATH, APP_INSTALLER_DIALOG_PATH, TRANSFER_CAPABILITY, ...(mobile ? [HEADER_V2_CAPABILITY, HEADER_V3_CAPABILITY] : [])] },
      ...transfer.callbacks,
      onHeader: (next) => setHeader(next),
      onScroll: (scroll) => chromeStore?.scrolled(windowId, scroll),
      onTitle: (title, dirty) => desktopUIStore.updateWindow(windowId, { title: `${dirty ? '● ' : ''}${title}` }),
      onRequestClose: () => desktopUIStore.closeWindow(windowId, true),
      onContentOpen: (next, target, { newWindow, hints }) => {
        const requester = app.appInstanceId ?? app.id
        const req = { source: next.source, session: next.session, origin: { app: requester, windowId }, newWindow }
        if (target === 'preview') openPreview(req)
        else if (target === 'chooser') requestOpenWith({ source: next.source, session: next.session, name: hints.name ?? contentDescriptor(next.source).name ?? '', mediaType: hints.mime, size: hints.size, schema: hints.schema, exclude: requester, origin: req.origin })
        else void openContent(req, hints)
      },
      onAppOpen: ({ zone, ...open }) => {
        const own = !zone || zone === latest.current.zoneDid || zone === zoneHost || zone === `did:web:${zoneHost}`
        return own ? openAppRequest(open) : { ok: false, code: 'unsupported' }
      },
      // The App is untrusted: the path must be on the list, the parameters must pass the dialog's schema, and the
      // name shown as the requester is the system's own. One dialog at a time per window is enforced by the host.
      onSystemDialog: async (path, params) => {
        if (!APP_DIALOGS.has(path)) return { ok: false, code: 'unsupported' }
        if (path === APP_INSTALLER_DIALOG_PATH) {
          // Installing is the system's: the App only names the package (a Zone file) and the kind it expects.
          const launch = readAppInstallerEmbedParams(params)
          if (!launch) return { ok: false, code: 'invalid_params' }
          try { return { ok: true, result: appInstallerEmbedResult(await latest.current.systemDialog.open(APP_INSTALLER_DIALOG_PATH, launch)) } }
          finally { refocus() }
        }
        const caller = { id: app.appInstanceId ?? app.id, name: latest.current.title, app: app.appInstanceId }
        if (path === SHARE_DIALOG_PATH) {
          const share = readAppShareParams(params)
          if (!share) return { ok: false, code: 'invalid_params' }
          let result: ShareDialogResult | undefined
          try { result = await latest.current.systemDialog.open(SHARE_DIALOG_PATH, share, caller) }
          // Handed over: the user goes on in the target's window, which may take a moment to open.
          finally { if (result?.action !== 'handed_off') refocus() }
          return { ok: true, result: appShareResult(result) }
        }
        let pending
        try { pending = latest.current.systemDialog.open(SELECT_DIALOG_PATH, params as SelectDialogParams, caller) }
        catch { return { ok: false, code: 'invalid_params' } }
        try { return { ok: true, result: await pending } }
        finally { refocus() }
      },
    })
    transfer.bind(frame)
    host.current = frame; appFrames.set(windowId, { host: frame, handlerKey: payload?.handlerKey })
    const canLeave = async (reason: 'user' | 'logout' | 'shell' = 'user') => {
      try { return await frame.beforeClose(reason) === 'allow' }
      catch { return window.confirm(latest.current.t('webFrame.forceClose')) }
    }
    const unregister = desktopUIStore.registerCloseGuard(windowId, canLeave)
    let reopening = false
    chromeStore?.setReopen(windowId, async () => {
      if (reopening) return
      reopening = true
      if (await canLeave() && host.current === frame) retry()
      else reopening = false
    })
    return () => {
      chromeStore?.setReopen(windowId, undefined)
      unregister(); appFrames.delete(windowId); frame.dispose(); transfer.dispose(); host.current = undefined; setHeader({})
    }
  }, [origin, frameUrl, windowId, app.id, app.appInstanceId, nonce, payload?.handlerKey, chromeStore, retry])
  const toldInsets = useRef(false)
  useEffect(() => {
    host.current?.update({ formFactor })
    if (formFactor !== 'mobile' && !toldInsets.current) return
    toldInsets.current = formFactor === 'mobile'
    host.current?.setInsets(windowInsets)
  }, [formFactor, windowInsets])
  useEffect(() => { host.current?.update({ theme: { mode: themeMode, accent }, locale }); host.current?.send('frame.themeChanged', { mode: themeMode, accent }); host.current?.send('frame.localeChanged', { locale }) }, [themeMode, accent, locale])
  // A click inside the (cross-origin) iframe never reaches the shell document, so the window
  // container's pointer handling cannot raise this window. What the shell does observe is that
  // its own window loses focus while the iframe element becomes the active element.
  useEffect(() => {
    if (!windowId) return
    const onBlur = () => { if (document.activeElement === iframe.current) desktopUIStore.focusWindow(windowId) }
    window.addEventListener('blur', onBlur)
    return () => window.removeEventListener('blur', onBlur)
  }, [windowId])
  useEffect(() => {
    host.current?.setFocused(frontWindow(runtime.windows) === windowId)
  }, [runtime.windows, windowId, frameUrl])
  useMobileBackHandler(header.back ? () => {
    void host.current?.back().then(handled => { if (!handled && windowId) desktopUIStore.closeWindow(windowId) }).catch(() => { if (windowId) desktopUIStore.closeWindow(windowId) })
  } : null)
  if (!src) return <p>{t('webFrame.unableToOpen', undefined, { app: title })}</p>
  if (requiresTab || (failed && failed === outcome)) {
    return (
      <div role="alert" className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center text-sm">
        <p>{t(requiresTab ? 'webFrame.tabRequired' : 'webFrame.displayFailed', undefined, { app: title })}</p>
        <div className="flex flex-wrap justify-center">
          {!requiresTab && <button type="button" className="min-h-11 px-3 underline" onClick={retry}>{t('common.retry')}</button>}
          {!standaloneFrame.inClient && canOpenSiteTab(app) && <button type="button" className="min-h-11 px-3 underline" onClick={() => openSiteTab(app, { launch })}>{t('filebrowser.menu.openNewTab')}</button>}
        </div>
      </div>
    )
  }
  if (!frameUrl) return <AppLaunchStatus outcome={outcome} title={title} app={app.appInstanceId ?? app.id} onRetry={retry} />
  return <iframe ref={iframe} name={appFrameName(nonce)} className="block h-full w-full border-0" data-testid="web-app-frame" src={frameUrl} title={title} allow="clipboard-read; clipboard-write; fullscreen" onError={() => {
    if (request) openPreview({ source: request.source, session: request.session })
    else setFailed(outcome)
  }} />
}
