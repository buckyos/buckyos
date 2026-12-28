import { ChevronRight, EyeOff, History, Paperclip } from 'lucide-react'
import { useCallback, useMemo, useState } from 'react'
import useSWR from 'swr'
import { useI18n } from '../../../i18n/provider'
import { shortObjId } from '../datamodel/format'
import type { CardView, VersionInfo } from '../datamodel/types'
import { useHsNav } from '../navContext'
import { ndn } from 'buckyos'
import { type ObjId } from '../protocol/feed'
import { useCardView, useHomeStationStore, useStoreRevalidate } from '../store/context'
import { ColumnBody, EmptyState, ErrorState, ListSkeleton, PageHeader } from '../ui/primitives'

type DiffOp = { kind: 'same' | 'add' | 'del'; text: string }

const MAX_EDIT_DISTANCE = 1200
const LINE_TOKENS_ABOVE = 20_000

function tokenize(text: string): string[] {
  if (text.length > LINE_TOKENS_ABOVE) return text.split(/(?<=\n)/)
  if (typeof Intl.Segmenter === 'function') return Array.from(new Intl.Segmenter(undefined, { granularity: 'word' }).segment(text), part => part.segment)
  return text.split(/(\s+)/).filter(Boolean)
}

/** Myers' O(ND) diff over tokens; past `MAX_EDIT_DISTANCE` edits the versions are shown as replaced. */
function diffTokens(a: string[], b: string[]): DiffOp[] {
  let start = 0
  while (start < a.length && start < b.length && a[start] === b[start]) start += 1
  let endA = a.length
  let endB = b.length
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA -= 1
    endB -= 1
  }
  const midA = a.slice(start, endA)
  const midB = b.slice(start, endB)
  const middle: DiffOp[] = []
  const n = midA.length
  const m = midB.length
  if (n === 0 || m === 0) {
    for (const text of midA) middle.push({ kind: 'del', text })
    for (const text of midB) middle.push({ kind: 'add', text })
  } else {
    const max = n + m
    const offset = max + 1
    const v = new Int32Array(2 * max + 3)
    const trace: Int32Array[] = []
    let found = -1
    for (let d = 0; d <= Math.min(max, MAX_EDIT_DISTANCE) && found < 0; d += 1) {
      trace.push(v.slice(offset - d - 1, offset + d + 2))
      for (let k = -d; k <= d; k += 2) {
        let x = k === -d || (k !== d && v[offset + k - 1] < v[offset + k + 1]) ? v[offset + k + 1] : v[offset + k - 1] + 1
        let y = x - k
        while (x < n && y < m && midA[x] === midB[y]) {
          x += 1
          y += 1
        }
        v[offset + k] = x
        if (x >= n && y >= m) {
          found = d
          break
        }
      }
    }
    if (found < 0) {
      for (const text of midA) middle.push({ kind: 'del', text })
      for (const text of midB) middle.push({ kind: 'add', text })
    } else {
      let x = n
      let y = m
      for (let d = found; d >= 0; d -= 1) {
        const snapshot = trace[d]
        const at = (k: number) => snapshot[k + d + 1]
        const k = x - y
        const prevK = k === -d || (k !== d && at(k - 1) < at(k + 1)) ? k + 1 : k - 1
        const prevX = d === 0 ? 0 : at(prevK)
        const prevY = d === 0 ? 0 : prevX - prevK
        while (x > prevX && y > prevY) {
          middle.push({ kind: 'same', text: midA[x - 1] })
          x -= 1
          y -= 1
        }
        if (d > 0) {
          if (x === prevX) middle.push({ kind: 'add', text: midB[y - 1] })
          else middle.push({ kind: 'del', text: midA[x - 1] })
        }
        x = prevX
        y = prevY
      }
      middle.reverse()
    }
  }
  const ops: DiffOp[] = []
  const push = (op: DiffOp) => {
    const last = ops[ops.length - 1]
    if (last && last.kind === op.kind) last.text += op.text
    else ops.push({ ...op })
  }
  for (const text of a.slice(0, start)) push({ kind: 'same', text })
  for (const op of middle) push(op)
  for (const text of a.slice(endA)) push({ kind: 'same', text })
  return ops
}

interface VersionContent {
  title: string
  text: string
  body: string
  link: string
  cover?: ObjId
  attachments: Map<ObjId, string>
  tags: string[]
}

function contentOf(card: CardView, body: string): VersionContent {
  const { item } = card
  const content = item.object.content
  const attachments = new Map<ObjId, string>()
  for (const part of item.media) attachments.set(part.object, part.file?.name ?? part.alt ?? shortObjId(part.object))
  if (item.object.wraps && item.contentType !== 'article') attachments.set(item.object.wraps, item.wrappedFile?.name ?? content?.title ?? shortObjId(item.object.wraps))
  return {
    title: content?.title ?? '',
    text: [content?.summary, content?.text].filter(Boolean).join('\n\n'),
    body,
    link: item.object.link ?? '',
    cover: content?.cover,
    attachments,
    tags: item.object.tags ?? [],
  }
}

