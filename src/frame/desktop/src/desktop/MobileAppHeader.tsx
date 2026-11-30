/* ── The phone's one title row (TODO.md §3.1–§3.3) ──
 *
 * Drawn by the host above the App in front: [avatar | back] [list?]  title ▾ / subtitle  ( search? | more | minimize ),
 * and an optional second row (tabs, a path, an address). `immersive` floats glass controls over the App's content,
 * which runs to the top of the screen; `standard` is one opaque block the content starts below. The App fills it with
 * `useMobileHeader` / `useWindowMenu` (in-process) or `frame.setHeader` (iframe and client pages).
 */

import { Divider, Menu, MenuItem } from '@mui/material'
import clsx from 'clsx'
import { Check, ChevronDown, ChevronLeft, ChevronRight, Ellipsis, Globe, Lock, Minus, PanelLeft, Search, X } from 'lucide-react'
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import type { HeaderEvent, HeaderSecondRow } from 'buckyos/app-frame'
import { useI18n } from '../i18n/provider'
import type { HeaderKind, HeaderModel } from '../shared/appframe/header'
import { headerMetrics } from '../shared/appframe/metrics'
import { HeaderMenuIcon } from './headerIcons'
import { UserAvatar } from './TaskbarParts'
import type { CurrentUser } from './taskbarHooks'
import { connectionTone, type ConnectionState } from './shell'
import { useMobileBackHandler } from './windows/MobileNavContext'

const surface = (kind: HeaderKind) => (kind === 'immersive' ? 'mobile-glass' : 'mobile-solid')

function RoundButton({ kind, label, onClick, children, pressed, testId }: {
  kind: HeaderKind
  label: string
  onClick: () => void
  children: ReactNode
  pressed?: boolean
  testId?: string
}) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={pressed}
      data-testid={testId}
      onClick={onClick}
      className={clsx(
        surface(kind),
        'pointer-events-auto inline-flex shrink-0 items-center justify-center overflow-hidden rounded-full text-[color:var(--cp-text)] transition-transform duration-150 ease-[var(--cp-ease-smooth)] active:scale-[0.96]',
        pressed ? 'text-[color:var(--cp-accent)]' : null,
      )}
      style={{ width: headerMetrics.button, height: headerMetrics.button }}
    >
      {children}
    </button>
  )
}

export function HeaderAvatar({ kind, user, connectionState, onClick, showConnection = false }: {
  kind: HeaderKind
  user: CurrentUser | null
  connectionState: ConnectionState
  onClick: () => void
  showConnection?: boolean
}) {
  return (
    <span className="relative inline-flex shrink-0">
      <RoundButton kind={kind} label="BuckyOS" onClick={onClick} testId="mobile-header-avatar">
        <UserAvatar size={headerMetrics.button} user={user} />
      </RoundButton>
      {showConnection ? (
        <span
          aria-hidden="true"
          data-testid="status-connection-dot"
          className="pointer-events-none absolute -bottom-0.5 -right-0.5 size-2.5 rounded-full border-2 border-[color:var(--cp-bg)]"
          style={{ background: connectionTone(connectionState) }}
        />
      ) : null}
    </span>
  )
}

/** The fade at the top of the screen once content runs under an immersive row; it takes no touches. */
export function HeaderFade({ safeTop, show }: { safeTop: number; show: boolean }) {
  return (
    <div
      aria-hidden="true"
      data-testid="mobile-header-fade"
      data-show={show ? '' : undefined}
      className={clsx('mobile-header-fade pointer-events-none absolute inset-x-0 top-0 transition-opacity duration-200', show ? 'opacity-100' : 'opacity-0')}
      style={{ height: safeTop + headerMetrics.controlRow + headerMetrics.fadeBelow }}
    />
  )
}

function CapsuleButton({ label, onClick, children, testId, haspopup, expanded }: {
  label: string
  onClick: (anchor: HTMLElement) => void
  children: ReactNode
  testId?: string
  haspopup?: boolean
  expanded?: boolean
}) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-haspopup={haspopup ? 'menu' : undefined}
      aria-expanded={haspopup ? expanded : undefined}
      data-testid={testId}
      onClick={(event) => onClick(event.currentTarget)}
      className="inline-flex h-full items-center justify-center text-[color:var(--cp-text)] active:bg-[color:color-mix(in_srgb,var(--cp-text)_8%,transparent)]"
      style={{ width: headerMetrics.capsuleButton }}
    >
      {children}
    </button>
  )
}

