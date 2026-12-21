/* ── Object icons: the first loadable candidate image, else the kind's default ── */

import clsx from 'clsx'
import { useEffect, useState, type CSSProperties, type ReactNode } from 'react'
import { initialOf } from './model'

const RETRY_DELAYS_MS = [2_000, 8_000, 30_000]
const pendingRetries = new Map<string, ReturnType<typeof createRetryQueue>>()

function createRetryQueue(src: string) {
  const listeners = new Set<() => void>()
  const controller = new AbortController()
  const { signal } = controller
  let timer: number | undefined
  let readyAt = Infinity

  function cancel() {
    if (signal.aborted) return
    controller.abort()
    window.clearTimeout(timer)
    pendingRetries.delete(src)
  }

  function run() {
    if (signal.aborted || document.hidden || !navigator.onLine) return
    cancel()
    for (const retry of listeners) retry()
  }

  function resume() {
    if (Date.now() >= readyAt) run()
  }

  window.addEventListener('online', resume, { signal })
  window.addEventListener('focus', resume, { signal })
  document.addEventListener('visibilitychange', resume, { signal })

  function subscribe(attempt: number, retry: () => void) {
    const delay = RETRY_DELAYS_MS[attempt]
    if (timer === undefined && delay !== undefined) timer = window.setTimeout(run, delay)
    const cooldown = attempt > RETRY_DELAYS_MS.length ? 30_000 : 2_000
    readyAt = Math.min(readyAt, attempt === 0 ? 0 : Date.now() + cooldown)
    listeners.add(retry)
    return () => {
      listeners.delete(retry)
      if (!listeners.size) cancel()
    }
  }

  pendingRetries.set(src, subscribe)
  return subscribe
}

interface ObjectImageProps {
  icons: readonly (string | null | undefined)[]
  alt?: string
  className?: string
  style?: CSSProperties
  fallback: ReactNode
}

function ImageCandidate({
  src, alt = '', className, style, fallback,
}: Omit<ObjectImageProps, 'icons'> & { src: string }) {
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    if (!failed || /^(data|blob):/i.test(src)) return
    const subscribe = pendingRetries.get(src) ?? createRetryQueue(src)
    return subscribe(attempt, () => {
      setAttempt(attempt + 1)
      setFailed(false)
    })
  }, [src, failed, attempt])

  const retrying = attempt > 0
  return (
    <>
      {!failed && (
        <img
          src={src}
          alt={alt}
          draggable={false}
          className={className}
          style={retrying ? { display: 'none' } : style}
          onError={() => setFailed(true)}
          onLoad={retrying ? () => setAttempt(0) : undefined}
        />
      )}
      {(failed || retrying) && fallback}
    </>
  )
}

export function ObjectImage({ icons, fallback, ...props }: ObjectImageProps) {
  const candidates = new Set(icons.filter((icon): icon is string => Boolean(icon)))
  return [...candidates].reduceRight<ReactNode>(
    (next, src) => <ImageCandidate key={src} src={src} {...props} fallback={next} />,
    fallback,
  )
}

/** A round (people, Agents) or rounded-square (Zone, apps) icon with a loading and fallback state. */
export function ObjectAvatar({
  title,
  icons,
  size,
  shape = 'circle',
  fallbackIcon,
  tone = 'var(--cp-accent)',
  loading = false,
  decorative = false,
  className,
  testId,
}: {
  title: string
  icons: readonly (string | null | undefined)[]
  size: number
  shape?: 'circle' | 'square'
  /** Default glyph when no image loads; the title's initial otherwise. */
  fallbackIcon?: ReactNode
  tone?: string
  loading?: boolean
  /** Next to a visible name the image adds nothing for screen readers. */
  decorative?: boolean
  className?: string
  testId?: string
}) {
  const radius = shape === 'circle' ? '9999px' : `${Math.round(size * 0.24)}px`
  const box: CSSProperties = { width: size, height: size, borderRadius: radius }
  const alt = decorative ? '' : title
  const fallback = loading ? (
    <span
      aria-hidden="true"
      className="block animate-pulse"
      style={{ ...box, background: 'color-mix(in srgb, var(--cp-muted) 18%, var(--cp-surface))' }}
    />
  ) : (
    <span
      role={decorative ? undefined : 'img'}
      aria-label={decorative ? undefined : title}
      aria-hidden={decorative ? true : undefined}
      className="flex items-center justify-center font-display font-semibold"
      style={{
        ...box,
        fontSize: Math.round(size * 0.4),
        background: `color-mix(in srgb, ${tone} 16%, var(--cp-surface))`,
        color: `color-mix(in srgb, ${tone} 80%, var(--cp-text))`,
      }}
    >
      {fallbackIcon ?? initialOf(title)}
    </span>
  )
  return (
    <span className={clsx('relative inline-flex shrink-0', className)} style={box} data-testid={testId}>
      <ObjectImage
        icons={icons}
        alt={alt}
        className="block object-cover"
        style={box}
        fallback={fallback}
      />
    </span>
  )
}
