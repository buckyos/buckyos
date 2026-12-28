/* Choosing a cover (P2, F4): a long read picks a template, drawn live from its title, summary and first picture, or
 * the author's own picture; a video picks a frame. What is shown here is exactly what gets uploaded. */

import clsx from 'clsx'
import { ImagePlus } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { captureFrame, firstLitFrame, seekTo } from '../covers/media'
import { previewCoverPicture, type CoverPicture } from '../covers/picture'
import { ARTICLE_TEMPLATES, PICTURE_TEMPLATES, drawArticleCover, type ArticleCoverData, type ArticleCoverTemplate } from '../covers/templates'
import type { ndn } from 'buckyos'
import { MediaThumb } from '../MediaThumb'
import type { ObjId } from '../protocol/feed'

export type ArticleCoverChoice =
  | { kind: 'template'; template: ArticleCoverTemplate }
  | { kind: 'own'; url: string; status: 'uploading' | 'uploaded' | 'failed'; object?: ObjId }
  | { kind: 'current' }

const PREVIEW_WIDTH = 600
const PREVIEW_HEIGHT = 450
const THUMB_WIDTH = 120
const THUMB_HEIGHT = 90

function TemplateCanvas({ template, data, picture: source, width, height, className }: { template: ArticleCoverTemplate; data: Omit<ArticleCoverData, 'picture'>; picture?: CoverPicture; width: number; height: number; className?: string }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const { title, summary, author, hue } = data
  useEffect(() => {
    let cancelled = false
    const timer = window.setTimeout(async () => {
      const picture = source && PICTURE_TEMPLATES.includes(template) ? await previewCoverPicture(source) : null
      const context = canvas.current?.getContext('2d')
      if (cancelled || !context) return
      context.clearRect(0, 0, width, height)
      drawArticleCover(context, template, { title, summary, author, hue, picture }, width, height)
    }, 120)
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [template, title, summary, author, hue, source, width, height])
  return <canvas ref={canvas} width={width} height={height} className={className} />
}

export function ArticleCoverPicker({ choice, onChoice, data, picture, current, onOwnFile }: {
  choice: ArticleCoverChoice
  onChoice: (choice: ArticleCoverChoice) => void
  data: Omit<ArticleCoverData, 'picture'>
  picture?: CoverPicture
  current?: { object: ObjId; file?: ndn.FileObjectJson }
  onOwnFile: (file: File) => void
}) {
  const { t } = useI18n()
  const fileRef = useRef<HTMLInputElement>(null)
  const names: Record<ArticleCoverTemplate, string> = {
    title: t('homestation.compose.cover.title', 'Big title'),
    image: t('homestation.compose.cover.image', 'First picture'),
    color: t('homestation.compose.cover.color', 'Colour'),
    split: t('homestation.compose.cover.split', 'Picture and text'),
  }
  return (
    <section className="mt-5" aria-label={t('homestation.compose.cover.label', 'Cover')} data-testid="hs-article-cover">
      <p className="hs-compose-label">{t('homestation.compose.cover.label', 'Cover')}</p>
      <div className="hs-compose-cover-preview" data-choice={choice.kind === 'template' ? choice.template : choice.kind}>
        {choice.kind === 'template' ? <TemplateCanvas template={choice.template} data={data} picture={picture} width={PREVIEW_WIDTH} height={PREVIEW_HEIGHT} className="h-full w-full" /> : null}
        {choice.kind === 'own' ? <img src={choice.url} alt="" className="h-full w-full object-cover" /> : null}
        {choice.kind === 'current' && current ? <MediaThumb objId={current.object} file={current.file} className="h-full w-full object-cover" /> : null}
        {choice.kind === 'own' && choice.status === 'uploading' ? <span className="hs-compose-cover-busy"><LoadingOrb size={18} decorative /></span> : null}
      </div>
      <div className="hs-scroll-x mt-3 flex gap-2 overflow-x-auto pb-1" role="radiogroup" aria-label={t('homestation.compose.cover.templates', 'Cover templates')}>
        {current ? (
          <button type="button" role="radio" aria-checked={choice.kind === 'current'} className="hs-compose-cover-option" onClick={() => onChoice({ kind: 'current' })} data-testid="hs-article-cover-current">
            <MediaThumb objId={current.object} file={current.file} className="hs-compose-cover-thumb object-cover" />
            <span>{t('homestation.compose.cover.current', 'Current')}</span>
          </button>
        ) : null}
        {ARTICLE_TEMPLATES.map(template => {
          const needsPicture = PICTURE_TEMPLATES.includes(template) && !picture
          return (
            <button key={template} type="button" role="radio" aria-checked={choice.kind === 'template' && choice.template === template} disabled={needsPicture} title={needsPicture ? t('homestation.compose.cover.needsPicture', 'Add a picture to the article first') : undefined} className="hs-compose-cover-option" onClick={() => onChoice({ kind: 'template', template })} data-testid={`hs-article-cover-${template}`}>
              <TemplateCanvas template={template} data={data} picture={picture} width={THUMB_WIDTH * 2} height={THUMB_HEIGHT * 2} className="hs-compose-cover-thumb" />
              <span>{names[template]}</span>
            </button>
          )
        })}
        <button type="button" role="radio" aria-checked={choice.kind === 'own'} className={clsx('hs-compose-cover-option', 'is-own')} onClick={() => fileRef.current?.click()} data-testid="hs-article-cover-own">
          {choice.kind === 'own' ? <img src={choice.url} alt="" className="hs-compose-cover-thumb object-cover" /> : <span className="hs-compose-cover-thumb is-empty"><ImagePlus size={18} /></span>}
          <span>{t('homestation.compose.cover.own', 'Your picture')}</span>
        </button>
      </div>
      {choice.kind === 'own' && choice.status === 'failed' ? <p className="mt-2 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t('homestation.compose.cover.ownFailed', 'The picture couldn’t be uploaded. Choose it again or use a template.')}</p> : null}
      <input ref={fileRef} type="file" accept="image/*,.heic,.heif" className="hidden" data-testid="hs-article-cover-file" onChange={event => {
        const file = event.target.files?.[0]
        event.target.value = ''
        if (file) onOwnFile(file)
      }} />
    </section>
  )
}

/** Hands the current frame over when the post is published. */
export type FrameCapture = () => Promise<File | null>

/** The cover frame of a video picked on this device: the first frame that isn't black, or the one the author slides to. */
export function VideoCoverPicker({ file, onCapture }: { file: File; onCapture: (capture: FrameCapture | null) => void }) {
  const { t } = useI18n()
  const video = useRef<HTMLVideoElement>(null)
  const [url] = useState(() => URL.createObjectURL(file))
  const [duration, setDuration] = useState(0)
  const [time, setTime] = useState(0)
  const [state, setState] = useState<'loading' | 'ready' | 'failed'>('loading')
  useEffect(() => () => URL.revokeObjectURL(url), [url])
  useEffect(() => {
    const element = video.current
    if (!element) return
    let cancelled = false
    void (async () => {
      try {
        const start = await firstLitFrame(element)
        await seekTo(element, start)
        if (cancelled) return
        setDuration(Number.isFinite(element.duration) ? element.duration : 0)
        setTime(start)
        setState('ready')
        onCapture(() => captureFrame(element))
      } catch {
        if (!cancelled) setState('failed')
      }
    })()
    return () => {
      cancelled = true
      onCapture(null)
    }
  }, [onCapture])
  return (
    <section className="mt-3" aria-label={t('homestation.compose.cover.frame', 'Cover frame')} data-testid="hs-video-cover" data-state={state}>
      <p className="hs-compose-label">{t('homestation.compose.cover.frame', 'Cover frame')}</p>
      <div className="hs-compose-frame">
        <video ref={video} src={url} muted playsInline preload="auto" />
        {state === 'loading' ? <span className="hs-compose-cover-busy"><LoadingOrb size={18} decorative /></span> : null}
      </div>
      {state === 'ready' && duration > 0 ? (
        <input
          type="range"
          className="mt-2 w-full"
          min={0}
          max={duration}
          step={0.05}
          value={time}
          aria-label={t('homestation.compose.cover.frameAt', 'Frame position')}
          onChange={event => {
            const next = Number(event.target.value)
            setTime(next)
            if (video.current) void seekTo(video.current, next).catch(() => undefined)
          }}
          data-testid="hs-video-cover-slider"
        />
      ) : null}
      {state === 'failed' ? <p className="mt-1 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.compose.cover.frameFailed', 'This browser can’t play the video, so no frame can be picked. Readers see the first picture of the post, or a play button.')}</p> : null}
    </section>
  )
}
