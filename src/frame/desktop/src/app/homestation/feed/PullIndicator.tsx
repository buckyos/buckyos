import { RotateCw } from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import type { RefObject } from 'react'
import { PULL_TRIGGER, usePullToRefresh } from './pullToRefresh'

/** The round mark below the host's title row: it turns with the pull and spins while the check runs. */
export function PullIndicator({ scrollRef, refresh }: { scrollRef: RefObject<HTMLElement | null>; refresh: (() => Promise<void>) | null }) {
  const { t } = useI18n()
  // Here and not in the feed: a pull re-renders the mark, not the cards.
  const { pull, refreshing } = usePullToRefresh(scrollRef, refresh)
  if (!pull && !refreshing) return null
  const ready = pull >= PULL_TRIGGER
  const offset = refreshing ? PULL_TRIGGER / 2 : pull / 2
  return (
    <div
      className="pointer-events-none absolute left-1/2 z-20 flex h-9 w-9 items-center justify-center rounded-full"
      style={{
        top: `calc(var(--buckyos-inset-top, 0px) + ${offset}px)`,
        transform: 'translateX(-50%)',
        background: 'var(--hs-column)',
        border: '1px solid var(--hs-line)',
        color: ready || refreshing ? 'var(--cp-text)' : 'var(--cp-muted)',
        opacity: refreshing ? 1 : Math.min(1, pull / PULL_TRIGGER),
      }}
      role={refreshing ? 'status' : undefined}
      aria-label={refreshing ? t('homestation.refresh.checking', 'Checking for new items') : undefined}
      data-testid="hs-pull-refresh"
      data-state={refreshing ? 'refreshing' : ready ? 'ready' : 'pulling'}
    >
      <RotateCw size={18} className={refreshing ? 'animate-spin' : undefined} style={refreshing ? undefined : { transform: `rotate(${Math.round((pull / PULL_TRIGGER) * 270)}deg)` }} />
    </div>
  )
}
