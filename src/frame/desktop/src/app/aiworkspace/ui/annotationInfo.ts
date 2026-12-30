/* Annotation wording shared by the panel and the editors (design §3.7): what an anchor's state means,
 * what an annotation is about, jumping to where it is shown. */

import type { AnchorInfo } from '../api/types'
import { aiwsT } from '../i18n'
import type { AnnotationMark } from '../state/hooks'
import type { WorkspaceStore } from '../state/store'
import { describeTarget } from './creators'

/** Whether the caller may comment under `folderId` (an annotation's parent: a canvas's content folder, a data folder):
 * `comment` on that folder as its envelope says — a grant on a path counts, and a refusal there too — else on the
 * Workspace. */
export function commentsIn(store: WorkspaceStore, folderId: string | null): boolean {
  const folder = folderId ? store.outline.get(folderId) : undefined
  return (folder?.capabilities ?? store.session.info().capabilities).includes('comment')
}

/** The anchor state as the backend resolved it, in words (`aiws-anchor-state`). */
export function anchorStatus(anchor: AnchorInfo): string {
  switch (anchor.state) {
    case 'resolved':
      if (anchor.range_status === 'relocated') return aiwsT('aiworkspace.data.anchor.relocated')
      if (anchor.range_status === 'unchecked') return aiwsT('aiworkspace.data.anchor.validByApp')
      return aiwsT('aiworkspace.data.anchor.valid')
    case 'degraded':
      if (anchor.level === 'range') return aiwsT('aiworkspace.data.anchor.rangeDeleted')
      if (anchor.level === 'target' && anchor.position) return aiwsT('aiworkspace.data.anchor.blockDeleted')
      if (anchor.level === 'target') return aiwsT('aiworkspace.data.anchor.exactLostOnBlock')
      return aiwsT('aiworkspace.data.anchor.deletedOnObject')
    case 'target_deleted':
      return aiwsT('aiworkspace.data.anchor.targetDeleted')
    default:
      return aiwsT('aiworkspace.data.anchor.unresolved')
  }
}

export function annotationLabel(mark: AnnotationMark): string {
  return mark.payload.context?.label ?? (mark.payload.target ? describeTarget(mark.payload.target) : aiwsT('aiworkspace.data.stickyNote'))
}

/** Scroll to where the annotation is shown, if it is shown. */
export function revealAnnotation(entityId: string) {
  // a canvas under an opened document shows the same text, inert
  const element = [...document.querySelectorAll(`[data-anno-${CSS.escape(entityId)}]`)].find((shown) => !shown.closest('[inert]'))
  element?.scrollIntoView({ block: 'center', behavior: 'smooth' })
  return element !== undefined
}
