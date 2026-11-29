/* Markdown ⇄ long-read document (P1). The body of a HomeStation article is stored as Markdown (`index.md` of its
 * `cydir`); this codec reads the CommonMark + GFM subset the schema can hold (headings, paragraphs, strong / em /
 * strike / code / links, lists, quotes, code blocks, rules, pictures) and writes Markdown that reads back to the same
 * document. Tables, HTML and footnotes are read as text. A small codec instead of the AI Workspace WASM core keeps
 * HomeStation light; it follows the CommonMark rules for blocks, code spans, links and emphasis well enough for
 * what people paste and for what it writes itself. */

import type { Mark, Node as PMNode } from 'prosemirror-model'
import { articleSchema as schema, safeHref } from './schema'

// ---------------------------------------------------------------- writing

const INLINE_SYNTAX = /[\\`*[\]~<]|&(?=(?:#\w+|[a-zA-Z]\w*);)|(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/gu

function escapeText(text: string, lineStart: boolean): string {
  let out = text.replace(/\n/g, ' ').replace(INLINE_SYNTAX, '\\$&')
  if (lineStart) out = out.replace(/^\s+/, '').replace(/^([#>+=-])/, '\\$1').replace(/^(\d{1,9})([.)])(?=\s|$)/, '$1\\$2')
  return out
}

function destination(href: string): string {
  return /[\s()<>]/.test(href) ? `<${href.replace(/[<>]/g, encodeURIComponent)}>` : href
}

function codeSpan(text: string): string {
  const longest = Math.max(0, ...(text.match(/`+/g) ?? []).map(run => run.length))
  const fence = '`'.repeat(longest + 1)
  const pad = text.startsWith('`') || text.endsWith('`') || (text.startsWith(' ') && text.endsWith(' ') && text.trim()) ? ' ' : ''
  return `${fence}${pad}${text}${pad}${fence}`
}

const opener = (mark: Mark) => (mark.type.name === 'link' ? '[' : mark.type.name === 'strong' ? '**' : mark.type.name === 'em' ? '*' : '~~')
const closer = (mark: Mark) => (mark.type.name === 'link' ? `](${destination(String(mark.attrs.href))})` : opener(mark))

function inlineMarkdown(parent: PMNode): string {
  let out = ''
  let active: readonly Mark[] = []
  const atLineStart = () => out === '' || out.endsWith('\n')
  const closeTo = (keep: number) => {
    if (keep >= active.length) return
    const trailing = /\s+$/.exec(out)?.[0] ?? ''
    out = out.slice(0, out.length - trailing.length)
    for (let index = active.length - 1; index >= keep; index--) out += closer(active[index])
    out += trailing
    active = active.slice(0, keep)
  }
  parent.forEach(child => {
    if (child.type.name === 'hard_break') {
      closeTo(0)
      out += '\\\n'
      return
    }
    if (!child.isText) return
    const code = child.marks.some(mark => mark.type.name === 'code')
    const marks = child.marks.filter(mark => mark.type.name !== 'code')
    let keep = 0
    while (keep < active.length && keep < marks.length && active[keep].eq(marks[keep])) keep++
    closeTo(keep)
    let text = child.text ?? ''
    if (keep < marks.length) {
      const leading = /^\s+/.exec(text)?.[0] ?? ''
      if (leading) {
        if (!atLineStart()) out += ' '
        text = text.slice(leading.length)
      }
      if (!text) return
      for (let index = keep; index < marks.length; index++) out += opener(marks[index])
      active = marks
    }
    out += code ? codeSpan(text) : escapeText(text, atLineStart())
  })
  closeTo(0)
  return out.trimEnd()
}

function indentLines(text: string, first: string, rest: string): string {
  return text.split('\n').map((line, index) => (index === 0 ? first + line : line ? rest + line : '')).join('\n')
}

const interruptsParagraph = (node: PMNode) => node.type.name === 'bullet_list' || (node.type.name === 'ordered_list' && node.attrs.start === 1)

function blockChildren(parent: PMNode): string {
  const inItem = parent.type.name === 'list_item'
  let out = ''
  let first = true
  parent.forEach(child => {
    const text = blockMarkdown(child)
    if (!text && child.type.name === 'paragraph' && !(inItem && first)) return
    if (!first) out += inItem && interruptsParagraph(child) ? '\n' : '\n\n'
    out += text
    first = false
  })
  return out
}

