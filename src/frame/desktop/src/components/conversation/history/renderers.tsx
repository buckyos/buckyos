import { useI18n } from '../../../i18n/provider'
import { isActionMessage } from '../model/activity'
import { groupErrorText, messageActionErrorText } from '../model/groupNotice'
import { memo, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react'
import {
  AlertCircle,
  AtSign,
  Check,
  CheckCheck,
  Clock,
  Copy,
  Forward,
  Info,
  MoreHorizontal,
  Reply,
  SmilePlus,
  Trash2,
} from 'lucide-react'
import type { DID, ndn } from 'buckyos'
import { getMessageDeliveryStatus, getMessageMetaString, getMessageSenderName, getMessageStableId, messageVoice, type MessageDeliveryStatus, type MessageObject, type VoiceNote } from '../model/msgobj'
import { MessageAttachmentView } from '../media/MediaAttachment'
import { VoiceNoteView } from '../media/VoiceNote'
import { emojiOnlyCount } from '../input/emoji'
import { knownAttachmentKind } from '../media/objectCache'
import { getImageDimensions } from '../media/imageDimensions'
import { outgoingUpload } from '../model/outgoing'
import type { OutgoingUpload } from '../model/outgoing'
import { formatAttachmentSize } from '../input/attachmentDraft'
import { senderInk } from '../../../presentation/senderTone'
import { attachmentKindOf, attachmentMediaType, attachmentOfRef, isHttpUri, objectContextOf, type AttachmentKind, type MessageAttachment } from '../media/source'
import { ConversationMessageActionsContext } from './actions'
import { importableItems, importToAiws, useAiwsImportWay } from '../../aiwsImport'
import { copyText } from '../../delivery'
import { attachmentImportItems } from '../media/aiwsImport'
import { bodyTextClass, bubbleStyle, bubbleWidthClass, framelessStyle, rowClass, type MessageRenderContext } from './bubble'
import { registeredRenderers, type MessageRenderer } from './messageRenderers'
import { LinkifiedText, MessageMarkdown } from './MessageMarkdown'
import { LinkCards } from './LinkCards'
import { getObjectAccess } from './objectAccess'
import { displayedContent, effectiveContent, mentionsViewer, messageObjId, messageRelations, messageSummaryText, ownReactionId } from './relations'
import { MessageAgentWork } from '../worksessions/WorkSessionCards'
import { AgentQuestions } from './AgentQuestions'
import type { ConversationListItem } from './types'

const QUICK_REACTIONS = ['👍', '❤️', '😂', '🎉']
/** The emoji picker behind "Add reaction"; the quick ones come first. */
const REACTION_PALETTE = [...QUICK_REACTIONS, '👎', '😮', '😢', '😡', '🔥', '👏', '🙏', '✅', '❌', '👀', '💯', '🤔', '😅', '😍', '🥳', '🚀', '⭐', '💡', '🙌', '😎', '🤝', '☕', '🎯', '📌', '⏳', '❓', '❗', '🫡']

interface RecordContext {
  boxKind?: string
  direction?: string
  recipientState?: string
  delivery?: { overall?: string; per_target?: Array<{ target_did: string; state: string; attempts?: number; external_msg_id?: string; last_error?: { message: string; retryable?: boolean; duplicate_risk?: boolean } }> }
}

function getRecordContext(message: MessageObject): RecordContext | undefined {
  const value = message.ui_record
  return value && typeof value === 'object' ? value as RecordContext : undefined
}

/** A sender's name over their first bubble in a group, in the colour their picture has. */
function SenderName({ did, name }: { did: string; name: string }) {
  return <p className="mb-1 text-[13px] font-medium" style={{ color: senderInk(did) }}>{name}</p>
}

/**
 * One message row. In a group a peer's run ends with its sender's picture at
 * the bottom, beside the last bubble's square corner; the rest of the run
 * stays aligned above it.
 */
export function MessageRow({ message, isSelf, context, children }: { message: MessageObject; isSelf: boolean; context: MessageRenderContext; children: React.ReactNode }) {
  const { t } = useI18n()
  const { senderAvatar, openProfile } = useContext(ConversationMessageActionsContext)
  if (!context.isGroup || isSelf || !senderAvatar) return <div className={rowClass(isSelf, context.continued)}>{children}</div>
  const name = getMessageSenderName(message)
  const picture = context.endsRun ? senderAvatar(message.from, name) : null
  return (
    <div className={`${rowClass(false, context.continued)} gap-2`}>
      <div className="flex w-8 shrink-0 self-end" data-testid="message-avatar-slot">
        {picture && openProfile ? (
          <button type="button" className="mh-sender-avatar" onClick={() => openProfile(message.from, name)} aria-label={t('messagehub.message.openProfile', undefined, { name })} title={name} data-testid="message-avatar" data-did={message.from}>{picture}</button>
        ) : picture ? <span className="mh-sender-avatar" data-testid="message-avatar" data-did={message.from}>{picture}</span> : null}
      </div>
      <div className="flex min-w-0 flex-1 justify-start">{children}</div>
    </div>
  )
}

/** The chain a row is rendered with: the first renderer that answers wins. Hosts add theirs at the slots (`registerMessageRenderer`). */
const messageRenderers = (): readonly MessageRenderer[] => [
  message => isActionMessage(message) ? <ActionMessage message={message} /> : null,
  message => message.ui_unavailable === true ? <UnavailableMessage message={message} /> : null,
  ...registeredRenderers('notice'),
  (message, context) => messageRelations(message)?.redacted ? <RedactedMessage message={message} context={context} /> : null,
  ...registeredRenderers('card'),
  (message, context) => voiceOf(message, context.messageIndex) ? <VoiceMessage message={message} context={context} /> : null,
  (message, context) => hasAttachmentRefs(message) ? <AttachmentMessage message={message} context={context} /> : null,
  (message, context) => isBigEmoji(message) ? <BigEmojiMessage message={message} context={context} /> : null,
  (message, context) => isTextFormat(effectiveContent(message).format) ? <TextMessage message={message} context={context} /> : null,
  renderFallbackMessage,
]

export const ConversationListRow = memo(function ConversationListRow({
  item,
  isGroup,
  selfDid,
  continued = false,
  endsRun = true,
  peerMarkdown = false,
}: {
  item: ConversationListItem
  isGroup: boolean
  selfDid: DID
  continued?: boolean
  endsRun?: boolean
  peerMarkdown?: boolean
}) {
  if (item.kind === 'timestamp') return <DateSeparator date={item.date} />

  if (item.kind === 'status') {
    return (
      <div className="flex justify-center py-2">
        <span
          className="px-3 py-1 rounded-full text-xs"
          style={{
            background: 'color-mix(in srgb, var(--cp-text) 6%, transparent)',
            color: 'var(--cp-muted)',
          }}
        >
          {item.label}
        </span>
      </div>
    )
  }

  return (
    <>
      {messageRenderers().map((renderer) => renderer(item.data, { isGroup, selfDid, messageIndex: item.messageIndex, continued, endsRun, peerMarkdown })).find(Boolean)}
    </>
  )
})

ConversationListRow.displayName = 'ConversationListRow'

function isTextFormat(format: string | undefined): boolean {
  return format === undefined || format === 'text/plain' || format === 'text/markdown' || format === 'text/html'
}

const ACTIONS_IGNORED_TARGETS = 'a, button, input, textarea, select, summary, video, audio, [role="button"], [role="menu"], [role="menuitem"], [data-no-details]'

function useBubbleActions(message: MessageObject): React.HTMLAttributes<HTMLDivElement> & React.RefAttributes<HTMLDivElement> & { 'data-actions-open'?: boolean } {
  const { openDetails } = useContext(ConversationMessageActionsContext)
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLDivElement>(null)
  const close = useCallback(() => {
    setOpen(false)
    if (document.activeElement instanceof HTMLElement && root.current?.contains(document.activeElement)) document.activeElement.blur()
  }, [])
  useDismiss(open, root, close)
  if (!openDetails || !messageObjId(message)) return {}
  return {
    ref: root,
    tabIndex: 0,
    'data-actions-open': open || undefined,
    onClick: event => {
      if (event.defaultPrevented || (event.target as HTMLElement).closest(ACTIONS_IGNORED_TARGETS)) return
      if (window.getSelection()?.toString()) return
      setOpen(true)
    },
    onKeyDown: event => {
      if ((event.key !== 'Enter' && event.key !== ' ') || event.target !== event.currentTarget) return
      event.preventDefault()
      setOpen(true)
    },
  }
}

function TextMessage({ message, context }: { message: MessageObject; context: MessageRenderContext }) {
  const { isGroup, selfDid, continued, peerMarkdown } = context
  const actions = useBubbleActions(message)
  const format = effectiveContent(message).format ?? 'text/plain'
  const isSelf = message.from === selfDid
  const senderName = getMessageSenderName(message)
  const deliveryStatus = getMessageDeliveryStatus(message)
  const asMarkdown = format === 'text/markdown' || (peerMarkdown && !isSelf && format === 'text/plain')

  return (
    <MessageRow message={message} isSelf={isSelf} context={context}>
      <div
        className={`mh-bubble ${bubbleWidthClass} min-w-[80px]`}
        style={bubbleStyle(isSelf, continued)}
        data-testid="message-bubble"
        data-message-id={messageObjId(message)}
        {...actions}
      >
        {!isSelf && isGroup && !continued ? <SenderName did={message.from} name={senderName} /> : null}
        <ReplyQuote message={message} />
        {asMarkdown ? (
          <div className={bodyTextClass}><MessageMarkdown text={displayedContent(message)} /></div>
        ) : (
          <p className={`${bodyTextClass} whitespace-pre-wrap break-words`}>
            <LinkifiedText text={displayedContent(message)} />
          </p>
        )}
        <LinkCards text={displayedContent(message)} markdown={asMarkdown} />
        <MessageFooter message={message} isSelf={isSelf} deliveryStatus={deliveryStatus} selfDid={selfDid} />
      </div>
    </MessageRow>
  )
}

/** Nothing but one to three emoji: shown large on the canvas, without a bubble. */
function isBigEmoji(message: MessageObject): boolean {
  const content = effectiveContent(message)
  return isTextFormat(content.format) && !(content.refs?.length) && emojiOnlyCount(content.content ?? '') > 0
}

function BigEmojiMessage({ message, context }: { message: MessageObject; context: MessageRenderContext }) {
  const { isGroup, selfDid, continued } = context
  const actions = useBubbleActions(message)
  const isSelf = message.from === selfDid
  const text = displayedContent(message).trim()
  return (
    <MessageRow message={message} isSelf={isSelf} context={context}>
      <div className={`mh-bubble ${bubbleWidthClass} flex flex-col ${isSelf ? 'items-end' : 'items-start'}`} style={framelessStyle()} data-testid="message-emoji" data-message-id={messageObjId(message)} {...actions}>
        {!isSelf && isGroup && !continued ? <p className="mb-1 text-[13px] font-semibold" style={{ color: 'var(--cp-accent)' }}>{getMessageSenderName(message)}</p> : null}
        <ReplyQuote message={message} />
        <p className="mh-big-emoji" data-count={emojiOnlyCount(text)}>{text}</p>
        <div className="max-w-full">
          <MessageFooter message={message} isSelf={isSelf} deliveryStatus={getMessageDeliveryStatus(message)} selfDid={selfDid} frameless />
        </div>
      </div>
    </MessageRow>
  )
}

/** The voice note of a message (`MsgObject.voice`): its only `data_obj` ref, while no edit replaced the content. */
function voiceOf(message: MessageObject, messageIndex: number): { voice: VoiceNote; attachment: MessageAttachment & { objId: string } } | null {
  const voice = messageVoice(message)
  if (!voice || messageRelations(message)?.edited) return null
  const refs = (message.content.refs ?? []).filter(ref => ref.target.type === 'data_obj')
  if (refs.length !== 1) return null
  const attachment = attachmentOfRef(refs[0], `${getMessageStableId(message, messageIndex)}#0`, objectContextOf(message))
  return attachment?.objId ? { voice, attachment: { ...attachment, objId: attachment.objId } } : null
}

function VoiceMessage({ message, context }: { message: MessageObject; context: MessageRenderContext }) {
  const actions = useBubbleActions(message)
  const note = voiceOf(message, context.messageIndex)
  if (!note) return null
  const isSelf = message.from === context.selfDid
  const caption = displayedContent(message).trim()
  const upload = outgoingUpload(message)
  return (
    <MessageRow message={message} isSelf={isSelf} context={context}>
      <div className={`mh-bubble ${bubbleWidthClass} min-w-[200px]`} style={bubbleStyle(isSelf, context.continued)} data-testid="message-voice" data-message-id={messageObjId(message)} {...actions}>
        {!isSelf && context.isGroup && !context.continued ? <p className="mb-1 text-[13px] font-semibold" style={{ color: 'var(--cp-accent)' }}>{getMessageSenderName(message)}</p> : null}
        <ReplyQuote message={message} />
        <VoiceNoteView id={messageObjId(message) ?? note.attachment.id} source={note.attachment} voice={note.voice} isSelf={isSelf} />
        {upload ? <UploadProgress upload={upload} alignEnd={isSelf} /> : null}
        {caption ? <p className={`${bodyTextClass} mt-1.5 whitespace-pre-wrap break-words`}><LinkifiedText text={caption} /></p> : null}
        <MessageFooter message={message} isSelf={isSelf} deliveryStatus={getMessageDeliveryStatus(message)} selfDid={context.selfDid} />
      </div>
    </MessageRow>
  )
}

/** The quoted target of a `thread` message. */
function ReplyQuote({ message }: { message: MessageObject }) {
  const { t } = useI18n()
  const { displayName } = useContext(ConversationMessageActionsContext)
  const reply = messageRelations(message)?.replyTo
  if (!reply) return null
  const who = reply.found ? (reply.from ? displayName?.(reply.from) ?? reply.senderName ?? reply.from : '') : ''
  return <blockquote className="mb-1.5 border-l-2 pl-2 text-[12px] opacity-80" style={{ borderColor: 'currentColor' }} data-testid="reply-quote">
    {reply.found ? <><span className="font-semibold">{who}</span><span className="block truncate">{reply.content || t('messagehub.message.redacted')}</span></> : <span>{t('messagehub.message.replyUnavailable')}</span>}
  </blockquote>
}

/** Closes a popover on an outside pointer down or Escape. */
function useDismiss(open: boolean, root: React.RefObject<HTMLElement | null>, close: () => void) {
  useEffect(() => {
    if (!open) return
    const onPointer = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) close() }
    const onKey = (event: KeyboardEvent) => { if (event.key === 'Escape') close() }
    document.addEventListener('pointerdown', onPointer)
    document.addEventListener('keydown', onKey)
    return () => { document.removeEventListener('pointerdown', onPointer); document.removeEventListener('keydown', onKey) }
  }, [open, root, close])
}

