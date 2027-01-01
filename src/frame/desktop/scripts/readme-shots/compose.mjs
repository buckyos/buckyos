// Adds the caption bar to the captured frames and builds the README GIFs.
// Usage: node compose.mjs [--frames <dir>] [--out <dir>] [--lang en,zh_CN,fr] [deck ...]
import { chromium } from '@playwright/test'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { decks } from './decks.mjs'
import { framesDir, workDir } from './env.mjs'

const options = { frames: framesDir, out: resolve(import.meta.dirname, '../../../../../doc/images'), lang: 'en,zh_CN,fr' }
const only = []
for (let i = 2; i < process.argv.length; i++) {
  const arg = process.argv[i]
  if (!arg.startsWith('--')) only.push(arg)
  else if (arg.slice(2) in options && process.argv[i + 1]) options[arg.slice(2)] = process.argv[++i]
  else throw new Error(`Unknown or incomplete option ${arg}`)
}
const unknown = only.filter((name) => !decks[name])
if (unknown.length) throw new Error(`Unknown deck ${unknown.join(', ')}; decks are ${Object.keys(decks).join(', ')}`)

const W = 1280, H = 800, BAR = 72
const esc = (text) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;')
const frameUrl = (name) => {
  const path = join(options.frames, name)
  if (!existsSync(path)) throw new Error(`Missing frame ${path}; run capture.mjs first`)
  return pathToFileURL(path).href
}

mkdirSync(options.out, { recursive: true })
const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: W, height: H + BAR } })
let tooLong = 0
for (const lang of options.lang.split(',')) {
  for (const [name, deck] of Object.entries(decks)) {
    if (only.length && !only.includes(name)) continue
    const dir = join(workDir, 'build', lang, name)
    rmSync(dir, { recursive: true, force: true })
    mkdirSync(dir, { recursive: true })
    for (const [index, frame] of deck.frames.entries()) {
      const cap = frame.cap[lang]
      if (!cap) throw new Error(`Deck ${name}, frame ${index}: no ${lang} caption`)
      const dots = deck.frames.map((_, k) => `<i class="${k === index ? 'on' : ''}"></i>`).join('')
      const body = frame.phones
        ? `<div class="stage">${frame.phones.map((file) => `<div class="phone"><img src="${frameUrl(file)}"></div>`).join('')}</div>`
        : `<img class="shot" src="${frameUrl(frame.file)}">`
      writeFileSync(join(dir, 'f.html'), `<!doctype html><meta charset="utf-8"><style>
      html,body{margin:0;background:#1b2452;overflow:hidden}
      .shot{display:block;width:${W}px;height:${H}px}
      .stage{width:${W}px;height:${H}px;background:#2f3f84;display:flex;justify-content:center;align-items:center;gap:56px}
      .phone{width:330px;height:714px;border-radius:38px;background:#10162f;padding:9px;box-sizing:border-box}
      .phone img{display:block;width:100%;height:100%;object-fit:cover;object-position:top;border-radius:30px}
      .bar{height:${BAR}px;display:flex;align-items:center;padding:0 28px;gap:18px;color:#fff;font-family:"Liberation Sans","Noto Sans CJK SC",sans-serif;box-sizing:border-box}
      .t{font-size:25px;font-weight:700;white-space:nowrap}
      .d{font-size:19px;color:#d5dcf5;flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
      .dots{display:flex;gap:7px} .dots i{width:9px;height:9px;border-radius:50%;background:#4a5591} .dots i.on{background:#ffd7a1}
    </style>${body}<div class="bar"><span class="t">${esc(cap[0])}</span><span class="d">${esc(cap[1])}</span><span class="dots">${dots}</span></div>`)
      await page.goto(pathToFileURL(join(dir, 'f.html')).href)
      await page.waitForTimeout(300)
      if (await page.evaluate(() => { const d = document.querySelector('.d'); return d.scrollWidth > d.clientWidth })) {
        tooLong++
        console.error(`Caption too long: ${lang} ${name} frame ${index}: ${cap[1]}`)
      }
      await page.screenshot({ path: join(dir, `f${String(index).padStart(2, '0')}.png`) })
    }
    const out = join(options.out, `readme-${name}${lang === 'en' ? '' : `.${lang}`}.gif`)
    execFileSync('ffmpeg', [
      '-loglevel', 'error', '-y', '-framerate', String(1 / deck.seconds), '-i', join(dir, 'f%02d.png'),
      '-vf', 'split[a][b];[a]palettegen=stats_mode=single:max_colors=256[p];[b][p]paletteuse=new=1:dither=sierra2_4a',
      '-loop', '0', out,
    ])
    console.log('built', out)
  }
}
await browser.close()
if (tooLong) process.exit(1)
