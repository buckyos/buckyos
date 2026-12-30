import { useState } from 'react'
import { ContentPreview, type ContentPreviewProps } from './ContentPreview'
import type { PreviewItemInfo } from './preview/types'
import { useI18n } from '../i18n/provider'
import { useMobileBackHandler, useMobileHeader, useWindowTitleRow } from '../desktop/windows/MobileNavContext'

export type PhonePreviewProps = Omit<ContentPreviewProps, 'titleInHost' | 'actionsInTitleRow' | 'onRequestExit'> & {
  /** What the title row says until the preview names its item. */
  title: string
  onClose: () => void
}

/**
 * ContentPreview as a page of a phone window. The window's title row names the item shown, with "3 of 5" under it in
 * a list, its Back closes the page and its "more" menu has the actions; the preview draws none of them. It fills its host on the window's ground: the
 * host covers the window (a full-screen dialog, an overlay of the App) and starts the content below the row.
 */
export function PhonePreview({ title, onClose, onItemChanged, style, ...props }: PhonePreviewProps) {
  const { t } = useI18n()
  const titleRow = useWindowTitleRow()
  const [shown, setShown] = useState<PreviewItemInfo | null>(null)
  const subtitle = shown && shown.count > 1 ? t('preview.counter', '{{index}} of {{count}}', { index: shown.index + 1, count: shown.count }) : null
  return (
    <>
      <PhonePreviewTitle title={shown?.title ?? title} subtitle={subtitle} onBack={onClose} cover />
      <ContentPreview
        {...props}
        titleInHost
        actionsInTitleRow={titleRow}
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

/**
 * A preview's part of the title row; `cover`: over what the page under it put there, the host's own cover included.
 * Rendered before the preview: what the preview registers itself (its menu, the Back of an archive's folder) has to
 * come after it to count.
 */
export function PhonePreviewTitle({ title, subtitle, onBack, cover = false }: { title?: string; subtitle: string | null; onBack: (() => void) | null; cover?: boolean }) {
  useMobileHeader(title === undefined ? null : { title, subtitle }, undefined, { cover })
  useMobileBackHandler(onBack)
  return null
}
