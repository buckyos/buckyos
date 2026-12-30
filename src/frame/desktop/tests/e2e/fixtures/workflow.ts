import type { Page } from '@playwright/test'

/** The prototype has no workflow service: the store is given one definition with one running run. */
export async function seedWorkflow(page: Page) {
  await page.evaluate(async () => {
    const modulePath = '/src/app/workflow/api/store.ts'
    const { WorkflowStore } = await import(/* @vite-ignore */ modulePath)
    const owner = { userId: 'alice', appId: 'workflow' }
    const revision = 'rev-0123456789abcdef'
    const task = (id: string, name: string) => ({
      kind: 'task', id, name, stepType: 'autonomous', outputMode: 'single', idempotent: true, skippable: false, inputBindings: [],
    })
    const definition = {
      id: 'photo_pipeline', schemaVersion: '0.2.0', name: 'Photo pipeline', description: 'Imports new photos and tags them.',
      version: 3, revision, source: 'user_imported', readOnly: false, status: 'active', owner,
      analysis: { issues: [], errorCount: 0, warnCount: 0, infoCount: 0 },
      graph: {
        definitionId: 'photo_pipeline', definitionVersion: 3, schemaVersion: '0.2.0',
        nodes: [task('scan', 'Scan'), task('tag', 'Tag')], edges: [{ id: 'scan-tag', source: 'scan', target: 'tag' }],
      },
      resolvedFunctions: {}, createdAt: '2026-05-01T10:00:00Z', updatedAt: '2026-05-02T10:00:00Z',
    }
    const run = {
      runId: 'run-001', definitionId: 'photo_pipeline', definitionName: 'Photo pipeline', revision, status: 'running',
      requestedBy: 'alice', owner, startedAt: '2026-05-02T10:00:00Z', updatedAt: '2026-05-02T10:01:00Z', progress: 50,
    }
    const detail = {
      runId: 'run-001', definitionId: 'photo_pipeline', definitionName: 'Photo pipeline', revision, status: 'running', terminal: false,
      requestedBy: 'alice', executor: 'workflow', owner, humanWaitingNodes: [], output: {}, executionEpoch: 1,
      createdAt: '2026-05-02T10:00:00Z', updatedAt: '2026-05-02T10:01:00Z', seq: 1,
      steps: [
        { nodeId: 'scan', name: 'Scan', state: 'completed', attempt: 1, pendingExecutionIds: [] },
        { nodeId: 'tag', name: 'Tag', state: 'running', attempt: 1, pendingExecutionIds: [] },
      ],
    }
    type Seeded = { definitions: unknown[]; runs: unknown[]; runDetails: Map<string, unknown>; loading: boolean; error: string | null; emitChange: () => void }
    WorkflowStore.prototype.load = async function (this: Seeded) {
      this.definitions = [definition]
      this.runs = [run]
      this.loading = false
      this.error = null
      this.emitChange()
    }
    WorkflowStore.prototype.loadRunDetail = async function (this: Seeded, runId: string) {
      this.runDetails.set(runId, detail)
      this.emitChange()
      return detail
    }
  })
}
