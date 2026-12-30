import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { ANONYMOUS_IDENTITY, buckyos, RuntimeType, type CurrentIdentity } from 'buckyos'
import 'swiper/css'
import 'swiper/css/pagination'
import 'react-grid-layout/css/styles.css'
import './index.css'
import App from './App.tsx'
import { consumePendingSiteDataReset } from './app/settings/siteDataReset'
import { isMockRuntime } from './runtime'
import { browserLocale } from '../../../apps/shared/locale'
import { dictionaries, localeDictionary } from './i18n/dictionaries'
import { savedLocale, showTextLocale } from './i18n/language'
import { isPublicRoute } from './publicRoutes'
import { acceptEmbedder } from './components/conversation/embed/origin'
import { ConversationEmbedHost, CONVERSATION_EMBED_PATH, PREVIEW_EMBED_PATH, SELECT_EMBED_PATH, SHARE_EMBED_PATH } from 'buckyos/app-frame'
import { isPortalRoot } from './app/homestation/links'
import { registerDesktopServiceWorker } from './serviceWorker'
import { setPresentationViewer } from './presentation/zone'
import { redirectToDesktopLogin } from './auth/loginRedirect'
import { setBootIdentity } from './sso/identity'

function viewerKey(identity: CurrentIdentity): string | null {
  if (identity.kind === 'account') return identity.user_id
  if (identity.kind === 'external') return identity.did
  return null
}

const isPreviewEmbedRoute = (pathname: string) => pathname.replace(/\/+$/, '') === PREVIEW_EMBED_PATH
const isSelectEmbedRoute = (pathname: string) => pathname.replace(/\/+$/, '') === SELECT_EMBED_PATH
const isShareEmbedRoute = (pathname: string) => pathname.replace(/\/+$/, '') === SHARE_EMBED_PATH
const isConversationEmbedRoute = (pathname: string) => pathname.replace(/\/+$/, '') === CONVERSATION_EMBED_PATH
const isAppInstallerEmbedRoute = (pathname: string) => pathname.replace(/\/+$/, '') === '/embed/sysdlg/app_installer'

