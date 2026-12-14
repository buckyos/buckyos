import type { CellPayload, Json, KeyedContent, Result, ExtAddFromTemplateResult } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import { readable } from '../canvas/reading'
import type { BridgeTarget } from './bridge'

interface PageSpec {
  seed: string
  title: string
  layout: 'flow' | 'free'
  config?: Record<string, Json>
  blocks: { id: string; payload: CellPayload; text?: string; placement?: Json }[]
}

export async function instantiatePage(store: WorkspaceStore, target: BridgeTarget, value: Json, open: boolean) {
  const page = typeof value === 'string' ? undefined : value as unknown as PageSpec
  const id = page?.seed ?? String(value)
  const definition = target.payload.def_ref
  if (!definition || !/^[a-z0-9][a-z0-9_-]{0,55}$/.test(id)) throw new Error('Invalid page seed')
  const folder = id + '-content'
  const verify = async () => {
    const entity = store.outline.get(id)
    if (!entity) return false
    const read = await store.session.read<KeyedContent<{ config?: { instance?: { seed: string; definition: { entity_id: string } } } }>>(id)
    const instance = read.content.payload?.config?.instance
    if (!readable(entity) || entity.kind !== 'surface' || entity.content_folder_id !== folder ||
      store.outline.get(folder)?.surface_id !== id || instance?.seed !== id || instance.definition?.entity_id !== definition.entity_id) {
      throw new Error('Page identity conflict · ' + id)
    }
    return true
  }
  const verifyExisting = async () => { await store.outline.reload(); return verify() }
  if (!await verify()) {
    if (!page) return false
    if (!store.outline.get('surfaces')?.capabilities.includes('structure') || !['flow', 'free'].includes(page.layout) ||
        !Array.isArray(page.blocks) || !page.blocks.length || page.blocks.length > 512) throw new Error('Page creation unavailable')
    const result = await store.session.call<Result<ExtAddFromTemplateResult>>('ext.add_from_template', {
      workspace_id: store.session.workspaceId, parent_id: 'surfaces', instance_id: target.cell.entity_id, id_seed: id, page,
    })
    if (!result.ok) throw new Error(result.error.detail || result.error.code)
    if (result.root_id !== id || !await verifyExisting()) throw new Error('Page identity conflict · ' + id)
  }
  if (open) target.openEntity?.(id)
  return page ? id : true
}