function blockMarkdown(node: PMNode): string {
  switch (node.type.name) {
    case 'paragraph':
      return inlineMarkdown(node)
    case 'heading':
      return `${'#'.repeat(Number(node.attrs.level) || 2)} ${inlineMarkdown(node)}`
    case 'blockquote':
      return blockChildren(node).split('\n').map(line => (line ? `> ${line}` : '>')).join('\n')
    case 'bullet_list':
    case 'ordered_list': {
      const items: string[] = []
      const start = Number(node.attrs.start ?? 1)
      node.forEach((item, _offset, index) => {
        const marker = node.type.name === 'bullet_list' ? '- ' : `${start + index}. `
        items.push(indentLines(blockChildren(item), marker, ' '.repeat(marker.length)))
      })
      return items.join('\n')
    }
    case 'code_block': {
      const text = node.textContent
      let fence = '```'
      while (text.includes(fence)) fence += '`'
      return `${fence}${String(node.attrs.language ?? '')}\n${text}${text ? '\n' : ''}${fence}`
    }
    case 'horizontal_rule':
      return '---'
    case 'image':
      return `![${String(node.attrs.alt ?? '').replace(/[[\]\\]/g, '\\$&').replace(/\n/g, ' ')}](${destination(String(node.attrs.src))})`
    default:
      return node.textContent
  }
}

export function toMarkdown(doc: PMNode): string {
  const text = blockChildren(doc)
  return text ? `${text}\n` : ''
}

// ---------------------------------------------------------------- reading

type Inline =
  | { kind: 'text'; text: string }
  | { kind: 'delim'; char: '*' | '_' | '~'; count: number; orig: number; open: boolean; close: boolean }
  | { kind: 'code'; text: string }
  | { kind: 'break' }
  | { kind: 'image'; src: string; alt: string }
  | { kind: 'mark'; mark: 'strong' | 'em' | 'strike' | 'link'; href?: string; children: Inline[] }

const ENTITIES: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: '\u00a0' }
const ASCII_PUNCT = /[!-/:-@[-`{-~]/
const isSpace = (char: string) => /\s/.test(char)
const isPunct = (char: string) => /[\p{P}\p{S}]/u.test(char)

function decodeEntity(source: string, at: number): { text: string; length: number } | null {
  const match = /^&(#[xX][0-9a-fA-F]{1,6}|#[0-9]{1,7}|[a-zA-Z]+);/.exec(source.slice(at, at + 12))
  if (!match) return null
  const name = match[1]
  if (name.startsWith('#')) {
    const code = name[1] === 'x' || name[1] === 'X' ? parseInt(name.slice(2), 16) : parseInt(name.slice(1), 10)
    return { text: code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : '\ufffd', length: match[0].length }
  }
  return ENTITIES[name.toLowerCase()] !== undefined ? { text: ENTITIES[name.toLowerCase()], length: match[0].length } : null
}

/** `](` … `)` after a bracket: the destination and where the link ends, or null. */
function linkTail(source: string, at: number): { href: string; end: number } | null {
  if (source[at] !== '(') return null
  let index = at + 1
  while (source[index] === ' ' || source[index] === '\n') index++
  let href = ''
  if (source[index] === '<') {
    const close = source.indexOf('>', index)
    if (close < 0 || source.slice(index, close).includes('\n')) return null
    href = source.slice(index + 1, close)
    index = close + 1
  } else {
    let depth = 0
    const start = index
    while (index < source.length && !isSpace(source[index])) {
      const char = source[index]
      if (char === '\\' && ASCII_PUNCT.test(source[index + 1] ?? '')) { index += 2; continue }
      if (char === '(') depth++
      if (char === ')') { if (depth === 0) break; depth-- }
      index++
    }
    href = source.slice(start, index).replace(/\\([!-/:-@[-`{-~])/g, '$1')
  }
  while (source[index] === ' ' || source[index] === '\n') index++
  const quote = source[index]
  if (quote === '"' || quote === "'" || quote === '(') {
    const end = source.indexOf(quote === '(' ? ')' : quote, index + 1)
    if (end < 0) return null
    index = end + 1
    while (source[index] === ' ' || source[index] === '\n') index++
  }
  if (source[index] !== ')') return null
  return { href, end: index + 1 }
}

