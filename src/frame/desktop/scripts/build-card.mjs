import { createHash } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { buildProgram } from '../src/app/aiworkspace/ui/table/cardProgram.ts'
import { compileProgram } from '../src/app/aiworkspace/ui/table/cardRuntime.ts'
import { cardStyles } from '../src/app/aiworkspace/ui/table/cardStyles.ts'

const dir = process.argv[2]
if (!dir || process.argv.length !== 3) throw new Error('Usage: node scripts/build-card.mjs <card-directory>')
const target = join(dir, 'card.json')
const manifest = JSON.parse(readFileSync(target, 'utf8'))
if (manifest?.card_renderer !== 1) throw new Error('card.json: expected card_renderer 1')
const source = readFileSync(join(dir, 'render.jsx'), 'utf8')
const ops = buildProgram(source)
compileProgram(ops)
const css = join(dir, 'card.css')
if (existsSync(css)) cardStyles(readFileSync(css, 'utf8'), 'build')
const sourceHash = createHash('sha256').update(source, 'utf8').digest('hex')
manifest.program = { version: 1, sourceHash, ops }
const lines = Object.entries(manifest).map(([key, value]) => '  ' + JSON.stringify(key) + ': ' + JSON.stringify(value))
writeFileSync(target, '{\n' + lines.join(',\n') + '\n}\n')
