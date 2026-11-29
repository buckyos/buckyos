/* Drawing helpers shared by the covers generated at publish time (P2, F4). A cover is part of the object (its ObjId
 * is in `content.cover`), so it is drawn once in the browser and uploaded as a JPEG: readers see exactly the picture
 * the author saw. Text uses the device's own system fonts; CJK text breaks between characters and keeps closing
 * punctuation on the line before (iOS draws PingFang / Hiragino, which has not been checked on a real device). */

export const COVER_WIDTH = 1200
export const COVER_HEIGHT = 900
const JPEG_QUALITY = 0.88

export const PAPER = '#f4f3ef'
export const INK = '#18181a'
export const MUTED = '#6d6d70'
export const RULE = '#d9d8d3'

const FALLBACK_FONTS = '-apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Hiragino Sans", "Noto Sans CJK SC", "Noto Sans SC", "Microsoft YaHei", Roboto, "Helvetica Neue", Arial, sans-serif'

export function fontStack(): string {
  const family = typeof document !== 'undefined' ? getComputedStyle(document.body).fontFamily : ''
  return family && family !== 'serif' ? family : FALLBACK_FONTS
}

export const font = (weight: number, size: number) => `${weight} ${Math.round(size)}px ${fontStack()}`

const NO_LINE_START = /^[，。、；：？！）」』】》〉”’…,.;:!?)\]}%·〕]+$/u
const CJK = /[⺀-鿿가-힯豈-﫿＀-￯]/u

function units(text: string): string[] {
  const Segmenter = (Intl as { Segmenter?: typeof Intl.Segmenter }).Segmenter
  if (Segmenter) {
    const words = [...new Segmenter(undefined, { granularity: 'word' }).segment(text)].map(part => part.segment)
    // a Chinese "word" can be long: CJK text may break between any two characters
    return words.flatMap(word => (CJK.test(word) && word.length > 1 ? [...word] : [word]))
  }
  return text.match(/[⺀-鿿가-힯豈-﫿＀-￯]|[^\s⺀-鿿가-힯豈-﫿＀-￯]+|\s+/gu) ?? []
}

/** Lines of `text` at most `width` wide, at most `maxLines` (the last one ends with … when text is left over). */
export function wrapText(context: CanvasRenderingContext2D, text: string, width: number, maxLines: number): string[] {
  const lines: string[] = []
  let line = ''
  const fits = (candidate: string) => context.measureText(candidate).width <= width
  for (const unit of units(text.replace(/\s+/g, ' ').trim())) {
    const candidate = line + unit
    if (fits(candidate) || !line.trim()) {
      if (fits(candidate)) {
        line = candidate
        continue
      }
      // one unit wider than the line: split it by characters
      for (const char of unit) {
        if (!fits(line + char) && line) {
          lines.push(line)
          line = ''
        }
        line += char
      }
      continue
    }
    if (NO_LINE_START.test(unit)) {
      line = candidate
      continue
    }
    lines.push(line.trimEnd())
    line = unit.trimStart()
  }
  if (line.trim()) lines.push(line.trimEnd())
  if (lines.length <= maxLines) return lines
  const kept = lines.slice(0, maxLines)
  let last = kept[maxLines - 1]
  while (last && !fits(`${last}…`)) last = [...last].slice(0, -1).join('')
  kept[maxLines - 1] = `${last.trimEnd()}…`
  return kept
}

/** The largest size from `sizes` at which `text` takes at most `maxLines` lines. */
export function fitText(context: CanvasRenderingContext2D, text: string, width: number, maxLines: number, sizes: number[], weight: number): { size: number; lines: string[] } {
  for (const size of sizes) {
    context.font = font(weight, size)
    const lines = wrapText(context, text, width, Number.POSITIVE_INFINITY)
    if (lines.length <= maxLines) return { size, lines }
  }
  const size = sizes[sizes.length - 1]
  context.font = font(weight, size)
  return { size, lines: wrapText(context, text, width, maxLines) }
}

export function drawLines(context: CanvasRenderingContext2D, lines: string[], x: number, y: number, lineHeight: number) {
  lines.forEach((line, index) => context.fillText(line, x, y + index * lineHeight))
}

/** `image` scaled to cover the box, centred. */
export function drawCover(context: CanvasRenderingContext2D, image: CanvasImageSource & { width: number; height: number }, x: number, y: number, width: number, height: number) {
  const scale = Math.max(width / image.width, height / image.height)
  const sw = width / scale
  const sh = height / scale
  context.drawImage(image, (image.width - sw) / 2, (image.height - sh) / 2, sw, sh, x, y, width, height)
}

export function roundedRect(context: CanvasRenderingContext2D, x: number, y: number, width: number, height: number, radius: number) {
  context.beginPath()
  context.roundRect(x, y, width, height, radius)
}

export function canvasOf(width = COVER_WIDTH, height = COVER_HEIGHT): { canvas: HTMLCanvasElement; context: CanvasRenderingContext2D } {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const context = canvas.getContext('2d')
  if (!context) throw new Error('no 2d context')
  return { canvas, context }
}

export function canvasFile(canvas: HTMLCanvasElement, name = 'cover.jpg'): Promise<File> {
  return new Promise((resolve, reject) => canvas.toBlob(blob => (blob ? resolve(new File([blob], name, { type: 'image/jpeg' })) : reject(new Error('the cover could not be encoded'))), 'image/jpeg', JPEG_QUALITY))
}

/** A picture to draw: decoded with its orientation applied; null when the browser can't read it. */
export async function loadPicture(source: Blob | string): Promise<ImageBitmap | HTMLImageElement | null> {
  try {
    if (typeof source !== 'string') return await createImageBitmap(source)
    const image = new Image()
    if (/^https?:/i.test(source)) image.crossOrigin = 'anonymous'
    image.src = source
    await image.decode()
    return image
  } catch {
    return null
  }
}
