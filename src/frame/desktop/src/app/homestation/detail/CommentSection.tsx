import { zodResolver } from '@hookform/resolvers/zod'
import { ChevronDown, ChevronRight, History, Lock, MessageCircle } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useForm } from 'react-hook-form'
import useSWR from 'swr'
import { PostText } from '../card/PostText'
import { useI18n } from '../../../i18n/provider'
import { VerificationBadge } from '../card/parts'
import { formatCount, formatDateTime, formatTimeAgo, viewLabel } from '../datamodel/format'
import { commentInputSchema, type CommentInput } from '../datamodel/inputs'
import type { CardView, CommentView, StatsViewKey } from '../datamodel/types'
import type { CommentTypeFilter, HomeStationStore } from '../store/types'
import { useHsNav } from '../navContext'
import { useHomeStationStore, useNow, useStoreRevalidate, useStoreSelector } from '../store/context'
import type { Did } from '../protocol/feed'
import { unseenMentions } from '../publish/audience'
import { UnseenMentionsNote } from '../publish/dialogs'
import { useRequireTerms } from '../terms/useTerms'
import { EmojiPickerButton } from '../ui/EmojiPickerButton'
import { MentionTextarea } from '../ui/MentionTextarea'
import { mentionsInText, type MentionPick } from '../ui/mentions'
import { Avatar, EmptyState, ErrorState, ListSkeleton } from '../ui/primitives'
import { useToast } from '../ui/toastContext'

const selectCollector = (store: HomeStationStore) => store.peekCollector()
const selectOwner = (store: HomeStationStore) => store.peekIdentity(store.owner)

