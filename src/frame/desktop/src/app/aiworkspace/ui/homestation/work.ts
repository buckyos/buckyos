/* AI Workspace as a source of HomeStation works (HomeStation UI 改进 P3, P8, Q9): a workspace or one of its canvases
 * becomes a work card — its canonical address, its title, a summary and a cover — and nothing else: HomeStation does
 * not publish it here nor change who may open it (a reader without access sees this app's own no-access page).
 *
 * The cover is the workspace's own (`config.cover`); without one, a snapshot of the canvas made the way a print is
 * (`print.package`, then the Workflow's `media.page` as PNG, run as the caller): the first page of a flow canvas, the
 * first step of a free canvas's presentation path. A canvas the caller may not export, or a free canvas without a
 * path, has no snapshot. Language-free: HomeStation words everything. */

import { WorkflowRunStatus, type WorkflowRunOutput } from 'buckyos'
import { READY_EXPRESSION } from '@print/package'
import { defaultPaper, paperOf, type Paper } from '@print/page'
import { resolveNdmSource } from '../../../../components/preview/ndmSource'
import type { ContentRef } from '../../../../components/preview/types'
import { AiwsClient, unwrap } from '../../api/client'
import { resolveTransport } from '../../api/transport'
import type { AstNode, EntityEnvelope, KeyedContent, RichTextContent, ShowPathPayload, WorkspaceInfo } from '../../api/types'
import { createDemoWorkspace } from '../../api/demos'
import { workspacePageUrl } from '../../links'
import { pathsOf, playable, resolveSteps } from '../../presentation/model'
import { OutlineModel } from '../../state/outline'
import { formatPageDate } from '../controls/pdfframe/context'
import { transportAssetReader } from '../media/previewGrant'
import { assetSourceOf } from '../media/source'
import { PAGE_DEFINITION, pageRuns } from '../print/generate'
import { SURFACES_ROOT } from '../surfaces/tree'

/** A workspace, or one canvas of it. */
export interface WorkRef { workspaceId: string; surfaceId?: string | null }

export interface WorkListItem { workspaceId: string; title: string; updatedAt: string | null; cover: { object_id: string; media_type: string } | null }

export interface WorkCanvas { surfaceId: string; title: string; mode: 'flow' | 'free' }

/** What a card says: `url` the page, `cover` the workspace's picture when it has one. */
export interface WorkMeta { url: string; title: string; summary: string; cover: { object_id: string; media_type: string } | null }

/** One opened workspace: its info and outline, read once for the steps of a card. */
export interface Work { client: AiwsClient; info: WorkspaceInfo; outline: OutlineModel }

const SUMMARY_CHARS = 120
const PX_PER_MM = 96 / 25.4

/** The service, as this page reaches it; null where there is none (the Desktop's mock runtime without the dev override). */
export function workClient(): AiwsClient | null {
  const availability = resolveTransport()
  return availability.ok ? new AiwsClient(availability.transport) : null
}

/** The caller's workspaces, the most recently opened or changed first. */
export async function listWorks(client: AiwsClient): Promise<WorkListItem[]> {
  const { workspaces } = unwrap(await client.wsList())
  const at = (w: (typeof workspaces)[number]) => w.opened_at ?? w.updated_at ?? ''
  return [...workspaces].sort((a, b) => (at(a) < at(b) ? 1 : at(a) > at(b) ? -1 : 0))
    .map((w) => ({ workspaceId: w.workspace_id, title: w.title, updatedAt: w.updated_at ?? null, cover: w.cover ?? null }))
}

export async function openWork(client: AiwsClient, workspaceId: string): Promise<Work> {
  const ws = { workspace_id: workspaceId }
  const outline = new OutlineModel(async () => unwrap(await client.outline(ws)).entities, async () => [], null)
  const [info] = await Promise.all([client.wsGetInfo(ws).then(unwrap), outline.reload()])
  return { client, info, outline }
}

function surfaces(outline: OutlineModel): EntityEnvelope[] {
  const out: EntityEnvelope[] = []
  const walk = (parentId: string) => {
    for (const e of outline.treeChildrenOf(parentId)) {
      if (e.type_id !== 'buckyos.container') continue
      if (e.kind === 'surface') { if (!e.path_only) out.push(e) } else if (e.kind === 'folder') walk(e.entity_id)
    }
  }
  walk(SURFACES_ROOT)
  return out
}

