import { useEffect, useRef } from 'react'
import { useI18n } from '../../../../i18n/provider'
import { useNavItems, type AICenterPage } from './nav'

interface MobileTabBarProps {
  currentPage: AICenterPage
  onNavigate: (page: AICenterPage) => void
}

export function MobileTabBar({ currentPage, onNavigate }: MobileTabBarProps) {
  const { t } = useI18n()
  const tabs = useNavItems()
  const activePage = currentPage === 'providers/add' ? 'providers' : currentPage
  const bar = useRef<HTMLDivElement>(null)

  useEffect(() => {
    bar.current?.querySelector<HTMLElement>('[aria-current="page"]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [activePage])

  return (
    <div
      ref={bar}
      className="flex shrink-0 overflow-x-auto px-1"
      style={{ borderBottom: '1px solid var(--aic-line)', scrollbarWidth: 'none' }}
    >
      {tabs.map((tab) => {
        const active = activePage === tab.key
        return (
          <button
            key={tab.key}
            type="button"
            onClick={() => onNavigate(tab.key)}
            aria-current={active ? 'page' : undefined}
            className="aic-tabbar-item"
          >
            <tab.icon size={16} strokeWidth={1.5} />
            <span>{t(tab.labelKey, tab.label)}</span>
          </button>
        )
      })}
    </div>
  )
}
