import { useContext, useRef, useState } from 'react'
import { PLACE_SCHEMA_ID } from '@controls/map'
import type { CapturedAnchor } from '../../anchors/registry'
import { readGuestName } from '../../state/guest'
import { annotationOp } from '../creators'
import { randomId } from '../../api/ids'
import type { NoteOption, NotePoll, NoteRef } from '../../api/types'
import { useStore, useWorkspaceUi } from '../../state/hooks'
import { useWorkspaceSettings } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { usePeople } from '../people'
import { ShellContext } from '../shell/shellContext'
import { RecordPicker, useRecordTitle } from '../table/recordRefs'
import { LookPicker } from './Looks'
import { discussionRecords, proximity, useNoteLook } from './scope'
import { newPoll, recordTarget, type NotePost } from './model'

export function MessageInput({ value, onChange, label, focus, max = 4000, sendOnEnter, placeholder }: {
  value: string; onChange: (value: string) => void; label: string; focus?: boolean; max?: number; sendOnEnter?: boolean; placeholder?: string
}) {
  const input = useRef<HTMLTextAreaElement>(null)
  const [cursor, setCursor] = useState(0)
  const people = usePeople()
  const match = value.slice(0, cursor).match(/(?:^|\s)@([^\s@]*)$/u)
  const names = match ? people.candidates.filter((person) => (person.id + ' ' + person.name).toLowerCase().includes(match[1].toLowerCase())).slice(0, 6) : []
  return <>
    {!!names.length && <div className="aiws-note-mentions">{names.map((person) => <button type="button" key={person.id} onClick={() => {
      const prefix = value.slice(0, cursor - match![1].length) + person.id + ' '
      onChange(prefix + value.slice(cursor))
      setCursor(prefix.length)
      requestAnimationFrame(() => { input.current?.focus(); input.current?.setSelectionRange(prefix.length, prefix.length) })
    }}>{person.name} @{person.id}</button>)}</div>}
    <textarea ref={input} aria-label={label} placeholder={placeholder ?? label} autoFocus={focus} rows={placeholder ? 1 : 2} value={value} maxLength={max}
      onKeyDown={(e) => {
        if (sendOnEnter && e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229 && !names.length) {
          e.preventDefault()
          e.currentTarget.form?.requestSubmit()
        }
      }}
      onSelect={(e) => setCursor(e.currentTarget.selectionStart)} onChange={(e) => { setCursor(e.target.selectionStart); onChange(e.target.value) }} />
  </>
}

export function ChooseRecord({ value, change, page }: { value?: NoteRef; change: (ref?: NoteRef) => void; page?: boolean }) {
  const ui = useWorkspaceUi()
  const store = useStore()
  const { t } = useAiwsText()
  const surface = useContext(ShellContext)?.activeSurface
  const scope = page && surface ? discussionRecords(store, surface.entity_id) : null
  const tables = ui.entities.filter((e) => e.type_id === 'buckyos.table-source' && (!scope || scope.has(e.entity_id)))
    .sort((a, b) => Number(b.schema_id === PLACE_SCHEMA_ID) - Number(a.schema_id === PLACE_SCHEMA_ID))
  const [table, choose] = useState<string>()
  const title = useRecordTitle(value?.entity_id, value?.selector.record_id)
  if (!tables.length && !value) return null
  return <div className="aiws-note-picker">
    <button type="button" className="aiws-link" onClick={() => choose(table ? undefined : value?.entity_id ?? tables[0]?.entity_id)}>
      {value ? (title ?? t('aiworkspace.blocks.note.deleted')) : t(page ? 'aiworkspace.blocks.note.aboutRecord' : 'aiworkspace.blocks.note.pick')}
    </button>
    {value && <button type="button" className="aiws-link" aria-label={t('aiworkspace.common.delete')} onClick={() => change()}>×</button>}
    {table && <>
      <select value={table} onChange={(e) => choose(e.target.value)}>{tables.map((e) => <option key={e.entity_id} value={e.entity_id}>{e.title || e.name}</option>)}</select>
      <RecordPicker tableId={table} allowed={scope?.get(table)} rank={!page && ui.byId.get(table)?.schema_id === PLACE_SCHEMA_ID ? proximity(store) : undefined} value={value?.selector.record_id} onPick={(id) => { change(id ? recordTarget(table, id) : undefined); choose(undefined) }} />
    </>}
  </div>
}

