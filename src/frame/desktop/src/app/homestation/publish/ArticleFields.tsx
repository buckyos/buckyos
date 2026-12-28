/* Long-read mode of the composer (P1–P3): title, rich-text body, summary (the start of the body until the author
 * writes one) and cover, with a way out to AI Workspace for long or laid-out pieces. */

import { LayoutDashboard } from 'lucide-react'
import type { Node as PMNode } from 'prosemirror-model'
import type { RefObject } from 'react'
import { useI18n } from '../../../i18n/provider'
import { ArticleEditor, type ArticleEditorApi } from '../article/ArticleEditor'
import type { ArticleImages } from '../article/images'
import type { CoverPicture } from '../covers/picture'
import type { ArticleCoverData } from '../covers/templates'
import type { ndn } from 'buckyos'
import type { ObjId } from '../protocol/feed'
import type { MentionPick } from '../ui/mentions'
import { ArticleCoverPicker, type ArticleCoverChoice } from './CoverPicker'
import { SUMMARY_FROM_BODY, type ArticleState } from './seed'

export function ArticleFields({ article, onArticle, onDoc, initialDoc, editorKey, images, apiRef, onMention, onNotice, prepareImage, cover, onCover, coverData, picture, currentCover, onOwnCover, onOpenAiws, disabled }: {
  article: ArticleState
  onArticle: (patch: Partial<ArticleState>) => void
  onDoc: (doc: PMNode) => void
  initialDoc: PMNode
  editorKey: number
  images: ArticleImages
  apiRef: RefObject<ArticleEditorApi | null>
  onMention: (person: MentionPick) => void
  onNotice: (text: string) => void
  prepareImage: (file: File) => Promise<File | null>
  cover: ArticleCoverChoice
  onCover: (choice: ArticleCoverChoice) => void
  coverData: Omit<ArticleCoverData, 'picture'>
  picture?: CoverPicture
  currentCover?: { object: ObjId; file?: ndn.FileObjectJson }
  onOwnCover: (file: File) => void
  onOpenAiws: () => void
  disabled?: boolean
}) {
  const { t } = useI18n()
  return (
    <div data-testid="hs-article-fields">
      <button type="button" className="hs-compose-aiws" onClick={onOpenAiws} data-testid="hs-article-open-aiws">
        <LayoutDashboard size={16} />
        <span className="min-w-0 flex-1 text-left">{t('homestation.compose.article.aiws', 'Lots of content or layout? Write it in AI Workspace')}</span>
      </button>
      <input
        className="hs-article-title"
        value={article.title}
        maxLength={120}
        placeholder={t('homestation.compose.article.titlePlaceholder', 'Title')}
        aria-label={t('homestation.compose.article.titleLabel', 'Title of the long read')}
        onChange={event => onArticle({ title: event.target.value })}
        disabled={disabled}
        data-testid="hs-article-title"
      />
      <ArticleEditor
        key={editorKey}
        apiRef={apiRef}
        initial={initialDoc}
        images={images}
        onChange={onDoc}
        onMention={onMention}
        onNotice={onNotice}
        prepareImage={prepareImage}
        placeholder={t('homestation.compose.article.bodyPlaceholder', 'Write… type / for headings, lists and pictures')}
        disabled={disabled}
      />
      <label className="mt-5 block">
        <span className="hs-compose-label">{t('homestation.compose.article.summary', 'Summary')}</span>
        <textarea
          className="hs-input resize-none"
          rows={3}
          maxLength={280}
          value={article.summaryEdited ? article.summary : article.text.slice(0, SUMMARY_FROM_BODY)}
          placeholder={t('homestation.compose.article.summaryPlaceholder', 'Shown on the card. Starts as the first lines of the body.')}
          onChange={event => onArticle({ summary: event.target.value, summaryEdited: true })}
          disabled={disabled}
          data-testid="hs-article-summary"
        />
      </label>
      <ArticleCoverPicker choice={cover} onChoice={onCover} data={coverData} picture={picture} current={currentCover} onOwnFile={onOwnCover} />
    </div>
  )
}
