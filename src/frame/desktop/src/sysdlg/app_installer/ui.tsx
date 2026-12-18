/* eslint-disable react-refresh/only-export-components */
import { AlertTriangle } from 'lucide-react'
import type { ReactNode } from 'react'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'

export function Button({ children, onClick, disabled, primary, testId, type = 'button', danger }: {
  children: ReactNode
  onClick?: () => void
  disabled?: boolean
  primary?: boolean
  danger?: boolean
  testId?: string
  type?: 'button' | 'submit'
}) {
  return (
    <button
      type={type}
      onClick={onClick}
      disabled={disabled}
      data-testid={testId}
      className={`inline-flex min-h-11 items-center justify-center gap-2 rounded-xl border px-4 py-2 text-sm font-semibold disabled:cursor-not-allowed disabled:opacity-40 ${primary
        ? 'border-[var(--cp-accent)] bg-[var(--cp-accent)] text-[var(--cp-surface-opaque)]'
        : danger ? 'border-[var(--cp-danger)] bg-[var(--cp-surface)] text-[var(--cp-danger)]'
        : 'border-[var(--cp-border)] bg-[var(--cp-surface)] text-[var(--cp-text)]'}`}
    >
      {children}
    </button>
  )
}

export function Row({ label, children, testId }: { label: string; children: ReactNode; testId?: string }) {
  return (
    <div data-testid={testId} className="grid gap-1 border-b border-[var(--cp-border)] py-3 text-sm last:border-b-0 sm:grid-cols-[160px_minmax(0,1fr)]">
      <dt className="text-[var(--cp-muted)]">{label}</dt>
      <dd className="min-w-0 break-words">{children}</dd>
    </div>
  )
}

export type Tone = 'ok' | 'info' | 'warn' | 'danger' | 'neutral'
const TONE: Record<Tone, string> = {
  ok: 'var(--cp-success)',
  info: 'var(--cp-accent)',
  warn: 'var(--cp-warning)',
  danger: 'var(--cp-danger)',
  neutral: 'var(--cp-muted)',
}

export function Dot({ tone }: { tone: Tone }) {
  return <span aria-hidden className="inline-block size-2 shrink-0 rounded-full" style={{ background: TONE[tone] }} />
}

export function toneColor(tone: Tone): string {
  return TONE[tone]
}

export function Notice({ tone = 'info', children, testId, title }: { tone?: Tone; children?: ReactNode; testId?: string; title?: ReactNode }) {
  const border = tone === 'info' || tone === 'neutral' ? 'var(--cp-border)' : TONE[tone]
  return (
    <div role={tone === 'danger' ? 'alert' : undefined} data-testid={testId} className="flex items-start gap-2 rounded-xl border p-3 text-sm" style={{ borderColor: border }}>
      {tone === 'warn' || tone === 'danger' ? <AlertTriangle size={16} className="mt-0.5 shrink-0" style={{ color: border }} aria-hidden /> : null}
      <div className="min-w-0 break-words">
        {title ? <p className="font-semibold">{title}</p> : null}
        {children ? <div className={title ? 'mt-1' : undefined}>{children}</div> : null}
      </div>
    </div>
  )
}

export function Section({ title, children, testId }: { title: ReactNode; children: ReactNode; testId?: string }) {
  return (
    <section data-testid={testId} className="space-y-2">
      <h3 className="text-sm font-semibold">{title}</h3>
      {children}
    </section>
  )
}

export function Busy({ label }: { label: string }) {
  return (
    <p role="status" className="flex items-center gap-2 text-sm">
      <LoadingOrb size={17} decorative />
      {label}
    </p>
  )
}

/** The error of a call: its message, and the code it came with folded under it. */
export function CallError({ error, testId }: { error: { code: string; message: string; details?: unknown } | null; testId?: string }) {
  const { t } = useI18n()
  if (!error) return null
  const known = t(`appInstaller.error.${error.code}`, '', detailVariables(error.details))
  return (
    <Notice tone="danger" testId={testId ?? 'app-installer-call-error'}>
      <p>{known || error.message}</p>
      {known && error.message ? <p className="mt-1 break-all text-xs text-[var(--cp-muted)]">{error.message}</p> : null}
      <code className="mt-1 block break-all text-xs text-[var(--cp-muted)]">{error.code}</code>
    </Notice>
  )
}

/** Scalar `InstallError.details` (e.g. `published_version`) for the localized text of an error code. */
export function detailVariables(details: unknown): Record<string, string | number> | undefined {
  if (!details || typeof details !== 'object' || Array.isArray(details)) return undefined
  const variables: Record<string, string | number> = {}
  for (const [key, value] of Object.entries(details)) {
    if (typeof value === 'string' || typeof value === 'number') variables[key] = value
  }
  return variables
}

export function Footer({ children }: { children: ReactNode }) {
  return <footer className="flex flex-wrap justify-end gap-2 border-t border-[var(--cp-border)] pt-4 max-sm:[&>*]:flex-1">{children}</footer>
}

export function formatBytes(bytes: number | undefined | null, locale: string): string {
  if (bytes === undefined || bytes === null || !Number.isFinite(bytes)) return '—'
  const units = ['B', 'KB', 'MB', 'GB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit++ }
  return `${value.toLocaleString(locale, { maximumFractionDigits: unit ? 1 : 0 })} ${units[unit]}`
}

/** The text of a language map (AppDoc `presentation`, endpoint descriptions) for this locale. */
export function localized(map: Record<string, string> | undefined, locale: string): string | undefined {
  if (!map) return undefined
  const lang = locale.toLowerCase()
  return map[locale] ?? map[lang] ?? map[lang.split('-')[0]] ?? map.en ?? Object.values(map)[0]
}
