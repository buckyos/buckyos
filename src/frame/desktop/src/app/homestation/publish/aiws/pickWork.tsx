import { useCallback } from 'react'
import { useWindowDialog } from '../../../../desktop/windows/dialogs'
import { useI18n } from '../../../../i18n/provider'
import { useHomeStationStore } from '../../store/context'
import { useToast } from '../../ui/toastContext'
import '../../styles/aiws.css'
import type { AiwsWorkCard } from './source'
import { LongReadBody, WorkPickerBody } from './WorkDialogs'

/* AI workspace as a work card (P8) and the AIWS long-read entry (P3). */

export type { AiwsWorkCard } from './source'

/** Opens the workspace picker; resolves the card to attach, or null when cancelled. */
export function useAiwsWorkPicker(): () => Promise<AiwsWorkCard | null> {
  const { t } = useI18n()
  const dialog = useWindowDialog()
  const store = useHomeStationStore()
  return useCallback(() => dialog.open<AiwsWorkCard>({
    title: t('homestation.aiws.pick.title', 'Attach an AI workspace'),
    size: 'md',
    presentation: dialog.surface === 'mobile' ? 'sheet' : 'modal',
    renderBody: controls => <WorkPickerBody controls={controls} store={store} />,
  }).then(card => card ?? null), [dialog, store, t])
}

/** Opens AI Workspace to write a long read there (a new “long read” workspace or an existing one). */
export function useOpenAiwsForArticle(): () => void {
  const { t } = useI18n()
  const dialog = useWindowDialog()
  const toast = useToast()
  return useCallback(() => {
    const opened = () => toast({ text: t('homestation.aiws.longread.opened', 'AI Workspace opened in a new tab. When the long read is ready, post it from there with “Publish to HomeStation…”.') })
    void dialog.open<void>({
      title: t('homestation.aiws.longread.title', 'Write in AI Workspace'),
      size: 'md',
      presentation: dialog.surface === 'mobile' ? 'sheet' : 'modal',
      renderBody: controls => <LongReadBody controls={controls} onOpened={opened} />,
    })
  }, [dialog, t, toast])
}
