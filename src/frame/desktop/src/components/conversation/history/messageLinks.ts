/* The links of a message's text: the syntax `MessageMarkdown` and `LinkifiedText` link by, which the link cards
 * (LinkCards.tsx) read the same way, and how a web link leaves the page in the BuckyOS client. */

import { buckyos } from 'buckyos'
import type { MouseEvent } from 'react'

export const FENCE = /^\s{0,3}(`{3,}|~{3,})\s*([\w+#.-]*)/
const MARKDOWN_INLINE = /`([^`\n]+)`|\*\*(.+?)\*\*|__(.+?)__|~~(.+?)~~|\*(?![\s*])(.+?)(?<![\s*])\*|\[([^\]\n]+)\]\(\s*([^)\s]+)(?:\s+"[^"]*")?\s*\)/
const URL_STOP = String.raw`\s<>"()\u2000-\u206f\u3000-\u9fff\uff00-\uffef`
const URL_PARENS = String.raw`\([^${URL_STOP}]*\)`
const URL_CAPTURE = String.raw`(https?:\/\/(?:[^${URL_STOP}]|${URL_PARENS})*(?:[^${URL_STOP}.,;:!?'\]}]|${URL_PARENS}))`
export const INLINE = new RegExp(`${MARKDOWN_INLINE.source}|${URL_CAPTURE}`, 'gi')
export const URL_SPLIT = new RegExp(URL_CAPTURE, 'i')
const URL_ALL = new RegExp(URL_CAPTURE, 'gi')

export function safeHref(href: string): string | null {
  return /^(https?:|mailto:)/i.test(href) ? href : null
}

/** A link a message shows: its address and the text it is shown with. */
export interface MessageLink { href: string; text: string }

function inlineLinks(text: string, links: MessageLink[]) {
  for (const match of text.matchAll(INLINE)) {
    const [, code, strong, strongAlt, strike, emphasis, label, href, url] = match
    if (code !== undefined) continue
    const inner = strong ?? strongAlt ?? strike ?? emphasis
    if (inner !== undefined) inlineLinks(inner, links)
    else if (label !== undefined) {
      const target = safeHref(href)
      if (target) links.push({ href: target, text: label.replace(/\*\*|__|~~|[`*]/g, '') })
    } else if (url !== undefined) links.push({ href: url, text: url })
  }
}

/** The links `MessageMarkdown` (`markdown`) or `LinkifiedText` shows for a text, in order; code shows none. */
export function messageLinks(text: string, markdown: boolean): MessageLink[] {
  if (!markdown) return [...text.matchAll(URL_ALL)].map(match => ({ href: match[1], text: match[1] }))
  const links: MessageLink[] = []
  let fence: string | null = null
  for (const line of text.replace(/\r\n?/g, '\n').split('\n')) {
    if (fence !== null) {
      if (line.trimStart().startsWith(fence)) fence = null
      continue
    }
    const opened = FENCE.exec(line)
    if (opened) fence = opened[1]
    else inlineLinks(line, links)
  }
  return links
}

/** In the BuckyOS client a web link leaves through the native bridge. */
export function openInAppShell(event: MouseEvent<HTMLAnchorElement>) {
  if (!('BuckyApi' in window) || !/^https?:$/.test(event.currentTarget.protocol)) return
  event.preventDefault()
  void buckyos.openExternalUrl(event.currentTarget.href)
}
