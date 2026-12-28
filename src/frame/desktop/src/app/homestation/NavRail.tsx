import clsx from 'clsx'
import { AtSign, Bookmark, Clock, FilePen, Filter, Home, Inbox, Menu as MenuIcon, Plus, Rss, ScrollText, Search, Send, User, Waypoints } from 'lucide-react'
import { useLayoutEffect, useRef, useState } from 'react'
import { useI18n } from '../../i18n/provider'
import { footerMetrics } from '@buckyos/desktop-shared/appframe/metrics'
import { useHsNav, type HsPage } from './navContext'
import { useStoreSelector } from './store/context'
import type { HomeStationStore } from './store/types'
import { Menu, type MenuItemSpec } from './ui/Popover'

const selectSync = (store: HomeStationStore) => store.peekSyncStatus()

interface NavProps {
  searchOpen: boolean
  onSearch: () => void
}

function currentName(page: HsPage) {
  if (page.name === 'detail' || page.name === 'versions' || page.name === 'thread' || page.name === 'thread-wizard' || page.name === 'source') return 'feed'
  if (page.name === 'saved') return `saved:${page.kind}`
  return page.name
}

function useMoreItems() {
  const { t } = useI18n()
  const nav = useHsNav()
  const current = currentName(nav.page)
  const entries: { page: HsPage; key: string; label: string; icon: React.ReactNode; testId: string }[] = [
    { page: { name: 'published' }, key: 'published', label: t('homestation.nav.published', 'My publications'), icon: <Send size={16} />, testId: 'hs-nav-published' },
    { page: { name: 'saved', kind: 'bookmark' }, key: 'saved:bookmark', label: t('homestation.nav.bookmarks', 'Bookmarks'), icon: <Bookmark size={16} />, testId: 'hs-nav-bookmarks' },
    { page: { name: 'saved', kind: 'read_later' }, key: 'saved:read_later', label: t('homestation.nav.readLater', 'Read later'), icon: <Clock size={16} />, testId: 'hs-nav-read-later' },
    { page: { name: 'drafts' }, key: 'drafts', label: t('homestation.nav.drafts', 'Drafts'), icon: <FilePen size={16} />, testId: 'hs-nav-drafts' },
    { page: { name: 'mentions' }, key: 'mentions', label: t('homestation.nav.mentions', 'Mentions'), icon: <AtSign size={16} />, testId: 'hs-nav-mentions' },
    { page: { name: 'sources' }, key: 'sources', label: t('homestation.nav.sources', 'Sources'), icon: <Rss size={16} />, testId: 'hs-nav-sources' },
    { page: { name: 'prefs' }, key: 'prefs', label: t('homestation.nav.prefsShort', 'Filters & hidden'), icon: <Filter size={16} />, testId: 'hs-nav-prefs' },
    { page: { name: 'terms' }, key: 'terms', label: t('homestation.nav.terms', 'Publishing agreement'), icon: <ScrollText size={16} />, testId: 'hs-nav-terms' },
  ]
  const items: MenuItemSpec[] = entries.map(entry => ({
    id: entry.key,
    label: entry.label,
    icon: entry.icon,
    current: current === entry.key,
    testId: entry.testId,
    onSelect: () => nav.navigate(entry.page, { reset: true }),
  }))
  return { items, active: entries.some(entry => entry.key === current) }
}

function RailButton({ label, current, pressed, onClick, testId, dot, className, children }: { label: string; current?: boolean; pressed?: boolean; onClick: () => void; testId: string; dot?: boolean; className?: string; children: React.ReactNode }) {
  return (
    <button
      type="button"
      className={clsx('hs-rail-btn', className)}
      title={label}
      aria-label={label}
      aria-current={current ? 'page' : undefined}
      aria-pressed={pressed}
      onClick={onClick}
      data-testid={testId}
    >
      {children}
      {dot ? <span className="hs-unread-dot" style={{ top: 12, right: 14 }} aria-hidden="true" /> : null}
    </button>
  )
}

