import { openInAppShell } from '../../../../components/conversation/history/messageLinks'

interface SummaryCardProps {
  title: string
  value: string | number
  subtitle?: string
  /** A state worth a dot next to the label; the figure itself stays in the text colour. */
  tone?: 'default' | 'ok' | 'warning' | 'error'
  onClick?: () => void
  /** A web page the card opens, in place of `onClick`. */
  href?: string
}

/** One figure: a label, the figure and a line of context. */
export function SummaryCard({ title, value, subtitle, tone = 'default', onClick, href }: SummaryCardProps) {
  const className = `aic-card flex flex-col p-4 text-left transition-colors md:p-5 ${onClick || href ? 'cursor-pointer hover:bg-[color:var(--cp-surface-2)]' : ''}`
  const content = (
    <>
      <div className="aic-label flex items-center gap-2">
        {tone !== 'default' && <span className="aic-dot" data-tone={tone} />}
        <span className="min-w-0 truncate">{title}</span>
      </div>
      <div className="aic-num mt-2 whitespace-pre-line break-words text-lg font-medium leading-7 md:mt-3 md:text-2xl md:leading-8" style={{ color: 'var(--cp-text)' }}>
        {value}
      </div>
      {subtitle && (
        <div className="aic-label mt-2">
          {subtitle}
        </div>
      )}
    </>
  )
  if (href) return <a href={href} target="_blank" rel="noopener noreferrer" onClick={openInAppShell} className={className}>{content}</a>
  return (
    <div
      role={onClick ? 'button' : undefined}
      tabIndex={onClick ? 0 : undefined}
      onClick={onClick}
      onKeyDown={(event) => {
        if (!onClick) return
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault()
          onClick()
        }
      }}
      className={className}
    >
      {content}
    </div>
  )
}
