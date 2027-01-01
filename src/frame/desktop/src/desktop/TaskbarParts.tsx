import { Divider, ListItemIcon, Menu, MenuItem } from '@mui/material'
import clsx from 'clsx'
import {
  LayoutGrid,
  LogOut,
  Pin,
  PinOff,
  UserRound,
  X,
} from 'lucide-react'
import { useContext, useSyncExternalStore, type CSSProperties, type ReactNode, type Ref } from 'react'
import { badgeLabel } from '@buckyos/desktop-shared/activity/model'
import type { SystemMetrics } from '../api/system_metrics'
import type { SystemTokenUsage } from '../api/system_token_usage'
import type { DesktopAppItem } from '../app/types'
import { AppIcon } from '../components/DesktopVisuals'
import { appIconSurfaceStyle } from '../components/DesktopVisualTokens'
import { useI18n } from '../i18n/provider'
import { useAppText } from '../presentation/appText'
import { initialOf } from '../presentation/model'
import { useDesktopUIStore } from '../models/DesktopUIDataModel'
import { ObjectImage } from '../presentation/ObjectIcon'
import type { TaskbarAppItem } from '../models/ui'
import { connectionTone, sessionLabel, type ConnectionState } from './shell'
import { AppCountContext } from './tray/trayModel'
import type { CurrentUser, SystemStatusState, useHoverCard } from './taskbarHooks'

type TranslateFn = ReturnType<typeof useI18n>['t']

// ---------------------------------------------------------------------------
// App buttons and their menu (desktop taskbar and mobile rail)
// ---------------------------------------------------------------------------

/** The number on an app's icon (`AppCountContext`); nothing when there is none. */
export function AppCount({ appId, className, style }: { appId: string; className?: string; style?: CSSProperties }) {
  const count = useContext(AppCountContext)[appId] ?? 0
  if (count <= 0) return null
  return (
    <span
      aria-hidden="true"
      data-testid={`app-count-${appId}`}
      className={clsx(
        'pointer-events-none absolute z-20 inline-flex h-[18px] min-w-[18px] items-center justify-center whitespace-nowrap rounded-full bg-[color:color-mix(in_srgb,var(--cp-danger)_80%,var(--cp-text))] px-1 text-[11px] font-semibold leading-none text-[color:var(--cp-surface-opaque)] ring-1 ring-[color:var(--cp-bg)]',
        className,
      )}
      style={style}
    >
      {badgeLabel(count)}
    </span>
  )
}

/** An app's icon tile with the running (and front-most) mark at its left edge. */
export function TaskbarAppTile({
  indicatorOffset,
  item,
  size,
}: {
  /** How far left of the tile the running mark sits. */
  indicatorOffset: number
  item: TaskbarAppItem
  size: number
}) {
  return (
    <>
      {item.windowCount > 0 ? (
        <span
          data-testid={`taskbar-app-running-${item.appId}`}
          className={clsx(
            'absolute top-1/2 w-[3px] -translate-y-1/2 rounded-full transition-[height] duration-150',
            item.active ? 'h-4 bg-[color:var(--cp-accent)]' : 'h-1.5 bg-[color:var(--cp-muted)]',
          )}
          style={{ left: -indicatorOffset }}
        />
      ) : null}
      <span
        className="flex items-center justify-center overflow-hidden rounded-[10px]"
        style={{
          width: size,
          height: size,
          '--icon-size': `${size}px`,
          ...appIconSurfaceStyle(item.accent),
        } as CSSProperties}
      >
        <AppIcon iconKey={item.iconKey} iconUrl={item.iconUrl} fill monochrome className="text-white" />
      </span>
      <AppCount appId={item.appId} className="-right-0.5 -top-0.5" />
    </>
  )
}

export type TaskbarMenuState = { appId?: string; x: number; y: number }

/**
 * The taskbar's context menu. For an app: open it, pin or unpin it, close
 * its windows. Without an app it shows `children` (the taskbar's own items).
 */
