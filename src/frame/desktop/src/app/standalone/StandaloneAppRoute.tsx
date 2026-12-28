/* ── `/app/<id>`: a system app in a page of its own ── */

import { useEffect, useMemo, useState } from 'react'
import { Navigate, useLocation, useParams } from 'react-router-dom'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useMediaQuery } from '@mui/material'
import { desktopUIStore } from '../../models/DesktopUIDataModel'
import { agentGuide } from '../agent-setup/guide'
import { AGENT_GUIDE_APP_ID } from '../agent-setup/model'
import { pathOfLaunch } from '../launchPath'
import { systemAppAddress } from './address'
import { hasStandalonePage } from './catalog'
import { standaloneFrame } from './frame'
import { closeStandalonePage, forwardedAppAddress, openInClient, openStandaloneWindow } from './host'
import { pageLaunch } from './pageLaunch'
import { StandalonePage, SystemAppContent } from './StandalonePage'

const APP_ROUTE = /^\/app\/([^/]+)/

export function StandaloneAppRoute() {
  const { appId = '' } = useParams()
  const location = useLocation()
  const path = `${location.pathname.replace(APP_ROUTE, '') || '/'}${location.search}${location.hash}`
  if (!hasStandalonePage(appId)) return <ForwardedApp appId={appId} path={path} />
  // An app that has a route of its own is shown there.
  if (!APP_ROUTE.test(systemAppAddress(appId))) return <Navigate to={systemAppAddress(appId, path)} replace />
  return appId === AGENT_GUIDE_APP_ID ? <AgentGuidePage /> : <SystemAppPage key={appId} appId={appId} />
}

/** An app without a page of its own: an installed App goes to its own site, any other to the desktop's window. */
function ForwardedApp({ appId, path }: { appId: string; path: string }) {
  useEffect(() => {
    let live = true
    void forwardedAppAddress(appId, path).then((address) => { if (live) window.location.replace(address) })
    return () => { live = false }
  }, [appId, path])
  return (
    <main className="flex h-dvh items-center justify-center bg-[color:var(--cp-bg)]" aria-busy="true">
      <LoadingOrb size={44} />
    </main>
  )
}

function SystemAppPage({ appId }: { appId: string }) {
  const location = useLocation()
  // eslint-disable-next-line react-hooks/exhaustive-deps -- every arrival at an address is a launch
  const launch = useMemo(() => pageLaunch(appId, location), [appId, location.key])
  return (
    <StandalonePage appId={appId} launch={launch} editsAppearance={appId === 'settings'}>
      {({ app, windowId, launch }) => (
        <div className={app.manifest.contentPadding === 'none' ? 'min-h-0 flex-1 overflow-hidden' : 'desktop-scrollbar min-h-0 flex-1 overflow-y-auto p-4 md:p-5'}>
          <SystemAppContent appId={app.id} windowId={windowId} launch={launch} />
        </div>
      )}
    </StandalonePage>
  )
}

/** The Jarvis guide is no app of its own: it goes on to the setup wizard, or to the Agent created with it. */
function AgentGuidePage() {
  const narrow = useMediaQuery('(max-width: 768px)')
  const [formFactor] = useState(narrow ? 'mobile' as const : 'desktop' as const)
  useEffect(() => {
    desktopUIStore.startStandalone({
      appId: AGENT_GUIDE_APP_ID,
      openWindow: (app, request) => {
        if (hasStandalonePage(app.id)) {
          window.location.replace(systemAppAddress(app.id, request.path ?? pathOfLaunch(app, request.launch)))
        } else if (standaloneFrame.inClient) {
          void openInClient(app, request).then((opened) => { if (opened || !request.fallback) closeStandalonePage() })
        } else {
          openStandaloneWindow(app, request)
          closeStandalonePage()
        }
        return app.id
      },
      close: closeStandalonePage,
    }, formFactor)
    const disconnect = standaloneFrame.connect({ beforeClose: () => Promise.resolve(true), back: () => false, ownAppearance: false })
    void agentGuide.open()
    return disconnect
  }, [formFactor])
  return (
    <main className="flex h-dvh items-center justify-center bg-[color:var(--cp-bg)]" data-testid="standalone-agent-guide" aria-busy="true">
      <LoadingOrb size={44} />
    </main>
  )
}
