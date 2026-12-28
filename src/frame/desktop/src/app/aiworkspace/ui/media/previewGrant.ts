/* Workspace assets as Preview Pipeline inputs (Preview 用途档 TODO 第二期): an asset is read through the asset route, which
 * nfs-server cannot reach, so before its renditions are asked for (`repr` by `obj_id`: a still of the size shown, an
 * inline video) the service hands it to this page's content-store session (`asset.grant_preview`). Asks are gathered for
 * a moment and sent together (at most 64 a call), and what was handed over is kept for the page. Where nothing can be
 * handed over (a guest, a development backend, offline, a print page, a failed call) the answer is "no", and the
 * original stands in as before. */

import type { WorkspaceSession } from '../../api/session'
import type { Transport } from '../../api/transport'

/** Where an asset's bytes come from, and who hands it over for its renditions. */
export interface AssetReader {
  readonly workspaceId: string
  read(objectId: string): Promise<Blob>
  /** The ids handed over (`asset.grant_preview`); empty where nothing can be. */
  grant(objectIds: string[]): Promise<string[]>
  /** A still made by the file service through the Workspace (`WorkspaceSession.serviceStill`): of an asset, or of a
   * file of a mounted directory (`<entity>/<name>`); null where there is none. */
  still?(target: { objectId: string } | { path: string }, edge: number): Promise<Blob | null>
  /** Stills from `still` before the Pipeline (a guest, a restricted session). */
  stillsFirst?(): Promise<boolean>
}

const GRANT_BATCH = 64
/** How long asks gather before they go out: the pictures of one screen arrive within a few frames. */
const GATHER_MS = 16

interface Gathering { asks: Map<string, Array<(granted: boolean) => void>>; timer: number | null }

const handedOver = new WeakMap<AssetReader, Map<string, Promise<boolean>>>()
const gathering = new WeakMap<AssetReader, Gathering>()

function flush(reader: AssetReader, batch: Gathering) {
  batch.timer = null
  const asks = [...batch.asks]
  batch.asks.clear()
  for (let i = 0; i < asks.length; i += GRANT_BATCH) {
    const part = asks.slice(i, i + GRANT_BATCH)
    void reader.grant(part.map(([id]) => id)).catch(() => [] as string[]).then((granted) => {
      const yes = new Set(granted)
      for (const [id, waiting] of part) for (const settle of waiting) settle(yes.has(id))
    })
  }
}

/** Whether `objectId` is handed to this page's content-store session; a "no" is asked again next time. */
export function previewGranted(reader: AssetReader, objectId: string): Promise<boolean> {
  const known = handedOver.get(reader) ?? new Map<string, Promise<boolean>>()
  handedOver.set(reader, known)
  const cached = known.get(objectId)
  if (cached) return cached
  const batch: Gathering = gathering.get(reader) ?? { asks: new Map(), timer: null }
  gathering.set(reader, batch)
  const pending = new Promise<boolean>((resolve) => {
    const waiting = batch.asks.get(objectId) ?? []
    waiting.push(resolve)
    batch.asks.set(objectId, waiting)
  })
  batch.timer ??= window.setTimeout(() => flush(reader, batch), GATHER_MS)
  known.set(objectId, pending)
  void pending.then((granted) => { if (!granted && known.get(objectId) === pending) known.delete(objectId) })
  return pending
}

const sessionReaders = new WeakMap<WorkspaceSession, AssetReader>()

/** A Workspace's assets as its session reads them (an offline replica's cache, a print package's files). */
export function sessionAssetReader(session: WorkspaceSession): AssetReader {
  let reader = sessionReaders.get(session)
  if (!reader) {
    reader = {
      workspaceId: session.workspaceId, read: (objectId) => session.fetchAsset(objectId), grant: (ids) => session.grantPreview(ids),
      still: (target, edge) => session.serviceStill(target, edge), stillsFirst: () => session.outsider(),
    }
    sessionReaders.set(session, reader)
  }
  return reader
}

const transportReaders = new WeakMap<Transport, Map<string, AssetReader>>()

/** The assets of a Workspace without a session of it (a home card's cover, a work listed in HomeStation). */
export function transportAssetReader(transport: Transport, workspaceId: string): AssetReader {
  let byWs = transportReaders.get(transport)
  if (!byWs) transportReaders.set(transport, (byWs = new Map()))
  let reader = byWs.get(workspaceId)
  if (!reader) {
    reader = {
      workspaceId,
      read: (objectId) => transport.download(`asset/${workspaceId}/${objectId}`),
      grant: async (ids) => {
        if (ids.length === 0 || transport.mode !== 'zone' || await transport.isGuest()) return []
        const r = await transport.call<{ ok?: boolean; granted?: string[] }>('asset.grant_preview', { workspace_id: workspaceId, object_ids: ids })
        return r.ok === false ? [] : r.granted ?? []
      },
    }
    byWs.set(workspaceId, reader)
  }
  return reader
}
