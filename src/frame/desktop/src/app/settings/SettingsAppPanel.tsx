import type { AppContentLoaderProps } from '../types'
import { SettingsStoreContext } from './hooks/use-settings-store'
import { globalSettingsStore } from './data/store'
import { SettingsShell } from './components/layout/SettingsShell'
import { AGENT_RUNTIMES_SETTINGS_PAGE, type SettingsPage } from './components/layout/navigation'
import { settingsLaunchSchema } from './launch'
import { AgentRuntimesPage } from './pages/AgentRuntimesPage'
import { GeneralPage } from './pages/GeneralPage'
import { AppearancePage } from './pages/AppearancePage'
import { ClusterManagerPage } from './pages/ClusterManagerPage'
import { ExtToolsPage } from './pages/ExtToolsPage'
import { NotificationsPage } from './pages/NotificationsPage'
import { PrivacyPage } from './pages/PrivacyPage'
import { FilePermissionsPage } from './pages/FilePermissionsPage'
import { DeveloperModePage } from './pages/DeveloperModePage'
import { ZonePage } from './pages/ZonePage'
import { SsoPage } from './pages/SsoPage'
import { ConfigFeedPage } from './pages/ConfigFeedPage'
import { StoragePage } from './pages/StoragePage'

function PageRouter({ page, appProps }: { page: SettingsPage; appProps: AppContentLoaderProps }) {
  switch (page) {
    case 'general':
      return <GeneralPage />
    case 'storage':
      return <StoragePage />
    case 'appearance':
      return <AppearancePage appProps={appProps} />
    case 'notifications':
      return <NotificationsPage />
    case 'zone':
      return <ZonePage />
    case 'cluster':
      return <ClusterManagerPage />
    case AGENT_RUNTIMES_SETTINGS_PAGE:
      return <AgentRuntimesPage />
    case 'ext-tools':
      return <ExtToolsPage />
    case 'privacy':
      return <PrivacyPage />
    case 'file-permissions':
      return <FilePermissionsPage />
    case 'sso':
      return <SsoPage />
    case 'config-feed':
      return <ConfigFeedPage />
    case 'developer':
      return <DeveloperModePage />
    default:
      return <GeneralPage />
  }
}

export function SettingsAppPanel(props: AppContentLoaderProps) {
  const launch = settingsLaunchSchema.safeParse(props.launch?.payload)
  return (
    <SettingsStoreContext.Provider value={globalSettingsStore}>
      <SettingsShell key={props.launch?.requestId ?? 'default'} initialPage={launch.success ? launch.data.page : undefined}>
        {(page) => <PageRouter page={page} appProps={props} />}
      </SettingsShell>
    </SettingsStoreContext.Provider>
  )
}
