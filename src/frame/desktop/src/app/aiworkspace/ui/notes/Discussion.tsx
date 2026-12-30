import { ContextAction } from '../extensions/ContextAction'
import { useCallback, useContext, useLayoutEffect, useRef, useState, type ComponentType, type ReactNode } from 'react'
import { ArrowLeft, ChartNoAxesColumn, CheckCheck, CircleCheck, CircleStop, CornerDownLeft, Pencil, Pin, PinOff, RotateCcw, Send, StickyNote, Trash2, X } from 'lucide-react'
import { bubbleStyle } from '../../../../components/conversation/history/bubble'
import type { NotePoll, NoteResolution, Operation } from '../../api/types'
import { useLoad, useStore, useVersion, useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { readGuestName } from '../../state/guest'
import { useAiwsText } from '../../useAiwsText'
import { annotationOp } from '../creators'
import { commentsIn } from '../annotationInfo'
import { ShellContext } from '../shell/shellContext'
import { NoteDocumentAction } from '../documents/NoteDocument'
import { Modal } from '../shell/dialogs'
import { Checklist, Like, NotePhoto, Participants, Result, Signature } from './Card'
import { LookPicker, PaperColors } from './Looks'
import { paperLook, useLooks } from './useLooks'
import { ChecklistFields, ChooseRecord, MessageInput, PollFields } from './Composer'
import { atTarget, getNotes, markOf, newPoll, setNoteKey, tally, who } from './model'

export type PlaceNote = (note: AnnotationMark, detach?: boolean) => Promise<boolean>

function useSaveNote() {
  const store = useStore()
  return async (id: string, label: string, ...operations: Operation[]) => {
    const result = await store.submit({ editId: 'note:' + id, label, operations })
    return result.status === 'accepted' || result.status === 'saved_locally'
  }
}

export type ReplyBubbleProps = { note: AnnotationMark; self: boolean; continued: boolean; tools: ReactNode; children: ReactNode }

export function Reply({ reply, poll, continued, Bubble }: {
  reply: AnnotationMark
  poll?: NotePoll
  continued: boolean
  Bubble?: ComponentType<ReplyBubbleProps>
}) {
  const { t, list } = useAiwsText()
  const store = useStore()
  const save = useSaveNote()
  const [draft, edit] = useState<string>()
  const { entityId, payload: p } = reply
  const self = who(reply) === store.session.principal
  const editable = self && reply.envelope.capabilities.includes('comment')
  const tools = draft === undefined && (editable || reply.envelope.capabilities.includes('manage')) && <div className="aiws-message-tools">
    {editable && !!p.body && <button type="button" aria-label={t('aiworkspace.common.edit')} title={t('aiworkspace.common.edit')} onClick={() => edit(p.body)}><Pencil size={14} /></button>}
    <button type="button" aria-label={t('aiworkspace.common.delete')} title={t('aiworkspace.common.delete')} onClick={() => void save(entityId, t('aiworkspace.common.delete'), { op: 'entity.delete', entity_id: entityId, expect: { rev: reply.envelope.life_rev } })}><Trash2 size={14} /></button>
  </div>
  const Body = Bubble ? 'span' : 'div'
  const content = <>
    {p.vote && <small><CheckCheck size={15} />{p.vote.length ? t('aiworkspace.blocks.note.chose', { names: list(poll?.options.filter((o) => p.vote?.includes(o.id)).map((o) => o.text) ?? []) }) : t('aiworkspace.blocks.note.withdrew')}</small>}
    {p.body && <Body className="aiws-note-body">{p.body}</Body>}
  </>
  const message = Bubble
    ? <Bubble note={reply} self={self} continued={continued} tools={tools}>{content}</Bubble>
    : <div className="aiws-message-bubble" style={bubbleStyle(self, continued)}>{content}</div>
  return <article className="aiws-message" data-self={self} data-testid="aiws-annotation" data-annotation-id={entityId}>
    {!Bubble && <div className="aiws-message-meta">
      <Signature note={reply} full />
      {tools}
    </div>}
    {draft === undefined ? message : <div className="aiws-note-fields aiws-message-edit">
      <MessageInput value={draft} onChange={edit} label={t('aiworkspace.shell.annotations.body')} focus />
      <div className="aiws-note-row">
        <button type="button" onClick={() => edit(undefined)}>{t('aiworkspace.common.cancel')}</button>
        <button type="button" className="is-primary" disabled={!draft.trim()} onClick={async () => { if (await save(entityId, t('aiworkspace.common.edit'), setNoteKey(reply, 'body', draft.trim()))) edit(undefined) }}>{t('aiworkspace.common.save')}</button>
      </div>
    </div>}
  </article>
}

function EditNote({ note, close }: { note: AnnotationMark; close: () => void }) {
  const { t } = useAiwsText()
  const save = useSaveNote()
  const [base] = useState(note)
  const { payload } = base
  const [body, setBody] = useState(payload.body ?? '')
  const [items, setItems] = useState(payload.checklist ?? [])
  const [style, setStyle] = useState(payload.style ?? {})
  const [busy, setBusy] = useState(false)
  const valid = !busy && (body.trim() || payload.image_ref) && items.every(i => i.text.trim())
  const submit = async () => {
    if (!valid) return
    const changes = []
    if (body !== (payload.body ?? '')) changes.push(setNoteKey(base, 'body', body.trim()))
    if (JSON.stringify(style) !== JSON.stringify(payload.style ?? {})) changes.push(setNoteKey(base, 'style', style))
    if (items !== payload.checklist && (items.length || payload.checklist)) changes.push(setNoteKey(base, 'checklist', items.length ? items : undefined))
    setBusy(true)
    try {
      if (!changes.length || await save(base.entityId, t('aiworkspace.blocks.note.edit'), ...changes)) close()
    } finally { setBusy(false) }
  }
  return <div className="aiws-note-fields">
    <MessageInput label={t('aiworkspace.blocks.note.text')} value={body} onChange={setBody} focus />
    <PaperColors value={typeof style.color === 'string' ? style.color : undefined} change={color => setStyle({ ...style, color, look: 'sticky' })} />
    <LookPicker value={typeof style.look === 'string' ? style.look : 'sticky'} change={look => setStyle({ ...style, look })} />
    <ChecklistFields items={items} change={setItems} />
    <div className="aiws-note-row">
      <button type="button" disabled={busy} onClick={close}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" disabled={!valid} onClick={() => void submit()}>{t('aiworkspace.common.save')}</button>
    </div>
  </div>
}

function Thread({ note, replies, place, actions }: { note: AnnotationMark; replies: AnnotationMark[]; place?: PlaceNote; actions?: ReactNode }) {
  const { t } = useAiwsText()
  const ui = useWorkspaceUi()
  const shell = useContext(ShellContext)
  const store = useStore()
  const save = useSaveNote()
  const { payload: p, entityId: id, envelope } = note
  const { poll, resolution } = p
  const { looks } = useLooks()
  const { bg, fg } = paperLook(looks, p.style, true)
  const [override, setTool] = useState<string>()
  const tool = override ?? ui.discussion?.tool
  const [draft, setDraft] = useState<NoteResolution>({})
  const [base, setBase] = useState(0)
  const [draftPoll, setPoll] = useState(() => poll ?? (ui.discussion?.tool === 'poll' ? newPoll() : undefined))
  const [body, setBody] = useState('')
  const [changed, change] = useState<string[]>()
  const [busy, setBusy] = useState(false)
  const [conflict, setConflict] = useState(false)
  const scroll = useRef<HTMLDivElement>(null)
  const follow = useRef(ui.discussion?.tool === 'reply')
  const input = useRef<HTMLFormElement>(null)
  useLayoutEffect(() => {
    const box = scroll.current
    if (box && follow.current) box.scrollTop = box.scrollHeight
  }, [replies.length])
  const author = who(note) === store.session.principal
  const manage = envelope.capabilities.includes('manage')
  const update = envelope.capabilities.includes('update') || manage
  const surface = shell?.activeSurface
  const folder = envelope.parent_id ?? surface?.content_folder_id ?? 'data'
  const canReply = ui.annotate && commentsIn(store, folder)
  const onPage = surface && store.outline.descendants(surface.entity_id).some((e) => e.source_id === id)
  const attached = p.target && ui.byId.get(p.target.entity_id)?.type_id === 'buckyos.cell'
  const scores = tally(poll, replies)
  const { options, votes, voters } = scores
  const messages = replies.filter(({ payload: r }) => r.body?.trim() || r.vote)
  const editable = manage || (author && envelope.capabilities.includes('comment'))
  const last = votes.get(store.session.principal ?? '') ?? []
  const selected = changed ?? last
  const leaders = options.filter((o) => o.voters.length === Math.max(...options.map((x) => x.voters.length)))
  const rev = envelope.content.key_revs.resolution ?? 0
  const resolve = (initial?: NoteResolution) => {
    setDraft(initial ?? resolution ?? {})
    setBase(rev)
    setConflict(false)
    setTool('resolution')
  }
  const write = async (key: string, value: unknown, expected?: number) => {
    if (await save(id, t(key === 'resolution' ? 'aiworkspace.blocks.note.result' : 'aiworkspace.blocks.note.poll'), setNoteKey(note, key, value, expected))) setTool('')
    else if (key === 'resolution') setConflict(true)
  }
  const canSend = !busy && (!!body.trim() || (!!changed && !!poll && !poll.closed))
  const submit = async () => {
    if (!canSend) return
    const op = annotationOp(store.core, store.outline.childrenOf(folder), folder, { target: { entity_id: id }, label: p.body ?? '' }, body.trim(), shell?.identity.guest ? readGuestName() : undefined)
    if (changed && poll && !poll.closed) (op.payload as Record<string, unknown>).vote = changed
    setBusy(true)
    try {
      if (await save(id, t('aiworkspace.blocks.note.reply'), op)) {
        setBody((current) => current === body ? '' : current)
        change((current) => current === changed ? undefined : current)
        follow.current = true
        if (scroll.current) scroll.current.scrollTop = scroll.current.scrollHeight
        if (!shell?.phone) input.current?.querySelector('textarea')?.focus()
      }
    } finally { setBusy(false) }
  }
  const stale = conflict || rev !== base
  return <>
    <div className="aiws-thread-scroll" ref={scroll} onScroll={({ currentTarget: el }) => { follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40 }}>
      <section className="aiws-thread-origin" style={actions ? { backgroundColor: bg, color: fg } : undefined}>
        <Signature note={note} full />
        {tool === 'edit' && editable ? <EditNote note={note} close={() => setTool('')} /> : <>
          {(p.body || !p.image_ref) && <div className="aiws-note-body">{p.body || t('aiworkspace.blocks.note.empty')}</div>}
          {p.checklist && <Checklist note={note} scores={scores}/>}
        </>}
        {p.image_ref && <NotePhoto id={p.image_ref.entity_id} full/>}
        {poll && <div className="aiws-ballot">
          <b>{t(poll.closed ? 'aiworkspace.blocks.note.closed' : poll.multiple ? 'aiworkspace.blocks.note.multiple' : 'aiworkspace.blocks.note.poll')}</b>
          {options.map((o) => <label key={o.id} data-selected={selected.includes(o.id)}>
            <i style={{ width: `${o.voters.length * 100 / Math.max(1, voters)}%` }} />
            <input type={poll.multiple ? 'checkbox' : 'radio'} name={'vote-' + id} disabled={poll.closed || !canReply} checked={selected.includes(o.id)}
              onChange={() => change(!poll.multiple ? [o.id] : selected.includes(o.id) ? selected.filter((v) => v !== o.id) : [...selected, o.id])} />
            <span>{o.text}</span><Participants notes={o.voters} /><b>{o.voters.length}</b>
          </label>)}
          {canReply && !poll.closed && selected.length > 0 && <button type="button" className="aiws-link" onClick={() => change(last.length ? [] : undefined)}>{t('aiworkspace.blocks.note.withdraw')}</button>}
        </div>}
        <Result note={note} full />
        {surface && resolution?.ref && p.target?.selector?.kind === 'table_record' && <ContextAction kind="discussion" surface={surface.entity_id}
          source={p.target.entity_id} record={p.target.selector.record_id} note={id}/>}
        <div className="aiws-note-actions">
          {actions}
          <Like note={note} scores={scores}/>
          {editable && tool !== 'edit' && <button type="button" onClick={() => setTool('edit')}><Pencil size={15}/>{t('aiworkspace.blocks.note.edit')}</button>}
          {update && <>
            <button type="button" onClick={() => resolve()}><CircleCheck size={15}/>{t(resolution ? 'aiworkspace.blocks.note.editResult' : 'aiworkspace.blocks.note.resolve')}</button>
            {resolution && <button type="button" onClick={() => void write('resolution', undefined)}><RotateCcw size={15}/>{t('aiworkspace.blocks.note.reopen')}</button>}
            {!poll?.closed && <button type="button" onClick={() => { setPoll(poll ?? newPoll()); setTool('poll') }}><ChartNoAxesColumn size={15}/>{t(poll ? 'aiworkspace.blocks.note.poll' : 'aiworkspace.blocks.note.addPoll')}</button>}
            {poll && !poll.closed && <button type="button" onClick={() => void write('poll', { ...poll, closed: true })}><CircleStop size={15}/>{t('aiworkspace.blocks.note.closePoll')}</button>}
            {poll && <button type="button" onClick={() => leaders.length === 1 ? resolve(leaders[0]) : setTool('winner')}><CornerDownLeft size={15}/>{t('aiworkspace.blocks.note.asResult')}</button>}
          </>}
          {place && !onPage && (author || surface?.capabilities.includes('structure')) && <button type="button" onClick={() => void place(note)}><Pin size={15}/>{t('aiworkspace.blocks.note.place')}</button>}
          {place && attached && author && <button type="button" onClick={() => void place(note, true)}><PinOff size={15}/>{t('aiworkspace.blocks.note.detach')}</button>}
          <NoteDocumentAction note={note} replies={replies} />
        </div>
        {tool === 'winner' && leaders.map((o) => <button key={o.id} type="button" onClick={() => resolve(o)}>{o.text}</button>)}
        {tool === 'poll' && update && !poll?.closed && <div className="aiws-note-fields">
          <PollFields poll={draftPoll} change={setPoll} voted={votes.size > 0} />
          <button type="button" disabled={draftPoll?.options.some((o) => !o.text.trim()) || (!draftPoll && !poll)} onClick={() => void write('poll', draftPoll)}>{t('aiworkspace.common.save')}</button>
          <button type="button" onClick={() => setTool('')}>{t('aiworkspace.common.cancel')}</button>
        </div>}
        {tool === 'resolution' && update && <div className="aiws-note-fields">
          <input autoFocus aria-label={t('aiworkspace.blocks.note.result')} maxLength={500} value={draft.text ?? ''} onChange={(e) => setDraft({ ...draft, text: e.target.value })} />
          <ChooseRecord value={draft.ref} change={(ref) => setDraft({ ...draft, ref })} />
          {stale && <div role="alert">{t('aiworkspace.blocks.note.conflict')}<Result note={note} full /></div>}
          <button type="button" disabled={!draft.text?.trim() && !draft.ref} onClick={() => {
            if (stale) { setBase(rev); setConflict(false); return }
            void write('resolution', { ...(draft.text?.trim() ? { text: draft.text.trim() } : {}), ...(draft.ref ? { ref: draft.ref } : {}) }, base)
          }}>{t(stale ? 'aiworkspace.blocks.note.confirm' : 'aiworkspace.common.save')}</button>
          <button type="button" onClick={() => setTool('')}>{t('aiworkspace.common.cancel')}</button>
        </div>}
      </section>
      <div role="log" aria-label={t('aiworkspace.blocks.note.discussion')}>
        {messages.map((reply, i) => <Reply key={reply.entityId} reply={reply} poll={poll} continued={i > 0 && who(messages[i - 1]) === who(reply)} />)}
      </div>
    </div>
    {canReply && <form ref={input} aria-label={t('aiworkspace.blocks.note.replyAnchor')} className="aiws-reply" onSubmit={(e) => { e.preventDefault(); void submit() }}>
      <MessageInput label={t('aiworkspace.shell.annotations.body')} placeholder={t('aiworkspace.blocks.note.replyAnchor')} value={body} onChange={setBody} focus={tool === 'reply'} sendOnEnter={!shell?.phone} />
      <button type="submit" aria-label={t('aiworkspace.blocks.note.send')} title={t('aiworkspace.blocks.note.send')} data-testid="aiws-annotation-save" disabled={!canSend}><Send size={18} /></button>
    </form>}
  </>
}

export function Discussion({ id, place, wallActions }: { id: string; place?: PlaceNote; wallActions?: (note: AnnotationMark) => ReactNode }) {
  const { t } = useAiwsText()
  const ui = useWorkspaceUi()
  const store = useStore()
  const version = useVersion('any')
  const { record, noteIds } = ui.discussion ?? {}
  const [expanded, expand] = useState<string>()
  const group = !!noteIds || ui.byId.get(id)?.type_id !== 'buckyos.annotation'
  const load = useCallback(async () => {
    if (group) return []
    const [parent, replies] = await Promise.all([getNotes(store, [id]), store.session.listAnnotations({ target_ids: [id] })])
    return [...parent, ...replies.map(markOf)]
  }, [store, group, id])
  const extra = useLoad(load, version)
  const byId = new Map([...ui.annotations, ...(extra.error ? [] : extra.data ?? [])]
    .filter(n => {
      const e = ui.byId.get(n.entityId)
      return e && !e.deleted && e.capabilities.includes('read')
    })
    .map(n => [n.entityId, n]))
  const all = [...byId.values()]
  const notes = group && !noteIds ? atTarget(all, id, record) : (noteIds ?? [id]).flatMap((key) => byId.get(key) ?? [])
  const current = notes.length === 1 ? notes[0] : notes.find((n) => n.entityId === expanded)
  const replies = current ? atTarget(all, current.entityId) : []
  const actions = current && wallActions?.(current)
  const close = () => ui.showAnnotations(null)
  const closeButton = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => {
    const previous = document.activeElement
    const button = closeButton.current
    if (!button?.closest('[role="dialog"]')?.contains(previous)) button?.focus({ preventScroll: true })
    return () => {
      if (previous instanceof HTMLElement) requestAnimationFrame(() => {
        if (previous.isConnected && document.activeElement === document.body) previous.focus({ preventScroll: true })
      })
    }
  }, [])
  const title = t('aiworkspace.blocks.note.discussion')
  return <Modal label={title} testId="aiws-discussion" className={'aiws-discussion' + (actions ? ' is-wall-discussion' : '')} onClose={close}>
    <div className="aiws-discussion-inner" data-testid="aiws-annotations-filter">
      <header className="aiws-discussion-head">
        {current && notes.length > 1
          ? <button type="button" aria-label={t('aiworkspace.shell.annotations.showAll')} onClick={() => expand(undefined)}><ArrowLeft size={19} /></button>
          : <StickyNote size={20} aria-hidden="true" />}
        <strong>{title}</strong>
        {current && <Participants notes={[current, ...replies]} />}
        <button type="button" ref={closeButton} aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} data-testid="aiws-annotations-filter-clear" onClick={close}><X size={19} /></button>
      </header>
      {notes.length > 1 && !current && <div className="aiws-thread-list">{notes.map((n) => <button type="button" key={n.entityId} onClick={() => {
        if (noteIds) ui.setActiveAnnotation(n.entityId)
        expand(n.entityId)
      }}>
        <Signature note={n} full /><span>{n.payload.body?.split('\n')[0] || t(n.payload.image_ref ? 'aiworkspace.blocks.note.image' : 'aiworkspace.blocks.note.empty')}</span>
      </button>)}</div>}
      {current && <Thread key={current.entityId} note={current} replies={replies} place={place} actions={actions} />}
      {!notes.length && <div className="aiws-thread-status" role="status">{extra.error ?? t(extra.loading ? 'aiworkspace.blocks.loading' : 'aiworkspace.shell.workspace.targetGone')}</div>}
    </div>
  </Modal>
}
