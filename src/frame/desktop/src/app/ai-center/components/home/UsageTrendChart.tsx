import { useMemo, useState } from 'react'
import type { UsageTotals } from '../../../../api/aicc_mgr'

type TrendPoint = UsageTotals['trend'][number]

/** 1, 2, 2.5, 5 × 10^n: the smallest round number at or above `value`, so the grid lines read cleanly. */
function niceCeil(value: number): number {
  if (value <= 0) return 1
  const power = 10 ** Math.floor(Math.log10(value))
  for (const step of [1, 2, 2.5, 5, 10]) {
    if (step * power >= value) return step * power
  }
  return 10 * power
}

function pointDate(point: TrendPoint): Date | null {
  // Older fixtures use MM-DD; the service sends YYYY-MM-DD local calendar dates.
  const date = new Date(`${point.timestamp.length === 5 ? '2000-' : ''}${point.timestamp}T00:00:00`)
  return Number.isNaN(date.getTime()) ? null : date
}

/** Tokens per day over the last 30 days: neutral bars, the latest day in the accent, a readout on hover. */
export function UsageTrendChart({ points, locale, title, idleLabel, formatTokens, formatCost, tokensLabel, compact = false }: {
  points: TrendPoint[]
  locale: string
  title: string
  idleLabel: string
  formatTokens: (tokens: number) => string
  formatCost: (point: TrendPoint) => string
  tokensLabel: (count: string) => string
  compact?: boolean
}) {
  const [hover, setHover] = useState<number | null>(null)
  const dates = useMemo(() => ({
    short: new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric' }),
  }), [locale])
  const top = niceCeil(Math.max(0, ...points.map((point) => point.tokens)))
  const last = points.length - 1
  const labelEvery = compact ? 10 : 7
  const dateText = (point: TrendPoint) => {
    const date = pointDate(point)
    return date ? dates.short.format(date) : point.timestamp
  }
  const hovered = hover == null ? null : points[hover]
  const readout = hovered
    ? [dateText(hovered), tokensLabel(formatTokens(hovered.tokens)), formatCost(hovered)].filter((part) => part && part !== '-').join(' · ')
    : idleLabel

  return (
    <div className="flex min-w-0 flex-col">
      <div className="flex min-h-5 flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <h3 className="aic-section-title">{title}</h3>
        <span className="aic-num text-[13px]" style={{ color: hovered ? 'var(--cp-text)' : 'var(--cp-muted)' }} aria-live="polite">
          {readout}
        </span>
      </div>
      <div className={`relative mt-5 ${compact ? 'h-40' : 'h-56'}`} role="img" aria-label={`${title} · ${idleLabel}`}>
        {[1, 0.5, 0].map((ratio) => (
          <div
            key={ratio}
            className="pointer-events-none absolute left-0 right-0 flex items-center gap-2"
            style={{ top: `${(1 - ratio) * 100}%`, transform: 'translateY(-50%)' }}
          >
            <span className="w-10 shrink-0 text-right font-mono text-[11px] leading-4 tabular-nums" style={{ color: 'var(--cp-muted)' }}>
              {ratio === 0 ? '0' : formatTokens(top * ratio)}
            </span>
            <span className="h-px flex-1" style={{ background: ratio === 0 ? 'var(--aic-line)' : 'var(--aic-grid)' }} />
          </div>
        ))}
        <div className="absolute bottom-0 left-12 right-0 top-0 flex items-end gap-[3px]" onMouseLeave={() => setHover(null)}>
          {points.map((point, index) => {
            const height = point.tokens > 0 ? Math.max(2, (point.tokens / top) * 100) : 0
            return (
              <div
                key={point.timestamp}
                className="aic-trend-col flex h-full min-w-0 flex-1 items-end"
                onMouseEnter={() => setHover(index)}
              >
                <div
                  className="aic-trend-bar w-full rounded-t-[2px]"
                  data-today={index === last}
                  data-active={hover === index}
                  style={{ height: point.tokens > 0 ? `${height}%` : '2px', opacity: point.tokens > 0 ? 1 : 0.5 }}
                />
              </div>
            )
          })}
        </div>
      </div>
      <div className="relative ml-12 mt-2 h-4">
        {points.map((point, index) => {
          const show = index === last || (index % labelEvery === 0 && last - index >= labelEvery / 2)
          if (!show) return null
          const center = ((index + 0.5) / points.length) * 100
          return (
            <span
              key={point.timestamp}
              className="absolute top-0 whitespace-nowrap font-mono text-[11px] leading-4 tabular-nums"
              style={{
                left: `${center}%`,
                transform: index === last ? 'translateX(-100%)' : 'translateX(-50%)',
                color: index === last ? 'var(--cp-text)' : 'var(--cp-muted)',
              }}
            >
              {dateText(point)}
            </span>
          )
        })}
      </div>
    </div>
  )
}