const titleOf = (e: EntityEnvelope) => e.title ?? e.name ?? e.entity_id
const modeOf = (e: EntityEnvelope): 'flow' | 'free' => (e.layout?.mode === 'free' ? 'free' : 'flow')

/** The canvases the caller may read, in tree order. */
export function workCanvases(work: Work): WorkCanvas[] {
  return surfaces(work.outline).map((e) => ({ surfaceId: e.entity_id, title: titleOf(e), mode: modeOf(e) }))
}

function plainText(node: AstNode | undefined, out: string[]) {
  if (!node || node.type === 'heading') return
  if (typeof node.text === 'string') { out.push(node.text); return }
  for (const child of node.content ?? []) plainText(child, out)
  if (node.type !== 'doc') out.push(' ')
}

/** The beginning of a flow canvas's text (its rich text Blocks in page order, headings left out), at most 120 characters. */
async function flowText(work: Work, surfaceId: string): Promise<string> {
  const sources = work.outline.descendants(surfaceId)
    .filter((e) => e.type_id === 'buckyos.cell' && e.view_type === 'richtext' && e.source_id)
    .map((e) => e.source_id as string)
  const unique = [...new Set(sources)].slice(0, 4)
  if (unique.length === 0) return ''
  const { results } = unwrap(await work.client.readMany({ workspace_id: work.info.workspace_id }, unique.map((entity_id) => ({ entity_id }))))
  const parts: string[] = []
  for (const result of results) {
    if (!result.ok) continue
    plainText((result.content as Partial<RichTextContent> | undefined)?.content, parts)
    if (parts.join('').length > SUMMARY_CHARS * 2) break
  }
  const text = parts.join('').replace(/\s+/g, ' ').trim()
  const chars = [...text]
  return chars.length > SUMMARY_CHARS ? `${chars.slice(0, SUMMARY_CHARS - 1).join('').trimEnd()}…` : text
}

/** The card of a workspace (`surfaceId` null) or one canvas: null when the deployment gives workspaces no page address. */
export async function describeWork(work: Work, surfaceId: string | null): Promise<WorkMeta | null> {
  const all = surfaces(work.outline)
  const surface = surfaceId ? all.find((e) => e.entity_id === surfaceId) ?? null : null
  const url = workspacePageUrl(work.info.public_base, work.info.title, surface ? { id: surface.entity_id, title: titleOf(surface) } : null)
  if (!url) return null
  const flow = surface ? (modeOf(surface) === 'flow' ? surface : null) : all.find((e) => modeOf(e) === 'flow') ?? null
  const text = flow ? await flowText(work, flow.entity_id).catch(() => '') : ''
  const summary = text || (surface ? work.info.title : all.map(titleOf).join(' · '))
  const cover = work.info.settings?.cover ?? null
  return { url, title: surface ? titleOf(surface) : work.info.title, summary, cover: cover ? { object_id: cover.object_id, media_type: cover.media_type } : null }
}

/** A workspace's cover as a Preview source: a list shows the Pipeline's still of its size, not the whole picture. */
export function coverSource(client: AiwsClient, workspaceId: string, cover: { object_id: string; media_type: string }): ContentRef {
  return assetSourceOf(transportAssetReader(client.transport, workspaceId), { object_id: cover.object_id, media_type: cover.media_type }, 'cover')
}

/** The bytes of a workspace's cover. */
export async function coverPicture(client: AiwsClient, workspaceId: string, cover: { object_id: string; media_type: string }): Promise<Blob> {
  const blob = await client.transport.download(`asset/${workspaceId}/${cover.object_id}`)
  return blob.type === cover.media_type ? blob : new Blob([blob], { type: cover.media_type })
}

/** What a snapshot shows: a flow canvas's first page (3:4), a free canvas's first presentation step (its stage's shape). */
interface SnapshotTarget { surfaceId: string; pathId: string | null; paper: Paper }

