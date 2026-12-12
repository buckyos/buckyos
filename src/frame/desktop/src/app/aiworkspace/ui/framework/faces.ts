/* A person's face without a picture (UI 框架 PRD §4.2): the initial of their name on a hue of their principal, the same
 * wherever they show — the avatar stack, who added a directory's file. */

import type { CSSProperties } from 'react'

export function initial(name: string | null): string {
  if (!name) return '?'
  const trimmed = name.replace(/^did:[^:]+:/, '')
  return (trimmed[0] ?? '?').toUpperCase()
}

/** A hue from the principal: faces without a picture still tell apart. */
function hueOf(text: string): number {
  let h = 2166136261
  for (let i = 0; i < text.length; i += 1) { h ^= text.charCodeAt(i); h = Math.imul(h, 16777619) }
  return (h >>> 0) % 360
}

export const hueStyle = (principal: string) => ({ '--aiws-avatar-hue': hueOf(principal) } as CSSProperties)
