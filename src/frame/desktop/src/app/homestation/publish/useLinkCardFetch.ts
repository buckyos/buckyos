import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { linkCardSchema, type LinkCardInput } from '../datamodel/inputs'
import { useHomeStationStore } from '../store/context'

/** Fetches the card of a URL: title, summary and the page's preview picture (stored as a `cyfile` by the service). */
export function useLinkCardFetch(onCard: (card: LinkCardInput) => void) {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const fetchCard = async (url: string): Promise<boolean> => {
    const parsed = linkCardSchema.shape.url.safeParse(url.trim())
    if (!parsed.success) {
      setError(t('homestation.validation.url', 'Enter a full http(s) URL.'))
      return false
    }
    setError(null)
    setBusy(true)
    try {
      const preview = await store.fetchLinkPreview(parsed.data)
      onCard({ url: parsed.data, title: (preview.title || parsed.data).slice(0, 120), summary: preview.summary.slice(0, 280), ...(preview.cover ? { cover: preview.cover } : {}) })
      return true
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure))
      return false
    } finally {
      setBusy(false)
    }
  }
  return { fetchCard, busy, error, setError }
}
