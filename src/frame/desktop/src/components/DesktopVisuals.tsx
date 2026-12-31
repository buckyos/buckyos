import clsx from 'clsx'
import { LayoutGrid } from 'lucide-react'
import type { AppDefinition } from '../models/ui'
import { appIcons } from './appIcons'
import { panelToneClasses } from './DesktopVisualTokens'
import { ObjectImage } from '../presentation/ObjectIcon'

export function TierBadge({ tier }: { tier: AppDefinition['tier'] }) {
  const tone: keyof typeof panelToneClasses =
    tier === 'system' ? 'accent' : tier === 'sdk' ? 'success' : 'warning'

  return (
    <span
      className={clsx(
        'inline-flex rounded-full px-2.5 py-1 text-[10px] font-semibold uppercase tracking-[0.18em]',
        panelToneClasses[tone],
      )}
    >
      {tier}
    </span>
  )
}

export function AppIcon({
  iconKey,
  iconUrl,
  fill = false,
  monochrome = false,
  className,
  style,
}: {
  iconKey: string
  /** Image shown instead of the built-in icon; the icon stays as the fallback when it fails to load. */
  iconUrl?: string
  /** The image covers the whole icon tile instead of the glyph area. */
  fill?: boolean
  monochrome?: boolean
  className?: string
  style?: React.CSSProperties
}) {
  const Icon = appIcons[iconKey as keyof typeof appIcons] ?? LayoutGrid
  const workspaceIcon = iconKey === 'aiworkspace'
  if (iconKey === 'aiworkspace-item' || (workspaceIcon && monochrome)) {
    const size = fill ? '70%' : '100%'
    const mark = (
      <img
        src="/aiworkspace/icon-white.svg"
        alt=""
        draggable={false}
        className={clsx('relative z-10 shrink-0 object-contain', className)}
        style={{
          width: size,
          height: size,
          filter: fill ? undefined : 'drop-shadow(0 0 0.5px #17191cee) drop-shadow(0 1px 0.6px #12151b99)',
          ...style,
        }}
      />
    )
    if (!iconUrl) return mark
    return <ObjectImage icons={[iconUrl]} fallback={mark} className={clsx('relative z-10 shrink-0 object-cover', className)}
      style={{ width: '100%', height: '100%', ...style }} />
  }

  const tileImage = workspaceIcon || iconKey === 'my-sn-account'
  const size = fill ? 'var(--icon-size)' : tileImage ? '100%' : 'calc(var(--icon-size) * 0.5)'
  return (
    <ObjectImage
      icons={workspaceIcon ? [iconUrl, '/aiworkspace/icon.svg'] : [iconUrl]}
      className={clsx('relative z-10 shrink-0', tileImage ? 'object-contain' : 'object-cover', !tileImage && !fill && 'rounded-full', className)}
      style={{ width: size, height: size, ...style }}
      fallback={
        <Icon
          className={clsx('relative z-10', className)}
          style={{ width: 'calc(var(--icon-size) * 0.5)', height: 'calc(var(--icon-size) * 0.5)', ...style }}
        />
      }
    />
  )
}