/** The `]` closing the bracket opened at `at`, skipping code spans and escapes. */
function closingBracket(source: string, at: number): number {
  let depth = 0
  for (let index = at; index < source.length; index++) {
    const char = source[index]
    if (char === '\\') { index++; continue }
    if (char === '`') {
      const run = /^`+/.exec(source.slice(index))![0]
      const close = source.indexOf(run, index + run.length)
      if (close > 0) index = close + run.length - 1
      continue
    }
    if (char === '[') depth++
    if (char === ']') { depth--; if (depth === 0) return index }
  }
  return -1
}

const BARE_URL = /^(?:https?:\/\/|www\.)[^\s<]*[^\s<?!.,:;*_~'")\]]/i

function plainOf(nodes: Inline[]): string {
  return nodes.map(node => (node.kind === 'text' || node.kind === 'code' ? node.text : node.kind === 'mark' ? plainOf(node.children) : node.kind === 'image' ? node.alt : node.kind === 'delim' ? node.char.repeat(node.count) : ' ')).join('')
}

function tokenize(source: string): Inline[] {
  const tokens: Inline[] = []
  let buffer = ''
  const flush = () => {
    if (buffer) tokens.push({ kind: 'text', text: buffer })
    buffer = ''
  }
  let index = 0
  while (index < source.length) {
    const char = source[index]
    if (char === '\\') {
      const next = source[index + 1]
      if (next === '\n') { flush(); tokens.push({ kind: 'break' }); index += 2; continue }
      if (next && ASCII_PUNCT.test(next)) { buffer += next; index += 2; continue }
      buffer += char
      index++
      continue
    }
    if (char === '&') {
      const entity = decodeEntity(source, index)
      if (entity) { buffer += entity.text; index += entity.length; continue }
    }
    if (char === '`') {
      const run = /^`+/.exec(source.slice(index))![0]
      let search = index + run.length
      let close = -1
      while (search < source.length) {
        const found = source.indexOf('`', search)
        if (found < 0) break
        const other = /^`+/.exec(source.slice(found))![0]
        if (other.length === run.length) { close = found; break }
        search = found + other.length
      }
      if (close < 0) { buffer += run; index += run.length; continue }
      let text = source.slice(index + run.length, close).replace(/\n/g, ' ')
      if (text.length > 1 && text.startsWith(' ') && text.endsWith(' ') && text.trim()) text = text.slice(1, -1)
      flush()
      tokens.push({ kind: 'code', text })
      index = close + run.length
      continue
    }
    if (char === '[' || (char === '!' && source[index + 1] === '[')) {
      const image = char === '!'
      const open = image ? index + 1 : index
      const close = closingBracket(source, open)
      const tail = close > 0 ? linkTail(source, close + 1) : null
      if (tail) {
        const inner = source.slice(open + 1, close)
        flush()
        if (image) tokens.push({ kind: 'image', src: tail.href, alt: plainOf(parseInline(inner)) })
        else if (safeHref(tail.href)) tokens.push({ kind: 'mark', mark: 'link', href: tail.href, children: parseInline(inner) })
        else tokens.push(...parseInline(inner))
        index = tail.end
        continue
      }
      buffer += image ? '![' : '['
      index += image ? 2 : 1
      continue
    }
    if (char === '<') {
      const auto = /^<([a-zA-Z][a-zA-Z0-9+.-]{1,31}:[^\s<>]*)>/.exec(source.slice(index)) ?? /^<([^\s@<>]+@[^\s@<>]+\.[^\s@<>]+)>/.exec(source.slice(index))
      if (auto) {
        const href = auto[1].includes(':') ? auto[1] : `mailto:${auto[1]}`
        flush()
        if (safeHref(href)) tokens.push({ kind: 'mark', mark: 'link', href, children: [{ kind: 'text', text: auto[1] }] })
        else tokens.push({ kind: 'text', text: auto[0] })
        index += auto[0].length
        continue
      }
    }
    if (char === '*' || char === '_' || char === '~') {
      const run = new RegExp(`^\\${char}+`).exec(source.slice(index))![0]
      const before = index === 0 ? '\n' : source[index - 1]
      const after = index + run.length >= source.length ? '\n' : source[index + run.length]
      const left = !isSpace(after) && (!isPunct(after) || isSpace(before) || isPunct(before))
      const right = !isSpace(before) && (!isPunct(before) || isSpace(after) || isPunct(after))
      if (char === '~' && run.length > 2) { buffer += run; index += run.length; continue }
      flush()
      tokens.push(char === '_'
        ? { kind: 'delim', char, count: run.length, orig: run.length, open: left && (!right || isPunct(before)), close: right && (!left || isPunct(after)) }
        : { kind: 'delim', char, count: run.length, orig: run.length, open: left, close: right })
      index += run.length
      continue
    }
    if (char === '\n') {
      const hard = / {2,}$/.test(buffer)
      buffer = buffer.replace(/ +$/, '')
      flush()
      tokens.push(hard ? { kind: 'break' } : { kind: 'text', text: ' ' })
      index++
      while (source[index] === ' ' || source[index] === '\t') index++
      continue
    }
    if ((char === 'h' || char === 'w' || char === 'H' || char === 'W') && !/[\p{L}\p{N}]/u.test(source[index - 1] ?? ' ')) {
      const url = BARE_URL.exec(source.slice(index))
      if (url) {
        const href = /^www\./i.test(url[0]) ? `https://${url[0]}` : url[0]
        flush()
        tokens.push({ kind: 'mark', mark: 'link', href, children: [{ kind: 'text', text: url[0] }] })
        index += url[0].length
        continue
      }
    }
    buffer += char
    index++
  }
  flush()
  return tokens
}

