import { useI18n } from '../../../../i18n/provider'
import { useNavItems, type AICenterPage } from './nav'

export type { AICenterPage }

interface SidebarProps {
  currentPage: AICenterPage
  onNavigate: (page: AICenterPage) => void
}

export function Sidebar({ currentPage, onNavigate }: SidebarProps) {
  const { t } = useI18n()
  const items = useNavItems()

  const activePage = currentPage === 'providers/add' ? 'providers' : currentPage

  return (
    <nav
      className="flex h-full w-60 shrink-0 flex-col gap-0.5 overflow-y-auto px-3 pb-4 pt-4"
      style={{ borderRight: '1px solid var(--aic-line)', background: 'var(--cp-bg)' }}
    >
      <div className="mb-3 px-2.5 text-[15px] font-medium leading-5" style={{ color: 'var(--cp-text)' }}>
        {t('aiCenter.title', 'AI Center')}
      </div>
      {items.map((item) => {
        const active = activePage === item.key
        return (
          <button
            key={item.key}
            type="button"
            onClick={() => onNavigate(item.key)}
            aria-current={active ? 'page' : undefined}
            className="aic-nav-item"
          >
            <item.icon size={16} strokeWidth={1.5} className="shrink-0" />
            <span className="truncate">{t(item.labelKey, item.label)}</span>
          </button>
        )
      })}
    </nav>
  )
}
