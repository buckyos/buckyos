import { useCallback, type CSSProperties } from 'react'
import { ContentPreview } from '../../../components/ContentPreview'
import { PhonePreview } from '../../../components/PhonePreview'
import type { ContentRef, PreviewFitMode, PreviewSessionContext } from '../../../components/preview/types'
import { useWindowDialog } from '../../../desktop/windows/dialogs'

export interface MediaViewerRequest {
  title: string
  source: ContentRef
  session?: PreviewSessionContext
  fitMode?: PreviewFitMode
  /** The dialog's preview on a desktop: the page fills a phone's screen. */
  height: CSSProperties['height']
  testId: string
}

/**
 * Where a post's pictures and files open. On a phone a page over the whole window (`PhonePreview`): the title row
 * names the item and goes Back. Elsewhere a large dialog of the window. `page` says which, for a surface that shows
 * media inline only where the viewer is a dialog.
 */
export function useMediaViewer() {
  const dialog = useWindowDialog()
  const page = dialog.fullscreenAsPage && dialog.canPresent('fullscreen')
  const open = useCallback(({ title, source, session, fitMode, height, testId }: MediaViewerRequest) => page
    ? dialog.open({
      title,
      presentation: 'fullscreen',
      renderBody: ({ dismiss }) => (
        <PhonePreview title={title} source={source} session={session} uiMode="auto" fitMode={fitMode} autoFocus onClose={dismiss} data-testid={testId} />
      ),
    })
    : dialog.open({
      title,
      size: 'lg',
      renderBody: ({ dismiss }) => (
        <ContentPreview source={source} session={session} autoFocus titleInHost uiMode="auto" fitMode={fitMode} onRequestExit={dismiss}
          style={{ height }} data-testid={testId} />
      ),
    }), [dialog, page])
  return { open, page }
}