function useVersionContent(objId: ObjId | undefined) {
  const store = useHomeStationStore()
  return useSWR(objId ? ['hs-version-content', store.id, objId] : null, async () => {
    const card = await store.getItem(objId!)
    if (!card) return null
    const wrapped = card.item.contentType === 'article' ? await store.getWrappedBody(objId!) : null
    return contentOf(card, wrapped?.state === 'ready' ? wrapped.markdown.replace(/^#\s+.*\n+/, '') : '')
  }, { revalidateOnFocus: false, shouldRetryOnError: false })
}

function TextDiff({ label, before, after }: { label: string; before: string; after: string }) {
  const ops = useMemo(() => diffTokens(tokenize(before), tokenize(after)), [after, before])
  if (before === after) return null
  return (
    <div className="hs-diff-block" data-testid="hs-diff-text">
      <p className="hs-diff-label">{label}</p>
      <p className="hs-diff">
        {ops.map((op, index) => (op.kind === 'add' ? <ins key={index}>{op.text}</ins> : op.kind === 'del' ? <del key={index}>{op.text}</del> : <span key={index}>{op.text}</span>))}
      </p>
    </div>
  )
}

function VersionDiff({ from, to }: { from: ObjId; to: ObjId }) {
  const { t } = useI18n()
  const before = useVersionContent(from)
  const after = useVersionContent(to)
  if (before.isLoading || after.isLoading) return <ListSkeleton rows={1} />
  if (!before.data || !after.data) return <p className="hs-note mt-4" data-testid="hs-diff-unavailable">{t('homestation.versions.unavailable', 'One of these versions isn’t available to you, so they can’t be compared.')}</p>
  const a = before.data
  const b = after.data
  const added = [...b.attachments].filter(([objId]) => !a.attachments.has(objId))
  const removed = [...a.attachments].filter(([objId]) => !b.attachments.has(objId))
  const tagsAdded = b.tags.filter(tag => !a.tags.includes(tag))
  const tagsRemoved = a.tags.filter(tag => !b.tags.includes(tag))
  const tagLabel = (tag: string) => (ndn.feedTagDimension(tag) === 'topic' ? `#${tag}` : ndn.feedTagValue(tag))
  const same = a.title === b.title && a.text === b.text && a.body === b.body && a.link === b.link && a.cover === b.cover && added.length === 0 && removed.length === 0 && tagsAdded.length === 0 && tagsRemoved.length === 0
  if (same) return <p className="hs-note mt-4" data-testid="hs-diff-same">{t('homestation.versions.same', 'These two versions have the same content.')}</p>
  return (
    <div className="mt-4" data-testid="hs-diff">
      <TextDiff label={t('homestation.versions.title', 'Title')} before={a.title} after={b.title} />
      <TextDiff label={t('homestation.versions.text', 'Text')} before={a.text} after={b.text} />
      <TextDiff label={t('homestation.versions.body', 'Article')} before={a.body} after={b.body} />
      <TextDiff label={t('homestation.versions.link', 'Link')} before={a.link} after={b.link} />
      {added.length > 0 || removed.length > 0 || a.cover !== b.cover ? (
        <div className="hs-diff-block" data-testid="hs-diff-attachments">
          <p className="hs-diff-label">{t('homestation.versions.attachments', 'Attachments')}</p>
          <ul className="space-y-1">
            {added.map(([objId, name]) => <li key={objId} className="hs-diff-file is-added"><Paperclip size={14} />{t('homestation.versions.added', 'Added: {{name}}', { name })}</li>)}
            {removed.map(([objId, name]) => <li key={objId} className="hs-diff-file is-removed"><Paperclip size={14} />{t('homestation.versions.removed', 'Removed: {{name}}', { name })}</li>)}
            {a.cover !== b.cover ? <li className="hs-diff-file"><Paperclip size={14} />{t('homestation.versions.coverChanged', 'New cover')}</li> : null}
          </ul>
        </div>
      ) : null}
      {tagsAdded.length > 0 || tagsRemoved.length > 0 ? (
        <div className="hs-diff-block" data-testid="hs-diff-tags">
          <p className="hs-diff-label">{t('homestation.versions.tags', 'Tags')}</p>
          <p className="hs-diff">
            {tagsAdded.map(tag => <ins key={`+${tag}`} className="mr-2">{tagLabel(tag)}</ins>)}
            {tagsRemoved.map(tag => <del key={`-${tag}`} className="mr-2">{tagLabel(tag)}</del>)}
          </p>
        </div>
      ) : null}
    </div>
  )
}

/** Edit history of the entry `objId` belongs to (E4): versions this reader can know, any two compared. */
export function VersionHistory({ objId }: { objId: ObjId }) {
  const { t, locale } = useI18n()
  const store = useHomeStationStore()
  const nav = useHsNav()
  const card = useCardView(objId)
  const versions = useSWR(['hs-versions', store.id, objId], () => store.listVersions(objId), { revalidateOnFocus: false, shouldRetryOnError: false })
  const { mutate } = versions
  useStoreRevalidate(['published', 'reading', 'comments'], useCallback(() => void mutate(), [mutate]))
  const list = versions.data ?? []
  const [picked, setPicked] = useState<{ from?: ObjId; to?: ObjId }>({})
  const current = list.find(version => version.current) ?? list[list.length - 1]
  const defaultTo = current?.objId
  const fromDefault = objId !== defaultTo && list.some(version => version.objId === objId) ? objId : list[(current ? list.indexOf(current) : 0) - 1]?.objId
  const from = picked.from ?? fromDefault
  const to = picked.to ?? defaultTo
  const own = !!card?.item.isOwn
  const when = (version: VersionInfo) => new Date(version.iat).toLocaleString(locale, { year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })
  const label = (version: VersionInfo) => t('homestation.versions.option', 'Version {{n}} · {{time}}', { n: version.version, time: when(version) })
  const edge = nav.isDesktop ? 'px-6' : 'px-4'

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="hs-versions">
      <PageHeader title={t('homestation.menu.versions', 'Edit history')} subtitle={card?.item.publisher.name} onBack={nav.back} backLabel={t('common.back', 'Back')} />
      <ColumnBody>
        <p className={`${edge} pb-1 pt-4 text-[13px] leading-5`} style={{ color: 'var(--cp-muted)' }}>
          {own
            ? t('homestation.versions.ownIntro', 'Each edit published a new signed version of this post. Readers keep the versions they already fetched; a version you chose not to share is no longer provided to anyone else.')
            : t('homestation.versions.readerIntro', 'Each edit published a new signed version. This lists the versions the author provides and the ones your HomeStation kept.')}
        </p>
        {versions.isLoading ? <ListSkeleton rows={2} /> : null}
        {versions.error ? <ErrorState onRetry={() => void mutate()} /> : null}
        {versions.data && list.length === 0 ? <EmptyState icon={<History size={28} />} title={t('homestation.versions.empty', 'No versions to show')} /> : null}
        {list.length > 1 && from && to ? (
          <section className={`${edge} pb-4 pt-3`} aria-label={t('homestation.versions.compare', 'Compare')} data-testid="hs-versions-compare">
            <div className="hs-versions-pick">
              <label>
                <span>{t('homestation.versions.from', 'From')}</span>
                <select className="hs-input" value={from} onChange={event => setPicked(value => ({ ...value, from: event.target.value }))} data-testid="hs-versions-from">
                  {list.map(version => <option key={version.objId} value={version.objId}>{label(version)}</option>)}
                </select>
              </label>
              <label>
                <span>{t('homestation.versions.to', 'To')}</span>
                <select className="hs-input" value={to} onChange={event => setPicked(value => ({ ...value, to: event.target.value }))} data-testid="hs-versions-to">
                  {list.map(version => <option key={version.objId} value={version.objId}>{label(version)}</option>)}
                </select>
              </label>
            </div>
            {from === to ? <p className="hs-note mt-4">{t('homestation.versions.pickTwo', 'Pick two different versions to compare.')}</p> : <VersionDiff from={from} to={to} />}
          </section>
        ) : null}
        <ul style={{ borderTop: '1px solid var(--hs-line)' }} data-testid="hs-versions-list">
          {[...list].reverse().map(version => (
            <li key={version.objId} style={{ borderBottom: '1px solid var(--hs-line)' }}>
              <button type="button" className={`flex min-h-[64px] w-full items-center gap-3 ${edge} py-3 text-left transition-colors hover:bg-[var(--hs-hover-bg)] active:bg-[var(--hs-press-bg)]`} onClick={() => nav.openDetail(version.objId)} data-testid="hs-version-row" data-objid={version.objId} data-current={version.current ? 'true' : 'false'}>
                <span className="min-w-0 flex-1">
                  <span className="flex flex-wrap items-center gap-x-3 text-[15px] font-medium leading-[22px]">
                    {t('homestation.versions.version', 'Version {{n}}', { n: version.version })}
                    {version.current ? <span className="hs-badge is-accent">{t('homestation.versions.current', 'Current')}</span> : null}
                    {version.hidden ? <span className="hs-badge" data-testid="hs-version-hidden"><EyeOff size={12} />{t('homestation.versions.hidden', 'Not shared with others')}</span> : null}
                  </span>
                  <span className="hs-meta">
                    <span className="tabular-nums">{when(version)}</span>
                    {own ? null : <span>{version.held ? t('homestation.versions.held', 'Kept on your HomeStation') : t('homestation.versions.provided', 'Provided by the author')}</span>}
                  </span>
                </span>
                <ChevronRight size={18} style={{ color: 'var(--cp-muted)' }} />
              </button>
            </li>
          ))}
        </ul>
        <div className="h-6" />
      </ColumnBody>
    </div>
  )
}
