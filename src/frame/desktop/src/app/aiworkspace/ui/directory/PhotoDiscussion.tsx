import { useContext, useLayoutEffect, useRef, useState } from 'react'
import { Send, StickyNote } from 'lucide-react'
import { bubbleStyle } from '../../../../components/conversation/history/bubble'
import { ObjectAvatar } from '../../../../presentation/ObjectIcon'
import { senderInk, senderTone } from '../../../../presentation/senderTone'
import { readGuestName } from '../../state/guest'
import { useDirectReadOnly, useStore, useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { commentsIn } from '../annotationInfo'
import { annotationOp } from '../creators'
import { MessageInput } from '../notes/Composer'
import { Reply, type ReplyBubbleProps } from '../notes/Discussion'
import { authorName, who } from '../notes/model'
import { usePeople } from '../people'
import { usePopover } from '../shell/popover'
import { ShellContext } from '../shell/shellContext'
import { photoRange } from './photoComments'
import './photoDiscussion.css'

function PhotoBubble({ note, self, continued, tools, children }: ReplyBubbleProps) {
  const { intl, dateTime } = useAiwsText()
  const people = usePeople()
  const author = who(note)
  const name = authorName(people, note)
  const at = note.envelope.created_at
  const { open, toggle, bindAnchor, bindTrigger } = usePopover()
  const content = <>
    {!self && <span className="aiws-photo-author" style={{ color: senderInk(author) }}>{name}</span>}
    {children}
    {at != null && <time title={dateTime(at)}>{new Date(at).toLocaleTimeString(intl, { hour: '2-digit', minute: '2-digit' })}</time>}
  </>
  const bubble = { className: 'aiws-message-bubble', style: bubbleStyle(self, continued) }
  return <div className="aiws-photo-row" ref={bindAnchor}>
    {!self && <ObjectAvatar title={name} icons={[people.avatar(author)]} size={32} tone={senderTone(author)} decorative />}
    {tools ? <button type="button" {...bubble} ref={bindTrigger} aria-expanded={open} onClick={toggle}>{content}</button>
      : <div {...bubble}>{content}</div>}
    {open && tools}
  </div>
}

export function PhotoDiscussion({ directory, objectId, comments }: { directory: string; objectId: string; comments: AnnotationMark[] }) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const shell = useContext(ShellContext)
  const { t } = useAiwsText()
  const folder = shell?.activeSurface?.content_folder_id ?? ui.byId.get(directory)?.parent_id ?? 'data'
  const readOnly = useDirectReadOnly()
  const canReply = !readOnly && ui.annotate && commentsIn(store, folder)
  const id = directory + '/' + objectId
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  const body = drafts[id] ?? ''
  const [busy, setBusy] = useState(false)
  const scroll = useRef<HTMLDivElement>(null)
  const positions = useRef(new Map<string, number>())
  useLayoutEffect(() => {
    const box = scroll.current
    if (!box) return
    const restore = () => { box.scrollTop = positions.current.get(id) ?? box.scrollHeight }
    restore()
    const resize = new ResizeObserver(restore)
    resize.observe(box)
    return () => resize.disconnect()
  }, [id, comments.length])
  const submit = async () => {
    if (!canReply || busy || !body.trim()) return
    const op = annotationOp(store.core, store.outline.childrenOf(folder), folder, {
      target: { entity_id: directory }, range: { kind: photoRange, object_id: objectId }, label: t('aiworkspace.session.posts.title'),
    }, body.trim(), shell?.identity.guest ? readGuestName() : undefined)
    setBusy(true)
    try {
      const result = await store.submit({ editId: 'comment:' + id, label: t('aiworkspace.shell.annotations.save'), operations: [op] })
      if (result.status === 'accepted' || result.status === 'saved_locally') {
        setDrafts((prev) => prev[id] === body ? { ...prev, [id]: '' } : prev)
        positions.current.delete(id)
        if (scroll.current?.dataset.photo === id) scroll.current.scrollTop = scroll.current.scrollHeight
      }
    } finally { setBusy(false) }
  }
  if (!objectId || !ui.byId.get(directory)?.capabilities.includes('read')) return null
  return <section className="aiws-photo-discussion" data-testid="aiws-album-comments">
    <div className="aiws-photo-discussion-head">
      <StickyNote size={16} aria-hidden="true" />
      <strong>{t('aiworkspace.session.posts.title')}</strong>
      <span>{comments.length}</span>
    </div>
    <div className="aiws-thread-scroll" key={id} ref={scroll} role="log" data-photo={id} aria-label={t('aiworkspace.session.posts.title')}
      onScroll={({ currentTarget: el }) => {
        if (!el.clientHeight) return
        if (el.scrollHeight - el.scrollTop - el.clientHeight < 16) positions.current.delete(id)
        else positions.current.set(id, el.scrollTop)
      }}>
      {comments.map((note, i) => <Reply key={note.entityId} reply={note} Bubble={PhotoBubble} continued={i > 0 && who(comments[i - 1]) === who(note)} />)}
      {!comments.length && <small>{t('aiworkspace.shell.annotations.empty')}</small>}
    </div>
    {canReply && <form className="aiws-reply" onSubmit={(e) => { e.preventDefault(); void submit() }}>
      <MessageInput key={id} label={t('aiworkspace.shell.annotations.body')} placeholder={t('aiworkspace.session.posts.placeholder')}
        value={body} onChange={(text) => setDrafts((prev) => ({ ...prev, [id]: text }))} />
      <button type="submit" aria-label={t('aiworkspace.blocks.note.send')} data-testid="aiws-annotation-save" disabled={!body.trim() || busy}><Send size={18} /></button>
    </form>}
  </section>
}
