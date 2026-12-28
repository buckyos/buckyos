import { useState } from 'react'
import { Sidebar } from './Sidebar'
import { useNavItems } from './nav'
import { useI18n } from '../../../../i18n/provider'
import { useFormFactor } from '../../../../models/DesktopUIDataModel'
import { useMobileHeader } from '../../../../desktop/windows/MobileNavContext'
import { useAppPath } from '../../../pathContext'
import type { AICenterPage } from './Sidebar'
import '../../ai-center.css'

interface AICenterShellProps {
  initialPage?: AICenterPage
  children: (page: AICenterPage, navigate: (page: AICenterPage) => void) => React.ReactNode
}

export function AICenterShell({ initialPage = 'home', children }: AICenterShellProps) {
  const { t } = useI18n()
  const [currentPage, setCurrentPage] = useState<AICenterPage>(initialPage)
  const isMobile = useFormFactor() === 'mobile'
  const navItems = useNavItems()
  useAppPath(currentPage === 'home' ? '/' : `/${currentPage}`)

  // On a phone the pages are the title row's second row; a detail page (and the add wizard) takes it away.
  const activePage = currentPage === 'providers/add' ? 'providers' : currentPage
  useMobileHeader(isMobile ? {
    second_row: currentPage === 'providers/add' ? null : {
      kind: 'tabs',
      items: navItems.map((item) => ({ id: item.key, label: t(item.labelKey, item.label), active: activePage === item.key })),
    },
  } : null, (event) => {
    const page = navItems.find((item) => item.key === event.id)?.key
    if (event.kind === 'item' && page) setCurrentPage(page)
  })

  return (
    <div className="aic relative flex h-full w-full flex-col">
      <div className="flex flex-1 min-h-0">
        {!isMobile && (
          <Sidebar currentPage={currentPage} onNavigate={setCurrentPage} />
        )}
        <main className="min-w-0 flex-1 overflow-y-auto">
          <div
            className={isMobile ? 'px-4 py-4' : 'mx-auto flex min-h-full max-w-[1440px] flex-col px-8 pb-12 pt-6'}
            style={isMobile ? { paddingBottom: 'calc(1rem + var(--buckyos-inset-bottom, 0px))' } : undefined}
          >
            {children(currentPage, setCurrentPage)}
          </div>
        </main>
      </div>
    </div>
  )
}
