/* A long read in post details (P1): its Markdown body drawn from the article document, pictures resolved through the
 * article's `cydir` (`images/<name>` → the file's object). Links open in a new tab; addresses other than the article's
 * own pictures are not loaded. */

import { FileText, Lock, RefreshCw } from 'lucide-react'
import type { Mark, Node as PMNode } from 'prosemirror-model'
import { Fragment, useMemo, type ReactNode } from 'react'
import useSWR from 'swr'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import type { CardView, WrappedBody } from '../datamodel/types'
import { MediaThumb } from '../MediaThumb'
import { useHomeStationStore } from '../store/context'
import { fromMarkdown } from './markdown'
import { articleImageName, IMAGE_PREFIX, safeHref } from './schema'

type Images = Extract<WrappedBody, { state: 'ready' }>['images']

function wrapMark(mark: Mark, child: ReactNode, key: number): ReactNode {
  switch (mark.type.name) {
    case 'strong': return <strong key={key}>{child}</strong>
    case 'em': return <em key={key}>{child}</em>
    case 'strike': return <s key={key}>{child}</s>
    case 'code': return <code key={key}>{child}</code>
    case 'link': {
      const href = String(mark.attrs.href)
      return safeHref(href) ? <a key={key} href={href} target="_blank" rel="noopener noreferrer">{child}</a> : <Fragment key={key}>{child}</Fragment>
    }
    default: return <Fragment key={key}>{child}</Fragment>
  }
}

function inline(node: PMNode): ReactNode[] {
  const out: ReactNode[] = []
  node.forEach((child, _offset, index) => {
    if (child.type.name === 'hard_break') out.push(<br key={index} />)
    else if (child.isText) out.push(child.marks.reduceRight<ReactNode>((content, mark) => wrapMark(mark, content, index), child.text))
  })
  return out
}

function ArticleImage({ src, alt, images }: { src: string; alt: string; images: Images }) {
  const name = articleImageName(src)
  const image = name ? images?.[`${IMAGE_PREFIX}${name}`] : undefined
  if (!image) return alt ? <p className="hs-article-missing">{alt}</p> : null
  return (
    <figure className="hs-article-figure" data-testid="hs-article-picture" data-name={name}>
      <MediaThumb objId={image.object} file={image.file} alt={alt} className="hs-article-picture" loading="lazy" />
      {alt ? <figcaption>{alt}</figcaption> : null}
    </figure>
  )
}

function blocks(node: PMNode, images: Images): ReactNode[] {
  const out: ReactNode[] = []
  node.forEach((child, _offset, index) => {
    switch (child.type.name) {
      case 'paragraph': out.push(<p key={index}>{inline(child)}</p>); break
      case 'heading': {
        const level = Number(child.attrs.level)
        out.push(level === 1 ? <h2 key={index}>{inline(child)}</h2> : level === 2 ? <h3 key={index}>{inline(child)}</h3> : <h4 key={index}>{inline(child)}</h4>)
        break
      }
      case 'blockquote': out.push(<blockquote key={index}>{blocks(child, images)}</blockquote>); break
      case 'bullet_list': out.push(<ul key={index}>{blocks(child, images)}</ul>); break
      case 'ordered_list': out.push(<ol key={index} start={Number(child.attrs.start) === 1 ? undefined : Number(child.attrs.start)}>{blocks(child, images)}</ol>); break
      case 'list_item': out.push(<li key={index}>{blocks(child, images)}</li>); break
      case 'code_block': out.push(<pre key={index}><code>{child.textContent}</code></pre>); break
      case 'horizontal_rule': out.push(<hr key={index} />); break
      case 'image': out.push(<ArticleImage key={index} src={String(child.attrs.src)} alt={String(child.attrs.alt ?? '')} images={images} />); break
    }
  })
  return out
}

/** The body of an article, from its Markdown; a first heading that repeats the title is left out. */
export function ArticleMarkdown({ markdown, images, title }: { markdown: string; images: Images; title?: string }) {
  const doc = useMemo(() => fromMarkdown(markdown), [markdown])
  const first = doc.firstChild
  const skipFirst = first?.type.name === 'heading' && Number(first.attrs.level) === 1 && (!title || first.textContent.trim() === title.trim())
  const body = skipFirst ? doc.copy(doc.content.cut(first!.nodeSize)) : doc
  return <div className="hs-prose hs-article-read">{blocks(body, images)}</div>
}

export function ArticleReader({ view }: { view: CardView }) {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const body = useSWR(['hs-body', store.id, view.item.objId], () => store.getWrappedBody(view.item.objId), { revalidateOnFocus: false, shouldRetryOnError: false })
  const content = view.item.object.content
  const state = body.isLoading ? 'loading' : body.data?.state ?? 'unavailable'
  const denied = body.data?.state === 'unavailable' && body.data.reason === 'not_shared'
  return (
    <div className="mt-4" data-testid="hs-article-body" data-state={state}>
      {content?.title ? <h1 className="text-[24px] font-semibold leading-8">{content.title}</h1> : null}
      {content?.summary ? <p className="mt-2 text-[17px] leading-7" style={{ color: 'var(--hs-text-2)' }}>{content.summary}</p> : null}
      {view.item.cover ? <MediaThumb objId={view.item.cover.object} file={view.item.cover.file} className="hs-media mt-4 w-full rounded-xl object-cover" style={{ aspectRatio: '4 / 3' }} /> : null}
      <div className="mt-6">
        {state === 'loading' ? (
          <p className="flex items-center gap-2 text-[15px]" style={{ color: 'var(--cp-muted)' }}><LoadingOrb size={16} decorative />{t('homestation.article.loading', 'Fetching the wrapped text by its object ID…')}</p>
        ) : null}
        {state === 'preparing' ? (
          <div className="hs-note flex-wrap items-center">
            <LoadingOrb size={16} decorative />
            <span className="min-w-0 flex-1">{t('homestation.article.preparing', 'Preparing the full text…')}</span>
            <button type="button" className="hs-btn is-small" onClick={() => void body.mutate()} data-testid="hs-article-retry"><RefreshCw size={14} />{t('homestation.article.check', 'Check again')}</button>
          </div>
        ) : null}
        {state === 'unavailable' ? (
          <div className="hs-note is-warning flex-wrap items-center">
            {denied ? <Lock size={16} /> : <FileText size={16} />}
            <span className="min-w-0 flex-1">{denied ? t('homestation.resources.denied', 'Not shared with you by its publisher') : t('homestation.article.unavailable', 'The full text isn’t available from any known holder right now.')}</span>
            {denied ? null : <button type="button" className="hs-btn is-small" onClick={() => void body.mutate()}><RefreshCw size={14} />{t('common.retry', 'Retry')}</button>}
          </div>
        ) : null}
        {body.data?.state === 'ready' ? (
          <>
            <ArticleMarkdown markdown={body.data.markdown} images={body.data.images} title={content?.title} />
            <p className="mt-6 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.article.fileInfo', 'Body: {{name}} · {{mime}} · verified by object ID', { name: body.data.file.name ?? '', mime: body.data.file.mime ?? '' })}</p>
          </>
        ) : null}
      </div>
    </div>
  )
}
