import { zonedParts } from 'buckyos'
import { splitText, type CheckinKind, type Palette, type StampStyle } from './checkin'

import type { CheckinArt } from './checkinArt'

export type Postcard = CheckinArt & {
  name: string; kind: CheckinKind; action: string; at: number; tz: string
  style: StampStyle; note: string; palette: Palette; photo?: HTMLImageElement
}

type Pen = CanvasRenderingContext2D
const serif = '"Songti SC", "Noto Serif CJK SC", "Source Han Serif SC", STSong, serif'
const sans = 'Arial, "PingFang SC", "Microsoft Yahei", "Noto Sans CJK SC", sans-serif'
const mono = '"Courier New", "Liberation Mono", monospace, ' + sans
const tau = 2 * Math.PI
const angle = { classic: -11, ticket: 7, petal: -9 }

function canvas(width: number, height = width) {
  return Object.assign(document.createElement('canvas'), { width, height })
}

export function png(surface: HTMLCanvasElement) {
  return new Promise<Blob>((resolve, reject) => surface.toBlob(blob => blob ? resolve(blob) : reject(Error('PNG encoding failed')), 'image/png'))
}

export function localTime(at: number, tz: string) {
  const p = zonedParts(at, tz)
  const pad = (n: number) => String(n).padStart(2, '0')
  return { date: [p.y, p.m, p.d].map(pad).join('.'), time: [p.h, p.mi, p.s].map(pad).join(':') }
}

function circle(g: Pen, x: number, y: number, r: number, width = 0) {
  g.beginPath()
  g.arc(x, y, r, 0, tau)
  if (width) { g.lineWidth = width; g.stroke() } else g.fill()
}

function ticket(g: Pen, inset: number, line = 0) {
  const w = 279 - inset, h = 261 - inset
  g.beginPath()
  g.roundRect(-w, -h, w * 2, h * 2, 46 - inset)
  if (line) { g.lineWidth = line; g.stroke() } else g.fill()
}

function label(g: Pen, text: string, x: number, y: number, font: string, max: number) {
  g.font = font
  g.fillText(text, x, y, max)
}

function arc(g: Pen, text: string, r: number, size: number, maxStep: number, bottom = false) {
  const letters = splitText(text)
  const step = Math.min(maxStep, (bottom ? 2.04 : 1.78) / letters.length)
  if (letters.length > 10 && !bottom) {
    label(g, text, 0, -r + 15, 'bold 35px ' + serif, r)
    return
  }
  for (const [i, ch] of letters.entries()) {
    g.save()
    g.rotate((i - (letters.length - 1) / 2) * step * (bottom ? -1 : 1))
    label(g, ch, 0, r * (bottom ? 1 : -1), 'bold ' + size + 'px ' + (bottom ? sans : serif), r * step * .94)
    g.restore()
  }
}

function flower(g: Pen, x: number, y: number, size: number) {
  g.save()
  g.translate(x, y)
  g.scale(size / 60, size / 60)
  for (let i = 0; i < 5; i++) {
    g.rotate(tau / 5)
    g.beginPath()
    g.moveTo(0, 0)
    g.bezierCurveTo(-21, -11, -21, -37, -5, -52)
    g.lineTo(0, -44)
    g.lineTo(5, -52)
    g.bezierCurveTo(21, -37, 21, -11, 0, 0)
    g.fill()
  }
  g.restore()
}

function star(g: Pen, x: number, y: number, r: number) {
  g.beginPath()
  for (let i = 0; i < 10; i++) {
    const a = i * tau / 10 - Math.PI / 2, size = i % 2 ? r * .48 : r
    g.lineTo(x + Math.cos(a) * size, y + Math.sin(a) * size)
  }
  g.closePath()
  g.fill()
}

