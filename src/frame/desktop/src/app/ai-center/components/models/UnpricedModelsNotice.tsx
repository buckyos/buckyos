import { useEffect, useState } from 'react'
import { useI18n } from '../../../../i18n/provider'
import { useViewerIsAdmin } from '../../../settings/hooks/use-viewer-is-admin'
import { usePolicyApi } from '../../hooks/use-policy-api'

/** Models of the inventory without any AI Credit price (§3.3): users who pay cannot use them; administrators only. */
export function UnpricedModelsNotice({ onOpenPrices }: { onOpenPrices?: () => void }) {
  const { t } = useI18n()
  const isAdmin = useViewerIsAdmin() === true
  const api = usePolicyApi()
  const [count, setCount] = useState(0)
  useEffect(() => {
    if (!isAdmin) return
    let live = true
    api.getPrices().then((prices) => { if (live) setCount(prices.unpriced_models?.length ?? 0) }).catch(() => undefined)
    return () => { live = false }
  }, [api, isAdmin])
  if (!isAdmin || count === 0) return null
  return (
    <div data-testid="models-unpriced" className="aic-notice flex-col !items-start md:flex-row md:!items-center" data-tone="warning">
      <span>{t('aiCenter.prices.unpricedNotice', 'Models without a price: {{count}}. Users who pay (coefficient not 0) cannot use them.', { count })}</span>
      {onOpenPrices && <button type="button" onClick={onOpenPrices} className="aic-btn shrink-0 md:ml-auto">{t('aiCenter.prices.open', 'Open the price list')}</button>}
    </div>
  )
}
