interface StatusBadgeProps {
  status: 'ok' | 'warning' | 'error' | 'unknown'
  label?: string
}

export function StatusBadge({ status, label }: StatusBadgeProps) {
  return (
    <span className="inline-flex items-center gap-1.5 text-xs">
      <span className="aic-dot" data-tone={status === 'unknown' ? 'muted' : status} />
      {label && <span style={{ color: 'var(--cp-text)' }}>{label}</span>}
    </span>
  )
}
