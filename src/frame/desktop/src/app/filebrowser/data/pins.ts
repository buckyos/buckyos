/** Pinned folders of the navigation area (this browser only), shared by every Files window and both sidebars. */

import { useSyncExternalStore } from 'react'

const KEY = 'files.pins'
const listeners = new Set<() => void>()

function read(): string[] {
  try {
    const value = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : []
  } catch {
    return []
  }
}

let pins = read()

function write(next: string[]) {
  pins = next
  try { localStorage.setItem(KEY, JSON.stringify(next)) } catch { /* no storage */ }
  listeners.forEach((listener) => listener())
}

export const isPinned = (url: string) => pins.includes(url)
export const pinFolder = (url: string) => { if (!pins.includes(url)) write([...pins, url]) }
export const unpinFolder = (url: string) => { if (pins.includes(url)) write(pins.filter((item) => item !== url)) }
export const togglePin = (url: string) => (pins.includes(url) ? unpinFolder(url) : pinFolder(url))

/** A pinned folder that was renamed or moved keeps its place in the list. */
export function repinFolder(from: string, to: string) {
  if (pins.some((url) => url === from || url.startsWith(`${from}/`))) write(pins.map((url) => (url === from ? to : url.startsWith(`${from}/`) ? to + url.slice(from.length) : url)))
}

export function usePins(): string[] {
  return useSyncExternalStore((listener) => { listeners.add(listener); return () => { listeners.delete(listener) } }, () => pins)
}