function petal(g: Pen, r: number, line = 0) {
  g.beginPath()
  for (let i = 0; i <= 360; i++) {
    const t = i * tau / 360, d = r - 15 * (1 + Math.cos(10 * t))
    g.lineTo(d * Math.cos(t), d * Math.sin(t))
  }
  g.closePath()
  if (line) { g.lineWidth = line; g.stroke() } else g.fill()
}

function center(g: Pen, card: Postcard, y: number, width: number, height: number) {
  if (card.motif) {
    const scale = Math.min(width / card.motif.naturalWidth, height / card.motif.naturalHeight)
    const w = card.motif.naturalWidth * scale, h = card.motif.naturalHeight * scale
    g.drawImage(card.motif, -w / 2, y + (height - h) / 2, w, h)
    if (card.tint) {
      g.globalCompositeOperation = 'source-in'
      g.fillRect(-300, -300, 600, 600)
      g.globalCompositeOperation = 'source-over'
    }
    return
  }
  const initials = splitText(card.name.trim()).slice(0, 2).join('')
  label(g, initials, 0, y + height / 2, 'bold ' + height * .83 + 'px ' + serif, width * .85)
}

export function renderStamp(card: Postcard, out = canvas(600)): HTMLCanvasElement {
  const g = out.getContext('2d')!
  g.resetTransform()
  g.clearRect(0, 0, 600, 600)
  const { name, style, palette } = card
  const { date, time } = localTime(card.at, card.tz)
  const action = card.action + ' ' + time
  g.translate(300, 300)
  g.textAlign = 'center'
  g.textBaseline = 'middle'
  g.lineJoin = 'round'
  g.strokeStyle = g.fillStyle = palette.stamp_inks[style]
  if (style === 'classic') {
    center(g, card, -165, 364, 173)
    circle(g, 0, 0, 280, 13)
    circle(g, 0, 0, 261, 4)
    arc(g, name, 225, 55, .36)
    for (const sign of [-1, 1]) {
      flower(g, sign * 195, -115, 32)
      star(g, sign * 186, 139, 22)
      g.beginPath()
      g.lineWidth = 5
      g.arc(0, 0, 230, sign > 0 ? -.38 : Math.PI - .38, sign > 0 ? .39 : Math.PI + .38)
      g.stroke()
    }
    arc(g, card.tz.replaceAll('_', ' '), 226, 36, .109, true)
    g.fillRect(-226, 10, 452, 7)
    label(g, date, 0, 67, 'bold 64px ' + mono, 411)
    g.fillRect(-186, 103, 372, 5)
    label(g, action, 0, 149, 'bold 43px ' + mono, 315)
  } else if (style === 'ticket') {
    center(g, card, -132, 450, 194)
    ticket(g, 16, 14)
    ticket(g, 36, 4)
    for (const sign of [-1, 1]) star(g, sign * 203, -177, 24)
    label(g, name, 0, -176, 'bold 64px ' + serif, 333)
    g.fillRect(-225, 63, 450, 7)
    label(g, date, 0, 114, 'bold 65px ' + mono, 410)
    g.fillRect(-224, 151, 448, 4)
    label(g, action, 0, 187, 'bold 45px ' + mono, 410)
    for (let i = 0; i < 23; i++) circle(g, -219 + i * 20, -235, 3)
  } else {
    center(g, card, -122, 232, 124)
    petal(g, 285, 12)
    petal(g, 266, 4)
    circle(g, 0, 0, 219, 5)
    arc(g, name, 177, 51, .42)
    flower(g, -168, -52, 32)
    flower(g, 168, -52, 32)
    g.fillRect(-198, 3, 396, 6)
    label(g, date, 0, 50, 'bold 56px ' + mono, 348)
    g.fillRect(-168, 82, 336, 4)
    label(g, action, 0, 119, 'bold 36px ' + mono, 288)
    flower(g, 0, 176, 31)
    for (const sign of [-1, 1]) { circle(g, sign * 47, 171, 5); circle(g, sign * 72, 159, 4) }
  }
  return out
}

