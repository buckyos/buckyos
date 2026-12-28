import { createContext, useEffect, useId, type CSSProperties } from 'react'

type Picture = { entity_id: string }
type Font = { url: string; family: string }
export type Tokens = {
  paper?: string; ink?: string; accent?: string; primary?: string; border?: string; card?: string
  radius?: number; spacing?: number; size?: number; shadow?: number
  heading?: 'serif' | 'sans' | 'mono'; body?: 'serif' | 'sans' | 'mono'
}
export type Theme = {
  tokens?: Tokens
  styles?: Record<string, Tokens & { for: string; tokens?: Tokens }>
  variant?: string
  palettes?: Record<string, Tokens>
  art?: Record<string, Record<string, Picture | null>>
  fonts?: Partial<Record<'heading' | 'body', Font | null>>
  creators?: boolean
  images?: boolean
  focus?: number
}

export const ThemeContext = createContext<Theme>({})

export function mergeTheme(base?: Theme, local?: Theme): Theme {
  const variant = local?.variant ?? base?.variant
  const palette = variant && (local?.palettes?.[variant] ?? base?.palettes?.[variant])
  const art = { ...base?.art, ...local?.art }
  if (variant) art[variant] = { ...base?.art?.[variant], ...local?.art?.[variant] }
  return {
    ...base, ...local, art, styles: { ...base?.styles, ...local?.styles },
    tokens: { ...(palette || {}), ...base?.tokens, ...local?.tokens },
    fonts: { ...base?.fonts, ...local?.fonts },
  }
}

export function artId(theme: Theme, slot: string) {
  const id = theme.variant && theme.art?.[theme.variant]?.[slot]?.entity_id
  return theme.images !== false && theme.variant !== 'plain' && typeof id === 'string' ? id : undefined
}

export function validFont(font?: Font | null) {
  if (typeof font?.url !== 'string' || typeof font.family !== 'string' || !/^[\p{L}\p{N} ._-]{1,80}$/u.test(font.family) || !font.family.trim()) return false
  try {
    const url = new URL(font.url)
    return url.protocol === 'https:' && !url.username && !url.password && url.href.length <= 2048
  } catch { return false }
}

function useFont(font?: Font | null) {
  const name = 'aiws-' + useId().replace(/[^a-z0-9_-]/gi, '')
  const url = validFont(font) ? new URL(font!.url).href : undefined
  useEffect(() => {
    if (!url || typeof FontFace === 'undefined') return
    const face = new FontFace(name, 'url(' + JSON.stringify(url) + ')', { display: 'swap' })
    document.fonts.add(face)
    return () => { document.fonts.delete(face) }
  }, [url, name])
  return url ? name : undefined
}

const stacks = { serif: 'var(--aiws-font-serif, ui-serif, serif)', sans: 'var(--aiws-font-sans, system-ui, sans-serif)', mono: 'var(--aiws-font-mono, monospace)' }
function stack(key: unknown, fallback: keyof typeof stacks, font?: string) {
  const family = key === 'serif' || key === 'sans' || key === 'mono' ? key : fallback
  return (font ? font + ', ' : '') + stacks[family]
}

export function themeStyle(tokens?: Tokens): CSSProperties {
  const style: Record<string, string> = {}
  if (!tokens) return style
  for (const name of ['paper', 'ink', 'accent', 'primary', 'border', 'card'] as const) {
    const value = tokens[name]
    if (typeof value === 'string' && /^#[0-9a-f]{6}$/i.test(value)) style['--read-' + name] = value
  }
  for (const [name, min, max] of [['radius', 0, 32], ['spacing', 4, 32], ['size', 12, 28], ['shadow', 0, 20]] as const) {
    const value = tokens[name]
    if (typeof value === 'number' && Number.isFinite(value)) style['--read-' + name] = Math.max(min, Math.min(max, value)) + 'px'
  }
  if (tokens.heading) style['--read-heading'] = stack(tokens.heading, 'serif')
  if (tokens.body) style['--read-body'] = stack(tokens.body, 'sans')
  return style as CSSProperties
}

export function printStyle(theme: Theme) {
  const style: Record<string, string> = { ...themeStyle(theme.tokens) } as Record<string, string>
  for (const key of ['heading', 'body'] as const) {
    const font = theme.fonts?.[key]
    if (validFont(font)) style['--read-' + key] = stack(theme.tokens?.[key], key === 'heading' ? 'serif' : 'sans', JSON.stringify(font!.family))
  }
  return style as CSSProperties
}

export function blockStyle(theme: Theme, kind: string, config?: Record<string, unknown> | null) {
  const named = typeof config?.look === 'string' ? theme.styles?.[config.look] : undefined
  const tokens = named?.for === kind && kind !== 'note' ? named.tokens ?? named : undefined
  const overrides = { ...tokens, ...(config?.tokens as Tokens) }
  const style: Record<string, string> = themeStyle(overrides) as Record<string, string>
  const colors = { ...theme.tokens, ...overrides }
  for (const [name, variable] of [['ink', 'text'], ['primary', 'accent'], ['border', 'border'], ['card', 'surface'], ['paper', 'surface-2']] as const) {
    const v = colors[name]
    if (typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v)) style['--cp-' + variable] = v
  }
  return style as CSSProperties
}

export function useThemeStyle(theme: Theme) {
  const heading = useFont(theme.fonts?.heading)
  const body = useFont(theme.fonts?.body)
  return {
    ...themeStyle(theme.tokens),
    ...(heading ? { '--read-heading': stack(theme.tokens?.heading, 'serif', heading) } : {}),
    ...(body ? { '--read-body': stack(theme.tokens?.body, 'sans', body) } : {}),
  } as CSSProperties
}
