/* ── The mobile title row, as data: what the Desktop's mobile shell and the BuckyOS client draw ──
 *
 * One row per screen, drawn by the host (proposals/mobile-app-frame/TODO.md §2–§4). Its input is the App's
 * `HeaderState` (`buckyos/app-frame`) and what only the host knows; its output says what each zone of the row shows.
 * No React: both hosts render it with their own components.
 */

import type { HeaderMenuItem, HeaderSecondRow, HeaderState } from 'buckyos/app-frame'

/** `immersive` (全面屏, the default) floats over the page; `standard` sits on its own ground above it. */
export type HeaderKind = 'immersive' | 'standard'

export function headerKind(declared: string | undefined | null): HeaderKind {
  return declared === 'standard' ? 'standard' : 'immersive'
}

export interface HeaderContext {
  kind: HeaderKind
  /** Shown when the App gives no title. */
  fallbackTitle: string
  /** The App's main window (not one of the extra windows of a `multi` App): its root page shows the avatar. */
  mainWindow: boolean
  /** The App has a page to go back to (its own Back applies). */
  canGoBack: boolean
  /** Several Zones are signed in: the subtitle starts with this one's name and colour. */
  zone?: { name: string; color?: string } | null
  /** The host's own items of the "more" menu, after the App's. */
  systemMenu?: HeaderMenuItem[]
  /** Whether the row has the minimize button (an App's window; not the home screen). */
  minimize?: boolean
}

export type HeaderLead = 'avatar' | 'back'

export type HeaderMenuEntry =
  | { source: 'app' | 'system'; item: HeaderMenuItem }
  | { source: 'separator' }

export interface HeaderModel {
  kind: HeaderKind
  /** The avatar opens the system taskbar; back goes back in the App, or minimizes when it has nothing to go back to. */
  lead: HeaderLead
  /** Back minimizes: the App has no page to go back to (an extra window at its root). */
  leadMinimizes: boolean
  list: { active: boolean } | null
  title: string
  subtitle: string | null
  zone: { name: string; color?: string } | null
  /** Non-empty: the whole title is a button that opens this menu. */
  titleMenu: HeaderMenuItem[]
  /** The title is a button that only tells the App (`{ kind: 'title' }`), which pulls down its own panel; `open`: the
   * panel is down. It wins over `titleMenu`, which is then empty. */
  titlePanel: { open: boolean } | null
  search: { placeholder: string; value: string } | null
  /** The App's items, a separator, then the host's. Empty: no "more" button. */
  menu: HeaderMenuEntry[]
  minimize: boolean
  secondRow: HeaderSecondRow | null
}

function secondRowOf(row: HeaderState['second_row']): HeaderSecondRow | null {
  if (!row) return null
  if (row.kind === 'address') return row
  return row.items.length ? row : null
}

/** Whether the row has a second row: the host sizes the row and the page's inset by it. */
export function hasSecondRow(header: HeaderState): boolean {
  return secondRowOf(header.second_row) !== null
}

export function menuEntries(app: HeaderMenuItem[], system: HeaderMenuItem[]): HeaderMenuEntry[] {
  const entries: HeaderMenuEntry[] = app.map((item) => ({ source: 'app', item }))
  if (app.length && system.length) entries.push({ source: 'separator' })
  for (const item of system) entries.push({ source: 'system', item })
  return entries
}

export function headerModel(header: HeaderState, context: HeaderContext): HeaderModel {
  const lead: HeaderLead = context.canGoBack || !context.mainWindow ? 'back' : 'avatar'
  return {
    kind: context.kind,
    lead,
    leadMinimizes: lead === 'back' && !context.canGoBack,
    list: header.list ? { active: header.list.active === true } : null,
    title: header.title?.trim() || context.fallbackTitle,
    subtitle: header.subtitle?.trim() || null,
    zone: context.zone ?? null,
    titleMenu: header.title_panel ? [] : header.title_menu ?? [],
    titlePanel: header.title_panel ? { open: header.title_panel.open === true } : null,
    search: header.search ? { placeholder: header.search.placeholder ?? '', value: header.search.value ?? '' } : null,
    menu: menuEntries(header.menu ?? [], context.systemMenu ?? []),
    minimize: context.minimize !== false,
    secondRow: secondRowOf(header.second_row),
  }
}

/** A menu picture a page may load: only one that came with the message, not the address of one. */
export function menuImage(icon: string | undefined): string | null {
  return icon && /^data:image\//i.test(icon) ? icon : null
}

/** Merges what an App sets into what it set before: a field left out keeps its value. */
export function mergeHeader(current: HeaderState, next: HeaderState): HeaderState {
  return { ...current, ...next }
}
