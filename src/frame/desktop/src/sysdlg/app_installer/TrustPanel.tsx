import { useI18n } from '../../i18n/provider'
import { Dot, Row, toneColor, type Tone } from './ui'
import type { PikgRiskLevel, PikgSecurityLevel, PikgTrustedBy, WireInspection, WirePermission } from './wire'

const LEVEL_TONE: Record<PikgSecurityLevel, Tone> = {
  system: 'ok',
  trusted: 'ok',
  self_signed: 'info',
  friend: 'info',
  stranger: 'warn',
  unsigned: 'warn',
}
const RISK_TONE: Record<PikgRiskLevel, Tone> = { low: 'ok', medium: 'warn', high: 'danger' }

/** Which publisher table entry, or which resolution evidence, made the signature trusted (Rule B). */
function TrustedBy({ trustedBy }: { trustedBy: PikgTrustedBy }) {
  const { t } = useI18n()
  if (trustedBy.via === 'config_feed') {
    return trustedBy.publisher === 'preinstalled'
      ? <>{t('appInstaller.trustedBy.preinstalled')}</>
      : <span style={{ overflowWrap: 'anywhere' }}>{t('appInstaller.trustedBy.configFeed', undefined, { publisher: trustedBy.publisher })}</span>
  }
  if (trustedBy.via === 'resolution') {
    return (
      <>
        {t('appInstaller.trustedBy.resolution', 'Published identity')}
        <span className="mt-1 block text-xs leading-5 text-[var(--cp-muted)]" style={{ overflowWrap: 'anywhere' }}>
          {t('appInstaller.trustedBy.resolutionDetail', '{{publisher}} resolves with authoritative evidence.', { publisher: trustedBy.publisher })}
        </span>
      </>
    )
  }
  const domain = trustedBy.domain === 'pikg'
    ? t('appInstaller.trustedBy.domain.pikg', 'packages')
    : t('appInstaller.trustedBy.domain.any', 'all domains')
  return (
    <>
      {t('appInstaller.trustedBy.publisher_table', 'Publisher trust table of this Zone')}
      {trustedBy.origin ? ` · ${t(`appInstaller.trustedBy.origin.${trustedBy.origin}`, trustedBy.origin)}` : null}
      {trustedBy.kid ? (
        <span className="mt-1 block text-xs leading-5 text-[var(--cp-muted)]" style={{ overflowWrap: 'anywhere' }}>
          {t('appInstaller.trustedBy.tableDetail', 'Key {{kid}} · trust {{trust}} for {{domain}}', { kid: trustedBy.kid, trust: trustedBy.trust ?? '—', domain })}
        </span>
      ) : null}
      <span className="mt-1 block text-xs leading-5 text-[var(--cp-muted)]">
        {t('appInstaller.trustedBy.manage', 'Administrators manage it in Settings › Network & Security › Configuration subscription.')}
      </span>
    </>
  )
}

const permissionText = (permission: WirePermission) =>
  `${permission.scope_path}${permission.actions?.length ? ` (${permission.actions.join(', ')})` : ''}`

/**
 * Security level (who signed it, as this Zone sees the signer, rule 6), content class and risk level (§3.13). A high
 * risk lists its risk items on their own: the permissions, the container and start parameters, what executes.
 */
