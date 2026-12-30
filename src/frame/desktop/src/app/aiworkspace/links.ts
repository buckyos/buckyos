/* Addresses of the AI Workspace (内核架构改进 D21 / T4-8, notepads/aiworkspace-subdomain-todo.md).
 *
 * A Workspace is a site of its own: `https://aiws-<label>.<zonehost>`, the label being the id `ws_<YYMM><4 base36>`
 * without its `ws_` prefix (`aiws-2611a0b3.<zone>`; a DNS label carries no `_`), served by the aiworkspace service
 * from the Desktop build's `aiws.html` entry. Its pages are
 * `/<workspace slug>/<surface slug>?id=<surface id>[&block=<block id>]`: the slugs are for people and crawlers, the
 * `id` decides (the service sends a Surface named without its id to this canonical form). The origin comes from
 * the service (`ws.get_info.public_base`); a deployment without a host (standalone backend, e2e) has none and the
 * Zone-host list page is all there is.
 *
 * On the Zone host only the list remains (`/workspace`, the phone's entry): opening a workspace from it goes to the
 * workspace's own origin — through the Control Panel's launch when the Desktop user is signed in (launch.ts), so
 * the new origin gets its own session (hybrid SSO: the host-only cookies `/sso_callback` sets there). */

import { normalizeZoneHost, workspaceAppId, workspaceIdFromAppId } from '@buckyos/desktop-shared/workspaceApps'
import { objectUrl } from 'buckyos'
import type { LaunchTarget } from './ui/shell/WorkspaceShell'

/** The signed-in user's workspace list on the Zone host. */
export const WORKSPACE_ROUTE = '/workspace'

const HOST_LABEL = /^aiws-[a-z0-9]+\./

/** The service's `pub_name`: lower-cased, every run of non-ASCII-alphanumerics becomes one `-`, at most 64 characters. */
export function pubName(text: string): string {
  return text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 64)
}

/** First path segments the Zone gateway routes elsewhere on every host, or the Desktop build's own directories: the
 * service's `RESERVED_WORKSPACE_SLUGS`. */
const RESERVED_SLUGS = new Set(['home', 'kapi', 'api', 's3', 'bucket', 'ndm', 'nfs', 'assets', 'aiworkspace', 'messagehub'])

export function workspaceSlug(title: string): string {
  const slug = pubName(title)
  return !slug || RESERVED_SLUGS.has(slug) ? 'workspace' : slug
}

export function surfaceSlug(title: string): string {
  return pubName(title) || 'surface'
}

/** True on a Workspace's own origin. */
export function onWorkspaceHost(host = window.location.host): boolean {
  return workspaceIdOfHost(host) !== null
}

/** The language for a navigation to another workspace origin. A public or copied link keeps its canonical URL. */
export function workspaceLinkForLocale(url: string, locale: string): string {
  const address = new URL(url, window.location.href)
  if (address.origin === window.location.origin || !onWorkspaceHost(address.host)) return url
  address.searchParams.set('lang', locale)
  return address.href
}

/** Whether the Zone login can hand this address to its own AI Workspace service. */
export function isZoneWorkspaceUrl(address: string): boolean {
  try {
    const url = new URL(address)
    return !url.username && !url.password && url.protocol === window.location.protocol
      && onWorkspaceHost(url.hostname) && url.host.replace(HOST_LABEL, '') === window.location.host.replace(/^sys\./, '')
  } catch {
    return false
  }
}

/** The workspace id a Workspace host names, null elsewhere. */
export function workspaceIdOfHost(host = window.location.host): string | null {
  return host.includes('.') ? workspaceIdFromAppId(host.split('.')[0]) : null
}

/** The Zone host's origin: where the Desktop, `/login` and `/sso/entry` live — this origin, or the parent of a
 * Workspace host (`aiws-<id>.<zone>` → `<zone>`). */
export function zoneOrigin(): string {
  const { protocol, host } = window.location
  return `${protocol}//${host.replace(HOST_LABEL, '')}`
}

