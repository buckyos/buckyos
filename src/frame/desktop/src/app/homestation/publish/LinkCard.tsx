import { LayoutDashboard, Link2, X } from 'lucide-react'
import { useState } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import type { LinkCardInput } from '../datamodel/inputs'
import { MediaThumb } from '../MediaThumb'

export function LinkCardView({ link, work, idPrefix, onChange, onRemove }: { link: LinkCardInput; work: boolean; idPrefix: string; onChange: (link: LinkCardInput) => void; onRemove: () => void }) {
  const { t } = useI18n()
  return (
    <div className="hs-compose-link mt-3" data-testid={`${idPrefix}-link`} data-category={work ? 'work' : undefined}>
      {link.cover ? <MediaThumb objId={link.cover} className="hs-compose-link-cover" alt="" /> : <span className="hs-compose-link-icon">{work ? <LayoutDashboard size={16} /> : <Link2 size={16} />}</span>}
      <div className="min-w-0 flex-1 text-[13px] leading-5">
        {work ? <p className="hs-meta">{t('homestation.compose.workCard', 'AI workspace')}</p> : null}
        <input className="w-full bg-transparent text-[15px] font-semibold leading-[22px] outline-none" value={link.title} maxLength={120} aria-label={t('homestation.publish.linkTitle', 'Card title')} onChange={event => onChange({ ...link, title: event.target.value })} />
        <p className="truncate" style={{ color: 'var(--cp-muted)' }}>{link.url}</p>
        <p className="mt-1" style={{ color: 'var(--cp-muted)' }}>{t('homestation.publish.linkNote', 'The title and summary are fixed in your post; the URL is only a jump target.')}</p>
      </div>
      <button type="button" className="hs-compose-remove" aria-label={t('homestation.publish.removeAttachment', 'Remove')} onClick={onRemove}><X size={14} /></button>
    </div>
  )
}

export function LinkUrlRow({ idPrefix, busy, onFetch }: { idPrefix: string; busy: boolean; onFetch: (url: string) => void }) {
  const { t } = useI18n()
  const [url, setUrl] = useState('')
  return (
    <div className="mt-3 flex items-center gap-2">
      <input className="hs-input" value={url} placeholder="https://" inputMode="url" aria-label={t('homestation.publish.linkUrl', 'Link URL')} onChange={event => setUrl(event.target.value)} onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); onFetch(url) } }} data-testid={`${idPrefix}-link-url`} />
      <button type="button" className="hs-btn" disabled={busy} onClick={() => onFetch(url)} data-testid={`${idPrefix}-link-fetch`}>{busy ? <LoadingOrb size={16} decorative /> : null}{t('homestation.publish.linkFetch', 'Make card')}</button>
    </div>
  )
}

/** A single URL was pasted into the text: offer a card for it, the text stays as typed. */
export function LinkOffer({ url, busy, onAccept, onDismiss }: { url: string; busy: boolean; onAccept: () => void; onDismiss: () => void }) {
  const { t } = useI18n()
  const host = (() => {
    try {
      return new URL(url).host
    } catch {
      return url
    }
  })()
  return (
    <div className="hs-compose-offer mt-3" data-testid="hs-publish-link-offer">
      <Link2 size={16} />
      <span className="min-w-0 flex-1 truncate">{host}</span>
      <button type="button" className="hs-btn is-small" disabled={busy} onClick={onAccept} data-testid="hs-publish-link-offer-accept">{busy ? <LoadingOrb size={14} decorative /> : null}{t('homestation.compose.makeLinkCard', 'Make a link card')}</button>
      <button type="button" className="hs-compose-remove" aria-label={t('homestation.compose.dismiss', 'Dismiss')} onClick={onDismiss}><X size={14} /></button>
    </div>
  )
}
