/* "工作区 ▸ 接收分享…": what this Workspace takes from other Apps of its members' devices (`config.share_targets`).
 * Adding names a table or a directory; a table also says which field each part of the content goes to. */

import { useCallback, useEffect, useMemo, useState } from 'react'
import { Trash2, X } from 'lucide-react'
import { randomId } from '../../api/ids'
import { describeError } from '../../api/session'
import type { Json, ShareTarget, TableSourceContent } from '../../api/types'
import { useLoad, useStore, useWorkspaceUi } from '../../state/hooks'
import { useWorkspaceSettings } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { outcomeProblem } from '../cover/cover'
import { Modal } from '../shell/dialogs'
import { entityLabel } from '../sources/dataOps'
import { fieldsFor, guessFields, kindOf, MAX_SHARE_TARGETS, MAX_SHARE_TITLE, onShareTargets, SHARE_KINDS, SHARE_PARTS, shareTargetsOf, takesContent, type ShareKind, type SharePart } from './targets'
import './share.css'

const KIND_TEXT: Record<ShareKind, string> = {
  link: 'aiworkspace.receive.kind.link',
  place: 'aiworkspace.receive.kind.place',
  text: 'aiworkspace.receive.kind.text',
  media: 'aiworkspace.receive.kind.media',
  file: 'aiworkspace.receive.kind.file',
}
const PART_TEXT: Record<SharePart, string> = {
  title: 'aiworkspace.receive.part.title',
  url: 'aiworkspace.receive.part.url',
  note: 'aiworkspace.receive.part.note',
  text: 'aiworkspace.receive.part.text',
  name: 'aiworkspace.receive.part.name',
  address: 'aiworkspace.receive.part.address',
  lat: 'aiworkspace.receive.part.lat',
  lon: 'aiworkspace.receive.part.lon',
}

export function ShareTargetsHost() {
  const store = useStore()
  const [open, setOpen] = useState(false)
  useEffect(() => onShareTargets(store, () => setOpen(true)), [store])
  return open ? <ShareTargetsDialog onClose={() => setOpen(false)} /> : null
}

function ShareTargetsDialog({ onClose }: { onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const settings = useWorkspaceSettings()
  const [adding, setAdding] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const targets = shareTargetsOf(settings.value)
  const locked = busy || settings.loading || settings.writeReason !== null

  const write = async (next: ShareTarget[]): Promise<boolean> => {
    setBusy(true)
    setError(null)
    try {
      const problem = outcomeProblem(await settings.update({ share_targets: next.length ? next as unknown as Json : null }, t('aiworkspace.receive.settings.edit')))
      setError(problem)
      return problem === null
    } catch (failure) {
      setError(describeError(failure))
      return false
    } finally {
      setBusy(false)
    }
  }
  const rename = (target: ShareTarget, title: string) => {
    if (title && title !== target.title) void write(targets.map((item) => (item === target ? { ...item, title } : item)))
  }
  const title = t('aiworkspace.receive.title')
  return (
    <Modal label={title} testId="aiws-share-targets" className="aiws-share-dialog" onClose={() => { if (!busy) onClose() }}>
      <div className="aiws-dialog-head"><b>{title}</b><span className="aiws-grow" /><button type="button" className="aiws-tool aiws-tool-small aiws-dialog-close" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} disabled={busy} onClick={onClose}><X size={16} aria-hidden="true" /></button></div>
      <div className="aiws-muted">{t('aiworkspace.receive.settings.hint')}</div>
      {settings.writeReason && <div className="aiws-warning" role="status" data-testid="aiws-share-targets-reason">{settings.writeReason}</div>}
      {!settings.loading && targets.length === 0 && <div className="aiws-muted" data-testid="aiws-share-targets-empty">{t('aiworkspace.receive.settings.none')}</div>}
      <div>
        {targets.map((target) => {
          const entity = store.outline.get(target.target.entity_id)
          const kind = kindOf(target)
          return (
            <div key={`${target.id}:${target.title}`} className="aiws-share-entry" data-testid="aiws-share-target" data-id={target.id}>
              <input defaultValue={target.title} maxLength={MAX_SHARE_TITLE} aria-label={t('aiworkspace.receive.settings.name')} disabled={locked}
                onBlur={(event) => { const next = event.target.value.trim(); if (next) rename(target, next); else event.target.value = target.title }}
                onKeyDown={(event) => { if (event.key === 'Enter' && !event.nativeEvent.isComposing) event.currentTarget.blur() }} />
              <span className="aiws-muted">{t('aiworkspace.receive.settings.entry', { kind: t(kind ? KIND_TEXT[kind] : 'aiworkspace.receive.kind.other'),
                target: takesContent(entity, target.to) ? entityLabel(entity) : t('aiworkspace.receive.settings.gone') })}</span>
              <button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.receive.settings.remove', { name: target.title })} title={t('aiworkspace.receive.settings.remove', { name: target.title })} data-testid="aiws-share-target-remove" disabled={locked}
                onClick={() => { void write(targets.filter((item) => item !== target)) }}><Trash2 size={16} aria-hidden="true" /></button>
            </div>
          )
        })}
      </div>
      {adding && !settings.writeReason && <AddTarget busy={busy} onCancel={() => setAdding(false)} onAdd={async (target) => { if (await write([...targets, target])) setAdding(false) }} />}
      {error && <div className="aiws-error" role="alert" data-testid="aiws-share-targets-error">{error}</div>}
      {!adding && (
        <div className="aiws-dialog-actions">
          <button type="button" data-testid="aiws-share-target-add" disabled={locked || targets.length >= MAX_SHARE_TARGETS} title={targets.length >= MAX_SHARE_TARGETS ? t('aiworkspace.receive.settings.full', { limit: MAX_SHARE_TARGETS }) : undefined} onClick={() => setAdding(true)}>{t('aiworkspace.receive.settings.add')}</button>
          <span className="aiws-grow" />
          <button type="button" disabled={busy} onClick={onClose}>{t('aiworkspace.common.close')}</button>
        </div>
      )}
    </Modal>
  )
}

