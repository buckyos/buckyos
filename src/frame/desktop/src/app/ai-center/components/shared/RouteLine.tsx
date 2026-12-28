import { ExactModelLabel } from '../policy/PolicyWidgets'

/** A switch from one exact model to another, drawn as a short wire that ends on the model that served. */
export function RouteLine({ from, to, title, className = '', testId }: { from: string; to: string; title?: string; className?: string; testId?: string }) {
  return (
    <span className={`aic-route ${className}`} title={title} data-testid={testId}>
      <span className="aic-route-from min-w-0"><ExactModelLabel exactModel={from} /></span>
      <span className="aic-route-wire" aria-hidden />
      <span className="sr-only">→</span>
      <ExactModelLabel exactModel={to} />
    </span>
  )
}