export function TrustPanel({ inspection }: { inspection: WireInspection }) {
  const { t } = useI18n()
  const trust = inspection.trust
  if (!trust) {
    return (
      <section data-testid="app-installer-trust" className="rounded-xl border border-[var(--cp-border)] p-4 text-sm text-[var(--cp-muted)]">
        {t('appInstaller.trust.unknown', 'This Zone did not report a security level for the package.')}
      </section>
    )
  }
  const doc = inspection.plan.app_doc
  const params = {
    container_param: inspection.high_risk_params?.container_param ?? doc.service_config_tips?.container_param ?? null,
    start_param: inspection.high_risk_params?.start_param ?? doc.service_config_tips?.start_param ?? null,
  }
  const riskItem = (item: string) => {
    switch (item) {
      case 'permissions':
        return (
          <>
            {t('appInstaller.risk.permissions', 'Asks for these permissions')}
            <ul className="mt-1 list-disc pl-5 text-xs">
              {(doc.permissions ?? []).map(permission => (
                <li key={permission.scope_path} className="break-all">{permissionText(permission)} · {t(permission.required ? 'app22.required' : 'app22.optional')}</li>
              ))}
            </ul>
          </>
        )
      case 'container_param':
      case 'start_param':
        return (
          <>
            {t(`appInstaller.risk.${item}`, item)}
            <pre className="mt-1 whitespace-pre-wrap break-all rounded-lg bg-[var(--cp-surface-2)] p-2 text-xs">{params[item] ?? '—'}</pre>
          </>
        )
      default:
        return t(`appInstaller.risk.${item}`, item)
    }
  }
  const high = trust.risk_level === 'high'
  return (
    <section data-testid="app-installer-trust" data-security={trust.security_level} data-risk={trust.risk_level} className="space-y-3">
      <dl className="rounded-xl border border-[var(--cp-border)] px-4">
        <Row label={t('appInstaller.trust.security', 'Security level')} testId="app-installer-security-level">
          <span className="inline-flex items-center gap-2"><Dot tone={LEVEL_TONE[trust.security_level]} />{t(`appInstaller.security.${trust.security_level}`, trust.security_level)}</span>
          {trust.trusted_by ? null : <span className="mt-1 block text-xs leading-5 text-[var(--cp-muted)]">{t(`appInstaller.security.${trust.security_level}.hint`, '')}</span>}
        </Row>
        {trust.trusted_by?.via === 'config_feed' ? null : (
          <Row label={t('appInstaller.trust.signer', 'Signed by')} testId="app-installer-signer">
            {trust.signer ? <code className="break-all text-xs">{trust.signer.signer_did}</code> : <span className="text-[var(--cp-muted)]">{t('appInstaller.trust.noSigner', 'Not signed')}</span>}
          </Row>
        )}
        {trust.security_level === 'trusted' && trust.trusted_by ? (
          <Row label={t('appInstaller.trustedBy', 'Trusted because')} testId="app-installer-trusted-by">
            <span data-via={trust.trusted_by.via}><TrustedBy trustedBy={trust.trusted_by} /></span>
          </Row>
        ) : null}
        <Row label={t('appInstaller.trust.content', 'Contents')}>
          {t(`appInstaller.content.${trust.content_class}`, trust.content_class)}
        </Row>
        <Row label={t('appInstaller.trust.risk', 'Risk level')} testId="app-installer-risk-level">
          <span className="inline-flex items-center gap-2 font-semibold" style={{ color: trust.risk_level === 'low' ? undefined : toneColor(RISK_TONE[trust.risk_level]) }}>
            <Dot tone={RISK_TONE[trust.risk_level]} />{t(`appInstaller.riskLevel.${trust.risk_level}`, trust.risk_level)}
          </span>
        </Row>
        <Row label={t('appInstaller.trust.source', 'Came from')}>
          {t(`appInstaller.sourceKind.${trust.source}`, trust.source)}
        </Row>
      </dl>
      {high && trust.risk_items.length > 0 ? (
        <section data-testid="app-installer-risk-items" className="rounded-xl border border-[var(--cp-danger)] p-4 text-sm">
          <h3 className="font-semibold">{t('appInstaller.risk.title', 'Check these before you install')}</h3>
          <ul className="mt-2 space-y-2">
            {trust.risk_items.map(item => <li key={item} data-risk-item={item} className="min-w-0 break-words">{riskItem(item)}</li>)}
          </ul>
        </section>
      ) : trust.risk_items.length > 0 ? (
        <details className="rounded-xl border border-[var(--cp-border)] px-4 text-sm" data-testid="app-installer-risk-items">
          <summary className="min-h-11 cursor-pointer py-3 font-semibold">{t('appInstaller.risk.details', 'What it can do')}</summary>
          <ul className="space-y-2 pb-3">
            {trust.risk_items.map(item => <li key={item} data-risk-item={item} className="min-w-0 break-words">{riskItem(item)}</li>)}
          </ul>
        </details>
      ) : null}
    </section>
  )
}
