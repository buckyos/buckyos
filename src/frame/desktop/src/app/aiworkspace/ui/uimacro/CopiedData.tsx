/* What a page copied from this one gets of the data a Block shows (`tree.clone`, `data_ownership`): a copy of its own,
 * an empty one of its own, or the same data. Set on the Block; a button that makes pages from the canvas lists it. */

import { useCallback } from 'react'
import type { EntityEnvelope, KeyedContent } from '../../api/types'
import { describeError } from '../../api/session'
import { useLoad, useOutlineVersion, useStore, useVersion } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { surfacesIn } from '../canvas/surfaceOps'
import { surfaceOf } from '../controls/schedule/params'
import { entityLabel } from '../sources/dataOps'

type Ownership = 'own' | 'fresh' | 'shared'
type OwnedPayload = { data_ownership?: Ownership }
const COPIED = new Set(['buckyos.table-source', 'buckyos.richtext', 'buckyos.record', 'buckyos.asset-ref', 'buckyos.annotation'])

/** The data a Block shows that lies in its canvas's own content folder, and the data from elsewhere. */
function dataOf(store: WorkspaceStore, block: EntityEnvelope): { own: EntityEnvelope[]; other: EntityEnvelope[] } {
  const folder = store.outline.get(surfaceOf(store, block.entity_id) ?? '')?.content_folder_id
  const shown = [block.source_id, ...Object.values(block.bindings ?? {}).flat()].flatMap((id) => {
    const data = typeof id === 'string' ? store.outline.get(id) : undefined
    return data && !data.deleted && COPIED.has(data.type_id) ? [data] : []
  })
  const own = shown.filter((data) => folder && store.outline.ancestors(data.entity_id).includes(folder))
  return { own, other: shown.filter((data) => !own.includes(data)) }
}

const ownershipOf = async (store: WorkspaceStore, id: string) => {
  const { payload, key_revs } = (await store.readBatched<KeyedContent<OwnedPayload>>(id)).content
  return { value: payload.data_ownership ?? 'own', rev: key_revs.data_ownership ?? 0, set: payload.data_ownership !== undefined }
}

export function DataOwnership({ block, readOnly }: { block: EntityEnvelope; readOnly: boolean }) {
  const store = useStore()
  const { t } = useAiwsText()
  const version = useVersion(`e:${block.entity_id}`)
  const { data } = useLoad(useCallback(() => ownershipOf(store, block.entity_id), [store, block.entity_id]), version)
  if (dataOf(store, block).own.length === 0 || !data) return null
  const change = (value: Ownership) => {
    const key = { key: 'data_ownership', expect: { rev: data.rev } }
    if (value === 'own' && !data.set) return
    void store.submit({ editId: `key:${block.entity_id}:data_ownership`, label: t('aiworkspace.uimacro.copied.label'), operations: [value === 'own'
      ? { op: 'entity.unset_keys', entity_id: block.entity_id, keys: [key] }
      : { op: 'entity.set_keys', entity_id: block.entity_id, keys: [{ ...key, value }] }] }).catch((error: unknown) => store.notify('error', describeError(error)))
  }
  return (
    <label className="aiws-props-field">
      <span className="aiws-props-label" title={t('aiworkspace.uimacro.copied.hint')}>{t('aiworkspace.uimacro.copied.label')}</span>
      <select data-testid="aiws-props-ownership" value={data.value} disabled={readOnly || !block.capabilities.includes('update')} onChange={(e) => change(e.target.value as Ownership)}>
        <option value="own">{t('aiworkspace.uimacro.copied.own')}</option>
        <option value="fresh">{t('aiworkspace.uimacro.copied.fresh')}</option>
        <option value="shared">{t('aiworkspace.uimacro.copied.shared')}</option>
      </select>
    </label>
  )
}

/** What pages made from a sample have of their own and what they share, by the names of the data. */
export function SampleData({ sampleId }: { sampleId: string }) {
  const store = useStore()
  const { t, list } = useAiwsText()
  const version = useOutlineVersion()
  const { data } = useLoad(useCallback(async () => {
    const sample = store.outline.get(sampleId)
    const pages = new Set((sample?.kind === 'surface' ? [sample] : surfacesIn(store, sampleId)).map((page) => page.entity_id))
    const blocks = store.outline.all().filter((e) => !e.deleted && (e.source_id || e.bindings) && pages.has(surfaceOf(store, e.entity_id) ?? ''))
    const out: Record<Ownership, Set<string>> = { own: new Set(), fresh: new Set(), shared: new Set() }
    for (const block of blocks) {
      const { own, other } = dataOf(store, block)
      const how = own.length ? (await ownershipOf(store, block.entity_id)).value : 'own'
      for (const entity of own) out[how].add(entityLabel(entity))
      for (const entity of other) out.shared.add(entityLabel(entity))
    }
    return { own: [...out.own], fresh: [...out.fresh], shared: [...out.shared] }
  }, [store, sampleId]), version)
  if (!data) return null
  const lines = ([['own', 'aiworkspace.uimacro.copied.ownList'], ['fresh', 'aiworkspace.uimacro.copied.freshList'], ['shared', 'aiworkspace.uimacro.copied.sharedList']] as const).filter(([how]) => data[how].length > 0)
  return <span className="aiws-muted aiws-ui-binding-note" data-testid="aiws-ui-sample-data">{lines.map(([how, key]) => <span key={how} data-how={how}>{t(key, { names: list(data[how]) })}<br /></span>)}</span>
}
