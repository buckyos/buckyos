/* ── The phone's one title row (TODO.md §3.1–§3.3) ──
 *
 * Drawn by the host above the App in front: ( avatar | back · list? )   title ▾ / subtitle   ( search? · more · minimize ),
 * and an optional second row (tabs, a path, an address with an action at its end). The title opens the App's title
 * menu, or only tells the App when it pulls down a panel of its own. Two buttons on the left share one capsule, the
 * right ones always do; the title is centred, in a capsule of its own on an immersive row. `immersive` floats glass
 * controls over the App's content, which runs to the top of the screen; `standard` is one opaque block the content
 * starts below. The App fills it with `useMobileHeader` / `useWindowMenu` (in-process) or `frame.setHeader` (iframe and
 * client pages).
 */

import { Divider, Menu, MenuItem } from '@mui/material'
import clsx from 'clsx'
import { Check, ChevronDown, ChevronLeft, ChevronRight, CircleMinus, Ellipsis, Globe, Lock, Menu as MenuIcon, PanelLeft, Search, X } from 'lucide-react'
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import type { HeaderAction, HeaderEvent, HeaderSecondRow } from 'buckyos/app-frame'
import { useI18n } from '../i18n/provider'
import type { HeaderKind, HeaderModel } from '@buckyos/desktop-shared/appframe/header'
import { headerMetrics } from '@buckyos/desktop-shared/appframe/metrics'
import { hasHeaderIcon, HeaderMenuIcon } from './headerIcons'
import { UserAvatar } from './TaskbarParts'
import type { CurrentUser } from './taskbarHooks'
import { connectionTone, type ConnectionState } from './shell'
import { useMobileBackHandler } from './windows/MobileNavContext'

const surface = (kind: HeaderKind) => (kind === 'immersive' ? 'mobile-glass' : 'mobile-solid')

export function HeaderAvatar({ kind, user, connectionState, onClick, taskbarOpen, showConnection = false }: {
  kind: HeaderKind
  user: CurrentUser | null
  connectionState: ConnectionState
  onClick: () => void
  taskbarOpen: boolean
  showConnection?: boolean
}) {
  const { t } = useI18n()
  return (
    <button
      type="button"
      aria-label="BuckyOS"
      aria-description={t('shell.taskbar', 'Taskbar')}
      aria-expanded={taskbarOpen}
      data-testid="mobile-header-avatar"
      onClick={onClick}
      className={clsx(
        surface(kind),
        'pointer-events-auto relative inline-flex shrink-0 items-center rounded-full text-[color:var(--cp-text)] transition-transform duration-150 ease-[var(--cp-ease-smooth)] before:absolute before:inset-x-0 before:-inset-y-[3px] aria-expanded:mr-[30px] active:scale-[0.96]',
      )}
      style={{ height: headerMetrics.button }}
    >
      <span
        className="relative flex h-full shrink-0 items-center justify-center rounded-full"
        style={{ width: headerMetrics.button - 2 }}
      >
        <UserAvatar size={headerMetrics.button} user={user} />
        {showConnection ? (
          <span
            aria-hidden="true"
            data-testid="status-connection-dot"
            className="pointer-events-none absolute -bottom-[3px] -right-[3px] size-2.5 rounded-full border-2 border-[color:var(--cp-bg)]"
            style={{ background: connectionTone(connectionState) }}
          />
        ) : null}
      </span>
      {!taskbarOpen && <MenuIcon size={18} strokeWidth={2.25} aria-hidden className="ml-[3px] mr-[9px]" />}
    </button>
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

function CapsuleButton({ label, onClick, children, testId, haspopup, expanded, pressed, wide }: {
  label: string
  onClick: (anchor: HTMLElement) => void
  children: ReactNode
  testId?: string
  haspopup?: boolean
  expanded?: boolean
  pressed?: boolean
  /** One of two or three in a capsule (a lone button is the whole circle). */
  wide?: boolean
}) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-haspopup={haspopup ? 'menu' : undefined}
      aria-expanded={haspopup ? expanded : undefined}
      aria-pressed={pressed}
      data-testid={testId}
      onClick={(event) => onClick(event.currentTarget)}
      className={clsx(
        'inline-flex h-full shrink-0 items-center justify-center rounded-full active:bg-[color:color-mix(in_srgb,var(--cp-text)_8%,transparent)]',
        pressed ? 'text-[color:var(--cp-accent)]' : 'text-[color:var(--cp-text)]',
      )}
      style={{ width: wide ? headerMetrics.capsuleButton : headerMetrics.button - 2 }}
    >
      {children}
    </button>
  )
}