const blank = (): NoteOption => ({ id: randomId('o'), text: '' })
export function PollFields({ poll, change, voted }: { poll?: NotePoll; change: (p?: NotePoll) => void; voted?: boolean }) {
  const { t } = useAiwsText()
  if (!poll) return <button type="button" className="aiws-link" onClick={() => change(newPoll())}>{t('aiworkspace.blocks.note.addPoll')}</button>
  const set = (options: NoteOption[]) => change({ ...poll, options })
  return <div className="aiws-note-fields">
    {poll.options.map((option, i) => {
      const patch = (item: NoteOption) => set(poll.options.map((o) => o.id === option.id ? item : o))
      return <div key={option.id}>
        <div className="aiws-note-row"><input required maxLength={100} value={option.text} placeholder={t('aiworkspace.blocks.note.option', { n: i + 1 })}
          onChange={(e) => patch({ ...option, text: e.target.value })} />
          {!voted && poll.options.length > 2 && <button type="button" onClick={() => set(poll.options.filter((o) => o !== option))}>×</button>}
        </div>
        <ChooseRecord value={option.ref} change={(ref) => patch({ ...option, ref })} />
      </div>
    })}
    {poll.options.length < 10 && <button type="button" onClick={() => set([...poll.options, blank()])}>+ {t('aiworkspace.blocks.note.option', { n: poll.options.length + 1 })}</button>}
    <label><input type="checkbox" disabled={voted} checked={!!poll.multiple} onChange={(e) => change({ ...poll, multiple: e.target.checked })} /> {t('aiworkspace.blocks.note.multiple')}</label>
    {!voted && <button type="button" className="aiws-link" onClick={() => change()}>{t('aiworkspace.common.delete')}</button>}
  </div>
}

export function Composer({ post, cancel, about, start = false }: {
  post: (value: NotePost) => Promise<boolean>; cancel: () => void; about?: NoteRef; start?: boolean
}) {
  const { t } = useAiwsText()
  const store = useStore()
  const { value } = useWorkspaceSettings()
  const [body, setBody] = useState('')
  const [poll, setPoll] = useState<NotePoll>()
  const [target, setTarget] = useState(about)
  const [all, setAll] = useState(start)
  const [busy, setBusy] = useState(false)
  const suggested = useNoteLook(target?.entity_id)
  const [custom, setCustom] = useState<string>()
  const style = custom ?? suggested?.id ?? store.userState.get<string>('ui:note-look') ?? (value.theme as { note_look?: string })?.note_look ?? 'sticky'
  return <form className="aiws-note-fields" data-testid="aiws-note-draft" onSubmit={(e) => {
    e.preventDefault()
    if (!body.trim() || busy) return
    setBusy(true)
    void post({ body: body.trim() + (all && !/(^|\s)@all\b/.test(body) ? '\n@all' : ''), poll, look: style, target }).finally(() => setBusy(false))
  }}>
    <MessageInput label={t(start ? 'aiworkspace.blocks.note.question' : 'aiworkspace.shell.annotations.noteBody')} value={body} onChange={setBody} focus max={all ? 3995 : 4000} />
    <ChooseRecord page value={target} change={setTarget} />
    {suggested && <LookPicker value={style} change={setCustom} />}
    <PollFields poll={poll} change={setPoll} />
    {start && <label><input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} /> {t('aiworkspace.blocks.note.notify')}</label>}
    <div className="aiws-note-row">
      <button type="button" onClick={cancel}>{t('aiworkspace.common.cancel')}</button>
      <button type="submit" disabled={busy || !body.trim() || poll?.options.some((o) => !o.text.trim())} data-testid="aiws-note-draft-save">{t(start ? 'aiworkspace.blocks.note.publish' : 'aiworkspace.shell.annotations.placeNote')}</button>
    </div>
  </form>
}

/** Use the same record target and style picker inside a detail panel that would cover the side panel. */
export function AnnotationDraft({ pending, target, done }: { pending: CapturedAnchor; target: string; done: () => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [body, setBody] = useState('')
  const guest = useContext(ShellContext)?.identity.guest ?? false
  const suggested = useNoteLook(pending.target.selector?.kind === 'table_record' ? pending.target.entity_id : undefined)
  const [style, setStyle] = useState<{ anchor: CapturedAnchor; look: string }>()
  const look = style?.anchor === pending ? style.look : suggested?.id
  return <form className="aiws-annotation-draft" onSubmit={(event) => {
    event.preventDefault()
    if (body.trim() === '') return
    void store.submit({ editId: `annotation:new`, label: t('aiworkspace.shell.annotations.editLabel', { target: pending.label }), mine: body, hasMine: true, operations: [annotationOp(store.core, store.outline.childrenOf(target), target, pending, body.trim(), guest ? readGuestName() : undefined, look)] })
      .then((outcome) => { if (outcome.status === 'accepted' || outcome.status === 'saved_locally') { setBody(''); done() } })
  }}>
    <div data-testid="aiws-annotation-draft-target">{t('aiworkspace.shell.annotations.target', { target: pending.label })}</div>
    {pending.context?.quote && pending.range && <div className="aiws-annotation-quote">{pending.context.quote.exact}</div>}
    <MessageInput label={t('aiworkspace.shell.annotations.body')} value={body} onChange={setBody} focus />
    {suggested && <LookPicker value={look ?? suggested.id} change={look => setStyle({ anchor: pending, look })} />}
    <button type="submit" data-testid="aiws-annotation-save">{t('aiworkspace.shell.annotations.save')}</button>
    <button type="button" onClick={() => { setBody(''); done() }}>{t('aiworkspace.common.cancel')}</button>
  </form>
}
