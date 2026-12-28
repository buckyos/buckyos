/* ── Definition detail page ── */

import { useI18n } from '../../../i18n/provider'
import { useState } from 'react'
import { Archive, Lock } from 'lucide-react'
import { useWorkflowStore } from '../hooks/use-workflow-store'
import { useMobileHeader, useWindowMenu } from '../../../desktop/windows/MobileNavContext'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { GraphCanvas } from '../components/GraphCanvas'
import { NodeConfigPanel } from '../components/NodeConfigPanel'
import { AnalysisBar } from '../components/AnalysisBar'
import { RunsList } from '../components/RunsList'
import type { AnalysisIssue, WorkflowDefinition, WorkflowSelection } from '../types'

interface DetailPageProps {
  definitionId: string
  onSelect: (s: WorkflowSelection) => void
}

const EMPTY_ISSUES: Record<string, AnalysisIssue[]> = {}
// Cached per definition object so the graph canvas receives a stable map and
// only re-runs layout when the definition itself changes, not on every click.
const issuesCache = new WeakMap<WorkflowDefinition, Record<string, AnalysisIssue[]>>()

function issuesByNode(def: WorkflowDefinition): Record<string, AnalysisIssue[]> {
  const cached = issuesCache.get(def)
  if (cached) return cached
  const out: Record<string, AnalysisIssue[]> = {}
  for (const i of def.analysis.issues) {
    if (!i.nodeId) continue
    if (!out[i.nodeId]) out[i.nodeId] = []
    out[i.nodeId].push(i)
  }
  issuesCache.set(def, out)
  return out
}

export function DetailPage({ definitionId, onSelect }: DetailPageProps) {
  const { t } = useI18n()
  const store = useWorkflowStore()
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const def = store.getDefinition(definitionId)
  const isMobile = useFormFactor() === 'mobile'
  const canArchive = def !== undefined && !def.readOnly && def.status !== 'archived'
  const archive = () => {
    if (def) void store.archiveDefinition(def.id).then(setActionError)
  }
  // A phone shows the definition's name and state in the title row and its action in the window's menu.
  useMobileHeader(isMobile && def ? {
    title: def.name,
    subtitle: [t(`workflow.status.${def.status}`, def.status), `v${def.version}`, t(`workflow.source.${def.source}`, def.source)].join(' · '),
  } : null)
  useWindowMenu(isMobile && canArchive ? [{ id: 'archive', icon: 'archive', label: t('workflow.archive') }] : [], archive)

  if (!def) {
    return (
      <div className="flex h-full items-center justify-center text-xs" style={{ color: 'var(--cp-muted)' }}>
        {store.loading ? t('states.loading') : t('workflow.missingDefinition')}
      </div>
    )
  }

  const issuesMap = def ? issuesByNode(def) : EMPTY_ISSUES
  const selectedNode = def.graph.nodes.find((n) => n.id === selectedNodeId) ?? null
  const runs = store.listRunsForDefinition(def.id)

  return (
    <div className="flex h-full min-h-0 flex-col">
      {isMobile ? (def.description && (
        <div className="px-5 pt-3 text-xs" style={{ color: 'var(--cp-muted)' }}>{def.description}</div>
      )) : (
        <div className="flex items-center gap-3 px-5 py-3" style={{ borderBottom: '1px solid var(--cp-border)' }}>
          <div className="min-w-0 flex-1">
            <div className="text-[10px] uppercase tracking-wider" style={{ color: 'var(--cp-muted)' }}>
              {def.readOnly ? t('workflow.systemDefinition') : t('workflow.definition')}
            </div>
            <div className="mt-0.5 flex items-center gap-2 text-base font-semibold" style={{ color: 'var(--cp-text)' }}>
              <span className="truncate">{def.name}</span>
              <span
                className="rounded-full px-2 py-0.5 text-[10px] uppercase"
                style={{
                  background: 'var(--cp-surface-2)',
                  border: '1px solid var(--cp-border)',
                  color:
                    def.status === 'active'
                      ? 'var(--cp-success)'
                      : def.status === 'draft'
                        ? 'var(--cp-warning)'
                        : 'var(--cp-muted)',
                }}
              >
                {t(`workflow.status.${def.status}`, def.status)}
              </span>
              <span className="text-[11px]" style={{ color: 'var(--cp-muted)' }}>
                v{def.version} · {t(`workflow.source.${def.source}`, def.source)} · {t('workflow.revision')}{' '}
                <span className="font-mono" title={def.revision}>{def.revision.slice(0, 12)}</span>
              </span>
            </div>
            {def.description && (
              <div className="mt-0.5 truncate text-xs" style={{ color: 'var(--cp-muted)' }}>{def.description}</div>
            )}
          </div>

          <div className="flex items-center gap-1.5">
            <span
              className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-[10px] uppercase tracking-wider"
              style={{ background: 'var(--cp-surface-2)', color: 'var(--cp-muted)', border: '1px solid var(--cp-border)' }}
              title={def.readOnly ? t('workflow.systemReadOnly') : t('workflow.readOnlyHint')}
            >
              {def.readOnly && <Lock size={11} />} {t('workflow.readOnly')}
            </span>
            {canArchive && (
              <button
                type="button"
                onClick={archive}
                className="inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-[11px]"
                style={{ background: 'var(--cp-surface-2)', color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }}
              >
                <Archive size={12} /> {t('workflow.archive')}
              </button>
            )}
          </div>
        </div>
      )}

      {actionError && (
        <div className="px-5 pt-3 text-xs" style={{ color: 'var(--cp-danger)' }}>{actionError}</div>
      )}

      <div className="flex flex-1 min-h-0 flex-col">
        <div className="px-5 py-3">
          <AnalysisBar report={def.analysis} onLocateNode={(id) => setSelectedNodeId(id)} />
        </div>

        <div className="flex flex-1 min-h-0">
          <div className="flex-1 min-w-0">
            <GraphCanvas
              graph={def.graph}
              issuesByNode={issuesMap}
              selectedNodeId={selectedNodeId}
              onSelectNode={setSelectedNodeId}
            />
          </div>
          {selectedNode && (
            <NodeConfigPanel
              node={selectedNode}
              issues={issuesMap[selectedNode.id] ?? []}
              onClose={() => setSelectedNodeId(null)}
            />
          )}
        </div>

        <div className="px-5 py-3" style={{ borderTop: '1px solid var(--cp-border)' }}>
          <div className="mb-2 flex items-center gap-2 text-[10px] uppercase tracking-wider" style={{ color: 'var(--cp-muted)' }}>
            {t('workflow.runs')}
            <span
              className="ml-1 rounded px-1 text-[9px]"
              style={{ background: 'var(--cp-surface-2)', color: 'var(--cp-muted)', border: '1px solid var(--cp-border)' }}
            >
              {runs.length}
            </span>
            <span className="ml-2 normal-case" style={{ color: 'var(--cp-muted)' }}>
              {t('workflow.actionsHint')}
            </span>
            <button
              type="button"
              onClick={() => void store.refreshRuns()}
              className="ml-auto rounded px-1.5 py-0.5 text-[10px]"
              style={{ background: 'var(--cp-surface-2)', color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }}
            >
              {t('workflow.refresh')}
            </button>
          </div>
          <RunsList runs={runs} onOpen={(runId) => onSelect({ kind: 'run', runId })} />
        </div>
      </div>
    </div>
  )
}
