/* Cover templates (P2 long reads, F4 files and voice notes). Each draws a 4:3 picture whose text stays inside the
 * middle 16:9 band, so a card that crops the cover to 16:9 still shows the whole title. All sizes are given for the
 * full 1200 px width and scaled for previews. */

import { COVER_HEIGHT, COVER_WIDTH, INK, MUTED, PAPER, RULE, drawCover, drawLines, fitText, font, roundedRect, wrapText } from './draw'

export type ArticleCoverTemplate = 'title' | 'image' | 'color' | 'split'
export const ARTICLE_TEMPLATES: ArticleCoverTemplate[] = ['title', 'image', 'color', 'split']
/** Templates drawn around the article's first picture. */
export const PICTURE_TEMPLATES: ArticleCoverTemplate[] = ['image', 'split']

type Picture = CanvasImageSource & { width: number; height: number }

export interface ArticleCoverData {
  title: string
  summary: string
  author: string
  /** The author's hue (their avatar colour), for the colour template. */
  hue: number
  picture?: Picture | null
}

function scaled(context: CanvasRenderingContext2D, width: number, height: number, draw: () => void) {
  context.save()
  context.scale(width / COVER_WIDTH, height / COVER_HEIGHT)
  context.textBaseline = 'alphabetic'
  draw()
  context.restore()
}

function titleBlock(context: CanvasRenderingContext2D, text: string, x: number, bottom: number, width: number, maxLines: number, sizes: number[], color: string): number {
  const { size, lines } = fitText(context, text, width, maxLines, sizes, 700)
  const lineHeight = size * 1.22
  context.fillStyle = color
  context.font = font(700, size)
  const top = bottom - lineHeight * (lines.length - 1)
  drawLines(context, lines, x, top, lineHeight)
  return top - size
}

export function drawArticleCover(context: CanvasRenderingContext2D, template: ArticleCoverTemplate, data: ArticleCoverData, width = COVER_WIDTH, height = COVER_HEIGHT) {
  const title = data.title.trim() || ' '
  const summary = data.summary.trim()
  const picture = data.picture ?? null
  scaled(context, width, height, () => {
    const margin = 96
    const textWidth = COVER_WIDTH - margin * 2
    if (template === 'image' && picture) {
      drawCover(context, picture, 0, 0, COVER_WIDTH, COVER_HEIGHT)
      const scrim = context.createLinearGradient(0, COVER_HEIGHT * 0.35, 0, COVER_HEIGHT)
      scrim.addColorStop(0, 'rgba(0,0,0,0)')
      scrim.addColorStop(1, 'rgba(0,0,0,0.72)')
      context.fillStyle = scrim
      context.fillRect(0, 0, COVER_WIDTH, COVER_HEIGHT)
      titleBlock(context, title, margin, COVER_HEIGHT * 0.78, textWidth, 3, [88, 76, 66, 58], '#ffffff')
      context.fillStyle = 'rgba(255,255,255,0.82)'
      context.font = font(500, 30)
      context.fillText(data.author, margin, COVER_HEIGHT * 0.78 + 62)
      return
    }
    if (template === 'split' && picture) {
      const pictureHeight = COVER_HEIGHT * 0.54
      drawCover(context, picture, 0, 0, COVER_WIDTH, pictureHeight)
      context.fillStyle = PAPER
      context.fillRect(0, pictureHeight, COVER_WIDTH, COVER_HEIGHT - pictureHeight)
      const { size, lines } = fitText(context, title, textWidth, 2, [64, 56, 50], 700)
      context.fillStyle = INK
      context.font = font(700, size)
      const titleTop = pictureHeight + 40 + size
      drawLines(context, lines, margin, titleTop, size * 1.2)
      if (summary) {
        context.fillStyle = MUTED
        context.font = font(400, 30)
        drawLines(context, wrapText(context, summary, textWidth, lines.length > 1 ? 1 : 2), margin, titleTop + size * 1.2 * (lines.length - 1) + 54, 42)
      }
      return
    }
    if (template === 'color') {
      context.fillStyle = `hsl(${data.hue} 38% 30%)`
      context.fillRect(0, 0, COVER_WIDTH, COVER_HEIGHT)
      const { size, lines } = fitText(context, title, textWidth, 3, [84, 72, 62, 54], 700)
      const summaryLines = summary ? (context.font = font(400, 34), wrapText(context, summary, textWidth, 3)) : []
      const blockHeight = size * 1.2 * lines.length + (summaryLines.length ? 36 + summaryLines.length * 48 : 0)
      let y = Math.max(COVER_HEIGHT * 0.16, (COVER_HEIGHT - blockHeight) / 2) + size
      context.fillStyle = '#ffffff'
      context.font = font(700, size)
      drawLines(context, lines, margin, y, size * 1.2)
      y += size * 1.2 * (lines.length - 1) + 36 + 34
      context.fillStyle = 'rgba(255,255,255,0.78)'
      context.font = font(400, 34)
      drawLines(context, summaryLines, margin, y, 48)
      return
    }
    // big title on paper (also what the picture templates fall back to without a picture)
    context.fillStyle = PAPER
    context.fillRect(0, 0, COVER_WIDTH, COVER_HEIGHT)
    const { size, lines } = fitText(context, title, textWidth, 4, [104, 92, 80, 70, 60], 800)
    const lineHeight = size * 1.16
    const blockHeight = lineHeight * lines.length
    const top = Math.max(COVER_HEIGHT * 0.18, (COVER_HEIGHT - blockHeight) / 2 - 20) + size
    context.fillStyle = INK
    context.font = font(800, size)
    drawLines(context, lines, margin, top, lineHeight)
    const ruleY = top + lineHeight * (lines.length - 1) + 54
    context.fillStyle = RULE
    context.fillRect(margin, ruleY, 120, 4)
    context.fillStyle = MUTED
    context.font = font(500, 30)
    context.fillText(data.author, margin, ruleY + 56)
  })
}

