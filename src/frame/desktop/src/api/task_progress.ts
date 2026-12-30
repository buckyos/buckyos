export { toProgressPercent } from '@buckyos/desktop-shared/activity/taskProgress'

export function progressEventCounts(progress: unknown) {
  if (!progress || typeof progress !== 'object' || Array.isArray(progress)
    || !('completed' in progress) || !('total' in progress)) return
  const { completed, total } = progress
  if (typeof completed === 'number' && Number.isSafeInteger(completed) && completed >= 0
    && typeof total === 'number' && Number.isSafeInteger(total) && total > 0 && completed <= total) {
    return { completed, total }
  }
}
