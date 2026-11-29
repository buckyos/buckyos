import { useEffect, useRef } from 'react'
import { useWindowDialog } from '../../../../desktop/windows/dialogs'
import { useI18n } from '../../../../i18n/provider'
import type { HomeStationCompose } from '../../launch'
import { useHomeStationStore } from '../../store/context'
import '../../styles/aiws.css'
import type { AiwsWorkCard } from './source'
import { MakeCard } from './WorkDialogs'

/**
 * A post handed over by AI Workspace's “Publish to HomeStation…” (P3): its work card is finished here — summary and
 * cover made from the workspace reference — before `onReady` opens the composer with it. Skipping the cover, closing
 * the dialog or a failure keeps the address and title AI Workspace sent.
 */
export function AiwsWorkLaunch({ compose, onReady }: { compose: HomeStationCompose; onReady: (compose: HomeStationCompose) => void }) {
  const { t } = useI18n()
  const dialog = useWindowDialog()
  const store = useHomeStationStore()
  const started = useRef(false)
  useEffect(() => {
    const workRef = compose.work
    if (started.current || !workRef) return
    started.current = true
    const rest: HomeStationCompose = { ...compose }
    delete rest.work
    void dialog.open<AiwsWorkCard | null>({
      title: t('homestation.aiws.launch.title', 'Post from AI Workspace'),
      size: 'sm',
      presentation: dialog.surface === 'mobile' ? 'sheet' : 'modal',
      renderBody: controls => <div className="hs-root"><MakeCard source={null} workRef={workRef} store={store} onDone={card => controls.close(card)} /></div>,
    }).then(card => onReady(card ? { ...rest, category: 'work', link: { url: card.url, title: card.title, summary: card.summary, ...(card.cover ? { cover: card.cover } : {}) } } : rest))
  }, [compose, dialog, onReady, store, t])
  return null
}