/** A glass capsule of buttons. It sits where its row puts it: the lead one at the start, the right one at the end. */
export function HeaderCapsule({ kind, children, testId, count, className }: { kind: HeaderKind; children: ReactNode; testId?: string; count?: number; className?: string }) {
  return (
    <div
      data-testid={testId}
      data-count={count}
      className={clsx(surface(kind), 'pointer-events-auto flex shrink-0 items-center overflow-hidden rounded-full', className)}
      style={{ height: headerMetrics.button, paddingInline: count && count > 1 ? headerMetrics.capsulePad : undefined }}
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

function AddressRow({ row, onSubmit, onAction, onFocusChange }: {
  row: Extract<HeaderSecondRow, { kind: 'address' }>
  onSubmit: (value: string) => void
  onAction: (id: string) => void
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
      {row.action ? <AddressAction action={row.action} onAction={onAction} /> : null}
      {row.loading ? <span aria-hidden="true" className="mobile-header-progress absolute inset-x-4 bottom-0 h-0.5 overflow-hidden rounded-full" /> : null}
    </form>
  )
}

/** The App's button at the end of the address row: its icon alone when the host has it, else its label. */
function AddressAction({ action, onAction }: { action: HeaderAction; onAction: (id: string) => void }) {
  const icon = hasHeaderIcon(action.icon)
  return (
    <button
      type="button"
      aria-label={icon ? action.label : undefined}
      data-testid="mobile-header-address-action"
      onClick={() => onAction(action.id)}
      className={clsx(
        '-mr-1.5 inline-flex h-8 shrink-0 items-center justify-center rounded-full text-[color:var(--cp-text)] active:bg-[color:color-mix(in_srgb,var(--cp-text)_8%,transparent)]',
        icon ? 'w-8' : 'max-w-[40%] px-2.5 text-[13px] font-medium',
      )}
    >
      {icon ? <HeaderMenuIcon icon={action.icon} size={19} /> : <span className="truncate">{action.label}</span>}
    </button>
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
      {row.kind === 'address' ? (
        <AddressRow row={row} onSubmit={(value) => onEvent({ kind: 'address', value })} onAction={(id) => onEvent({ kind: 'address_action', id })} onFocusChange={setPinned} />
      ) : null}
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
  taskbarOpen = false,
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
  taskbarOpen?: boolean
  user: CurrentUser | null
}) {
  const { t } = useI18n()
  const { kind } = model
  const [searching, setSearching] = useState(false)
  // Another page (another title) starts with its own row, not with the search the last one left open; a query the
  // page still applies is always shown, so a filtered list is never left without its search box.
  const [searchTitle, setSearchTitle] = useState(model.title)
  if (searchTitle !== model.title) {
    setSearchTitle(model.title)
    setSearching(false)
  }
  const [titleAnchor, setTitleAnchor] = useState<HTMLElement | null>(null)
  const [moreAnchor, setMoreAnchor] = useState<HTMLElement | null>(null)
  const searchOpen = model.search !== null && (searching || Boolean(model.search.value))
  const hasTitleMenu = model.titleMenu.length > 0
  const { titlePanel } = model
  const subtitle = [model.zone?.name, model.subtitle].filter(Boolean).join(' · ')
  const minimize = Boolean(model.minimize && onMinimize)
  const capsuleCount = (model.search !== null ? 1 : 0) + (model.menu.length > 0 ? 1 : 0) + (minimize ? 1 : 0)
  const leadCount = model.list ? 2 : 1
  const hasTitle = Boolean(model.title.trim() || subtitle)
  // On an immersive row the title is a glass capsule; on a standard one plain text on the row's ground.
  const titleClass = clsx(
    'pointer-events-auto flex min-w-0 max-w-full shrink flex-col items-center justify-center overflow-hidden rounded-full text-center',
    kind === 'immersive' ? clsx(surface(kind), 'px-4') : 'min-h-[44px] px-1',
  )
  const titleStyle = kind === 'immersive' ? { height: headerMetrics.button } : undefined

  const titleContent = (
    <>
      <span className="flex min-w-0 max-w-full items-center justify-center gap-1">
        <span className="truncate text-[15px] font-semibold leading-[18px] text-[color:var(--cp-text)]" data-testid="mobile-header-title">{model.title}</span>
        {hasTitleMenu || titlePanel ? (
          <ChevronDown
            size={16}
            aria-hidden
            className={clsx('shrink-0 text-[color:var(--cp-muted)] transition-transform duration-200 motion-reduce:transition-none', titlePanel?.open ? 'rotate-180' : null)}
          />
        ) : null}
      </span>
      {subtitle ? (
        <span className="flex min-w-0 max-w-full items-center justify-center gap-1 text-xs leading-[15px] text-[color:var(--cp-muted)]" data-testid="mobile-header-subtitle">
          {model.zone?.color ? <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full" style={{ background: model.zone.color }} /> : null}
          <span className="truncate">{subtitle}</span>
        </span>
      ) : null}
    </>
  )

  // The two sides share what the title leaves: the title sits in the middle until it is too long for that.
  const side = 'pointer-events-none flex flex-[1_1_0] items-center gap-2 [&>*]:pointer-events-auto'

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
            <div className={side} style={{ minWidth: 'max-content' }}>
              {model.lead === 'avatar' && leadCount === 1 ? (
                <HeaderAvatar kind={kind} user={user} connectionState={connectionState} onClick={onAvatar} taskbarOpen={taskbarOpen} />
              ) : (
                <HeaderCapsule kind={kind} count={leadCount} testId="mobile-header-lead">
                  {model.lead === 'avatar' ? (
                    <CapsuleButton label="BuckyOS" onClick={onAvatar} wide testId="mobile-header-avatar">
                      <UserAvatar size={32} user={user} />
                    </CapsuleButton>
                  ) : (
                    <CapsuleButton label={model.leadMinimizes ? t('common.minimize') : t('common.back')} onClick={onBack} wide={leadCount > 1} testId="mobile-header-back">
                      <ChevronLeft size={22} />
                    </CapsuleButton>
                  )}
                  {model.list ? (
                    <CapsuleButton label={t('shell.header.list', 'List')} pressed={model.list.active} onClick={() => onEvent({ kind: 'list' })} wide testId="mobile-header-list">
                      <PanelLeft size={19} />
                    </CapsuleButton>
                  ) : null}
                </HeaderCapsule>
              )}
            </div>
            {hasTitle && (hasTitleMenu || titlePanel) ? (
              <button
                type="button"
                aria-haspopup={titlePanel ? undefined : 'menu'}
                aria-expanded={titlePanel ? titlePanel.open : Boolean(titleAnchor)}
                data-testid="mobile-header-title-button"
                data-panel={titlePanel ? (titlePanel.open ? 'open' : 'closed') : undefined}
                onClick={(event) => { if (titlePanel) onEvent({ kind: 'title' }); else setTitleAnchor(event.currentTarget) }}
                className={clsx(titleClass, 'active:bg-[color:color-mix(in_srgb,var(--cp-text)_8%,transparent)]')}
                style={titleStyle}
              >
                {titleContent}
              </button>
            ) : hasTitle ? (
              <div className={titleClass} style={titleStyle} data-testid="mobile-header-title-block">{titleContent}</div>
            ) : null}
            <div className={clsx(side, 'justify-end')} style={{ minWidth: 'max-content' }}>
              {capsuleCount > 0 ? (
                <HeaderCapsule kind={kind} count={capsuleCount} testId="mobile-header-capsule">
                  {model.search ? (
                    <CapsuleButton label={model.search.placeholder || t('shell.header.search', 'Search')} onClick={() => setSearching(true)} wide={capsuleCount > 1} testId="mobile-header-search-button">
                      <Search size={19} />
                    </CapsuleButton>
                  ) : null}
                  {model.menu.length > 0 ? (
                    <CapsuleButton label={t('shell.appMenu', 'App menu')} haspopup expanded={Boolean(moreAnchor)} onClick={setMoreAnchor} wide={capsuleCount > 1} testId="mobile-header-more">
                      <Ellipsis size={20} />
                    </CapsuleButton>
                  ) : null}
                  {minimize && onMinimize ? (
                    <CapsuleButton label={t('common.minimize')} onClick={onMinimize} wide={capsuleCount > 1} testId="mobile-header-minimize">
                      <CircleMinus size={18} />
                    </CapsuleButton>
                  ) : null}
                </HeaderCapsule>
              ) : null}
            </div>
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
              data-menu-id={item.id}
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
