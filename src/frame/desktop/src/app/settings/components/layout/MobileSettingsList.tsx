import type { CSSProperties } from 'react'
import type { SettingsPage } from './navigation'
import { SettingsNavigationPanel } from './SettingsNavigationPanel'

interface MobileSettingsListProps {
  /** What the title row's search holds; the list has no search box of its own. */
  query: string
  onNavigate: (page: SettingsPage) => void
  style?: CSSProperties
}

export function MobileSettingsList({ query, onNavigate, style }: MobileSettingsListProps) {
  return (
    <div className="px-4 pb-4" style={style}>
      <SettingsNavigationPanel query={query} onNavigate={onNavigate} />
    </div>
  )
}
