import { useContext, useEffect, useRef, useState } from 'react'
import { ImagePlus, X } from 'lucide-react'
import { describeError } from '../../api/session'
import { PLACE_SCHEMA_ID } from '@controls/map'
import type { CapturedAnchor } from '../../anchors/registry'
import { readGuestName } from '../../state/guest'
import { annotationOp } from '../creators'
import { randomId } from '../../api/ids'
import type { NoteItem, NoteOption, NotePoll, NoteRef } from '../../api/types'
import { useStore, useWorkspaceUi } from '../../state/hooks'
import { useWorkspaceSettings } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { Faces, usePeople } from '../people'
import { ShellContext } from '../shell/shellContext'
import { RecordPicker, useRecordTitle } from '../table/recordRefs'
import { Modal } from '../shell/dialogs'
import { LookPicker, Paper, PaperColors } from './Looks'
import { shades } from './useLooks'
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

export function ChecklistFields({ items, change }: { items: NoteItem[]; change: (list: NoteItem[]) => void }) {
  const { t } = useAiwsText()
  return <div className="aiws-note-fields">
    {items.map((item, index) => <div key={item.id} className="aiws-note-row">
      <input value={item.text} required maxLength={200} placeholder={t('aiworkspace.blocks.note.item', { n: index + 1 })}
        onChange={event => change(items.map(i => i === item ? { ...i, text: event.target.value } : i))} />
      <button type="button" aria-label={t('aiworkspace.common.delete')} onClick={() => change(items.filter(i => i !== item))}>×</button>
    </div>)}
    {items.length < 50 && <button className="aiws-link" type="button" onClick={() => change([...items, { id: randomId('i'), text: '' }])}>
      {t(items.length ? 'aiworkspace.blocks.note.addItem' : 'aiworkspace.blocks.note.addChecklist')}
    </button>}
  </div>
}

