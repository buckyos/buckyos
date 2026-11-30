import { Check } from 'lucide-react'
import { useFormFactor } from '../../../../models/DesktopUIDataModel'

interface StepperProps {
  steps: string[]
  current: number
}

export function Stepper({ steps, current }: StepperProps) {
  const isMobile = useFormFactor() === 'mobile'

  if (isMobile) {
    return (
      <div className="flex flex-col gap-1 py-2">
        <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>
          {`${current + 1} / ${steps.length} · ${steps[current]}`}
        </span>
        <div className="h-1 w-full rounded-full" style={{ background: 'var(--aic-track)' }}>
          <div
            className="h-1 rounded-full transition-[width] duration-300"
            style={{
              width: `${((current + 1) / steps.length) * 100}%`,
              background: 'var(--cp-accent)',
            }}
          />
        </div>
      </div>
    )
  }

  return (
    <div className="flex items-center">
      {steps.map((label, i) => {
        const done = i < current
        const active = i === current
        return (
          <div key={label} className="flex items-center">
            {i > 0 && (
              <div
                className="mx-2 h-px w-6"
                style={{ background: done ? 'var(--cp-text)' : 'var(--aic-line)' }}
              />
            )}
            <div className="flex items-center gap-2">
              <div
                className="aic-num flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-xs font-medium"
                style={{
                  background: active ? 'var(--aic-primary-bg)' : 'transparent',
                  color: active ? 'var(--aic-primary-fg)' : done ? 'var(--cp-text)' : 'var(--cp-muted)',
                  boxShadow: active ? undefined : `inset 0 0 0 1px ${done ? 'var(--cp-text)' : 'var(--aic-line)'}`,
                }}
              >
                {done ? <Check size={12} strokeWidth={2} /> : i + 1}
              </div>
              <span
                className={`whitespace-nowrap text-[13px] ${active ? 'font-medium' : ''}`}
                style={{ color: active || done ? 'var(--cp-text)' : 'var(--cp-muted)' }}
              >
                {label}
              </span>
            </div>
          </div>
        )
      })}
    </div>
  )
}