/** Runs one message action. `failureText`: what to say when an action that does not go through the conversation fails. */
type ActionRunner = (operation: () => Promise<void> | void, failureText?: string) => void

/** Runs one message action and keeps the failure text of the last one. */
function useActionRunner() {
  const { t } = useI18n()
  const { isGroup = false } = useContext(ConversationMessageActionsContext)
  const [error, setError] = useState('')
  const run = useCallback<ActionRunner>((operation, failureText) => {
    setError('')
    void Promise.resolve(operation()).catch(failure => setError(failureText ?? messageActionErrorText(t, failure, isGroup)))
  }, [t, isGroup])
  return { run, error }
}

const popoverStyle: React.CSSProperties = { background: 'var(--cp-surface-opaque, var(--cp-surface))', border: '1px solid var(--cp-border)', color: 'var(--cp-text)' }

/** One emoji button that adds the viewer's reaction, or removes it when it is already theirs. */
function ReactionToggle({ message, selfDid, reactionKey, className, role, run, onDone }: { message: MessageObject; selfDid?: string; reactionKey: string; className?: string; role?: 'menuitem'; run: ActionRunner; onDone?: () => void }) {
  const { t } = useI18n()
  const { relations } = useContext(ConversationMessageActionsContext)
  const own = !!selfDid && !!ownReactionId(message, selfDid, reactionKey)
  const label = t(own ? 'messagehub.message.removeReaction' : 'messagehub.message.reactWith', undefined, { key: reactionKey })
  return <button type="button" role={role} className={className} aria-label={label} title={label} aria-pressed={own} data-reaction={reactionKey} onClick={() => { onDone?.(); run(() => own ? relations?.unreact(message, reactionKey) : relations?.react(message, reactionKey)) }}>{reactionKey}</button>
}