const CapsuleDivider = () => <span aria-hidden="true" className="h-4 w-px shrink-0 bg-[color:var(--cp-border)]" />

export function HeaderCapsule({ kind, children, testId }: { kind: HeaderKind; children: ReactNode; testId?: string }) {
  return (
    <div
      data-testid={testId}
      className={clsx(surface(kind), 'pointer-events-auto ml-auto flex shrink-0 items-center overflow-hidden rounded-full')}
      style={{ height: headerMetrics.button }}
    >
      {children}
    </div>
  )
}

/** The control row turned into a search box: every change is an event; Cancel (or Back) clears and closes it. */
function HeaderSearch({ kind, placeholder, initial, onChange, onClose }: {
  kind: HeaderKind
  placeholder: string
  initial: string
  onChange: (value: string) => void
  onClose: () => void
}) {
  const { t } = useI18n()
  const [value, setValue] = useState(initial)
  const close = () => {
    if (value) onChange('')
    onClose()
  }
  useMobileBackHandler(close)
  return (
    <div className="flex h-full min-w-0 flex-1 items-center gap-2" data-testid="mobile-header-search">
      <button
        type="button"
        onClick={close}
        className={clsx(surface(kind), 'pointer-events-auto inline-flex h-10 shrink-0 items-center rounded-full px-3.5 text-sm font-medium text-[color:var(--cp-text)]')}
      >
        {t('common.cancel', 'Cancel')}
      </button>
      <label className={clsx(surface(kind), 'pointer-events-auto flex h-10 min-w-0 flex-1 items-center gap-2 rounded-full px-3 text-[color:var(--cp-muted)]')}>
        <Search size={16} aria-hidden />
        <input
          type="text"
          role="searchbox"
          value={value}
          autoFocus
          enterKeyHint="search"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          placeholder={placeholder || t('shell.header.search', 'Search')}
          aria-label={placeholder || t('shell.header.search', 'Search')}
          onChange={(event) => {
            setValue(event.target.value)
            onChange(event.target.value)
          }}
          className="h-full min-w-0 flex-1 bg-transparent text-[15px] text-[color:var(--cp-text)] outline-none placeholder:text-[color:var(--cp-muted)]"
        />
        {value ? (
          <button type="button" aria-label={t('common.clear', 'Clear')} onClick={() => { setValue(''); onChange('') }} className="shrink-0 text-[color:var(--cp-muted)]">
            <X size={15} />
          </button>
        ) : null}
      </label>
    </div>
  )
}

function TabsRow({ items, onItem }: { items: Extract<HeaderSecondRow, { kind: 'tabs' }>['items']; onItem: (id: string) => void }) {
  const ref = useRef<HTMLDivElement | null>(null)
  const active = items.find((item) => item.active)?.id
  useLayoutEffect(() => {
    const el = ref.current?.querySelector<HTMLElement>('[aria-selected="true"]')
    el?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })
  }, [active])
  return (
    <div ref={ref} role="tablist" className="no-scrollbar flex h-full items-center gap-1 overflow-x-auto px-1.5" data-testid="mobile-header-tabs">
      {items.map((item) => (
        <button
          key={item.id}
          type="button"
          role="tab"
          aria-selected={item.active === true}
          onClick={() => onItem(item.id)}
          className={clsx(
            'h-8 shrink-0 whitespace-nowrap rounded-full px-3 text-[13px] font-medium transition-colors',
            item.active ? 'bg-[color:var(--cp-tab-active-bg)] text-[color:var(--cp-text)]' : 'text-[color:var(--cp-muted)]',
          )}
        >
          {item.label}
        </button>
      ))}
    </div>
  )
}

