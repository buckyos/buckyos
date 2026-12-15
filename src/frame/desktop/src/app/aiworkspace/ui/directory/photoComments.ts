import { useMemo } from 'react'
import { useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { atTarget } from '../notes/model'

export const photoRange = 'aiws/photo'

export function usePhotoComments(directory: string) {
  const { annotations, byId } = useWorkspaceUi()
  return useMemo(() => {
    const groups = new Map<string, AnnotationMark[]>()
    if (!byId.get(directory)?.capabilities.includes('read')) return groups
    for (const note of atTarget(annotations, directory)) {
      const range = note.payload.range
      if (range?.kind !== photoRange || typeof range.object_id !== 'string' || note.anchor?.state !== 'resolved') continue
      if (!byId.get(note.entityId)?.capabilities.includes('read')) continue
      const messages = groups.get(range.object_id) ?? []
      messages.push(note)
      groups.set(range.object_id, messages)
    }
    return groups
  }, [annotations, byId, directory])
}