/** The emoji grid behind "Add reaction". */
function ReactionPicker({ message, selfDid, run, onDone }: { message: MessageObject; selfDid?: string; run: ActionRunner; onDone: () => void }) {
  const { t } = useI18n()
  return <div role="menu" className="mh-reaction-picker" aria-label={t('messagehub.message.addReaction')} data-testid="reaction-picker">
    {REACTION_PALETTE.map(key => <ReactionToggle key={key} message={message} selfDid={selfDid} reactionKey={key} role="menuitem" run={run} onDone={onDone} />)}
  </div>
}

/** Reaction counts under a bubble; the viewer's own are highlighted and a click toggles theirs. */
function ReactionChips({ message, isSelf, selfDid }: { message: MessageObject; isSelf: boolean; selfDid?: string }) {
  const { t } = useI18n()
  const { relations, displayName } = useContext(ConversationMessageActionsContext)
  const { run, error } = useActionRunner()
  const reactions = messageRelations(message)?.reactions ?? []
  if (reactions.length === 0) return null
  const canReact = relations?.capabilities(message).react ?? false
  const baseBg = isSelf ? 'color-mix(in srgb, var(--cp-message-self-text) 14%, transparent)' : 'color-mix(in srgb, var(--cp-text) 7%, transparent)'
  const ownBg = isSelf ? 'color-mix(in srgb, var(--cp-message-self-text) 28%, transparent)' : 'color-mix(in srgb, var(--cp-accent) 14%, transparent)'
  return <>
    <ul className="mt-1.5 flex flex-wrap gap-1" data-testid="reactions" aria-label={t('messagehub.message.reactions')}>
      {reactions.map(reaction => {
        const own = !!selfDid && !!reaction.messages[selfDid]
        const names = reaction.dids.map(did => displayName?.(did) ?? did).join(', ')
        return <li key={reaction.key}>
          <button type="button" disabled={!canReact} aria-pressed={own} title={t('messagehub.message.reactedBy', undefined, { names, key: reaction.key })} aria-label={`${reaction.key} ${reaction.dids.length} · ${names}`} onClick={() => run(() => own ? relations?.unreact(message, reaction.key) : relations?.react(message, reaction.key))} className="min-h-7 rounded-full px-2 text-[12px] tabular-nums disabled:cursor-default" style={{ background: own ? ownBg : baseBg, boxShadow: own ? `inset 0 0 0 1px ${isSelf ? 'var(--cp-message-self-text)' : 'var(--cp-accent)'}` : 'none' }} data-reaction={reaction.key} data-own={own || undefined}>{reaction.key} {reaction.dids.length}</button>
        </li>
      })}
    </ul>
    {error ? <p role="alert" className="mt-1 text-[11px]" style={{ color: 'var(--cp-danger)' }}>{error}</p> : null}
  </>
}

/**
 * `message`: an ordinary bubble. `card`: a notification card, which is neither
 * copied, forwarded nor pinned. `redacted`: a placeholder the viewer may only
 * remove from their own view.
 */
type ActionMode = 'message' | 'card' | 'redacted'

