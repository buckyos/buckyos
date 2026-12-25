import { lazy, Suspense, useSyncExternalStore, type ReactNode } from 'react'
import { Navigate, RouterProvider, createBrowserRouter, type RouteObject } from 'react-router-dom'
import { SWRConfig, type SWRConfiguration } from 'swr'
import { onZoneRecovered } from './api/zone_link'
import { LoadFailure } from './components/LoadBoundary'
import { DesktopBackground } from './desktop/DesktopBackground'
import {
  DesktopBackgroundProvider,
  useDesktopBackground,
} from './desktop/DesktopBackgroundProvider'
import { I18nProvider } from './i18n/provider'
import { PrototypeThemeProvider } from './theme/provider'
import { DesktopRoute } from './desktop/DesktopRoute'
import { isPortalRoot } from './app/homestation/links'
import { standaloneFrame } from './app/standalone/frame'
import { SITE_LAUNCH_PATH } from './app/standalone/host'
import { useDocumentBrand } from './presentation/documentHead'
import { useZonePresentation } from './presentation/zone'
import { getBootIdentity, usesRestrictedShell } from './sso/identity'

// Standalone routes are code-split like the app panels: a visitor of `/`
// should not download MessageHub / HomeStation / TaskCenter / the installer
// up front, and a visitor of `/messagehub` should not download the desktop.
const LoginPage = lazy(() => import('./auth/LoginPage'))
const HomeStationRoute = lazy(() =>
  import('./app/homestation/HomeStationRoute').then((m) => ({ default: m.HomeStationRoute })),
)
const HomeStationPortalRoute = lazy(() =>
  import('./app/homestation/HomeStationPortalRoute').then((m) => ({ default: m.HomeStationPortalRoute })),
)

const portalRoute = (
  <Suspense fallback={null}>
    <HomeStationPortalRoute />
  </Suspense>
)
const MessageHubRoute = lazy(() =>
  import('./app/messagehub/MessageHubRoute').then((m) => ({ default: m.MessageHubRoute })),
)
const MessageHubGuestRoute = lazy(() =>
  import('./app/messagehub/guest/GuestRoute').then((m) => ({ default: m.MessageHubGuestRoute })),
)
// AI Workspace pages load with the current language's text (its table is a chunk of its own; app/aiworkspace/i18n.ts)
const aiwsText = () => import('./app/aiworkspace/i18n').then((m) => m.loadAiwsLocale())
const AIWorkspaceRoute = lazy(() =>
  Promise.all([import('./app/aiworkspace/AIWorkspaceRoute'), aiwsText()]).then(([m]) => ({ default: m.AIWorkspaceRoute })),
)
const PrompterRoute = lazy(() =>
  Promise.all([import('./app/aiworkspace/presentation/PrompterRoute'), aiwsText()]).then(([m]) => ({ default: m.PrompterRoute })),
)
const TaskCenterRoute = lazy(() =>
  import('./app/task-center/TaskCenterRoute').then((m) => ({ default: m.TaskCenterRoute })),
)
const StandaloneAppRoute = lazy(() =>
  import('./app/standalone/StandaloneAppRoute').then((m) => ({ default: m.StandaloneAppRoute })),
)
const SiteLaunchPage = lazy(() => import('./app/standalone/SiteLaunchPage'))
const UserProfileRoute = lazy(() =>
  import('./userprofile').then((m) => ({ default: m.UserProfileRoute })),
)
const IntentRoute = lazy(() => import('./sysdlg/IntentRoute'))
const RestrictedHome = lazy(() =>
  import('./sso/RestrictedHome').then((m) => ({ default: m.RestrictedHome })),
)
const SsoSharePage = lazy(() => import('./sso/SharePage'))
const SsoEntryPage = lazy(() =>
  import('./sso/EntryPage').then((m) => ({ default: m.EntryPage })),
)
const SsoInvitePage = lazy(() =>
  import('./sso/InvitePage').then((m) => ({ default: m.InvitePage })),
)
const SsoFederatePage = lazy(() =>
  import('./sso/FederatePage').then((m) => ({ default: m.FederatePage })),
)
const UserInvitePage = lazy(() =>
  import('./sso/UserInvitePage').then((m) => ({ default: m.UserInvitePage })),
)

function RootRoute() {
  return usesRestrictedShell(getBootIdentity()) ? (
    <Suspense fallback={null}>
      <RestrictedHome />
    </Suspense>
  ) : (
    <DesktopRoute />
  )
}

/** A system app in a page of its own; a session that does not get the desktop gets its restricted shell here as well. */
function AppRoute({ children }: { children: ReactNode }) {
  return (
    <Suspense fallback={null}>
      {usesRestrictedShell(getBootIdentity()) ? <RestrictedHome /> : children}
    </Suspense>
  )
}

