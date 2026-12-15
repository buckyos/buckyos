import type { CSSProperties } from 'react'
import type { CardLook } from '@controls/cards'
import { themeStyle } from '../canvas/theme'
import { optionColor } from '../statusLook'

/** A look as the custom properties the card's rules read; a colour of an option is its theme colour. */
export function lookStyle(look: CardLook): CSSProperties {
  const style: Record<string, string> = {}
  const fonts = themeStyle({ heading: look.heading, body: look.body }) as Record<string, string>
  for (const [name, property] of [['accent', '--cards-accent'], ['primary', '--cards-primary'], ['border', '--cards-border'], ['ink', '--card-ink'], ['card', '--card-bg']] as const) {
    const color = optionColor(look[name])
    if (color) style[property] = color
  }
  if (fonts['--read-heading']) style['--card-heading'] = fonts['--read-heading']
  if (fonts['--read-body']) style['--card-body'] = fonts['--read-body']
  for (const name of ['size', 'radius', 'spacing'] as const) if (look[name] !== undefined) style['--card-' + name] = look[name] + 'px'
  if (look.shadow) style['--card-shadow'] = `0 ${Math.round(look.shadow / 3)}px ${look.shadow}px rgb(0 0 0 / 0.16)`
  return style as CSSProperties
}
