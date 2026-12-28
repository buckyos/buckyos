import { expect, test } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { MAX_CARD_SOURCE, type CardInput } from '@controls/cardRenderer'
import { buildProgram, compileCard } from '../../src/app/aiworkspace/ui/table/cardProgram'
import { compileProgram } from '../../src/app/aiworkspace/ui/table/cardRuntime'
import { cardStyles } from '../../src/app/aiworkspace/ui/table/cardStyles'

const input: CardInput = { row: { kind: 'lodging', paid: 0, title: 'Room' }, depth: 0, isChild: false, hasChildren: true, folded: false }

test('one JSX program renders independent branches and the example stay component', () => {
  const sample = new URL('../../../aiworkspace/examples/card-renderer/render.jsx', import.meta.url)
  const render = compileCard(readFileSync(sample, 'utf8'))
  const stay = render(input)
  expect(stay).toMatchObject({ tag: 'article', className: 'stay' })
  expect(JSON.stringify(stay)).toContain('thumbnail')
  const room = render({ ...input, isChild: true, depth: 1, row: { ...input.row, billing: 'included' } })
  expect(JSON.stringify(room)).not.toContain('thumbnail')
  expect(JSON.stringify(room)).toContain('分摊')
  expect(render({ ...input, row: { kind: 'transport' } })).toMatchObject({ className: 'pass' })
  expect(render({ ...input, row: { kind: 'ticket' } })).toMatchObject({ className: 'ticket' })
  expect(render({ ...input, row: {} })).toEqual({ tag: 'DefaultCard' })
  expect(render(input)).toEqual(stay)
})

test('component props, destructuring, scoped const values and short circuits', () => {
  const render = compileCard(`
    function Body({ row, depth }) {
      const cost = row.paid ?? row.quote
      return <p>{row.title} {depth > 0 && <span>child</span>}{cost}</p>
    }
    export function render(ctx) {
      const { row, folded } = ctx
      if (folded) return <Action name="fold" />
      if (row.paid !== undefined) {
        const body = <Body {...ctx} />
        return <section className={ctx.hasChildren ? "parent" : "item"}>{body}</section>
      }
      return <Body row={row} depth={ctx.depth} />
    }
  `)
  expect(render(input)).toEqual({ tag: 'section', className: 'parent', children: [{ tag: 'p', children: ['Room', ' ', '0'] }] })
  expect(render({ ...input, folded: true })).toEqual({ tag: 'Action', name: 'fold' })
  expect(render({ ...input, depth: 1, row: { quote: 80 } })).toEqual({ tag: 'p', children: [' ', { tag: 'span', children: ['child'] }, '80'] })
})

test('packaged instructions are portable and rechecked independently of the compiler', () => {
  const source = readFileSync(new URL('../../../aiworkspace/examples/card-renderer/render.jsx', import.meta.url), 'utf8')
  const program = compileProgram(JSON.parse(JSON.stringify(buildProgram(source))))
  expect(program(input)).toEqual(compileCard(source)(input))
  const literal = ['literal', '1:1', 'hello']
  const fn = (value: unknown) => [['fn', '1:1', 'render', 'ctx', ['return', '1:10', value]]]
  for (const forged of [
    ['jsx', '1:1', 'script', [], []],
    ['jsx', '1:1', 'span', [['attr', '1:2', 'onerror', literal]], []],
    ['jsx', '1:1', 'div', [], [['literal', '1:1', { tag: 'DefaultCard' }]]],
    ['get', '1:1', ['id', '1:1', 'ctx'], '__proto__'],
    ['binary', '1:1', '=', literal, literal],
    ['call', '1:1', 'fetch', literal],
    ['literal', '1:1', 'x'.repeat(200000)],
    ['literal', '1:1', [], 'extra'],
    ['literal', 'no location', 'text'],
    ['constructor', '1:1', 'test'],
    [false, 1], {}, null,
  ]) expect(() => compileProgram(fn(forged))).toThrow(/render\.jsx:\d+:\d+/)
  const tooDeep = Array.from({ length: 120 }).reduce<unknown>(value => ['!', '1:1', value], literal)
  expect(() => compileProgram(fn(tooDeep))).toThrow(/depth/)
})