/** Desktop: a narrow rail with the five places people go most; the rest live under "More". */
export function NavRail({ searchOpen, onSearch }: NavProps) {
  const { t } = useI18n()
  const nav = useHsNav()
  const sync = useStoreSelector(selectSync)
  const [moreAnchor, setMoreAnchor] = useState<HTMLElement | null>(null)
  const more = useMoreItems()
  const current = currentName(nav.page)
  const goHome = () => nav.navigate({ name: 'feed' }, { reset: true })
  return (
    <nav className="flex h-full w-[72px] flex-shrink-0 flex-col items-center py-4" aria-label={t('homestation.nav.label', 'HomeStation')} data-testid="hs-sidebar">
      <button type="button" className="hs-logo flex h-12 w-12 items-center justify-center rounded-xl transition-transform active:scale-95" aria-label={t('homestation.title', 'HomeStation')} title={t('homestation.title', 'HomeStation')} onClick={goHome}>
        <Waypoints size={28} />
      </button>
      <div className="flex flex-1 flex-col items-center justify-center gap-2">
        <RailButton label={t('homestation.nav.feed', 'Reading feed')} current={current === 'feed' && !searchOpen} onClick={goHome} testId="hs-nav-feed">
          <Home size={24} />
        </RailButton>
        <RailButton label={t('homestation.nav.search', 'Search')} pressed={searchOpen} onClick={onSearch} testId="hs-search-toggle">
          <Search size={24} />
        </RailButton>
        <RailButton label={t('homestation.publish.title', 'New post')} current={current === 'publish'} className="is-create" onClick={() => nav.navigate({ name: 'publish' }, { reset: true })} testId="hs-publish-open">
          <span><Plus size={22} /></span>
        </RailButton>
        <RailButton
          label={sync.candidates ? t('homestation.nav.catchupCount', 'Catch up · {{n}} new', { n: sync.candidates }) : t('homestation.nav.catchup', 'Catch up')}
          current={current === 'candidates'}
          dot={sync.candidates > 0}
          onClick={() => nav.navigate({ name: 'candidates' }, { reset: true })}
          testId="hs-nav-candidates"
        >
          <Inbox size={24} />
        </RailButton>
        <RailButton label={t('homestation.nav.profile', 'My homepage')} current={current === 'profile'} onClick={() => nav.navigate({ name: 'profile' }, { reset: true })} testId="hs-nav-profile">
          <User size={24} />
        </RailButton>
      </div>
      <button
        type="button"
        className={clsx('hs-rail-btn', more.active && 'is-current')}
        title={t('homestation.nav.more', 'More')}
        aria-label={t('homestation.nav.more', 'More')}
        aria-haspopup="menu"
        aria-expanded={!!moreAnchor}
        onClick={event => setMoreAnchor(moreAnchor ? null : event.currentTarget)}
        data-testid="hs-nav-more"
      >
        <MenuIcon size={24} />
      </button>
      <Menu anchor={moreAnchor} open={!!moreAnchor} onClose={() => setMoreAnchor(null)} items={more.items} label={t('homestation.nav.more', 'More')} testId="hs-nav-more-menu" align="start" />
    </nav>
  )
}

// `--sab`: the bottom safe area inside the viewport, as for the floating tab bar of other Apps.
const safeBottom = 'var(--sab, env(safe-area-inset-bottom, 0px))'
const fabBottom = `calc(max(${safeBottom}, ${footerMetrics.minBottom}px) + 16px)`
/** Room the content keeps free at its end for the button: its size, its distance from the edge, and a gap. */
const fabInset = `calc(56px + 16px + ${footerMetrics.contentGap}px + max(${safeBottom}, ${footerMetrics.minBottom}px))`

/**
 * Phone: "New post" as a round blue button at the bottom right of the feed (search, Catch up and Me are in the title
 * row). Shown only on the feed itself: a page opened over it has Back and the whole screen.
 */
export function ComposeFab() {
  const { t } = useI18n()
  const nav = useHsNav()
  const ref = useRef<HTMLButtonElement | null>(null)
  // The content keeps room for the button at its end, so the last card is never under it.
  useLayoutEffect(() => {
    const root = ref.current?.parentElement?.closest<HTMLElement>('[data-window-content], main') ?? document.documentElement
    const before = root.style.getPropertyValue('--buckyos-inset-bottom')
    root.style.setProperty('--buckyos-inset-bottom', fabInset)
    return () => {
      if (before) root.style.setProperty('--buckyos-inset-bottom', before)
      else root.style.removeProperty('--buckyos-inset-bottom')
    }
  }, [])
  const label = t('homestation.publish.title', 'New post')
  return (
    <button
      ref={ref}
      type="button"
      className="hs-fab"
      style={{ bottom: fabBottom }}
      title={label}
      aria-label={label}
      onClick={() => nav.navigate({ name: 'publish' })}
      data-testid="hs-publish-open"
    >
      <Plus size={26} />
    </button>
  )
}