function landscape(g: Pen, palette: Palette) {
  g.save()
  g.translate(40, 40)
  g.beginPath()
  g.rect(0, 0, 1120, 744)
  g.clip()
  g.fillStyle = palette.accent
  g.globalAlpha = .12
  g.fillRect(0, 0, 1120, 744)
  g.globalAlpha = .84
  circle(g, 815, 208, 114)
  for (let i = 0; i < 4; i++) {
    g.fillStyle = i % 2 ? palette.stamp_inks.ticket : palette.stamp_inks.petal
    g.globalAlpha = .3 + i * .13
    g.beginPath()
    g.moveTo(0, 744)
    for (let x = 0; x <= 1120; x += 2) {
      g.lineTo(x, 363 + i * 100 + Math.sin(x / 160 + 9 * i) * 74 + Math.sin(x / 57 - 5 * i) * 18 + Math.sin(x / 7) * 3)
    }
    g.lineTo(1120, 744)
    g.fill()
  }
  g.restore()
}

export function paper(card: Postcard, base = canvas(1200, 1280)) {
  const g = base.getContext('2d')!
  g.save()
  const { palette, name, tz, note } = card
  g.fillStyle = palette.paper
  g.fillRect(0, 0, 1200, 1280)
  const image = card.photo ?? card.cover
  if (image) {
    const scale = Math.max(1120 / image.naturalWidth, 744 / image.naturalHeight)
    const w = 1120 / scale, h = 744 / scale
    g.drawImage(image, (image.naturalWidth - w) / 2, (image.naturalHeight - h) / 2, w, h, 40, 40, 1120, 744)
  } else landscape(g, palette)
  g.textBaseline = 'middle'
  g.fillStyle = palette.ink
  label(g, name, 64, 882, 'bold 93px ' + serif, 558)
  label(g, tz.replaceAll('_', ' '), 70, 977, 'bold 36px ' + sans, 550)
  const message = note.trim()
  if (message) {
    const font = '54px "Kaiti SC", STKaiti, ' + serif
    g.font = font
    if (g.measureText(message).width <= 1040) label(g, message, 64, 1124, font, 1060)
    else {
      const chars = splitText(message)
      const mid = Math.ceil(chars.length / 2)
      label(g, chars.slice(0, mid).join(''), 64, 1109, font, 1040)
      label(g, chars.slice(mid).join(''), 64, 1170, font, 1060)
    }
  } else {
    const { date, time } = localTime(card.at, card.tz)
    label(g, date + '   ' + card.action + '   ' + time, 64, 1124, 'bold 46px ' + mono, 1060)
  }
  g.beginPath()
  g.rect(46, 1215, 1108, 20)
  g.clip()
  g.transform(1, 0, -.64, 1, .64 * 1215, 0)
  for (let i = 0; i < 25; i++) {
    g.fillStyle = i % 2 ? palette.stamp_inks.ticket : palette.accent
    g.fillRect(i * 48 + 28, 1215, 29, 20)
  }
  g.restore()
  return base
}

export function print(g: Pen, card: Postcard, base: HTMLCanvasElement, stamp: HTMLCanvasElement, scale = 1, alpha = 1) {
  g.drawImage(base, 0, 0)
  g.save()
  g.translate(911, 840)
  g.rotate(angle[card.style] * Math.PI / 180)
  g.scale(.84 * scale, .84 * scale)
  g.globalAlpha = alpha
  g.fillStyle = card.palette.paper
  if (card.style === 'ticket') ticket(g, 0)
  else if (card.style === 'petal') petal(g, 300)
  else circle(g, 0, 0, 296)
  g.drawImage(stamp, -300, -300)
  g.restore()
}

export function renderPostcard(card: Postcard, stamp = renderStamp(card)) {
  const out = canvas(1200, 1280)
  print(out.getContext('2d')!, card, paper(card), stamp)
  return out
}
