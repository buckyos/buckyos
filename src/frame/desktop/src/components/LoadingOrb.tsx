import { useId } from 'react'
import './LoadingOrb.css'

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
  role = 'status',
  animated = true,
  monochrome = false,
}: {
  size?: number
  className?: string
  label?: string
  decorative?: boolean
  role?: 'status' | 'progressbar'
  animated?: boolean
  monochrome?: boolean
}) {
  const gradient = useId()
  return (
    <svg
      role={decorative ? undefined : role}
      aria-label={decorative ? undefined : label}
      aria-hidden={decorative || undefined}
      className={className ? `cp-orb ${className}` : 'cp-orb'}
      width={size}
      height={size}
      viewBox="8 8 48 48"
      fill="none"
    >
      {!monochrome && (
        <defs>
          <linearGradient id={gradient} gradientUnits="userSpaceOnUse" x1="21" y1="50" x2="40" y2="14">
            <stop stopColor="var(--cp-accent)" />
            <stop offset="1" stopColor="var(--cp-app-violet)" />
          </linearGradient>
        </defs>
      )}
      <g transform="translate(1.5 0) rotate(14 32 32)" stroke={monochrome ? 'currentColor' : `url(#${gradient})`}>
        {animated && <g opacity="0.4">{mark}</g>}
        <g className={animated ? 'cp-orb__ink' : undefined}>{mark}</g>
      </g>
    </svg>
  )
}
