/* ── Workflow shell – responsive layout ── */

import { useCallback, useContext, useState } from 'react'
import { useMobileBackHandler, useMobileHeader } from '../../../desktop/windows/MobileNavContext'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { useAppPath } from '../../pathContext'
import { WorkflowStoreContext } from '../hooks/use-workflow-store'
import { appPath } from '../../standalone/address'
import { WorkflowSidebar } from './Sidebar'
import { ImportDialog } from './ImportDialog'
import { HomePage } from '../pages/HomePage'
import { DetailPage } from '../pages/DetailPage'
import { RunPage } from '../pages/RunPage'
import { AIPromptPage } from '../pages/AIPromptPage'
import type { WorkflowSelection } from '../types'

export function WorkflowShell({ initial = { kind: 'home' } }: { initial?: WorkflowSelection }) {
  const [selection, setSelection] = useState<WorkflowSelection>(initial)
  useAppPath(selection.kind === 'ai_prompt' ? appPath('prompt') : appPath('', { definition: selection.kind === 'definition' ? selection.definitionId : undefined, run: selection.kind === 'run' ? selection.runId : undefined }))
  const [importOpen, setImportOpen] = useState(false)
  const [drawerOpen, setDrawerOpen] = useState(false)
  const isMobile = useFormFactor() === 'mobile'

  const closeDrawer = useCallback(() => setDrawerOpen(false), [])

  // Back: the drawer first, then a run goes to its definition and any other page home.
  const store = useContext(WorkflowStoreContext)
  useMobileBackHandler(
    isMobile && drawerOpen
      ? closeDrawer
      : isMobile && selection.kind !== 'home'
        ? () => {
            const definitionId = selection.kind === 'run' ? store?.getRunDetail(selection.runId)?.definitionId : undefined
            setSelection(definitionId ? { kind: 'definition', definitionId } : { kind: 'home' })
          }
        : null,
  )

  // On a phone the title row's list button opens and closes the definitions drawer.
  useMobileHeader(isMobile ? { list: { active: drawerOpen } } : null, (event) => {
    if (event.kind === 'list') setDrawerOpen((open) => !open)
  })

  function navigate(s: WorkflowSelection) {
    setSelection(s)
    if (isMobile) setDrawerOpen(false)
  }

  function renderMain() {
    switch (selection.kind) {
      case 'home':
        return (
          <div className="px-5 py-5 max-w-5xl">
            <HomePage onSelect={navigate} onImport={() => setImportOpen(true)} />
          </div>
        )
      case 'ai_prompt':
        return (
          <div className="px-5 py-5 max-w-4xl">
            <AIPromptPage onImport={() => setImportOpen(true)} />
          </div>
        )
      case 'definition':
        return <DetailPage definitionId={selection.definitionId} onSelect={navigate} />
      case 'run':
        return <RunPage runId={selection.runId} onSelect={navigate} />
    }
  }

  return (
    // Positioned: a phone's drawer covers the App below the title row, whose list button stays in reach.
    <div className="relative flex h-full w-full flex-col" style={{ background: 'var(--cp-bg)' }}>
      <div className="flex flex-1 min-h-0">
        {!isMobile && (
          <WorkflowSidebar
            selection={selection}
            onSelect={navigate}
            onImport={() => setImportOpen(true)}
          />
        )}
        <main className="flex-1 min-w-0 overflow-hidden desktop-scrollbar">
          <div className="flex h-full min-h-0 flex-col overflow-y-auto">
            {renderMain()}
          </div>
        </main>
      </div>

      {isMobile && drawerOpen && (
        <div
          className="absolute inset-0 z-40 flex"
          style={{ background: 'rgba(0,0,0,0.4)' }}
          onClick={closeDrawer}
          data-testid="workflow-drawer"
        >
          <div
            className="h-full w-[300px] max-w-[85vw]"
            style={{ background: 'var(--cp-bg)' }}
            onClick={(e) => e.stopPropagation()}
          >
            {/* Closed by the title row's list button, Back or a tap beside it. */}
            <WorkflowSidebar
              selection={selection}
              onSelect={navigate}
              onImport={() => {
                setImportOpen(true)
                closeDrawer()
              }}
            />
          </div>
        </div>
      )}

      {importOpen && (
        <ImportDialog
          onClose={() => setImportOpen(false)}
          onShowAiPrompt={() => {
            setImportOpen(false)
            navigate({ kind: 'ai_prompt' })
          }}
          onImported={(definitionId) => {
            setImportOpen(false)
            navigate({ kind: 'definition', definitionId })
          }}
        />
      )}
    </div>
  )
}
