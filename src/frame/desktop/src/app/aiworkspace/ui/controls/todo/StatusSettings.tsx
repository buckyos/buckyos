/* The to-do control's status settings (待办与日历 TODO T2): the options of the table's `status` field — add, rename,
 * reorder, delete — and how each looks. Its icon (a built-in one or an image of the Workspace) and its colour are kept
 * on the option, so the table, the board, the calendar and an Agent see the same; how the title of a to-do in it is
 * written is this control's own `config.status_style`. Options need the table's `structure`: without it the panel only
 * shows them and says why. What cannot be done is said in the row it concerns. */

import { useEffect, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, Plus, Trash2 } from 'lucide-react'
import { OPTION_COLORS, STATUS_ICONS, TODO_DONE, statusLook, type TitleStyle } from 'buckyos'
import type { FieldDef, Json, KeyedContent, Operation, OptionDef } from '../../../api/types'
import { randomId } from '../../../api/ids'
import { useStore } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { BuiltinStatusIcon, optionColor, StatusIcon, statusScope, type OptionImages } from '../../statusLook'
import { ReferenceInput } from '../../table/TableReference'
import type { ValueDef } from '../../values'
import { newStatusOp } from './model'

const ICON_LABEL: Record<(typeof STATUS_ICONS)[number], string> = {
  circle: 'aiworkspace.todo.icon.circle', half: 'aiworkspace.todo.icon.half', check: 'aiworkspace.todo.icon.check', dash: 'aiworkspace.todo.icon.dash',
  star: 'aiworkspace.todo.icon.star', flag: 'aiworkspace.todo.icon.flag', clock: 'aiworkspace.todo.icon.clock', pause: 'aiworkspace.todo.icon.pause',
  question: 'aiworkspace.todo.icon.question', bed: 'aiworkspace.todo.icon.bed', plane: 'aiworkspace.todo.icon.plane',
  ticket: 'aiworkspace.todo.icon.ticket', utensils: 'aiworkspace.todo.icon.utensils',
}
const COLOR_LABEL: Record<(typeof OPTION_COLORS)[number], string> = {
  accent: 'aiworkspace.todo.color.accent', green: 'aiworkspace.todo.color.green', amber: 'aiworkspace.todo.color.amber', red: 'aiworkspace.todo.color.red',
  blue: 'aiworkspace.todo.color.blue', purple: 'aiworkspace.todo.color.purple', gray: 'aiworkspace.todo.color.gray',
}
const TITLE_STYLES: TitleStyle[] = ['plain', 'dim', 'strike']
const TITLE_LABEL: Record<TitleStyle, string> = {
  plain: 'aiworkspace.todo.titleStyle.plain', dim: 'aiworkspace.todo.titleStyle.dim', strike: 'aiworkspace.todo.titleStyle.strike',
}
const IMAGE_FIELD: ValueDef = { type: 'object_ref', ref_purpose: 'image' }