function PathRow({ items, onItem }: { items: Extract<HeaderSecondRow, { kind: 'path' }>['items']; onItem: (id: string) => void }) {
  const { t } = useI18n()
  const ref = useRef<HTMLElement | null>(null)
  const key = items.map((item) => item.id).join('/')
  useLayoutEffect(() => {
    const el = ref.current
    if (el) el.scrollLeft = el.scrollWidth
  }, [key])
  return (
    <nav ref={ref} aria-label={t('shell.header.path', 'Location')} className="no-scrollbar flex h-full items-center overflow-x-auto px-2" data-testid="mobile-header-path">
      {items.map((item, index) => {
        const last = index === items.length - 1
        return (
          <span key={item.id} className="flex shrink-0 items-center">
            {index > 0 ? <ChevronRight size={14} aria-hidden className="mx-0.5 shrink-0 text-[color:var(--cp-muted)]" /> : null}
            <button
              type="button"
              aria-current={last ? 'page' : undefined}
              onClick={() => { if (!last) onItem(item.id) }}
              className={clsx(
                'h-8 max-w-[40vw] truncate whitespace-nowrap rounded-full px-2 text-[13px]',
                last ? 'font-semibold text-[color:var(--cp-text)]' : 'text-[color:var(--cp-muted)] active:bg-[color:var(--cp-tab-active-bg)]',
              )}
            >
              {item.label}
            </button>
          </span>
        )
      })}
    </nav>
  )
}

function AddressRow({ row, onSubmit, onFocusChange }: {
  row: Extract<HeaderSecondRow, { kind: 'address' }>
  onSubmit: (value: string) => void
  onFocusChange: (focused: boolean) => void
}) {
  const { t } = useI18n()
  // What the user types, while they type; otherwise the App's address.
  const [draft, setDraft] = useState<string | null>(null)
  const value = draft ?? row.value
  return (
    <form
      className="relative flex h-full items-center gap-2 px-3"
      data-testid="mobile-header-address"
      data-loading={row.loading ? '' : undefined}
      onSubmit={(event) => {
        event.preventDefault()
        onSubmit(value.trim())
        ;(event.currentTarget.querySelector('input') as HTMLInputElement | null)?.blur()
      }}
    >
      {row.secure ? <Lock size={14} aria-hidden className="shrink-0 text-[color:var(--cp-muted)]" /> : <Globe size={14} aria-hidden className="shrink-0 text-[color:var(--cp-muted)]" />}
      <input
        type="text"
        inputMode="url"
        enterKeyHint="go"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        value={value}
        placeholder={row.placeholder || t('shell.header.address', 'Address')}
        aria-label={row.placeholder || t('shell.header.address', 'Address')}
        onChange={(event) => setDraft(event.target.value)}
        onFocus={(event) => { setDraft(row.value); onFocusChange(true); event.currentTarget.select() }}
        onBlur={() => { setDraft(null); onFocusChange(false) }}
        className="h-full min-w-0 flex-1 bg-transparent text-[14px] text-[color:var(--cp-text)] outline-none placeholder:text-[color:var(--cp-muted)]"
      />
      {row.loading ? <span aria-hidden="true" className="mobile-header-progress absolute inset-x-4 bottom-0 h-0.5 overflow-hidden rounded-full" /> : null}
    </form>
  )
}

function SecondRow({ kind, row, hidden, onEvent }: { kind: HeaderKind; row: HeaderSecondRow; hidden: boolean; onEvent: (event: HeaderEvent) => void }) {
  const [pinned, setPinned] = useState(false)
  const away = hidden && !pinned && kind === 'immersive'
  const onItem = (id: string) => onEvent({ kind: 'item', id })
  return (
    <div
      data-testid="mobile-header-second-row"
      data-kind={row.kind}
      data-hidden={away ? '' : undefined}
      aria-hidden={away || undefined}
      inert={away || undefined}
      className={clsx(
        'overflow-hidden transition-[transform,opacity] duration-200 ease-[var(--cp-ease-smooth)] motion-reduce:transition-none',
        kind === 'immersive' ? 'mobile-glass pointer-events-auto mx-3 rounded-[22px]' : 'pointer-events-auto',
        away ? 'opacity-0' : 'opacity-100',
      )}
      style={{
        height: headerMetrics.secondRow,
        marginTop: kind === 'immersive' ? headerMetrics.secondRowGap : 0,
        transform: away ? `translateY(-${headerMetrics.secondRow + headerMetrics.secondRowGap}px)` : undefined,
      }}
    >
      {row.kind === 'tabs' ? <TabsRow items={row.items} onItem={onItem} /> : null}
      {row.kind === 'path' ? <PathRow items={row.items} onItem={onItem} /> : null}
      {row.kind === 'address' ? <AddressRow row={row} onSubmit={(value) => onEvent({ kind: 'address', value })} onFocusChange={setPinned} /> : null}
    </div>
  )
}