async function bootstrap() {
  const didRedirect = await consumePendingSiteDataReset()
  if (didRedirect) {
    return
  }

  // Login-optional internal pages (see publicRoutes.ts) skip the sign-in
  // gate so they remain reachable in a logged-out state; so does `/` on the
  // zone's short hosts, which opens the default HomeStation feed. A signed-in
  // viewer is still recognised there. The identity (account, External DID or
  // nobody) comes from the session refresh, never from a cached account.
  const optional = isPublicRoute(window.location.pathname) || isPortalRoot()
  let identity: CurrentIdentity
  if (!isMockRuntime()) {
    console.log('[bootstrap] initBuckyOS starting...')
    // Behind the Vite zone proxy (VITE_ZONE_PROXY) the dev origin *is* the
    // zone host: every /kapi, /sso_* and /ndm call is forwarded to the real
    // gateway. Passing the config skips the SDK's host discovery, which would
    // otherwise probe unreachable parent hosts of 127.0.0.1.
    if (import.meta.env.VITE_ZONE_PROXY) {
      await buckyos.initBuckyOS('control-panel', {
        appId: 'control-panel',
        zoneHost: window.location.host,
        defaultProtocol: `${window.location.protocol}//`,
        runtimeType: RuntimeType.Browser,
      })
    } else {
      await buckyos.initBuckyOS('control-panel')
    }
    console.log('[bootstrap] initBuckyOS done')
    identity = optional
      ? await buckyos.getCurrentIdentity().catch(() => ANONYMOUS_IDENTITY)
      : await buckyos.getCurrentIdentity()
    console.log('[bootstrap] identity:', identity.kind)
    if (identity.kind !== 'anonymous') {
      setPresentationViewer(viewerKey(identity))
    }
  } else {
    // The mock runtime's session lives in its in-browser control panel.
    const { mockCurrentIdentity } = await import('./api/control_panel_mock.ts')
    identity = mockCurrentIdentity()
    const { exposeMockZoneFiles } = await import('./app/filebrowser/mock/content')
    exposeMockZoneFiles()
  }
  if (!optional && identity.kind === 'anonymous') {
    console.log('[bootstrap] no active session, redirect to login')
    if (isConversationEmbedRoute(window.location.pathname)) ConversationEmbedHost.loginRequired(acceptEmbedder)
    redirectToDesktopLogin()
    return
  }
  setBootIdentity(identity)

  // An App shows the system Preview inside its own UI: only the component, without the Desktop shell.
  if (isPreviewEmbedRoute(window.location.pathname)) {
    const { PreviewEmbedApp } = await import('./app/preview/embed/PreviewEmbedApp')
    createRoot(document.getElementById('root')!).render(
      <StrictMode>
        <PreviewEmbedApp />
      </StrictMode>,
    )
    return
  }

  // A standalone App tab frames the system file picker over itself: only the dialog, without the Desktop shell.
  if (isSelectEmbedRoute(window.location.pathname)) {
    const { SelectEmbedApp } = await import('./sysdlg/select/SelectEmbedApp')
    createRoot(document.getElementById('root')!).render(
      <StrictMode>
        <SelectEmbedApp />
      </StrictMode>,
    )
    return
  }

  // A standalone App tab frames the system share dialog over itself: only the dialog, without the Desktop shell.
  if (isShareEmbedRoute(window.location.pathname)) {
    const { ShareEmbedApp } = await import('./sysdlg/share/ShareEmbedApp')
    createRoot(document.getElementById('root')!).render(
      <StrictMode>
        <ShareEmbedApp />
      </StrictMode>,
    )
    return
  }

  // A standalone App tab frames the system installer dialog over itself: only the dialog, without the Desktop shell.
  if (isAppInstallerEmbedRoute(window.location.pathname)) {
    const { AppInstallerEmbedApp } = await import('./sysdlg/app_installer/AppInstallerEmbedApp')
    createRoot(document.getElementById('root')!).render(
      <StrictMode>
        <AppInstallerEmbedApp />
      </StrictMode>,
    )
    return
  }

  // An App shows a conversation with the user's Agent inside its own page: only the conversation, without the Desktop shell.
  if (isConversationEmbedRoute(window.location.pathname)) {
    const { ConversationEmbedApp } = await import('./components/conversation/embed/ConversationEmbedApp')
    createRoot(document.getElementById('root')!).render(
      <StrictMode>
        <ConversationEmbedApp />
      </StrictMode>,
    )
    return
  }

  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  )
}

function renderBootstrapFailure(error: unknown) {
  const root = document.getElementById('root')
  if (!root) return
  const message = error instanceof Error ? error.message : String(error)
  root.replaceChildren()
  const panel = document.createElement('div')
  panel.setAttribute('role', 'alert')
  panel.style.cssText =
    'max-width:32rem;margin:15vh auto 0;padding:1.5rem;font:14px/1.6 system-ui,sans-serif;'
  const title = document.createElement('p')
  title.style.cssText = 'font-size:1.25rem;font-weight:600;margin:0 0 .5rem'
  title.textContent = dictionaries.en['shell.bootstrapFailed']
  const body = document.createElement('p')
  body.style.margin = '0 0 1rem'
  body.textContent = message
  const retry = document.createElement('button')
  retry.type = 'button'
  retry.textContent = dictionaries.en['common.retry']
  retry.style.cssText = 'padding:.5rem 1rem;font:inherit;cursor:pointer'
  retry.addEventListener('click', () => window.location.reload())
  panel.append(title, body, retry)
  root.append(panel)

  const locale = savedLocale() ?? browserLocale()
  void Promise.resolve(localeDictionary(locale)).then(table => {
    title.textContent = table['shell.bootstrapFailed']
    retry.textContent = table['common.retry']
    showTextLocale(locale)
  }).catch(() => { /* The English recovery controls are available offline. */ })
}

// Application resources for a cold start without the network (production builds only).
registerDesktopServiceWorker()

// Without this, any rejection during bootstrap (SDK host discovery, site
// data reset, session refresh) leaves a permanently blank page with the
// error only in the console.
bootstrap().catch((error) => {
  console.error('[bootstrap] failed:', error)
  renderBootstrapFailure(error)
})