export function contactRecordHref(fieldId: string, value: unknown): string | null {
  if (fieldId !== 'contact_ref' || typeof value !== 'string' || !value.startsWith('obj://msg-center/owners/')) return null
  try {
    const url = objectUrl.parseObjectUrl(value)
    if (url.kind !== 'obj' || Object.keys(url.query).length > 0) return null
    const [owners, owner, contacts, did, ...rest] = objectUrl.objectSegments(url)
    if (owners !== 'owners' || contacts !== 'contacts' || !owner?.startsWith('did:') || !did?.startsWith('did:') || rest.length) return null
    return `${objectUrl.objectEndpoint(url, zoneOrigin())}/props/record`
  } catch {
    return null
  }
}

export interface PageSurface { id: string; title: string }

/** What a link may point at inside a Block (控件机制 TODO G12): a record a data control shows (`record`), one occurrence
 * of a repeating event (`occ`: its original start), the control as a page of its own (`page=control`, G14), or the
 * document it shows, opened (`page=document`), at a paragraph (`at`: its block id). */
export interface RecordTarget { annotation?: string | null; record?: string | null; occurrence?: string | null; page?: 'control' | 'document' | null; at?: string | null }

/** A Workspace's page: `<public_base>/<workspace slug>[/<surface slug>?id=<surface id>[&block=][&record=][&occ=][&page=][&at=]]`;
 * null without a public base (then there is no page to link to). */
export function workspacePageUrl(publicBase: string | null | undefined, workspaceTitle: string, surface?: PageSurface | null, blockId?: string | null, inner?: RecordTarget): string | null {
  if (!publicBase) return null
  const base = publicBase.replace(/\/+$/, '')
  const ws = workspaceSlug(workspaceTitle)
  if (!surface) return `${base}/${ws}`
  return `${base}/${ws}/${surfaceSlug(surface.title)}?${targetQuery(surface.id, blockId, inner)}`
}

/** The query naming a Surface, a Block in it and what inside the Block. */
export function targetQuery(surfaceId: string, blockId?: string | null, inner?: RecordTarget): URLSearchParams {
  const query = new URLSearchParams({ id: surfaceId })
  if (blockId) query.set('block', blockId)
  if (inner?.annotation) query.set('annotation', inner.annotation)
  if (inner?.record) query.set('record', inner.record)
  if (inner?.occurrence) query.set('occ', inner.occurrence)
  if (inner?.page) query.set('page', inner.page)
  if (inner?.at) query.set('at', inner.at)
  return query
}

/** `https://aiws-<label>.<zoneHost>`: a Workspace's origin from a Zone host, when no service told it (Settings lists). */
export function workspaceOriginOn(zoneHost: string, workspaceId: string): string {
  const zone = normalizeZoneHost(zoneHost)
  const host = zone && workspaceAppId(workspaceId, zone)
  return host ? `https://${host}` : ''
}

/** What a page's address asks to open: `id` names the Surface, `block` the Block in it, `record` / `occ` a record (an
 * occurrence) the Block shows, `page=control` the Block as its own page, `page=document` the document it shows. */
export function targetOf(search: URLSearchParams): LaunchTarget | null {
  const surfaceId = search.get('id')
  const blockId = search.get('block')
  const annotation = search.getAll('annotation')
  if (annotation.length > 1 || (!surfaceId && !blockId && !annotation[0])) return null
  const page = search.get('page')
  return { surfaceId, blockId, ...(annotation[0] ? { annotation: annotation[0] } : {}), record: search.get('record'), occurrence: search.get('occ'),
    page: page === 'control' || page === 'document' ? page : null, ...(page === 'document' && search.get('at') ? { at: search.get('at') } : {}) }
}

/** The Desktop login on the Zone host, coming back to the current address afterwards (a guest who wants to sign in, a
 * private link). On a Workspace host, the Zone host's login page then signs the visitor into this origin. */
export function loginUrl(): string {
  const url = new URL('/login', zoneOrigin())
  url.searchParams.set('redirect_url', window.location.href)
  return url.toString()
}

/** The Zone's entry page for a share entry (hybrid SSO contract §10): it signs the visitor in and joins the entry. */
export function entryUrl(entryId: string): string {
  const url = new URL('/sso/entry', zoneOrigin())
  url.searchParams.set('service', 'aiworkspace')
  url.searchParams.set('entry', entryId)
  return url.toString()
}