async function snapshotTarget(work: Work, surface: EntityEnvelope): Promise<SnapshotTarget | null> {
  if (!surface.capabilities.includes('export')) return null
  if (modeOf(surface) === 'flow') return { surfaceId: surface.entity_id, pathId: null, paper: paperOf('4:3', 'portrait') }
  const paths = pathsOf(work.outline, 'presentation')
  if (paths.length === 0) return null
  const { results } = unwrap(await work.client.readMany({ workspace_id: work.info.workspace_id }, paths.map((p) => ({ entity_id: p.entity_id }))))
  let through: SnapshotTarget | null = null
  for (const [i, result] of results.entries()) {
    const payload = result.ok ? (result.content as KeyedContent<ShowPathPayload>).payload : null
    if (!payload) continue
    const steps = playable(resolveSteps(work.outline, payload))
    const target = { surfaceId: surface.entity_id, pathId: paths[i].entity_id, paper: defaultPaper('free', payload.stage) }
    if (steps[0]?.surfaceId === surface.entity_id) return target
    if (!through && steps.some((s) => s.surfaceId === surface.entity_id)) through = target
  }
  return through
}

function snapshotOf(output: WorkflowRunOutput): string {
  const shot = output.output.page_snapshot as { image_obj_id?: unknown } | undefined
  const id = typeof shot?.image_obj_id === 'string' ? shot.image_obj_id : ''
  if (output.status !== WorkflowRunStatus.Completed || !id) {
    const error = output.run_error ?? Object.values(output.node_errors ?? {})[0] ?? null
    throw new Error(error ? `${error.code}: ${error.message}` : String(output.status))
  }
  if (output.delivery.held === 0 && output.delivery.hold_error) throw new Error(output.delivery.hold_error)
  return id
}

/** A PNG of the canvas (`surfaceId`, or the workspace's first canvas that has one), or null when none can be made. */
export async function canvasSnapshot(work: Work, surfaceId: string | null, signal: AbortSignal): Promise<Blob | null> {
  const candidates = surfaces(work.outline).filter((e) => !surfaceId || e.entity_id === surfaceId)
  let target: SnapshotTarget | null = null
  for (const surface of candidates) {
    target = await snapshotTarget(work, surface)
    if (target) break
  }
  if (!target) return null
  const pkg = unwrap(await work.client.printPackage({
    workspace_id: work.info.workspace_id, surface_id: target.surfaceId, ...(target.pathId ? { path_id: target.pathId } : {}),
    paper: target.paper, date: formatPageDate(), locale: document.documentElement.lang || 'en',
  }, signal))
  const runs = await pageRuns(work.client.transport)
  const { run_id: runId } = await runs.createRun({
    workflow_id: PAGE_DEFINITION,
    input: { obj_id: pkg.obj_id, output: 'png', viewport_width: Math.ceil(target.paper.width_mm * PX_PER_MM), viewport_height: Math.ceil(target.paper.height_mm * PX_PER_MM), scale: 1, wait_ready: READY_EXPRESSION },
  })
  const cancel = () => { void runs.cancelRun({ run_id: runId, reason: 'cover no longer wanted' }).catch(() => {}) }
  signal.addEventListener('abort', cancel, { once: true })
  try {
    await runs.startRun(runId)
    const until = Date.now() + 5 * 60_000
    for (;;) {
      signal.throwIfAborted()
      const output = await runs.getRunOutput(runId)
      if (output.terminal) {
        const { endpoint, sessionToken } = await work.client.transport.importOptions()
        const read = await resolveNdmSource({ kind: 'object-id', objectId: snapshotOf(output) }, endpoint, sessionToken, signal)
        if (read.readRef.kind !== 'blob') throw new Error('the snapshot could not be read')
        return new Blob([read.readRef.blob], { type: 'image/png' })
      }
      if (Date.now() > until) throw new Error(String(output.status))
      await new Promise((resolve) => window.setTimeout(resolve, 1000))
    }
  } finally {
    signal.removeEventListener('abort', cancel)
  }
}

/** A new workspace from the “long read” template (one flow page with a rich text Block titled `title`). */
export async function createLongRead(client: AiwsClient, title: string): Promise<string> {
  return (await createDemoWorkspace(client, 'longread', title)).workspace_id
}

/** The page of a workspace, or null without a page address. */
export async function workspaceAddress(client: AiwsClient, workspaceId: string): Promise<string | null> {
  const info = unwrap(await client.wsGetInfo({ workspace_id: workspaceId }))
  return workspacePageUrl(info.public_base, info.title)
}

export { workspaceLaunchUrl } from '../../launch'
