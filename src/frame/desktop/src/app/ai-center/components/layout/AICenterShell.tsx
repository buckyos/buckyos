import { useState } from 'react'
import { useMediaQuery } from '@mui/material'
import { Sidebar } from './Sidebar'
import { MobileTabBar } from './MobileTabBar'
import { useAppPath } from '../../../pathContext'
import type { AICenterPage } from './Sidebar'
import '../../ai-center.css'

interface AICenterShellProps {
  initialPage?: AICenterPage
  children: (page: AICenterPage, navigate: (page: AICenterPage) => void) => React.ReactNode
}

export function AICenterShell({ initialPage = 'home', children }: AICenterShellProps) {
  const [currentPage, setCurrentPage] = useState<AICenterPage>(initialPage)
  const isMobile = useMediaQuery('(max-width: 767px)')
  useAppPath(currentPage === 'home' ? '/' : `/${currentPage}`)

  return (
    <div className="aic flex h-full w-full flex-col">
      {isMobile && (
        <MobileTabBar currentPage={currentPage} onNavigate={setCurrentPage} />
      )}
      <div className="flex flex-1 min-h-0">
        {!isMobile && (
          <Sidebar currentPage={currentPage} onNavigate={setCurrentPage} />
        )}
        <main className="min-w-0 flex-1 overflow-y-auto">
          <div
            className={isMobile ? 'px-4 py-4' : 'mx-auto flex min-h-full max-w-[1440px] flex-col px-8 pb-12 pt-6'}
            style={isMobile ? { paddingBottom: 'calc(1rem + env(safe-area-inset-bottom))' } : undefined}
          >
            {children(currentPage, setCurrentPage)}
          </div>
        </main>
      </div>
    </div>
  )
}
