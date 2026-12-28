import type { AiwsClient } from '../app/aiworkspace/api/client'
import type { Transport, TransportError } from '../app/aiworkspace/api/transport'
import type { ServiceError } from '../app/aiworkspace/api/types'
import { isWorkspaceId, normalizeZoneHost, workspaceApps, workspaceCoverPreview, type WorkspaceAppItem } from '@buckyos/desktop-shared/workspaceApps'
import type { AppDefinition } from './ui'

function denied(error: ServiceError | TransportError) {
  return !!error.denial || ('status' in error && (error.status === 401 || error.status === 403))
    || ('code' in error && ['PERMISSION_DENIED', 'ACCESS_DENIED', 'UNAUTHENTICATED'].includes(error.code.toUpperCase()))
}

function coverKey(item: WorkspaceAppItem) {
  const cover = item.cover
  if (!cover || item.zone_host || !isWorkspaceId(item.workspace_id) || cover.workspace_id !== item.workspace_id) return ''
  const id = cover.object_id
  return typeof id === 'string' && /^[\w:.-]+$/.test(id) && id !== '.' && id !== '..'
    ? item.workspace_id + '/' + encodeURIComponent(id) : ''
}

export class WorkspaceDirectory {
  private scope: string | null = null
  private revision = 0
  private local: WorkspaceAppItem[] = []
  private joined: WorkspaceAppItem[] = []
  private listed = false
  private covers = new Map<string, string>()
  private loading?: Promise<void>
  private joining?: Promise<void>

  private readonly publish: (identityChanged?: boolean) => void

  constructor(publish: (identityChanged?: boolean) => void) {
    this.publish = publish
  }

  clear() {
    this.revision++
    this.loading = this.joining = undefined
    this.scope = null
    this.local = []
    this.joined = []
    this.listed = false
    for (const url of this.covers.values()) URL.revokeObjectURL(url)
    this.covers.clear()
  }

  definitions(base: AppDefinition[]): AppDefinition[] {
    const parent = base.find(app => app.id === 'aiworkspace')
    if (!parent) return []
    const reserved = base.flatMap(app => [app.id, app.logicalAppId ?? '', app.appInstanceId ?? ''])
    return workspaceApps(this.local, this.joined, reserved).map(({ id, title, color, workspace, item }) => ({
      ...parent, id, workspace: { ...workspace, title: item.title }, text: { title },
      iconKey: 'aiworkspace-item', accent: color,
      iconUrl: workspaceCoverPreview(item) ?? this.covers.get(coverKey(item)),
      manifest: { ...parent.manifest, instance: 'single', showInLauncher: this.listed || !!workspace.zoneHost },
    }))
  }

  async refresh(zone: string, force = false): Promise<void> {
    const previous = this.revision
    const [{ resolveTransport }, { AiwsClient }, { identitySlot }] = await Promise.all([
      import('../app/aiworkspace/api/transport'), import('../app/aiworkspace/api/client'), import('../app/aiworkspace/state/recent'),
    ])
    const available = resolveTransport()
    const transport = available.ok ? available.transport : null
    const guest = transport && await transport.isGuest()
    const identity = transport && !guest && await identitySlot(transport)
    if (previous !== this.revision) return this.loading
    if (transport && !guest && !identity) return
    const scope = identity ? zone + '|' + identity : null
    if (this.scope !== scope) {
      const changed = !!this.scope
      this.clear()
      this.scope = scope
      if (changed) {
        this.publish(true)
        if (scope !== this.scope) return
      }
    }
    if (!transport || !scope) return
    if (!force && this.loading) return this.loading
    const revision = ++this.revision
    const client = new AiwsClient(transport)
    if (force || !this.joining) {
      const joining = client.wsListJoined().then(result => {
        if (this.joining !== joining) return
        if (result.ok && Array.isArray(result.joined)) {
          this.joined = result.joined.filter(item => normalizeZoneHost(item?.zone_host ?? '') !== zone)
        } else if (!result.ok && denied(result.error)) this.joined = []
        else return
        this.publish()
      }).catch(() => {}).finally(() => {
        if (this.joining === joining) this.joining = undefined
      })
      this.joining = joining
    }
    this.loading = this.loadLocal(client, revision).finally(() => {
      if (this.revision === revision) this.loading = undefined
    })
    return this.loading
  }

  async ready(remote: boolean) {
    while (this.loading) await this.loading
    while (remote && this.joining) await this.joining
  }

  private async loadLocal(client: AiwsClient, revision: number) {
    const { transport } = client
    try {
      const result = await client.wsList()
      if (revision !== this.revision) return
      if (!result.ok) {
        if (denied(result.error)) this.revoke()
        return
      }
      if (!Array.isArray(result.workspaces)) return
      this.local = result.workspaces
      this.listed = true
      this.publish()
      void this.loadCovers(transport, revision).catch(() => {})
    } catch (error) {
      if (revision !== this.revision) return
      const { TransportError } = await import('../app/aiworkspace/api/transport')
      if (revision !== this.revision || !(error instanceof TransportError)) return
      if (denied(error)) return this.revoke()
      if (this.listed || error.kind !== 'network') return
      const { preparedIndex } = await import('../app/aiworkspace/offline/holder')
      if (revision !== this.revision) return
      this.local = Object.values(preparedIndex()).filter(hint => hint.principal === transport.principalHint)
      this.publish()
    }
  }

  private revoke() {
    this.clear()
    this.publish()
  }

  private async loadCovers(transport: Transport, revision: number) {
    const wanted = new Set(this.local.filter(item => item && !workspaceCoverPreview(item)).map(coverKey).filter(Boolean))
    for (const [key, url] of this.covers) {
      if (wanted.has(key)) continue
      this.covers.delete(key)
      URL.revokeObjectURL(url)
    }
    const pending = Array.from(wanted).filter(key => !this.covers.has(key))
    if (!pending.length) return
    const { queueStill } = await import('../app/aiworkspace/api/session')
    if (revision !== this.revision) return
    await Promise.all(pending.map(async key => {
      const blob = await queueStill(() => transport.download('repr/' + key + '?edge=320'))
      if (revision === this.revision && blob?.type.startsWith('image/')) this.covers.set(key, URL.createObjectURL(blob))
    }))
    if (revision === this.revision) this.publish()
  }
}
