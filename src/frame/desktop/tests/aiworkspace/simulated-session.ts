/* A shared rich text over a session whose answers the test gives, for the orders of events a real backend does not
 * produce on demand. Loaded into the page from the dev server (`richtext-session.spec.ts`). */

import { LoroDoc, VersionVector } from 'loro-crdt'
import { Node as PMNode } from 'prosemirror-model'
import { loadCore, richTextSchemaDef } from '../../src/app/aiworkspace/api/wasm'
import type { CollabState, CommitEvent, CommitOutcome, Json, Operation } from '../../src/app/aiworkspace/api/types'
import type { SubmissionEvent } from '../../src/app/aiworkspace/api/session'
import type { PendingRow } from '../../src/app/aiworkspace/offline/protocol'
import { base64ToBytes, bytesToBase64 } from '../../src/app/aiworkspace/api/ids'
import { RichTextCollab } from '../../src/app/aiworkspace/richtext/collab'
import { astPlainText, listDrafts } from '../../src/app/aiworkspace/richtext/drafts'
import { loadLoro } from '../../src/app/aiworkspace/richtext/loro'
import { buildRichTextSchema, loroTextStyles } from '../../src/app/aiworkspace/richtext/schema'
import { docOf, writeDoc } from '../../src/app/aiworkspace/richtext/sync'
import { EditStore } from '../../src/app/aiworkspace/state/edits'
import type { WorkspaceStore } from '../../src/app/aiworkspace/state/store'
import { UndoCoordinator } from '../../src/app/aiworkspace/state/undo'

type Answer = Partial<CommitOutcome> & { status: string }
interface Sent { key: string; operations: Operation[]; answer: (outcome: Answer) => void }

