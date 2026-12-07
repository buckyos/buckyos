import type { ComponentType } from 'react'
import type { ContentPreviewProps } from '../ContentPreview'
import type { ZoneSaveSource } from '../saveToZone'
import type { ContentRef, PreviewPipelineSource, PreviewProvider, ResolvedPreviewSource } from './types'

export interface PreviewSourceResolver {
  /** A host-owned directory that is browsed through the host's access context. */
  FolderView?: ComponentType<ContentPreviewProps>
  resolvePreviewSource(
    source: ContentRef,
    opts: { signal?: AbortSignal; permissionsContext?: unknown },
  ): Promise<ResolvedPreviewSource>
  /**
   * The source without reading it, where `resolvePreviewSource` reads the whole original (an attachment behind a
   * bearer route): thumbnails and inline videos ask the Pipeline with this and resolve only to fall back on the original.
   */
  describePreviewSource?(source: ContentRef, opts: { signal?: AbortSignal }): Promise<PreviewPipelineSource>
  /** Pipeline work for this kind when it needs another session than the system provider's. */
  ensurePreviewWork?: PreviewProvider['ensurePreviewWork']
  /**
   * "Save to My Files…" (TODO #798 §3 A) for content of this kind, which is not in the viewer's own files: how the
   * object is handed to the viewer's session. Null when this one cannot be saved (a web picture, a message not sent yet).
   */
  saveSource?(source: ContentRef, hints: { name: string }): ZoneSaveSource | null
}

const resolvers = new Map<string, PreviewSourceResolver>()

export function registerPreviewSourceResolver(kind: string, resolver: PreviewSourceResolver): () => void {
  resolvers.set(kind, resolver)
  return () => {
    if (resolvers.get(kind) === resolver) resolvers.delete(kind)
  }
}

export function previewSourceResolverFor(kind: string): PreviewSourceResolver | undefined {
  return resolvers.get(kind)
}

/** How content of a host's kind is saved into the viewer's files, when its host says (`PreviewSourceResolver.saveSource`). */
export function previewSaveSourceOf(source: ContentRef, name: string): ZoneSaveSource | null {
  return resolvers.get(source.kind)?.saveSource?.(source, { name }) ?? null
}