export interface HeaderSystemItem { id: string; label: string; icon?: string; danger?: boolean; run: (anchor: HTMLElement | null) => void }

export function MobileAppHeader({
  connectionState,
  model,
  onAvatar,
  onBack,
  onEvent,
  onMenu,
  onMinimize,
  safeTop,
  scrolled,
  secondRowHidden,
  systemItems,
  user,
}: {
  connectionState: ConnectionState
  model: HeaderModel
  onAvatar: () => void
  /** Back of the App, or minimize when it has nothing to go back to (`model.leadMinimizes`). */
  onBack: () => void
  onEvent: (event: HeaderEvent) => void
  /** An App item of the "more" menu was chosen. */
  onMenu: (id: string) => void
  onMinimize?: () => void
  safeTop: number
  /** The content runs under the row (immersive: the fade shows). */
  scrolled: boolean
  /** The content scrolls on: an immersive second row steps aside. */
  secondRowHidden: boolean
  /** The host's items of the "more" menu, by the ids in `model.menu`. */
  systemItems: HeaderSystemItem[]
  user: CurrentUser | null
}) {
  const { t } = useI18n()
  const { kind } = model
  const [searching, setSearching] = useState(false)
  const [titleAnchor, setTitleAnchor] = useState<HTMLElement | null>(null)
  const [moreAnchor, setMoreAnchor] = useState<HTMLElement | null>(null)
  const searchOpen = searching && model.search !== null
  const hasTitleMenu = model.titleMenu.length > 0
  const subtitle = [model.zone?.name, model.subtitle].filter(Boolean).join(' · ')
  const showCapsule = !searchOpen && (model.search !== null || model.menu.length > 0 || (model.minimize && onMinimize))

  const titleContent = (
    <>
      <span className="flex min-w-0 max-w-full items-center gap-1">
        <span className="truncate text-[15px] font-semibold leading-5 text-[color:var(--cp-text)]" data-testid="mobile-header-title">{model.title}</span>
        {hasTitleMenu ? <ChevronDown size={16} aria-hidden className="shrink-0 text-[color:var(--cp-muted)]" /> : null}
      </span>
      {subtitle ? (
        <span className="flex min-w-0 max-w-full items-center gap-1 text-xs leading-4 text-[color:var(--cp-muted)]" data-testid="mobile-header-subtitle">
          {model.zone?.color ? <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full" style={{ background: model.zone.color }} /> : null}
          <span className="truncate">{subtitle}</span>
        </span>
      ) : null}
    </>
  )

  return (
    <header
      role="banner"
      aria-label={t('common.statusBar')}
      data-testid="mobile-app-header"
      data-kind={kind}
      className={clsx('fixed inset-x-0 top-0 z-50', kind === 'standard' ? 'border-b border-[color:var(--cp-border)] bg-[color:var(--cp-surface-2-opaque)]' : 'pointer-events-none')}
      style={{ paddingTop: safeTop }}
    >
      {kind === 'immersive' ? <HeaderFade safeTop={safeTop} show={scrolled} /> : null}
      <div className="relative flex items-center gap-2" style={{ height: headerMetrics.controlRow, paddingInline: headerMetrics.sidePadding }}>
        {searchOpen && model.search ? (
          <HeaderSearch
            kind={kind}
            placeholder={model.search.placeholder}
            initial={model.search.value}
            onChange={(value) => onEvent({ kind: 'search', value })}
            onClose={() => setSearching(false)}
          />
        ) : (
          <>
            {model.lead === 'avatar' ? (
              <HeaderAvatar kind={kind} user={user} connectionState={connectionState} onClick={onAvatar} />
            ) : (
              <RoundButton kind={kind} label={model.leadMinimizes ? t('common.minimize') : t('common.back')} onClick={onBack} testId="mobile-header-back">
                <ChevronLeft size={22} />
              </RoundButton>
            )}
            {model.list ? (
              <RoundButton kind={kind} label={t('shell.header.list', 'List')} pressed={model.list.active} onClick={() => onEvent({ kind: 'list' })} testId="mobile-header-list">
                <PanelLeft size={19} />
              </RoundButton>
            ) : null}
            {hasTitleMenu ? (
              <button
                type="button"
                aria-haspopup="menu"
                aria-expanded={Boolean(titleAnchor)}
                data-testid="mobile-header-title-button"
                onClick={(event) => setTitleAnchor(event.currentTarget)}
                className="pointer-events-auto ml-0.5 flex min-h-[44px] min-w-0 flex-1 flex-col items-start justify-center text-left"
              >
                {titleContent}
              </button>
            ) : (
              <div className="ml-0.5 flex min-h-[44px] min-w-0 flex-1 flex-col items-start justify-center text-left">{titleContent}</div>
            )}
            {showCapsule ? (
              <HeaderCapsule kind={kind} testId="mobile-header-capsule">
                {model.search ? (
                  <>
                    <CapsuleButton label={model.search.placeholder || t('shell.header.search', 'Search')} onClick={() => setSearching(true)} testId="mobile-header-search-button">
                      <Search size={18} />
                    </CapsuleButton>
                    {model.menu.length > 0 || (model.minimize && onMinimize) ? <CapsuleDivider /> : null}
                  </>
                ) : null}
                {model.menu.length > 0 ? (
                  <>
                    <CapsuleButton label={t('shell.appMenu', 'App menu')} haspopup expanded={Boolean(moreAnchor)} onClick={setMoreAnchor} testId="mobile-header-more">
                      <Ellipsis size={18} />
                    </CapsuleButton>
                    {model.minimize && onMinimize ? <CapsuleDivider /> : null}
                  </>
                ) : null}
                {model.minimize && onMinimize ? (
                  <CapsuleButton label={t('common.minimize')} onClick={onMinimize} testId="mobile-header-minimize">
                    <Minus size={18} />
                  </CapsuleButton>
                ) : null}
              </HeaderCapsule>
            ) : null}
          </>
        )}
      </div>
      {model.secondRow ? <SecondRow kind={kind} row={model.secondRow} hidden={secondRowHidden} onEvent={onEvent} /> : null}

      <Menu open={Boolean(titleAnchor)} anchorEl={titleAnchor} onClose={() => setTitleAnchor(null)} slotProps={{ list: { dense: true } }}>
        {model.titleMenu.map((item) => (
          <MenuItem
            key={item.id}
            selected={item.active === true}
            onClick={() => {
              setTitleAnchor(null)
              onEvent({ kind: 'title', id: item.id })
            }}
            sx={{ gap: 1.25, color: item.danger ? 'var(--cp-danger)' : undefined, minHeight: 40 }}
          >
            <HeaderMenuIcon icon={item.icon} />
            <span className="flex-1">{item.label}</span>
            {item.active ? <Check size={15} aria-hidden /> : null}
          </MenuItem>
        ))}
      </Menu>

      <Menu open={Boolean(moreAnchor)} anchorEl={moreAnchor} onClose={() => setMoreAnchor(null)} slotProps={{ list: { dense: true, 'aria-label': t('shell.appMenu', 'App menu') } }}>
        {model.menu.map((entry, index) => {
          if (entry.source === 'separator') return <Divider key={`separator-${index}`} />
          const { item } = entry
          return (
            <MenuItem
              key={`${entry.source}-${item.id}`}
              data-menu-source={entry.source}
              onClick={() => {
                const from = moreAnchor
                setMoreAnchor(null)
                if (entry.source === 'app') onMenu(item.id)
                else systemItems.find((system) => system.id === item.id)?.run(from)
              }}
              sx={{ gap: 1.25, color: item.danger ? 'var(--cp-danger)' : undefined, minHeight: 40 }}
            >
              <HeaderMenuIcon icon={item.icon} />
              <span className="flex-1">{item.label}</span>
              {item.active ? <Check size={15} aria-hidden /> : null}
            </MenuItem>
          )
        })}
      </Menu>
    </header>
  )
}