/** What the viewer may do with one message. */
function useMessageActionSet(message: MessageObject, mode: ActionMode) {
  const { relations, forward, remove, pin, openDetails } = useContext(ConversationMessageActionsContext)
  const can = mode === 'redacted' ? undefined : relations?.capabilities(message)
  const plain = mode === 'message'
  const sendable = plain && message.ui_delivery_status !== 'sending' && message.ui_delivery_status !== 'failed'
  // "Import to AI Workspace…" (TODO aiws-import-quick-entry §3): the message's attachments, read here (Q7)
  const aiwsWay = useAiwsImportWay()
  const importItems = useMemo(() => (sendable && aiwsWay ? importableItems(attachmentImportItems(message, 0), aiwsWay) : []), [sendable, aiwsWay, message])
  return {
    importAiws: importItems.length > 0 ? importItems : null,
    react: can?.react ?? false,
    reply: can?.reply ?? false,
    edit: can?.edit ?? false,
    redact: can?.redact ?? false,
    recall: can?.recall ?? false,
    copy: plain && (displayedContent(message).trim().length > 0 || ((effectiveContent(message).refs?.length ?? 0) > 0 && !messageVoice(message))),
    forward: sendable && !!forward,
    remove: !!remove,
    pin: sendable && !!pin && !!messageObjId(message),
    details: mode !== 'card' && !!openDetails && !!messageObjId(message),
  }
}

type ActionPopover = 'picker' | 'menu' | 'delete' | null

/** Reply / copy / forward / delete as icon buttons, shared by the hover bar and the touch menu. */
function MessageActionIcons({ message, mode, run, open, setOpen, buttonClass }: { message: MessageObject; mode: ActionMode; run: ActionRunner; open: ActionPopover; setOpen: (update: (value: ActionPopover) => ActionPopover) => void; buttonClass?: string }) {
  const { t } = useI18n()
  const { relations, forward, openDetails } = useContext(ConversationMessageActionsContext)
  const can = useMessageActionSet(message, mode)
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 1500)
    return () => clearTimeout(timer)
  }, [copied])
  const close = () => setOpen(() => null)
  const copyLabel = t(copied ? 'messagehub.message.copied' : 'messagehub.message.copy')
  return <>
    {can.reply ? <button type="button" className={buttonClass} aria-label={t('messagehub.message.reply')} title={t('messagehub.message.reply')} onClick={() => { close(); run(() => relations?.reply(message)) }} data-testid="message-reply"><Reply size={16} /></button> : null}
    {can.copy ? <button type="button" className={buttonClass} aria-label={copyLabel} title={copyLabel} onClick={() => run(async () => { await copyText(messageSummaryText(message)); setCopied(true) }, t('messagehub.message.copyFailed'))} data-testid="message-copy" data-copied={copied || undefined}>{copied ? <Check size={16} /> : <Copy size={16} />}</button> : null}
    {can.forward ? <button type="button" className={buttonClass} aria-label={t('messagehub.message.forward')} title={t('messagehub.message.forward')} onClick={() => { close(); forward?.(message) }} data-testid="message-forward"><Forward size={16} /></button> : null}
    {can.remove || can.redact ? <button type="button" className={buttonClass} aria-haspopup="menu" aria-expanded={open === 'delete'} aria-label={t('messagehub.message.deleteAction')} title={t('messagehub.message.deleteAction')} onClick={() => setOpen(value => value === 'delete' ? null : 'delete')} data-testid="message-delete"><Trash2 size={16} /></button> : null}
    {can.details ? <button type="button" className={buttonClass} aria-label={t('messagehub.message.details')} title={t('messagehub.message.details')} onClick={() => { close(); openDetails?.(message) }} data-testid="message-details"><Info size={16} /></button> : null}
  </>
}

const menuItemClass = 'flex min-h-9 w-full items-center px-3 text-left text-[13px] hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)]'

/**
 * The confirmation behind the delete icon. Deleting asks every participant to
 * delete the message (`redact`, honoured by their clients by default); where
 * the viewer may not ask, it only removes the message from their own view.
 */
function DeleteMenuItems({ message, mode, run, onDone }: { message: MessageObject; mode: ActionMode; run: ActionRunner; onDone: () => void }) {
  const { t } = useI18n()
  const { relations, remove } = useContext(ConversationMessageActionsContext)
  const can = useMessageActionSet(message, mode)
  const go = (operation: () => Promise<void> | void) => { onDone(); run(operation) }
  return <>
    {can.redact ? <button type="button" role="menuitem" className={`${menuItemClass} text-[color:var(--cp-danger)]`} onClick={() => go(() => relations?.redact(message))}>{t(can.recall ? 'messagehub.message.recall' : 'messagehub.message.delete')}</button>
      : can.remove ? <button type="button" role="menuitem" className={`${menuItemClass} text-[color:var(--cp-danger)]`} onClick={() => go(() => remove?.(message))}>{t('messagehub.message.deleteForMe')}</button> : null}
  </>
}

/** The less common actions behind "more": edit, pin, and importing the attachments into AI Workspace. */
function MoreMenuItems({ message, mode, run, onDone }: { message: MessageObject; mode: ActionMode; run: ActionRunner; onDone: () => void }) {
  const { t } = useI18n()
  const { relations, pin } = useContext(ConversationMessageActionsContext)
  const can = useMessageActionSet(message, mode)
  const go = (operation: () => Promise<void> | void) => { onDone(); run(operation) }
  const importItems = can.importAiws
  return <>
    {can.edit ? <button type="button" role="menuitem" className={menuItemClass} onClick={() => go(() => relations?.edit(message))}>{t('messagehub.message.edit')}</button> : null}
    {can.pin ? <button type="button" role="menuitem" className={menuItemClass} onClick={() => go(() => pin?.toggle(message))}>{t(pin?.isPinned(message) ? 'messagehub.message.unpin' : 'messagehub.message.pin')}</button> : null}
    {importItems ? <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onDone(); importToAiws(importItems) }} data-testid="message-import-aiws">{t('delivery.importAiws', 'Import to AI Workspace…')}</button> : null}
  </>
}

