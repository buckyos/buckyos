import clsx from 'clsx'
import { useId } from 'react'

const mark = (
  <>
    <path pathLength="100" strokeWidth="6" d="M24 11V49C35 46.5 43 42 43 35C43 27.5 34 28 24 34" />
    <path pathLength="100" strokeWidth="3.5" d="M32 53V11" />
  </>
)

export function LoadingOrb({
  size = 56,
  className,
  label = 'Loading',
  decorative = false,
}: {
  size?: number
  className?: string
  label?: string
  decorative?: boolean
}) {
  const gradient = useId()
  return (
    <svg
      role={decorative ? undefined : 'status'}
      aria-label={decorative ? undefined : label}
      aria-hidden={decorative || undefined}
      className={clsx('cp-orb', className)}
      width={size}
      height={size}
      viewBox="8 8 48 48"
      fill="none"
    >
      <defs>
        <linearGradient id={gradient} gradientUnits="userSpaceOnUse" x1="21" y1="50" x2="40" y2="14">
          <stop stopColor="var(--cp-accent)" />
          <stop offset="1" stopColor="var(--cp-app-violet)" />
        </linearGradient>
      </defs>
      <g transform="translate(1.5 0) rotate(14 32 32)" stroke={`url(#${gradient})`}>
        <g opacity="0.4">{mark}</g>
        <g className="cp-orb__ink">{mark}</g>
      </g>
    </svg>
  )
}