function useTable(id: string) {
  const store = useStore()
  const { data, error } = useLoad(useCallback(async () => (id ? { id, content: (await store.session.read<TableSourceContent>(id)).content } : null), [store, id]))
  return { content: data?.id === id ? data.content : null, error }
}

function AddTarget({ busy, onAdd, onCancel }: { busy: boolean; onAdd: (target: ShareTarget) => Promise<void>; onCancel: () => void }) {
  const { t } = useAiwsText()
  const ui = useWorkspaceUi()
  const [kind, setKind] = useState<ShareKind>('link')
  const { to, selectors, parts } = SHARE_KINDS[kind]
  const entities = useMemo(() => ui.entities.filter((entity) => takesContent(entity, to)), [ui.entities, to])
  const [picked, setPicked] = useState('')
  const entity = entities.find((item) => item.entity_id === picked)
  const table = useTable(to === 'table' ? entity?.entity_id ?? '' : '')
  const { content } = table
  const ownRows = !content?.payload.data_mode || content.payload.data_mode === 'embedded'
  const guess = useMemo(() => (content ? guessFields(kind, content.fields, content.payload.title_field_id) : {}), [kind, content])
  const [chosen, setChosen] = useState<Partial<Record<SharePart, string>>>({})
  const fieldOf = (part: SharePart) => chosen[part] ?? guess[part] ?? ''
  const [title, setTitle] = useState<string | null>(null)
  const name = title ?? (entity ? t(to === 'table' ? 'aiworkspace.receive.settings.toTable' : 'aiworkspace.receive.settings.toDirectory', { name: entityLabel(entity) }).slice(0, MAX_SHARE_TITLE) : '')
  const fields = Object.fromEntries(parts.flatMap((part) => (fieldOf(part) ? [[fieldOf(part), SHARE_PARTS[part]]] : [])))
  const ready = Boolean(entity && name.trim()) && (to === 'directory' || (content !== null && ownRows && Object.keys(fields).length > 0))
  const add = () => {
    if (!entity || !ready) return
    void onAdd({ id: randomId('s'), title: name.trim(), selectors: [...selectors], to, target: { entity_id: entity.entity_id }, ...(to === 'table' ? { fields } : {}) })
  }
  return (
    <form data-testid="aiws-share-target-form" onSubmit={(event) => { event.preventDefault(); add() }}>
      <div className="aiws-share-add">
        <label htmlFor="aiws-share-kind">{t('aiworkspace.receive.settings.kind')}</label>
        <select id="aiws-share-kind" data-testid="aiws-share-kind" value={kind} onChange={(event) => { setKind(event.target.value as ShareKind); setPicked(''); setChosen({}) }}>
          {(Object.keys(SHARE_KINDS) as ShareKind[]).map((item) => <option key={item} value={item}>{t(KIND_TEXT[item])}</option>)}
        </select>
        <label htmlFor="aiws-share-into">{t(to === 'table' ? 'aiworkspace.receive.settings.table' : 'aiworkspace.receive.settings.directory')}</label>
        <select id="aiws-share-into" data-testid="aiws-share-into" value={picked} onChange={(event) => { setPicked(event.target.value); setChosen({}) }}>
          <option value="">{t('aiworkspace.receive.settings.choose')}</option>
          {entities.map((item) => <option key={item.entity_id} value={item.entity_id}>{entityLabel(item)}</option>)}
        </select>
        {content && ownRows && parts.map((part) => [
          <label key={`${part}-label`} htmlFor={`aiws-share-part-${part}`}>{t('aiworkspace.receive.settings.part', { part: t(PART_TEXT[part]) })}</label>,
          <select key={part} id={`aiws-share-part-${part}`} data-testid={`aiws-share-part-${part}`} value={fieldOf(part)} onChange={(event) => setChosen((now) => ({ ...now, [part]: event.target.value }))}>
            <option value="">{t('aiworkspace.receive.settings.leaveOut')}</option>
            {fieldsFor(part, content.fields).map((field) => <option key={field.field_id} value={field.field_id} disabled={parts.some((other) => other !== part && fieldOf(other) === field.field_id)}>{field.name}</option>)}
          </select>,
        ])}
        <label htmlFor="aiws-share-name">{t('aiworkspace.receive.settings.name')}</label>
        <input id="aiws-share-name" data-testid="aiws-share-name" value={name} maxLength={MAX_SHARE_TITLE} onChange={(event) => setTitle(event.target.value)} />
      </div>
      {entities.length === 0 && <div className="aiws-muted">{t(to === 'table' ? 'aiworkspace.receive.settings.noTable' : 'aiworkspace.receive.settings.noDirectory')}</div>}
      {content && !ownRows && <div className="aiws-warning" role="status">{t('aiworkspace.receive.settings.notOwnRows')}</div>}
      {table.error && <div className="aiws-error" role="alert">{table.error}</div>}
      <div className="aiws-dialog-actions">
        <span className="aiws-grow" />
        <button type="button" disabled={busy} onClick={onCancel}>{t('aiworkspace.common.cancel')}</button>
        <button type="submit" className="is-primary" data-testid="aiws-share-target-save" disabled={busy || !ready}>{t('aiworkspace.receive.settings.save')}</button>
      </div>
    </form>
  )
}