function MessageHoverBar({ message, isSelf, selfDid, mode }: { message: MessageObject; isSelf: boolean; selfDid?: string; mode: ActionMode }) {
  const { t } = useI18n()
  const [open, setOpen] = useState<ActionPopover>(null)
  const close = useCallback(() => setOpen(null), [])
  const root = useRef<HTMLDivElement>(null)
  useDismiss(open !== null, root, close)
  const { run, error } = useActionRunner()
  const can = useMessageActionSet(message, mode)
  const hasMore = can.edit || can.pin || !!can.importAiws
  if (!can.react && !can.reply && !can.copy && !can.forward && !can.remove && !can.redact && !can.details && !hasMore) return null
  const popoverClass = `absolute bottom-full z-30 mb-1 overflow-hidden rounded-xl shadow-lg ${isSelf ? 'right-0' : 'left-0'}`
  return <>
    <div ref={root} className="mh-hover-bar" data-side={isSelf ? 'self' : 'peer'} data-open={open !== null || undefined} data-testid="message-hover-bar" role="toolbar" aria-label={t('messagehub.message.actions')}>
      {can.react ? QUICK_REACTIONS.map(key => <ReactionToggle key={key} message={message} selfDid={selfDid} reactionKey={key} run={run} />) : null}
      {can.react ? <button type="button" aria-haspopup="menu" aria-expanded={open === 'picker'} aria-label={t('messagehub.message.addReaction')} title={t('messagehub.message.addReaction')} onClick={() => setOpen(value => value === 'picker' ? null : 'picker')} data-testid="add-reaction"><SmilePlus size={16} /></button> : null}
      {can.react ? <span className="mh-hover-divider" aria-hidden /> : null}
      <MessageActionIcons message={message} mode={mode} run={run} open={open} setOpen={setOpen} />
      {hasMore ? <button type="button" aria-haspopup="menu" aria-expanded={open === 'menu'} aria-label={t('messagehub.message.more')} title={t('messagehub.message.more')} onClick={() => setOpen(value => value === 'menu' ? null : 'menu')} data-testid="message-actions"><MoreHorizontal size={16} /></button> : null}
      {open === 'picker' ? <div className={popoverClass} style={popoverStyle}><ReactionPicker message={message} selfDid={selfDid} run={run} onDone={close} /></div> : null}
      {open === 'menu' ? <div role="menu" className={`${popoverClass} w-44 py-1`} style={popoverStyle} data-testid="message-actions-menu"><MoreMenuItems message={message} mode={mode} run={run} onDone={close} /></div> : null}
      {open === 'delete' ? <div role="menu" className={`${popoverClass} w-48 py-1`} style={popoverStyle} data-testid="message-delete-menu"><DeleteMenuItems message={message} mode={mode} run={run} onDone={close} /></div> : null}
    </div>
    {error ? <p role="alert" className="mt-1 text-[11px]" style={{ color: 'var(--cp-danger)' }}>{error}</p> : null}
  </>
}

/** The footer menu for touch devices (no hover): quick reactions, the action icons and the rest. */
function MessageActionsMenu({ message, isSelf, selfDid, mode, selfTone }: { message: MessageObject; isSelf: boolean; selfDid?: string; mode: ActionMode; selfTone: boolean }) {
  const { t } = useI18n()
  const [open, setOpen] = useState<ActionPopover>(null)
  const close = useCallback(() => setOpen(null), [])
  const root = useRef<HTMLDivElement>(null)
  useDismiss(open !== null, root, close)
  const { run, error } = useActionRunner()
  const can = useMessageActionSet(message, mode)
  const hasIcons = can.reply || can.copy || can.forward || can.remove || can.redact || can.details
  if (!can.react && !hasIcons && !can.edit && !can.pin && !can.importAiws) return null
  const quickClass = 'flex h-8 w-8 items-center justify-center rounded-full text-base hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)] aria-pressed:bg-[color:color-mix(in_srgb,var(--cp-accent)_14%,transparent)]'
  const iconClass = 'flex h-10 w-10 items-center justify-center rounded-full hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)]'
  const popoverClass = `absolute bottom-full z-30 mb-1 overflow-hidden rounded-xl shadow-lg ${isSelf ? 'right-0' : 'left-0'}`
  return <div ref={root} className="mh-footer-actions relative" data-testid="message-actions-touch">
    <button type="button" aria-haspopup="menu" aria-expanded={open !== null} aria-label={t('messagehub.message.actions')} title={t('messagehub.message.actions')} onClick={() => setOpen(value => value ? null : 'menu')} className="flex h-6 w-6 items-center justify-center rounded-full opacity-70 hover:opacity-100" style={{ color: selfTone ? 'var(--cp-message-self-meta)' : 'var(--cp-muted)' }}><MoreHorizontal size={14} /></button>
    {open === 'menu' ? <div role="menu" className={`${popoverClass} w-48 py-1`} style={popoverStyle}>
      {can.react ? <div className="flex items-center justify-around px-1 pb-1" role="group" aria-label={t('messagehub.message.react')}>{QUICK_REACTIONS.map(key => <ReactionToggle key={key} message={message} selfDid={selfDid} reactionKey={key} className={quickClass} role="menuitem" run={run} onDone={close} />)}</div> : null}
      {hasIcons ? <div className="flex items-center justify-around border-y px-1 py-0.5" style={{ borderColor: 'var(--cp-border)' }} role="group" aria-label={t('messagehub.message.actions')}><MessageActionIcons message={message} mode={mode} run={run} open={open} setOpen={setOpen} buttonClass={iconClass} /></div> : null}
      {can.react ? <button type="button" role="menuitem" className={menuItemClass} onClick={() => setOpen('picker')}>{t('messagehub.message.addReaction')}…</button> : null}
      <MoreMenuItems message={message} mode={mode} run={run} onDone={close} />
    </div> : null}
    {open === 'picker' ? <div className={popoverClass} style={popoverStyle}><ReactionPicker message={message} selfDid={selfDid} run={run} onDone={close} /></div> : null}
    {open === 'delete' ? <div role="menu" className={`${popoverClass} w-48 py-1`} style={popoverStyle} data-testid="message-delete-menu"><DeleteMenuItems message={message} mode={mode} run={run} onDone={close} /></div> : null}
    {error ? <p role="alert" className="mt-1 text-[11px]" style={{ color: 'var(--cp-danger)' }}>{error}</p> : null}
  </div>
}

/** Placeholder for a redacted (recalled or deleted) message. */
function RedactedMessage({ message, context }: { message: MessageObject; context: MessageRenderContext }) {
  const { t } = useI18n()
  const actions = useBubbleActions(message)
  const { displayName } = useContext(ConversationMessageActionsContext)
  const isSelf = message.from === context.selfDid
  const redacted = messageRelations(message)?.redacted
  const who = redacted?.by === message.from ? (isSelf ? t('messagehub.you') : displayName?.(message.from) ?? getMessageSenderName(message)) : displayName?.(redacted?.by ?? '') ?? redacted?.by ?? ''
  return <MessageRow message={message} isSelf={isSelf} context={context}>
    <div className={`mh-bubble ${bubbleWidthClass} min-w-[80px]`} style={{ ...bubbleStyle(isSelf, context.continued), opacity: 0.7 }} data-testid="message-redacted" {...actions}>
      <p className="text-[13px] italic">{t(redacted?.by === message.from ? 'messagehub.message.redacted' : 'messagehub.message.deletedBy', undefined, { name: who })}</p>
      <MessageFooter message={message} isSelf={isSelf} deliveryStatus={undefined} selfDid={context.selfDid} />
    </div>
  </MessageRow>
}

/**
 * `frameless`: the footer sits on the canvas (media without a bubble), so it
 * takes the canvas colours.
 */