export function StatusSettings({ containerId, sourceId, field, options, style, images, counts, canStructure, canStyle }: {
  containerId: string
  sourceId: string
  /** The table's `status` field (absent while the table is being read). */
  field: FieldDef | undefined
  options: readonly OptionDef[]
  /** The control's `config.status_style`. */
  style: unknown
  images: OptionImages
  /** How many to-dos each status has. */
  counts: ReadonlyMap<string, number>
  canStructure: boolean
  /** The reader may change the control (its `config`). */
  canStyle: boolean
}) {
  const { t } = useAiwsText()
  const store = useStore()
  const [open, setOpen] = useState<string | null>(null)
  const [names, setNames] = useState<Record<string, string>>({})
  const [adding, setAdding] = useState('')
  // what could not be done, said in the row it concerns (null: under the list)
  const [notice, setNotice] = useState<{ at: string | null; text: string } | null>(null)
  const locked = !canStructure || !field
  // one change at a time, each expecting the field as the one before left it: this panel's own accepted changes are
  // ahead of the table's refresh
  const fieldRev = useRef(0)
  useEffect(() => { fieldRev.current = Math.max(fieldRev.current, field?.def_rev ?? 0) }, [field?.def_rev])
  const queue = useRef<Promise<void>>(Promise.resolve())

  const submit = (label: string, build: (rev: number) => Operation[] | Promise<Operation[]>, at: string | null) => {
    queue.current = queue.current.then(async () => {
      setNotice(null)
      const operations = await build(fieldRev.current)
      const outcome = await store.submit({ editId: `todo:${sourceId}:status:${randomId()}`, label, operations })
      if (outcome.status === 'accepted' && operations.some((op) => op.op.startsWith('table.'))) fieldRev.current = Math.max(fieldRev.current, outcome.seq)
      else if (outcome.status === 'rejected') setNotice({ at, text: t('aiworkspace.datactl.rejected', { reason: outcome.errors?.[0]?.detail ?? outcome.detail ?? outcome.code }) })
      else if (outcome.status === 'conflict') setNotice({ at, text: t('aiworkspace.datactl.conflict') })
    }).catch((error: unknown) => setNotice({ at, text: t('aiworkspace.datactl.rejected', { reason: error instanceof Error ? error.message : String(error) }) }))
  }
  const update = (o: OptionDef, label: string, changes: Record<string, Json | null>) =>
    submit(label, (rev) => [{ op: 'table.update_option', source_id: sourceId, field_id: 'status', option_id: o.option_id, ...changes, expect: { rev } } as Operation], o.option_id)
  const look = (o: OptionDef, changes: Record<string, Json | null>) => update(o, t('aiworkspace.todo.statusSettings.lookEdit', { name: o.label }), changes)

  const rename = (o: OptionDef) => {
    const label = (names[o.option_id] ?? o.label).trim()
    setNames((all) => { const next = { ...all }; delete next[o.option_id]; return next })
    if (label && label !== o.label) update(o, t('aiworkspace.todo.statusSettings.renameEdit', { from: o.label, to: label }), { label })
  }

  const remove = (o: OptionDef) => {
    const used = counts.get(o.option_id) ?? 0
    if (used > 0) { setNotice({ at: o.option_id, text: t('aiworkspace.todo.statusSettings.inUse', { count: used }) }); return }
    // new to-dos start in the field's default: when that is the status deleted, the first of the others takes over
    const other = options.find((x) => x.option_id !== o.option_id)
    const on_values: Json = field?.default === o.option_id && other ? { replace_with: other.option_id } : 'reject_if_used'
    submit(t('aiworkspace.todo.statusSettings.deleteEdit', { name: o.label }), (rev) => [{ op: 'table.delete_option', source_id: sourceId, field_id: 'status', option_id: o.option_id, on_values, expect: { rev } } as Operation], o.option_id)
  }

  const setTitleStyle = (o: OptionDef, value: TitleStyle) => submit(t('aiworkspace.todo.statusSettings.styleEdit', { name: o.label }), async () => {
    // from what the control holds now (a style chosen a moment ago for another status included)
    const read = await store.session.read<KeyedContent<{ config?: { status_style?: Record<string, Json> } }>>(containerId)
    const next: Record<string, Json> = { ...read.content.payload.config?.status_style }
    // the default of the status is not stored
    if (statusLook(o.option_id).title === value) delete next[o.option_id]
    else next[o.option_id] = value
    return [{
      op: 'entity.set_props', entity_id: containerId, key: 'config', props: { status_style: Object.keys(next).length ? next : null },
      expect: { status_style: read.content.key_revs['p:config.status_style'] ?? 0 },
    } as Operation]
  }, o.option_id)

  const add = () => {
    const label = adding.trim()
    if (!label || locked) return
    setAdding('')
    submit(t('aiworkspace.todo.addColumnEdit', { name: label }), (rev) => [newStatusOp(sourceId, options, label, rev)], null)
  }

  return (
    <div className="aiws-status-settings" data-testid={`aiws-status-settings-${containerId}`}>
      {!canStructure && <div className="aiws-dc-note" role="note" data-testid="aiws-status-readonly">{t('aiworkspace.todo.statusSettings.readOnly')}</div>}
      <ul className="aiws-status-list">
        {options.map((o, i) => {
          const id = o.option_id
          const scope = statusScope(id, o, style, images)
          const current = statusLook(id, o, style)
          const custom = typeof o.color === 'string' && o.color.startsWith('#') ? o.color : null
          return (
            <li key={id} className="aiws-status-row" data-testid={`aiws-status-row-${id}`}>
              <div className="aiws-status-line">
                <button type="button" className="aiws-status-look" aria-expanded={open === id} aria-label={t('aiworkspace.todo.statusSettings.iconOf', { name: o.label })} title={t('aiworkspace.todo.statusSettings.iconOf', { name: o.label })}
                  data-testid={`aiws-status-look-${id}`} onClick={() => setOpen(open === id ? null : id)}><StatusIcon scope={scope} size={18} /></button>
                <input className={`aiws-status-name is-${scope.title_style}`} value={names[id] ?? o.label} disabled={locked} aria-label={t('aiworkspace.todo.statusSettings.name', { name: o.label })} data-testid={`aiws-status-name-${id}`}
                  style={{ color: optionColor(o.color) }}
                  onChange={(e) => setNames({ ...names, [id]: e.target.value })} onBlur={() => rename(o)}
                  onKeyDown={(e) => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) e.currentTarget.blur() }} />
                <button type="button" className="aiws-status-tool" disabled={locked || i === 0} aria-label={t('aiworkspace.todo.moveUp')} title={t('aiworkspace.todo.moveUp')} data-testid={`aiws-status-up-${id}`}
                  onClick={() => update(o, t('aiworkspace.todo.statusSettings.orderEdit'), { index: i - 1 })}><ArrowUp size={14} aria-hidden="true" /></button>
                <button type="button" className="aiws-status-tool" disabled={locked || i === options.length - 1} aria-label={t('aiworkspace.todo.moveDown')} title={t('aiworkspace.todo.moveDown')} data-testid={`aiws-status-down-${id}`}
                  onClick={() => update(o, t('aiworkspace.todo.statusSettings.orderEdit'), { index: i + 1 })}><ArrowDown size={14} aria-hidden="true" /></button>
                <button type="button" className="aiws-status-tool is-danger" disabled={locked || id === TODO_DONE} aria-label={t('aiworkspace.todo.statusSettings.delete', { name: o.label })}
                  title={id === TODO_DONE ? t('aiworkspace.todo.statusSettings.doneRequired') : t('aiworkspace.todo.statusSettings.delete', { name: o.label })} data-testid={`aiws-status-delete-${id}`}
                  onClick={() => remove(o)}><Trash2 size={14} aria-hidden="true" /></button>
              </div>
              {notice?.at === id && <div className="aiws-status-notice" role="alert" data-testid={`aiws-status-notice-${id}`}>{notice.text}</div>}
              {open === id && (
                <div className="aiws-status-editor" data-testid={`aiws-status-editor-${id}`}>
                  <div className="aiws-status-grid" role="radiogroup" aria-label={t('aiworkspace.todo.statusSettings.iconOf', { name: o.label })}>
                    {STATUS_ICONS.map((name) => (
                      <button key={name} type="button" role="radio" aria-checked={current.icon === name} className={current.icon === name ? 'is-on' : undefined} disabled={locked}
                        aria-label={t(ICON_LABEL[name])} title={t(ICON_LABEL[name])} data-testid={`aiws-status-icon-${name}`}
                        onClick={() => look(o, { icon: statusLook(id).icon === name ? null : name })}><BuiltinStatusIcon name={name} color={o.color} size={18} /></button>
                    ))}
                  </div>
                  <label className="aiws-status-image">
                    <span>{t('aiworkspace.todo.statusSettings.image')}</span>
                    <ReferenceInput field={IMAGE_FIELD} value={typeof o.icon === 'object' ? o.icon as Json : undefined} disabled={locked} ariaLabel={t('aiworkspace.todo.statusSettings.image')}
                      onChange={(value) => look(o, { icon: value ?? null })} />
                  </label>
                  <div className="aiws-status-colors" role="radiogroup" aria-label={t('aiworkspace.todo.statusSettings.colorOf', { name: o.label })}>
                    <button type="button" role="radio" aria-checked={!o.color} className={`aiws-status-swatch is-none${!o.color ? ' is-on' : ''}`} disabled={locked}
                      aria-label={t('aiworkspace.todo.color.default')} title={t('aiworkspace.todo.color.default')} data-testid="aiws-status-color-default" onClick={() => look(o, { color: null })} />
                    {OPTION_COLORS.map((c) => (
                      <button key={c} type="button" role="radio" aria-checked={o.color === c} className={`aiws-status-swatch${o.color === c ? ' is-on' : ''}`} disabled={locked} style={{ background: optionColor(c) }}
                        aria-label={t(COLOR_LABEL[c])} title={t(COLOR_LABEL[c])} data-testid={`aiws-status-color-${c}`} onClick={() => look(o, { color: c })} />
                    ))}
                    <input type="color" className={`aiws-status-custom${custom ? ' is-on' : ''}`} value={custom ?? '#888888'} disabled={locked} aria-label={t('aiworkspace.todo.color.custom')} title={t('aiworkspace.todo.color.custom')}
                      data-testid="aiws-status-color-custom" onChange={(e) => look(o, { color: e.target.value.toLowerCase() })} />
                  </div>
                  <div className="aiws-dc-seg is-small" role="radiogroup" aria-label={t('aiworkspace.todo.statusSettings.titleOf', { name: o.label })}>
                    {TITLE_STYLES.map((s) => (
                      <button key={s} type="button" role="radio" aria-checked={current.title === s} className={current.title === s ? 'is-on' : undefined} disabled={!canStyle}
                        title={canStyle ? undefined : t('aiworkspace.todo.statusSettings.titleNeedsUpdate')} data-testid={`aiws-status-title-${s}`}
                        onClick={() => { if (current.title !== s) setTitleStyle(o, s) }}>{t(TITLE_LABEL[s])}</button>
                    ))}
                  </div>
                  {!canStyle && <div className="aiws-dc-note">{t('aiworkspace.todo.statusSettings.titleNeedsUpdate')}</div>}
                </div>
              )}
            </li>
          )
        })}
      </ul>
      {notice?.at === null && <div className="aiws-status-notice" role="alert">{notice.text}</div>}
      {!locked && (
        <form className="aiws-status-add" onSubmit={(e) => { e.preventDefault(); add() }}>
          <input value={adding} placeholder={t('aiworkspace.todo.statusSettings.addPlaceholder')} aria-label={t('aiworkspace.todo.statusSettings.add')} data-testid="aiws-status-new" onChange={(e) => setAdding(e.target.value)} />
          <button type="submit" disabled={!adding.trim()} aria-label={t('aiworkspace.todo.statusSettings.add')} title={t('aiworkspace.todo.statusSettings.add')} data-testid="aiws-status-add"><Plus size={14} aria-hidden="true" /></button>
        </form>
      )}
    </div>
  )
}
