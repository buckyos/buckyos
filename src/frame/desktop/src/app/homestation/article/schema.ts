/* The long-read schema (P1): what the Markdown body of a HomeStation article can hold — the CommonMark + GFM
 * subset `markdown.ts` reads and writes. Node and mark names follow the AI Workspace rich text, so its input rules
 * and `/` menu plugin work on it unchanged. Pictures are files of the article's `cydir`: `src` is `images/<name>`. */

import { Schema, type DOMOutputSpec } from 'prosemirror-model'

export const IMAGE_PREFIX = 'images/'

export const articleSchema = new Schema({
  nodes: {
    doc: { content: 'block+' },
    paragraph: { group: 'block', content: 'inline*', toDOM: (): DOMOutputSpec => ['p', 0], parseDOM: [{ tag: 'p' }] },
    heading: {
      group: 'block',
      content: 'inline*',
      defining: true,
      attrs: { level: { default: 2 } },
      toDOM: (node): DOMOutputSpec => [`h${node.attrs.level}`, 0],
      parseDOM: [1, 2, 3, 4, 5, 6].map(level => ({ tag: `h${level}`, attrs: { level: Math.min(level, 3) } })),
    },
    blockquote: { group: 'block', content: 'block+', defining: true, toDOM: (): DOMOutputSpec => ['blockquote', 0], parseDOM: [{ tag: 'blockquote' }] },
    bullet_list: { group: 'block', content: 'list_item+', toDOM: (): DOMOutputSpec => ['ul', 0], parseDOM: [{ tag: 'ul' }] },
    ordered_list: {
      group: 'block',
      content: 'list_item+',
      attrs: { start: { default: 1 } },
      toDOM: (node): DOMOutputSpec => ['ol', node.attrs.start === 1 ? {} : { start: String(node.attrs.start) }, 0],
      parseDOM: [{ tag: 'ol', getAttrs: dom => ({ start: Math.max(1, Number(dom.getAttribute('start') ?? 1) || 1) }) }],
    },
    list_item: { content: 'paragraph block*', defining: true, toDOM: (): DOMOutputSpec => ['li', 0], parseDOM: [{ tag: 'li' }] },
    code_block: {
      group: 'block',
      content: 'text*',
      marks: '',
      code: true,
      defining: true,
      attrs: { language: { default: '' } },
      toDOM: (node): DOMOutputSpec => ['pre', node.attrs.language ? { 'data-language': String(node.attrs.language) } : {}, ['code', 0]],
      parseDOM: [{ tag: 'pre', preserveWhitespace: 'full', getAttrs: dom => ({ language: dom.getAttribute('data-language') ?? '' }) }],
    },
    horizontal_rule: { group: 'block', toDOM: (): DOMOutputSpec => ['hr'], parseDOM: [{ tag: 'hr' }] },
    image: {
      group: 'block',
      atom: true,
      draggable: true,
      selectable: true,
      attrs: { src: { default: '' }, alt: { default: '' } },
      toDOM: (node): DOMOutputSpec => ['figure', { class: 'hs-article-figure' }, ['img', { src: String(node.attrs.src), alt: String(node.attrs.alt) }]],
      // Pictures of pasted HTML keep their address until the composer copies them into the article (`images/<name>`).
      parseDOM: [{ tag: 'img[src]', getAttrs: dom => ({ src: dom.getAttribute('src') ?? '', alt: dom.getAttribute('alt') ?? '' }) }],
    },
    hard_break: { group: 'inline', inline: true, selectable: false, toDOM: (): DOMOutputSpec => ['br'], parseDOM: [{ tag: 'br' }] },
    text: { group: 'inline' },
  },
  marks: {
    link: {
      attrs: { href: {} },
      inclusive: false,
      toDOM: (mark): DOMOutputSpec => ['a', { href: String(mark.attrs.href), rel: 'noopener noreferrer', target: '_blank' }, 0],
      parseDOM: [{ tag: 'a[href]', getAttrs: dom => (safeHref(dom.getAttribute('href') ?? '') ? { href: dom.getAttribute('href') } : false) }],
    },
    strong: { toDOM: (): DOMOutputSpec => ['strong', 0], parseDOM: [{ tag: 'strong' }, { tag: 'b', getAttrs: dom => dom.style.fontWeight !== 'normal' && null }, { style: 'font-weight=bold' }, { style: 'font-weight=700' }] },
    em: { toDOM: (): DOMOutputSpec => ['em', 0], parseDOM: [{ tag: 'em' }, { tag: 'i' }, { style: 'font-style=italic' }] },
    strike: { toDOM: (): DOMOutputSpec => ['s', 0], parseDOM: [{ tag: 's' }, { tag: 'del' }, { tag: 'strike' }, { style: 'text-decoration=line-through' }] },
    code: { excludes: 'strong em strike code', toDOM: (): DOMOutputSpec => ['code', 0], parseDOM: [{ tag: 'code' }] },
  },
})

/** Links a reader may follow: web and mail addresses only. */
export function safeHref(href: string): boolean {
  return /^(https?:\/\/|mailto:)/i.test(href.trim())
}

/** `images/<name>` → `<name>`; null for any other address. */
export function articleImageName(src: string): string | null {
  return src.startsWith(IMAGE_PREFIX) && src.length > IMAGE_PREFIX.length && !src.slice(IMAGE_PREFIX.length).includes('/') ? src.slice(IMAGE_PREFIX.length) : null
}