const routes: RouteObject[] = [
  {
    path: '/',
    // `www.<zone>/` and `homestation.<zone>/` open the zone's default HomeStation feed.
    element: isPortalRoot() ? portalRoute : <RootRoute />,
  },
  {
    path: '/login',
    element: (
      <Suspense fallback={null}>
        <LoginPage />
      </Suspense>
    ),
  },
  {
    path: '/homestation',
    element: (
      <Suspense fallback={null}>
        <HomeStationRoute />
      </Suspense>
    ),
  },
  // A user's home feed (`~zone`: the zone feed) and one of its posts: public, login optional.
  { path: '/homestation/:feed', element: portalRoute },
  { path: '/homestation/:feed/:key', element: portalRoute },
  {
    path: '/messagehub',
    element: (
      <Suspense fallback={null}>
        <MessageHubRoute />
      </Suspense>
    ),
  },
  {
    // a Session Only visitor's group Sessions (SSO-12): login optional, signs in through the group's entry
    path: '/messagehub/guest',
    element: (
      <Suspense fallback={null}>
        <MessageHubGuestRoute />
      </Suspense>
    ),
  },
  {
    // the signed-in user's workspace list; a workspace itself lives on its own origin (AI Workspace T4-8)
    path: '/workspace',
    element: (
      <Suspense fallback={null}>
        <AIWorkspaceRoute />
      </Suspense>
    ),
  },
  {
    // the prompter link of a show (AI Workspace 第三期规划 §11): works without signing in
    path: '/workspace/:workspaceId/show/:showId',
    element: (
      <Suspense fallback={null}>
        <PrompterRoute />
      </Suspense>
    ),
  },
  {
    path: '/taskcenter',
    element: (
      <Suspense fallback={null}>
        <TaskCenterRoute />
      </Suspense>
    ),
  },
  { path: '/app/:appId/*', element: <AppRoute><StandaloneAppRoute /></AppRoute> },
  { path: SITE_LAUNCH_PATH, element: <AppRoute><SiteLaunchPage /></AppRoute> },
  {
    path: '/userprofile',
    element: (
      <Suspense fallback={null}>
        <UserProfileRoute />
      </Suspense>
    ),
  },
  { path: '/sso/share/:inviteId', element: <Suspense fallback={null}><SsoSharePage /></Suspense> },
  {
    path: '/sso/entry',
    element: (
      <Suspense fallback={null}>
        <SsoEntryPage />
      </Suspense>
    ),
  },
  {
    path: '/sso/invite/:inviteId',
    element: (
      <Suspense fallback={null}>
        <SsoInvitePage />
      </Suspense>
    ),
  },
  {
    path: '/users/invite/:inviteId',
    element: (
      <Suspense fallback={null}>
        <UserInvitePage />
      </Suspense>
    ),
  },
  {
    path: '/sso/federate',
    element: (
      <Suspense fallback={null}>
        <SsoFederatePage />
      </Suspense>
    ),
  },
  {
    path: '/sysdlg/saveas',
    element: (
      <Suspense fallback={null}>
        <IntentRoute action="file.saveas" />
      </Suspense>
    ),
  },
  {
    path: '/sysdlg/app_installer',
    element: (
      <Suspense fallback={null}>
        <IntentRoute action="app.install" />
      </Suspense>
    ),
  },
  {
    path: '*',
    element: <Navigate to="/" replace />,
  },
]

const router = createBrowserRouter([{
  errorElement: <main className="h-dvh bg-[color:var(--cp-bg)]"><LoadFailure /></main>,
  children: routes,
}])

/** Every page shows the Zone's name and icon in the browser tab. */
function ZoneBrand() {
  const zone = useZonePresentation()
  useDocumentBrand(zone.status === 'loading' ? undefined : zone.title, zone.icons[0])
  return null
}

function AppShell() {
  const { background } = useDesktopBackground()

  return (
    <>
      <ZoneBrand />
      <DesktopBackground
        wallpaper={background.wallpaper}
        pageCount={background.pageCount}
      />
      <RouterProvider router={router} />
    </>
  )
}

const SWR_RETRY_MAX_MS = 30_000

const swrConfig: SWRConfiguration = {
  provider: () => new Map(),
  isOnline: () => true,
  initReconnect: onZoneRecovered,
  onErrorRetry: (_error, _key, config, revalidate, options) => {
    const delay = Math.min(config.errorRetryInterval * 2 ** (options.retryCount - 1), SWR_RETRY_MAX_MS)
    setTimeout(() => void revalidate(options), delay)
  },
}

function App() {
  const appearance = useSyncExternalStore(standaloneFrame.subscribe, standaloneFrame.getAppearance)
  return (
    <PrototypeThemeProvider mode={appearance?.theme}>
      <I18nProvider locale={appearance?.locale}>
        <DesktopBackgroundProvider>
          <SWRConfig value={swrConfig}>
            <AppShell />
          </SWRConfig>
        </DesktopBackgroundProvider>
      </I18nProvider>
    </PrototypeThemeProvider>
  )
}

export default App
