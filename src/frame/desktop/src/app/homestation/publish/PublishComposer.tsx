import { CalendarClock, CircleAlert, FileUp, FilePen, FolderUp, Image, LayoutDashboard, Link2, Mic, RotateCw, Video, X } from 'lucide-react'
import type { Node as PMNode } from 'prosemirror-model'
import { useCallback, useContext, useEffect, useMemo, useRef, useState, useSyncExternalStore, type ClipboardEvent, type DragEvent, type FormEvent, type RefObject } from 'react'
import { Controller, useForm, useWatch } from 'react-hook-form'
import useSWR from 'swr'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useWindowDialog } from '../../../desktop/windows/dialogs'
import { useI18n } from '../../../i18n/provider'
import { standaloneFrame } from '../../standalone/frame'
import { readShareFiles, shareErrorText } from '../../standalone/share'
import { reportShareDelivery, shareService, toShareError } from '../../../api/shares'
import { shareErrorMessage } from '../../../sysdlg/shareFormat'
import type { ArticleEditorApi } from '../article/ArticleEditor'
import { ArticleImages } from '../article/images'
import { docText, fromMarkdown, imageSources, toMarkdown } from '../article/markdown'
import { ATTACHMENT_LIMIT, publishInputSchema, TEXT_LIMIT, type PublishInput } from '../datamodel/inputs'
import type { DraftMode, PublishTask } from '../datamodel/types'
import { formatScheduled } from '../drafts/schedule'
import { ComposePrefillContext } from '../launch'
import { useHsNav } from '../navContext'
import { ndn } from 'buckyos'
import type { ShareRequest } from 'buckyos/content'
import { dimensionTag, type Did, type EntryUrl, type ObjId } from '../protocol/feed'
import { useHomeStationStore, useStoreSelector } from '../store/context'
import type { HomeStationStore } from '../store/types'
import { useRequireTerms } from '../terms/useTerms'
import { EmojiPickerButton } from '../ui/EmojiPickerButton'
import { MentionTextarea } from '../ui/MentionTextarea'
import { mentionsInText, type MentionPick } from '../ui/mentions'
import { Avatar, EmptyState, ErrorState, ListSkeleton } from '../ui/primitives'
import { useToast } from '../ui/toastContext'
import { useAiwsWorkPicker, useOpenAiwsForArticle } from './aiws/pickWork'
import { ArticleFields } from './ArticleFields'
import { AttachmentList } from './AttachmentList'
import { unseenMentions } from './audience'
import { AudiencePicker } from './AudiencePicker'
import { VideoCoverPicker, type ArticleCoverChoice, type FrameCapture } from './CoverPicker'
import { makeCover } from './covers'
import { LeaveBody, MentionAudienceBody, ScheduleBody, type LeaveChoice, type MentionAudienceChoice } from './dialogs'
import { LinkCardView, LinkOffer, LinkUrlRow } from './LinkCard'
import { DetailButtons, PlaceOffer, PostDetails, type DetailField } from './PostDetails'
import { prepareForUpload } from './privacy'
import { articleSummary, draftOf, editOf, emptyArticle, emptyInput, hasContent, seedFromCard, seedFromCompose, seedFromDraft, seedFromHandoff, seedFromReceived, type ArticleState, type ComposerSeed } from './seed'
import { acceptsDrag, readComposerTransfer } from './transfer'
import { useAttachments } from './useAttachments'
import { useDraftAutosave } from './useDraftAutosave'
import { useLinkCardFetch } from './useLinkCardFetch'

const selectSettings = (store: HomeStationStore) => store.peekSettings()
const selectHome = (store: HomeStationStore) => store.peekHome()
const selectOwner = (store: HomeStationStore) => store.peekIdentity(store.owner)
const selectGroups = (store: HomeStationStore) => store.peekGroups()

const newPublishKey = () => `publish-${crypto.randomUUID()}`

/** Closing the composer page: true when it may go (the draft was kept or thrown away), false to stay. */
export type ComposerGuard = () => Promise<boolean>

export interface PublishComposerProps {
  variant?: 'full' | 'compact'
  onPublished?: () => void
  /** A new version of an own post (E1). */
  edit?: { entry: EntryUrl; objId: ObjId }
  /** A saved draft to go on with (P4). */
  draftId?: string
  /** What the system share dialog handed over. */
  shareId?: string
  mode?: DraftMode
  /** What another App shared, to post. */
  share?: ShareRequest
  guardRef?: RefObject<ComposerGuard | null>
}