export function TaskbarMenu({
  app,
  children,
  menu,
  menuRef,
  onClose,
  onCloseWindows,
  onOpenApp,
  onSetPinned,
  pinned,
  windowCount,
}: {
  app?: DesktopAppItem
  children?: ReactNode
  menu: TaskbarMenuState | null
  menuRef?: Ref<HTMLDivElement>
  onClose: () => void
  onCloseWindows: (appId: string) => void
  onOpenApp: (appId: string) => void
  onSetPinned: (appId: string, pinned: boolean) => void
  pinned: boolean
  windowCount: number
}) {
  const { t } = useI18n()
  const appText = useAppText()
  const store = useDesktopUIStore()
  // Re-read on every store change: whether a shortcut to the app is on the desktop.
  const onDesktop = useSyncExternalStore(store.subscribe, () => Boolean(app && store.isAppOnDesktop(app.id)))
  const canEditDesktop = useSyncExternalStore(store.subscribe, () => store.canEditDesktop())
  return (
    <Menu
      ref={menuRef}
      open={Boolean(menu)}
      onClose={onClose}
      anchorReference="anchorPosition"
      anchorPosition={menu ? { top: menu.y, left: menu.x } : undefined}
      // The page's own context menu must not open over this one.
      onContextMenu={(event) => event.preventDefault()}
    >
      {app
        ? [
            <MenuItem key="open" onClick={() => onOpenApp(app.id)}>
              <ListItemIcon>
                <span
                  className="flex size-5 items-center justify-center overflow-hidden rounded-[6px]"
                  style={{ '--icon-size': '20px', ...appIconSurfaceStyle(app.accent, app.iconKey) } as CSSProperties}
                >
                  <AppIcon iconKey={app.iconKey} iconUrl={app.iconUrl} fill className="text-white" />
                </span>
              </ListItemIcon>
              {appText(app).title}
            </MenuItem>,
            <Divider key="divider" />,
            <MenuItem
              key="pin"
              data-testid="taskbar-menu-pin-app"
              onClick={() => {
                onClose()
                onSetPinned(app.id, !pinned)
              }}
            >
              <ListItemIcon>{pinned ? <PinOff className="size-4" /> : <Pin className="size-4" />}</ListItemIcon>
              {pinned ? t('shell.unpinFromTaskbar', 'Unpin from taskbar') : t('shell.pinToTaskbar', 'Pin to taskbar')}
            </MenuItem>,
            canEditDesktop ? <MenuItem
              key="desktop"
              data-testid="taskbar-menu-desktop"
              onClick={() => {
                onClose()
                if (onDesktop) {
                  const shortcut = store.getSnapshot().layoutState?.pages
                    .flatMap((page) => page.items)
                    .find((item) => item.type === 'app' && item.appId === app.id)
                  if (shortcut) store.askRemoveDesktopItem(shortcut.id)
                } else {
                  void store.addAppToDesktop(app.id, appText(app).title)
                }
              }}
            >
              <ListItemIcon><LayoutGrid className="size-4" /></ListItemIcon>
              {onDesktop ? t('shell.removeFromDesktop', 'Remove from desktop') : t('shell.addToDesktop', 'Add to desktop')}
            </MenuItem> : null,
            windowCount > 0 ? (
              <MenuItem
                key="close"
                onClick={() => {
                  onClose()
                  onCloseWindows(app.id)
                }}
              >
                <ListItemIcon>
                  <X className="size-4" />
                </ListItemIcon>
                {windowCount > 1 ? t('shell.closeAllWindows', 'Close all windows') : t('shell.closeWindow', 'Close window')}
              </MenuItem>
            ) : null,
          ]
        : children}
    </Menu>
  )
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

export const taskbarPopupSurface =
  'border border-[color:var(--cp-border)] bg-[color:var(--cp-surface-opaque)] shadow-[var(--cp-panel-shadow)]'

function TaskbarCard({
  cardRef,
  children,
  className,
  hoverProps,
  label,
  style,
  testId,
}: {
  cardRef: Ref<HTMLDivElement>
  children: ReactNode
  className?: string
  hoverProps: ReturnType<typeof useHoverCard>['hoverProps']
  label: string
  style: CSSProperties
  testId: string
}) {
  return (
    <div
      ref={cardRef}
      role="dialog"
      aria-label={label}
      data-testid={testId}
      {...hoverProps}
      className={clsx(
        'absolute z-[57] rounded-[14px] text-[color:var(--cp-text)] [animation:cp-taskbar-pop_180ms_var(--cp-ease-smooth)]',
        taskbarPopupSurface,
        className,
      )}
      style={style}
    >
      {children}
    </div>
  )
}

// ---------------------------------------------------------------------------
// Current user
// ---------------------------------------------------------------------------

export function UserAvatar({ size, user }: { size: number; user: CurrentUser | null }) {
  const initial = user ? initialOf(user.displayName) : 'B'
  return (
    <ObjectImage
      icons={[user?.avatarUrl]}
      className="size-full rounded-full object-cover"
      fallback={
        <span
          aria-hidden
          className="font-medium"
          style={{ fontSize: Math.round(size * 0.46) }}
        >
          {initial}
        </span>
      }
    />
  )
}

export function ProfileCard({
  cardRef,
  connectionState,
  hoverProps,
  isLoggingOut,
  logoutError,
  onLogout,
  onOpenAccount,
  runtimeContainer,
  style,
  user,
}: {
  cardRef: Ref<HTMLDivElement>
  connectionState: ConnectionState
  hoverProps: ReturnType<typeof useHoverCard>['hoverProps']
  isLoggingOut: boolean
  /** Why the last sign-out failed, shown under the button that tried it. */
  logoutError: string | null
  onLogout: () => void
  /** Opens where the account is managed; absent when that app is not installed. */
  onOpenAccount?: () => void
  runtimeContainer: string
  style: CSSProperties
  user: CurrentUser | null
}) {
  const { t } = useI18n()
  const rowClassName = 'flex min-w-0 items-baseline gap-3 text-[12px] leading-5'
  const rowLabelClassName = 'w-14 shrink-0 text-[color:var(--cp-muted)]'

  return (
    <TaskbarCard
      cardRef={cardRef}
      hoverProps={hoverProps}
      label={t('shell.profile', 'Account')}
      style={{ width: 288, ...style }}
      testId="taskbar-profile-card"
    >
      <div className="flex items-center gap-3 px-4 pb-3 pt-4">
        <span className="inline-flex size-12 shrink-0 items-center justify-center overflow-hidden rounded-full border border-[color:var(--cp-border)] bg-[color:var(--cp-surface-2)]">
          <UserAvatar size={48} user={user} />
        </span>
        <div className="min-w-0">
          <p className="truncate text-[15px] font-medium leading-5">
            {user?.displayName ?? t('shell.profileLoading', 'Loading account...')}
          </p>
          {user ? (
            <p className="truncate text-xs text-[color:var(--cp-muted)]">
              {user.userType ? `${user.userId} · ${user.userType}` : user.userId}
            </p>
          ) : null}
        </div>
      </div>
      <div className="space-y-1 border-t border-[color:var(--cp-border)] px-4 py-3">
        {user?.did ? (
          <div className={rowClassName}>
            <span className={rowLabelClassName}>DID</span>
            <span className="min-w-0 truncate font-mono text-[11px]" title={user.did}>
              {user.did}
            </span>
          </div>
        ) : null}
        <div className={rowClassName}>
          <span className={rowLabelClassName}>{t('shell.session', 'Session')}</span>
          <span className="flex min-w-0 items-center gap-1.5">
            <span className="size-1.5 shrink-0 self-center rounded-full" style={{ background: connectionTone(connectionState) }} />
            <span className="truncate">
              {sessionLabel(runtimeContainer, connectionState, t)}
            </span>
          </span>
        </div>
      </div>
      <div className="flex items-center gap-2 border-t border-[color:var(--cp-border)] px-3 py-3">
        {onOpenAccount ? (
          <button
            type="button"
            onClick={onOpenAccount}
            className="inline-flex h-9 min-w-0 flex-1 items-center justify-center gap-2 rounded-[8px] px-3 text-[13px] font-medium text-[color:var(--cp-text)] transition-colors hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)]"
          >
            <UserRound className="size-4 shrink-0 text-[color:var(--cp-muted)]" />
            <span className="truncate">{t('shell.manageAccount', 'Manage account')}</span>
          </button>
        ) : (
          <span className="flex-1" />
        )}
        <button
          type="button"
          aria-disabled={isLoggingOut || undefined}
          onClick={isLoggingOut ? undefined : onLogout}
          className={clsx(
            'inline-flex h-9 shrink-0 items-center justify-center gap-2 rounded-[8px] px-3 text-[13px] font-medium text-[color:var(--cp-danger)] transition-colors hover:bg-[color:color-mix(in_srgb,var(--cp-danger)_10%,transparent)]',
            isLoggingOut ? 'pointer-events-none opacity-55' : '',
          )}
        >
          <LogOut className="size-4 shrink-0" />
          {isLoggingOut ? t('shell.loggingOut', 'Logging out...') : t('shell.logout', 'Log out')}
        </button>
      </div>
      {logoutError ? (
        <p role="alert" className="px-4 pb-3 text-right text-[12px] leading-4 text-[color:var(--cp-danger)]" data-testid="taskbar-logout-error">
          {logoutError}
        </p>
      ) : null}
    </TaskbarCard>
  )
}

// ---------------------------------------------------------------------------
// System status
// ---------------------------------------------------------------------------

type StatusLevel = 'normal' | 'warning' | 'critical'

function usageLevel(percent: number): StatusLevel {
  if (percent >= 95) return 'critical'
  if (percent >= 85) return 'warning'
  return 'normal'
}

function worstLevel(metrics: SystemMetrics): StatusLevel {
  const levels = [metrics.cpu.usagePercent, metrics.memory.usagePercent, metrics.disk.usagePercent].map(usageLevel)
  if (levels.includes('critical')) return 'critical'
  if (levels.includes('warning')) return 'warning'
  return 'normal'
}

const levelColor: Record<StatusLevel, string> = {
  normal: 'var(--cp-success)',
  warning: 'var(--cp-warning)',
  critical: 'var(--cp-danger)',
}

function formatPercent(value: number, locale: string) {
  return (value / 100).toLocaleString(locale, { style: 'percent', maximumFractionDigits: 0 })
}

function formatGb(value: number, locale: string) {
  return new Intl.NumberFormat(locale, { maximumFractionDigits: value < 100 ? 1 : 0 }).format(value)
}

function formatTokens(value: number, locale: string) {
  if (locale !== 'en') return value.toLocaleString(locale, { notation: 'compact', maximumFractionDigits: 2 })
  return value >= 1_000_000 ? `${(value / 1_000_000).toFixed(2)}M` : `${(value / 1_000).toFixed(2)}K`
}

function formatRate(bytesPerSec: number, locale: string) {
  const units = ['B/s', 'KB/s', 'MB/s', 'GB/s']
  let value = Math.max(0, bytesPerSec)
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: value < 10 && unit > 0 ? 1 : 0 }).format(value)} ${units[unit]}`
}

function formatUptime(seconds: number, t: TranslateFn) {
  const days = Math.floor(seconds / 86_400)
  const hours = Math.floor((seconds % 86_400) / 3_600)
  const minutes = Math.floor((seconds % 3_600) / 60)
  if (days > 0) return t('shell.status.uptimeDays', '{{days}}d {{hours}}h', { days, hours })
  if (hours > 0) return t('shell.status.uptimeHours', '{{hours}}h {{minutes}}m', { hours, minutes })
  return t('shell.status.uptimeMinutes', '{{minutes}}m', { minutes })
}

/** The taskbar's two status lines: CPU and memory, or the connection when the Zone is out of reach or there is no reading. */
export function SystemStatusLines({
  connectionState,
  status,
}: {
  connectionState: ConnectionState
  status: SystemStatusState
}) {
  const { t, locale } = useI18n()
  const { metrics } = status
  const lines: Array<{ label: string; value: string; level: StatusLevel }> = connectionState === 'offline'
    ? [
        { label: 'Zone', value: '', level: 'critical' },
        { label: t('shell.status.unreachable', 'offline'), value: '', level: 'normal' },
      ]
    : metrics
      ? [
          { label: t('shell.status.cpu', 'CPU'), value: formatPercent(metrics.cpu.usagePercent, locale), level: usageLevel(metrics.cpu.usagePercent) },
          { label: t('shell.status.memoryShort', 'MEM'), value: formatPercent(metrics.memory.usagePercent, locale), level: usageLevel(metrics.memory.usagePercent) },
        ]
      : status.failed
        ? [
            { label: 'Zone', value: '', level: 'normal' },
            { label: t('shell.status.noData', 'No data'), value: '', level: 'normal' },
          ]
        : [
            { label: t('shell.status.cpu', 'CPU'), value: '--', level: 'normal' },
            { label: t('shell.status.memoryShort', 'MEM'), value: '--', level: 'normal' },
          ]

  return (
    <span className="flex w-full flex-col items-center text-[10px] leading-[13px] tabular-nums">
      {lines.map((line) => (
        <span key={line.label} className="flex max-w-full items-center gap-1 whitespace-nowrap">
          {line.level !== 'normal' ? (
            <span className="size-1.5 shrink-0 rounded-full" style={{ background: levelColor[line.level] }} />
          ) : null}
          <span className="truncate text-[color:var(--cp-muted)]">{line.label}</span>
          {line.value ? <span className="font-medium text-[color:var(--cp-text)]">{line.value}</span> : null}
        </span>
      ))}
    </span>
  )
}

function UsageRow({
  detail,
  label,
  percent,
}: {
  detail: string
  label: string
  percent: number
}) {
  const { locale } = useI18n()
  const level = usageLevel(percent)
  return (
    <div className="space-y-1">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-[13px] text-[color:var(--cp-muted)]">{label}</span>
        <span className="text-[20px] font-medium leading-6 tabular-nums">{formatPercent(percent, locale)}</span>
      </div>
      <div className="h-1 overflow-hidden rounded-full bg-[color:color-mix(in_srgb,var(--cp-text)_8%,transparent)]">
        <div
          className="h-full rounded-full transition-[width] duration-300"
          style={{
            width: `${Math.min(100, Math.max(2, percent))}%`,
            background: level === 'normal' ? 'var(--cp-accent)' : levelColor[level],
          }}
        />
      </div>
      <p className="truncate text-xs text-[color:var(--cp-muted)]">{detail}</p>
    </div>
  )
}

function TokenUsageChart({ usage, failed }: { usage: SystemTokenUsage | null; failed: boolean }) {
  const { locale, t } = useI18n()
  const peak = Math.max(0, ...usage?.buckets.map((bucket) => bucket.inputTokens + bucket.outputTokens) ?? [])
  const scaleMax = Math.max(200_000, peak)
  const empty = usage?.buckets.every((bucket) => bucket.inputTokens + bucket.outputTokens === 0)
  const formatTime = (value: number) => new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' }).format(value)
  const inputLabel = t('shell.status.tokenInput', 'Input')
  const outputLabel = t('shell.status.tokenOutput', 'Output')

  return (
    <div className="space-y-2 px-4 pb-4" data-testid="taskbar-token-chart">
      <div className="flex items-center justify-between gap-2 text-xs text-[color:var(--cp-muted)]">
        <span className="whitespace-nowrap tabular-nums">
          {t('shell.status.tokenPeak', 'AI Token peak {{count}}', { count: usage ? formatTokens(peak, locale) : '--' })}
        </span>
        <span className="flex gap-3">
          <span className="inline-flex items-center gap-1"><span className="size-2 rounded-[2px] bg-[color:var(--cp-chart-input)]" />{inputLabel}</span>
          <span className="inline-flex items-center gap-1"><span className="size-2 rounded-[2px] bg-[color:var(--cp-chart-output)]" />{outputLabel}</span>
        </span>
      </div>
      <div className="relative h-12 border-b border-[color:var(--cp-border)]">
        {usage ? (
          <div className="relative flex h-full items-end gap-[2px]" role="group" aria-label={t('shell.status.tokenInterval', 'Last hour · 5 min / bar')}>
            {usage.buckets.map((bucket) => {
              const label = `${formatTime(Math.max(usage.startTimeMs, bucket.startTimeMs))}–${formatTime(Math.min(usage.endTimeMs, bucket.startTimeMs + 300_000))} · ${inputLabel}: ${bucket.inputTokens.toLocaleString(locale)} · ${outputLabel}: ${bucket.outputTokens.toLocaleString(locale)}`
              return (
                <div
                  key={bucket.startTimeMs}
                  data-testid="taskbar-token-bucket"
                  role="img"
                  aria-label={label}
                  title={label}
                  tabIndex={0}
                  className="relative h-full min-w-px flex-1 outline-offset-2 focus-visible:outline focus-visible:outline-1 focus-visible:outline-[color:var(--cp-accent)]"
                >
                  <div
                    aria-hidden
                    className="absolute inset-0 flex flex-col justify-end"
                    style={{ maskImage: 'repeating-linear-gradient(to top, #000 0 2px, transparent 2px 3px)' }}
                  >
                    <span className="w-full bg-[color:var(--cp-chart-output)]" style={{ height: bucket.outputTokens > 0 ? `max(2px, ${bucket.outputTokens / scaleMax * 100}%)` : 0 }} />
                    <span className="w-full bg-[color:var(--cp-chart-input)]" style={{ height: bucket.inputTokens > 0 ? `max(2px, ${bucket.inputTokens / scaleMax * 100}%)` : 0 }} />
                  </div>
                </div>
              )
            })}
          </div>
        ) : null}
        {!usage || empty ? (
          <p role="status" className="absolute inset-0 flex items-center justify-center text-xs text-[color:var(--cp-muted)]">
            {failed
              ? t('shell.status.tokensUnavailable', 'Token usage is unavailable.')
              : usage
                ? t('shell.status.tokensEmpty', 'No tokens used in the last hour')
                : t('shell.status.tokensLoading', 'Reading token usage...')}
          </p>
        ) : null}
      </div>
    </div>
  )
}

export function SystemStatusCard({
  cardRef,
  connectionState,
  hoverProps,
  runtimeContainer,
  status,
  style,
}: {
  cardRef: Ref<HTMLDivElement>
  connectionState: ConnectionState
  hoverProps: ReturnType<typeof useHoverCard>['hoverProps']
  runtimeContainer: string
  status: SystemStatusState
  style: CSSProperties
}) {
  const { locale, t } = useI18n()
  const { metrics, tokenUsage } = status
  const level = metrics ? worstLevel(metrics) : null
  const levelLabel =
    level === 'critical'
      ? t('shell.status.critical', 'Critical')
      : level === 'warning'
        ? t('shell.status.warning', 'Under load')
        : t('shell.status.normal', 'Normal')
  const rowClassName = 'flex items-baseline justify-between gap-3 text-[12px] leading-5'

  return (
    <TaskbarCard
      cardRef={cardRef}
      hoverProps={hoverProps}
      label={t('shell.status.title', 'System status')}
      style={{ width: 296, ...style }}
      testId="taskbar-status-card"
    >
      <div className="flex items-center justify-between gap-3 px-4 pb-3 pt-4">
        <p className="text-[15px] font-medium leading-5">{t('shell.status.title', 'System status')}</p>
        {level ? (
          <span className="inline-flex items-center gap-2 text-xs text-[color:var(--cp-muted)]">
            <span className="size-1.5 rounded-full" style={{ background: levelColor[level] }} />
            {levelLabel}
          </span>
        ) : null}
      </div>
      {metrics ? (
        <div className="space-y-4 px-4 pb-4">
          <UsageRow
            label={t('shell.status.cpu', 'CPU')}
            percent={metrics.cpu.usagePercent}
            detail={t('shell.status.cpuDetail', '{{model}} · {{cores}} cores', {
              model: metrics.cpu.model,
              cores: metrics.cpu.cores,
            })}
          />
          <UsageRow
            label={t('shell.status.memory', 'Memory')}
            percent={metrics.memory.usagePercent}
            detail={`${formatGb(metrics.memory.usedGb, locale)} / ${formatGb(metrics.memory.totalGb, locale)} GB`}
          />
        </div>
      ) : (
        <p className="px-4 pb-4 text-xs text-[color:var(--cp-muted)]">
          {status.failed
            ? t('shell.status.unavailable', 'System status is unavailable right now.')
            : t('shell.status.loading', 'Reading system status...')}
        </p>
      )}
      <TokenUsageChart usage={tokenUsage} failed={status.tokenUsageFailed} />
      <div className="space-y-1 border-t border-[color:var(--cp-border)] px-4 py-3">
        <div className="mb-2 grid grid-cols-3 gap-3 text-xs" data-testid="taskbar-token-totals" aria-label={t('shell.status.tokenTotals', 'Total tokens')}>
          {([
            ['hour', t('shell.status.tokensHour', '1h')],
            ['fiveHours', t('shell.status.tokensFiveHours', '5h')],
            ['day', t('shell.status.tokensDay', '24h')],
          ] as const).map(([period, label]) => (
            <div key={period} className="flex items-baseline justify-between gap-1" title={`${label} · ${t('shell.status.tokenTotals', 'Total tokens')}: ${tokenUsage ? tokenUsage.totals[period].toLocaleString(locale) : '--'}`}>
              <span className="whitespace-nowrap text-[color:var(--cp-muted)]">{label}</span>
              <span className="font-medium tabular-nums">{tokenUsage ? formatTokens(tokenUsage.totals[period], locale) : '--'}</span>
            </div>
          ))}
        </div>
        {metrics ? (
          <>
            <div className={rowClassName}>
              <span className="text-[color:var(--cp-muted)]">{t('shell.status.network', 'Network')}</span>
              <span className="tabular-nums">
                ↓ {formatRate(metrics.network.rxPerSec, locale)} · ↑ {formatRate(metrics.network.txPerSec, locale)}
              </span>
            </div>
            <div className={rowClassName}>
              <span className="text-[color:var(--cp-muted)]">{t('shell.status.storage', 'Storage')}</span>
              <span className="tabular-nums">
                {formatGb(metrics.disk.usedGb, locale)} / {formatGb(metrics.disk.totalGb, locale)} GB · {formatPercent(metrics.disk.usagePercent, locale)}
              </span>
            </div>
            <div className={rowClassName}>
              <span className="text-[color:var(--cp-muted)]">{t('shell.status.uptime', 'Uptime')}</span>
              <span className="tabular-nums">{formatUptime(metrics.uptimeSeconds, t)}</span>
            </div>
          </>
        ) : null}
        <div className={rowClassName}>
          <span className="text-[color:var(--cp-muted)]">{t('shell.session', 'Session')}</span>
          <span>
            {sessionLabel(runtimeContainer, connectionState, t)}
          </span>
        </div>
      </div>
    </TaskbarCard>
  )
}
