import { useCallback, useRef, useState } from 'react'
import { Sidebar } from './Sidebar'
import { MobileSettingsList } from './MobileSettingsList'
import { useAppScrollContainer, useMobileBackHandler, useMobileHeader } from '../../../../desktop/windows/MobileNavContext'
import { useFormFactor } from '../../../../models/DesktopUIDataModel'
import { useI18n } from '../../../../i18n/provider'
import { useAppPath } from '../../../pathContext'
import { getSettingsPageDefinition, type SettingsPage } from './navigation'

interface SettingsShellProps {
  initialPage?: SettingsPage
  children: (page: SettingsPage, navigate: (page: SettingsPage) => void) => React.ReactNode
}

/** Below the phone's floating title row: the scroller's own top padding, so the content scrolls under the row. */
const mobileTop = { paddingTop: 'calc(var(--buckyos-inset-top, 0px) + 8px)' }

export function SettingsShell({ initialPage, children }: SettingsShellProps) {
  const { t } = useI18n()
  const [currentPage, setCurrentPage] = useState<SettingsPage | null>(initialPage ?? null)
  // The phone's search of the list is the title row's; it stays while a page is open.
  const [query, setQuery] = useState('')
  const isMobile = useFormFactor() === 'mobile'
  const scroller = useRef<HTMLElement | null>(null)
  const setScroller = useCallback((element: HTMLElement | null) => { scroller.current = element }, [])

  // Mobile: null = show list, non-null = show detail page
  // Desktop: always show a page (default to 'general')
  const activePage = isMobile ? currentPage : (currentPage ?? 'general')

  const handleNavigate = (page: SettingsPage) => setCurrentPage(page)
  const handleBack = useCallback(() => setCurrentPage(null), [])

  // The phone's title row: Back and the page's name on a page, the search on the list.
  useMobileBackHandler(isMobile && activePage !== null ? handleBack : null)
  const page = isMobile && activePage !== null ? getSettingsPageDefinition(activePage) : null
  useMobileHeader(
    !isMobile ? null
      : page ? { title: t(page.labelKey, page.label) }
        : { search: { placeholder: t('settings.searchPlaceholder', 'Search settings'), value: query } },
    (event) => { if (event.kind === 'search') setQuery(event.value ?? '') },
  )
  useAppScrollContainer(scroller)
  useAppPath(currentPage ? `/${currentPage}` : '/')

  return (
    <div className="flex flex-col h-full w-full" style={{ background: 'var(--cp-bg)' }}>
      {isMobile ? (
        activePage === null ? (
          <div ref={setScroller} className="flex-1 overflow-y-auto" data-testid="settings-mobile-list">
            <MobileSettingsList query={query} onNavigate={handleNavigate} style={mobileTop} />
          </div>
        ) : (
          <main ref={setScroller} className="flex-1 overflow-y-auto">
            <div className="px-4 pb-5" style={mobileTop}>
              {children(activePage, handleNavigate)}
            </div>
          </main>
        )
      ) : (
        <div className="flex flex-1 min-h-0">
          <Sidebar currentPage={activePage!} onNavigate={handleNavigate} />
          <main
            className="flex-1 overflow-y-auto"
            style={{ background: 'var(--cp-bg)' }}
          >
            <div className="px-6 py-5 max-w-4xl">
              {children(activePage!, handleNavigate)}
            </div>
          </main>
        </div>
      )}
    </div>
  )
}
