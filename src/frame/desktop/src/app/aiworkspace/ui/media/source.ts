/* Workspace assets as Preview sources (多媒体对象 §4.3): the Preview component reads an asset through a host Source
 * Resolver (`aiworkspace-asset`). The source carries the reader of its Workspace (its session's, or a transport's for a
 * Workspace without one open), so it resolves wherever the component is mounted; the bytes come from the asset route
 * like a picture's. For its renditions (Preview 用途档 TODO 第二期: a still of the size shown, an inline video) the source
 * is described without reading it, and the asset is handed to this page's content-store session first
 * (`previewGranted`): one that cannot be handed over has no Pipeline input, so its original stands in. */

import { registerPreviewSourceResolver } from '../../../../components/preview/hostSources'
import { PreviewError, type ContentRef, type PreviewPipelineSource, type PreviewSessionContext, type PreviewSessionItemInput, type ResolvedPreviewSource } from '../../../../components/preview/types'
import type { ReadOk } from '../../api/session'
import type { AssetContent, EntityEnvelope } from '../../api/types'
import { TransportError } from '../../api/transport'
import type { WorkspaceStore } from '../../state/store'
import { assetMediaType } from './kinds'
import { previewGranted, sessionAssetReader, type AssetReader } from './previewGrant'
import { isMockRuntime } from '../../../../runtime'
import type { ZoneSaveSource } from '../../../../components/saveToZone'

export const AIWORKSPACE_ASSET_SOURCE = 'aiworkspace-asset'

/** What a source needs of an asset: an AssetRef's payload, a directory member, a cover. */
export interface AssetFacts { object_id: string; media_type?: string; file_name?: string; size?: number }

export interface AssetSourceValue {
  workspace_id: string
  object_id: string
  media_type: string
  /** Display name and copyable reference (Preview's extension-ref convention). */
  name: string
  reference: string
  size?: number
  /** Not part of the source's identity (functions do not serialize). */
  read: () => Promise<Blob>
  /** Handed to this page's content-store session for renditions; false where it cannot be. */
  grant: () => Promise<boolean>
}

/** An asset of the Workspace `store` shows. */
export function assetSource(store: WorkspaceStore, payload: AssetFacts, name: string): ContentRef {
  return assetSourceOf(sessionAssetReader(store.session), payload, name)
}

/** An asset read by `reader` (`transportAssetReader` for a Workspace without a session open here). */
export function assetSourceOf(reader: AssetReader, asset: AssetFacts, name: string): ContentRef {
  if (!installed) {
    installed = true
    registerPreviewSourceResolver(AIWORKSPACE_ASSET_SOURCE, { resolvePreviewSource: resolveAsset, describePreviewSource: describeAsset, saveSource: saveAsset })
  }
  const value: AssetSourceValue = {
    workspace_id: reader.workspaceId, object_id: asset.object_id, media_type: assetMediaType(asset.media_type, asset.file_name ?? name),
    name, reference: asset.object_id, ...(typeof asset.size === 'number' ? { size: asset.size } : {}),
    read: () => reader.read(asset.object_id), grant: () => previewGranted(reader, asset.object_id),
  }
  return { kind: AIWORKSPACE_ASSET_SOURCE, value }
}
let installed = false

function failure(error: unknown): PreviewError {
  const detail = error instanceof Error ? error.message : String(error)
  if (error instanceof TransportError) {
    if (error.kind === 'network') return new PreviewError('NETWORK', 'The file could not be loaded', { detail })
    if (error.denial || error.status === 401 || error.status === 403) return new PreviewError('PERMISSION_DENIED', 'You do not have access to this file', { detail })
    if (error.status === 404 || error.status === 410) return new PreviewError('NOT_FOUND', 'This file is no longer available', { detail })
  }
  return new PreviewError('INTERNAL', 'The file could not be loaded', { detail, retryable: true })
}

function valueOf(source: ContentRef): AssetSourceValue {
  const value = (source as { value?: AssetSourceValue }).value
  if (!value || typeof value.object_id !== 'string' || typeof value.read !== 'function') throw new PreviewError('INVALID_SOURCE', 'Invalid workspace file')
  return value
}

