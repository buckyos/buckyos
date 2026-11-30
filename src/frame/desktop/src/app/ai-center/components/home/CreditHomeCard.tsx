import { useI18n } from '../../../../i18n/provider'
import { isNegativeCredit, isPositiveCredit } from '../../datamodel/policy'
import { usePolicyStatus } from '../../hooks/use-policy-api'
import { CreditAmount } from '../policy/PolicyWidgets'

/** The viewer's AI Credit balance and their limits near or at the limit (80 % warning, `policy.status`).
 * Provider account quota and balances are separate and shown with the Providers and the usage cards. */
export function CreditHomeCard({ onOpenCredit, onOpenPolicies }: { onOpenCredit: () => void; onOpenPolicies: () => void }) {
  const { t } = useI18n()
  const status = usePolicyStatus()
  if (!status) return null
  const warnings = status.near_limit_count + status.exhausted_count
  const empty = !isPositiveCredit(status.balance)
  const tone = status.exhausted_count > 0 || isNegativeCredit(status.balance) ? 'error' : warnings > 0 ? 'warning' : null
  return (
    <section
      data-testid="credit-home-card"
      data-warnings={warnings}
      className="aic-card flex flex-col gap-4 px-5 py-4 md:flex-row md:items-center"
    >
      <div className="flex min-w-0 flex-col gap-1">
        <span className="aic-label">{t('aiCenter.home.myCredit', 'My AI Credit')}</span>
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1">
          <span className="text-2xl font-medium leading-8">
            <CreditAmount value={status.balance} testId="credit-home-balance" />
          </span>
          <span className="inline-flex min-w-0 items-center gap-2 text-[13px]" style={{ color: 'var(--cp-muted)' }}>
            {tone && <span className="aic-dot" data-tone={tone} />}
            {warnings > 0
              ? t('aiCenter.home.limitWarnings', '{{near}} limits near the limit, {{exhausted}} used up', { near: status.near_limit_count, exhausted: status.exhausted_count })
              : empty
                ? t('aiCenter.home.creditEmpty', 'Priced models need AI Credit; free models do not.')
                : t('aiCenter.home.limitsOk', 'No limit is near its end.')}
          </span>
        </div>
      </div>
      <div className="flex gap-2 md:ml-auto">
        {warnings > 0 && <button type="button" onClick={onOpenPolicies} className="aic-btn">{t('aiCenter.home.openPolicies', 'View limits')}</button>}
        <button type="button" onClick={onOpenCredit} className="aic-btn">{t('aiCenter.home.openCredit', 'AI Credit')}</button>
      </div>
    </section>
  )
}
