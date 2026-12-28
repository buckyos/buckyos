import type { ReactNode } from 'react'

interface EmptyStateProps {
  icon: ReactNode
  title: string
  description?: string
  action?: { label: string; onClick: () => void }
}

export function EmptyState({ icon, title, description, action }: EmptyStateProps) {
  return (
    <div className="flex flex-col items-center justify-center px-4 py-8 text-center md:py-16">
      <div className="mb-4" style={{ color: 'var(--cp-muted)' }}>
        {icon}
      </div>
      <h2 className="mb-2 text-base font-medium md:text-lg" style={{ color: 'var(--cp-text)' }}>
        {title}
      </h2>
      {description && (
        <p className="mb-6 max-w-md text-sm" style={{ color: 'var(--cp-muted)' }}>
          {description}
        </p>
      )}
      {action && (
        <button type="button" onClick={action.onClick} className="aic-btn aic-btn-primary min-h-10 px-5">
          {action.label}
        </button>
      )}
    </div>
  )
}