/** The composer: a new post or long read, a draft, or the edit of an own post (its current version as the start). */
export function PublishComposer({ variant = 'full', onPublished, edit, draftId, shareId, mode, share, guardRef }: PublishComposerProps) {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const settings = useStoreSelector(selectSettings)
  const prefillSource = useContext(ComposePrefillContext)
  const [fresh] = useState<ComposerSeed>(() => {
    if (share) return seedFromReceived(share, settings.defaultAudience)
    const prefill = variant === 'compact' ? null : prefillSource.peek()
    if (prefill) return seedFromCompose(prefill, settings.defaultAudience)
    return { mode: mode ?? 'post', input: emptyInput(settings.defaultAudience), article: emptyArticle(), mentions: [] }
  })
  const identity = useCallback((did: Did) => store.peekIdentity(did), [store])
  const loaded = useSWR(
    edit ? ['hs-compose-edit', store.id, edit.objId] : draftId ? ['hs-compose-draft', store.id, draftId] : shareId ? ['hs-compose-share', store.id, shareId] : null,
    async (): Promise<ComposerSeed | null> => {
      if (edit) {
        const view = await store.getItem(edit.objId)
        if (!view || !view.item.isOwn || view.item.object.kind !== 'post') return null
        const body = view.item.contentType === 'article' ? await store.getWrappedBody(edit.objId) : null
        return seedFromCard(view, body, identity)
      }
      if (shareId) {
        const handoff = await shareService().then(service => service.handedOff(shareId)).catch((error: unknown) => {
          if (toShareError(error).code === 'NOT_FOUND') return null
          throw error
        })
        if (!handoff?.open) return null
        const seed = seedFromHandoff(handoff, settings.defaultAudience)
        // Before the composer opens: it saves a draft at once.
        for (const { object } of seed.input.attachments) if (object) await store.registerObject(object)
        return seed
      }
      const draft = draftId ? await store.getDraft(draftId) : null
      return draft ? seedFromDraft(draft, identity) : null
    },
    { revalidateOnFocus: false, revalidateIfStale: false, revalidateOnReconnect: false, shouldRetryOnError: false },
  )
  if (edit || draftId || shareId) {
    if (loaded.isLoading) return <ListSkeleton rows={1} />
    if (loaded.error && shareId) return <ErrorState onRetry={() => void loaded.mutate()} body={shareErrorMessage(t, toShareError(loaded.error))} />
    if (!loaded.data && shareId) return <EmptyState icon={<FilePen size={28} />} title={t('share.received.expired')} />
    if (!loaded.data) {
      return <EmptyState icon={<FilePen size={28} />} title={edit ? t('homestation.compose.editMissing', 'This post can’t be edited here') : t('homestation.compose.draftMissing', 'This draft is gone')} body={edit ? t('homestation.compose.editMissingBody', 'It may have been withdrawn, or it isn’t one of your posts.') : t('homestation.compose.draftMissingBody', 'It was published or deleted on another device.')} />
    }
    return <Composer seed={loaded.data} variant={variant} edit={edit} onPublished={onPublished} guardRef={guardRef} />
  }
  return <Composer seed={fresh} variant={variant} onPublished={onPublished} guardRef={guardRef} />
}

function articleFromSeed(seed: ComposerSeed, doc: PMNode): ArticleState {
  return { title: seed.article.title, summary: seed.article.summary, summaryEdited: seed.article.summaryEdited, markdown: seed.article.markdown, sources: imageSources(doc), text: docText(doc) }
}

