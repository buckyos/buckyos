import { CARD_TAGS, cardClass } from '../../../../../../aiworkspace/controls/cardRenderer.ts'

const choices = new Map([
  ['display', 'block inline inline-block grid inline-grid flex inline-flex'],
  ['flex-direction', 'row column'],
  ['flex-wrap', 'wrap'],
  ['align-items', 'start end flex-start flex-end center baseline stretch'],
  ['align-self', 'auto start end flex-start flex-end center baseline stretch'],
  ['justify-content', 'start end flex-start flex-end center space-between space-around space-evenly'],
  ['text-align', 'left right start end center'],
  ['font-family', 'serif sans-serif monospace var(--card-heading) var(--card-body)'],
  ['font-weight', 'normal bold 300 400 500 600 700 800 900'],
  ['font-style', 'normal italic'],
  ['font-variant-numeric', 'normal tabular-nums'],
  ['overflow-wrap', 'anywhere break-word'],
])
const color = /^(?:#[\da-fA-F]{3}(?:[\da-fA-F]{3})?|var\(--(?:cards-(?:accent|border|paper|primary)|card-(?:ink|bg))\))$/

function allowed(name: string, value: string) {
  const list = choices.get(name)
  if (list) return list.split(' ').includes(value)
  if (name === 'color' || name === 'background-color' || name === 'border-color') return color.test(value)
  if (name === 'font-size') return /^(?:1[2-9]|2[0-8])px$/.test(value)
  if (name === 'line-height') return /^(?:1(?:\.\d{1,2})?|2)$/.test(value)
  if (/^border(?:-(?:top|right|bottom|left))?$/.test(name)) {
    const border = /^[1-4]px (?:solid|dashed|dotted) (\S+)$/.exec(value)
    return value === '0' || !!border && color.test(border[1])
  }
  if (/^(?:(?:margin|padding)(?:-(?:top|right|bottom|left))?|(?:row-|column-)?gap|border-radius)$/.test(name)) {
    const lengths = value.split(' ')
    const limit = name === 'gap' ? 2 : name === 'border-radius' || name === 'padding' || name === 'margin' ? 4 : 1
    return lengths.length <= limit && lengths.every(s => /^(?:0|(?:\d|[12]\d|3[0-2])px)$/.test(s))
  }
  return false
}

export function cardStyles(css: string, scope: string): string {
  if (!/^[a-zA-Z0-9_-]{1,128}$/.test(scope)) throw new Error('card.css:1:1 Invalid scope')
  if (typeof css !== 'string' || css.length > 16384 || new TextEncoder().encode(css).length > 16384) throw new Error('card.css:1:1 Invalid style size')
  const source = css.replace(/\/\*[\s\S]*?\*\//g, comment => ' '.repeat(comment.length))
  let offset = 0
  function fail(reason: string): never {
    const lines = css.slice(0, offset).split('\n')
    throw new Error(`card.css:${lines.length}:${lines.at(-1)!.length + 1} ${reason}`)
  }
  let selectors = 0
  function scoped(selector: string) {
    const parts = selector.trim().split(' ')
    if (++selectors > 128 || parts.length > 4) fail('Too many selectors or levels')
    const path = parts.map(part => {
      const [tag, ...classes] = part.split('.')
      if ((!tag && !classes.length) || (tag && !CARD_TAGS.includes(tag)) || classes.length > 4 ||
        classes.some(name => !/^[a-zA-Z][a-zA-Z0-9_-]{0,127}$/.test(name))) fail('Expected a card tag or class')
      return tag + classes.map(name => '.' + cardClass(name)).join('') + '[data-card-element]'
    })
    return `[data-card-scope="${scope}"] ${path.join(' ')}`
  }

  let container = false
  let rule = false
  let output = ''
  for (const token of source.matchAll(/([^{};]*)([{};]|$)/g)) {
    const [, raw, delimiter] = token
    offset = token.index + raw.length - raw.trimStart().length
    const item = raw.trim().replace(/\s+/g, ' ')
    if (delimiter === '{') {
      if (rule) fail('Nested rules are not allowed')
      if (item.startsWith('@')) {
        const query = /^@container (?:card )?\((min|max)-width: ?(\d{1,4})px\)$/.exec(item)
        if (container || !query) fail('Expected @container (min-width: Npx) or (max-width: Npx)')
        container = true
        output += `@container card (${query[1]}-width: ${query[2]}px){`
      } else {
        rule = true
        output += item.split(',').map(scoped).join(',') + '{'
      }
    } else if (rule && delimiter) {
      if (item) {
        const colon = item.indexOf(':')
        const key = item.slice(0, colon).trim()
        const name = key === 'background' ? 'background-color' : key
        const value = item.slice(colon + 1).trim()
        if (colon < 1 || !allowed(name, value)) fail('Unsupported property or value: ' + key.slice(0, 48))
        output += name + ':' + value + ';'
      }
      if (delimiter === '}') { output += '}'; rule = false }
    } else if (container && delimiter === '}' && !item) {
      output += '}'
      container = false
    } else if (item || delimiter || rule || container) fail('Unexpected or incomplete CSS')
  }
  return output
}
