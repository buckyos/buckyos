import { useContext } from 'react'
import type { Json } from '../../api/types'
import { useWorkspaceSettings } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { ThemeContext } from '../canvas/theme'

export type Picture = { asset: string; slice?: number[]; size?: number[]; at?: string; anchor?: string }
type Look = { title: string; background: string; color: string; accent?: string; background_image?: Picture; inset?: number[]
  fix?: Picture; decoration?: Picture[]; radius?: number; shadow?: number; tint?: boolean; tilt?: boolean; font?: string }
type Theme = { styles?: Record<string, Look & { for: string }>; note_look?: string }
const ink = '#392f16'
const labels: Record<string, string> = {
  sticky: 'aiworkspace.blocks.note.sticky', magnet: 'aiworkspace.blocks.note.magnet', pin: 'aiworkspace.blocks.note.pin',
  tape: 'aiworkspace.blocks.note.tape', postcard: 'aiworkspace.blocks.note.postcard', bubble: 'aiworkspace.blocks.note.bubble',
}
const system: Record<string, Omit<Look, 'title'>> = {
  sticky: { background: '#fff2cc', color: ink, tint: true },
  magnet: { background: '#d4ece7', color: '#193f40', radius: 16, tint: true, inset: [15, 12, 10, 12] },
  pin: { background: '#fffdfa', color: '#263647', inset: [16, 12, 10, 12] },
  tape: { background: '#ffe5cd', color: ink, tint: true, inset: [16, 12, 10, 12] },
  postcard: { background: '#fff7e5', color: '#352c23', background_image: { asset: '', slice: [40, 56, 16, 16] }, inset: [14, 16, 14, 16] },
  bubble: { background: '#e5ebff', color: '#1e3048', tint: true, background_image: { asset: '', slice: [24, 24, 40, 66] }, inset: [10, 14, 26, 14] },
}

const color = (c: unknown) => typeof c === 'string' && /^#[0-9a-f]{6}$/i.test(c)
function luminance(c: string) {
  return [1, 3, 5].reduce((sum, start, i) => {
    const v = parseInt(c.slice(start, start + 2), 16) / 255
    return sum + [0.2126, 0.7152, 0.0722][i] * (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
  }, 0) + 0.05
}
function contrast(bg: string, fg: string) {
  const ratio = luminance(bg) / luminance(fg)
  return Math.max(ratio, 1 / ratio) >= 4.5
}
export function validInsets(v: unknown): v is number[] {
  return Array.isArray(v) && v.length === 4 && v.every((n) => Number.isFinite(n) && n >= 0 && n <= 256)
}

export function useLooks() {
  const { t } = useAiwsText()
  const { value } = useWorkspaceSettings()
  const theme = useContext(ThemeContext) as Theme
  const looks = new Map<string, Look>()
  for (const [id, look] of Object.entries({ ...(value.theme as Theme | undefined)?.styles, ...theme.styles })) {
    if (look?.for === 'note' && typeof look.title === 'string' && color(look.background) && color(look.color)
      && contrast(look.background, look.color) && (!look.background_image || validInsets(look.inset)) && !Object.hasOwn(system, id)) looks.set(id, look)
  }
  for (const [id, look] of Object.entries(system)) looks.set(id, { ...look, title: t(labels[id]) })
  return { looks, fonts: value.fonts }
}

export const shades = {
  lemon: { color: '#fff09c', label: 'aiworkspace.blocks.note.lemon' },
  rose: { color: '#ffced1', label: 'aiworkspace.blocks.note.rose' },
  mint: { color: '#c8efca', label: 'aiworkspace.blocks.note.mint' },
  sky: { color: '#c6e7fc', label: 'aiworkspace.blocks.note.sky' },
  lilac: { color: '#e5d7ff', label: 'aiworkspace.blocks.note.lilac' },
  ivory: { color: '#fffae9', label: 'aiworkspace.blocks.note.ivory' },
}

export function paperLook(looks: Map<string, Look>, style?: Record<string, Json>, wall?: boolean) {
  const name = typeof style?.look === 'string' && looks.has(style.look) ? style.look : 'sticky'
  const look = looks.get(name)!
  const bg = look.tint && color(style?.color) ? String(style?.color) : wall && name === 'sticky' ? shades.lemon.color : look.background
  const fg = contrast(bg, look.color) ? look.color : luminance(bg) > 0.18 ? '#161616' : '#ffffff'
  return { name, look, bg, fg, accent: color(look.accent) ? look.accent : fg }
}
