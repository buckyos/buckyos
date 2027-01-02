/* A to-do's details (控件机制 TODO G5; 待办与日历 TODO T1, T3, T4): the record form in the control's pop-over — the path
 * of its parents (a press goes there), title, status, who it is assigned to, due date (a relative one when the table
 * has a base date), priority, tags, its subtasks (add, complete, reorder, open) and its notes (the record's rich-text
 * body, created the first time it is written). Each field is saved when it is left, as its own undoable Commit guarded
 * by that cell's version. */

import { RecordNotes } from '../../notes/Targets'
import { useState } from 'react'
import { ArrowDown, ArrowUp, ChevronRight, Trash2 } from 'lucide-react'
import { recordRefId, setValuesOps, todoUpdateOps, treePath, type TodoItem } from 'buckyos'
import type { FieldDef, Json, Operation, OptionDef, QueryRow, TableBase } from '../../../api/types'
import { randomId } from '../../../api/ids'
import { useEntity, useStore } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { RichTextCell } from '../../blocks/editors'
import { Faces, PeoplePicker, type People } from '../../people'
import { RelDateEditor } from '../../RelDateEditor'
import { StatusIcon, type StatusScope } from '../../statusLook'
import { RecordRefDisplay, RecordRefInput } from '../../table/recordRefs'
import { recordSet } from '../data/records'
import { submitData } from '../data/write'
import type { Priority, TodoNode } from './model'

const PRIORITIES: (Priority | 'none')[] = ['none', 'low', 'normal', 'high', 'urgent']
const PRIORITY_LABEL: Record<Priority | 'none', string> = {
  none: 'aiworkspace.todo.priority.none', low: 'aiworkspace.todo.priority.low', normal: 'aiworkspace.todo.priority.normal',
  high: 'aiworkspace.todo.priority.high', urgent: 'aiworkspace.todo.priority.urgent',
}

/** The table's own text columns beside the standard ones: a person's are written here, a program's are read here once
 * they say something. What the list sets on every new item (`fixed`) is not repeated. */
function OwnTexts({ sourceId, record, fields, fixed, canWrite, noWrite }: { sourceId: string; record: QueryRow; fields: readonly FieldDef[]; fixed: readonly string[]; canWrite: boolean; noWrite: string }) {
  const store = useStore()
  const [draft, setDraft] = useState<{ field: string; text: string } | null>(null)
  const set = recordSet(store, sourceId)
  return <>{fields.filter(f => f.type === 'text' && !f.ref_purpose && !f.submitter && !['title', 'order'].includes(f.field_id) && !fixed.includes(f.field_id)).map(field => {
    const stored = typeof record.values[field.field_id] === 'string' ? record.values[field.field_id] as string : ''
    const program = field.maintained_by === 'program'
    if (program && !stored) return null
    const text = draft?.field === field.field_id ? draft.text : stored
    return <label key={field.field_id} className="aiws-ctl-form-col" data-testid={'aiws-todo-text-' + field.field_id}>
      <span className="aiws-ctl-form-label">{field.name}</span>
      {program ? <div className="aiws-todo-own-text">{stored}</div> : <textarea className="aiws-todo-own-text" rows={Math.min(8, Math.max(2, text.split('\n').length))} value={text} disabled={!canWrite} title={canWrite ? undefined : noWrite}
        onChange={(e) => setDraft({ field: field.field_id, text: e.currentTarget.value })}
        onBlur={() => {
          setDraft(null)
          if (!canWrite || !draft || draft.field !== field.field_id || draft.text === stored) return
          const changes = { [field.field_id]: draft.text || undefined }
          void submitData(store, set, { editId: `todo:${sourceId}:${record.record_id}:${field.field_id}`, label: field.name, operations: setValuesOps(sourceId, record, changes) as Operation[], overlay: { [record.record_id]: changes } })
        }} />}
    </label>
  })}</>
}

