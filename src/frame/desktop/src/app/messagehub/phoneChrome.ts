/* ── MessageHub under the phone's one title row (proposals/mobile-app-frame/TODO.md T4.2) ──
 *
 * On a phone the host draws the title row: MessageHub gives it the title, the search, the tabs and its menu entries,
 * and keeps its content clear of what the row and the bars at the bottom cover.
 */

import { useWindowMenu } from '../../desktop/windows/MobileNavContext'
import { useStandalonePage } from '../standalone/context'
import type { HeaderMenuItem } from './EntityListHeader'

/** The height the title row (with its second row) covers at the top of the content; 0 on the desktop. */
export const INSET_TOP = 'var(--buckyos-inset-top, 0px)'

/** What covers the bottom of the content: the host's bars, and the screen's safe area in a browser tab of its own
 * (a window and the BuckyOS client already keep the content above it). */
export function useInsetBottom(): string {
  return useStandalonePage()?.container === 'browser'
    ? 'calc(var(--buckyos-inset-bottom, 0px) + env(safe-area-inset-bottom, 0px))'
    : 'var(--buckyos-inset-bottom, 0px)'
}

/** MessageHub's menu entries as this window's part of the title row's "more" menu; a disabled entry is left out. */
export function useHubWindowMenu(items: HeaderMenuItem[]) {
  const enabled = items.filter(item => !item.disabled)
  useWindowMenu(
    enabled.map(item => ({ id: item.key, label: item.label, icon: item.menuIcon, danger: item.danger })),
    id => enabled.find(item => item.key === id)?.onSelect(),
  )
}
