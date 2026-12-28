/* eslint-disable react-refresh/only-export-components -- the details with their time text */
/* An event's details (控件机制 TODO §0.1, G5, G15): when it is, how it repeats (and which occurrences were changed or
 * excluded), where, the reminders, and — for a series an Agent keeps — how far its schedule reaches and when it last
 * succeeded (D4 §5.4: read from AIWS, the execution records stay in the task center, which is linked). The notes are the
 * record's rich-text body. Actions: edit, delete, skip this time, duplicate.
 *
 * One written relative to its table's base date (待办与日历 TODO R4) reads `D-3 · Sat, Mar 21`; while the base date is
 * not set, `D-3` with what it means, and the date can be set from here. A to-do shows its status, the list it is in, a
 * subtask's parent and who it is assigned to; its due date changes by dragging it to another day. */

import { RecordNotes } from '../../notes/Targets'
import { useMemo } from 'react'
import { Bell, CalendarClock, Copy, Link2, MapPin, MessageSquarePlus, Pencil, Repeat, SkipForward, Trash2, TriangleAlert, Wrench } from 'lucide-react'
import { describeRRule, parseRRule, relativeText, type RelBase } from 'buckyos'
import { randomId } from '../../../api/ids'
import { sdkLocale } from '../../../i18n'
import { useEntity, useStore } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { RichTextCell } from '../../blocks/editors'
import { Faces, usePeople } from '../../people'
import { baseName, relativeMeaning } from '../../reldates'
import { StatusIcon } from '../../statusLook'
import { locale, reminderLabel } from './EventForm'
import { pendingWhen, type Placed } from './model'

/** When an item is, for this reader; one that waits for its base date: as written. */
export function whenText(p: Placed): string {
  if (p.pending) return pendingWhen(p)
  const loc = locale()
  const day = new Intl.DateTimeFormat(loc, { month: 'short', day: 'numeric', weekday: 'short' })
  const time = new Intl.DateTimeFormat(loc, { hour: '2-digit', minute: '2-digit' })
  const o = p.occ
  if (o.allDay) {
    const s = new Date(`${o.startDate}T00:00:00`), e = new Date(`${o.endDate}T00:00:00`)
    return o.startDate === o.endDate ? day.format(s) : `${day.format(s)} – ${day.format(e)}`
  }
  const s = new Date(o.startMs!), e = new Date(o.endMs!)
  return p.startDay === p.endDay ? `${day.format(s)} ${time.format(s)} – ${time.format(e)}` : `${day.format(s)} ${time.format(s)} – ${day.format(e)} ${time.format(e)}`
}