function processEmphasis(tokens: Inline[]): Inline[] {
  for (let closerAt = 0; closerAt < tokens.length; closerAt++) {
    const closer = tokens[closerAt]
    if (closer.kind !== 'delim' || !closer.close) continue
    let matched = false
    for (let openerAt = closerAt - 1; openerAt >= 0; openerAt--) {
      const opener = tokens[openerAt]
      if (opener.kind !== 'delim' || !opener.open || opener.char !== closer.char) continue
      if (closer.char === '~') {
        if (opener.count !== closer.count) continue
      } else if ((opener.close || closer.open) && (opener.orig + closer.orig) % 3 === 0 && !(opener.orig % 3 === 0 && closer.orig % 3 === 0)) {
        continue
      }
      const use = closer.char === '~' ? closer.count : opener.count >= 2 && closer.count >= 2 ? 2 : 1
      const mark = closer.char === '~' ? 'strike' : use === 2 ? 'strong' : 'em'
      const children = tokens.slice(openerAt + 1, closerAt).map((token): Inline => (token.kind === 'delim' ? { kind: 'text', text: token.char.repeat(token.count) } : token))
      opener.count -= use
      closer.count -= use
      const replacement: Inline[] = [...(opener.count > 0 ? [opener] : []), { kind: 'mark', mark, children }, ...(closer.count > 0 ? [closer] : [])]
      tokens.splice(openerAt, closerAt - openerAt + 1, ...replacement)
      closerAt = openerAt + (opener.count > 0 ? 1 : 0)
      matched = true
      break
    }
    if (!matched && !closer.open) tokens[closerAt] = { kind: 'text', text: closer.char.repeat(closer.count) }
  }
  return tokens.map((token): Inline => (token.kind === 'delim' ? { kind: 'text', text: token.char.repeat(token.count) } : token))
}

function parseInline(source: string): Inline[] {
  return processEmphasis(tokenize(source))
}

type InlinePiece = PMNode | { image: { src: string; alt: string } }

function inlineNodes(tokens: Inline[], marks: readonly Mark[] = []): InlinePiece[] {
  const out: InlinePiece[] = []
  for (const token of tokens) {
    if (token.kind === 'text') {
      if (token.text) out.push(schema.text(token.text, marks))
    } else if (token.kind === 'code') {
      if (token.text) out.push(schema.text(token.text, schema.marks.code.create().addToSet(marks)))
    } else if (token.kind === 'break') {
      out.push(schema.nodes.hard_break.create())
    } else if (token.kind === 'image') {
      out.push({ image: { src: token.src, alt: token.alt } })
    } else if (token.kind === 'mark') {
      const mark = token.mark === 'link' ? schema.marks.link.create({ href: token.href }) : schema.marks[token.mark].create()
      out.push(...inlineNodes(token.children, mark.addToSet(marks)))
    }
  }
  return out
}

const isNode = (piece: InlinePiece): piece is PMNode => !('image' in piece)

function trimBreaks(nodes: PMNode[]): PMNode[] {
  let start = 0
  let end = nodes.length
  while (start < end && nodes[start].type.name === 'hard_break') start++
  while (end > start && nodes[end - 1].type.name === 'hard_break') end--
  return nodes.slice(start, end)
}

