/* The AI Workspace window's own transfer target (剪贴板规范 §5), for when no canvas is shown there: a delivery from the
 * Shell ("Send to another BuckyOS app…" on a phone, a paste of a desktop object) is handed over without a target, and
 * the window shows the handover panel to choose its canvas (TODO aiws-import-quick-entry §3.1). A canvas, once shown,
 * registers its own target in its place; when it goes, this one comes back. Only files are taken: Zone files by
 * reference, local files as bytes. */

import { readZoneContent, type ZoneContent } from 'buckyos/content'
import { CONTENT_REFS_FORMAT, readContentRefs } from 'buckyos/transfer'
import { useEffect } from 'react'
import { registerWindowTransferTarget, subscribeWindowTransferTargets, windowTransferTarget, type TransferDeliveryResult, type WindowTransferTarget } from '../../../../transfer'
import { aiwsT } from '../../i18n'
import { externalImports } from '../import/externalImport'

/** The Zone items of a delivered reference list: one item, several, or the list's own value. */
export function zoneItemsOf(value: unknown): ZoneContent[] | undefined {
  if (typeof value === 'string') return readContentRefs(value)
  const items = (Array.isArray(value) ? value : [value]).map((v) => readZoneContent(v))
  return items.every((item): item is ZoneContent => item !== undefined) ? items : undefined
}

export const filesOf = (value: unknown): File[] | undefined => {
  const list = Array.isArray(value) ? value : [value]
  return list.every((v) => v instanceof File) ? list as File[] : undefined
}

const TARGET_ID = 'aiws-handover'

function handoverTarget(windowId: string): WindowTransferTarget {
  const delivered = new Map<string, TransferDeliveryResult>()
  return {
    probe: (probe) => {
      const accept = probe.items.flatMap((item) => {
        const format = item.kind === 'zone-file' && item.formats.includes(CONTENT_REFS_FORMAT) ? CONTENT_REFS_FORMAT
          : item.kind === 'local-file' && item.formats.includes('files') ? 'files' : null
        return format && item.operations.includes('copy') ? [{ itemKey: item.itemKey, format, operation: 'copy' as const }] : []
      })
      return accept.length ? { targetId: TARGET_ID, accept, action: aiwsT('aiworkspace.handover.transferAction') } : null
    },
    deliver: (delivery) => {
      const known = delivered.get(delivery.operationId)
      if (known) return Promise.resolve(known)
      const items: ZoneContent[] = []
      const files: File[] = []
      const status: TransferDeliveryResult['items'] = []
      for (const item of delivery.items) {
        const refs = item.format === CONTENT_REFS_FORMAT ? zoneItemsOf(item.value) : undefined
        const local = item.format === 'files' ? filesOf(item.value) : undefined
        if (refs?.length) items.push(...refs)
        else if (local?.length) files.push(...local)
        status.push({ itemKey: item.itemKey, status: refs?.length || local?.length ? 'accepted' : 'skipped' })
      }
      const taken = items.length > 0 || files.length > 0
      if (taken) externalImports.offer({ name: items[0]?.hints.name ?? files[0]?.name ?? '', items, files, target: null }, windowId)
      const result: TransferDeliveryResult = { status: taken ? 'accepted' : 'failed', items: status }
      delivered.set(delivery.operationId, result)
      return Promise.resolve(result)
    },
    status: (operationId) => Promise.resolve(delivered.get(operationId) ?? null),
  }
}

/** Keep the window's fallback target registered whenever no canvas has registered one. */
export function useHandoverTransferTarget(windowId: string | undefined): void {
  useEffect(() => {
    if (!windowId) return
    const target = handoverTarget(windowId)
    let release: (() => void) | null = null
    const ensure = () => {
      if (windowTransferTarget(windowId)) return
      release = registerWindowTransferTarget(windowId, target)
    }
    ensure()
    const stop = subscribeWindowTransferTargets(ensure)
    return () => { stop(); release?.() }
  }, [windowId])
}
