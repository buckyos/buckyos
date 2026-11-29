import type { HomeStationStore } from '../../store/types'
import type { ObjId } from '../../protocol/feed'
import { prepareForUpload } from '../privacy'

/* AI Workspace as HomeStation reaches it (P3, P8): its module is loaded only when a picker opens. */

export type AiwsModule = typeof import('../../../aiworkspace/ui/homestation/work')
export type AiwsClient = NonNullable<ReturnType<AiwsModule['workClient']>>
export type AiwsWorkItem = Awaited<ReturnType<AiwsModule['listWorks']>>[number]
export type AiwsCanvas = ReturnType<AiwsModule['workCanvases']>[number]

/** A work card: the workspace or canvas address and its meta, with a cover stored as a `cyfile`. */
export interface AiwsWorkCard {
  url: string
  title: string
  summary: string
  cover?: ObjId
}

export interface AiwsWorkRef { workspaceId: string; surfaceId?: string | null }

/** `meta`: reading the workspace; `cover`: fetching its picture; `snapshot`: rendering the canvas; `upload`: storing the picture. */
export type MakePhase = 'meta' | 'cover' | 'snapshot' | 'upload'

/** The module and a client, or null where AI Workspace can't be reached from this page. */
export async function connectAiws(): Promise<{ aiws: AiwsModule; client: AiwsClient } | null> {
  const aiws = await import('../../../aiworkspace/ui/homestation/work')
  const client = aiws.workClient()
  return client ? { aiws, client } : null
}

const EXTENSIONS: Record<string, string> = { 'image/png': 'png', 'image/jpeg': 'jpg', 'image/gif': 'gif', 'image/webp': 'webp', 'image/avif': 'avif', 'image/bmp': 'bmp' }

/** No page address: the workspace can't be linked to. */
export class NoWorkPage extends Error {}

/**
 * The card of a workspace or canvas: its meta, then a cover — the workspace's own picture, else a snapshot of the
 * canvas — uploaded into this station. Aborting `coverSignal` (or any failure making the cover) gives the card without one.
 */
export async function makeWorkCard(
  { aiws, client }: { aiws: AiwsModule; client: AiwsClient },
  ref: AiwsWorkRef,
  store: HomeStationStore,
  coverSignal: AbortSignal,
  onPhase: (phase: MakePhase) => void,
): Promise<AiwsWorkCard> {
  onPhase('meta')
  const work = await aiws.openWork(client, ref.workspaceId)
  const meta = await aiws.describeWork(work, ref.surfaceId ?? null)
  if (!meta) throw new NoWorkPage()
  const card: AiwsWorkCard = { url: meta.url, title: [...meta.title].slice(0, 120).join(''), summary: [...meta.summary].slice(0, 280).join('') }
  try {
    let picture: Blob | null
    if (meta.cover) {
      onPhase('cover')
      picture = await aiws.coverPicture(client, ref.workspaceId, meta.cover)
    } else {
      onPhase('snapshot')
      picture = await aiws.canvasSnapshot(work, ref.surfaceId ?? null, coverSignal)
    }
    coverSignal.throwIfAborted()
    if (!picture) return card
    onPhase('upload')
    const type = picture.type || 'image/png'
    // a workspace cover may be a phone photo: where it was taken stays out of the post (F5)
    const { file } = await prepareForUpload(new File([picture], `cover.${EXTENSIONS[type] ?? 'png'}`, { type }))
    const cover = await store.uploadAttachment(file, 'image', { signal: coverSignal })
    return { ...card, cover }
  } catch (error) {
    if (!coverSignal.aborted) console.warn('work cover not made', error)
    return card
  }
}
