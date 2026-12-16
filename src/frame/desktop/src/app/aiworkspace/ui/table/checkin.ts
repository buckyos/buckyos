import { isTimeZone } from 'buckyos'
import { contrast, isHex, type Rgb } from '@controls/cards'
import type { Json } from '../../api/types'

export const stampStyles = ['classic', 'ticket', 'petal'] as const
export type StampStyle = typeof stampStyles[number]
export type CheckinKind = 'arrive' | 'leave'
export type Palette = { accent: string; paper: string; ink: string; stamp_inks: Record<StampStyle, string> }

const standard: Palette = {
  accent: '#345875', paper: '#FFFCF5', ink: '#24272A',
  stamp_inks: { classic: '#A63631', ticket: '#305987', petal: '#316953' },
}

export const presets: Record<'vermilion' | 'bamboo', Palette> = {
  vermilion: {
    accent: '#B93B24', paper: '#FFFBF1', ink: '#282622',
    stamp_inks: { classic: '#C33321', ticket: '#235D91', petal: '#207665' },
  },
  bamboo: {
    accent: '#26684F', paper: '#F4F8ED', ink: '#284036',
    stamp_inks: { classic: '#236548', ticket: '#355F78', petal: '#785539' },
  },
}

const segmenter = typeof Intl.Segmenter === 'function' ? new Intl.Segmenter(undefined, { granularity: 'grapheme' }) : null
export function splitText(value: string): string[] {
  return segmenter ? Array.from(segmenter.segment(value), part => part.segment) : Array.from(value)
}

export function object(value: unknown): Record<string, Json> {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, Json> : {}
}

function rgb(hex: string): Rgb {
  const value = Number.parseInt(hex.slice(1), 16)
  return [value >> 16, (value >> 8) & 255, value & 255]
}

function foreground(paper: string) {
  const bg = rgb(paper)
  return contrast(bg, [0, 0, 0]) >= contrast(bg, [255, 255, 255]) ? '#000000' : '#FFFFFF'
}

function zone(value: unknown) {
  return typeof value === 'string' && isTimeZone(value) ? value : undefined
}

export function checkinSettings(ext: unknown, defaults?: unknown) {
  const local = object(object(ext).checkin)
  const sources = [local, object(defaults)]
  const colors = [...sources.map(s => object(s.palette)), standard]
  const paper = colors.map(p => p.paper).find(isHex) ?? standard.paper
  const readable = (values: unknown[]) => values.filter(isHex).find(color => contrast(rgb(color), rgb(paper)) >= 4.5) ?? foreground(paper)
  const stamp = (style: StampStyle) => readable(colors.map(p => object(p.stamp_inks)[style]))
  const palette: Palette = {
    accent: readable(colors.map(p => p.accent)), ink: readable(colors.map(p => p.ink)), paper,
    stamp_inks: { classic: stamp('classic'), ticket: stamp('ticket'), petal: stamp('petal') },
  }
  const note = (kind: CheckinKind) => {
    const value = sources.map(s => object(s.notes)[kind]).find(v => typeof v === 'string') ?? ''
    return splitText(value).slice(0, 32).join('')
  }
  return {
    tz: zone(local.tz) ?? zone(object(defaults).tz),
    notes: { arrive: note('arrive'), leave: note('leave') },
    palette, onAccent: foreground(palette.accent),
  }
}
