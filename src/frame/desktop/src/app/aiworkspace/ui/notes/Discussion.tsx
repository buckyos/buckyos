import { ContextAction } from '../extensions/ContextAction'
import { useCallback, useContext, useEffect, useRef, useState } from 'react'
import type { NotePoll, NoteResolution, Operation } from '../../api/types'
import { useLoad, useStore, useVersion, useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { readGuestName } from '../../state/guest'
import { useAiwsText } from '../../useAiwsText'
import { annotationOp } from '../creators'
import { commentsIn } from '../annotationInfo'
import { ShellContext } from '../shell/shellContext'
import { Participants, Result, Signature } from './Card'
import { ChooseRecord, MessageInput, PollFields } from './Composer'
import { LookPicker } from './Looks'
import { atTarget, getNotes, markOf, newPoll, setNoteKey, tally, who } from './model'

export type PlaceNote = (note: AnnotationMark, detach?: boolean) => Promise<boolean>

function useSaveNote() {
  const store = useStore()
  return async (id: string, label: string, ...operations: Operation[]) => {
    const result = await store.submit({ editId: 'note:' + id, label, operations })
    return result.status === 'accepted' || result.status === 'saved_locally'
  }
}

function Reply({ reply, poll }: { reply: AnnotationMark; poll?: NotePoll }) {
  const { t, list } = useAiwsText()
  const store = useStore()
  const save = useSaveNote()
  const [draft, edit] = useState<string>()
  const { entityId, payload: p } = reply
  const own = who(reply) === store.session.principal && reply.envelope.capabilities.includes('comment')
  return <article data-testid="aiws-annotation" data-annotation-id={entityId}>
    <Signature note={reply} full />
    {p.vote && <small>{p.vote.length ? t('aiworkspace.blocks.note.chose', { names: list(poll?.options.filter((o) => p.vote?.includes(o.id)).map((o) => o.text) ?? []) }) : t('aiworkspace.blocks.note.withdrew')}</small>}
    {draft === undefined ? <div className="aiws-note-body">{p.body}</div> : <>
      <MessageInput value={draft} onChange={edit} label={t('aiworkspace.shell.annotations.body')} />
      <button type="button" disabled={!draft.trim()} onClick={async () => { if (await save(entityId, t('aiworkspace.common.edit'), setNoteKey(reply, 'body', draft.trim()))) edit(undefined) }}>{t('aiworkspace.common.save')}</button>
      <button type="button" onClick={() => edit(undefined)}>{t('aiworkspace.common.cancel')}</button>
    </>}
    {own && !!p.body && draft === undefined && <button type="button" className="aiws-link" onClick={() => edit(p.body)}>{t('aiworkspace.common.edit')}</button>}
    {(own || reply.envelope.capabilities.includes('manage')) && <button type="button" className="aiws-link" onClick={() => void save(entityId, t('aiworkspace.common.delete'), { op: 'entity.delete', entity_id: entityId, expect: { rev: reply.envelope.life_rev } })}>{t('aiworkspace.common.delete')}</button>}
  </article>
}

function Thread({ note, replies, place }: { note: AnnotationMark; replies: AnnotationMark[]; place?: PlaceNote }) {
  const { t } = useAiwsText()
  const ui = useWorkspaceUi()
  const shell = useContext(ShellContext)
  const store = useStore()
  const save = useSaveNote()
  const { payload: p, entityId: id, envelope } = note
  const { poll, resolution } = p
  const [override, setTool] = useState<string>()
  const tool = override ?? ui.discussion?.tool
  const [draft, setDraft] = useState<NoteResolution>({})
  const [base, setBase] = useState(0)
  const [draftPoll, setPoll] = useState(() => poll ?? (ui.discussion?.tool === 'poll' ? newPoll() : undefined))
  const [body, setBody] = useState('')
  const [changed, change] = useState<string[]>()
  const [busy, setBusy] = useState(false)
  const [conflict, setConflict] = useState(false)
  const end = useRef<HTMLDivElement>(null)
  const author = who(note) === store.session.principal
  const manage = envelope.capabilities.includes('manage')
  const update = envelope.capabilities.includes('update') || manage
  const surface = shell?.activeSurface
  const folder = envelope.parent_id ?? surface?.content_folder_id ?? 'data'
  const canReply = ui.annotate && commentsIn(store, folder)
  const onPage = surface && store.outline.descendants(surface.entity_id).some((e) => e.source_id === id)
  const attached = p.target && ui.byId.get(p.target.entity_id)?.type_id === 'buckyos.cell'
  const { options, votes } = tally(poll, replies)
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
    if (await save(id, t(key === 'style' ? 'aiworkspace.blocks.note.look' : key === 'resolution' ? 'aiworkspace.blocks.note.result' : 'aiworkspace.blocks.note.poll'), setNoteKey(note, key, value, expected))) setTool('')
    else if (key === 'resolution') setConflict(true)
  }
  const submit = async () => {
    if (busy || (!body.trim() && changed === undefined)) return
    const op = annotationOp(store.core, store.outline.childrenOf(folder), folder, { target: { entity_id: id }, label: p.body }, body.trim(), shell?.identity.guest ? readGuestName() : undefined)
    if (changed && poll && !poll.closed) (op.payload as Record<string, unknown>).vote = changed
    setBusy(true)
    try {
      if (await save(id, t('aiworkspace.blocks.note.reply'), op)) {
        setBody('')
        change(undefined)
        requestAnimationFrame(() => end.current?.scrollIntoView({ block: 'nearest' }))
      }
    } finally { setBusy(false) }
  }
  const stale = conflict || rev !== base
  return <>
    <div className="aiws-thread-scroll">
      <Signature note={note} full />
      <div className="aiws-note-body">{p.body}</div>
      {poll && <div className="aiws-ballot">
        <b>{t(poll.closed ? 'aiworkspace.blocks.note.closed' : poll.multiple ? 'aiworkspace.blocks.note.multiple' : 'aiworkspace.blocks.note.poll')}</b>
        {options.map((o) => <label key={o.id}>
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
        {update && <>
          <button type="button" onClick={() => resolve()}>{t(resolution ? 'aiworkspace.blocks.note.editResult' : 'aiworkspace.blocks.note.resolve')}</button>
          {resolution && <button type="button" onClick={() => void write('resolution', undefined)}>{t('aiworkspace.blocks.note.reopen')}</button>}
          {!poll?.closed && <button type="button" onClick={() => { setPoll(poll ?? newPoll()); setTool('poll') }}>{t(poll ? 'aiworkspace.blocks.note.poll' : 'aiworkspace.blocks.note.addPoll')}</button>}
          {poll && !poll.closed && <button type="button" onClick={() => void write('poll', { ...poll, closed: true })}>{t('aiworkspace.blocks.note.closePoll')}</button>}
          {poll && <button type="button" onClick={() => leaders.length === 1 ? resolve(leaders[0]) : setTool('winner')}>{t('aiworkspace.blocks.note.asResult')}</button>}
        </>}
        {(author || manage) && <button type="button" onClick={() => setTool('look')}>{t('aiworkspace.blocks.note.look')}</button>}
        {place && !onPage && (author || surface?.capabilities.includes('structure')) && <button type="button" onClick={() => void place(note)}>{t('aiworkspace.blocks.note.place')}</button>}
        {place && attached && author && <button type="button" onClick={() => void place(note, true)}>{t('aiworkspace.blocks.note.detach')}</button>}
      </div>
      {tool === 'look' && (author || manage) && <LookPicker value={String(p.style?.look ?? 'sticky')} onChange={(look) => void write('style', { ...p.style, look })} />}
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
      {replies.map((reply) => <Reply key={reply.entityId} reply={reply} poll={poll} />)}
      <div ref={end} />
    </div>
    {canReply && <form aria-label={t('aiworkspace.blocks.note.replyAnchor')} className="aiws-note-fields aiws-reply" onSubmit={(e) => { e.preventDefault(); void submit() }}>
      <MessageInput label={t('aiworkspace.shell.annotations.body')} value={body} onChange={setBody} focus={tool === 'reply'} />
      <button type="submit" data-testid="aiws-annotation-save" disabled={busy || (!body.trim() && (!changed || poll?.closed))}>{t('aiworkspace.blocks.note.send')}</button>
    </form>}
  </>
}

export function Discussion({ id, place }: { id: string; place?: PlaceNote }) {
  const { t } = useAiwsText()
  const ui = useWorkspaceUi()
  const store = useStore()
  const version = useVersion('any')
  const record = ui.discussion?.record
  const [expanded, expand] = useState<string>()
  const group = ui.byId.get(id)?.type_id !== 'buckyos.annotation'
  const load = useCallback(async () => {
    if (group) return []
    const [parent, replies] = await Promise.all([getNotes(store, [id]), store.session.listAnnotations({ target_ids: [id] })])
    return [...parent, ...replies.map(markOf)]
  }, [store, group, id])
  const extra = useLoad(load, version)
  const all = [...new Map([...(extra.data ?? []), ...ui.annotations].map((n) => [n.entityId, n])).values()]
  const notes = group ? atTarget(all, id, record) : all.filter((n) => n.entityId === id)
  const current = notes.length === 1 ? notes[0] : notes.find((n) => n.entityId === expanded)
  useEffect(() => {
    const view = window.visualViewport
    const resize = () => document.documentElement.style.setProperty('--aiws-visible-bottom', Math.max(0, innerHeight - (view?.height ?? innerHeight) - (view?.offsetTop ?? 0)) + 'px')
    resize()
    view?.addEventListener('resize', resize)
    view?.addEventListener('scroll', resize)
    return () => { view?.removeEventListener('resize', resize); view?.removeEventListener('scroll', resize) }
  }, [])
  return <div className="aiws-discussion" data-testid="aiws-annotations-filter">
    <div className="aiws-note-row"><b>{t('aiworkspace.blocks.note.discussion')}</b>
      <button type="button" className="aiws-link" data-testid="aiws-annotations-filter-clear" onClick={() => ui.showAnnotations(null)}>{t('aiworkspace.shell.annotations.showAll')}</button>
    </div>
    {notes.length > 1 && <div className="aiws-thread-list">{notes.map((n) => <button type="button" key={n.entityId} onClick={() => expand(n.entityId)}>
      <Signature note={n} />{n.payload.body?.split('\n')[0]}
    </button>)}</div>}
    {current && <Thread key={current.entityId} note={current} replies={atTarget(all, current.entityId)} place={place} />}
    {!notes.length && !extra.loading && <span>{t('aiworkspace.shell.workspace.targetGone')}</span>}
  </div>
}