export function TodoDetail({ relations, onFollow, fixed, sourceId, item, options, lookOf, base, nodes, people, canWrite, noWrite, subtaskWhy, assignWhy, focusSubtask, onOpen, onToggle, onAddSubtask, onPasteSubtasks, onMoveSubtask, onAssign, onDelete }: {
  relations?: readonly FieldDef[]; onFollow?: (table: string, id: string) => void
  /** The fields the list sets on every new item. */
  fixed?: readonly string[]
  sourceId: string; item: TodoItem; options: readonly OptionDef[]; lookOf: (status: string) => StatusScope
  /** The table's base date as the reader has it (null: the table has none — the due date is a plain date). */
  base: TableBase | null
  /** Every to-do in tree order. */
  nodes: readonly TodoNode[]
  people: People
  canWrite: boolean; noWrite: string
  /** Why subtasks cannot be added / people cannot be assigned here (false: they can). */
  subtaskWhy: string | false; assignWhy: string | false
  /** Opened to add a subtask: the input takes the keyboard. */
  focusSubtask?: boolean
  // what the control does for the detail (it owns the tree, the table's upgrade and the people):
  /** Show another to-do's details here. */
  onOpen: (id: string) => void
  /** Complete an open subtask, reopen a closed one. */
  onToggle: (id: string) => void
  onAddSubtask: (title: string) => void
  /** Several pasted lines: an outline of subtasks. */
  onPasteSubtasks: (text: string) => void
  onMoveSubtask: (id: string, down: boolean) => void
  onAssign: (who: string[]) => void
  onDelete: () => void
}) {
  const { t } = useAiwsText()
  const store = useStore()
  // what is being typed; the stored value otherwise (it follows changes made elsewhere)
  const [titleDraft, setTitle] = useState<{ base: TodoItem; text: string } | null>(null)
  const [tagsDraft, setTags] = useState<string | null>(null)
  const [subtask, setSubtask] = useState('')
  const [linking, setLinking] = useState<string>()
  const [picking, setPicking] = useState(false)
  const title = titleDraft?.text ?? item.title
  const tags = tagsDraft ?? (Array.isArray(item.ext.tags) ? (item.ext.tags as string[]).join(', ') : '')
  const set = recordSet(store, sourceId)
  const record = set.snapshot().rows.find(row => row.record_id === item.record_id)
  const save = (label: string, changes: Parameters<typeof todoUpdateOps>[2], overlay: Record<string, Json | undefined>, from = item) => {
    const ops = todoUpdateOps(sourceId, from, changes) as Operation[]
    if (ops.length) void submitData(store, set, { editId: `todo:${sourceId}:${from.record_id}:detail`, label, operations: ops, overlay: { [from.record_id]: overlay } })
  }
  const bodyId = useBodyId(sourceId, item.record_id)
  const body = useEntity(bodyId ?? '')
  const addNotes = async () => {
    const id = randomId('rt')
    await store.submit({ editId: `todo:${sourceId}:${item.record_id}:body`, label: t('aiworkspace.todo.addNotes'), operations: [
      { op: 'entity.create', entity_id: id, type_id: 'buckyos.richtext', parent_id: sourceId, order_key: 'n', payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: randomId('b') } }] } } },
      { op: 'table.set_body', source_id: sourceId, record_id: item.record_id, body_ref: { entity_id: id }, expect: { rev: item.rev ?? 0 } },
    ] })
  }
  const priority = (typeof item.ext.priority === 'string' ? item.ext.priority : 'none') as Priority | 'none'
  const disabled = !canWrite
  const path = treePath(nodes, item.record_id)
  const children = nodes.filter((n) => n.parent?.record_id === item.record_id)
  const saveDue = (due: string | null) => { if (due !== item.due) save(t('aiworkspace.todo.field.due'), { due }, { due: due ?? undefined }) }
  const nameOf = (row: TodoItem) => row.title || t('aiworkspace.todo.untitled')
  return (
    <div className="aiws-ctl-form" data-testid={`aiws-todo-form-${item.record_id}`}>
      {path.length > 0 && (
        <nav className="aiws-todo-path" aria-label={t('aiworkspace.todo.parent')} data-testid="aiws-todo-path">
          {path.map((p) => (
            <button key={p.record_id} type="button" title={t('aiworkspace.todo.openItem', { title: nameOf(p) })} data-record={p.record_id} onClick={() => onOpen(p.record_id)}>
              <span>{nameOf(p)}</span><ChevronRight size={12} aria-hidden="true" />
            </button>
          ))}
        </nav>
      )}
      <input className="aiws-ctl-form-title" value={title} disabled={disabled} title={disabled ? noWrite : undefined} aria-label={t('aiworkspace.todo.field.title')}
        onFocus={() => setTitle({ base: item, text: item.title })}
        onChange={(e) => setTitle({ base: titleDraft?.base ?? item, text: e.currentTarget.value })}
        onBlur={() => {
          const next = titleDraft?.text.trim()
          if (canWrite && titleDraft && next && next !== titleDraft.base.title.trim()) {
            save(t('aiworkspace.todo.renameOne'), { title: next }, { title: next }, titleDraft.base)
          }
          setTitle(null)
        }}
        onKeyDown={(e) => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) e.currentTarget.blur() }} />
      <label className="aiws-ctl-form-row">
        <span>{t('aiworkspace.todo.field.status')}</span>
        <span className="aiws-ctl-form-pair">
          <StatusIcon scope={lookOf(item.status)} size={16} />
          <select value={item.status} disabled={disabled} data-testid="aiws-todo-status" onChange={(e) => save(t('aiworkspace.todo.field.status'), { status: e.target.value }, { status: e.target.value })}>
            {options.map((o) => <option key={o.option_id} value={o.option_id}>{o.label}</option>)}
          </select>
        </span>
      </label>
      <div className="aiws-ctl-form-row">
        <span>{t('aiworkspace.todo.field.assignee')}</span>
        <button type="button" className="aiws-todo-who" disabled={Boolean(assignWhy)} title={assignWhy || undefined} aria-expanded={picking} data-testid="aiws-todo-who" onClick={() => setPicking(!picking)}>
          {item.assignee.length ? <Faces ids={item.assignee} people={people} size={22} names /> : <span className="aiws-muted">{t('aiworkspace.todo.unassigned')}</span>}
        </button>
      </div>
      {assignWhy && canWrite && <div className="aiws-dc-note">{assignWhy}</div>}
      {picking && !assignWhy && <PeoplePicker value={item.assignee} multiple people={people} onChange={onAssign} />}
      {record && relations?.map(field => {
        const value = record.values[field.field_id]
        const id = recordRefId(value, field.ref_table)
        const change = (next: Json | undefined) => {
          setLinking(undefined)
          if (!canWrite || recordRefId(next, field.ref_table) === id) return
          const changes = { [field.field_id]: next }
          void submitData(store, set, {
            editId: `todo:${sourceId}:${record.record_id}:${field.field_id}`, label: field.name,
            operations: setValuesOps(sourceId, record, changes) as Operation[], overlay: { [record.record_id]: changes },
          })
        }
        return <div key={field.field_id} className="aiws-ctl-form-col">
          <div className="aiws-ctl-form-row">
            <span>{field.name}</span>
            {id && <button type="button" className="aiws-link" onClick={() => onFollow?.(field.ref_table!, id)}>
              <RecordRefDisplay field={field} value={value} variant="name" />
            </button>}
            {canWrite && <button type="button" className="aiws-link" data-testid={'aiws-todo-reference-' + field.field_id}
              onClick={() => setLinking(linking === field.field_id ? undefined : field.field_id)}>{t('aiworkspace.common.edit')}</button>}
          </div>
          {canWrite && linking === field.field_id && <RecordRefInput field={field} value={value} onChange={change} onCancel={() => setLinking(undefined)} />}
        </div>
      })}
      {base ? (
        <div className="aiws-ctl-form-col" data-testid="aiws-todo-due">
          <span className="aiws-ctl-form-label">{t('aiworkspace.todo.field.due')}</span>
          <RelDateEditor key={item.due ?? ''} type="date" value={item.due} base={base} sourceId={sourceId} ariaLabel={t('aiworkspace.todo.field.due')} disabled={disabled} onCommit={saveDue} />
        </div>
      ) : (
        <label className="aiws-ctl-form-row">
          <span>{t('aiworkspace.todo.field.due')}</span>
          <span className="aiws-ctl-form-pair">
            <input type="date" value={item.due ?? ''} disabled={disabled} onChange={(e) => saveDue(e.target.value || null)} />
            {item.due && !disabled && <button type="button" className="aiws-link" onClick={() => saveDue(null)}>{t('aiworkspace.todo.clear')}</button>}
          </span>
        </label>
      )}
      <div className="aiws-ctl-form-row">
        <span>{t('aiworkspace.todo.field.priority')}</span>
        <span className="aiws-dc-seg is-small" role="radiogroup" aria-label={t('aiworkspace.todo.field.priority')}>
          {PRIORITIES.map((p) => (
            <button key={p} type="button" role="radio" aria-checked={priority === p} className={priority === p ? 'is-on' : undefined} disabled={disabled}
              onClick={() => save(t('aiworkspace.todo.field.priority'), { ext_merge: { priority: p === 'none' ? null : p } }, { ext: { ...item.ext, ...(p === 'none' ? {} : { priority: p }) } })}>
              {t(PRIORITY_LABEL[p])}
            </button>
          ))}
        </span>
      </div>
      <label className="aiws-ctl-form-row">
        <span>{t('aiworkspace.todo.field.tags')}</span>
        <input value={tags} disabled={disabled} placeholder={t('aiworkspace.todo.tagsHint')} onChange={(e) => setTags(e.target.value)}
          onBlur={() => {
            const list = [...new Set(tags.split(/[,，]/).map((x) => x.trim()).filter(Boolean))].slice(0, 32)
            const before = Array.isArray(item.ext.tags) ? (item.ext.tags as string[]) : []
            if (JSON.stringify(list) !== JSON.stringify(before)) save(t('aiworkspace.todo.field.tags'), { ext_merge: { tags: list.length ? list : null } }, {})
            setTags(null)
          }} />
      </label>
      <div className="aiws-ctl-form-col">
        <span className="aiws-ctl-form-label">{t('aiworkspace.todo.subtasks')}</span>
        {children.length > 0 && (
          <ul className="aiws-todo-subs" data-testid="aiws-todo-subs">
            {children.map((n, i) => {
              const sub = n.row
              const look = lookOf(sub.status)
              return (
                <li key={sub.record_id} data-record={sub.record_id}>
                  <button type="button" className="aiws-todo-sub-check" disabled={disabled} aria-label={sub.closed ? t('aiworkspace.todo.reopen') : t('aiworkspace.todo.complete')} title={sub.closed ? t('aiworkspace.todo.reopen') : t('aiworkspace.todo.complete')}
                    onClick={() => onToggle(sub.record_id)}><StatusIcon scope={look} size={16} /></button>
                  <button type="button" className={`aiws-todo-sub-title is-${look.title_style}`} title={t('aiworkspace.todo.openItem', { title: nameOf(sub) })} onClick={() => onOpen(sub.record_id)}>{nameOf(sub)}</button>
                  <button type="button" className="aiws-status-tool" disabled={disabled || i === 0} aria-label={t('aiworkspace.todo.moveUp')} title={t('aiworkspace.todo.moveUp')} onClick={() => onMoveSubtask(sub.record_id, false)}><ArrowUp size={14} aria-hidden="true" /></button>
                  <button type="button" className="aiws-status-tool" disabled={disabled || i === children.length - 1} aria-label={t('aiworkspace.todo.moveDown')} title={t('aiworkspace.todo.moveDown')} onClick={() => onMoveSubtask(sub.record_id, true)}><ArrowDown size={14} aria-hidden="true" /></button>
                </li>
              )
            })}
          </ul>
        )}
        <input className="aiws-todo-sub-add" value={subtask} disabled={Boolean(subtaskWhy)} autoFocus={focusSubtask && !subtaskWhy} placeholder={subtaskWhy || t('aiworkspace.todo.subtask.placeholder')} title={subtaskWhy || undefined}
          aria-label={t('aiworkspace.todo.subtask.add')} data-testid="aiws-todo-sub-add"
          onChange={(e) => setSubtask(e.target.value)}
          onPaste={(e) => {
            const text = e.clipboardData.getData('text/plain')
            if (!/\n/.test(text.trim())) return
            e.preventDefault()
            onPasteSubtasks(text)
          }}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || e.nativeEvent.isComposing || !subtask.trim()) return
            onAddSubtask(subtask.trim())
            setSubtask('')
          }} />
      </div>
      {record && <OwnTexts sourceId={sourceId} record={record} fields={set.snapshot().fields} fixed={fixed ?? []} canWrite={canWrite} noWrite={noWrite} />}
      <div className="aiws-ctl-form-notes">
        <span className="aiws-ctl-form-label">{t('aiworkspace.todo.field.notes')}</span>
        {bodyId ? <div className="aiws-ctl-form-body"><RichTextCell entity={body} entityId={bodyId} renderEmbed={() => null} /></div>
          : <button type="button" className="aiws-dc-ghostbtn" disabled={disabled} title={disabled ? noWrite : undefined} onClick={() => void addNotes()}>{t('aiworkspace.todo.addNotes')}</button>}
      </div>
      <RecordNotes table={sourceId} record={item.record_id} />
      {item.done_at && <div className="aiws-dc-note">{t('aiworkspace.todo.doneAt', { at: new Date(item.done_at).toLocaleString() })}</div>}
      <div className="aiws-ctl-form-actions">
        <button type="button" className="aiws-danger-link" disabled={disabled} title={disabled ? noWrite : undefined} onClick={onDelete}><Trash2 size={14} aria-hidden="true" /> {t('aiworkspace.common.delete')}</button>
      </div>
    </div>
  )
}

/** The record's body (rich text), read from the records the control already follows. */
function useBodyId(sourceId: string, recordId: string): string | null {
  const store = useStore()
  const set = recordSet(store, sourceId)
  const row = set.snapshot().rows.find((r) => r.record_id === recordId)
  return row?.body_ref?.entity_id ?? null
}