export function MessageFooter({ message, isSelf, deliveryStatus, selfDid, frameless = false, mode = 'message' }: { message: MessageObject; isSelf: boolean; deliveryStatus?: MessageDeliveryStatus; selfDid?: string; frameless?: boolean; mode?: ActionMode }) {
  const { t } = useI18n()
  const { readReceipt, displayName } = useContext(ConversationMessageActionsContext)
  const record = getRecordContext(message)
  const failedTargets = record?.delivery?.per_target?.filter(target => target.state === 'FAILED' || target.state === 'DEAD') ?? []
  const pendingTargets = record?.delivery?.per_target?.filter(target => target.state === 'WAIT' || target.state === 'SENDING') ?? []
  const selfTone = isSelf && !frameless
  const metaColor = selfTone ? 'var(--cp-message-self-meta)' : 'var(--cp-muted)'
  const relations = messageRelations(message)
  const receipt = isSelf && !relations?.redacted ? readReceipt?.(message) ?? null : null
  const mentioned = !isSelf && !!selfDid && mentionsViewer(message, selfDid)
  return (
    <>
      <MessageHoverBar message={message} isSelf={isSelf} selfDid={selfDid} mode={relations?.redacted ? 'redacted' : mode} />
      {mode === 'message' && !relations?.redacted ? <MessageAgentWork message={message} selfDid={selfDid} /> : null}
      {mode === 'message' && !relations?.redacted && relations?.thread ? <AgentQuestions message={message} selfDid={selfDid} /> : null}
      <ReactionChips message={message} isSelf={selfTone} selfDid={selfDid} />
      <div className="mt-1 flex items-center justify-end gap-1">
        {record?.boxKind === 'REQUEST_BOX' ? <span className="mr-auto rounded-full px-1.5 text-[11px] leading-[18px]" data-testid="request-chip" style={{ background: 'color-mix(in srgb, var(--cp-warning) 16%, transparent)', color: 'color-mix(in srgb, var(--cp-warning) 70%, var(--cp-text))' }}>{t('messagehub.requestShort')}</span> : null}
        {mentioned ? <span className="mr-auto flex items-center gap-0.5 rounded-full px-1.5 text-[11px] leading-[18px]" data-testid="mention-badge" style={{ background: 'color-mix(in srgb, var(--cp-accent) 14%, transparent)', color: 'var(--cp-accent)' }}><AtSign size={11} aria-hidden />{t('messagehub.message.mentionsYou')}</span> : null}
        <MessageActionsMenu message={message} isSelf={isSelf} selfDid={selfDid} mode={relations?.redacted ? 'redacted' : mode} selfTone={selfTone} />
        {relations?.edited ? <span className="text-[11px]" data-testid="edited-marker" style={{ color: metaColor }} title={new Date(relations.edited.at).toLocaleString()}>{t('messagehub.message.edited')}</span> : null}
        <span
          className="text-[11px] tabular-nums"
          style={{
            color: metaColor,
          }}
        >
          {formatMessageTime(message.created_at_ms)}
        </span>
        {isSelf ? <MessageStatusIcon status={deliveryStatus} selfTone={selfTone} /> : null}
      </div>
      {isSelf && deliveryStatus === 'failed' && getMessageMetaString(message, 'ui_delivery_reason') ? <p role="alert" className="mt-0.5 text-right text-[11px]" data-testid="post-rejected" data-reason={getMessageMetaString(message, 'ui_delivery_reason')} style={{ color: metaColor }}>{t('messagehub.message.rejected')} · {groupErrorText(t, `rejected: ${getMessageMetaString(message, 'ui_delivery_reason')}`)}</p> : null}
      {receipt ? <p className="mt-0.5 text-right text-[11px]" data-testid="read-receipt" style={{ color: metaColor }} title={receipt.readers?.map(did => displayName?.(did) ?? did).join(', ')}>{t('messagehub.message.readBy', undefined, { count: receipt.count })}{receipt.readers?.length ? ` · ${receipt.readers.map(did => displayName?.(did) ?? did).join(', ')}` : ''}</p> : null}
      {isSelf && record?.delivery && (failedTargets.length > 0 || record.delivery.overall === 'partial_failed') ? (
        <div className="mt-1 text-[11px]" data-testid="delivery-failure" style={{ color: metaColor }}>
          <p role="note">{t(record.delivery.overall === 'partial_failed' ? 'messagehub.delivery.partialFailed' : 'messagehub.delivery.failed')} · {t('messagehub.delivery.failedHint', undefined, { count: Math.max(1, failedTargets.length) })}</p>
          {record.delivery.overall === 'failed' && failedTargets.length === (record.delivery.per_target?.length ?? 0) ? <ResendButton message={message} /> : null}
          <details className="mt-1 text-[10px]" data-testid="delivery-details">
            <summary className="cursor-pointer">{t('messagehub.delivery.technical')}</summary>
            <ul className="mt-1 space-y-0.5 break-all">
              {(record.delivery.per_target ?? []).map(target => (
                <li key={target.target_did}>{target.target_did} · {target.state}{target.attempts ? ` · ${t('messagehub.delivery.attempts', undefined, { count: target.attempts })}` : ''}{target.last_error ? ` · ${target.last_error.message}${target.last_error.retryable ? ` (${t('messagehub.delivery.retryable')})` : ''}${target.last_error.duplicate_risk ? ` (${t('messagehub.delivery.duplicateRisk')})` : ''}` : ''}</li>
              ))}
            </ul>
            {pendingTargets.length > 0 ? <p className="mt-1">{t('messagehub.delivery.pending', undefined, { count: pendingTargets.length })}</p> : null}
          </details>
        </div>
      ) : null}
    </>
  )
}

function ResendButton({ message }: { message: MessageObject }) {
  const { t } = useI18n()
  const { resend } = useContext(ConversationMessageActionsContext)
  const [state, setState] = useState<'idle' | 'pending' | 'failed'>('idle')
  if (!resend) return null
  const run = () => {
    setState('pending')
    void resend(message).then(() => setState('idle'), () => setState('failed'))
  }
  return (
    <div className="mt-1 flex flex-wrap items-center gap-2">
      <button type="button" className="min-h-8 rounded-lg border border-current px-2 text-[11px] font-medium disabled:opacity-50" disabled={state === 'pending'} onClick={run} data-testid="message-resend">{t('messagehub.resend')}</button>
      {state === 'failed' ? <span role="alert">{t('messagehub.resendFailed')}</span> : null}
    </div>
  )
}