export async function simulate(replica: boolean, paragraphs: Record<string, string>) {
  await loadLoro()
  const core = await loadCore()
  const schemaDef = richTextSchemaDef(core)
  const pmSchema = buildRichTextSchema(schemaDef)
  const workspaceId = `sim-${Math.random().toString(36).slice(2)}`
  const node = (block_id: string, text: string) => ({ type: 'paragraph', attrs: { block_id }, content: text ? [{ type: 'text', text }] : [] })
  const server = new LoroDoc()
  server.configTextStyle(loroTextStyles(schemaDef))
  writeDoc(server, PMNode.fromJSON(pmSchema, { type: 'doc', content: Object.entries(paragraphs).map(([id, text]) => node(id, text)) }))
  server.commit()

  const changes = new Set<(event: CommitEvent) => void>()
  const submissions = new Set<(event: SubmissionEvent) => void>()
  const rows: PendingRow[] = []
  const sent: Sent[] = []
  const notices: string[] = []
  const unsaved = new Map<string, unknown>()
  const edits = new EditStore()
  let held = false
  let count = 0
  /** Reads of the state that wait until the test lets them through. */
  const reads: { pass: () => void; fail: (error: Error) => void }[] = []
  let holdReads = false

  const state = (): CollabState => ({ entity_id: 'text', lineage_id: 'l-1', engine: 'loro', engine_version: '', encoding: 'pm-loro-1', snapshot: bytesToBase64(server.export({ mode: 'snapshot' })), seq: count, content_rev: count,
    ...(replica && { pending_updates: rows.filter((row) => row.state !== 'conflict' && row.state !== 'rejected').flatMap((row) => row.request.operations.map((op) => op.update as string)) }) })
  const session = {
    workspaceId, principal: 'alice', status: () => ({ kind: 'live' }), info: () => ({ epoch: 'e-1' }),
    subscribeChanges: (listener: (event: CommitEvent) => void) => { changes.add(listener); return () => changes.delete(listener) },
    getCollabState: () => (holdReads ? new Promise<CollabState>((resolve, fail) => { reads.push({ pass: () => resolve(state()), fail }) }) : Promise.resolve(state())),
    commit: (operations: Operation[], options?: { meta?: PendingRow['meta'] }) => new Promise<CommitOutcome>((resolve) => {
      const key = `k-${++count}`
      sent.push({ key, operations, answer: (outcome) => {
        if (outcome.status === 'saved_locally') rows.push({ idempotency_key: key, state: 'queued', request: { operations }, meta: options?.meta ?? null, result: null } as unknown as PendingRow)
        resolve({ ...outcome, idempotency_key: key } as CommitOutcome)
      } })
    }),
    offline: replica ? {
      pending: () => rows,
      subscribeSubmissions: (listener: (event: SubmissionEvent) => void) => { submissions.add(listener); return () => submissions.delete(listener) },
      discardPending: (key: string) => { const at = rows.findIndex((row) => row.idempotency_key === key); if (at >= 0) rows.splice(at, 1); return Promise.resolve(null) },
      saveDraft: () => Promise.resolve(),
    } : null,
  }
  const store = {
    session, core, schemaDef, pmSchema, edits, undo: new UndoCoordinator(session as never), outline: { get: () => undefined },
    locks: { isHeld: () => held, noteLost: () => undefined },
    noteUnsaved: (id: string, content: unknown) => { if (content) unsaved.set(id, content); else unsaved.delete(id) },
    showSaved: (id: string, label: string) => edits.set({ id, label, state: replica ? 'saved' : 'committed' } as never),
    notify: (_kind: string, text: string) => { notices.push(text) },
    beforeClose: () => () => undefined,
  } as unknown as WorkspaceStore

  const collab = await RichTextCollab.acquire(store, 'text')
  const view = { capture: () => undefined, refresh: () => undefined }
  const tell = (event: Partial<CommitEvent>) => { for (const listener of changes) listener({ seq: ++count, ...event } as CommitEvent) }
  /** The backend takes these operations and every window hears of it. */
  const take = (operations: Operation[]) => {
    for (const op of operations) if (typeof op.update === 'string') server.import(base64ToBytes(op.update))
    tell({ ops: operations as never })
  }
  const text = (doc: LoroDoc) => (docOf(pmSchema, doc).toJSON() as { content: { attrs: { block_id: string } }[] }).content.map((block) => `${block.attrs.block_id}:${astPlainText(block).trimEnd()}`)

  return {
    sent: () => sent.length,
    /** Answers the oldest unanswered commit. `accepted` also applies it. */
    answer(outcome: Answer, quiet = false) {
      const next = sent.shift()
      if (!next) throw new Error('nothing was sent')
      if (outcome.status === 'accepted') { for (const op of next.operations) server.import(base64ToBytes(op.update as string)); if (!quiet) tell({ ops: next.operations as never }) }
      next.answer(outcome)
      return next.key
    },
    /** Loses the answer of a commit the backend took. */
    lose() { const next = sent.shift(); if (!next) throw new Error('nothing was sent'); take(next.operations); next.answer({ status: 'unknown', detail: 'connection reset' } as Answer) },
    /** The outcome of a submission that was saved on this device before. */
    decide(key: string, outcome: { status: 'accepted' | 'conflict' | 'rejected'; code?: string }) {
      const at = rows.findIndex((row) => row.idempotency_key === key)
      const row = rows[at]
      if (outcome.status === 'accepted') { rows.splice(at, 1); take(row.request.operations) } else Object.assign(row, { state: outcome.status, result: outcome })
      const event = { key, state: outcome.status, result: outcome as Json, meta: row.meta, request: row.request } as unknown as SubmissionEvent
      for (const listener of submissions) listener(event)
    },
    /** Somebody else replaces a paragraph as a whole: its old container is gone. */
    replace(blockId: string, words: string) {
      const from = server.oplogVersion()
      const json = docOf(pmSchema, server).toJSON() as { content: { attrs: { block_id: string } }[] }
      const put = (content: unknown[]) => writeDoc(server, PMNode.fromJSON(pmSchema, { type: 'doc', content }))
      put(json.content.filter((item) => item.attrs.block_id !== blockId))
      put(json.content.map((item) => (item.attrs.block_id === blockId ? node(blockId, words) : item)))
      server.commit()
      tell({ ops: [{ op: 'richtext.replace_block', entity_id: 'text', server_update: bytesToBase64(server.export({ mode: 'update', from: new VersionVector(from.toJSON()) })) }] as never })
    },
    hold() { holdReads = true },
    waiting: () => reads.length,
    pass() { holdReads = false; reads.splice(0).forEach((read) => read.pass()) },
    fail(message: string) { reads.splice(0).forEach((read) => read.fail(new Error(message))) },
    write(blockId: string, words: string) {
      const json = collab.json() as unknown as { type: string; content: { attrs: { block_id: string }; content?: { type: string; text?: string }[] }[] }
      const block = json.content.find((item) => item.attrs.block_id === blockId)
      if (!block) throw new Error(`no ${blockId}`)
      block.content = [{ type: 'text', text: astPlainText({ content: block.content ?? [] }) + words }]
      collab.edit(view, () => writeDoc(collab.working, PMNode.fromJSON(pmSchema, json)), false)
    },
    lock(on: boolean) { held = on; if (on) collab.resume() },
    text: () => text(collab.working),
    saved: () => text(server),
    phase: () => collab.phase,
    edit: () => { const entry = edits.get('rt:text'); return entry ? { state: entry.state, code: entry.code, storageFailed: entry.storageFailed } : null },
    unsaved: () => unsaved.size,
    rows: () => rows.map((row) => `${row.idempotency_key}:${row.state}`),
    drafts: () => listDrafts(collab.scope()).map((draft) => astPlainText(draft.ast).trim()),
    notices: () => notices,
  }
}

declare global { interface Window { __simulate?: typeof simulate; __sim?: Awaited<ReturnType<typeof simulate>> } }
window.__simulate = simulate
