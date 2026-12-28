import { useState } from 'react'
import { ContentPreview, type ContentPreviewProps } from './ContentPreview'
import type { PreviewItemInfo } from './preview/types'
import { useI18n } from '../i18n/provider'
import { useMobileBackHandler, useMobileHeader } from '../desktop/windows/MobileNavContext'

export type PhonePreviewProps = Omit<ContentPreviewProps, 'titleInHost' | 'onRequestExit'> & {
  /** What the title row says until the preview names its item. */
  title: string
  onClose: () => void
}

/**
 * ContentPreview as a page of a phone window. The window's title row names the item shown, with "3 of 5" under it in
 * a list, and its Back closes the page; the preview draws neither. It fills its host on the window's ground: the
 * host covers the window (a full-screen dialog, an overlay of the App) and starts the content below the row.
 */
export function PhonePreview({ title, onClose, onItemChanged, style, ...props }: PhonePreviewProps) {
  const { t } = useI18n()
  const [shown, setShown] = useState<PreviewItemInfo | null>(null)
  const subtitle = shown && shown.count > 1 ? t('preview.counter', '{{index}} of {{count}}', { index: shown.index + 1, count: shown.count }) : null
  return (
    <>
      <PageTitle title={shown?.title ?? title} subtitle={subtitle} onBack={onClose} />
      <ContentPreview
        {...props}
        titleInHost
        style={{ background: 'var(--cp-bg)', ...style }}
        onItemChanged={(item) => {
          setShown(item)
          onItemChanged?.(item)
        }}
        onRequestExit={onClose}
      />
    </>
  )
}

/** The page's part of the title row: it covers what the page under it put there, the host's own cover included. */
function PageTitle({ title, subtitle, onBack }: { title: string; subtitle: string | null; onBack: () => void }) {
  useMobileHeader({ title, subtitle }, undefined, { cover: true })
  useMobileBackHandler(onBack)
  return null
}
