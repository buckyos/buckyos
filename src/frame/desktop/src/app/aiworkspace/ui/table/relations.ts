import { createValues } from '@controls/tabledefs'
import { insertRecordOp, recordRef, recordRefId, setValuesOps, todoAddOps } from 'buckyos'
import type { FieldDef, Json, Operation, TableSourceContent } from '../../api/types'
import type { WorkspaceSession } from '../../api/session'
import { aiwsT } from '../../i18n'
import { readTreeSnapshot } from './tree'

type Config = Record<string, Json>
export type TodoLink = { id: string; field: string; defaults?: Json }
export type OrderLink = { id: string; title?: string; paid?: string; currency?: string }

const object = (value?: Json) => value && typeof value === 'object' && !Array.isArray(value) ? value : undefined
const text = (value?: Json) => typeof value === 'string' && value || undefined
const id = (ref?: Json) => text(object(ref)?.entity_id)

export function relationsOf(config?: Config) {
  const tasks = object(config?.related_todos)
  const target = id(tasks?.source), field = text(tasks?.field)
  const files = object(config?.attachments)
  const orders = object(config?.order_source)
  const source = id(orders?.source)
  return {
    tasks: target && field ? { id: target, field, defaults: tasks?.defaults } : undefined,
    shared: id(files?.shared), restricted: id(files?.private),
    orders: source && orders ? { id: source, title: text(orders.title), paid: text(orders.paid), currency: text(orders.currency) } : undefined,
    notice: text(config?.tree_notice),
  }
}

export function taskDefaults(fields: readonly FieldDef[], config?: Json) {
  return createValues(fields, { create_defaults: config }, {}, f =>
    ['title', 'status', 'done_at', 'parent', 'order'].includes(f.field_id)) as Config
}

async function todoSource(session: WorkspaceSession, source: string, link: TodoLink) {
  const table = await session.read<TableSourceContent>(link.id)
  const field = table.content.fields.find(f => f.field_id === link.field)
  if (table.schema_id !== 'buckyos.todo@1' || !field || field.ref_purpose !== 'record' || field.ref_table !== source || field.required) {
    throw new Error(aiwsT('aiworkspace.table.ref.unavailable'))
  }
  return taskDefaults(table.content.fields, link.defaults)
}

export async function addTask(session: WorkspaceSession, source: string, record: string, link: TodoLink, title: string) {
  const defaults = await todoSource(session, source, link)
  const { rows } = await readTreeSnapshot(session, link.id)
  const { record_id, order } = todoAddOps(link.id, { title, status: 'todo' }, {
    items: rows.filter(row => !row.values.parent).map(row => ({ order: text(row.values.order) ?? null })),
  })
  return insertRecordOp(link.id, [{ record_id, values: { ...defaults, title, order, status: 'todo', [link.field]: recordRef(source, record) } }]) as Operation
}

export async function unlinkTasks(session: WorkspaceSession, source: string, records: Set<string>, link: TodoLink) {
  const defaults = await todoSource(session, source, link)
  const { rows, preconditions } = await readTreeSnapshot(session, link.id)
  const batches = new Map<string, unknown[]>()
  for (const row of rows) {
    const record = recordRefId(row.values[link.field], source)
    if (!record || !records.has(record)) continue
    const changes: Record<string, Json | undefined> = {}
    for (const [key, value] of Object.entries(defaults)) if (row.values[key] == null) changes[key] = value
    changes[link.field] = undefined
    for (const { op, values } of setValuesOps(link.id, row, changes) as Operation[]) {
      const cells = batches.get(op) ?? []
      cells.push(...values as unknown[])
      batches.set(op, cells)
    }
  }
  const operations = Array.from(batches, ([op, values]) => ({ op, source_id: link.id, values }))
  return { operations, preconditions }
}

export function online(session: WorkspaceSession) {
  return session.status().kind === 'live' ? (session.onlineSession ? session.onlineSession() : session) : null
}