test('invalid syntax, ambient APIs and arbitrary markup never reach the host', () => {
  for (const expression of [
    '<script />', '<img src="remote" />', '<div onClick={row.title}/>', '<div style="display:none"/>',
    '<section {...row} />', '<Amount name="status" />', '<Action name="delete" />', '<Action />', '<div><p></div>',
    'import("remote")', 'globalThis', 'document.cookie', 'fetch("remote")', 'new Function("bad")',
    'row.constructor', 'row["title"]', 'row.title.length', 'row.title = "changed"', 'row', 'this', '() => row',
  ]) {
    expect(() => compileCard(`function render({row}) {\n return ${expression}\n}`)(input), expression).toThrow(/render\.jsx:\d+:\d+/)
  }
  expect(() => compileCard('function render() { while (true) {} }')).toThrow(/render\.jsx:1:/)
  expect(() => compileCard('function render() {\n  return <div onClick="x" />\n}')).toThrow(/render\.jsx:2:15 /)
  const raw = compileCard('function render({row}) { return row.title }')
  expect(() => raw({ ...input, row: { title: { tag: 'Action', name: 'open' } } })).toThrow(/JSX/)
  expect(input.row.title).toBe('Room')
})

test('bounded source and per-row runtime errors leave subsequent records usable', () => {
  expect(() => compileCard(' '.repeat(MAX_CARD_SOURCE + 1))).toThrow(/source size/)
  expect(() => compileCard(`function render(){return ${'('.repeat(10000)}1${')'.repeat(10000)}}`)).toThrow(/render\.jsx:1:/)
  expect(() => compileCard(`function render(){return ${'true && '.repeat(200)}1}`)).toThrow(/deeply nested/)
  const big = compileCard(`function render(){return <article>${'<div/>'.repeat(128)}</article>}`)
  expect(() => big(input)).toThrow(/Too many elements/)
  const recurse = compileCard('function render(ctx){if (ctx.folded) return render(ctx); return <DefaultCard/>}')
  expect(() => recurse({ ...input, folded: true })).toThrow(/nested calls/)
  expect(recurse(input)).toEqual({ tag: 'DefaultCard' })
})

test('only the current card’s authored elements see the theme and width queries', async ({ page }) => {
  const css = readFileSync(new URL('../../../aiworkspace/examples/card-renderer/card.css', import.meta.url), 'utf8')
  const styles = cardStyles(css + '\n/* test */ .ticket span, article.pass header { color: var(--cards-accent) }', 'preview')
  await page.setContent(`
    <div data-card-scope="preview" style="container:card / inline-size;width:390px;--cards-accent:#123456">
      <article class="aiws-r-ticket" data-card-element><span data-card-element>A</span><span>B</span></article>
    </div>
    <div data-card-scope="other"><article class="aiws-r-ticket" data-card-element>C</article></div>
    <article class="aiws-r-pass" data-card-element><header data-card-element>D</header></article>
  `)
  await page.addStyleTag({ content: styles })
  const current = page.locator('[data-card-scope=preview]')
  const ticket = current.locator('article')
  await expect(ticket).toHaveCSS('display', 'flex')
  await expect(ticket).toHaveCSS('flex-direction', 'row')
  await expect(ticket.locator('span').first()).toHaveCSS('color', 'rgb(18, 52, 86)')
  await expect(ticket.locator('span').last()).toHaveCSS('color', 'rgb(0, 0, 0)')
  await expect(page.locator('[data-card-scope=other] article')).toHaveCSS('display', 'block')
  await expect(page.locator('header')).toHaveCSS('display', 'block')
  await current.evaluate(el => { el.style.width = '320px' })
  await expect(ticket).toHaveCSS('flex-direction', 'column')
})

test('CSS rejects external resources, escapes and styles that could conceal host actions', () => {
  for (const css of [
    '@import url(https://example.org);', 'body {}', '.foo, body {}', '.foo ~ span {}', '* {}', '[data-host] {}',
    '.foo:has(div) {}', '@font-face {}', 'div {span {}}', 'div{} }', '@container (min-width: 300px) { div{}',
    '@container (max-width: 2px) { @container (max-width: 1px) {} }', 'div { color:red; } </style>',
    ...['display: none', 'opacity: 0', 'font-size: 0', 'position: fixed', 'margin-top: -4px', 'padding: 999px',
      'visibility: hidden', 'width:0', 'height:0', 'overflow:hidden', 'transform:scale(0)', 'pointer-events:none',
      'color: transparent', 'background:url(https://example.org)', 'color:var(--anything)', '--cards-accent: #000',
      'font-family:url(remote)', 'display:flex !important', 'color:var(--cards-accent,url(remote))'].map(s => `.foo { ${s} }`),
  ]) expect(() => cardStyles(css, 'scope'), css).toThrow(/card\.css:\d+:\d+/)
  expect(() => cardStyles('.foo {\n  opacity:0;\n}', 'a')).toThrow(/card\.css:2:3 /)
  expect(() => cardStyles('.foo {}', 'x"] body')).toThrow(/scope/)
  expect(() => cardStyles('/*' + '住'.repeat(6000) + '*/', 'a')).toThrow(/style size/)
  expect(() => cardStyles('.foo {}'.repeat(129), 'a')).toThrow(/selectors/)
})
