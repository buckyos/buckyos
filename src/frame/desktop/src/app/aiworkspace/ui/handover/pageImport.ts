/* "Import to AI Workspace…" from a Preview opened alone in a tab (TODO aiws-import-quick-entry §3.2, Q8): there is no
 * AI Workspace window on that page to hand bytes to, so the workspace's own page is opened with the files' Zone
 * references in its address (`?import=`), next to the canvas (`?id=`) or the canvas to make; that page reads them with
 * its own session, as a pasted Zone reference is read. Only references cross: a reference grants nothing, a read the
 * user may not make fails there. */

import { readZoneContent, type ZoneContent } from 'buckyos/content'
import type { HandoverTarget } from '../import/externalImport'

export const IMPORT_PARAM = 'import'

export interface PageImport {
  items: ZoneContent[]
  newSurface?: HandoverTarget['newSurface']
}

/** `url` with the import in its address. */
export function withPageImport(url: string, value: PageImport): string {
  const address = new URL(url)
  address.searchParams.set(IMPORT_PARAM, JSON.stringify({ items: value.items, ...(value.newSurface ? { new_surface: value.newSurface } : {}) }))
  return address.href
}

/** The import an address carries; null when it carries none, or nothing valid. */
export function readPageImport(search: URLSearchParams): PageImport | null {
  const raw = search.get(IMPORT_PARAM)
  if (!raw) return null
  try {
    const parsed = JSON.parse(raw) as { items?: unknown; new_surface?: { parentId?: unknown; title?: unknown; layout?: unknown } }
    const items = (Array.isArray(parsed.items) ? parsed.items : []).map((item) => readZoneContent(item)).filter((item): item is ZoneContent => item !== undefined && item.kind === 'file')
    if (items.length === 0) return null
    const n = parsed.new_surface
    const newSurface = n && typeof n.parentId === 'string' && typeof n.title === 'string'
      ? { parentId: n.parentId, title: n.title, layout: n.layout === 'flow' ? 'flow' as const : 'free' as const }
      : null
    return { items, newSurface }
  } catch {
    return null
  }
}

/** A browsing-context name per workspace: a later import into the same workspace from this page goes to the tab it
 * opened before, when that tab is still there (best effort, §3.2). */
export function workspaceWindowName(workspaceId: string): string {
  return `aiws-${workspaceId}`
}
