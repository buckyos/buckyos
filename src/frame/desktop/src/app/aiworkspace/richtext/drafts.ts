/* Recoverable drafts of rich text edits the backend refused or never got (design §3.3.7): kept in this browser,
 * viewable and exportable, never uploaded. One with an `update` is what a closed page left unsent: the document takes it
 * up by itself when it is opened again by the same person on the same history. */

import { Emitter } from '../state/emitter'

export interface RichTextDraft {
  draft_id: string
  /** Absent in drafts of versions before 0.7.2: shown, never taken up. */
  principal?: string
  workspace_id: string
  epoch?: string
  lineage_id?: string
  entity_id: string
  saved_at: string
  reason: string
  /** Editor document JSON at the moment of the refusal. */
  ast?: unknown
  /** Verbatim textarea input that had not reached durable storage. */
  markdown?: string
  /** What the backend did not have (a CRDT update, base64). */
  update?: string
}

export interface DraftScope { principal: string; workspace_id: string; entity_id?: string }

const KEY = 'aiworkspace.richtext-drafts'
const MAX_DRAFTS = 200
const emitter = new Emitter()
let version = 0

export const subscribeDrafts = emitter.subscribe
export const draftsVersion = (): number => version

function all(): RichTextDraft[] {
  try { return JSON.parse(window.localStorage.getItem(KEY) ?? '[]') as RichTextDraft[] } catch { return [] }
}

function write(drafts: RichTextDraft[]): boolean {
  try { window.localStorage.setItem(KEY, JSON.stringify(drafts)) } catch { return false }
  version += 1
  emitter.emit()
  return true
}

export function listDrafts({ principal, workspace_id, entity_id }: DraftScope): RichTextDraft[] {
  return all().filter((draft) => (draft.principal === undefined || draft.principal === principal) && draft.workspace_id === workspace_id && (!entity_id || draft.entity_id === entity_id))
}

/** A draft with the same id is replaced. Returns false when the browser refused to store it, or when there is no room
 * left but in place of somebody's other draft (the caller must then say so). */
export function saveDraft(draft: RichTextDraft): boolean {
  const others = all().filter((item) => item.draft_id !== draft.draft_id)
  if (others.length >= MAX_DRAFTS) return false
  return write([draft, ...others])
}

export function deleteDraft(draftId: string) {
  write(all().filter((draft) => draft.draft_id !== draftId))
}

export function astPlainText(node: unknown): string {
  if (!node || typeof node !== 'object') return ''
  const { text, content, type } = node as { text?: string; content?: unknown[]; type?: string }
  if (typeof text === 'string') return text
  const inner = (content ?? []).map(astPlainText).join('')
  return type === 'paragraph' || type === 'heading' ? `${inner}\n` : inner
}