function UnavailableMessage({ message }: { message: MessageObject }) {
  const { t } = useI18n()
  const record = getRecordContext(message)
  return (
    <div className="mx-auto my-2 max-w-xl rounded-lg px-3 py-2 text-center text-xs" data-testid="message-unavailable" style={{ background: 'color-mix(in srgb, var(--cp-danger) 8%, transparent)', color: 'var(--cp-muted)' }}>
      {t('messagehub.messageUnavailable')} · {formatMessageTime(message.created_at_ms)}{record?.boxKind ? ` · ${record.boxKind}` : ''}
    </div>
  )
}

function hasAttachmentRefs(message: MessageObject): boolean {
  const hasAccess = getObjectAccess() !== null
  return (effectiveContent(message).refs ?? []).some(ref => {
    if (ref.target.type !== 'data_obj') return false
    const uri = ref.target.uri_hint?.trim()
    return uri && isHttpUri(uri) ? isLikelyImageUri(uri) : hasAccess
  })
}

function isLikelyImageUri(uri: string): boolean {
  try {
    return /\.(avif|bmp|gif|jpe?g|png|svg|webp)$/i.test(new URL(uri).pathname)
  } catch {
    return false
  }
}

const isMediaKind = (kind: AttachmentKind | null | undefined) => kind === 'image' || kind === 'video'

function isMediaRef(item: ndn.RefItem, id: string, context: string | undefined): boolean {
  const attachment = attachmentOfRef(item, id, context)
  if (!attachment) return false
  if (attachment.uri || getImageDimensions(attachment)) return true
  return isMediaKind(knownAttachmentKind(attachment) ?? attachmentKindOf(attachmentMediaType(undefined, attachment.label), attachment.label))
}

function AttachmentMessage({ message, context }: { message: MessageObject; context: MessageRenderContext }) {
  const isSelf = message.from === context.selfDid
  const senderName = getMessageSenderName(message)
  const deliveryStatus = getMessageDeliveryStatus(message)
  const actions = useBubbleActions(message)
  const caption = displayedContent(message).trim()
  const format = effectiveContent(message).format
  const captionBody = format === 'text/markdown' || (context.peerMarkdown && !isSelf && (format ?? 'text/plain') === 'text/plain') ? <div className="whitespace-normal"><MessageMarkdown text={caption} /></div> : <LinkifiedText text={caption} />
  const messageId = getMessageStableId(message, context.messageIndex)
  const objectContext = objectContextOf(message)
  // An edit may replace a ref in the same slot. Its predecessor's type belongs to the old target.
  const refs = (effectiveContent(message).refs ?? []).map((item, index) => ({
    item, id: `${messageId}#${index}`, refKey: JSON.stringify([index, item.target, item.label]),
  }))
  // Resolve the layout from cached metadata or the filename until describe answers.
  const [resolved, setResolved] = useState<Record<string, AttachmentKind>>({})
  const reportKind = useCallback((refKey: string, kind: AttachmentKind) => setResolved(previous => previous[refKey] === kind ? previous : { ...previous, [refKey]: kind }), [])
  // Pictures and videos stand on the canvas: a coloured bubble around them only frames them.
  const frameless = refs.length > 0 && refs.every(({ item, id, refKey }) => resolved[refKey]
    ? isMediaKind(resolved[refKey])
    : isMediaRef(item, id, objectContext))
  const sender = !isSelf && context.isGroup && !context.continued ? <SenderName did={message.from} name={senderName} /> : null
  const items = refs.map(ref => <MessageRef key={ref.refKey} {...ref} objectContext={objectContext} isSelf={isSelf && !frameless} onKind={reportKind} />)
  const upload = outgoingUpload(message)
  const progress = upload ? <UploadProgress upload={upload} alignEnd={isSelf} /> : null
  if (frameless) {
    return (
      <MessageRow message={message} isSelf={isSelf} context={context}>
        <div className={`mh-bubble ${bubbleWidthClass} flex min-w-[160px] flex-col ${isSelf ? 'items-end' : 'items-start'}`} style={framelessStyle()} data-testid="message-media" data-message-id={messageObjId(message)} {...actions}>
          {sender}
          <ReplyQuote message={message} />
          <div className={`flex max-w-full flex-col gap-2 ${isSelf ? 'items-end' : 'items-start'}`} style={upload ? { opacity: 0.7 } : undefined} data-no-details>{items}</div>
          {progress}
          {caption.length > 0 ? <div className={`${bodyTextClass} mt-1.5 max-w-full whitespace-pre-wrap break-words`} style={bubbleStyle(isSelf, true)} data-testid="message-media-caption">{captionBody}</div> : null}
          <div className="max-w-full">
            <MessageFooter message={message} isSelf={isSelf} deliveryStatus={deliveryStatus} selfDid={context.selfDid} frameless />
          </div>
        </div>
      </MessageRow>
    )
  }
  return (
    <MessageRow message={message} isSelf={isSelf} context={context}>
      <div
        className={`mh-bubble ${bubbleWidthClass} min-w-[160px]`}
        style={bubbleStyle(isSelf, context.continued)}
        data-testid="message-attachments"
        data-message-id={messageObjId(message)}
        {...actions}
      >
        {sender}
        <ReplyQuote message={message} />
        {/* The text first, the files it comes with under it. */}
        {caption.length > 0 ? <div className={`${bodyTextClass} whitespace-pre-wrap break-words`} data-testid="message-attachments-text">{captionBody}</div> : null}
        <div className={`flex flex-col gap-2 ${caption.length > 0 ? 'mt-2' : ''}`} data-no-details>{items}</div>
        {progress}
        <MessageFooter message={message} isSelf={isSelf} deliveryStatus={deliveryStatus} selfDid={context.selfDid} />
      </div>
    </MessageRow>
  )
}

function UploadProgress({ upload, alignEnd }: { upload: OutgoingUpload; alignEnd: boolean }) {
  const { t } = useI18n()
  const percent = upload.phase === 'uploading' && upload.total > 0 ? Math.min(100, Math.round((upload.loaded / upload.total) * 100)) : undefined
  const text = upload.phase === 'uploading'
    ? t('messagehub.upload.uploading', undefined, { percent: percent ?? 0, loaded: formatAttachmentSize(upload.loaded), total: formatAttachmentSize(upload.total) })
    : t(`messagehub.upload.${upload.phase}`)
  return (
    <div className="mt-1.5 flex w-full min-w-[160px] max-w-[320px] flex-col gap-1" role="status" data-testid="upload-progress" data-phase={upload.phase} data-percent={percent}>
      <div className="h-1 overflow-hidden rounded-full" style={{ background: 'color-mix(in srgb, currentColor 16%, transparent)' }}>
        <div className={`h-full rounded-full transition-[width] duration-300 ${percent === undefined && upload.phase === 'preparing' ? 'w-1/3 animate-pulse' : ''}`} style={{ background: 'var(--cp-accent)', ...(percent !== undefined ? { width: `${percent}%` } : upload.phase === 'queued' ? { width: 0 } : {}) }} />
      </div>
      <span className={`text-[11px] tabular-nums opacity-75 ${alignEnd ? 'text-right' : ''}`}>{text}</span>
    </div>
  )
}