/** A paragraph's text as nodes: pictures stand on their own, so a paragraph with pictures splits around them. */
function paragraphBlocks(text: string): PMNode[] {
  const pieces = inlineNodes(parseInline(text.replace(/^[ \t]+/gm, '').trimEnd()))
  const blocks: PMNode[] = []
  let run: PMNode[] = []
  const flush = () => {
    const content = trimBreaks(run)
    const first = content[0]
    if (first?.isText) content[0] = schema.text(first.text!.trimStart() || ' ', first.marks)
    const last = content[content.length - 1]
    if (last?.isText) content[content.length - 1] = schema.text(last.text!.trimEnd() || ' ', last.marks)
    if (content.some(node => !node.isText || node.text?.trim())) blocks.push(schema.nodes.paragraph.create(null, content))
    run = []
  }
  for (const piece of pieces) {
    if (isNode(piece)) run.push(piece)
    else {
      flush()
      blocks.push(schema.nodes.image.create(piece.image))
    }
  }
  flush()
  return blocks
}

function headingNode(level: number, text: string): PMNode {
  const content = inlineNodes(parseInline(text.trim())).map(piece => (isNode(piece) ? piece : piece.image.alt ? schema.text(piece.image.alt) : null)).filter((node): node is PMNode => !!node)
  return schema.nodes.heading.create({ level: Math.min(3, Math.max(1, level)) }, content)
}

