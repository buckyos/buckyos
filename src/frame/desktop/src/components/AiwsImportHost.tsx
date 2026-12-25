/* Where the handover panel of "Import to AI Workspace…" shows (components/aiwsImport.ts): over the whole page, beside
 * the system's "Open with…" (DesktopRoute, the standalone page). The panel is AI Workspace's and loads when asked. */
import { Dialog } from '@mui/material'
import { Suspense, useSyncExternalStore } from 'react'
import { aiwsImportRequest, closeAiwsImport, subscribeAiwsImport } from './aiwsImport'
import { LoadBoundary } from './LoadBoundary'
import { renewableLazy } from './renewableLazy'

const SourceHandover = renewableLazy(() => import('../app/aiworkspace/ui/handover/SourceHandover'))

export function AiwsImportHost() {
  const request = useSyncExternalStore(subscribeAiwsImport, aiwsImportRequest, aiwsImportRequest)
  if (!request) return null
  const close = () => closeAiwsImport(request.id)
  return (
    <LoadBoundary key={request.id} renew={SourceHandover.renew} onClose={close} frame={(failure) => <Dialog open onClose={close} maxWidth="xs" fullWidth>{failure}</Dialog>}>
      <Suspense fallback={null}>
        <SourceHandover request={request} onClose={close} />
      </Suspense>
    </LoadBoundary>
  )
}