/** `openVersion`: the reader holds the version an old comment was written on, or its author provides it (E4). */
function CommentRow({ comment, view, openVersion, selected }: { selected?: boolean; comment: CommentView; view: StatsViewKey; openVersion?: () => void }) {
  const { t } = useI18n()
  const now = useNow()
  const [open, setOpen] = useState(false)
  const text = comment.item.object.content?.text
  const kindLabel = comment.commentType === 'like' ? t('homestation.action.liked', 'liked') : comment.commentType === 'repost' ? t('homestation.action.reposted', 'reposted') : comment.commentType === 'quote' ? t('homestation.action.quoted', 'quoted') : null
  const pathLabel = (kind: CommentView['sourcePaths'][number]['kind'], label: string) => ({
    author_list: t('homestation.comments.pathAuthor', 'Author’s list ({{name}})', { name: label }),
    collector: t('homestation.comments.pathCollector', 'Collector {{name}}', { name: label }),
    push: t('homestation.comments.pathPush', 'Delivered to your HomeStation by {{name}}', { name: label }),
    participant: t('homestation.comments.pathSelf', 'Published by you'),
  })[kind]
  const row = useRef<HTMLLIElement>(null)
  useEffect(() => { if (selected) row.current?.scrollIntoView({ block: 'center' }) }, [selected])
  return (
    <li ref={row} style={selected ? { outline: '2px solid var(--cp-accent)', outlineOffset: '-2px' } : undefined} className="hs-card hs-card-row" data-testid="hs-comment-row" data-old-version={comment.onOldVersion ? 'true' : 'false'}>
      <Avatar identity={comment.item.publisher} size={36} />
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-x-2 text-[15px] leading-[22px]">
          <span className="inline-flex min-w-0 items-center gap-1">
            <span className="truncate font-semibold">{comment.item.publisher.name}</span>
            <VerificationBadge verification={comment.item.verification} />
          </span>
          {kindLabel ? <span style={{ color: 'var(--cp-muted)' }}>{kindLabel}</span> : null}
          <span className="tabular-nums" style={{ color: 'var(--cp-muted)' }}>{formatTimeAgo(t, comment.item.createdAt, now)}</span>
          {comment.onOldVersion ? (openVersion
            ? <button type="button" className="hs-badge is-warning" onClick={openVersion} title={t('homestation.comments.openVersion', 'Open the version it was written on')} data-testid="hs-old-version" data-openable="true"><History size={14} />{t('homestation.comments.onVersion', 'On version {{n}}', { n: comment.targetVersion })}</button>
            : <span className="hs-badge is-warning" title={t('homestation.comments.versionNotHeld', 'Your HomeStation doesn’t hold that version and its author no longer provides it.')} data-testid="hs-old-version" data-openable="false"><History size={14} />{t('homestation.comments.onVersion', 'On version {{n}}', { n: comment.targetVersion })}</span>) : null}
          {comment.item.audience.restricted ? <span className="hs-badge"><Lock size={12} />{t('homestation.comments.authorOnly', 'Visible to the author only')}</span> : null}
        </div>
        {text ? <PostText object={comment.item.object} text={text} className="hs-post-text mt-1 whitespace-pre-line" /> : null}
        {view === 'local' && !comment.listedByAuthor ? (
          <p className="mt-1 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }} data-testid="hs-not-in-author-view">{t('homestation.comments.notInAuthorView', 'The author’s view doesn’t list this comment right now.')}</p>
        ) : null}
        <button type="button" className="mt-1 inline-flex items-center gap-1 text-[13px] leading-5 hover:text-[color:var(--cp-text)]" style={{ color: 'var(--cp-muted)' }} aria-expanded={open} onClick={() => setOpen(value => !value)}>
          {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          {t('homestation.comments.where', 'Where this came from')}
        </button>
        {open ? (
          <ul className="mt-1 space-y-1 pl-4 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }} data-testid="hs-comment-paths">
            {comment.sourcePaths.map(path => <li key={`${path.kind}-${path.label}`}>{pathLabel(path.kind, path.label)}</li>)}
          </ul>
        ) : null}
      </div>
    </li>
  )
}

function CommentComposer({ view }: { view: CardView }) {
  const { t } = useI18n()
  const owner = useStoreSelector(selectOwner)
  const store = useHomeStationStore()
  const toast = useToast()
  const nav = useHsNav()
  const requireTerms = useRequireTerms()
  const form = useForm<CommentInput>({ resolver: zodResolver(commentInputSchema), defaultValues: { text: '' } })
  const textField = form.register('text')
  const [picked, setPicked] = useState<MentionPick[]>([])
  const [dropped, setDropped] = useState<Did[]>([])
  const [unseen, setUnseen] = useState<Did[]>([])
  const restricted = view.item.audience.restricted
  const error = form.formState.errors.text?.message
  const submit = form.handleSubmit(async values => {
    const mentions = mentionsInText(values.text, picked).filter(did => !dropped.includes(did))
    // a comment on a restricted post goes to its author only; otherwise it has the default audience
    const audience = restricted && view.item.publisher.did ? { kind: 'dids' as const, dids: [view.item.publisher.did] } : store.peekSettings().defaultAudience
    const missing = unseenMentions(audience, mentions, store.peekGroups(), store.owner)
    if (missing.length) {
      setUnseen(missing)
      return
    }
    if (!await requireTerms()) return
    const result = await store.comment(view.item.objId, values.text, mentions)
    form.reset({ text: '' })
    setPicked([])
    setDropped([])
    toast({
      text: result.audience.kind === 'dids'
        ? t('homestation.comments.postedAuthorOnly', 'Comment published to the author only. It won’t appear on your public homepage.')
        : t('homestation.comments.posted', 'Comment published. It’s in My publications.'),
      tone: 'success',
      action: { label: t('homestation.toast.viewPublished', 'View'), onClick: () => nav.navigate({ name: 'published' }, { reset: true }) },
    })
  })
  return (
    <form className="mt-4" onSubmit={submit} data-testid="hs-comment-form">
      {restricted ? (
        <p className="hs-note mb-3" data-testid="hs-comment-restricted">
          <Lock size={14} />
          {t('homestation.comments.restrictedNote', 'This post has a restricted audience. Your comment goes only to its author and stays off your public homepage.')}
        </p>
      ) : null}
      <div className="flex items-start gap-3">
        <Avatar identity={owner} size={36} />
        <div className="min-w-0 flex-1">
          <MentionTextarea
            field={textField}
            onMention={person => setPicked(current => [...current.filter(entry => entry.did !== person.did), person])}
            rows={2}
            className="block w-full resize-none bg-transparent py-[7px] text-[15px] leading-[22px] outline-none placeholder:text-[color:var(--cp-muted)]"
            placeholder={t('homestation.comments.placeholder', 'Write a comment — it’s published as your own post')}
            aria-label={t('homestation.comments.placeholder', 'Write a comment — it’s published as your own post')}
          />
          <div className="-ml-2">
            <EmojiPickerButton field={textField} disabled={form.formState.isSubmitting} testId="hs-comment-emoji" />
          </div>
        </div>
        <button type="submit" className="hs-btn is-primary is-small mt-0.5" disabled={form.formState.isSubmitting} data-testid="hs-comment-submit">
          {t('homestation.comments.submit', 'Comment')}
        </button>
      </div>
      {error ? <p className="mt-1 pl-12 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t(error, 'Write something first.')}</p> : null}
      {unseen.length ? (
        <UnseenMentionsNote
          names={unseen.map(did => store.peekIdentity(did).name)}
          canAdd={false}
          onRemove={() => {
            setDropped(current => [...current, ...unseen])
            setUnseen([])
          }}
        />
      ) : null}
    </form>
  )
}

export function CommentSection({ view: card }: { view: CardView }) {
  const { t, locale } = useI18n()
  const store = useHomeStationStore()
  const nav = useHsNav()
  const collector = useStoreSelector(selectCollector)
  const owner = nav.perspective === 'owner'
  const [view, setView] = useState<StatsViewKey>(owner ? 'local' : 'author')
  const [type, setType] = useState<CommentTypeFilter>('text')
  const objId = card.item.objId
  const swr = useSWR(['hs-comments', store.id, objId, view, type], () => store.listComments(objId, { view, type }), { revalidateOnFocus: false, shouldRetryOnError: false })
  const { mutate } = swr
  const revalidate = useCallback(() => void mutate(), [mutate])
  useStoreRevalidate(['comments'], revalidate)
  const data = swr.data
  const target = nav.page.name === 'detail' ? nav.page.comment : undefined
  const current = data?.comments.filter(comment => !comment.onOldVersion) ?? []
  const older = data?.comments.filter(comment => comment.onOldVersion) ?? []
  const versions = useSWR(older.length > 0 ? ['hs-versions', store.id, objId] : null, () => store.listVersions(objId), { revalidateOnFocus: false, shouldRetryOnError: false })
  const known = new Set(versions.data?.map(version => version.objId))
  const views: StatsViewKey[] = owner ? ['local', 'author', ...(collector ? [`collector:${collector.id}` as const] : [])] : ['author']
  const types: { id: CommentTypeFilter; label: string }[] = [
    { id: 'text', label: t('homestation.comments.typeText', 'Comments') },
    { id: 'like', label: t('homestation.comments.typeLike', 'Likes') },
    { id: 'repost', label: t('homestation.comments.typeRepost', 'Reposts') },
    { id: 'quote', label: t('homestation.comments.typeQuote', 'Quotes') },
  ]
  const stats = data?.stats
  const collectorName = collector?.name ?? ''

  return (
    <section className="mt-2" aria-label={t('homestation.comments.title', 'Comments and interactions')} data-testid="hs-comments">
      <div className={nav.isDesktop ? 'hs-tabs hs-scroll-x overflow-x-auto px-3' : 'hs-tabs hs-scroll-x overflow-x-auto px-1'} role="tablist" aria-label={t('homestation.comments.typeLabel', 'Interaction type')} style={{ borderTop: '1px solid var(--hs-line)' }}>
        {types.map(entry => (
          <button key={entry.id} type="button" role="tab" aria-selected={type === entry.id} className="hs-tab" data-testid={`hs-comment-type-${entry.id}`} onClick={() => setType(entry.id)}>
            {entry.label}
          </button>
        ))}
      </div>
      <div className={nav.isDesktop ? 'px-6 pb-2 pt-4' : 'px-4 pb-2 pt-4'}>
        {views.length > 1 ? (
          <div className="hs-scroll-x flex gap-2 overflow-x-auto" role="radiogroup" aria-label={t('homestation.comments.viewLabel', 'Comment view')}>
            {views.map(entry => (
              <button key={entry} type="button" role="radio" aria-checked={view === entry} className="hs-chip" data-testid={`hs-comment-view-${entry.split(':')[0]}`} onClick={() => setView(entry)}>
                {viewLabel(t, entry, collectorName)}
              </button>
            ))}
          </div>
        ) : null}
        <p className="hs-section-note">
          {view === 'local'
            ? t('homestation.comments.localHint', 'Merged from the author’s list, collectors and deliveries you received. It is your local result, not every comment in the network.')
            : view === 'author'
              ? t('homestation.comments.authorHint', 'What the author chose to list. The author can organize this view but not what others keep.')
              : t('homestation.comments.collectorHint', 'What this independent collector has gathered so far; coverage differs from the author’s view.')}
        </p>
        {stats ? (
          <p className="hs-meta mt-2 tabular-nums" data-testid="hs-stats-scope">
            <span>{t('homestation.stats.summary', '{{likes}} likes · {{comments}} comments · {{reposts}} reposts · {{quotes}} quotes', { likes: formatCount(stats.likes), comments: formatCount(stats.textComments), reposts: formatCount(stats.reposts), quotes: formatCount(stats.quotes) })}</span>
            <span>{t('homestation.stats.asOf', 'as of {{time}}', { time: formatDateTime(stats.asOf, locale) })}</span>
            {stats.sync === 'partial' ? <span className="hs-badge is-warning">{t('homestation.stats.partial', 'Partial sync')}</span> : null}
            {stats.claimed?.likes ? <span>{t('homestation.stats.claimedBy', '{{name}} claims {{n}} likes (unverified)', { name: stats.claimed.source, n: formatCount(stats.claimed.likes) })}</span> : null}
          </p>
        ) : null}
        {owner ? <CommentComposer view={card} /> : null}
      </div>
      {swr.isLoading ? <ListSkeleton rows={2} /> : null}
      {swr.error ? <ErrorState onRetry={revalidate} /> : null}
      {data && data.comments.length === 0 ? <EmptyState icon={<MessageCircle size={28} />} title={t('homestation.comments.empty', 'Nothing in this view yet')} /> : null}
      {target && data && !data.comments.some(c => c.objId === target) && <p role="status" className="hs-note">{t('homestation.comments.missing', 'This comment is no longer visible.')}</p>}
      {current.length > 0 ? <ul className="mt-2" style={{ borderTop: '1px solid var(--hs-line)' }}>{current.map(comment => <CommentRow selected={target === comment.objId} key={comment.objId} comment={comment} view={view} />)}</ul> : null}
      {older.length > 0 ? (
        <div className="mt-6" data-testid="hs-older-comments">
          <p className={nav.isDesktop ? 'flex items-center gap-2 px-6 pb-2 text-[13px] font-medium leading-5' : 'flex items-center gap-2 px-4 pb-2 text-[13px] font-medium leading-5'} style={{ color: 'var(--cp-muted)' }}>
            <History size={14} />
            {t('homestation.comments.olderTitle', 'On earlier versions ({{n}}) — they don’t endorse this version', { n: older.length })}
          </p>
          <ul style={{ borderTop: '1px solid var(--hs-line)' }}>{older.map(comment => <CommentRow selected={target === comment.objId} key={comment.objId} comment={comment} view={view} openVersion={known.has(comment.targetObjId) ? () => nav.openDetail(comment.targetObjId) : undefined} />)}</ul>
        </div>
      ) : null}
    </section>
  )
}