export function Composer({ post, cancel, about, start = false, wall = false }: {
  post: (value: NotePost) => Promise<boolean>; cancel: () => void; about?: NoteRef; start?: boolean; wall?: boolean
}) {
  const { t } = useAiwsText()
  const store = useStore()
  const { value } = useWorkspaceSettings()
  const people = usePeople()
  const guest = useContext(ShellContext)?.identity.guest
  const [body, setBody] = useState('')
  const [poll, setPoll] = useState<NotePoll>()
  const [items, setItems] = useState<NoteItem[]>([])
  const [target, setTarget] = useState(about)
  const [all, setAll] = useState(start)
  const [busy, setBusy] = useState(false)
  const submitting = useRef(false)
  const suggested = useNoteLook(target?.entity_id)
  const [custom, setCustom] = useState<string>()
  const [color, setColor] = useState<string>()
  const [photo, setPhoto] = useState<{ file: File; url: string }>()
  const picker = useRef<HTMLInputElement>(null)
  const [error, setError] = useState<string>()
  const preferred = store.userState.get<string>('ui:note-look') ?? (value.theme as { note_look?: string })?.note_look
  const style = custom ?? suggested?.id ?? (wall ? 'sticky' : preferred ?? 'sticky')
  const ink = color ?? (wall && style === 'sticky' ? shades.lemon.color : undefined)
  const hasAll = /(^|\s)@all\b/.test(body)
  const postText = body.trim()
  const notify = all && !hasAll
  const text = postText && notify && !wall && postText.length <= 3995 ? postText + '\n@all' : postText
  const canSend = !busy && (!!postText || !!photo) && text.length <= 4000 && !poll?.options.some(o => !o.text.trim()) && items.every(i => i.text.trim())
  const close = () => { if (!submitting.current) cancel() }
  useEffect(() => () => { if (photo) URL.revokeObjectURL(photo.url) }, [photo])
  const submit = async () => {
    if (!canSend || submitting.current) return
    submitting.current = true
    setBusy(true)
    setError(undefined)
    try {
      let image: NotePost['image']
      if (photo) {
        const test = new Image()
        test.src = photo.url
        await test.decode()
        const { object_id } = await store.session.uploadAsset(photo.file, photo.file.name)
        image = { object_id, file_name: photo.file.name }
      }
      const ok = await post({ body: text, poll, look: style, color: ink, target, image,
        ...(notify && text === postText ? { notify_all: true } : {}),
        ...(items.length ? { checklist: items.map(i => ({ ...i, text: i.text.trim() })) } : {}) })
      if (!ok) setError(t('aiworkspace.blocks.note.failed'))
    } catch (failure) {
      setError(describeError(failure))
    } finally {
      submitting.current = false
      setBusy(false)
    }
  }
  const title = t('aiworkspace.blocks.note.newNote')
  const input = <MessageInput label={t(start ? 'aiworkspace.blocks.note.question' : 'aiworkspace.shell.annotations.noteBody')}
    placeholder={wall ? t('aiworkspace.blocks.note.write') : undefined} value={body} onChange={setBody} focus />
  const preview = photo && <div className="aiws-note-preview">
    <img src={photo.url} alt={photo.file.name} />
    <button type="button" disabled={busy} aria-label={t('aiworkspace.common.delete')} onClick={() => setPhoto(undefined)}><X size={15} /></button>
  </div>
  const actions = <div className="aiws-note-row aiws-draft-actions">
    <button type="button" disabled={busy} onClick={close}>{t('aiworkspace.common.cancel')}</button>
    {wall && <strong>{title}</strong>}
    <button type="submit" disabled={!canSend} data-testid="aiws-note-draft-save">
      {t(wall ? 'aiworkspace.blocks.note.postToWall' : start ? 'aiworkspace.blocks.note.publish' : 'aiworkspace.shell.annotations.placeNote')}
    </button>
  </div>
  const form = <form className={'aiws-note-fields' + (wall ? ' aiws-wall-draft' : '')} data-testid="aiws-note-draft" onSubmit={e => { e.preventDefault(); void submit() }}>
    {wall && actions}
    <div className="aiws-note-fields aiws-draft-scroll">
      {wall ? <Paper id="draft" free wall rotated preview style={{ look: style, ...(ink ? { color: ink } : {}) }}>
        {input}
        <div className="aiws-note-row">
          {guest ? readGuestName() : <Faces ids={[store.session.principal ?? '']} people={people} names size={24} />}
          {preview}
        </div>
      </Paper> : <>{input}{preview}</>}
      <div className="aiws-note-row">
        <PaperColors value={ink} change={value => { setColor(value); setCustom('sticky') }} />
        <button className="aiws-note-photo-add" type="button" aria-label={t('aiworkspace.blocks.note.image')} disabled={busy} onClick={() => picker.current?.click()}><ImagePlus size={20} /></button>
        <input ref={picker} type="file" hidden accept="image/png,image/webp,image/jpeg,image/gif" onChange={event => {
          const file = event.target.files?.[0]
          event.target.value = ''
          if (!file) return
          if (!['image/png', 'image/jpeg', 'image/webp', 'image/gif'].includes(file.type)) { setError(t('aiworkspace.blocks.note.invalidPhoto')); return }
          setError(undefined)
          setPhoto({ file, url: URL.createObjectURL(file) })
        }} />
      </div>
      {error && <div role="alert" className="aiws-error">{error}</div>}
      <div className="aiws-draft-options">
        {(start || wall) && <label><input type="checkbox" checked={all || hasAll} disabled={hasAll} onChange={e => setAll(e.target.checked)} />
          {t('aiworkspace.blocks.note.notify')}{hasAll && ' · ' + t('aiworkspace.blocks.note.atAll')}</label>}
        <ChooseRecord page={!wall || !!about} value={target} change={setTarget} />
        <PollFields poll={poll} change={setPoll} />
        <ChecklistFields items={items} change={setItems} />
      </div>
      {suggested && <LookPicker value={style} change={look => { setCustom(look); setColor(undefined) }} />}
    </div>
    {!wall && actions}
  </form>
  return wall ? <Modal label={title} className="aiws-note-compose" onClose={close}>{form}</Modal> : form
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
