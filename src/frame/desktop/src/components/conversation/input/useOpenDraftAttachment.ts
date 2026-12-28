import { useCallback } from 'react'
import { useOptionalWindowDialog } from '../../../desktop/windows/dialogs'
import { useI18n } from '../../../i18n/provider'
import type { ContentRef } from '../../preview/types'
import { useOpenAttachment } from '../media/context'
import { draftAttachmentSource, type AttachmentDirectory, type ComposerAttachmentItem } from './attachmentDraft'

function directoryFiles(directory: AttachmentDirectory, draftId: string, zoneKey?: string) {
  const items: { id: string; title: string; source: ContentRef }[] = []
  const visit = (folder: AttachmentDirectory, path: string) => {
    for (const child of folder.children) {
      if (child.kind === 'dir') {
        visit(child, `${path}/${child.name}`)
      } else {
        const title = `${path}/${child.file.name}`
        const id = `${draftId}/${title}`
        items.push({ id, title, source: draftAttachmentSource({ id, file: child.file, zoneKey }) })
      }
    }
  }
  visit(directory, directory.name)
  return items
}

export function useOpenDraftAttachment() {
  const open = useOpenAttachment()
  const dialog = useOptionalWindowDialog()
  const { t } = useI18n()
  return useCallback((attachment: ComposerAttachmentItem) => {
    if (!attachment.directory) {
      open({ id: attachment.id, label: attachment.file.name, source: draftAttachmentSource(attachment) }, null)
      return
    }
    const items = directoryFiles(attachment.directory, attachment.id, attachment.zoneKey)
    const first = items[0]
    if (first) {
      open({ id: first.id, label: first.title, source: first.source }, null, {
        kind: 'list', sessionId: attachment.id, items, currentIndex: 0, navigation: 'bounded',
      })
    } else {
      void dialog?.open({ title: attachment.directory.name, size: 'sm', renderBody: () => t('archive.emptyFolder.title') })
    }
  }, [open, dialog, t])
}