function MessageRef({ item, id, objectContext, isSelf, refKey, onKind }: { item: ndn.RefItem; id: string; objectContext: string | undefined; isSelf: boolean; refKey: string; onKind: (refKey: string, kind: AttachmentKind) => void }) {
  const target = item.target
  const report = useCallback((kind: AttachmentKind) => onKind(refKey, kind), [onKind, refKey])
  if (target.type === 'service_did') {
    return <span className="text-xs break-all" data-testid="attachment-service">{item.label ? `${item.label} · ` : ''}{target.did} · {item.role}</span>
  }
  const attachment = attachmentOfRef(item, id, objectContext)
  if (attachment) return <MessageAttachmentView attachment={attachment} isSelf={isSelf} onKind={report} />
  const uri = target.uri_hint?.trim()
  if (uri && isHttpUri(uri)) {
    return <a href={uri} target="_blank" rel="noreferrer noopener" className="text-sm break-all underline underline-offset-2" style={{ color: isSelf ? 'var(--cp-message-self-link)' : 'var(--cp-accent)' }}>{item.label ?? uri}</a>
  }
  return <span className="text-xs break-all">{item.label ?? target.obj_id}</span>
}

function renderFallbackMessage(
  message: MessageObject,
  context: MessageRenderContext,
) {
  const { selfDid, continued } = context
  const isSelf = message.from === selfDid

  return (
    <MessageRow
      message={message}
      isSelf={isSelf}
      context={context}
      key={`${message.from}:${message.created_at_ms}:fallback`}
    >
      <div
        className={`${bubbleWidthClass} min-w-[120px]`}
        style={{ ...bubbleStyle(false, continued), borderRadius: '18px' }}
      >
        <p className="text-xs font-semibold mb-1" style={{ color: 'var(--cp-muted)' }}>
          {effectiveContent(message).format ?? 'unknown content'}
        </p>
        <pre className="text-xs whitespace-pre-wrap break-words leading-relaxed">
          {displayedContent(message)}
        </pre>
      </div>
    </MessageRow>
  )
}

function MessageStatusIcon({
  status,
  selfTone,
}: {
  status?: MessageDeliveryStatus
  selfTone: boolean
}) {
  const { t } = useI18n()
  const pendingColor = selfTone ? 'var(--cp-message-self-meta)' : 'var(--cp-muted)'
  const readColor = selfTone ? 'var(--cp-message-self-text)' : 'var(--cp-accent)'
  let icon: React.ReactNode
  switch (status) {
    case 'sending':
      icon = <Clock size={14} style={{ color: pendingColor }} aria-hidden />
      break
    case 'sent':
      icon = <Check size={14} style={{ color: pendingColor }} aria-hidden />
      break
    case 'delivered':
      icon = <CheckCheck size={14} style={{ color: pendingColor }} aria-hidden />
      break
    case 'read':
      icon = <CheckCheck size={14} style={{ color: readColor }} aria-hidden />
      break
    case 'failed':
      icon = <AlertCircle size={14} style={{ color: 'var(--cp-danger)' }} aria-hidden />
      break
    default:
      return null
  }
  // A labelled image rather than a live region: the state is read with the
  // bubble, not announced again every time it changes.
  const label = t(`messagehub.deliveryStatus.${status}`)
  return <span role="img" aria-label={label} title={label} className="inline-flex" data-testid="delivery-status" data-status={status}>{icon}</span>
}

function formatMessageTime(ts: number): string {
  return new Date(ts).toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
  })
}

/**
 * A break in the timeline: a new day, or a pause of half an hour or more on the same day.
 * It carries the time too, so two breaks on one day do not both read "Today".
 */
function DateSeparator({ date }: { date: Date }) {
  const { t } = useI18n()
  const today = new Date()
  const yesterday = new Date()
  yesterday.setDate(yesterday.getDate() - 1)
  const day = date.toDateString() === today.toDateString()
    ? t('messagehub.date.today', 'Today')
    : date.toDateString() === yesterday.toDateString()
      ? t('messagehub.date.yesterday', 'Yesterday')
      : date.toLocaleDateString(undefined, {
        month: 'short',
        day: 'numeric',
        year: date.getFullYear() !== today.getFullYear() ? 'numeric' : undefined,
      })
  return (
    <div className="flex justify-center py-4">
      <span className="text-xs tabular-nums" style={{ color: 'var(--cp-muted)' }}>
        {day} {formatMessageTime(date.getTime())}
      </span>
    </div>
  )
}

const knownActions = new Set([
  'entity.member_joined', 'entity.member_left', 'entity.member_left_with_owner', 'entity.member_removed', 'session.title_changed', 'session.member_state_changed', 'session.shared_state_changed',
  'entity.group_created', 'entity.member_invited', 'entity.invite_revoked', 'entity.invite_expired', 'entity.member_requested', 'entity.member_rejected', 'entity.member_role_changed',
  'entity.owner_changed', 'entity.group_archived', 'entity.group_deleted', 'entity.config_changed', 'session.created', 'session.archived', 'session.deleted',
  'entity.moderation_changed', 'entity.invite_link_created', 'entity.invite_link_revoked', 'session.member_added', 'session.member_removed', 'session.member_left', 'session.guest_invited', 'session.rules_changed',
])

function ActionMessage({ message }: { message: MessageObject }) {
  const { t } = useI18n()
  const { displayName } = useContext(ConversationMessageActionsContext)
  const data = message.content.machine?.data
  let summary = message.content.content || t('messagehub.action.unknown')
  if (data?.schema_version === 1 && typeof data.action === 'string') {
    const actor = typeof data.actor_did === 'string' ? displayName?.(data.actor_did) ?? data.actor_did : t('messagehub.action.unknownActor')
    const subject = typeof data.subject_did === 'string' ? displayName?.(data.subject_did) ?? data.subject_did : t('messagehub.action.unknownMember')
    if (knownActions.has(data.action)) summary = t(`messagehub.action.${data.action}`, undefined, { actor, subject })
  } else if (data?.schema_version !== 1) summary = `${t('messagehub.action.unsupported')} · ${summary}`
  return <div data-testid="action-message" className="mx-auto my-2 max-w-xl rounded-lg bg-[color:color-mix(in_srgb,var(--cp-text)_5%,transparent)] px-3 py-2 text-center text-xs text-[color:var(--cp-muted)] break-words">{summary}</div>
}

/** What a row shows for content nothing else renders; host renderers fall back to it. */
export function FallbackMessage({ message, context }: { message: MessageObject; context: MessageRenderContext }) {
  return renderFallbackMessage(message, context)
}
