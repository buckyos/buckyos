/* eslint-disable react-refresh/only-export-components -- how an option looks: its icon, its colours, the hook for image icons */
/* How an option looks (待办与日历 TODO T2): an option of a select field may carry a colour (`#rrggbb` or a theme
 * colour) and an icon (a built-in name, or an image of the Workspace). A to-do's status draws its icon where the check
 * box is; the list, the board, the calendar and a table's cell all read the same look from here. */

import { useCallback, useMemo, type CSSProperties } from 'react'
import { FOLD_SVG, STATUS_ICON_SVG } from '@controls/schedule'
import { statusLook, type StatusLook } from 'buckyos'
import type { AssetContent, OptionDef } from '../api/types'
import { useLoad, useOutlineVersion, useStore } from '../state/hooks'
import { AssetBlobImage } from './extensions/AssetBlobImage'
import { paint } from './controls/data/ProjectedView'

/** An option colour as a colour of a template (a theme token or `#rrggbb`): the theme colours follow light and dark. */
const COLOR_TOKEN: Record<string, string> = { accent: 'accent', green: 'success', amber: 'warning', red: 'danger', blue: '#3b82f6', purple: '#8b5cf6', gray: 'muted' }

export function optionToken(color: string | null | undefined): string | null {
  if (!color) return null
  return COLOR_TOKEN[color] ?? (/^#[0-9a-fA-F]{6}$/.test(color) ? color : null)
}

/** The CSS colour of an option colour, or undefined. */
export function optionColor(color: string | null | undefined): string | undefined {
  return paint(optionToken(color))
}

/** A pill in the option's colour: the colour as text on a wash of itself. */
export function optionPillStyle(option: { color?: string } | undefined): CSSProperties | undefined {
  const color = optionColor(option?.color)
  return color ? { color, background: `color-mix(in srgb, ${color} 16%, transparent)` } : undefined
}

export interface OptionImage { object_id: string; media_type: string }
export type OptionImages = ReadonlyMap<string, OptionImage>

const NO_IMAGES: OptionImages = new Map()

/** The images options use as icons, by entity id (read once; an unreadable one is left out and its status falls back
 * to the default icon). */
export function useOptionImages(options: readonly OptionDef[] | undefined): OptionImages {
  const store = useStore()
  useOutlineVersion()
  const ids = useMemo(() => [...new Set((options ?? []).map((o) => (o.icon && typeof o.icon === 'object' ? (o.icon as { entity_id?: string }).entity_id : undefined)).filter((id): id is string => typeof id === 'string'))].sort(), [options])
  const key = ids.join(',')
  const load = useCallback(async (): Promise<OptionImages> => {
    if (!key) return NO_IMAGES
    const out = new Map<string, OptionImage>()
    await Promise.all(key.split(',').map(async (id) => {
      try {
        const read = await store.readBatched<AssetContent>(id)
        const media = store.outline.get(id)?.media_type
        if (read.content.payload?.object_id && media?.startsWith('image/')) out.set(id, { object_id: read.content.payload.object_id, media_type: media })
      } catch { /* unreadable: the default icon */ }
    }))
    return out
  }, [store, key])
  return useLoad(load).data ?? NO_IMAGES
}

/** What a template's item scope carries about a status (`TODO_ITEM_SCOPE` of the control's contract). */
export interface StatusScope {
  status_icon?: string
  status_svg?: { viewBox: string; body: string }
  status_image?: OptionImage
  status_color: string
  title_style: StatusLook['title']
  title_color: string
  title_strike: boolean
}

/** The look of `status` for a template: `option` its option (colour, icon), `style` the control's
 * `config.status_style`, `images` the option images read so far. */
export function statusScope(status: string, option: OptionDef | undefined, style: unknown, images: OptionImages = NO_IMAGES): StatusScope {
  const look = statusLook(status, option, style)
  const image = typeof look.icon === 'object' ? images.get(look.icon.entity_id) : undefined
  // an image that cannot be read (yet): the default icon of the status
  const name = typeof look.icon === 'string' && STATUS_ICON_SVG[look.icon] ? look.icon : image ? undefined : statusLook(status).icon as string
  return {
    ...(name ? { status_icon: name, status_svg: STATUS_ICON_SVG[name] } : {}),
    ...(image ? { status_image: image } : {}),
    status_color: optionToken(look.color) ?? (name === 'check' ? 'accent' : 'muted'),
    title_style: look.title,
    title_color: look.title === 'plain' ? 'text' : 'muted',
    title_strike: look.title === 'strike',
  }
}

/** A status icon drawn outside a template (a menu, a column head, a detail panel). */
export function StatusIcon({ scope, size = 16 }: { scope: StatusScope; size?: number }) {
  if (scope.status_image) {
    return <span className="aiws-status-icon is-image" style={{ width: size, height: size, display: 'inline-flex', flex: '0 0 auto' }} aria-hidden="true">
      <AssetBlobImage objectId={scope.status_image.object_id} mediaType={scope.status_image.media_type} alt="" fit="contain" />
    </span>
  }
  const svg = scope.status_svg
  if (!svg) return null
  return <svg className="aiws-status-icon" viewBox={svg.viewBox} width={size} height={size} aria-hidden="true" data-icon={scope.status_icon}
    style={{ '--aiws-shape-stroke': paint(scope.status_color) ?? 'currentColor', flex: '0 0 auto' } as CSSProperties} dangerouslySetInnerHTML={{ __html: svg.body }} />
}

/** A built-in icon by name (the icon chooser of the status settings). */
export function BuiltinStatusIcon({ name, color, size = 16 }: { name: string; color?: string | null; size?: number }) {
  const svg = STATUS_ICON_SVG[name]
  if (!svg) return null
  return <svg viewBox={svg.viewBox} width={size} height={size} aria-hidden="true" style={{ '--aiws-shape-stroke': optionColor(color) ?? 'currentColor' } as CSSProperties} dangerouslySetInnerHTML={{ __html: svg.body }} />
}

export { FOLD_SVG, STATUS_ICON_SVG }