function facts(source: ContentRef, value: AssetSourceValue): PreviewPipelineSource {
  return {
    originalSource: source, sourceObjectId: value.object_id, inputObjectId: value.object_id, displayName: value.name, size: value.size,
    objectType: 'file', mediaTypeHints: [value.media_type],
  }
}

/** Without reading it: a thumbnail or an inline video asks the Pipeline with this, and reads only to fall back. */
async function describeAsset(source: ContentRef): Promise<PreviewPipelineSource> {
  const value = valueOf(source)
  const granted = typeof value.grant === 'function' && await value.grant()
  return { ...facts(source, value), pipelineObjectId: granted ? async () => value.object_id : undefined }
}

async function resolveAsset(source: ContentRef): Promise<ResolvedPreviewSource> {
  const value = valueOf(source)
  let blob: Blob
  try { blob = await value.read() } catch (error) { throw failure(error) }
  // the asset route serves types it does not list as octet-stream
  const typed = blob.type === value.media_type ? blob : new Blob([blob], { type: value.media_type })
  return {
    ...facts(source, value), size: typed.size, readRef: { kind: 'blob', blob: typed },
    // the viewer converts what this browser cannot show (a HEIC photo, an Office file) once the asset is handed over
    pipelineObjectId: async () => {
      if (typeof value.grant === 'function' && await value.grant()) return value.object_id
      throw new PreviewError('UNSUPPORTED', 'Converted previews need a Zone account')
    },
  }
}

/** "Save to My Files…" of an asset shown in Preview (TODO #798 T1): the directory's way (ui/directory/saveToZone.ts) — read
 * with the Workspace's reader, put into the Zone's store with the user's own session, then committed where they pick. */
function saveAsset(source: ContentRef, { name }: { name: string }): ZoneSaveSource | null {
  const value = (source as { value?: AssetSourceValue }).value
  if (!value || typeof value.read !== 'function') return null
  const releases: (() => void)[] = []
  return {
    name, kind: 'file',
    grant: async () => {
      const blob = await value.read()
      if (isMockRuntime()) return value.object_id
      const { uploadToZoneStore } = await import('../home/exportPackage')
      const stored = await uploadToZoneStore(blob, name, value.media_type || blob.type || 'application/octet-stream')
      releases.push(stored.release)
      return stored.objectId
    },
    mockFiles: async () => [{ path: '', blob: await value.read() }],
    release: () => { for (const release of releases.splice(0)) release() },
  }
}

/** The media of a Surface in reading order (the outline's), for the preview's previous / next. */
export function surfaceMediaSession(store: WorkspaceStore, cellId: string, current: ContentRef): PreviewSessionContext {
  const surfaceId = store.outline.ancestors(cellId).find((id) => store.outline.get(id)?.kind === 'surface')
  return {
    kind: 'provider', sessionId: `aiworkspace:${store.session.workspaceId}:${surfaceId ?? cellId}:${cellId}`, currentItemId: cellId, navigation: 'bounded',
    provider: {
      listItems: async () => {
        const single = [{ id: cellId, source: current }]
        if (!surfaceId) return single
        const cells: EntityEnvelope[] = store.outline.descendants(surfaceId).filter((e) => e.view_type === 'asset' && e.source_id && !e.deleted)
        const items = await Promise.all(cells.map(async (cell): Promise<PreviewSessionItemInput | null> => {
          if (cell.entity_id === cellId) return { id: cellId, source: current }
          try {
            const read: ReadOk<AssetContent> = await store.readBatched<AssetContent>(cell.source_id as string)
            if (read.content.availability !== 'available') return null
            const name = read.content.payload.file_name ?? read.name ?? cell.source_id as string
            return { id: cell.entity_id, source: assetSource(store, read.content.payload, name), title: name }
          } catch { return null }
        }))
        const listed = items.filter((item): item is PreviewSessionItemInput => item !== null)
        return listed.some((item) => item.id === cellId) ? listed : single
      },
    },
  }
}
