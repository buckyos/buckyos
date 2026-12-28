/* ── AppService – app panel entry point ── */

import { AppServiceShell } from './components/layout/AppServiceShell'
import type { AppServiceNav } from './components/layout/navigation'
import { HomePage } from './pages/HomePage'
import { DetailPage } from './pages/DetailPage'
import { InstallWizard } from './pages/InstallWizard'
import { ShelfPage } from './pages/ShelfPage'
import {
  AppServiceStoreProvider,
} from './hooks/use-app-service-store'
import {
  APP_INSTALLER_DIALOG_PATH,
  useSystemDialog,
  type AppInstallerDialogParams,
} from '../../sysdlg'
import type { AppContentLoaderProps } from '../types'
import { appServiceLaunchSchema } from './launch'

function PageRouter({
  nav,
  onNavigate,
}: {
  nav: AppServiceNav
  onNavigate: (nav: AppServiceNav) => void
}) {
  const systemDialog = useSystemDialog()

  const openAppInstaller = async (params: AppInstallerDialogParams) => {
    const result = await systemDialog.open(APP_INSTALLER_DIALOG_PATH, params)
    if (!result) return

    switch (result.action) {
      case 'background':
        onNavigate({ page: 'home' })
        return
      case 'change-source':
        onNavigate({ page: 'install' })
        return
      case 'view-app':
        onNavigate({ page: 'detail', serviceId: result.serviceId })
        return
      case 'close':
        onNavigate({ page: 'home' })
    }
  }

  switch (nav.page) {
    case 'detail':
      return nav.serviceId ? (
        <DetailPage serviceId={nav.serviceId} onNavigate={onNavigate} />
      ) : (
        <HomePage onNavigate={onNavigate} onOpenInstaller={openAppInstaller} />
      )
    case 'install':
      return <InstallWizard onNavigate={onNavigate} onOpenInstaller={openAppInstaller} />
    case 'shelf':
      return <ShelfPage onNavigate={onNavigate} />
    case 'home':
    default:
      return <HomePage onNavigate={onNavigate} onOpenInstaller={openAppInstaller} />
  }
}

export function AppServiceAppPanel({ launch }: AppContentLoaderProps) {
  const parsed = appServiceLaunchSchema.safeParse(launch?.payload)
  return (
    <AppServiceStoreProvider>
      <AppServiceShell key={launch?.requestId ?? 'default'} initialNav={parsed.success ? parsed.data : undefined}>
        {(nav, navigate) => <PageRouter nav={nav} onNavigate={navigate} />}
      </AppServiceShell>
    </AppServiceStoreProvider>
  )
}
