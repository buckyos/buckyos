import type { ActivityNotifyItem } from '@buckyos/desktop-shared/activity/model'

export interface HintBaseline {
  at: number
  ids: Set<string>
  awaitingOrigin: Set<string>
}

export function nextNotificationHint(last: HintBaseline | null, notifies: ActivityNotifyItem[], visible: boolean, now: number) {
  const at = Math.max(last?.at ?? 0, notifies[0]?.timestamp ?? 0)
  const ids = last?.at === at ? new Set(last.ids) : new Set<string>()
  const awaitingOrigin = new Set<string>()
  let hint: ActivityNotifyItem | undefined
  for (const item of notifies) {
    if (item.timestamp === at) ids.add(item.notifyId)
    // A hint interrupts: only for what is timely. The rest is counted by the bell.
    if (!last || !visible || item.status !== 'open' || item.level === 'quiet' || item.level === 'normal') continue
    const fresh = item.timestamp > last.at || (item.timestamp === last.at && !last.ids.has(item.notifyId))
    if (!fresh && !last.awaitingOrigin.has(item.notifyId)) continue
    if (item.downloadFailure && item.level !== 'urgent') {
      if (now - item.downloadFailure.occurredAt > 60_000) continue
      if (!item.downloadFailure.origin) {
        awaitingOrigin.add(item.notifyId)
        continue
      }
    }
    hint ??= item
  }
  return { baseline: { at, ids, awaitingOrigin }, hint }
}