export type FilesCoverKind = 'files' | 'folder' | 'audio'

export interface FilesCoverData {
  kind: FilesCoverKind
  /** File names (or the voice note's name), first ones shown. */
  names: string[]
  /** How many items the post carries in all. */
  total: number
  countLabel: string
}

function drawGlyph(context: CanvasRenderingContext2D, kind: FilesCoverKind, x: number, y: number, size: number) {
  context.save()
  context.fillStyle = '#ffffff'
  context.strokeStyle = INK
  context.lineWidth = size * 0.05
  context.lineJoin = 'round'
  if (kind === 'folder') {
    context.beginPath()
    context.moveTo(x, y + size * 0.2)
    context.lineTo(x + size * 0.36, y + size * 0.2)
    context.lineTo(x + size * 0.46, y + size * 0.32)
    context.lineTo(x + size, y + size * 0.32)
    context.lineTo(x + size, y + size * 0.86)
    context.lineTo(x, y + size * 0.86)
    context.closePath()
    context.fill()
    context.stroke()
  } else if (kind === 'audio') {
    const bars = [0.3, 0.62, 0.92, 0.5, 0.78, 0.4, 0.66, 0.28]
    const step = size / bars.length
    context.fillStyle = INK
    bars.forEach((bar, index) => {
      const h = size * bar
      roundedRect(context, x + index * step + step * 0.22, y + (size - h) / 2, step * 0.56, h, step * 0.28)
      context.fill()
    })
  } else {
    const w = size * 0.74
    const fold = size * 0.24
    const left = x + (size - w) / 2
    context.beginPath()
    context.moveTo(left, y)
    context.lineTo(left + w - fold, y)
    context.lineTo(left + w, y + fold)
    context.lineTo(left + w, y + size)
    context.lineTo(left, y + size)
    context.closePath()
    context.fill()
    context.stroke()
    context.beginPath()
    context.moveTo(left + w - fold, y)
    context.lineTo(left + w - fold, y + fold)
    context.lineTo(left + w, y + fold)
    context.stroke()
  }
  context.restore()
}

/** Files and folders: the type's mark, the first names and the count; a voice note: a waveform and its name. */
export function drawFilesCover(context: CanvasRenderingContext2D, data: FilesCoverData, width = COVER_WIDTH, height = COVER_HEIGHT) {
  scaled(context, width, height, () => {
    context.fillStyle = PAPER
    context.fillRect(0, 0, COVER_WIDTH, COVER_HEIGHT)
    const margin = 110
    const glyph = 150
    const top = COVER_HEIGHT * 0.2
    drawGlyph(context, data.kind, margin, top, glyph)
    const textWidth = COVER_WIDTH - margin * 2
    let y = top + glyph + 96
    const shown = data.names.slice(0, data.kind === 'audio' ? 1 : 3)
    shown.forEach((name, index) => {
      context.fillStyle = index === 0 ? INK : MUTED
      context.font = font(index === 0 ? 700 : 500, index === 0 ? 56 : 40)
      const [line] = wrapText(context, name, textWidth, 1)
      context.fillText(line ?? '', margin, y)
      y += index === 0 ? 70 : 56
    })
    if (data.countLabel) {
      context.fillStyle = MUTED
      context.font = font(500, 32)
      context.fillText(data.countLabel, margin, Math.min(y + 24, COVER_HEIGHT * 0.84))
    }
  })
}
