import { FileClock } from 'lucide-react'
import { useCallback, useRef } from 'react'
import { useMobileBackHandler } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import { useHsNav, type HsPage } from '../navContext'
import { ColumnBody, PageHeader } from '../ui/primitives'
import { PublishComposer, type ComposerGuard } from './PublishComposer'

/** The composer page: leaving it (the header's back, the phone's back key) asks to keep a post that has content (P4). */
export function PublishPage({ page }: { page: Extract<HsPage, { name: 'publish' }> }) {
  const { t } = useI18n()
  const nav = useHsNav()
  const guard = useRef<ComposerGuard | null>(null)
  const leaving = useRef(false)
  const { back } = nav
  const leave = useCallback(async () => {
    if (leaving.current) return
    leaving.current = true
    try {
      if (!guard.current || await guard.current()) back()
    } finally {
      leaving.current = false
    }
  }, [back])
  const onBack = useCallback(() => void leave(), [leave])
  useMobileBackHandler(onBack)
  const actions = page.edit ? undefined : (
    <button type="button" className="hs-btn is-small" onClick={() => nav.navigate({ name: 'drafts' })} data-testid="hs-publish-drafts">
      <FileClock size={16} />
      {t('homestation.compose.drafts', 'Drafts')}
    </button>
  )
  return (
    <div className="flex h-full min-h-0 flex-col">
      <PageHeader title={page.edit ? t('homestation.edit.title', 'Edit post') : t('homestation.publish.title', 'New post')} onBack={onBack} backLabel={t('common.back', 'Back')} actions={actions} menu={page.edit ? undefined : [{ id: 'drafts', label: t('homestation.compose.drafts', 'Drafts'), run: () => nav.navigate({ name: 'drafts' }) }]} />
      <ColumnBody>
        <PublishComposer key={page.edit?.entry ?? page.draftId ?? page.shareId ?? page.share?.requestId ?? page.mode ?? 'new'} edit={page.edit} draftId={page.draftId} shareId={page.shareId} share={page.share} mode={page.mode} guardRef={guard} />
      </ColumnBody>
    </div>
  )
}