function Composer({ seed, variant, edit, onPublished, guardRef }: { seed: ComposerSeed; variant: 'full' | 'compact'; edit?: { entry: EntryUrl; objId: ObjId }; onPublished?: () => void; guardRef?: RefObject<ComposerGuard | null> }) {
  const { t, locale } = useI18n()
  const store = useHomeStationStore()
  const toast = useToast()
  const nav = useHsNav()
  const dialog = useWindowDialog()
  const requireTerms = useRequireTerms()
  const prefillSource = useContext(ComposePrefillContext)
  const pickWork = useAiwsWorkPicker()
  const openAiws = useOpenAiwsForArticle()
  const home = useStoreSelector(selectHome)
  const owner = useStoreSelector(selectOwner)
  const groups = useStoreSelector(selectGroups)
  const compact = variant === 'compact'
  const idPrefix = compact ? 'hs-quick' : 'hs-publish'

  const form = useForm<PublishInput>({ defaultValues: seed.input })
  const values = useWatch({ control: form.control }) as PublishInput
  const textField = form.register('text')
  const [mode, setMode] = useState<DraftMode>(seed.mode)
  const [images] = useState(() => {
    const registry = new ArticleImages(file => store.uploadAttachment(file, 'image'))
    for (const image of seed.article.images) registry.addExisting(image.name, image.object, image.file)
    return registry
  })
  useEffect(() => () => images.dispose(), [images])
  const imagesVersion = useSyncExternalStore(images.subscribe, images.getVersion)
  const [initialDoc, setInitialDoc] = useState(() => fromMarkdown(seed.article.markdown))
  const [editorKey, setEditorKey] = useState(0)
  const [article, setArticle] = useState<ArticleState>(() => articleFromSeed(seed, initialDoc))
  const editorApi = useRef<ArticleEditorApi | null>(null)
  const [picked, setPicked] = useState<MentionPick[]>(seed.mentions)
  const [dropped, setDropped] = useState<Did[]>([])
  const [articleCover, setArticleCover] = useState<ArticleCoverChoice>(seed.cover && seed.mode === 'article' ? { kind: 'current' } : { kind: 'template', template: 'title' })
  const frame = useRef<FrameCapture | null>(null)
  const setFrame = useCallback((capture: FrameCapture | null) => { frame.current = capture }, [])
  const coverUploads = useRef(new Map<string, ObjId>())
  const [scheduleAt, setScheduleAt] = useState<number | null>(seed.scheduleAt ?? null)
  const [publicHistory, setPublicHistory] = useState(true)
  const [detail, setDetail] = useState<DetailField | null>(null)
  const [linkOpen, setLinkOpen] = useState(false)
  const [urlOffer, setUrlOffer] = useState<string | null>(null)
  const [placeOffer, setPlaceOffer] = useState<{ kept: boolean } | null>(null)
  const [dropActive, setDropActive] = useState(false)
  const dragDepth = useRef(0)
  const [failed, setFailed] = useState(false)
  const [leftOut, setLeftOut] = useState(seed.leftOut ?? 0)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const sharedId = seed.shareId
  // One handoff makes one post, however often its page is opened.
  const [publishKey, setPublishKey] = useState(() => (sharedId ? `share-${sharedId}` : newPublishKey()))
  const [draft, setDraft] = useState(seed.draft ?? null)

  const attachments = useAttachments(form, found => {
    if (!(form.getValues('tags') ?? []).some(tag => ndn.feedTagDimension(tag) === 'place')) setPlaceOffer(found)
  })
  const receivedLink = seed.received ? seed.input.link : null
  const linkFetch = useLinkCardFetch(card => {
    const shared = receivedLink?.url === card.url ? receivedLink : null
    // Taken out again while its card was being made.
    if (shared && !form.getValues('link')) return
    form.setValue('link', shared && shared.title !== shared.url ? { ...card, title: shared.title } : card, { shouldDirty: true })
    setLinkOpen(false)
    setUrlOffer(null)
  })
  const notice = useCallback((text: string) => toast({ text, tone: 'warning' }), [toast])

  /** The post as it would be published now. */
  const compose = useCallback((): PublishInput => {
    const current = form.getValues()
    const status = current.userStatus?.text?.trim()
    const userStatus = status || current.userStatus?.preset ? { ...(current.userStatus?.preset ? { preset: current.userStatus.preset } : {}), ...(status ? { text: status } : {}) } : null
    const mentions = mentionsInText(mode === 'article' ? article.text : current.text, picked).filter(did => !dropped.includes(did))
    const base: PublishInput = { ...current, tags: current.tags ?? [], userStatus, mentions }
    if (mode === 'article') {
      const { images: pictures } = images.summarize(article.sources)
      return { ...base, category: undefined, text: '', attachments: [], link: null, article: { title: article.title.trim(), summary: articleSummary(article), markdown: article.markdown, images: pictures } }
    }
    return { ...base, article: null }
  }, [article, dropped, form, images, mode, picked])

  const snapshot = useCallback(() => {
    const input = compose()
    return hasContent(input, mode) ? draftOf(input, mode, scheduleAt) : null
  }, [compose, mode, scheduleAt])
  const autosave = useDraftAutosave({ enabled: !edit, initial: seed.draft ?? null, snapshot })
  const { schedule: scheduleSave } = autosave
  const snapshotKey = useMemo(() => {
    void values
    void imagesVersion
    return JSON.stringify(edit ? editOf(compose()) : snapshot())
  }, [compose, edit, imagesVersion, snapshot, values])
  // what the share dialog handed over is new content: it can be kept as a draft like anything typed
  const [initialKey, setInitialKey] = useState(() => (sharedId || seed.received ? JSON.stringify(null) : snapshotKey))
  const dirty = snapshotKey !== initialKey
  useEffect(() => {
    if (dirty) scheduleSave()
  }, [scheduleSave, dirty, snapshotKey])

  /** After a publication: an empty composer for the next post, unless the page is being left (the draft session ends). */
  const reset = useCallback((leaving: boolean) => {
    attachments.release()
    if (leaving) return
    form.reset({ ...emptyInput(form.getValues('audience')), zoneFeed: form.getValues('zoneFeed') })
    const empty = fromMarkdown('')
    setInitialDoc(empty)
    setEditorKey(key => key + 1)
    setArticle({ title: '', summary: '', summaryEdited: false, markdown: '', sources: [], text: '' })
    setArticleCover({ kind: 'template', template: 'title' })
    setPicked([])
    setDropped([])
    setScheduleAt(null)
    setDraft(null)
    setLeftOut(0)
    setFailed(false)
    setUrlOffer(null)
    setPlaceOffer(null)
    setPublishKey(newPublishKey())
    setInitialKey(JSON.stringify(null))
    autosave.restart()
  }, [attachments, autosave, form])

  const validate = (input: PublishInput): string | null => {
    if (mode === 'article') {
      const pictures = images.summarize(article.sources)
      if (pictures.uploading) return 'homestation.compose.article.picturesUploading'
      if (pictures.failed) return 'homestation.compose.article.picturesFailed'
    }
    const parsed = publishInputSchema.safeParse(input)
    return parsed.success ? null : parsed.error.issues[0]?.message ?? 'homestation.validation.empty'
  }

  /** P10: people mentioned who can't see the post; returns the input to publish, or null to stop. */
  const settleMentions = async (input: PublishInput): Promise<PublishInput | null> => {
    const audience = edit ? seed.input.audience : input.audience
    const unseen = unseenMentions(audience, input.mentions ?? [], groups, store.owner)
    if (!unseen.length) return input
    const canAdd = !edit && audience.kind === 'dids'
    const choice = await dialog.open<MentionAudienceChoice>({
      title: t('homestation.compose.mentionUnseen.title', 'Not everyone you mentioned can see this'),
      size: 'sm',
      renderBody: controls => <MentionAudienceBody controls={controls} names={unseen.map(did => store.peekIdentity(did).name)} canAdd={canAdd} />,
    })
    if (choice === 'add' && audience.kind === 'dids') {
      const next = { kind: 'dids' as const, dids: [...new Set([...audience.dids, ...unseen])] }
      form.setValue('audience', next, { shouldDirty: true })
      return { ...input, audience: next }
    }
    if (choice === 'remove') {
      setDropped(current => [...new Set([...current, ...unseen])])
      return { ...input, mentions: (input.mentions ?? []).filter(did => !unseen.includes(did)) }
    }
    return null
  }

  const coverFor = (input: PublishInput) => makeCover({
    mode,
    input,
    existing: seed.cover,
    article: {
      choice: articleCover,
      data: { title: article.title.trim(), summary: articleSummary(article), author: owner.name, hue: owner.hue },
      picture: images.coverPicture(article.sources),
    },
    frame: frame.current,
    localFile: attachments.localFile,
    countLabel: (kind, total) => (kind === 'folder' ? t('homestation.compose.cover.folder', 'Folder') : t('homestation.compose.cover.fileCount', '{{n}} files', { n: total })),
    upload: async (file, key) => {
      const known = coverUploads.current.get(key)
      if (known) return known
      const object = await store.uploadAttachment(file, 'image')
      coverUploads.current.set(key, object)
      return object
    },
  })

  /** Everything a publication needs before it goes: a valid post, the agreement, the mentions settled, its cover. */
  const ready = async (): Promise<PublishInput | null> => {
    setError(null)
    const input = compose()
    const problem = validate(input)
    if (problem) {
      setError(problem)
      return null
    }
    if (!await requireTerms()) return null
    const settled = await settleMentions(input)
    if (!settled) return null
    return { ...settled, cover: await coverFor(settled) }
  }

  const received = seed.received
  // A post of a draft or of a handoff has the composer page to itself.
  const ownPage = (!!draft || !!sharedId) && !compact
  const finish = (task?: PublishTask) => {
    if (received) standaloneFrame.settleShare(received.requestId, 'done')
    if (sharedId) reportShareDelivery(sharedId, 'confirmed', { businessRef: { entry: task?.entry ?? null, obj_id: task?.objId ?? null } })
    if (!compact) prefillSource.clear()
    reset(ownPage)
    toast({ text: t('homestation.publish.done', 'Published to your feed. It’s also in My publications.'), tone: 'success', action: { label: t('homestation.toast.viewPublished', 'View'), onClick: () => nav.navigate({ name: 'published' }, { reset: true }) } })
    onPublished?.()
    if (ownPage) nav.back()
  }

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (busy) return
    setBusy(true)
    try {
      const input = await ready()
      if (!input) return
      if (edit) {
        const objId = await store.editEntry(edit.entry, editOf(input), { publicHistory })
        if (!objId) {
          setError('homestation.compose.editFailed')
          return
        }
        setInitialKey(snapshotKey)
        toast({ text: t('homestation.edit.done', 'New version published. Readers holding the old one will see “Updated”.'), tone: 'success' })
        nav.back()
        return
      }
      await autosave.stop()
      const task = await store.publish({ ...input, zoneFeed: input.audience.kind === 'public' && !!input.zoneFeed }, draft?.publishKey ?? publishKey)
      if (task.stage === 'failed') {
        setFailed(true)
        return
      }
      const saved = autosave.draftId()
      if (saved) await store.deleteDraft(saved).catch(() => undefined)
      finish(task)
    } finally {
      setBusy(false)
    }
  }

  const retry = async () => {
    const task = await store.retryPublish(draft?.publishKey ?? publishKey)
    if (task.stage === 'failed') return
    const saved = autosave.draftId()
    if (saved) await store.deleteDraft(saved).catch(() => undefined)
    finish(task)
  }

  const schedule = async () => {
    if (busy) return
    const at = await dialog.open<number>({ title: t('homestation.compose.schedule.title', 'Schedule this post'), size: 'sm', renderBody: controls => <ScheduleBody controls={controls} initial={scheduleAt ?? undefined} /> })
    if (!at) return
    setBusy(true)
    try {
      const input = await ready()
      if (!input) return
      await autosave.stop()
      await store.saveDraft(draftOf(input, mode, at), autosave.draftId() ?? undefined)
      if (received) standaloneFrame.settleShare(received.requestId, 'done')
      reset(ownPage)
      toast({ text: t('homestation.compose.scheduledToast', 'Scheduled · {{time}}', { time: formatScheduled(at, locale) }), tone: 'success', action: { label: t('homestation.compose.drafts', 'Drafts'), onClick: () => nav.navigate({ name: 'drafts' }) } })
      if (ownPage) nav.back()
    } finally {
      setBusy(false)
    }
  }

  const leave = useCallback(async (): Promise<boolean> => {
    if (busy) return false
    if (edit) {
      if (!dirty) return true
      return await dialog.open<LeaveChoice>({ title: t('homestation.compose.leave.editTitle', 'Discard changes?'), size: 'sm', renderBody: controls => <LeaveBody controls={controls} edit /> }) === 'discard'
    }
    const discard = async () => {
      await autosave.discard()
      if (sharedId) reportShareDelivery(sharedId, 'canceled')
      return true
    }
    if (!hasContent(compose(), mode)) return await discard()
    if (!dirty) return true
    const choice = await dialog.open<LeaveChoice>({ title: t('homestation.compose.leave.title', 'Save as draft?'), size: 'sm', renderBody: controls => <LeaveBody controls={controls} edit={false} /> })
    if (choice === 'save') {
      await autosave.saveNow()
      toast({ text: t('homestation.compose.leave.saved', 'Saved to Drafts.'), action: { label: t('homestation.compose.drafts', 'Drafts'), onClick: () => nav.navigate({ name: 'drafts' }) } })
      return true
    }
    return choice === 'discard' ? await discard() : false
  }, [autosave, busy, compose, dialog, dirty, edit, mode, nav, sharedId, t, toast])
  useEffect(() => {
    if (guardRef) guardRef.current = leave
  })

  const attachZone = (items: Parameters<typeof attachments.addZone>[0]) => {
    const skipped = mode === 'article' ? editorApi.current?.insertZone(items) ?? items.length : attachments.addZone(items)
    if (skipped) notice(t('homestation.compose.zoneNotYet', 'This Zone file can’t be attached directly yet.'))
  }

  const takeFiles = (files: File[]) => {
    if (mode === 'article') editorApi.current?.insertFiles(files)
    else attachments.addFiles(files)
  }

  const tookShare = useRef(false)
  useEffect(() => {
    if ((!received && !sharedId) || tookShare.current) return
    tookShare.current = true
    if (seed.input.text.trim().length > TEXT_LIMIT) notice(t('homestation.compose.share.textTooLong', undefined, { limit: TEXT_LIMIT }))
    if (receivedLink) void linkFetch.fetchCard(receivedLink.url)
    if (!received) return
    const files = received.items.filter(item => item.kind === 'file').length
    if (!files) return
    if (files > ATTACHMENT_LIMIT) notice(t('homestation.compose.share.tooManyFiles', undefined, { limit: ATTACHMENT_LIMIT, count: files }))
    void readShareFiles(received).then(takeFiles, (failure: unknown) => notice(shareErrorText(t, failure) ?? String(failure)))
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  const insertWords = (field: HTMLTextAreaElement, words: string) => {
    field.setRangeText(words, field.selectionStart, field.selectionEnd, 'end')
    void textField.onChange({ type: 'change', target: field })
  }

  const onPaste = (event: ClipboardEvent<HTMLFormElement>) => {
    const target = event.target as HTMLElement
    if (target.closest('.hs-article-input')) return
    const transfer = readComposerTransfer(event.clipboardData)
    if (transfer.zone.length || transfer.files.length) {
      event.preventDefault()
      if (transfer.zone.length) attachZone(transfer.zone)
      else takeFiles(transfer.files)
      if (transfer.text && target instanceof HTMLTextAreaElement && target.name === 'text') insertWords(target, transfer.text)
      return
    }
    if (transfer.url && mode === 'post' && !form.getValues('link') && target instanceof HTMLTextAreaElement) setUrlOffer(transfer.url)
  }

  const onDragEnter = (event: DragEvent<HTMLFormElement>) => {
    if (!acceptsDrag(event.dataTransfer)) return
    event.preventDefault()
    dragDepth.current += 1
    setDropActive(true)
  }
  const onDragOver = (event: DragEvent<HTMLFormElement>) => {
    if (!acceptsDrag(event.dataTransfer)) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'copy'
  }
  const onDragLeave = () => {
    dragDepth.current = Math.max(0, dragDepth.current - 1)
    if (!dragDepth.current) setDropActive(false)
  }
  const onDrop = (event: DragEvent<HTMLFormElement>) => {
    dragDepth.current = 0
    setDropActive(false)
    if (!acceptsDrag(event.dataTransfer)) return
    event.preventDefault()
    const transfer = readComposerTransfer(event.dataTransfer)
    if (transfer.zone.length) {
      attachZone(transfer.zone)
      // the words copied with the files
      const field = event.currentTarget.elements.namedItem('text')
      if (transfer.text && mode === 'article') editorApi.current?.insertText(transfer.text)
      else if (transfer.text && field instanceof HTMLTextAreaElement) insertWords(field, transfer.text)
    } else if (transfer.files.length) takeFiles(transfer.files)
  }

  const switchMode = (next: DraftMode) => {
    if (next === mode) return
    if (next === 'article' && !article.markdown.trim() && form.getValues('text').trim()) {
      const doc = fromMarkdown(form.getValues('text'))
      setInitialDoc(doc)
      setEditorKey(key => key + 1)
      setArticle(current => ({ ...current, markdown: toMarkdown(doc), sources: imageSources(doc), text: docText(doc) }))
    }
    setMode(next)
  }

  const onDoc = useCallback((doc: PMNode) => {
    setArticle(current => ({ ...current, markdown: toMarkdown(doc), sources: imageSources(doc), text: docText(doc) }))
  }, [])

  const prepareImage = useCallback(async (file: File) => {
    const prepared = await prepareForUpload(file)
    if (prepared.hadLocation && !(form.getValues('tags') ?? []).some(tag => ndn.feedTagDimension(tag) === 'place')) setPlaceOffer({ kept: prepared.locationKept })
    return prepared.file
  }, [form])

  const ownCover = async (file: File) => {
    const prepared = await prepareForUpload(file)
    const url = URL.createObjectURL(prepared.file)
    setArticleCover({ kind: 'own', url, status: 'uploading' })
    try {
      const object = await store.uploadAttachment(prepared.file, 'image')
      setArticleCover(current => (current.kind === 'own' && current.url === url ? { kind: 'own', url, status: 'uploaded', object } : current))
    } catch {
      setArticleCover(current => (current.kind === 'own' && current.url === url ? { kind: 'own', url, status: 'failed' } : current))
    }
  }

  const attachWork = async () => {
    const card = await pickWork()
    if (!card) return
    form.setValue('link', { url: card.url, title: card.title.slice(0, 120), summary: card.summary.slice(0, 280), ...(card.cover ? { cover: card.cover } : {}) }, { shouldDirty: true })
    form.setValue('category', 'work', { shouldDirty: true })
  }

  const fileRef = useRef<HTMLInputElement>(null)
  const genericRef = useRef<HTMLInputElement>(null)
  const folderRef = useRef<HTMLInputElement>(null)
  const [folderSupported] = useState(() => 'webkitdirectory' in document.createElement('input'))

  const link = values.link
  const tags = values.tags ?? []
  const statusText = values.userStatus?.text ?? ''
  const uploading = values.attachments.some(attachment => attachment.status === 'uploading')
  const video = mode === 'post' ? values.attachments.find(attachment => attachment.kind === 'video') : undefined
  const videoFile = video ? attachments.localFile(video.id) : undefined
  const work = values.category === 'work'
  const count = mode === 'article' ? article.text.length : values.text.length
  const coverPicture = images.coverPicture(article.sources)

  const fileInputs = (
    <>
      <input ref={fileRef} type="file" accept="image/*,video/*,audio/*,.heic,.heif,.mov" multiple className="hidden" data-testid={`${idPrefix}-file`} onChange={event => { attachments.addFiles([...(event.target.files ?? [])]); event.target.value = '' }} />
      <input ref={genericRef} type="file" multiple className="hidden" data-testid={`${idPrefix}-generic-file`} onChange={event => { for (const file of Array.from(event.target.files ?? [])) void attachments.add('file', file); event.target.value = '' }} />
      <input ref={element => { folderRef.current = element; element?.setAttribute('webkitdirectory', '') }} type="file" multiple className="hidden" data-testid={`${idPrefix}-folder`} onChange={event => { const files = Array.from(event.target.files ?? []); if (files.length) void attachments.add('dir', files); else toast({ text: t('homestation.publish.folderEmpty', 'The folder is empty or this browser can’t read it'), tone: 'warning' }); event.target.value = '' }} />
    </>
  )

  const tools = mode === 'post' ? (
    <div className="-ml-2 flex flex-wrap items-center gap-1">
      <EmojiPickerButton field={textField} disabled={busy} testId={`${idPrefix}-emoji`} />
      <button type="button" className="hs-icon-btn" title={t('homestation.publish.addMedia', 'Add photos or video')} aria-label={t('homestation.publish.addMedia', 'Add photos or video')} onClick={() => fileRef.current?.click()}><Image size={18} /></button>
      <button type="button" className="hs-icon-btn" title={t('homestation.publish.addVideo', 'Add video')} aria-label={t('homestation.publish.addVideo', 'Add video')} onClick={() => fileRef.current?.click()}><Video size={18} /></button>
      <button type="button" className="hs-icon-btn" title={t('homestation.publish.addVoice', 'Record a voice note (simulated)')} aria-label={t('homestation.publish.addVoice', 'Record a voice note (simulated)')} onClick={() => void attachments.add('audio', new File([new Uint8Array(380_000)], `voice-note-${values.attachments.length + 1}.m4a`, { type: 'audio/mp4' }))}><Mic size={18} /></button>
      <button type="button" className="hs-icon-btn" aria-pressed={linkOpen} title={t('homestation.publish.addLink', 'Import from a URL')} aria-label={t('homestation.publish.addLink', 'Import from a URL')} onClick={() => setLinkOpen(open => !open)}><Link2 size={18} /></button>
      <button type="button" className="hs-icon-btn" title={t('homestation.publish.addFiles', 'Upload files')} aria-label={t('homestation.publish.addFiles', 'Upload files')} onClick={() => genericRef.current?.click()}><FileUp size={18} /></button>
      <button type="button" className="hs-icon-btn" title={t('homestation.publish.addFolder', 'Upload folder')} aria-label={t('homestation.publish.addFolder', 'Upload folder')} disabled={!folderSupported} onClick={() => folderRef.current?.click()}><FolderUp size={18} /></button>
      {compact ? null : <button type="button" className="hs-icon-btn" title={t('homestation.compose.attachWork', 'Attach an AI workspace')} aria-label={t('homestation.compose.attachWork', 'Attach an AI workspace')} onClick={() => void attachWork()} data-testid={`${idPrefix}-attach-work`}><LayoutDashboard size={18} /></button>}
      {compact ? null : <DetailButtons open={detail} onOpen={setDetail} idPrefix={idPrefix} />}
    </div>
  ) : (
    <div className="-ml-2 flex flex-wrap items-center gap-1"><DetailButtons open={detail} onOpen={setDetail} idPrefix={idPrefix} /></div>
  )

  const postBody = (
    <>
      <MentionTextarea
        field={textField}
        onMention={person => setPicked(current => [...current.filter(entry => entry.did !== person.did), person])}
        rows={compact ? 3 : 5}
        className={compact ? 'w-full resize-none bg-transparent py-1 text-[15px] leading-[22px] outline-none placeholder:text-[color:var(--cp-muted)]' : 'w-full resize-none bg-transparent text-[15px] leading-[22px] outline-none placeholder:text-[color:var(--cp-muted)]'}
        style={compact ? undefined : { minHeight: 110 }}
        placeholder={t('homestation.publish.placeholder', 'What’s new?')}
        aria-label={t('homestation.publish.placeholder', 'What’s new?')}
        data-testid={`${idPrefix}-text`}
      />
      {values.attachments.length ? <AttachmentList items={values.attachments} attachments={attachments} idPrefix={idPrefix} /> : null}
      {leftOut && !values.attachments.length ? (
        <p className="hs-note is-warning mt-3" role="alert" data-testid={`${idPrefix}-left-out`}>
          <CircleAlert size={16} />
          <span>{t('homestation.compose.leftOut', undefined, { count: leftOut })}</span>
        </p>
      ) : null}
      {link ? <LinkCardView link={link} work={work} idPrefix={idPrefix} onChange={next => form.setValue('link', next, { shouldDirty: true })} onRemove={() => { form.setValue('link', null, { shouldDirty: true }); form.setValue('category', undefined, { shouldDirty: true }) }} /> : null}
      {urlOffer && !link ? <LinkOffer url={urlOffer} busy={linkFetch.busy} onAccept={() => void linkFetch.fetchCard(urlOffer)} onDismiss={() => setUrlOffer(null)} /> : null}
      {linkOpen ? <LinkUrlRow idPrefix={idPrefix} busy={linkFetch.busy} onFetch={url => void linkFetch.fetchCard(url)} /> : null}
      {linkFetch.error ? <p className="mt-2 text-[13px]" style={{ color: 'var(--hs-danger-ink)' }}>{linkFetch.error}</p> : null}
      {video && videoFile && !compact ? <VideoCoverPicker key={video.id} file={videoFile} onCapture={setFrame} /> : null}
    </>
  )

  const details = compact ? null : (
    <PostDetails
      tags={tags}
      onTags={next => form.setValue('tags', next, { shouldDirty: true })}
      status={statusText}
      onStatus={text => form.setValue('userStatus', text ? { ...(values.userStatus?.preset ? { preset: values.userStatus.preset } : {}), text } : null, { shouldDirty: true })}
      idPrefix={idPrefix}
      open={detail}
      onOpen={setDetail}
    />
  )

  const placeNote = placeOffer && !compact ? (
    <PlaceOffer
      kept={placeOffer.kept}
      onDismiss={() => setPlaceOffer(null)}
      onAdd={place => {
        const current = form.getValues('tags') ?? []
        form.setValue('tags', [...current, dimensionTag('place', place)], { shouldDirty: true })
        setPlaceOffer(null)
      }}
    />
  ) : null

  const submitLabel = busy ? t('homestation.publish.publishing', 'Publishing…') : edit ? t('homestation.edit.submit', 'Publish new version') : t('homestation.publish.submit', 'Publish')
  const pictures = mode === 'article' ? images.summarize(article.sources) : null
  const submitButton = (
    <button type="submit" className="hs-btn is-primary" disabled={busy || uploading || failed || !!pictures?.uploading} data-testid={`${idPrefix}-submit`}>
      {busy ? <LoadingOrb size={16} decorative monochrome /> : null}
      {submitLabel}
    </button>
  )

  const audienceBlock = edit ? null : (
    <>
      <Controller control={form.control} name="audience" render={({ field }) => <AudiencePicker idPrefix={idPrefix} value={field.value} onChange={field.onChange} compact={compact} />} />
      {home?.zoneFeed.writer ? (
        <Controller
          control={form.control}
          name="zoneFeed"
          render={({ field }) => (
            <label className="mt-3 flex items-center gap-2 text-[13px] leading-5" style={{ color: values.audience.kind === 'public' ? undefined : 'var(--cp-muted)' }} data-testid={`${idPrefix}-zone-feed`}>
              <input type="checkbox" checked={values.audience.kind === 'public' && !!field.value} disabled={values.audience.kind !== 'public'} onChange={event => field.onChange(event.target.checked)} />
              <span>
                {t('homestation.publish.zoneFeed', 'Also show on {{zone}}', { zone: home.zoneFeed.name })}
                {values.audience.kind !== 'public' ? ` · ${t('homestation.publish.zoneFeedPublicOnly', 'public posts only')}` : ''}
              </span>
            </label>
          )}
        />
      ) : null}
    </>
  )

  const historyToggle = edit ? (
    <div data-testid="hs-publish-history">
      <label className="flex items-center gap-2 text-[15px] leading-[22px]">
        <input type="checkbox" checked={publicHistory} onChange={event => setPublicHistory(event.target.checked)} data-testid="hs-publish-history-toggle" />
        {t('homestation.compose.history.label', 'Publish the edit history')}
      </label>
      <p className="mt-1 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
        {publicHistory
          ? t('homestation.compose.history.on', 'Readers can open the version you replace and see what changed.')
          : t('homestation.compose.history.off', 'Your HomeStation stops offering the version you replace to others; you still keep it.')}
        {' '}
        {t('homestation.compose.history.note', 'Copies others already fetched can’t be recalled either way; their HomeStations show “Updated”.')}
      </p>
    </div>
  ) : null

  const errorText = error ? t(error, error === 'homestation.compose.article.picturesUploading' ? 'Wait until the pictures finish uploading.' : error === 'homestation.compose.article.picturesFailed' ? 'Some pictures couldn’t be copied into the article. Remove them first.' : error === 'homestation.compose.editFailed' ? 'This post can’t be edited any more (it may have been withdrawn).' : 'Check the post before publishing.') : null
  const feedback = (
    <>
      {errorText ? <p className="mt-3 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }} data-testid={`${idPrefix}-error`}>{errorText}</p> : null}
      {failed ? (
        <div className="hs-note is-danger mt-3 flex-wrap items-center" role="alert" data-testid={`${idPrefix}-failed`}>
          <CircleAlert size={16} />
          <span className="min-w-0 flex-1">{t('homestation.publish.failedBody', 'Not published: your HomeStation couldn’t store the post. Nothing was sent. Retrying reuses the same publish ID, so it won’t create a duplicate.')}</span>
          <button type="button" className="hs-btn is-small" onClick={() => void retry()} data-testid={`${idPrefix}-retry`}><RotateCw size={14} />{t('common.retry', 'Retry')}</button>
        </div>
      ) : null}
    </>
  )

  const formProps = {
    onSubmit: submit,
    onPaste,
    onDragEnter,
    onDragOver,
    onDragLeave,
    onDrop,
    'data-testid': `${idPrefix}-form`,
    'data-drop': dropActive ? 'true' : undefined,
    'data-mode': mode,
  }

  if (compact) {
    return (
      <form {...formProps} className="hs-compose is-compact">
        <div className="hs-compose-box px-3 pt-2">
          {postBody}
          {fileInputs}
          <div className="py-2">{tools}</div>
        </div>
        <div className="mt-3">{audienceBlock}</div>
        <div className="mt-3 flex items-center justify-end gap-3">
          <span className="text-[13px] tabular-nums" style={{ color: 'var(--cp-muted)' }}>{count}</span>
          {submitButton}
        </div>
        {feedback}
      </form>
    )
  }

  return (
    <form {...formProps} className={nav.isDesktop ? 'hs-compose px-6 py-5' : 'hs-compose px-4 py-4'}>
      <div className="hs-compose-modes" role="tablist" aria-label={t('homestation.compose.modeLabel', 'What to write')}>
        <button type="button" role="tab" aria-selected={mode === 'post'} className="hs-chip" onClick={() => switchMode('post')} data-testid="hs-publish-mode-post">{t('homestation.compose.modePost', 'Post')}</button>
        <button type="button" role="tab" aria-selected={mode === 'article'} className="hs-chip" onClick={() => switchMode('article')} data-testid="hs-publish-mode-article">{t('homestation.compose.modeArticle', 'Long read')}</button>
      </div>
      {/* a long read takes the whole width; a post sits beside the avatar, like a feed card */}
      <div className={mode === 'article' ? 'mt-4' : 'mt-4 flex gap-3'}>
        {mode === 'article' ? null : <Avatar identity={owner} size={36} />}
        <div className="min-w-0 flex-1">
          <p className="flex min-w-0 items-center gap-2 text-[15px] leading-[22px]">
            {mode === 'article' ? <Avatar identity={owner} size={24} /> : null}
            <span className="truncate font-semibold">{owner.name}</span>
            {statusText ? <button type="button" className="hs-compose-status truncate" onClick={() => setDetail('status')} data-testid="hs-publish-status-chip">· {statusText}</button> : null}
          </p>
          {mode === 'article' ? (
            <ArticleFields
              article={article}
              onArticle={patch => setArticle(current => ({ ...current, ...patch }))}
              onDoc={onDoc}
              initialDoc={initialDoc}
              editorKey={editorKey}
              images={images}
              apiRef={editorApi}
              onMention={person => setPicked(current => [...current.filter(entry => entry.did !== person.did), person])}
              onNotice={notice}
              prepareImage={prepareImage}
              cover={articleCover}
              onCover={setArticleCover}
              coverData={{ title: article.title.trim(), summary: articleSummary(article), author: owner.name, hue: owner.hue }}
              picture={coverPicture}
              currentCover={seed.cover && seed.mode === 'article' ? { object: seed.cover.object, file: seed.cover.file } : undefined}
              onOwnCover={file => void ownCover(file)}
              onOpenAiws={openAiws}
              disabled={busy}
            />
          ) : postBody}
          {placeNote}
          {details}
          {fileInputs}
          <div className="mt-2">{tools}</div>
        </div>
      </div>
      <div className="mt-4 space-y-4 pt-4" style={{ borderTop: '1px solid var(--hs-line)' }}>
        {audienceBlock}
        {historyToggle}
        {scheduleAt && !edit ? (
          <div className="hs-note flex-wrap items-center" data-testid="hs-publish-scheduled">
            <CalendarClock size={16} />
            <span className="min-w-0 flex-1">{t('homestation.compose.scheduledAt', 'Scheduled · {{time}}', { time: formatScheduled(scheduleAt, locale) })}</span>
            <button type="button" className="hs-link" onClick={() => setScheduleAt(null)} data-testid="hs-publish-unschedule"><X size={14} />{t('homestation.compose.schedule.cancel', 'Cancel schedule')}</button>
          </div>
        ) : null}
        <p className="text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
          {edit ? t('homestation.compose.editHint', 'Saving publishes a new version of this post. Comments and likes stay on the version they were made on.') : t('homestation.publish.hint', 'Signed by you and published to its audience. It also appears at the top of your own feed.')}
        </p>
        <div className="flex items-center justify-end gap-3">
          <span className="mr-auto text-[13px] tabular-nums" style={{ color: 'var(--cp-muted)' }}>{count}</span>
          {edit ? null : (
            <button type="button" className="hs-btn" disabled={busy || uploading || !!pictures?.uploading} onClick={() => void schedule()} data-testid="hs-publish-schedule">
              <CalendarClock size={16} />
              {scheduleAt ? t('homestation.compose.schedule.change', 'Change time') : t('homestation.compose.schedule.button', 'Schedule')}
            </button>
          )}
          {submitButton}
        </div>
        {feedback}
      </div>
    </form>
  )
}
