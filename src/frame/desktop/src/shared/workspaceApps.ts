import type { ContentSelector } from 'buckyos/content'

export interface WorkspaceTarget {
  workspaceId: string
  zoneHost?: string
}

export interface WorkspaceShareTarget {
  id: string
  title: string
  selectors: ContentSelector[]
  to: 'table' | 'directory'
}

export interface WorkspaceAppItem {
  workspace_id: string
  title: string
  zone_host?: string
  owner_principal?: string | null
  cover_preview?: string | null
  cover?: { workspace_id: string; object_id: string; media_type: string } | null
  opened_at?: string | null
  share_targets?: WorkspaceShareTarget[]
}

export interface WorkspaceApp {
  id: string
  title: string
  color: string
  workspace: WorkspaceTarget
  item: WorkspaceAppItem
}

export function isWorkspaceId(id: string): boolean {
  return typeof id === 'string' && /^ws_[0-9]{2}(?:0[1-9]|1[0-2])[0-9a-z]{4}$/.test(id)
}

export function normalizeZoneHost(host: string): string | null {
  if (typeof host !== 'string') return null
  const name = host.trim().toLowerCase().replace(/\.$/, '')
  if (!name || name.length > 239 || !name.split('.').every(label => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))) return null
  return name
}

export function workspaceAppId(workspaceId: string, zoneHost?: string): string | null {
  if (!isWorkspaceId(workspaceId)) return null
  const label = 'aiws-' + workspaceId.slice(3)
  if (zoneHost === undefined) return label
  const zone = normalizeZoneHost(zoneHost)
  return zone ? label + '.' + zone : null
}

export function workspaceIdFromAppId(id: string): string | null {
  if (!id.startsWith('aiws-')) return null
  const workspaceId = 'ws_' + id.slice(5)
  return isWorkspaceId(workspaceId) ? workspaceId : null
}

export function workspaceTarget(id: string): WorkspaceTarget | null {
  const [label, ...parts] = id.split('.')
  const workspaceId = workspaceIdFromAppId(label)
  if (!workspaceId) return null
  if (parts.length === 0) return { workspaceId }
  const zoneHost = normalizeZoneHost(parts.join('.'))
  return zoneHost && workspaceAppId(workspaceId, zoneHost) === id ? { workspaceId, zoneHost } : null
}

export function isWorkspaceAppId(id: string): boolean {
  return workspaceTarget(id) !== null
}

export function isWorkspacePage(url: URL): boolean {
  if (url.hash || !/^\/(?:[a-z0-9-]{1,64}(?:\/[a-z0-9-]{1,64})?\/?)?$/.test(url.pathname)) return false
  if (!url.search) return !url.pathname.slice(1).replace(/\/$/, '').includes('/')
  return isWorkspaceTargetQuery(url.searchParams)
}

export function isWorkspaceTargetQuery(params: URLSearchParams): boolean {
  const allowed = ['id', 'block', 'annotation', 'record', 'occ', 'page']
  for (const key of params.keys()) {
    if ((!allowed.includes(key) && !/^p\..+/.test(key)) || params.getAll(key).length !== 1) return false
  }
  if (params.has('page') && params.get('page') !== 'control') return false
  return !!(params.get('id') || params.get('block') || params.get('annotation'))
}

export function workspaceHue(id: string): number {
  let h = 2166136261
  for (let i = 0; i < id.length; i += 1) h = Math.imul(h ^ id.charCodeAt(i), 16777619)
  return (h >>> 0) % 360
}

export function workspaceCoverPreview(item: WorkspaceAppItem): string | undefined {
  const url = item.cover_preview
  return typeof url === 'string' && url.length <= 700_000 && /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+=*$/.test(url) ? url : undefined
}

export function workspaceApps(local: readonly WorkspaceAppItem[], joined: readonly WorkspaceAppItem[], reserved: Iterable<string>): WorkspaceApp[] {
  const seen = new Set(reserved)
  const apps: WorkspaceApp[] = []
  const titles = new Set<string>()
  const duplicates = new Set<string>()
  function add(item: WorkspaceAppItem, remote: boolean) {
    if (!item || typeof item.title !== 'string' || (!remote && item.zone_host != null)) return
    const zoneHost = remote ? normalizeZoneHost(item.zone_host ?? '') : undefined
    if (zoneHost === null) return
    const id = workspaceAppId(item.workspace_id, zoneHost)
    if (!id || seen.has(id)) return
    seen.add(id)
    const title = item.title.trim() || id
    if (titles.has(title)) duplicates.add(title)
    titles.add(title)
    apps.push({
      id, title, item,
      workspace: { workspaceId: item.workspace_id, ...(zoneHost && { zoneHost }) },
      color: `hsl(${workspaceHue((zoneHost ?? '') + item.workspace_id)} 56% 46%)`,
    })
  }
  for (const item of local) add(item, false)
  for (const item of joined) add(item, true)
  for (const app of apps) if (duplicates.has(app.title)) app.title += ' · ' + app.id
  return apps
}