const FENCE = /^( {0,3})(`{3,}|~{3,})(.*)$/
const ATX = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/
const SETEXT = /^ {0,3}(=+|-+)[ \t]*$/
const HR = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/
const QUOTE = /^ {0,3}>/
const LIST = /^( {0,3})([-*+]|\d{1,9}[.)])([ \t]+|$)(.*)$/

const isBlank = (line: string) => !line.trim()
const indentOf = (line: string) => /^ */.exec(line)![0].length
const dedent = (line: string, width: number) => line.slice(Math.min(width, indentOf(line)))

function startsBlock(line: string): boolean {
  return FENCE.test(line) || ATX.test(line) || HR.test(line) || QUOTE.test(line) || LIST.test(line)
}

function sameList(first: RegExpExecArray, other: RegExpExecArray): boolean {
  const a = first[2]
  const b = other[2]
  return /^[-*+]$/.test(a) ? a === b : /\d/.test(b) && a.slice(-1) === b.slice(-1)
}

function listItemNode(lines: string[]): PMNode {
  const blocks = parseBlocks(lines)
  if (!blocks.length || blocks[0].type.name !== 'paragraph') blocks.unshift(schema.nodes.paragraph.create())
  return schema.nodes.list_item.create(null, blocks)
}

function parseList(lines: string[], start: number): { node: PMNode; next: number } {
  const first = LIST.exec(lines[start])!
  const bullet = /^[-*+]$/.test(first[2])
  const items: PMNode[] = []
  let index = start
  while (index < lines.length) {
    const match = LIST.exec(lines[index])
    if (!match || !sameList(first, match) || HR.test(lines[index])) break
    const spaces = match[3].replace(/\t/g, '    ').length
    const contentIndent = match[1].length + match[2].length + (match[4] === '' || spaces > 4 ? 1 : spaces)
    const item = [spaces > 4 ? ' '.repeat(spaces - 1) + match[4] : match[4]]
    index++
    while (index < lines.length) {
      const line = lines[index]
      if (isBlank(line)) {
        let ahead = index
        while (ahead < lines.length && isBlank(lines[ahead])) ahead++
        if (ahead < lines.length && indentOf(lines[ahead]) >= contentIndent) {
          for (; index < ahead; index++) item.push('')
          continue
        }
        break
      }
      if (indentOf(line) >= contentIndent) {
        item.push(dedent(line, contentIndent))
        index++
        continue
      }
      if (!startsBlock(line) && !isBlank(item[item.length - 1] ?? '')) {
        item.push(line)
        index++
        continue
      }
      break
    }
    items.push(listItemNode(item))
    let ahead = index
    while (ahead < lines.length && isBlank(lines[ahead])) ahead++
    const next = ahead < lines.length ? LIST.exec(lines[ahead]) : null
    if (next && sameList(first, next) && !HR.test(lines[ahead])) index = ahead
    else break
  }
  const node = bullet
    ? schema.nodes.bullet_list.create(null, items)
    : schema.nodes.ordered_list.create({ start: Math.max(0, parseInt(first[2], 10) || 1) }, items)
  return { node, next: index }
}

function parseBlocks(lines: string[]): PMNode[] {
  const out: PMNode[] = []
  let paragraph: string[] = []
  const flush = () => {
    if (paragraph.length) out.push(...paragraphBlocks(paragraph.join('\n')))
    paragraph = []
  }
  let index = 0
  while (index < lines.length) {
    const line = lines[index]
    if (isBlank(line)) {
      flush()
      index++
      continue
    }
    if (indentOf(line) >= 4 && !paragraph.length) {
      const code: string[] = []
      while (index < lines.length && (isBlank(lines[index]) || indentOf(lines[index]) >= 4)) code.push(dedent(lines[index++], 4))
      while (code.length && isBlank(code[code.length - 1])) code.pop()
      out.push(schema.nodes.code_block.create(null, code.length ? schema.text(code.join('\n')) : null))
      continue
    }
    let match = FENCE.exec(line)
    if (match && !(match[2][0] === '`' && match[3].includes('`'))) {
      flush()
      const [, spaces, fence, info] = match
      const close = new RegExp(`^ {0,3}${fence[0] === '`' ? '`' : '~'}{${fence.length},}[ \\t]*$`)
      const body: string[] = []
      index++
      while (index < lines.length && !close.test(lines[index])) body.push(dedent(lines[index++], spaces.length))
      index++
      const text = body.join('\n')
      out.push(schema.nodes.code_block.create({ language: info.trim().split(/\s+/)[0] ?? '' }, text ? schema.text(text) : null))
      continue
    }
    match = ATX.exec(line)
    if (match) {
      flush()
      out.push(headingNode(match[1].length, match[2] ?? ''))
      index++
      continue
    }
    match = SETEXT.exec(line)
    if (match && paragraph.length) {
      out.push(headingNode(match[1][0] === '=' ? 1 : 2, paragraph.join(' ')))
      paragraph = []
      index++
      continue
    }
    if (HR.test(line)) {
      flush()
      out.push(schema.nodes.horizontal_rule.create())
      index++
      continue
    }
    if (QUOTE.test(line)) {
      flush()
      const inner: string[] = []
      while (index < lines.length) {
        const current = lines[index]
        if (QUOTE.test(current)) {
          inner.push(current.replace(/^ {0,3}> ?/, ''))
          index++
        } else if (!isBlank(current) && inner.length && !isBlank(inner[inner.length - 1]) && !startsBlock(current)) {
          inner.push(current)
          index++
        } else break
      }
      const blocks = parseBlocks(inner)
      out.push(schema.nodes.blockquote.create(null, blocks.length ? blocks : [schema.nodes.paragraph.create()]))
      continue
    }
    match = LIST.exec(line)
    if (match && (!paragraph.length || (match[4].trim() && (/^[-*+]$/.test(match[2]) || parseInt(match[2], 10) === 1)))) {
      flush()
      const list = parseList(lines, index)
      out.push(list.node)
      index = list.next
      continue
    }
    paragraph.push(line)
    index++
  }
  flush()
  return out
}

export function fromMarkdown(markdown: string): PMNode {
  const lines = markdown.replace(/\r\n?/g, '\n').split('\n').map(line => line.replace(/^\t+/, tabs => '    '.repeat(tabs.length)))
  const blocks = parseBlocks(lines)
  return schema.nodes.doc.create(null, blocks.length ? blocks : [schema.nodes.paragraph.create()])
}

/** Text pasted without HTML that reads as Markdown (headings, lists, quotes, fences, emphasis, links). */
export function looksLikeMarkdown(text: string): boolean {
  return /^\s{0,3}(#{1,6}\s|[-*+]\s|\d+[.)]\s|>\s?|```|~~~)/m.test(text) || /\*\*[^*\n]+\*\*|`[^`\n]+`|\[[^\]\n]+\]\([^)\s]+\)|!\[[^\]\n]*\]\([^)\s]+\)/.test(text)
}

/** The plain text of a document, blocks separated by a space (summaries, empty checks). */
export function docText(doc: PMNode): string {
  const parts: string[] = []
  doc.descendants(node => {
    if (node.isTextblock) {
      parts.push(node.textContent)
      return false
    }
    return true
  })
  return parts.join(' ').replace(/\s+/g, ' ').trim()
}

/** Addresses of the document's pictures in order. */
export function imageSources(doc: PMNode): string[] {
  const sources: string[] = []
  doc.descendants(node => {
    if (node.type.name === 'image') sources.push(String(node.attrs.src))
    return true
  })
  return sources
}
