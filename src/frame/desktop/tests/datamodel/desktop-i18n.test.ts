/* Desktop i18n guard (src/i18n/dictionaries.ts, src/i18n/locales/*.json); AI Workspace has its own
 * (aiworkspace-i18n.test.ts). From src/frame/desktop:
 *
 *   deno test -A --no-check --unstable-sloppy-imports tests/datamodel/desktop-i18n.test.ts
 *
 * - every language has every English key, not empty, with the same placeholders, and no other key;
 * - every key the source asks for by name is in the dictionary: a default text in the call shows in English
 *   whatever the language. */

import ts from 'typescript'
import { dictionaries } from '../../src/i18n/dictionaries.ts'
import { supportedLocales } from '../../../../apps/shared/locale.ts'

const ROOT = new URL('../../', import.meta.url).pathname
const SKIP_DIRS = new Set(['i18n', 'mock', 'aiworkspace'])
const english = dictionaries.en
const placeholders = (text: string) => [...text.matchAll(/\{\{(\w+)\}\}/g)].map((m) => m[1]).sort().join()

function fail(problems: string[], what: string) {
  if (problems.length) throw new Error(`${problems.length} ${what}:\n  ${problems.join('\n  ')}`)
}

for (const locale of supportedLocales) {
  if (locale === 'en') continue
  Deno.test(`desktop i18n: ${locale}`, () => {
    const table: Record<string, string> = locale === 'zh-CN'
      ? dictionaries[locale]
      : JSON.parse(Deno.readTextFileSync(`${ROOT}src/i18n/locales/${locale}.json`))
    const problems = Object.entries(english).flatMap(([key, text]) => {
      const translated = table[key]
      if (typeof translated !== 'string') return [`${key}: missing`]
      if (text.trim() && !translated.trim()) return [`${key}: empty`]
      return placeholders(text) === placeholders(translated) ? [] : [`${key}: placeholders differ`]
    })
    problems.push(...Object.keys(table).filter((key) => !(key in english)).map((key) => `${key}: not an English key`))
    fail(problems, `problems in ${locale}`)
  })
}

function* sources(dir: string): Generator<string> {
  for (const entry of Deno.readDirSync(ROOT + dir)) {
    const path = `${dir}/${entry.name}`
    if (entry.isDirectory) { if (!SKIP_DIRS.has(entry.name)) yield* sources(path) }
    else if (/\.tsx?$/.test(entry.name) && !entry.name.endsWith('.d.ts')) yield path
  }
}

Deno.test('desktop i18n: every key the source names exists', () => {
  const problems: string[] = []
  for (const file of sources('src')) {
    const source = ts.createSourceFile(file, Deno.readTextFileSync(ROOT + file), ts.ScriptTarget.Latest, true, file.endsWith('x') ? ts.ScriptKind.TSX : ts.ScriptKind.TS)
    const visit = (node: ts.Node) => {
      if (ts.isCallExpression(node) && /(^|\.)(t|translateNow)$/.test(node.expression.getText(source))) {
        const key = node.arguments[0]
        if (key && ts.isStringLiteralLike(key) && /^[a-zA-Z][\w-]*(\.[\w-]+)+$/.test(key.text) && !key.text.startsWith('aiworkspace.') && !(key.text in english)) {
          problems.push(`${file}:${source.getLineAndCharacterOfPosition(key.getStart(source)).line + 1}: ${key.text}`)
        }
      }
      ts.forEachChild(node, visit)
    }
    visit(source)
  }
  fail(problems, 'unknown keys')
})