export function EventDetail({ p, sourceId, canWrite, noWrite, base, onSetBase, onEdit, onDelete, onSkip, onDuplicate, onCopyLink, onAnnotate }: {
  p: Placed; sourceId: string; canWrite: boolean; noWrite: string
  /** The base date of the item's table as this reader has it; `onSetBase`: set it (an item that waits for it). */
  base: RelBase | null; onSetBase: (() => void) | null
  onEdit: () => void; onDelete: () => void; onSkip: (() => void) | null; onDuplicate: () => void; onCopyLink: () => void; onAnnotate: (() => void) | null
}) {
  const { intl, t, dateTime, list } = useAiwsText()
  const store = useStore()
  const people = usePeople()
  const o = p.occ
  // as written relative to the base date (`D-3`, `D0 09:15 – D0 10:15`), when it is
  const written = p.todo ? (p.rel || p.pending ? relativeText(p.todo.due) : null) : o.relStart ? pendingWhen(p) : null
  const when = written && !p.pending ? `${written} · ${whenText(p)}` : whenText(p)
  const waits = p.pending ? (
    <div className="aiws-dc-note" data-testid="aiws-cal-detail-waits">
      {relativeMeaning(p.todo || o.allDay ? 'date' : 'datetime', p.todo ? p.todo.due : o.relStart!, base)}
      {onSetBase && <> <button type="button" className="aiws-link" data-testid="aiws-cal-detail-setbase" onClick={onSetBase}>{t('aiworkspace.reldate.setBase', { name: baseName(base) })}</button></>}
    </div>
  ) : null
  const master = o.master ?? o.row
  const ext = (master.values.ext && typeof master.values.ext === 'object' ? master.values.ext : {}) as Record<string, unknown>
  const own = o.ext as Record<string, unknown>
  const rule = useMemo(() => { try { return typeof ext.rrule === 'string' ? describeRRule(parseRRule(ext.rrule), sdkLocale(intl)) : null } catch { return null } }, [ext.rrule, intl])
  const exdates = Array.isArray(ext.exdate) ? ext.exdate.length : 0
  const location = typeof own.location === 'string' ? own.location : null
  const reminders = Array.isArray(own.reminders) ? own.reminders.map((r) => Number((r as { before_min?: unknown })?.before_min)).filter((n) => Number.isFinite(n)) : []
  const maintenance = (ext.maintenance && typeof ext.maintenance === 'object' ? ext.maintenance : null) as Record<string, unknown> | null
  const covered = (typeof ext.covered_until === 'string' ? ext.covered_until : null) ?? (typeof maintenance?.covered_until === 'string' ? maintenance.covered_until : null)
  const bodyId = o.row.body_ref?.entity_id ?? null
  const body = useEntity(bodyId ?? '')
  const addNotes = () => {
    const id = randomId('rt')
    void store.submit({ editId: `cal:${sourceId}:${o.row.record_id}:body`, label: t('aiworkspace.calendar.addNotes'), operations: [
      { op: 'entity.create', entity_id: id, type_id: 'buckyos.richtext', parent_id: sourceId, order_key: 'n', payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: randomId('b') } }] } } },
      { op: 'table.set_body', source_id: sourceId, record_id: o.row.record_id, body_ref: { entity_id: id }, expect: { rev: o.row.rev ?? 0 } },
    ] })
  }
  const disabled = canWrite ? undefined : noWrite
  if (p.todo) {
    const todo = p.todo
    return (
      <div className="aiws-cal-detail" data-testid="aiws-cal-detail" data-status={todo.status}>
        <div className="aiws-cal-detail-title">
          <StatusIcon scope={todo.look} size={18} />
          <span className={todo.look.title_strike ? 'is-struck' : todo.look.title_color !== 'text' ? 'is-quiet' : undefined}>{o.title || t('aiworkspace.calendar.untitled')}</span>
        </div>
        {todo.parentTitle && <div className="aiws-dc-note" data-testid="aiws-cal-detail-parent">{t('aiworkspace.calendar.subtaskOf', { title: todo.parentTitle })}</div>}
        <div className="aiws-cal-detail-row" data-testid="aiws-cal-detail-when"><CalendarClock size={14} aria-hidden="true" />{t('aiworkspace.calendar.todoDue', { date: when })}</div>
        {waits}
        <div className="aiws-cal-detail-row"><span className="aiws-cal-dot" style={{ background: p.color, marginTop: 4 }} />{list([store.outline.get(sourceId)?.name, todo.statusLabel].filter((x): x is string => Boolean(x)))}</div>
        {todo.assignee.length > 0 && (
          <div className="aiws-cal-detail-row" data-testid="aiws-cal-detail-assignee"><Faces ids={todo.assignee} people={people} max={6} size={18} /><span>{list(todo.assignee.map((id) => people.nameOf(id)))}</span></div>
        )}
        {(!canWrite || !p.pending) && <div className="aiws-dc-note" data-testid="aiws-cal-detail-note">{canWrite ? t('aiworkspace.calendar.todoDragHint') : noWrite}</div>}
      </div>
    )
  }
  return (
    <div className="aiws-cal-detail" data-testid="aiws-cal-detail">
      <RecordNotes table={sourceId} record={o.row.record_id} />
      <div className="aiws-cal-detail-title"><span className="aiws-cal-dot" style={{ background: p.color }} />{o.title || t('aiworkspace.calendar.untitled')}</div>
      <div className="aiws-cal-detail-row" data-testid="aiws-cal-detail-when"><CalendarClock size={14} aria-hidden="true" />{when}</div>
      {waits}
      {(rule || typeof ext.rule_text === 'string') && (
        <div className="aiws-cal-detail-row" data-testid="aiws-cal-detail-rule"><Repeat size={14} aria-hidden="true" />
          <span>{rule ?? String(ext.rule_text)}{exdates ? t('aiworkspace.calendar.exceptions', { n: exdates }) : ''}{o.override ? t('aiworkspace.calendar.changedOnce') : ''}</span>
        </div>
      )}
      {o.agentWritten && <div className="aiws-cal-detail-row"><Wrench size={14} aria-hidden="true" />{t('aiworkspace.calendar.agentWritten')}</div>}
      {location && <div className="aiws-cal-detail-row"><MapPin size={14} aria-hidden="true" />{location}</div>}
      {reminders.length > 0 && <div className="aiws-cal-detail-row"><Bell size={14} aria-hidden="true" />{list(reminders.map(reminderLabel))}</div>}
      {(covered || maintenance) && (
        <div className="aiws-cal-maint" data-testid="aiws-cal-maintenance">
          {covered && <div>{t('aiworkspace.calendar.coveredUntil', { at: covered.length === 10 ? covered : dateTime(covered) })}</div>}
          {typeof maintenance?.last_success_at === 'string' && <div>{t('aiworkspace.calendar.lastSuccess', { at: dateTime(maintenance.last_success_at) })}</div>}
          {typeof maintenance?.last_error === 'string' && <div className="aiws-cal-maint-error"><TriangleAlert size={13} aria-hidden="true" />{maintenance.last_error}</div>}
          {typeof maintenance?.maintainer === 'string' && <div className="aiws-dc-note">{t('aiworkspace.calendar.maintainer', { who: maintenance.maintainer })}</div>}
          <a className="aiws-link" href="/taskmgr" target="_blank" rel="noreferrer">{t('aiworkspace.calendar.openTasks')}</a>
        </div>
      )}
      <div className="aiws-ctl-form-notes">
        {bodyId ? <div className="aiws-ctl-form-body"><RichTextCell entity={body} entityId={bodyId} renderEmbed={() => null} /></div>
          : canWrite && <button type="button" className="aiws-dc-ghostbtn" onClick={addNotes}>{t('aiworkspace.calendar.addNotes')}</button>}
      </div>
      <div className="aiws-ctl-form-actions">
        <button type="button" disabled={!canWrite} title={disabled} data-testid="aiws-cal-detail-edit" onClick={onEdit}><Pencil size={14} aria-hidden="true" /> {t('aiworkspace.calendar.edit')}</button>
        {onSkip && <button type="button" disabled={!canWrite} title={disabled} data-testid="aiws-cal-detail-skip" onClick={onSkip}><SkipForward size={14} aria-hidden="true" /> {t('aiworkspace.calendar.skip')}</button>}
        <button type="button" disabled={!canWrite} title={disabled} onClick={onDuplicate}><Copy size={14} aria-hidden="true" /> {t('aiworkspace.calendar.duplicate')}</button>
        <button type="button" className="aiws-dc-iconbtn" aria-label={t('aiworkspace.datactl.copyLink')} title={t('aiworkspace.datactl.copyLink')} data-testid="aiws-cal-detail-link" onClick={onCopyLink}><Link2 size={15} aria-hidden="true" /></button>
        {onAnnotate && <button type="button" className="aiws-dc-iconbtn" aria-label={t('aiworkspace.datactl.annotate')} title={t('aiworkspace.datactl.annotate')} onClick={onAnnotate}><MessageSquarePlus size={15} aria-hidden="true" /></button>}
        <button type="button" className="aiws-danger-link" disabled={!canWrite} title={disabled} data-testid="aiws-cal-detail-delete" onClick={onDelete}><Trash2 size={14} aria-hidden="true" /> {t('aiworkspace.common.delete')}</button>
      </div>
    </div>
  )
}
